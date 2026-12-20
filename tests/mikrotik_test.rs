use axum::{
    body::{to_bytes, Body},
    http::{header, Request, StatusCode},
};
use exadrop::{
    build_app_full,
    config::AppConfig,
    database::sqlite::{create_sqlite_pool, run_migrations},
    modules::{
        mikrotik::{
            client::{encode_word_len, read_word_len, RouterOsClient},
            ftp::parse_pasv_addr,
            service::{inject_exadrop_button_html, EXADROP_HTML_END, EXADROP_HTML_START},
        },
        print_queue::{service::PrintQueueService, storage::StorageManager},
        tunnel::service::TunnelService,
    },
    pkg::{realtime::RealtimeHub, security::UploadRateLimiter},
};
use serde_json::Value;
use std::{io::Cursor, sync::Arc, time::Duration};
use tempfile::TempDir;
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::TcpListener,
};
use tower::ServiceExt;

#[tokio::test]
async fn test_routeros_word_length_roundtrip() {
    for len in [
        0usize, 1, 127, 128, 16383, 16384, 65535, 2_097_151, 2_097_152,
    ] {
        let encoded = encode_word_len(len);
        let mut cursor = Cursor::new(encoded);
        let decoded = read_word_len(&mut cursor).await.unwrap();
        assert_eq!(decoded, len, "failed roundtrip for len {}", len);
    }
}

async fn write_mock_sentence(stream: &mut tokio::net::TcpStream, words: &[&str]) {
    for w in words {
        let b = w.as_bytes();
        stream.write_all(&encode_word_len(b.len())).await.unwrap();
        stream.write_all(b).await.unwrap();
    }
    stream.write_all(&[0]).await.unwrap();
    stream.flush().await.unwrap();
}

async fn read_mock_sentence(stream: &mut tokio::net::TcpStream) -> Vec<String> {
    let mut out = Vec::new();
    loop {
        let len = read_word_len(stream).await.unwrap();
        if len == 0 {
            return out;
        }
        let mut buf = vec![0u8; len];
        stream.read_exact(&mut buf).await.unwrap();
        out.push(String::from_utf8_lossy(&buf).into_owned());
    }
}

#[tokio::test]
async fn test_routeros_client_login_command_and_trap() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();

    let server = tokio::spawn(async move {
        let (mut sock, _) = listener.accept().await.unwrap();
        let login = read_mock_sentence(&mut sock).await;
        assert_eq!(login[0], "/login");
        write_mock_sentence(&mut sock, &["!done"]).await;

        let cmd = read_mock_sentence(&mut sock).await;
        assert_eq!(cmd[0], "/system/identity/print");
        write_mock_sentence(&mut sock, &["!re", "=name=Restubunda"]).await;
        write_mock_sentence(&mut sock, &["!done"]).await;

        let trap_cmd = read_mock_sentence(&mut sock).await;
        assert_eq!(trap_cmd[0], "/bad/command");
        write_mock_sentence(&mut sock, &["!trap", "=message=no such command"]).await;
        write_mock_sentence(&mut sock, &["!done"]).await;
    });

    let mut client = RouterOsClient::connect("127.0.0.1", port).await.unwrap();
    client.login("eka", "secret").await.unwrap();
    let rows = client
        .command(&["/system/identity/print".to_string()])
        .await
        .unwrap();
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].get("name").map(String::as_str), Some("Restubunda"));

    let err = client.command(&["/bad/command".to_string()]).await;
    assert!(err.is_err());

    server.await.unwrap();
}

#[test]
fn test_parse_pasv_addr() {
    assert_eq!(
        parse_pasv_addr(
            "227 Entering Passive Mode (192,168,2,2,195,149).",
            "192.168.2.2"
        ),
        Some(("192.168.2.2".to_string(), 195 * 256 + 149))
    );
    assert_eq!(
        parse_pasv_addr("227 Entering Passive Mode (0,0,0,0,10,20)", "192.168.88.1"),
        Some(("192.168.88.1".to_string(), 10 * 256 + 20))
    );
    assert_eq!(parse_pasv_addr("200 OK", "192.168.88.1"), None);
}

#[test]
fn test_inject_exadrop_button_html_is_idempotent() {
    let original = r#"<!DOCTYPE html>
<html><head><title>Hotspot</title></head>
<body class="lite">
  <form name="login"><button>Login QRIS</button></form>
</body></html>"#;

    let once = inject_exadrop_button_html(original, "http://192.168.1.33:8080", "Toko A");
    assert!(once.contains("Login QRIS"));
    assert!(once.contains("http://192.168.1.33:8080/"));
    assert_eq!(once.matches(EXADROP_HTML_START).count(), 1);
    assert_eq!(once.matches(EXADROP_HTML_END).count(), 1);

    let twice = inject_exadrop_button_html(&once, "http://192.168.1.50:8080", "Toko B");
    assert!(twice.contains("Login QRIS"));
    assert!(!twice.contains("192.168.1.33"));
    assert!(twice.contains("http://192.168.1.50:8080/"));
    assert_eq!(twice.matches(EXADROP_HTML_START).count(), 1);
    assert_eq!(twice.matches(EXADROP_HTML_END).count(), 1);

    let no_body = "<div>Minimal</div>";
    let injected = inject_exadrop_button_html(no_body, "http://192.168.1.10:8080", "Toko");
    assert!(injected.contains("<div>Minimal</div>"));
    assert!(injected.contains("http://192.168.1.10:8080/"));
}

#[tokio::test]
async fn test_mikrotik_routes_blocked_from_tunnel_even_with_pin_and_poster_is_offline() {
    let tmp = TempDir::new().unwrap();
    let db_path = tmp
        .path()
        .join("mt.db")
        .to_string_lossy()
        .replace('\\', "/");
    let cfg = AppConfig {
        app_name: "ExaDrop Test".to_string(),
        environment: "test".to_string(),
        host: "127.0.0.1".to_string(),
        port: 8080,
        log_level: "warn".to_string(),
        database_url: format!("sqlite://{}?mode=rwc", db_path),
        realtime_enabled: true,
        realtime_sse_enabled: true,
        realtime_ws_enabled: true,
        idempotency_enabled: false,
        idempotency_lifetime_hours: 24,
        idempotency_lock_timeout_seconds: 30,
        idempotency_header: "Idempotency-Key".to_string(),
        shop_name: "ExaDrop Test Shop".to_string(),
        storage_dir: tmp.path().join("uploads").to_string_lossy().to_string(),
        max_file_size_mb: 2,
        max_files_per_upload: 5,
        auto_cleanup_enabled: false,
        auto_cleanup_hours: 24,
        auto_cleanup_interval_minutes: 30,
        public_host_hint: Some("http://192.168.1.10:8080".to_string()),
    };

    let pool = create_sqlite_pool(&cfg.database_url).await.unwrap();
    run_migrations(&pool).await.unwrap();
    let hub = Arc::new(RealtimeHub::default());
    let storage = Arc::new(StorageManager::new(&cfg.storage_dir).unwrap());
    let print_svc = Arc::new(PrintQueueService::with_default_repo(
        pool.clone(),
        storage,
        hub.clone(),
        cfg.clone(),
    ));
    let tunnel_svc = Arc::new(TunnelService::with_default_repo(
        pool.clone(),
        hub.clone(),
        tmp.path().join("bin"),
        8080,
        "http://192.168.1.10:8080".to_string(),
    ));
    let app = build_app_full(
        cfg,
        pool,
        hub,
        print_svc,
        Some(tunnel_svc),
        UploadRateLimiter::new(10, Duration::from_secs(60)),
    );

    // 1. Set remote PIN locally and unlock via tunnel
    let set_resp = app
        .clone()
        .oneshot(
            Request::builder()
                .method("PUT")
                .uri("/api/v1/tunnel/settings")
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(
                    r#"{"tunnel_mode":"off","remote_dashboard_pin":"1234"}"#,
                ))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(set_resp.status(), StatusCode::OK);

    let unlock = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/v1/tunnel/unlock")
                .header("cf-connecting-ip", "203.0.113.55")
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(r#"{"pin":"1234"}"#))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(unlock.status(), StatusCode::OK);
    let cookie_pair = unlock
        .headers()
        .get(header::SET_COOKIE)
        .unwrap()
        .to_str()
        .unwrap()
        .split(';')
        .next()
        .unwrap()
        .to_string();

    // 2. MikroTik setup endpoints remain 403 over tunnel even WITH valid PIN cookie!
    for (method, uri) in [
        ("GET", "/api/v1/mikrotik/discover"),
        ("POST", "/api/v1/mikrotik/inspect"),
        ("POST", "/api/v1/mikrotik/apply"),
        ("POST", "/api/v1/mikrotik/restore-login"),
    ] {
        let r = app
            .clone()
            .oneshot(
                Request::builder()
                    .method(method)
                    .uri(uri)
                    .header("cf-connecting-ip", "203.0.113.55")
                    .header(header::COOKIE, &cookie_pair)
                    .header(header::CONTENT_TYPE, "application/json")
                    .body(Body::from("{}"))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(
            r.status(),
            StatusCode::FORBIDDEN,
            "{} {} must be blocked over tunnel",
            method,
            uri
        );
        let j: Value =
            serde_json::from_slice(&to_bytes(r.into_body(), usize::MAX).await.unwrap()).unwrap();
        assert_eq!(j["code"], "LOCAL_ACCESS_ONLY");
    }

    // 3. Printable QR Poster works locally and loads zero external CDN assets
    let poster = app
        .oneshot(
            Request::builder()
                .uri("/poster-qr?target=lan")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(poster.status(), StatusCode::OK);
    let html = String::from_utf8(
        to_bytes(poster.into_body(), usize::MAX)
            .await
            .unwrap()
            .to_vec(),
    )
    .unwrap()
    .to_ascii_lowercase();
    assert!(html.contains("scan qr untuk kirim file"));
    assert!(!html.contains("src=\"https://") && !html.contains("href=\"https://"));
}

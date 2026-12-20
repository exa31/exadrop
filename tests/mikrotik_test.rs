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
            discovery::{discover_mikrotik_routers, parse_mndp_packet},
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
fn test_parse_mndp_tlv_packet() {
    let mut pkt = vec![0x00, 0x00, 0x00, 0x01];
    // Type 1: MAC
    pkt.extend_from_slice(&[0x00, 0x01, 0x00, 0x06, 0xAA, 0xBB, 0xCC, 0x11, 0x22, 0x33]);
    // Type 5: Identity
    let id = b"Restubunda";
    pkt.extend_from_slice(&[0x00, 0x05, 0x00, id.len() as u8]);
    pkt.extend_from_slice(id);
    // Type 7: Version
    let ver = b"6.48.6";
    pkt.extend_from_slice(&[0x00, 0x07, 0x00, ver.len() as u8]);
    pkt.extend_from_slice(ver);
    // Type 12: Board
    let board = b"hAP lite";
    pkt.extend_from_slice(&[0x00, 0x0C, 0x00, board.len() as u8]);
    pkt.extend_from_slice(board);
    // Type 16: Interface
    let iface = b"ether1";
    pkt.extend_from_slice(&[0x00, 0x10, 0x00, iface.len() as u8]);
    pkt.extend_from_slice(iface);
    // Type 17: IPv4 192.168.2.2
    pkt.extend_from_slice(&[0x00, 0x11, 0x00, 0x04, 192, 168, 2, 2]);

    let parsed = parse_mndp_packet(
        &pkt,
        std::net::IpAddr::V4(std::net::Ipv4Addr::new(192, 168, 2, 99)),
    )
    .expect("should parse valid MNDP packet");

    assert_eq!(parsed.host, "192.168.2.2");
    assert_eq!(parsed.identity.as_deref(), Some("Restubunda"));
    assert_eq!(parsed.mac.as_deref(), Some("AA:BB:CC:11:22:33"));
    assert_eq!(parsed.version.as_deref(), Some("6.48.6"));
    assert_eq!(parsed.board.as_deref(), Some("hAP lite"));
    assert_eq!(parsed.interface.as_deref(), Some("ether1"));
    assert_eq!(parsed.source, "mndp");

    // Reject too-short or empty TLV packets
    assert!(parse_mndp_packet(&[0, 1], "127.0.0.1".parse().unwrap()).is_none());
    assert!(parse_mndp_packet(&[0, 0, 0, 0], "127.0.0.1".parse().unwrap()).is_none());
}

#[tokio::test]
#[ignore]
async fn live_discover_mikrotik_wifi_smoke() {
    let found = discover_mikrotik_routers().await.expect("discover failed");
    assert!(
        !found.is_empty(),
        "Expected at least one MikroTik router on local Wi-Fi"
    );
    assert!(found.iter().any(|r| r.host == "192.168.2.2"));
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

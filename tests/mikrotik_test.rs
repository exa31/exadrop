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
            dto::{
                MikrotikApplyRequest, MikrotikRemoveVirtualApRequest, MikrotikSwitchServerRequest,
            },
            ftp::parse_pasv_addr,
            service::{
                build_portal_url, inject_exadrop_button_html, parse_subnet_prefix,
                resolve_vap_html_dir, MikrotikService, EXADROP_HTML_END, EXADROP_HTML_START,
                EXADROP_VAP_COMMENT, EXADROP_VAP_DHCP, EXADROP_VAP_HS_PROFILE,
                EXADROP_VAP_HS_SERVER, EXADROP_VAP_IFACE, EXADROP_VAP_POOL,
                EXADROP_VAP_SEC_PROFILE,
            },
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

    // 2. MikroTik setup & peer discovery endpoints remain 403 over tunnel even WITH valid PIN cookie!
    for (method, uri) in [
        ("GET", "/api/v1/mikrotik/discover"),
        ("POST", "/api/v1/mikrotik/inspect"),
        ("POST", "/api/v1/mikrotik/apply"),
        ("POST", "/api/v1/mikrotik/restore-login"),
        ("POST", "/api/v1/mikrotik/remove-virtual-ap"),
        ("POST", "/api/v1/mikrotik/switch-server"),
        ("GET", "/api/v1/peers/discover"),
        ("POST", "/api/v1/peers/open-browser"),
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

#[test]
fn test_parse_subnet_prefix_and_vap_html_dir() {
    assert_eq!(parse_subnet_prefix(None).unwrap(), "192.168.201");
    assert_eq!(parse_subnet_prefix(Some("  ")).unwrap(), "192.168.201");
    assert_eq!(
        parse_subnet_prefix(Some("192.168.201")).unwrap(),
        "192.168.201"
    );
    assert_eq!(
        parse_subnet_prefix(Some("192.168.201.0/24")).unwrap(),
        "192.168.201"
    );
    assert_eq!(parse_subnet_prefix(Some("10.50.99.1")).unwrap(), "10.50.99");
    assert!(parse_subnet_prefix(Some("999.168.1")).is_err());
    assert!(parse_subnet_prefix(Some("192.168")).is_err());
    assert!(parse_subnet_prefix(Some("abc.def.ghi")).is_err());

    assert_eq!(
        resolve_vap_html_dir(Some("flash/hotspot")),
        "flash/hotspot-exadrop"
    );
    assert_eq!(resolve_vap_html_dir(Some("hotspot")), "hotspot-exadrop");
    assert_eq!(resolve_vap_html_dir(None), "hotspot-exadrop");
}

#[test]
fn test_build_portal_url_prefers_dns_alias() {
    assert_eq!(
        build_portal_url(true, Some("print.lokal"), "192.168.2.13", 8080),
        "http://print.lokal:8080"
    );
    assert_eq!(
        build_portal_url(true, None, "192.168.2.13", 80),
        "http://print.lokal"
    );
    assert_eq!(
        build_portal_url(false, Some("print.lokal"), "192.168.2.13", 8080),
        "http://192.168.2.13:8080"
    );
}

#[tokio::test]
async fn test_mikrotik_virtual_ap_apply_and_remove_mock() {
    use std::collections::HashMap;
    use tokio::io::AsyncBufReadExt;
    use tokio::sync::Mutex;

    // In-memory mock RouterOS state
    let api_listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let api_port = api_listener.local_addr().unwrap().port();
    let ftp_listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let ftp_port = ftp_listener.local_addr().unwrap().port();

    type MockRouterState = Arc<Mutex<HashMap<String, Vec<HashMap<String, String>>>>>;
    let state: MockRouterState = Arc::new(Mutex::new(HashMap::new()));
    {
        let mut s = state.lock().await;
        let mut wlan1 = HashMap::new();
        wlan1.insert(".id".into(), "*1".into());
        wlan1.insert("name".into(), "wlan1".into());
        wlan1.insert("ssid".into(), "Restubunda WiFi".into());
        wlan1.insert("mode".into(), "ap-bridge".into());
        s.insert("/interface/wireless".into(), vec![wlan1]);
        s.insert("/interface/wireless/security-profiles".into(), vec![]);
        s.insert("/ip/address".into(), vec![]);
        s.insert("/ip/pool".into(), vec![]);
        s.insert("/ip/dhcp-server".into(), vec![]);
        s.insert("/ip/dhcp-server/network".into(), vec![]);
        s.insert("/ip/hotspot".into(), vec![]);
        s.insert("/ip/hotspot/profile".into(), vec![]);
        s.insert("/ip/hotspot/walled-garden/ip".into(), vec![]);
        s.insert("/ip/dns/static".into(), vec![]);
        s.insert("/ip/firewall/filter".into(), vec![]);
    }

    let api_state = state.clone();
    let api_server = tokio::spawn(async move {
        for _ in 0..3 {
            let (mut sock, _) = api_listener.accept().await.unwrap();
            let st = api_state.clone();
            tokio::spawn(async move {
                let mut next_id = 100usize;
                loop {
                    let words = match tokio::time::timeout(
                        Duration::from_secs(5),
                        read_mock_sentence(&mut sock),
                    )
                    .await
                    {
                        Ok(w) if !w.is_empty() => w,
                        _ => break,
                    };
                    let cmd = words[0].as_str();
                    if cmd == "/login" {
                        write_mock_sentence(&mut sock, &["!done"]).await;
                        continue;
                    }
                    if let Some(prefix) = cmd.strip_suffix("/print") {
                        let rows = st.lock().await.get(prefix).cloned().unwrap_or_default();
                        for row in rows {
                            let mut out = vec!["!re".to_string()];
                            for (k, v) in row {
                                out.push(format!("={}={}", k, v));
                            }
                            let refs: Vec<&str> = out.iter().map(String::as_str).collect();
                            write_mock_sentence(&mut sock, &refs).await;
                        }
                        write_mock_sentence(&mut sock, &["!done"]).await;
                    } else if let Some(prefix) = cmd.strip_suffix("/add") {
                        // RouterOS 6 rejects =comment= on these paths!
                        if matches!(
                            prefix,
                            "/interface/wireless/security-profiles"
                                | "/ip/pool"
                                | "/ip/dhcp-server"
                                | "/ip/hotspot/profile"
                                | "/ip/hotspot"
                        ) && words.iter().any(|w| w.starts_with("=comment="))
                        {
                            write_mock_sentence(
                                &mut sock,
                                &["!trap", "=message=unknown parameter comment"],
                            )
                            .await;
                            write_mock_sentence(&mut sock, &["!done"]).await;
                            continue;
                        }
                        next_id += 1;
                        let mut row = HashMap::new();
                        row.insert(".id".into(), format!("*{}", next_id));
                        for w in &words[1..] {
                            if let Some(rest) = w.strip_prefix('=') {
                                if let Some((k, v)) = rest.split_once('=') {
                                    row.insert(k.into(), v.into());
                                }
                            }
                        }
                        st.lock().await.entry(prefix.into()).or_default().push(row);
                        write_mock_sentence(&mut sock, &["!done"]).await;
                    } else if let Some(prefix) = cmd.strip_suffix("/set") {
                        if matches!(
                            prefix,
                            "/interface/wireless/security-profiles"
                                | "/ip/pool"
                                | "/ip/dhcp-server"
                                | "/ip/hotspot/profile"
                                | "/ip/hotspot"
                        ) && words.iter().any(|w| w.starts_with("=comment="))
                        {
                            write_mock_sentence(
                                &mut sock,
                                &["!trap", "=message=unknown parameter comment"],
                            )
                            .await;
                            write_mock_sentence(&mut sock, &["!done"]).await;
                            continue;
                        }
                        let id = words
                            .iter()
                            .find_map(|w| w.strip_prefix("=.id="))
                            .unwrap_or("");
                        if let Some(rows) = st.lock().await.get_mut(prefix) {
                            if let Some(row) = rows
                                .iter_mut()
                                .find(|r| r.get(".id").map(String::as_str) == Some(id))
                            {
                                for w in &words[1..] {
                                    if let Some(rest) = w.strip_prefix('=') {
                                        if let Some((k, v)) = rest.split_once('=') {
                                            if k != ".id" {
                                                row.insert(k.into(), v.into());
                                            }
                                        }
                                    }
                                }
                            }
                        }
                        write_mock_sentence(&mut sock, &["!done"]).await;
                    } else if let Some(prefix) = cmd.strip_suffix("/remove") {
                        let id = words
                            .iter()
                            .find_map(|w| w.strip_prefix("=.id="))
                            .unwrap_or("");
                        if let Some(rows) = st.lock().await.get_mut(prefix) {
                            rows.retain(|r| r.get(".id").map(String::as_str) != Some(id));
                        }
                        write_mock_sentence(&mut sock, &["!done"]).await;
                    } else {
                        write_mock_sentence(&mut sock, &["!done"]).await;
                    }
                }
            });
        }
    });

    // In-memory mock passive FTP server
    let ftp_files: Arc<Mutex<HashMap<String, Vec<u8>>>> = Arc::new(Mutex::new({
        let mut m = HashMap::new();
        m.insert("hotspot/login.html".into(), b"<html>QRIS</html>".to_vec());
        m
    }));
    let ftp_dirs: Arc<Mutex<Vec<String>>> = Arc::new(Mutex::new(vec![]));
    let ftp_files_srv = ftp_files.clone();
    let ftp_dirs_srv = ftp_dirs.clone();
    let ftp_server = tokio::spawn(async move {
        for _ in 0..2 {
            let (sock, _) = ftp_listener.accept().await.unwrap();
            let files = ftp_files_srv.clone();
            let dirs = ftp_dirs_srv.clone();
            tokio::spawn(async move {
                let (rh, mut wh) = sock.into_split();
                let mut reader = tokio::io::BufReader::new(rh);
                wh.write_all(b"220 Mock FTP Ready\r\n").await.unwrap();
                let mut data_listener: Option<TcpListener> = None;
                let mut line = String::new();
                loop {
                    line.clear();
                    if reader.read_line(&mut line).await.unwrap_or(0) == 0 {
                        break;
                    }
                    let trimmed = line.trim();
                    let (verb, arg) = trimmed.split_once(' ').unwrap_or((trimmed, ""));
                    match verb.to_ascii_uppercase().as_str() {
                        "USER" => wh.write_all(b"331 Password required\r\n").await.unwrap(),
                        "PASS" => wh.write_all(b"230 Logged in\r\n").await.unwrap(),
                        "TYPE" => wh.write_all(b"200 Binary mode\r\n").await.unwrap(),
                        "MKD" => {
                            dirs.lock().await.push(arg.to_string());
                            wh.write_all(b"257 Dir created\r\n").await.unwrap();
                        }
                        "PASV" => {
                            let dl = TcpListener::bind("127.0.0.1:0").await.unwrap();
                            let dp = dl.local_addr().unwrap().port();
                            let resp = format!(
                                "227 Entering Passive Mode (127,0,0,1,{},{}).\r\n",
                                dp >> 8,
                                dp & 0xff
                            );
                            data_listener = Some(dl);
                            wh.write_all(resp.as_bytes()).await.unwrap();
                        }
                        "STOR" => {
                            let dl = data_listener.take().unwrap();
                            let (mut ds, _) = dl.accept().await.unwrap();
                            wh.write_all(b"150 Opening data\r\n").await.unwrap();
                            let mut buf = Vec::new();
                            ds.read_to_end(&mut buf).await.unwrap();
                            files.lock().await.insert(arg.to_string(), buf);
                            wh.write_all(b"226 Transfer complete\r\n").await.unwrap();
                        }
                        "DELE" => {
                            files.lock().await.remove(arg);
                            wh.write_all(b"250 Deleted\r\n").await.unwrap();
                        }
                        "RMD" => {
                            dirs.lock().await.retain(|d| d != arg);
                            wh.write_all(b"250 Removed\r\n").await.unwrap();
                        }
                        "QUIT" => {
                            wh.write_all(b"221 Bye\r\n").await.unwrap();
                            break;
                        }
                        _ => wh.write_all(b"200 OK\r\n").await.unwrap(),
                    }
                }
            });
        }
    });

    let svc = MikrotikService::new("Toko Uji".to_string(), 8080);
    let apply_res = svc
        .apply_setup(&MikrotikApplyRequest {
            host: "127.0.0.1".into(),
            port: Some(api_port),
            ftp_port: Some(ftp_port),
            username: "eka".into(),
            password: "pw".into(),
            server_ip: "192.168.1.33".into(),
            server_port: Some(8080),
            add_walled_garden: true,
            add_dns_static: true,
            dns_name: Some("print.lokal".into()),
            make_dhcp_static: false,
            setup_mode: "virtual_ap".into(),
            virtual_ap_master_iface: Some("wlan1".into()),
            virtual_ap_ssid: Some("PRINT-TOKO".into()),
            virtual_ap_subnet: Some("192.168.201.0/24".into()),
            block_internet: true,
            login_html_mode: "none".into(),
            hotspot_html_dir: Some("hotspot".into()),
        })
        .await
        .unwrap();

    assert!(
        apply_res.steps.iter().all(|s| s.status != "failed"),
        "expected no failed steps, got: {:?}",
        apply_res.steps
    );

    // Verify dedicated files uploaded (redirecting to print.lokal, NOT raw IP!) and existing hotspot/login.html untouched!
    {
        let files = ftp_files.lock().await;
        assert_eq!(
            files.get("hotspot/login.html").map(Vec::as_slice),
            Some(b"<html>QRIS</html>".as_slice())
        );
        let vap_login = String::from_utf8_lossy(&files["hotspot-exadrop/login.html"]);
        assert!(
            vap_login.contains("http://print.lokal:8080/"),
            "expected domain-based redirect in login.html, got: {}",
            vap_login
        );
        assert!(files.contains_key("hotspot-exadrop/rlogin.html"));
    }
    // Verify RouterOS state created properly
    {
        let st = state.lock().await;
        assert!(st["/interface/wireless"]
            .iter()
            .any(|r| r.get("name").map(String::as_str) == Some(EXADROP_VAP_IFACE)));
        assert!(st["/interface/wireless/security-profiles"]
            .iter()
            .any(|r| r.get("name").map(String::as_str) == Some(EXADROP_VAP_SEC_PROFILE)));
        assert!(st["/ip/pool"]
            .iter()
            .any(|r| r.get("name").map(String::as_str) == Some(EXADROP_VAP_POOL)));
        assert!(st["/ip/dhcp-server"]
            .iter()
            .any(|r| r.get("name").map(String::as_str) == Some(EXADROP_VAP_DHCP)));
        let hs_prof = st["/ip/hotspot/profile"]
            .iter()
            .find(|r| r.get("name").map(String::as_str) == Some(EXADROP_VAP_HS_PROFILE))
            .expect("expected exadrop-hs-profile");
        assert_eq!(hs_prof.get("dns-name").map(String::as_str), Some(""));
        assert!(st["/ip/hotspot"]
            .iter()
            .any(|r| r.get("name").map(String::as_str) == Some(EXADROP_VAP_HS_SERVER)));
        let fw = &st["/ip/firewall/filter"];
        assert_eq!(fw.len(), 3);
        assert_eq!(fw[0].get("chain").map(String::as_str), Some("forward"));
        assert_eq!(fw[0].get("action").map(String::as_str), Some("accept"));
        assert_eq!(fw[1].get("chain").map(String::as_str), Some("forward"));
        assert_eq!(fw[1].get("action").map(String::as_str), Some("drop"));
        assert_eq!(fw[2].get("chain").map(String::as_str), Some("input"));
        assert_eq!(fw[2].get("action").map(String::as_str), Some("drop"));
        assert!(fw
            .iter()
            .all(|r| r.get("comment").map(String::as_str) == Some(EXADROP_VAP_COMMENT)));
        let wg = st["/ip/hotspot/walled-garden/ip"]
            .iter()
            .find(|r| r.get("dst-address").map(String::as_str) == Some("192.168.1.33"))
            .expect("expected ExaDrop walled garden rule");
        assert_eq!(
            wg.get("server").map(String::as_str),
            Some(EXADROP_VAP_HS_SERVER)
        );
    }

    // Test 1-click switch_server (NO FTP needed — RouterOS API only!)
    let sw_res = svc
        .switch_server(&MikrotikSwitchServerRequest {
            host: "127.0.0.1".into(),
            port: Some(api_port),
            username: "eka".into(),
            password: "pw".into(),
            server_ip: "192.168.1.35".into(),
            server_port: Some(8080),
            dns_name: Some("print.lokal".into()),
            make_dhcp_static: false,
        })
        .await
        .unwrap();
    assert!(
        sw_res.steps.iter().all(|s| s.status != "failed"),
        "expected no failed switch steps, got: {:?}",
        sw_res.steps
    );
    assert_eq!(sw_res.exadrop_url, "http://print.lokal:8080");
    {
        let st = state.lock().await;
        assert_eq!(
            st["/ip/dns/static"][0].get("address").map(String::as_str),
            Some("192.168.1.35")
        );
        assert_eq!(
            st["/ip/hotspot/walled-garden/ip"][0]
                .get("dst-address")
                .map(String::as_str),
            Some("192.168.1.35")
        );
        let allow_fw = st["/ip/firewall/filter"]
            .iter()
            .find(|r| r.get("action").map(String::as_str) == Some("accept"))
            .unwrap();
        assert_eq!(
            allow_fw.get("dst-address").map(String::as_str),
            Some("192.168.1.35")
        );
    }

    // Now test 1-click rollback removal
    let rm_res = svc
        .remove_virtual_ap(&MikrotikRemoveVirtualApRequest {
            host: "127.0.0.1".into(),
            port: Some(api_port),
            ftp_port: Some(ftp_port),
            username: "eka".into(),
            password: "pw".into(),
            hotspot_html_dir: Some("hotspot".into()),
        })
        .await
        .unwrap();
    assert!(
        rm_res.steps.iter().all(|s| s.status != "failed"),
        "expected no failed removal steps, got: {:?}",
        rm_res.steps
    );

    {
        let st = state.lock().await;
        // Original wlan1 remains intact!
        assert_eq!(st["/interface/wireless"].len(), 1);
        assert_eq!(
            st["/interface/wireless"][0].get("name").map(String::as_str),
            Some("wlan1")
        );
        assert!(st["/interface/wireless/security-profiles"].is_empty());
        assert!(st["/ip/address"].is_empty());
        assert!(st["/ip/pool"].is_empty());
        assert!(st["/ip/dhcp-server"].is_empty());
        assert!(st["/ip/dhcp-server/network"].is_empty());
        assert!(st["/ip/hotspot/profile"].is_empty());
        assert!(st["/ip/hotspot"].is_empty());
        assert!(st["/ip/firewall/filter"].is_empty());
    }
    {
        let files = ftp_files.lock().await;
        assert_eq!(
            files.get("hotspot/login.html").map(Vec::as_slice),
            Some(b"<html>QRIS</html>".as_slice())
        );
        assert!(!files.contains_key("hotspot-exadrop/login.html"));
        assert!(!files.contains_key("hotspot-exadrop/rlogin.html"));
    }

    let _ = api_server.await;
    let _ = ftp_server.await;
}

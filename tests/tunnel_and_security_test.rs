use axum::{
    body::{to_bytes, Body},
    http::{header, Request, StatusCode},
};
use exadrop::{
    build_app_full,
    config::AppConfig,
    database::sqlite::{create_sqlite_pool, revert_last_migration, run_migrations},
    modules::{
        print_queue::{service::PrintQueueService, storage::StorageManager},
        tunnel::{
            process::parse_trycloudflare_url,
            service::{build_wifi_qr_payload, TunnelService},
        },
    },
    pkg::{
        realtime::RealtimeHub,
        security::{
            extract_cookie, extract_real_client_ip, hash_pin, is_direct_loopback_request,
            is_public_tunnel_request, UploadRateLimiter, CASHIER_COOKIE_NAME,
        },
    },
};
use serde_json::Value;
use std::{net::SocketAddr, sync::Arc, time::Duration};
use tempfile::TempDir;
use tower::ServiceExt;

fn make_test_config(tmp: &TempDir) -> AppConfig {
    let db_path = tmp
        .path()
        .join("test.db")
        .to_string_lossy()
        .replace('\\', "/");
    AppConfig {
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
        shop_name: "ExaDrop Print Center".to_string(),
        storage_dir: tmp.path().join("uploads").to_string_lossy().to_string(),
        max_file_size_mb: 2,
        max_files_per_upload: 5,
        auto_cleanup_enabled: false,
        auto_cleanup_hours: 24,
        auto_cleanup_interval_minutes: 30,
        public_host_hint: Some("http://192.168.1.10:8080".to_string()),
    }
}

fn multipart_body(boundary: &str, customer_name: &str, filename: &str, bytes: &[u8]) -> Vec<u8> {
    let mut body = Vec::new();
    body.extend_from_slice(
        format!(
            "--{b}\r\nContent-Disposition: form-data; name=\"customer_name\"\r\n\r\n{name}\r\n",
            b = boundary,
            name = customer_name
        )
        .as_bytes(),
    );
    body.extend_from_slice(
        format!(
            "--{b}\r\nContent-Disposition: form-data; name=\"files\"; filename=\"{fname}\"\r\nContent-Type: text/plain\r\n\r\n",
            b = boundary,
            fname = filename
        )
        .as_bytes(),
    );
    body.extend_from_slice(bytes);
    body.extend_from_slice(format!("\r\n--{b}--\r\n", b = boundary).as_bytes());
    body
}

#[test]
fn test_build_wifi_qr_payload_escaping() {
    assert_eq!(
        build_wifi_qr_payload("PRINT-EXADROP", None),
        "WIFI:T:nopass;S:PRINT-EXADROP;;"
    );
    assert_eq!(
        build_wifi_qr_payload("Toko;A:B,C", Some("pw;1:2")),
        "WIFI:T:WPA;S:Toko\\;A\\:B\\,C;P:pw\\;1\\:2;;"
    );
    assert_eq!(
        build_wifi_qr_payload("   ", Some("  ")),
        "WIFI:T:nopass;S:PRINT-EXADROP;;"
    );
}

#[test]
fn test_parse_trycloudflare_url_variants() {
    assert_eq!(
        parse_trycloudflare_url(
            "2026-12-20T06:00:00Z INF |  https://cool-print-shop.trycloudflare.com  |"
        ),
        Some("https://cool-print-shop.trycloudflare.com".to_string())
    );
    assert_eq!(
        parse_trycloudflare_url("Visit https://abc-123.trycloudflare.com/ for access."),
        Some("https://abc-123.trycloudflare.com".to_string())
    );
    assert_eq!(parse_trycloudflare_url("https://example.com"), None);
    assert_eq!(parse_trycloudflare_url("https://.trycloudflare.com"), None);
}

#[test]
fn test_security_ip_and_proxy_detection() {
    let mut headers = axum::http::HeaderMap::new();
    let loopback: SocketAddr = "127.0.0.1:50000".parse().unwrap();
    let lan: SocketAddr = "192.168.1.50:50000".parse().unwrap();
    let public: SocketAddr = "203.0.113.9:50000".parse().unwrap();

    assert!(is_direct_loopback_request(&headers, Some(loopback)));
    assert!(!is_public_tunnel_request(&headers, Some(loopback)));

    assert!(!is_direct_loopback_request(&headers, Some(lan)));
    assert!(!is_public_tunnel_request(&headers, Some(lan)));

    assert!(!is_direct_loopback_request(&headers, Some(public)));
    assert!(is_public_tunnel_request(&headers, Some(public)));

    headers.insert("cf-connecting-ip", "198.51.100.7".parse().unwrap());
    assert!(!is_direct_loopback_request(&headers, Some(loopback)));
    assert!(is_public_tunnel_request(&headers, Some(loopback)));
    assert_eq!(
        extract_real_client_ip(&headers, Some(loopback)).as_deref(),
        Some("198.51.100.7")
    );
}

#[tokio::test]
async fn test_app_settings_reversible_migration() {
    let tmp = TempDir::new().unwrap();
    let cfg = make_test_config(&tmp);
    let pool = create_sqlite_pool(&cfg.database_url).await.unwrap();
    run_migrations(&pool).await.unwrap();

    let exists: (i64,) = sqlx::query_as(
        "SELECT COUNT(*) FROM sqlite_master WHERE type='table' AND name='app_settings'",
    )
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(exists.0, 1);

    revert_last_migration(&pool).await.unwrap();
    let after_down: (i64,) = sqlx::query_as(
        "SELECT COUNT(*) FROM sqlite_master WHERE type='table' AND name='app_settings'",
    )
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(after_down.0, 0);

    run_migrations(&pool).await.unwrap();
    let after_up: (i64,) = sqlx::query_as(
        "SELECT COUNT(*) FROM sqlite_master WHERE type='table' AND name='app_settings'",
    )
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(after_up.0, 1);
}

#[tokio::test]
async fn test_tunnel_settings_masking_qr_security_guard_pin_and_open_upload() {
    let tmp = TempDir::new().unwrap();
    let cfg = make_test_config(&tmp);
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
    let limiter = UploadRateLimiter::new(5, Duration::from_secs(60));
    let app = build_app_full(cfg, pool, hub, print_svc, Some(tunnel_svc), limiter);

    // 1. Save tunnel settings locally with secret token & remote PIN (no access code needed)
    let secret_token = "eyJhbGciOiJSUzI1NiIsInR5cCI6IkpXVCJ9.SUPER_SECRET_TOKEN";
    let resp = app
        .clone()
        .oneshot(
            Request::builder()
                .method("PUT")
                .uri("/api/v1/tunnel/settings")
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(
                    serde_json::json!({
                        "tunnel_mode": "cloudflare_named",
                        "tunnel_token": secret_token,
                        "tunnel_custom_url": "https://print.tokoku.com",
                        "tunnel_auto_start": true,
                        "remote_dashboard_pin": "2468"
                    })
                    .to_string(),
                ))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
    let raw = String::from_utf8(
        to_bytes(resp.into_body(), usize::MAX)
            .await
            .unwrap()
            .to_vec(),
    )
    .unwrap();
    assert!(
        !raw.contains(secret_token),
        "raw tunnel token must never leak in API response"
    );
    assert!(
        !raw.contains(&hash_pin("2468")),
        "PIN hash must never leak in API response"
    );
    let json: Value = serde_json::from_str(&raw).unwrap();
    assert_eq!(json["data"]["settings"]["has_tunnel_token"], true);
    assert_eq!(json["data"]["settings"]["has_remote_dashboard_pin"], true);

    // 2. Offline SVG QR code endpoint works locally
    let qr_resp = app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/api/v1/tunnel/qr?target=lan")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(qr_resp.status(), StatusCode::OK);
    assert!(qr_resp
        .headers()
        .get(header::CONTENT_TYPE)
        .unwrap()
        .to_str()
        .unwrap()
        .contains("image/svg+xml"));
    let svg_text = String::from_utf8(
        to_bytes(qr_resp.into_body(), usize::MAX)
            .await
            .unwrap()
            .to_vec(),
    )
    .unwrap();
    assert!(svg_text.contains("<svg"));

    // 2b. Offline Wi-Fi auto-connect QR and domain (print.lokal) QR endpoints work locally
    for qr_uri in [
        "/api/v1/tunnel/qr?target=wifi&ssid=PRINT-EXADROP",
        "/api/v1/tunnel/qr?target=domain&text=http%3A%2F%2Fprint.lokal%3A8080",
    ] {
        let r = app
            .clone()
            .oneshot(Request::builder().uri(qr_uri).body(Body::empty()).unwrap())
            .await
            .unwrap();
        assert_eq!(r.status(), StatusCode::OK, "{} must be 200 OK", qr_uri);
        let body =
            String::from_utf8(to_bytes(r.into_body(), usize::MAX).await.unwrap().to_vec()).unwrap();
        assert!(body.contains("<svg"), "{} must return SVG", qr_uri);
    }

    // 3. Public tunnel requests (CF-Connecting-IP):
    // - / and /config are allowed
    let r = app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/")
                .header("cf-connecting-ip", "203.0.113.10")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(r.status(), StatusCode::OK);

    // - /dashboard returns 401 PIN unlock page when remote PIN is configured
    let r = app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/dashboard")
                .header("cf-connecting-ip", "203.0.113.10")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(r.status(), StatusCode::UNAUTHORIZED);

    // - /api/v1/print-queue/jobs & /api/v1/tunnel/status are blocked without cookie
    for blocked in ["/api/v1/print-queue/jobs", "/api/v1/tunnel/status"] {
        let r = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri(blocked)
                    .header("cf-connecting-ip", "203.0.113.10")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(
            r.status(),
            StatusCode::FORBIDDEN,
            "{} should be blocked",
            blocked
        );
        let j: Value =
            serde_json::from_slice(&to_bytes(r.into_body(), usize::MAX).await.unwrap()).unwrap();
        assert_eq!(j["code"], "LOCAL_ACCESS_ONLY");
    }

    // 4. Open public upload succeeds immediately without any access code -> 201 Created
    let boundary = "----TunnelSecBoundary";
    let ok_upload = multipart_body(boundary, "Budi", "doc.txt", b"hello");
    let r = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/v1/print-queue/uploads")
                .header("cf-connecting-ip", "203.0.113.10")
                .header(
                    header::CONTENT_TYPE,
                    format!("multipart/form-data; boundary={}", boundary),
                )
                .body(Body::from(ok_upload))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(r.status(), StatusCode::CREATED);
    let created: Value =
        serde_json::from_slice(&to_bytes(r.into_body(), usize::MAX).await.unwrap()).unwrap();
    let job_id = created["data"]["id"].as_str().unwrap().to_string();

    // 5. Remote PIN unlock -> cookie allows /dashboard and /jobs, but open-folder STILL blocked!
    let unlock = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/v1/tunnel/unlock")
                .header("cf-connecting-ip", "203.0.113.11")
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(r#"{"pin":"2468"}"#))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(unlock.status(), StatusCode::OK);
    let set_cookie = unlock
        .headers()
        .get(header::SET_COOKIE)
        .unwrap()
        .to_str()
        .unwrap()
        .to_string();
    assert!(set_cookie.starts_with(&format!("{}=", CASHIER_COOKIE_NAME)));
    let cookie_pair = set_cookie.split(';').next().unwrap().to_string();

    let mut hdrs = axum::http::HeaderMap::new();
    hdrs.insert(header::COOKIE, cookie_pair.parse().unwrap());
    assert!(extract_cookie(&hdrs, CASHIER_COOKIE_NAME).is_some());

    let jobs_ok = app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/api/v1/print-queue/jobs")
                .header("cf-connecting-ip", "203.0.113.11")
                .header(header::COOKIE, &cookie_pair)
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(jobs_ok.status(), StatusCode::OK);

    let explorer_still_blocked = app
        .oneshot(
            Request::builder()
                .method("POST")
                .uri(format!("/api/v1/print-queue/jobs/{}/open-folder", job_id))
                .header("cf-connecting-ip", "203.0.113.11")
                .header(header::COOKIE, &cookie_pair)
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(explorer_still_blocked.status(), StatusCode::FORBIDDEN);
}

#[tokio::test]
async fn test_upload_rate_limiter_enforces_quota() {
    let limiter = UploadRateLimiter::new(2, Duration::from_secs(60));
    assert!(limiter.check_and_record("ip1").await.is_ok());
    assert!(limiter.check_and_record("ip1").await.is_ok());
    assert!(limiter.check_and_record("ip1").await.is_err());
    // Different IP stays allowed
    assert!(limiter.check_and_record("ip2").await.is_ok());
}

#[tokio::test]
async fn test_wifi_lan_client_is_strictly_isolated_from_cashier_dashboard_and_apis() {
    use axum::extract::ConnectInfo;

    let tmp = TempDir::new().unwrap();
    let cfg = make_test_config(&tmp);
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
        "http://192.168.2.13:8080".to_string(),
    ));
    let limiter = UploadRateLimiter::new(10, Duration::from_secs(60));
    let app = build_app_full(cfg, pool, hub, print_svc, Some(tunnel_svc), limiter);

    let wifi_peer: SocketAddr = "192.168.201.250:54321".parse().unwrap();
    let router_peer: SocketAddr = "192.168.2.2:54321".parse().unwrap();
    let loopback_peer: SocketAddr = "127.0.0.1:54321".parse().unwrap();

    let make_req = |method: &str, uri: &str, peer: SocketAddr| {
        let mut req = Request::builder()
            .method(method)
            .uri(uri)
            .body(Body::empty())
            .unwrap();
        req.extensions_mut().insert(ConnectInfo(peer));
        req
    };

    // 1. Customer upload page works from Wi-Fi and contains NO dashboard link
    let home = app
        .clone()
        .oneshot(make_req("GET", "/", wifi_peer))
        .await
        .unwrap();
    assert_eq!(home.status(), StatusCode::OK);
    let home_html = String::from_utf8(
        to_bytes(home.into_body(), usize::MAX)
            .await
            .unwrap()
            .to_vec(),
    )
    .unwrap();
    assert!(
        !home_html.contains("href=\"/dashboard\""),
        "customer page must not expose /dashboard link"
    );

    // 2. Public config and upload succeed from Wi-Fi
    let cfg_resp = app
        .clone()
        .oneshot(make_req("GET", "/api/v1/print-queue/config", wifi_peer))
        .await
        .unwrap();
    assert_eq!(cfg_resp.status(), StatusCode::OK);

    let boundary = "----WifiIsoBoundary";
    let mut upload_req = Request::builder()
        .method("POST")
        .uri("/api/v1/print-queue/uploads")
        .header(
            header::CONTENT_TYPE,
            format!("multipart/form-data; boundary={}", boundary),
        )
        .body(Body::from(multipart_body(
            boundary,
            "Pelanggan",
            "nota.txt",
            b"print me",
        )))
        .unwrap();
    upload_req.extensions_mut().insert(ConnectInfo(wifi_peer));
    let up_resp = app.clone().oneshot(upload_req).await.unwrap();
    assert_eq!(up_resp.status(), StatusCode::CREATED);
    let created: Value =
        serde_json::from_slice(&to_bytes(up_resp.into_body(), usize::MAX).await.unwrap()).unwrap();
    let job_id = created["data"]["id"].as_str().unwrap().to_string();

    // 3. ALL cashier/admin/mikrotik/tunnel/realtime routes return 403 for Wi-Fi AND LAN peers!
    for peer in [wifi_peer, router_peer] {
        for (method, uri) in [
            ("GET", "/dashboard"),
            ("GET", "/kasir"),
            ("GET", "/admin"),
            ("GET", "/poster-qr"),
            ("GET", "/api/v1/print-queue/jobs"),
            ("GET", "/api/v1/print-queue/mikrotik-guide"),
            ("POST", "/api/v1/print-queue/cleanup/completed"),
            ("GET", "/api/v1/realtime/sse"),
            ("GET", "/api/v1/tunnel/status"),
            ("GET", "/api/v1/mikrotik/discover"),
        ] {
            let r = app
                .clone()
                .oneshot(make_req(method, uri, peer))
                .await
                .unwrap();
            assert_eq!(
                r.status(),
                StatusCode::FORBIDDEN,
                "{} {} MUST be blocked from peer {}",
                method,
                uri,
                peer
            );
        }
    }

    // 4. Direct loopback (cashier PC itself) works normally
    for uri in ["/dashboard", "/api/v1/print-queue/jobs"] {
        let r = app
            .clone()
            .oneshot(make_req("GET", uri, loopback_peer))
            .await
            .unwrap();
        assert_eq!(
            r.status(),
            StatusCode::OK,
            "{} must work on loopback cashier PC",
            uri
        );
    }

    // 5. Configure PIN from loopback: Wi-Fi gets 401 -> unlock -> /dashboard & /jobs allowed,
    //    but /mikrotik/discover and /open-folder STILL strictly 403!
    let mut set_pin_req = Request::builder()
        .method("PUT")
        .uri("/api/v1/tunnel/settings")
        .header(header::CONTENT_TYPE, "application/json")
        .body(Body::from(
            r#"{"tunnel_mode":"off","remote_dashboard_pin":"4321"}"#,
        ))
        .unwrap();
    set_pin_req
        .extensions_mut()
        .insert(ConnectInfo(loopback_peer));
    assert_eq!(
        app.clone().oneshot(set_pin_req).await.unwrap().status(),
        StatusCode::OK
    );

    let dash_unauth = app
        .clone()
        .oneshot(make_req("GET", "/dashboard", wifi_peer))
        .await
        .unwrap();
    assert_eq!(dash_unauth.status(), StatusCode::UNAUTHORIZED);

    let mut unlock_req = Request::builder()
        .method("POST")
        .uri("/api/v1/tunnel/unlock")
        .header(header::CONTENT_TYPE, "application/json")
        .body(Body::from(r#"{"pin":"4321"}"#))
        .unwrap();
    unlock_req.extensions_mut().insert(ConnectInfo(wifi_peer));
    let unlock = app.clone().oneshot(unlock_req).await.unwrap();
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

    for uri in ["/dashboard", "/api/v1/print-queue/jobs"] {
        let mut r = make_req("GET", uri, wifi_peer);
        r.headers_mut()
            .insert(header::COOKIE, cookie_pair.parse().unwrap());
        assert_eq!(
            app.clone().oneshot(r).await.unwrap().status(),
            StatusCode::OK
        );
    }

    for (method, uri) in [
        ("GET", "/api/v1/mikrotik/discover"),
        (
            "POST",
            &format!("/api/v1/print-queue/jobs/{}/open-folder", job_id) as &str,
        ),
    ] {
        let mut r = make_req(method, uri, wifi_peer);
        r.headers_mut()
            .insert(header::COOKIE, cookie_pair.parse().unwrap());
        assert_eq!(
            app.clone().oneshot(r).await.unwrap().status(),
            StatusCode::FORBIDDEN,
            "{} {} must stay forbidden on Wi-Fi even with PIN cookie",
            method,
            uri
        );
    }
}

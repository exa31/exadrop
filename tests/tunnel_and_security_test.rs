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
        tunnel::{process::parse_trycloudflare_url, service::TunnelService},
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

fn multipart_body(
    boundary: &str,
    customer_name: &str,
    access_code: Option<&str>,
    filename: &str,
    bytes: &[u8],
) -> Vec<u8> {
    let mut body = Vec::new();
    body.extend_from_slice(
        format!(
            "--{b}\r\nContent-Disposition: form-data; name=\"customer_name\"\r\n\r\n{name}\r\n",
            b = boundary,
            name = customer_name
        )
        .as_bytes(),
    );
    if let Some(code) = access_code {
        body.extend_from_slice(
            format!(
                "--{b}\r\nContent-Disposition: form-data; name=\"access_code\"\r\n\r\n{code}\r\n",
                b = boundary,
                code = code
            )
            .as_bytes(),
        );
    }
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
async fn test_tunnel_settings_masking_qr_security_guard_pin_and_access_code() {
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

    // 1. Save tunnel settings locally with secret token, access code & remote PIN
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
                        "upload_access_code": "KOPI123",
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
    assert_eq!(json["data"]["settings"]["upload_access_code_enabled"], true);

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

    // 4. Upload with wrong/missing access_code -> 403 INVALID_UPLOAD_CODE
    let boundary = "----TunnelSecBoundary";
    let bad_upload = multipart_body(boundary, "Budi", Some("SALAH"), "doc.txt", b"data");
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
                .body(Body::from(bad_upload))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(r.status(), StatusCode::FORBIDDEN);
    let j: Value =
        serde_json::from_slice(&to_bytes(r.into_body(), usize::MAX).await.unwrap()).unwrap();
    assert_eq!(j["code"], "INVALID_UPLOAD_CODE");

    // 5. Upload with correct access_code -> 201 Created
    let ok_upload = multipart_body(boundary, "Budi", Some("KOPI123"), "doc.txt", b"hello");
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

    // 6. Remote PIN unlock -> cookie allows /dashboard and /jobs, but open-folder STILL blocked!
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

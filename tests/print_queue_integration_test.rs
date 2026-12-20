use axum::{
    body::{to_bytes, Body},
    http::{header, Request, StatusCode},
};
use exadrop::{
    build_app_with_service,
    config::AppConfig,
    database::sqlite::{create_sqlite_pool, revert_migration, run_migrations},
    modules::print_queue::{
        dto::RealtimeQueueEvent, service::PrintQueueService, storage::StorageManager,
    },
    pkg::realtime::RealtimeHub,
};
use serde_json::Value;
use std::{collections::HashSet, sync::Arc};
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
        port: 0,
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
        max_file_size_mb: 1,
        max_files_per_upload: 3,
        auto_cleanup_enabled: false,
        auto_cleanup_hours: 24,
        auto_cleanup_interval_minutes: 30,
        public_host_hint: None,
    }
}

fn multipart_request_body(
    boundary: &str,
    customer_name: &str,
    files: &[(&str, &str, &[u8])],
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
    for (fname, ctype, data) in files {
        body.extend_from_slice(
            format!(
                "--{b}\r\nContent-Disposition: form-data; name=\"files\"; filename=\"{fname}\"\r\nContent-Type: {ct}\r\n\r\n",
                b = boundary,
                fname = fname,
                ct = ctype
            )
            .as_bytes(),
        );
        body.extend_from_slice(data);
        body.extend_from_slice(b"\r\n");
    }
    body.extend_from_slice(format!("--{b}--\r\n", b = boundary).as_bytes());
    body
}

#[tokio::test]
async fn test_sqlite_reversible_migrations_up_down_up() {
    let tmp = TempDir::new().unwrap();
    let cfg = make_test_config(&tmp);
    let pool = create_sqlite_pool(&cfg.database_url).await.unwrap();

    run_migrations(&pool).await.unwrap();
    let count: (i64,) = sqlx::query_as(
        "SELECT COUNT(*) FROM sqlite_master WHERE type = 'table' AND name IN ('print_jobs', 'print_files')",
    )
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(count.0, 2);

    revert_migration(&pool, 0).await.unwrap();
    let count_after_down: (i64,) = sqlx::query_as(
        "SELECT COUNT(*) FROM sqlite_master WHERE type = 'table' AND name IN ('print_jobs', 'print_files')",
    )
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(count_after_down.0, 0);

    run_migrations(&pool).await.unwrap();
    let count_reapplied: (i64,) = sqlx::query_as(
        "SELECT COUNT(*) FROM sqlite_master WHERE type = 'table' AND name IN ('print_jobs', 'print_files')",
    )
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(count_reapplied.0, 2);
}

#[tokio::test]
async fn test_offline_assets_and_captive_portal_redirects() {
    let tmp = TempDir::new().unwrap();
    let cfg = make_test_config(&tmp);
    let pool = create_sqlite_pool(&cfg.database_url).await.unwrap();
    run_migrations(&pool).await.unwrap();
    let hub = Arc::new(RealtimeHub::default());
    let storage = Arc::new(StorageManager::new(&cfg.storage_dir).unwrap());
    let service = Arc::new(PrintQueueService::with_default_repo(
        pool.clone(),
        storage,
        hub.clone(),
        cfg.clone(),
    ));
    let app = build_app_with_service(cfg, pool, hub, service);

    for path in [
        "/",
        "/dashboard",
        "/kasir",
        "/admin",
        "/assets/logo.svg",
        "/favicon.ico",
        "/assets/css/common.css",
        "/assets/css/customer.css",
        "/assets/css/dashboard.css",
        "/assets/js/customer.js",
        "/assets/js/dashboard.js",
    ] {
        let resp = app
            .clone()
            .oneshot(Request::builder().uri(path).body(Body::empty()).unwrap())
            .await
            .unwrap();
        assert_eq!(resp.status(), StatusCode::OK, "asset {} must be 200", path);
        let text = String::from_utf8(
            to_bytes(resp.into_body(), usize::MAX)
                .await
                .unwrap()
                .to_vec(),
        )
        .unwrap();
        let lower = text.to_ascii_lowercase();
        assert!(
            !lower.contains("src=\"https://")
                && !lower.contains("href=\"https://")
                && !lower.contains("url(https://")
                && !lower.contains("http://cdn"),
            "asset {} must not load external CDN resources",
            path
        );
        if path == "/dashboard" {
            assert!(
                text.contains(&format!(
                    "/assets/js/dashboard.js?v={}",
                    env!("CARGO_PKG_VERSION")
                )),
                "/dashboard must inject versioned cache-busting asset URLs"
            );
        }
    }

    let js_resp = app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/assets/js/dashboard.js")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(
        js_resp
            .headers()
            .get(axum::http::header::CACHE_CONTROL)
            .and_then(|v| v.to_str().ok()),
        Some("no-cache, must-revalidate")
    );

    for probe in [
        "/generate_204",
        "/hotspot-detect.html",
        "/connecttest.txt",
        "/ncsi.txt",
    ] {
        let resp = app
            .clone()
            .oneshot(Request::builder().uri(probe).body(Body::empty()).unwrap())
            .await
            .unwrap();
        assert!(
            resp.status().is_redirection(),
            "probe {} should redirect to portal",
            probe
        );
        assert_eq!(resp.headers().get(header::LOCATION).unwrap(), "/");
    }
}

#[tokio::test]
async fn test_upload_validations_and_full_print_job_lifecycle() {
    let tmp = TempDir::new().unwrap();
    let cfg = make_test_config(&tmp);
    let pool = create_sqlite_pool(&cfg.database_url).await.unwrap();
    run_migrations(&pool).await.unwrap();
    let hub = Arc::new(RealtimeHub::default());
    let mut rx = hub.subscribe();
    let storage = Arc::new(StorageManager::new(&cfg.storage_dir).unwrap());
    let service = Arc::new(PrintQueueService::with_default_repo(
        pool.clone(),
        storage.clone(),
        hub.clone(),
        cfg.clone(),
    ));
    let app = build_app_with_service(cfg, pool, hub, service);
    let boundary = "----ExaDropBoundary123";

    // 1. Empty upload -> NO_FILES_UPLOADED
    let empty_body = multipart_request_body(boundary, "NoFile", &[]);
    let resp = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/v1/print-queue/uploads")
                .header(
                    header::CONTENT_TYPE,
                    format!("multipart/form-data; boundary={}", boundary),
                )
                .body(Body::from(empty_body))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::BAD_REQUEST);
    let body: Value =
        serde_json::from_slice(&to_bytes(resp.into_body(), usize::MAX).await.unwrap()).unwrap();
    assert_eq!(body["code"], "NO_FILES_UPLOADED");

    // 2. Oversized file (> 1 MB) -> FILE_TOO_LARGE
    let big = vec![b'z'; 1024 * 1024 + 50];
    let big_body =
        multipart_request_body(boundary, "TooBig", &[("huge.pdf", "application/pdf", &big)]);
    let resp = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/v1/print-queue/uploads")
                .header(
                    header::CONTENT_TYPE,
                    format!("multipart/form-data; boundary={}", boundary),
                )
                .body(Body::from(big_body))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::BAD_REQUEST);
    let body: Value =
        serde_json::from_slice(&to_bytes(resp.into_body(), usize::MAX).await.unwrap()).unwrap();
    assert_eq!(body["code"], "FILE_TOO_LARGE");

    // 3. Too many files (> 3) -> TOO_MANY_FILES
    let many_body = multipart_request_body(
        boundary,
        "Many",
        &[
            ("a.txt", "text/plain", b"1"),
            ("b.txt", "text/plain", b"2"),
            ("c.txt", "text/plain", b"3"),
            ("d.txt", "text/plain", b"4"),
        ],
    );
    let resp = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/v1/print-queue/uploads")
                .header(
                    header::CONTENT_TYPE,
                    format!("multipart/form-data; boundary={}", boundary),
                )
                .body(Body::from(many_body))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::BAD_REQUEST);
    let body: Value =
        serde_json::from_slice(&to_bytes(resp.into_body(), usize::MAX).await.unwrap()).unwrap();
    assert_eq!(body["code"], "TOO_MANY_FILES");

    // 4. Valid multi-file batch (PDF + SVG for XSS preview check)
    let pdf_bytes = b"%PDF-1.4 exadrop test";
    let svg_bytes = b"<svg xmlns='http://www.w3.org/2000/svg'><script>alert(1)</script></svg>";
    let ok_body = multipart_request_body(
        boundary,
        "Budi - 2 lembar",
        &[
            ("../../skripsi_budi.pdf", "application/pdf", pdf_bytes),
            ("diagram.svg", "image/svg+xml", svg_bytes),
        ],
    );
    let resp = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/v1/print-queue/uploads")
                .header(
                    header::CONTENT_TYPE,
                    format!("multipart/form-data; boundary={}", boundary),
                )
                .body(Body::from(ok_body))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::CREATED);
    let created: Value =
        serde_json::from_slice(&to_bytes(resp.into_body(), usize::MAX).await.unwrap()).unwrap();
    let job_id = created["data"]["id"].as_str().unwrap().to_string();
    assert_eq!(created["data"]["queue_code"], "#01");
    assert_eq!(created["data"]["total_files"], 2);

    let files = created["data"]["files"].as_array().unwrap();
    let pdf_file = files
        .iter()
        .find(|f| f["original_name"] == "skripsi_budi.pdf")
        .unwrap();
    let svg_file = files
        .iter()
        .find(|f| f["original_name"] == "diagram.svg")
        .unwrap();
    assert_eq!(pdf_file["is_previewable"], true);
    assert_eq!(svg_file["is_previewable"], false);

    let evt_raw = rx.try_recv().unwrap();
    let evt: RealtimeQueueEvent = serde_json::from_str(&evt_raw).unwrap();
    assert!(matches!(evt, RealtimeQueueEvent::JobCreated { .. }));

    // 5. Filter & search
    let list_resp = app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/api/v1/print-queue/jobs?status=pending&q=skripsi")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(list_resp.status(), StatusCode::OK);
    let listed: Value =
        serde_json::from_slice(&to_bytes(list_resp.into_body(), usize::MAX).await.unwrap())
            .unwrap();
    assert_eq!(listed["data"]["jobs"].as_array().unwrap().len(), 1);
    assert_eq!(listed["data"]["stats"]["pending_count"], 1);

    // 6. Preview PDF (inline) vs SVG (forced attachment for XSS safety)
    let pdf_prev = app
        .clone()
        .oneshot(
            Request::builder()
                .uri(pdf_file["preview_url"].as_str().unwrap())
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(pdf_prev.status(), StatusCode::OK);
    assert_eq!(
        pdf_prev
            .headers()
            .get(header::X_CONTENT_TYPE_OPTIONS)
            .unwrap(),
        "nosniff"
    );
    assert!(pdf_prev
        .headers()
        .get(header::CONTENT_DISPOSITION)
        .unwrap()
        .to_str()
        .unwrap()
        .starts_with("inline;"));
    assert_eq!(
        &to_bytes(pdf_prev.into_body(), usize::MAX).await.unwrap()[..],
        pdf_bytes
    );

    let svg_prev = app
        .clone()
        .oneshot(
            Request::builder()
                .uri(svg_file["preview_url"].as_str().unwrap())
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(svg_prev.status(), StatusCode::OK);
    assert_eq!(
        svg_prev
            .headers()
            .get(header::X_CONTENT_TYPE_OPTIONS)
            .unwrap(),
        "nosniff"
    );
    assert!(svg_prev
        .headers()
        .get(header::CONTENT_DISPOSITION)
        .unwrap()
        .to_str()
        .unwrap()
        .starts_with("attachment;"));

    // 7. Status transition pending -> printing -> completed
    let resp = app
        .clone()
        .oneshot(
            Request::builder()
                .method("PATCH")
                .uri(format!("/api/v1/print-queue/jobs/{}/status", job_id))
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(r#"{"status":"printing"}"#))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::OK);

    let resp = app
        .clone()
        .oneshot(
            Request::builder()
                .method("PATCH")
                .uri(format!("/api/v1/print-queue/jobs/{}/status", job_id))
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(r#"{"status":"completed"}"#))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
    let completed: Value =
        serde_json::from_slice(&to_bytes(resp.into_body(), usize::MAX).await.unwrap()).unwrap();
    assert!(completed["data"]["completed_at"].is_string());

    // 8. Cleanup completed removes DB row + disk files
    let clean_resp = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/v1/print-queue/cleanup/completed")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(clean_resp.status(), StatusCode::OK);
    let cleaned: Value =
        serde_json::from_slice(&to_bytes(clean_resp.into_body(), usize::MAX).await.unwrap())
            .unwrap();
    assert_eq!(cleaned["data"]["deleted_jobs"], 1);
    assert_eq!(cleaned["data"]["deleted_files"], 2);

    let missing = app
        .oneshot(
            Request::builder()
                .uri(format!("/api/v1/print-queue/jobs/{}", job_id))
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(missing.status(), StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn test_concurrent_uploads_produce_unique_sequential_queue_codes() {
    let tmp = TempDir::new().unwrap();
    let cfg = make_test_config(&tmp);
    let pool = create_sqlite_pool(&cfg.database_url).await.unwrap();
    run_migrations(&pool).await.unwrap();
    let hub = Arc::new(RealtimeHub::default());
    let storage = Arc::new(StorageManager::new(&cfg.storage_dir).unwrap());
    let service = Arc::new(PrintQueueService::with_default_repo(
        pool.clone(),
        storage,
        hub.clone(),
        cfg.clone(),
    ));
    let app = build_app_with_service(cfg, pool, hub, service);

    let mut handles = Vec::new();
    for i in 0..5 {
        let app_clone = app.clone();
        handles.push(tokio::spawn(async move {
            let boundary = format!("----Concurrent{}", i);
            let body = multipart_request_body(
                &boundary,
                &format!("Pelanggan {}", i),
                &[("doc.txt", "text/plain", b"hello")],
            );
            let resp = app_clone
                .oneshot(
                    Request::builder()
                        .method("POST")
                        .uri("/api/v1/print-queue/uploads")
                        .header(
                            header::CONTENT_TYPE,
                            format!("multipart/form-data; boundary={}", boundary),
                        )
                        .body(Body::from(body))
                        .unwrap(),
                )
                .await
                .unwrap();
            assert_eq!(resp.status(), StatusCode::CREATED);
            let json: Value =
                serde_json::from_slice(&to_bytes(resp.into_body(), usize::MAX).await.unwrap())
                    .unwrap();
            json["data"]["queue_code"].as_str().unwrap().to_string()
        }));
    }

    let mut codes = HashSet::new();
    for h in handles {
        codes.insert(h.await.unwrap());
    }
    let expected: HashSet<String> = ["#01", "#02", "#03", "#04", "#05"]
        .into_iter()
        .map(String::from)
        .collect();
    assert_eq!(codes, expected);
}

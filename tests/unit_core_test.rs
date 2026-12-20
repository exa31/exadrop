use axum::{
    body::{to_bytes, Body},
    http::{header, Request, StatusCode},
    response::IntoResponse,
    routing::{get, post},
    Router,
};
use exadrop::{
    bind_server_listener,
    config::AppConfig,
    constants::codes::*,
    pkg::{
        errors::AppError,
        realtime::RealtimeHub,
        response::{BaseResponse, PaginatedResponse},
        validation::{ValidatedForm, ValidatedJson, ValidatedPath, ValidatedQuery},
    },
};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use tower::ServiceExt;
use validator::Validate;

#[derive(Debug, Deserialize, Serialize, Validate)]
struct SampleDto {
    #[validate(length(min = 2, max = 20))]
    name: String,
}

#[derive(Debug, Deserialize, Validate)]
struct PageQuery {
    #[validate(range(min = 1, max = 100))]
    page: u32,
}

#[test]
fn test_app_config_for_desktop_uses_app_data_dir() {
    let dir = tempfile::TempDir::new().expect("temp dir");
    let cfg = AppConfig::for_desktop(dir.path());
    assert!(cfg.database_url.starts_with("sqlite://"));
    assert!(cfg.database_url.contains("exadrop.db"));
    assert!(cfg.storage_dir.contains("uploads"));
}

#[tokio::test]
async fn test_semantic_app_errors_serialize_correctly() {
    let cases = [
        (
            AppError::print_job_not_found(),
            StatusCode::NOT_FOUND,
            CODE_PRINT_JOB_NOT_FOUND,
        ),
        (
            AppError::print_file_not_found(),
            StatusCode::NOT_FOUND,
            CODE_PRINT_FILE_NOT_FOUND,
        ),
        (
            AppError::bad_request("File too large", CODE_FILE_TOO_LARGE),
            StatusCode::BAD_REQUEST,
            CODE_FILE_TOO_LARGE,
        ),
        (
            AppError::validation("Validation failed", None),
            StatusCode::UNPROCESSABLE_ENTITY,
            CODE_VALIDATION_ERROR,
        ),
    ];

    for (err, expected_status, expected_code) in cases {
        let resp = err.into_response();
        assert_eq!(resp.status(), expected_status);
        let bytes = to_bytes(resp.into_body(), usize::MAX).await.unwrap();
        let json: Value = serde_json::from_slice(&bytes).unwrap();
        assert_eq!(json["success"], false);
        assert_eq!(json["code"], expected_code);
    }
}

#[test]
fn test_base_and_paginated_responses() {
    let (status, json) = BaseResponse::success(serde_json::json!({"ok": true}), "Done");
    assert_eq!(status, StatusCode::OK);
    assert!(json.0.success);
    assert_eq!(json.0.code, CODE_SUCCESS);

    let (status, json) = BaseResponse::created("id-1", "Created");
    assert_eq!(status, StatusCode::CREATED);
    assert_eq!(json.0.code, CODE_CREATED);

    let (status, json) = BaseResponse::ok_msg("Deleted");
    assert_eq!(status, StatusCode::OK);
    assert!(json.0.data.is_none());

    let (status, json) = PaginatedResponse::new(vec![1, 2, 3], 1, 2, 5, "List");
    assert_eq!(status, StatusCode::OK);
    assert_eq!(json.0.meta.total_pages, 3);
}

#[tokio::test]
async fn test_validation_extractors() {
    async fn json_handler(ValidatedJson(dto): ValidatedJson<SampleDto>) -> impl IntoResponse {
        BaseResponse::success(dto, "ok")
    }
    async fn query_handler(ValidatedQuery(q): ValidatedQuery<PageQuery>) -> impl IntoResponse {
        BaseResponse::success(q.page, "ok")
    }
    async fn path_handler(ValidatedPath(dto): ValidatedPath<SampleDto>) -> impl IntoResponse {
        BaseResponse::success(dto, "ok")
    }
    async fn form_handler(ValidatedForm(dto): ValidatedForm<SampleDto>) -> impl IntoResponse {
        BaseResponse::success(dto, "ok")
    }

    let app = Router::new()
        .route("/json", post(json_handler))
        .route("/query", get(query_handler))
        .route("/path/:name", get(path_handler))
        .route("/form", post(form_handler));

    // Valid JSON
    let r = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/json")
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(r#"{"name":"ExaDrop"}"#))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(r.status(), StatusCode::OK);

    // Invalid JSON validation
    let r = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/json")
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(r#"{"name":"x"}"#))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(r.status(), StatusCode::UNPROCESSABLE_ENTITY);

    // Valid & invalid query
    let r = app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/query?page=5")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(r.status(), StatusCode::OK);

    let r = app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/query?page=0")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(r.status(), StatusCode::UNPROCESSABLE_ENTITY);

    // Valid path
    let r = app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/path/Budi")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(r.status(), StatusCode::OK);

    // Valid form
    let r = app
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/form")
                .header(header::CONTENT_TYPE, "application/x-www-form-urlencoded")
                .body(Body::from("name=Kasir"))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(r.status(), StatusCode::OK);
}

#[tokio::test]
async fn test_realtime_hub_broadcasts_to_all_subscribers() {
    let hub = RealtimeHub::new(16);
    let mut rx1 = hub.subscribe();
    let mut rx2 = hub.subscribe();

    hub.broadcast("new_print_job").await;

    assert_eq!(rx1.recv().await.unwrap(), "new_print_job");
    assert_eq!(rx2.recv().await.unwrap(), "new_print_job");
}

#[tokio::test]
async fn test_bind_server_listener_falls_back_when_port_in_use() {
    let (first_listener, first_port) = bind_server_listener("127.0.0.1", 0).await.unwrap();
    let (second_listener, second_port) =
        bind_server_listener("127.0.0.1", first_port).await.unwrap();

    assert_ne!(first_port, second_port);
    assert!(second_port > first_port && second_port <= first_port + 20);

    drop(second_listener);
    drop(first_listener);
}

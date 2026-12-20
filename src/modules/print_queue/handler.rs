use axum::{
    body::Body,
    extract::{ConnectInfo, DefaultBodyLimit, Multipart, Path, Query, State},
    http::{header, HeaderMap, HeaderValue, StatusCode},
    response::{IntoResponse, Response},
    routing::{delete, get, patch, post},
    Json, Router,
};
use std::{net::SocketAddr, sync::Arc};
use tokio::io::AsyncWriteExt;
use tokio_util::io::ReaderStream;
use uuid::Uuid;

use crate::{
    constants::codes::{
        CODE_BAD_REQUEST, CODE_FILE_TOO_LARGE, CODE_NO_FILES_UPLOADED, CODE_TOO_MANY_FILES,
    },
    modules::print_queue::{
        dto::{CleanupOldRequest, ListJobsQuery, UpdateJobStatusRequest},
        service::{PrintQueueService, StagedFile},
        storage::{
            build_content_disposition, classify_file, is_safe_inline_mime, sanitize_filename,
        },
    },
    pkg::{errors::AppError, response::BaseResponse, validation::ValidatedJson},
};

const MAX_CUSTOMER_NAME_CHARS: usize = 150;

pub fn print_queue_router(service: Arc<PrintQueueService>) -> Router {
    let upload_route = Router::new()
        .route("/uploads", post(upload_files_handler))
        // Disable default 2MB body limit ONLY on upload route; handler enforces per-file/per-batch limits chunk-by-chunk.
        .layer(DefaultBodyLimit::disable());

    Router::new()
        .route("/config", get(get_config_handler))
        .route("/mikrotik-guide", get(get_mikrotik_guide_handler))
        .merge(upload_route)
        .route("/jobs", get(list_jobs_handler))
        .route("/jobs/:id", get(get_job_handler))
        .route("/jobs/:id/status", patch(update_job_status_handler))
        .route("/jobs/:id", delete(delete_job_handler))
        .route("/jobs/:id/open-folder", post(open_job_folder_handler))
        .route("/files/:file_id/preview", get(preview_file_handler))
        .route("/files/:file_id/download", get(download_file_handler))
        .route("/files/:file_id/reveal", post(reveal_file_handler))
        .route("/cleanup/completed", post(cleanup_completed_handler))
        .route("/cleanup/old", post(cleanup_old_handler))
        .with_state(service)
}

async fn get_config_handler(State(service): State<Arc<PrintQueueService>>) -> impl IntoResponse {
    BaseResponse::success(service.get_public_config(), "Configuration retrieved")
}

async fn get_mikrotik_guide_handler(
    State(service): State<Arc<PrintQueueService>>,
) -> impl IntoResponse {
    BaseResponse::success(service.get_mikrotik_guide(), "MikroTik guide retrieved")
}

async fn upload_files_handler(
    State(service): State<Arc<PrintQueueService>>,
    headers: HeaderMap,
    connect_info: Option<axum::Extension<ConnectInfo<SocketAddr>>>,
    mut multipart: Multipart,
) -> Result<impl IntoResponse, AppError> {
    let cfg = service.config();
    let max_file_bytes = cfg.max_file_size_mb.saturating_mul(1024 * 1024);
    let max_files = cfg.max_files_per_upload;

    let client_ip = extract_client_ip(&headers, connect_info.as_ref().map(|c| c.0 .0));
    let upload_id = Uuid::new_v4();
    let temp_dir = service.storage().temp_upload_dir(upload_id);
    tokio::fs::create_dir_all(&temp_dir).await.map_err(|e| {
        AppError::internal(format!(
            "Failed to create temporary upload directory: {}",
            e
        ))
    })?;

    let mut customer_name = String::new();
    let mut staged_files: Vec<StagedFile> = Vec::new();

    let parse_result: Result<(), AppError> = async {
        while let Some(mut field) = multipart.next_field().await.map_err(|e| {
            AppError::bad_request(
                format!("Invalid multipart upload stream: {}", e),
                CODE_BAD_REQUEST,
            )
        })? {
            let field_name = field.name().unwrap_or("").to_string();
            let raw_file_name = field.file_name().map(|s| s.to_string());

            if let Some(orig_raw) = raw_file_name {
                // Skip empty file inputs submitted without a chosen file.
                if orig_raw.trim().is_empty() {
                    continue;
                }

                if staged_files.len() >= max_files {
                    return Err(AppError::bad_request(
                        format!("Maximum {} files allowed per upload", max_files),
                        CODE_TOO_MANY_FILES,
                    ));
                }

                let safe_name = sanitize_filename(&orig_raw);
                let declared_mime = field.content_type().map(|s| s.to_string());
                let (mime_type, file_category, _previewable) =
                    classify_file(&safe_name, declared_mime.as_deref());

                let file_id = Uuid::new_v4();
                let short_id = &file_id.simple().to_string()[..8];
                let stored_name = format!("{}_{}", short_id, safe_name);
                let temp_path = temp_dir.join(&stored_name);

                let mut out = tokio::fs::File::create(&temp_path).await.map_err(|e| {
                    AppError::internal(format!("Failed to create temporary file: {}", e))
                })?;

                let mut written: u64 = 0;
                while let Some(chunk) = field.chunk().await.map_err(|e| {
                    AppError::bad_request(
                        format!("Failed while reading uploaded file '{}': {}", safe_name, e),
                        CODE_BAD_REQUEST,
                    )
                })? {
                    written = written.saturating_add(chunk.len() as u64);
                    if written > max_file_bytes {
                        drop(out);
                        let _ = tokio::fs::remove_file(&temp_path).await;
                        return Err(AppError::bad_request(
                            format!(
                                "File '{}' exceeds maximum allowed size of {} MB",
                                safe_name, cfg.max_file_size_mb
                            ),
                            CODE_FILE_TOO_LARGE,
                        ));
                    }
                    out.write_all(&chunk).await.map_err(|e| {
                        AppError::internal(format!("Failed to write uploaded file chunk: {}", e))
                    })?;
                }

                out.flush().await.map_err(|e| {
                    AppError::internal(format!("Failed to flush uploaded file: {}", e))
                })?;

                staged_files.push(StagedFile {
                    id: file_id,
                    original_name: safe_name,
                    stored_name,
                    temp_path,
                    mime_type,
                    file_category,
                    size_bytes: written as i64,
                });
            } else if field_name == "customer_name" || field_name == "name" {
                let text = field.text().await.map_err(|e| {
                    AppError::bad_request(
                        format!("Invalid customer name field: {}", e),
                        CODE_BAD_REQUEST,
                    )
                })?;
                customer_name = text
                    .trim()
                    .chars()
                    .filter(|c| !c.is_control())
                    .take(MAX_CUSTOMER_NAME_CHARS)
                    .collect();
            }
        }

        if staged_files.is_empty() {
            return Err(AppError::bad_request(
                "Please select at least one file to upload",
                CODE_NO_FILES_UPLOADED,
            ));
        }

        Ok(())
    }
    .await;

    if let Err(err) = parse_result {
        let _ = tokio::fs::remove_dir_all(&temp_dir).await;
        return Err(err);
    }

    let job_result = service
        .create_job_from_staged_files(customer_name, client_ip, staged_files)
        .await;

    // Always remove the temp upload folder once staged files are moved or on failure.
    let _ = tokio::fs::remove_dir_all(&temp_dir).await;

    let job = job_result?;
    Ok(BaseResponse::created(job, "Files uploaded successfully"))
}

async fn list_jobs_handler(
    State(service): State<Arc<PrintQueueService>>,
    Query(query): Query<ListJobsQuery>,
) -> Result<impl IntoResponse, AppError> {
    let data = service
        .list_jobs(query.status.as_deref(), query.q.as_deref(), query.limit)
        .await?;
    Ok(BaseResponse::success(data, "Print queue retrieved"))
}

async fn get_job_handler(
    State(service): State<Arc<PrintQueueService>>,
    Path(id): Path<Uuid>,
) -> Result<impl IntoResponse, AppError> {
    let job = service.get_job(id).await?;
    Ok(BaseResponse::success(job, "Print job retrieved"))
}

async fn update_job_status_handler(
    State(service): State<Arc<PrintQueueService>>,
    Path(id): Path<Uuid>,
    ValidatedJson(payload): ValidatedJson<UpdateJobStatusRequest>,
) -> Result<impl IntoResponse, AppError> {
    let job = service.update_status(id, &payload.status).await?;
    Ok(BaseResponse::success(job, "Print job status updated"))
}

async fn delete_job_handler(
    State(service): State<Arc<PrintQueueService>>,
    Path(id): Path<Uuid>,
) -> Result<impl IntoResponse, AppError> {
    service.delete_job(id).await?;
    Ok(BaseResponse::ok_msg("Print job deleted successfully"))
}

async fn open_job_folder_handler(
    State(service): State<Arc<PrintQueueService>>,
    Path(id): Path<Uuid>,
) -> Result<impl IntoResponse, AppError> {
    service.open_job_folder(id).await?;
    Ok(BaseResponse::ok_msg("Folder opened in file explorer"))
}

async fn reveal_file_handler(
    State(service): State<Arc<PrintQueueService>>,
    Path(file_id): Path<Uuid>,
) -> Result<impl IntoResponse, AppError> {
    service.reveal_file(file_id).await?;
    Ok(BaseResponse::ok_msg("File revealed in file explorer"))
}

async fn preview_file_handler(
    State(service): State<Arc<PrintQueueService>>,
    Path(file_id): Path<Uuid>,
) -> Result<Response, AppError> {
    let (file, path) = service.get_file_for_serving(file_id).await?;
    let is_inline = is_safe_inline_mime(&file.mime_type);
    stream_file_response(
        path,
        &file.mime_type,
        &file.original_name,
        if is_inline { "inline" } else { "attachment" },
        file.size_bytes,
    )
    .await
}

async fn download_file_handler(
    State(service): State<Arc<PrintQueueService>>,
    Path(file_id): Path<Uuid>,
) -> Result<Response, AppError> {
    let (file, path) = service.get_file_for_serving(file_id).await?;
    stream_file_response(
        path,
        &file.mime_type,
        &file.original_name,
        "attachment",
        file.size_bytes,
    )
    .await
}

async fn cleanup_completed_handler(
    State(service): State<Arc<PrintQueueService>>,
) -> Result<impl IntoResponse, AppError> {
    let result = service.cleanup_completed().await?;
    Ok(BaseResponse::success(
        result,
        "Completed print jobs cleaned up",
    ))
}

async fn cleanup_old_handler(
    State(service): State<Arc<PrintQueueService>>,
    payload: Option<Json<CleanupOldRequest>>,
) -> Result<impl IntoResponse, AppError> {
    let req = payload.map(|p| p.0).unwrap_or_default();
    let result = service
        .cleanup_old(req.hours, req.include_pending.unwrap_or(false))
        .await?;
    Ok(BaseResponse::success(result, "Old print jobs cleaned up"))
}

async fn stream_file_response(
    path: std::path::PathBuf,
    mime_type: &str,
    original_name: &str,
    disposition_kind: &str,
    size_bytes: i64,
) -> Result<Response, AppError> {
    let file = tokio::fs::File::open(&path)
        .await
        .map_err(|e| AppError::internal(format!("Failed to open stored file: {}", e)))?;

    let stream = ReaderStream::new(file);
    let body = Body::from_stream(stream);

    let mut headers = HeaderMap::new();
    let safe_mime = if disposition_kind == "inline" && is_safe_inline_mime(mime_type) {
        mime_type
    } else {
        "application/octet-stream"
    };

    if let Ok(val) = HeaderValue::from_str(safe_mime) {
        headers.insert(header::CONTENT_TYPE, val);
    }
    headers.insert(
        header::X_CONTENT_TYPE_OPTIONS,
        HeaderValue::from_static("nosniff"),
    );

    let disposition = build_content_disposition(disposition_kind, original_name);
    if let Ok(val) = HeaderValue::from_str(&disposition) {
        headers.insert(header::CONTENT_DISPOSITION, val);
    }
    if size_bytes >= 0 {
        if let Ok(val) = HeaderValue::from_str(&size_bytes.to_string()) {
            headers.insert(header::CONTENT_LENGTH, val);
        }
    }

    Ok((StatusCode::OK, headers, body).into_response())
}

fn extract_client_ip(headers: &HeaderMap, peer: Option<SocketAddr>) -> Option<String> {
    if let Some(xff) = headers.get("x-forwarded-for").and_then(|v| v.to_str().ok()) {
        if let Some(first) = xff
            .split(',')
            .next()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            return Some(first.chars().take(45).collect());
        }
    }
    if let Some(xri) = headers.get("x-real-ip").and_then(|v| v.to_str().ok()) {
        let trimmed = xri.trim();
        if !trimmed.is_empty() {
            return Some(trimmed.chars().take(45).collect());
        }
    }
    peer.map(|addr| addr.ip().to_string())
}

use axum::{
    body::Body,
    extract::{ConnectInfo, DefaultBodyLimit, Multipart, Path, Query, Request, State},
    http::{header, HeaderMap, HeaderValue, StatusCode},
    middleware::{from_fn, from_fn_with_state, Next},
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
        CODE_BAD_REQUEST, CODE_FILE_TOO_LARGE, CODE_INVALID_UPLOAD_CODE, CODE_LOCAL_ACCESS_ONLY,
        CODE_NO_FILES_UPLOADED, CODE_TOO_MANY_FILES,
    },
    modules::{
        print_queue::{
            dto::{CleanupOldRequest, ListJobsQuery, UpdateJobStatusRequest},
            service::{PrintQueueService, StagedFile},
            storage::{
                build_content_disposition, classify_file, is_safe_inline_mime, sanitize_filename,
            },
        },
        tunnel::service::TunnelService,
    },
    pkg::{
        errors::AppError,
        response::BaseResponse,
        security::{
            extract_cookie, extract_real_client_ip, is_direct_loopback_request,
            is_public_tunnel_request, secure_eq, UploadRateLimiter, CASHIER_COOKIE_NAME,
        },
        validation::ValidatedJson,
    },
};

const MAX_CUSTOMER_NAME_CHARS: usize = 150;

#[derive(Clone)]
pub struct PrintQueueHttpState {
    pub service: Arc<PrintQueueService>,
    pub tunnel: Option<Arc<TunnelService>>,
    pub limiter: UploadRateLimiter,
}

pub fn print_queue_router(service: Arc<PrintQueueService>) -> Router {
    build_print_queue_router(service, None, UploadRateLimiter::default())
}

/// Builds the print-queue router with public, cashier-guarded, and loopback-only groups.
pub fn build_print_queue_router(
    service: Arc<PrintQueueService>,
    tunnel: Option<Arc<TunnelService>>,
    limiter: UploadRateLimiter,
) -> Router {
    let state = PrintQueueHttpState {
        service,
        tunnel: tunnel.clone(),
        limiter,
    };

    let public_routes = Router::new()
        .route("/config", get(get_config_handler))
        .route(
            "/uploads",
            post(upload_files_handler).layer(DefaultBodyLimit::disable()),
        )
        .with_state(state.clone());

    let cashier_routes = Router::new()
        .route("/mikrotik-guide", get(get_mikrotik_guide_handler))
        .route("/jobs", get(list_jobs_handler))
        .route("/jobs/:id", get(get_job_handler))
        .route("/jobs/:id/status", patch(update_job_status_handler))
        .route("/jobs/:id", delete(delete_job_handler))
        .route("/files/:file_id/preview", get(preview_file_handler))
        .route("/files/:file_id/download", get(download_file_handler))
        .route("/cleanup/completed", post(cleanup_completed_handler))
        .route("/cleanup/old", post(cleanup_old_handler))
        .with_state(state.clone())
        .layer(from_fn_with_state(tunnel, require_cashier_access));

    let local_only_routes = Router::new()
        .route("/jobs/:id/open-folder", post(open_job_folder_handler))
        .route("/files/:file_id/reveal", post(reveal_file_handler))
        .with_state(state)
        .layer(from_fn(require_direct_local));

    public_routes.merge(cashier_routes).merge(local_only_routes)
}

/// Middleware blocking public tunnel requests from cashier APIs unless unlocked with a valid PIN cookie.
pub async fn require_cashier_access(
    State(tunnel): State<Option<Arc<TunnelService>>>,
    req: Request,
    next: Next,
) -> Response {
    let peer = req
        .extensions()
        .get::<ConnectInfo<SocketAddr>>()
        .map(|c| c.0);
    if !is_public_tunnel_request(req.headers(), peer) {
        return next.run(req).await;
    }

    if let Some(tunnel_svc) = tunnel {
        if let Some(expected_hash) = tunnel_svc.remote_pin_hash().await {
            if let Some(cookie_val) = extract_cookie(req.headers(), CASHIER_COOKIE_NAME) {
                if secure_eq(&cookie_val, &expected_hash) {
                    return next.run(req).await;
                }
            }
        }
    }

    AppError::forbidden(
        "Cashier access is restricted to the local shop network",
        CODE_LOCAL_ACCESS_ONLY,
    )
    .into_response()
}

/// Middleware restricting OS file-explorer actions strictly to direct loopback connections.
pub async fn require_direct_local(req: Request, next: Next) -> Response {
    let peer = req
        .extensions()
        .get::<ConnectInfo<SocketAddr>>()
        .map(|c| c.0);
    if !is_direct_loopback_request(req.headers(), peer) {
        return AppError::forbidden(
            "File explorer actions are only allowed directly on the cashier computer",
            CODE_LOCAL_ACCESS_ONLY,
        )
        .into_response();
    }
    next.run(req).await
}

/// Middleware blocking public tunnel requests unconditionally (even if a remote PIN cookie is present).
pub async fn require_local_lan_only(req: Request, next: Next) -> Response {
    let peer = req
        .extensions()
        .get::<ConnectInfo<SocketAddr>>()
        .map(|c| c.0);
    if is_public_tunnel_request(req.headers(), peer) {
        return AppError::forbidden(
            "MikroTik setup is only allowed from the local shop network",
            CODE_LOCAL_ACCESS_ONLY,
        )
        .into_response();
    }
    next.run(req).await
}

async fn get_config_handler(State(state): State<PrintQueueHttpState>) -> impl IntoResponse {
    let mut cfg = state.service.get_public_config();
    if let Some(tunnel) = &state.tunnel {
        cfg.requires_access_code = tunnel.requires_upload_access_code().await;
        cfg.public_url = tunnel.active_public_url().await;
    }
    BaseResponse::success(cfg, "Configuration retrieved")
}

async fn get_mikrotik_guide_handler(State(state): State<PrintQueueHttpState>) -> impl IntoResponse {
    BaseResponse::success(
        state.service.get_mikrotik_guide(),
        "MikroTik guide retrieved",
    )
}

async fn upload_files_handler(
    State(state): State<PrintQueueHttpState>,
    headers: HeaderMap,
    connect_info: Option<axum::Extension<ConnectInfo<SocketAddr>>>,
    mut multipart: Multipart,
) -> Result<impl IntoResponse, AppError> {
    let cfg = state.service.config();
    let max_file_bytes = cfg.max_file_size_mb.saturating_mul(1024 * 1024);
    let max_files = cfg.max_files_per_upload;

    let client_ip = extract_real_client_ip(&headers, connect_info.as_ref().map(|c| c.0 .0));
    let rate_key = format!("upload:{}", client_ip.as_deref().unwrap_or("local"));
    state.limiter.check_and_record(&rate_key).await?;

    let upload_id = Uuid::new_v4();
    let temp_dir = state.service.storage().temp_upload_dir(upload_id);
    tokio::fs::create_dir_all(&temp_dir).await.map_err(|e| {
        AppError::internal(format!(
            "Failed to create temporary upload directory: {}",
            e
        ))
    })?;

    let mut customer_name = String::new();
    let mut provided_access_code: Option<String> = None;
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
            } else if field_name == "access_code" {
                let text = field.text().await.map_err(|e| {
                    AppError::bad_request(
                        format!("Invalid access code field: {}", e),
                        CODE_BAD_REQUEST,
                    )
                })?;
                provided_access_code = Some(text);
            }
        }

        if let Some(tunnel) = &state.tunnel {
            if !tunnel
                .verify_upload_access_code(provided_access_code.as_deref())
                .await
            {
                return Err(AppError::forbidden(
                    "Invalid or missing shop upload access code",
                    CODE_INVALID_UPLOAD_CODE,
                ));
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

    let job_result = state
        .service
        .create_job_from_staged_files(customer_name, client_ip, staged_files)
        .await;

    let _ = tokio::fs::remove_dir_all(&temp_dir).await;

    let job = job_result?;
    Ok(BaseResponse::created(job, "Files uploaded successfully"))
}

async fn list_jobs_handler(
    State(state): State<PrintQueueHttpState>,
    Query(query): Query<ListJobsQuery>,
) -> Result<impl IntoResponse, AppError> {
    let data = state
        .service
        .list_jobs(query.status.as_deref(), query.q.as_deref(), query.limit)
        .await?;
    Ok(BaseResponse::success(data, "Print queue retrieved"))
}

async fn get_job_handler(
    State(state): State<PrintQueueHttpState>,
    Path(id): Path<Uuid>,
) -> Result<impl IntoResponse, AppError> {
    let job = state.service.get_job(id).await?;
    Ok(BaseResponse::success(job, "Print job retrieved"))
}

async fn update_job_status_handler(
    State(state): State<PrintQueueHttpState>,
    Path(id): Path<Uuid>,
    ValidatedJson(payload): ValidatedJson<UpdateJobStatusRequest>,
) -> Result<impl IntoResponse, AppError> {
    let job = state.service.update_status(id, &payload.status).await?;
    Ok(BaseResponse::success(job, "Print job status updated"))
}

async fn delete_job_handler(
    State(state): State<PrintQueueHttpState>,
    Path(id): Path<Uuid>,
) -> Result<impl IntoResponse, AppError> {
    state.service.delete_job(id).await?;
    Ok(BaseResponse::ok_msg("Print job deleted successfully"))
}

async fn open_job_folder_handler(
    State(state): State<PrintQueueHttpState>,
    Path(id): Path<Uuid>,
) -> Result<impl IntoResponse, AppError> {
    state.service.open_job_folder(id).await?;
    Ok(BaseResponse::ok_msg("Folder opened in file explorer"))
}

async fn reveal_file_handler(
    State(state): State<PrintQueueHttpState>,
    Path(file_id): Path<Uuid>,
) -> Result<impl IntoResponse, AppError> {
    state.service.reveal_file(file_id).await?;
    Ok(BaseResponse::ok_msg("File revealed in file explorer"))
}

async fn preview_file_handler(
    State(state): State<PrintQueueHttpState>,
    Path(file_id): Path<Uuid>,
) -> Result<Response, AppError> {
    let (file, path) = state.service.get_file_for_serving(file_id).await?;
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
    State(state): State<PrintQueueHttpState>,
    Path(file_id): Path<Uuid>,
) -> Result<Response, AppError> {
    let (file, path) = state.service.get_file_for_serving(file_id).await?;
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
    State(state): State<PrintQueueHttpState>,
) -> Result<impl IntoResponse, AppError> {
    let result = state.service.cleanup_completed().await?;
    Ok(BaseResponse::success(
        result,
        "Completed print jobs cleaned up",
    ))
}

async fn cleanup_old_handler(
    State(state): State<PrintQueueHttpState>,
    payload: Option<Json<CleanupOldRequest>>,
) -> Result<impl IntoResponse, AppError> {
    let req = payload.map(|p| p.0).unwrap_or_default();
    let result = state
        .service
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

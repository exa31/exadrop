use axum::{
    extract::{ConnectInfo, Query, State},
    http::{header, HeaderMap, HeaderValue, StatusCode},
    response::{IntoResponse, Response},
    routing::{get, post, put},
    Router,
};
use std::{net::SocketAddr, sync::Arc};

use crate::{
    constants::codes::CODE_INVALID_CASHIER_PIN,
    modules::tunnel::{
        dto::{QrQuery, UpdateTunnelSettingsRequest, VerifyPinRequest},
        service::TunnelService,
    },
    pkg::{
        errors::AppError,
        response::BaseResponse,
        security::{extract_real_client_ip, UploadRateLimiter, CASHIER_COOKIE_NAME},
        validation::ValidatedJson,
    },
};

#[derive(Clone)]
pub struct TunnelHandlerState {
    pub service: Arc<TunnelService>,
    pub limiter: UploadRateLimiter,
}

/// Cashier-protected tunnel management routes (`/api/v1/tunnel/*`).
pub fn tunnel_admin_router(service: Arc<TunnelService>) -> Router {
    Router::new()
        .route("/status", get(get_status_handler))
        .route("/settings", put(update_settings_handler))
        .route("/start", post(start_tunnel_handler))
        .route("/stop", post(stop_tunnel_handler))
        .route("/install-cloudflared", post(install_cloudflared_handler))
        .route("/qr", get(get_qr_handler))
        .with_state(service)
}

/// Public PIN unlock route for optional remote cashier dashboard access.
pub fn tunnel_unlock_router(service: Arc<TunnelService>, limiter: UploadRateLimiter) -> Router {
    let state = TunnelHandlerState { service, limiter };
    Router::new()
        .route("/unlock", post(unlock_handler))
        .with_state(state)
}

async fn get_status_handler(
    State(service): State<Arc<TunnelService>>,
) -> Result<impl IntoResponse, AppError> {
    let status = service.get_status().await?;
    Ok(BaseResponse::success(status, "Tunnel status retrieved"))
}

async fn update_settings_handler(
    State(service): State<Arc<TunnelService>>,
    ValidatedJson(payload): ValidatedJson<UpdateTunnelSettingsRequest>,
) -> Result<impl IntoResponse, AppError> {
    let status = service.update_settings(payload).await?;
    Ok(BaseResponse::success(status, "Tunnel settings saved"))
}

async fn start_tunnel_handler(
    State(service): State<Arc<TunnelService>>,
) -> Result<impl IntoResponse, AppError> {
    let status = service.start_tunnel().await?;
    Ok(BaseResponse::success(status, "Online tunnel started"))
}

async fn stop_tunnel_handler(
    State(service): State<Arc<TunnelService>>,
) -> Result<impl IntoResponse, AppError> {
    let status = service.stop_tunnel().await?;
    Ok(BaseResponse::success(status, "Online tunnel stopped"))
}

async fn install_cloudflared_handler(
    State(service): State<Arc<TunnelService>>,
) -> Result<impl IntoResponse, AppError> {
    let res = service.install_cloudflared().await?;
    Ok(BaseResponse::success(
        res,
        "cloudflared installed successfully",
    ))
}

async fn get_qr_handler(
    State(service): State<Arc<TunnelService>>,
    Query(query): Query<QrQuery>,
) -> Result<Response, AppError> {
    let svg = service.generate_qr_svg(query.target.as_deref()).await?;
    Ok((
        StatusCode::OK,
        [
            (
                header::CONTENT_TYPE,
                HeaderValue::from_static("image/svg+xml; charset=utf-8"),
            ),
            (header::CACHE_CONTROL, HeaderValue::from_static("no-store")),
            (
                header::X_CONTENT_TYPE_OPTIONS,
                HeaderValue::from_static("nosniff"),
            ),
        ],
        svg,
    )
        .into_response())
}

async fn unlock_handler(
    State(state): State<TunnelHandlerState>,
    headers: HeaderMap,
    connect_info: Option<axum::Extension<ConnectInfo<SocketAddr>>>,
    ValidatedJson(payload): ValidatedJson<VerifyPinRequest>,
) -> Result<Response, AppError> {
    let client_ip = extract_real_client_ip(&headers, connect_info.as_ref().map(|c| c.0 .0))
        .unwrap_or_else(|| "unknown".to_string());
    state
        .limiter
        .check_and_record(&format!("pin:{}", client_ip))
        .await?;

    let Some(token_hash) = state.service.verify_remote_pin(&payload.pin).await? else {
        return Err(AppError::forbidden(
            "Invalid cashier PIN",
            CODE_INVALID_CASHIER_PIN,
        ));
    };

    let cookie_value = format!(
        "{}={}; HttpOnly; SameSite=Lax; Path=/; Max-Age=43200",
        CASHIER_COOKIE_NAME, token_hash
    );

    let mut resp = BaseResponse::ok_msg("Cashier dashboard unlocked").into_response();
    if let Ok(val) = HeaderValue::from_str(&cookie_value) {
        resp.headers_mut().insert(header::SET_COOKIE, val);
    }
    Ok(resp)
}

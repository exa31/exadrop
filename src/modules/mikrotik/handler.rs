use axum::{
    extract::State,
    response::IntoResponse,
    routing::{get, post},
    Router,
};
use std::sync::Arc;

use crate::{
    modules::mikrotik::{
        dto::{
            MikrotikApplyRequest, MikrotikConnectRequest, MikrotikRemoveVirtualApRequest,
            MikrotikRestoreRequest, MikrotikSwitchServerRequest,
        },
        service::MikrotikService,
    },
    pkg::{errors::AppError, response::BaseResponse, validation::ValidatedJson},
};

pub fn mikrotik_router(service: Arc<MikrotikService>) -> Router {
    Router::new()
        .route("/discover", get(discover_handler))
        .route("/inspect", post(inspect_handler))
        .route("/apply", post(apply_handler))
        .route("/restore-login", post(restore_handler))
        .route("/remove-virtual-ap", post(remove_virtual_ap_handler))
        .route("/switch-server", post(switch_server_handler))
        .with_state(service)
}

async fn discover_handler(
    State(service): State<Arc<MikrotikService>>,
) -> Result<impl IntoResponse, AppError> {
    let routers = service.discover().await?;
    Ok(BaseResponse::success(
        routers,
        "LAN MikroTik scan completed",
    ))
}

async fn inspect_handler(
    State(service): State<Arc<MikrotikService>>,
    ValidatedJson(payload): ValidatedJson<MikrotikConnectRequest>,
) -> Result<impl IntoResponse, AppError> {
    let info = service.inspect(&payload).await?;
    Ok(BaseResponse::success(info, "MikroTik router inspected"))
}

async fn apply_handler(
    State(service): State<Arc<MikrotikService>>,
    ValidatedJson(payload): ValidatedJson<MikrotikApplyRequest>,
) -> Result<impl IntoResponse, AppError> {
    let res = service.apply_setup(&payload).await?;
    Ok(BaseResponse::success(res, "MikroTik setup applied"))
}

async fn restore_handler(
    State(service): State<Arc<MikrotikService>>,
    ValidatedJson(payload): ValidatedJson<MikrotikRestoreRequest>,
) -> Result<impl IntoResponse, AppError> {
    let detail = service.restore_login_html(&payload).await?;
    Ok(BaseResponse::success(
        serde_json::json!({ "detail": detail }),
        "MikroTik login.html restored from backup",
    ))
}

async fn remove_virtual_ap_handler(
    State(service): State<Arc<MikrotikService>>,
    ValidatedJson(payload): ValidatedJson<MikrotikRemoveVirtualApRequest>,
) -> Result<impl IntoResponse, AppError> {
    let res = service.remove_virtual_ap(&payload).await?;
    Ok(BaseResponse::success(
        res,
        "MikroTik Virtual Wi-Fi Print AP removed",
    ))
}

async fn switch_server_handler(
    State(service): State<Arc<MikrotikService>>,
    ValidatedJson(payload): ValidatedJson<MikrotikSwitchServerRequest>,
) -> Result<impl IntoResponse, AppError> {
    let res = service.switch_server(&payload).await?;
    Ok(BaseResponse::success(
        res,
        "Active ExaDrop server switched on MikroTik router",
    ))
}

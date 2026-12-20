pub mod config;
pub mod constants;
pub mod database;
pub mod modules;
pub mod pkg;

use axum::{
    extract::State,
    middleware::{from_fn, from_fn_with_state},
    response::IntoResponse,
    routing::get,
    Json, Router,
};
use chrono::Utc;
use serde_json::{json, Value};
use sqlx::SqlitePool;
use std::{net::SocketAddr, sync::Arc, time::Duration};
use tokio::net::TcpListener;
use tower_http::cors::CorsLayer;

use crate::{
    config::AppConfig,
    modules::{
        mikrotik::{handler::mikrotik_router, service::MikrotikService},
        peers::peers_router,
        print_queue::{
            handler::{build_print_queue_router, require_cashier_access, require_local_lan_only},
            service::PrintQueueService,
            storage::StorageManager,
        },
        realtime::realtime_router,
        tunnel::{
            handler::{tunnel_admin_router, tunnel_unlock_router},
            service::TunnelService,
        },
        web::web_router_with_tunnel,
    },
    pkg::{
        idempotency::{idempotency_layer, IdempotencyStore},
        logging::middleware::create_trace_layer,
        realtime::RealtimeHub,
        response::BaseResponse,
        security::UploadRateLimiter,
    },
};

#[derive(Clone)]
pub struct AppState {
    pub config: AppConfig,
    pub pool: SqlitePool,
    pub hub: Arc<RealtimeHub>,
}

pub async fn api_info_handler() -> impl IntoResponse {
    BaseResponse::success(
        json!({
            "app": "ExaDrop",
            "version": env!("CARGO_PKG_VERSION"),
            "status": "running",
            "time": Utc::now().to_rfc3339()
        }),
        "ExaDrop LAN Print Upload API",
    )
}

pub async fn health_check_handler(State(state): State<AppState>) -> Json<Value> {
    let mut is_healthy = true;

    let db_status = match sqlx::query("SELECT 1").execute(&state.pool).await {
        Ok(_) => "connected",
        Err(_) => {
            is_healthy = false;
            "error"
        }
    };

    let realtime_status = if state.config.realtime_ws_enabled || state.config.realtime_sse_enabled {
        "connected"
    } else {
        "disabled"
    };

    Json(json!({
        "status": if is_healthy { "healthy" } else { "degraded" },
        "app": state.config.app_name,
        "version": env!("CARGO_PKG_VERSION"),
        "environment": state.config.environment,
        "database": db_status,
        "database_engine": "sqlite",
        "realtime": realtime_status,
        "features": {
            "idempotency": state.config.idempotency_enabled,
            "realtime_ws": state.config.realtime_ws_enabled,
            "realtime_sse": state.config.realtime_sse_enabled,
            "auto_cleanup": state.config.auto_cleanup_enabled,
            "online_tunnel": true,
        },
        "timestamp": Utc::now().to_rfc3339()
    }))
}

pub fn build_app(config: AppConfig, pool: SqlitePool, hub: Arc<RealtimeHub>) -> Router {
    let storage = Arc::new(
        StorageManager::new(&config.storage_dir).expect("failed to initialize upload storage dir"),
    );
    let print_queue_service = Arc::new(PrintQueueService::with_default_repo(
        pool.clone(),
        storage,
        hub.clone(),
        config.clone(),
    ));
    build_app_with_service(config, pool, hub, print_queue_service)
}

pub fn build_app_with_service(
    config: AppConfig,
    pool: SqlitePool,
    hub: Arc<RealtimeHub>,
    print_queue_service: Arc<PrintQueueService>,
) -> Router {
    build_app_full(
        config,
        pool,
        hub,
        print_queue_service,
        None,
        UploadRateLimiter::default(),
    )
}

pub fn build_app_full(
    config: AppConfig,
    pool: SqlitePool,
    hub: Arc<RealtimeHub>,
    print_queue_service: Arc<PrintQueueService>,
    tunnel_service: Option<Arc<TunnelService>>,
    rate_limiter: UploadRateLimiter,
) -> Router {
    let state = AppState {
        config: config.clone(),
        pool,
        hub: hub.clone(),
    };

    let realtime_routes = realtime_router(hub).layer(from_fn_with_state(
        tunnel_service.clone(),
        require_cashier_access,
    ));

    let mikrotik_svc = Arc::new(MikrotikService::new(config.shop_name.clone(), config.port));
    let mikrotik_routes = mikrotik_router(mikrotik_svc).layer(from_fn(require_local_lan_only));
    let peer_routes =
        peers_router(config.port, tunnel_service.clone()).layer(from_fn(require_local_lan_only));
    let peer_routes = peers_router(config.port, tunnel_service.clone())
        .layer(from_fn(require_local_lan_only));

    let mut api_routes = Router::new()
        .route("/info", get(api_info_handler))
        .nest("/realtime", realtime_routes)
        .nest("/mikrotik", mikrotik_routes)
        .nest("/peers", peer_routes)
        .nest(
            "/print-queue",
            build_print_queue_router(
                print_queue_service,
                tunnel_service.clone(),
                rate_limiter.clone(),
            ),
        );

    if let Some(tunnel_svc) = &tunnel_service {
        let admin = tunnel_admin_router(tunnel_svc.clone()).layer(from_fn_with_state(
            tunnel_service.clone(),
            require_cashier_access,
        ));
        let unlock = tunnel_unlock_router(tunnel_svc.clone(), rate_limiter);
        api_routes = api_routes.nest("/tunnel", admin.merge(unlock));
    }

    if config.idempotency_enabled {
        let idempotency_store = Arc::new(IdempotencyStore::new(
            Duration::from_secs(config.idempotency_lifetime_hours * 3600),
            Duration::from_secs(config.idempotency_lock_timeout_seconds),
        ));
        api_routes = api_routes.layer(axum::middleware::from_fn(move |req, next| {
            idempotency_layer(idempotency_store.clone(), req, next)
        }));
    }

    let health_router = Router::new()
        .route("/health", get(health_check_handler))
        .with_state(state);

    Router::new()
        .merge(web_router_with_tunnel(tunnel_service))
        .merge(health_router)
        .nest("/api/v1", api_routes)
        .layer(create_trace_layer::<axum::body::Body>())
        .layer(CorsLayer::permissive())
}

/// Binds to `preferred_port` on `host`, automatically falling back through the next 20 ports
/// if the preferred port is already occupied.
pub async fn bind_server_listener(
    host: &str,
    preferred_port: u16,
) -> Result<(TcpListener, u16), std::io::Error> {
    let mut last_err = None;
    let max_offset = if preferred_port == 0 { 0 } else { 20 };

    for offset in 0..=max_offset {
        let candidate = if preferred_port == 0 {
            0
        } else {
            preferred_port.saturating_add(offset)
        };
        let addr: SocketAddr = format!("{}:{}", host, candidate)
            .parse()
            .map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidInput, e))?;

        match TcpListener::bind(addr).await {
            Ok(listener) => {
                let actual_port = listener.local_addr()?.port();
                return Ok((listener, actual_port));
            }
            Err(err) if offset < max_offset => {
                tracing::warn!(
                    port = candidate,
                    error = %err,
                    "Port unavailable, trying next port"
                );
                last_err = Some(err);
            }
            Err(err) => return Err(err),
        }
    }

    Err(last_err.unwrap_or_else(|| {
        std::io::Error::new(std::io::ErrorKind::AddrInUse, "No available port found")
    }))
}

/// Spawns the periodic background task that cleans up expired completed print jobs.
pub fn spawn_auto_cleanup_task(service: Arc<PrintQueueService>) {
    let cfg = service.config().clone();
    if !cfg.auto_cleanup_enabled {
        return;
    }

    let interval_mins = cfg.auto_cleanup_interval_minutes.max(1);
    let max_age_hours = cfg.auto_cleanup_hours.max(1);

    tracing::info!(
        interval_minutes = interval_mins,
        max_age_hours = max_age_hours,
        "Auto-cleanup background task enabled"
    );

    tokio::spawn(async move {
        let mut ticker = tokio::time::interval(Duration::from_secs(interval_mins * 60));
        ticker.tick().await;
        loop {
            ticker.tick().await;
            match service.cleanup_old(Some(max_age_hours), false).await {
                Ok(res) if res.deleted_jobs > 0 => {
                    tracing::info!(
                        deleted_jobs = res.deleted_jobs,
                        deleted_files = res.deleted_files,
                        freed_bytes = res.freed_bytes,
                        "Scheduled auto-cleanup removed expired jobs"
                    );
                }
                Ok(_) => {}
                Err(e) => {
                    tracing::warn!(error = %e, "Scheduled auto-cleanup failed");
                }
            }
        }
    });
}

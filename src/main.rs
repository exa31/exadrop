use std::{net::SocketAddr, path::PathBuf, sync::Arc};
use tracing::info;

use exadrop::{
    bind_server_listener, build_app_full,
    config::AppConfig,
    database::sqlite::{create_sqlite_pool, run_migrations},
    modules::{
        peers::{spawn_peer_responder, PEER_DISCOVERY_PORT},
        print_queue::{service::PrintQueueService, storage::StorageManager},
        tunnel::service::TunnelService,
    },
    pkg::{logging::init_logger, realtime::RealtimeHub, security::UploadRateLimiter},
    spawn_auto_cleanup_task,
};

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut config = AppConfig::from_env();
    init_logger(&config);

    info!(
        app = %config.app_name,
        host = %config.host,
        port = config.port,
        "Starting ExaDrop LAN print server..."
    );

    let pool = create_sqlite_pool(&config.database_url).await?;
    info!(database_url = %config.database_url, "SQLite database initialized");

    run_migrations(&pool).await?;
    info!("SQLite database migrations executed successfully");

    let (listener, actual_port) = bind_server_listener(&config.host, config.port).await?;
    config.port = actual_port;

    let hub = Arc::new(RealtimeHub::default());
    let storage = Arc::new(StorageManager::new(&config.storage_dir)?);
    info!(storage_dir = %storage.base_dir().display(), "Upload storage initialized");

    let print_queue_service = Arc::new(PrintQueueService::with_default_repo(
        pool.clone(),
        storage.clone(),
        hub.clone(),
        config.clone(),
    ));

    spawn_auto_cleanup_task(print_queue_service.clone());

    let (_local_ip, local_url) = print_queue_service.resolve_public_endpoint();
    let bin_dir = storage
        .base_dir()
        .parent()
        .map(|p| p.join("bin"))
        .unwrap_or_else(|| PathBuf::from("./data/bin"));
    let tunnel_service = Arc::new(TunnelService::with_default_repo(
        pool.clone(),
        hub.clone(),
        bin_dir,
        actual_port,
        local_url.clone(),
    ));
    tunnel_service.auto_start_if_enabled().await;
    spawn_peer_responder(
        config.shop_name.clone(),
        actual_port,
        Some(tunnel_service.clone()),
        PEER_DISCOVERY_PORT,
    );

    let app = build_app_full(
        config,
        pool,
        hub,
        print_queue_service,
        Some(tunnel_service.clone()),
        UploadRateLimiter::default(),
    );

    info!(
        bind_addr = %listener.local_addr()?,
        customer_url = %format!("{}/", local_url),
        dashboard_url = %format!("http://127.0.0.1:{}/dashboard", actual_port),
        "ExaDrop is ready"
    );

    axum::serve(
        listener,
        app.into_make_service_with_connect_info::<SocketAddr>(),
    )
    .with_graceful_shutdown(shutdown_signal())
    .await
    .map_err(|e| Box::new(e) as Box<dyn std::error::Error>)?;

    let _ = tunnel_service.stop_tunnel().await;
    info!("ExaDrop shutdown completed cleanly");
    Ok(())
}

async fn shutdown_signal() {
    let ctrl_c = async {
        tokio::signal::ctrl_c()
            .await
            .expect("failed to install Ctrl+C handler");
    };

    #[cfg(unix)]
    let terminate = async {
        tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate())
            .expect("failed to install signal handler")
            .recv()
            .await;
    };

    #[cfg(not(unix))]
    let terminate = std::future::pending::<()>();

    tokio::select! {
        _ = ctrl_c => {
            tracing::info!("Received Ctrl+C signal, shutting down...");
        },
        _ = terminate => {
            tracing::info!("Received terminate signal, shutting down...");
        },
    }
}

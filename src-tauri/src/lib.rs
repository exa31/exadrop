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
use std::{net::SocketAddr, sync::Arc};
use tauri::{Manager, RunEvent, WebviewUrl, WebviewWindowBuilder};
use tracing::{error, info};

struct TunnelState(Arc<TunnelService>);

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    let app = tauri::Builder::default()
        .setup(|app| {
            let app_data_dir = app.path().app_data_dir()?;
            std::fs::create_dir_all(&app_data_dir)?;

            let mut config = AppConfig::for_desktop(&app_data_dir);
            init_logger(&config);

            info!(
                app = %config.app_name,
                data_dir = %app_data_dir.display(),
                "Starting ExaDrop desktop application..."
            );

            let (listener, actual_port, axum_app, dashboard_url, tunnel_service) =
                tauri::async_runtime::block_on(async {
                    let pool = create_sqlite_pool(&config.database_url)
                        .await
                        .map_err(|e| format!("Failed to open SQLite database: {}", e))?;
                    run_migrations(&pool)
                        .await
                        .map_err(|e| format!("Failed to run SQLite migrations: {}", e))?;

                    let (listener, actual_port) = bind_server_listener(&config.host, config.port)
                        .await
                        .map_err(|e| format!("Failed to bind local HTTP port: {}", e))?;
                    config.port = actual_port;

                    let hub = Arc::new(RealtimeHub::default());
                    let storage = Arc::new(
                        StorageManager::new(&config.storage_dir)
                            .map_err(|e| format!("Failed to initialize upload storage: {}", e))?,
                    );

                    let service = Arc::new(PrintQueueService::with_default_repo(
                        pool.clone(),
                        storage,
                        hub.clone(),
                        config.clone(),
                    ));

                    spawn_auto_cleanup_task(service.clone());

                    let (_ip, local_url) = service.resolve_public_endpoint();
                    let bin_dir = app_data_dir.join("bin");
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

                    info!(
                        customer_url = %format!("{}/", local_url),
                        dashboard_url = %format!("http://127.0.0.1:{}/dashboard", actual_port),
                        "ExaDrop embedded LAN server ready"
                    );

                    let axum_app = build_app_full(
                        config,
                        pool,
                        hub,
                        service,
                        Some(tunnel_service.clone()),
                        UploadRateLimiter::default(),
                    );
                    let dashboard_url = format!("http://127.0.0.1:{}/dashboard", actual_port);

                    Ok::<_, String>((
                        listener,
                        actual_port,
                        axum_app,
                        dashboard_url,
                        tunnel_service,
                    ))
                })
                .map_err(|msg| {
                    error!(error = %msg, "ExaDrop startup failed");
                    msg
                })?;

            app.manage(TunnelState(tunnel_service));

            tauri::async_runtime::spawn(async move {
                if let Err(err) = axum::serve(
                    listener,
                    axum_app.into_make_service_with_connect_info::<SocketAddr>(),
                )
                .await
                {
                    error!(error = %err, "Embedded Axum server stopped unexpectedly");
                }
            });

            let parsed_url: tauri::Url = dashboard_url.parse()?;
            WebviewWindowBuilder::new(app, "main", WebviewUrl::External(parsed_url))
                .title(format!("ExaDrop — Dashboard Kasir (:{})", actual_port))
                .inner_size(1280.0, 820.0)
                .min_inner_size(900.0, 620.0)
                .center()
                .build()?;

            Ok(())
        })
        .build(tauri::generate_context!())
        .expect("error while building ExaDrop desktop application");

    app.run(|app_handle, event| {
        if let RunEvent::Exit = event {
            if let Some(state) = app_handle.try_state::<TunnelState>() {
                let svc = state.0.clone();
                tauri::async_runtime::block_on(async move {
                    let _ = svc.stop_tunnel().await;
                });
            }
        }
    });
}

use std::{env, path::Path};

#[derive(Debug, Clone)]
pub struct AppConfig {
    // Application & Server
    pub app_name: String,
    pub environment: String,
    pub host: String,
    pub port: u16,

    // Logging
    pub log_level: String,

    // Embedded SQLite Database
    pub database_url: String,

    // Realtime Feature Flags
    pub realtime_enabled: bool,
    pub realtime_sse_enabled: bool,
    pub realtime_ws_enabled: bool,

    // Idempotency (optional middleware)
    pub idempotency_enabled: bool,
    pub idempotency_lifetime_hours: u64,
    pub idempotency_lock_timeout_seconds: u64,
    pub idempotency_header: String,

    // ExaDrop Print Shop / Captive Portal Upload
    pub shop_name: String,
    pub storage_dir: String,
    pub max_file_size_mb: u64,
    pub max_files_per_upload: usize,
    pub auto_cleanup_enabled: bool,
    pub auto_cleanup_hours: i64,
    pub auto_cleanup_interval_minutes: u64,
    pub public_host_hint: Option<String>,
}

impl AppConfig {
    pub fn from_env() -> Self {
        dotenvy::dotenv().ok();

        let app_name = env::var("APP_NAME").unwrap_or_else(|_| "ExaDrop".to_string());
        let environment = env::var("ENVIRONMENT").unwrap_or_else(|_| "production".to_string());

        let host = env::var("SERVER_HOST")
            .or_else(|_| env::var("APP_HOST"))
            .unwrap_or_else(|_| "0.0.0.0".to_string());

        let port = env::var("SERVER_PORT")
            .or_else(|_| env::var("APP_PORT"))
            .ok()
            .and_then(|p| p.parse().ok())
            .unwrap_or(8080);

        let log_level = env::var("LOG_LEVEL").unwrap_or_else(|_| "info".to_string());

        let database_url = env::var("DATABASE_URL")
            .unwrap_or_else(|_| "sqlite://./data/exadrop.db?mode=rwc".to_string());

        let realtime_enabled = parse_bool_env("REALTIME_ENABLED", true);
        let realtime_sse_enabled = realtime_enabled && parse_bool_env("REALTIME_SSE_ENABLED", true);
        let realtime_ws_enabled = realtime_enabled && parse_bool_env("REALTIME_WS_ENABLED", true);

        let idempotency_enabled = parse_bool_env("IDEMPOTENCY_ENABLED", false);
        let idempotency_lifetime_hours = env::var("IDEMPOTENCY_LIFETIME_HOURS")
            .ok()
            .and_then(|v| v.parse().ok())
            .unwrap_or(24);
        let idempotency_lock_timeout_seconds = env::var("IDEMPOTENCY_LOCK_TIMEOUT_SECONDS")
            .ok()
            .and_then(|v| v.parse().ok())
            .unwrap_or(30);
        let idempotency_header =
            env::var("IDEMPOTENCY_HEADER").unwrap_or_else(|_| "Idempotency-Key".to_string());

        let shop_name =
            env::var("SHOP_NAME").unwrap_or_else(|_| "ExaDrop Print Center".to_string());
        let storage_dir = env::var("STORAGE_DIR").unwrap_or_else(|_| "./data/uploads".to_string());
        let max_file_size_mb = env::var("MAX_FILE_SIZE_MB")
            .ok()
            .and_then(|v| v.parse::<u64>().ok())
            .filter(|&v| v > 0)
            .unwrap_or(25);
        let max_files_per_upload = env::var("MAX_FILES_PER_UPLOAD")
            .ok()
            .and_then(|v| v.parse::<usize>().ok())
            .filter(|&v| v > 0)
            .unwrap_or(20);
        let auto_cleanup_enabled = parse_bool_env("AUTO_CLEANUP_ENABLED", true);
        let auto_cleanup_hours = env::var("AUTO_CLEANUP_HOURS")
            .ok()
            .and_then(|v| v.parse::<i64>().ok())
            .filter(|&v| v > 0)
            .unwrap_or(24);
        let auto_cleanup_interval_minutes = env::var("AUTO_CLEANUP_INTERVAL_MINUTES")
            .ok()
            .and_then(|v| v.parse::<u64>().ok())
            .filter(|&v| v > 0)
            .unwrap_or(30);
        let public_host_hint = env::var("PUBLIC_HOST_HINT")
            .ok()
            .map(|s| s.trim().trim_end_matches('/').to_string())
            .filter(|s| !s.is_empty());

        Self {
            app_name,
            environment,
            host,
            port,
            log_level,
            database_url,
            realtime_enabled,
            realtime_sse_enabled,
            realtime_ws_enabled,
            idempotency_enabled,
            idempotency_lifetime_hours,
            idempotency_lock_timeout_seconds,
            idempotency_header,
            shop_name,
            storage_dir,
            max_file_size_mb,
            max_files_per_upload,
            auto_cleanup_enabled,
            auto_cleanup_hours,
            auto_cleanup_interval_minutes,
            public_host_hint,
        }
    }

    /// Builds desktop configuration storing SQLite DB and uploaded files inside the OS app data dir
    /// (unless explicitly overridden by environment variables).
    pub fn for_desktop(app_data_dir: &Path) -> Self {
        let mut cfg = Self::from_env();

        if env::var("DATABASE_URL").is_err() {
            let db_path = app_data_dir.join("exadrop.db");
            let normalized = db_path.to_string_lossy().replace('\\', "/");
            cfg.database_url = format!("sqlite://{}?mode=rwc", normalized);
        }

        if env::var("STORAGE_DIR").is_err() {
            cfg.storage_dir = app_data_dir.join("uploads").to_string_lossy().to_string();
        }

        cfg
    }
}

fn parse_bool_env(key: &str, default: bool) -> bool {
    env::var(key)
        .map(|v| matches!(v.trim().to_ascii_lowercase().as_str(), "true" | "1" | "yes"))
        .unwrap_or(default)
}

use qrcode::{render::svg, QrCode};
use sqlx::SqlitePool;
use std::{collections::HashMap, path::PathBuf, sync::Arc};

use crate::{
    constants::codes::{CODE_TUNNEL_BINARY_MISSING, CODE_TUNNEL_INVALID_CONFIG},
    modules::tunnel::{
        dto::{
            is_valid_tunnel_mode, InstallCloudflaredResponse, QrQuery, TunnelSettingsView,
            TunnelStatusResponse, UpdateTunnelSettingsRequest, MODE_CLOUDFLARE_NAMED,
            MODE_CLOUDFLARE_QUICK, MODE_CUSTOM, MODE_OFF,
        },
        process::{download_cloudflared, find_cloudflared_binary, TunnelProcessManager},
        repository::{SettingsRepository, SqliteSettingsRepository},
    },
    pkg::{
        errors::AppError,
        realtime::RealtimeHub,
        security::{hash_pin, secure_eq},
    },
};

const KEY_TUNNEL_MODE: &str = "tunnel_mode";
const KEY_TUNNEL_TOKEN: &str = "tunnel_token";
const KEY_TUNNEL_CUSTOM_URL: &str = "tunnel_custom_url";
const KEY_TUNNEL_AUTO_START: &str = "tunnel_auto_start";
const KEY_REMOTE_PIN_HASH: &str = "remote_dashboard_pin_hash";

pub struct TunnelService {
    pool: SqlitePool,
    repo: Arc<dyn SettingsRepository>,
    process: Arc<TunnelProcessManager>,
    hub: Arc<RealtimeHub>,
    bin_dir: PathBuf,
    local_port: u16,
    lan_url: String,
}

impl TunnelService {
    pub fn new(
        pool: SqlitePool,
        repo: Arc<dyn SettingsRepository>,
        hub: Arc<RealtimeHub>,
        bin_dir: PathBuf,
        local_port: u16,
        lan_url: String,
    ) -> Self {
        Self {
            pool,
            repo,
            process: Arc::new(TunnelProcessManager::new()),
            hub,
            bin_dir,
            local_port,
            lan_url,
        }
    }

    pub fn with_default_repo(
        pool: SqlitePool,
        hub: Arc<RealtimeHub>,
        bin_dir: PathBuf,
        local_port: u16,
        lan_url: String,
    ) -> Self {
        let repo = Arc::new(SqliteSettingsRepository::new(pool.clone()));
        Self::new(pool, repo, hub, bin_dir, local_port, lan_url)
    }

    pub fn lan_url(&self) -> &str {
        &self.lan_url
    }

    pub async fn get_status(&self) -> Result<TunnelStatusResponse, AppError> {
        let map = self.repo.get_all().await?;
        let settings = build_settings_view(&map);
        let snap = self.process.snapshot().await;
        let bin = find_cloudflared_binary(&self.bin_dir);

        Ok(TunnelStatusResponse {
            state: snap.state,
            mode: if snap.mode == MODE_OFF {
                settings.tunnel_mode.clone()
            } else {
                snap.mode
            },
            public_url: snap.public_url,
            lan_url: self.lan_url.clone(),
            cloudflared_installed: bin.is_some(),
            cloudflared_path: bin.map(|p| p.to_string_lossy().to_string()),
            started_at: snap.started_at,
            last_error: snap.last_error,
            settings,
        })
    }

    pub async fn update_settings(
        &self,
        req: UpdateTunnelSettingsRequest,
    ) -> Result<TunnelStatusResponse, AppError> {
        let mode = req.tunnel_mode.trim().to_ascii_lowercase();
        if !is_valid_tunnel_mode(&mode) {
            return Err(AppError::bad_request(
                format!("Invalid tunnel mode '{}'", req.tunnel_mode),
                CODE_TUNNEL_INVALID_CONFIG,
            ));
        }

        let mut pairs: Vec<(String, String)> = vec![(KEY_TUNNEL_MODE.to_string(), mode)];

        if req.clear_tunnel_token.unwrap_or(false) {
            pairs.push((KEY_TUNNEL_TOKEN.to_string(), String::new()));
        } else if let Some(token) = req.tunnel_token {
            let trimmed = token.trim();
            if !trimmed.is_empty() {
                pairs.push((KEY_TUNNEL_TOKEN.to_string(), trimmed.to_string()));
            }
        }

        if let Some(custom_url) = req.tunnel_custom_url {
            let trimmed = custom_url.trim().trim_end_matches('/').to_string();
            if !trimmed.is_empty()
                && !trimmed.starts_with("http://")
                && !trimmed.starts_with("https://")
            {
                return Err(AppError::bad_request(
                    "Public URL must start with http:// or https://",
                    CODE_TUNNEL_INVALID_CONFIG,
                ));
            }
            pairs.push((KEY_TUNNEL_CUSTOM_URL.to_string(), trimmed));
        }

        if let Some(auto_start) = req.tunnel_auto_start {
            pairs.push((KEY_TUNNEL_AUTO_START.to_string(), auto_start.to_string()));
        }

        if req.clear_remote_dashboard_pin.unwrap_or(false) {
            pairs.push((KEY_REMOTE_PIN_HASH.to_string(), String::new()));
        } else if let Some(pin) = req.remote_dashboard_pin {
            let trimmed = pin.trim();
            if !trimmed.is_empty() {
                if trimmed.len() < 4 || trimmed.len() > 32 {
                    return Err(AppError::bad_request(
                        "Remote dashboard PIN must be between 4 and 32 characters",
                        CODE_TUNNEL_INVALID_CONFIG,
                    ));
                }
                pairs.push((KEY_REMOTE_PIN_HASH.to_string(), hash_pin(trimmed)));
            }
        }

        let mut tx = self.pool.begin().await?;
        self.repo.upsert_many(&mut tx, &pairs).await?;
        tx.commit().await?;

        tracing::info!("Tunnel and security settings updated");
        self.get_status().await
    }

    pub async fn start_tunnel(&self) -> Result<TunnelStatusResponse, AppError> {
        let map = self.repo.get_all().await?;
        let mode = map
            .get(KEY_TUNNEL_MODE)
            .map(String::as_str)
            .unwrap_or(MODE_OFF);

        match mode {
            MODE_OFF => {
                return Err(AppError::bad_request(
                    "Select a tunnel mode before starting online access",
                    CODE_TUNNEL_INVALID_CONFIG,
                ));
            }
            MODE_CLOUDFLARE_QUICK => {
                let binary = find_cloudflared_binary(&self.bin_dir).ok_or_else(|| {
                    AppError::bad_request(
                        "cloudflared is not installed. Click 'Download cloudflared' first.",
                        CODE_TUNNEL_BINARY_MISSING,
                    )
                })?;
                self.process
                    .start_quick(&binary, self.local_port, self.hub.clone())
                    .await?;
            }
            MODE_CLOUDFLARE_NAMED => {
                let token = map
                    .get(KEY_TUNNEL_TOKEN)
                    .map(|s| s.trim())
                    .filter(|s| !s.is_empty())
                    .ok_or_else(|| {
                        AppError::bad_request(
                            "Cloudflare Tunnel token is required for Named Tunnel mode",
                            CODE_TUNNEL_INVALID_CONFIG,
                        )
                    })?;
                let binary = find_cloudflared_binary(&self.bin_dir).ok_or_else(|| {
                    AppError::bad_request(
                        "cloudflared is not installed. Click 'Download cloudflared' first.",
                        CODE_TUNNEL_BINARY_MISSING,
                    )
                })?;
                let custom_url = map
                    .get(KEY_TUNNEL_CUSTOM_URL)
                    .map(|s| s.trim().to_string())
                    .filter(|s| !s.is_empty());
                self.process
                    .start_named(&binary, token, custom_url, self.hub.clone())
                    .await?;
            }
            MODE_CUSTOM => {
                let custom_url = map
                    .get(KEY_TUNNEL_CUSTOM_URL)
                    .map(|s| s.trim().to_string())
                    .filter(|s| !s.is_empty())
                    .ok_or_else(|| {
                        AppError::bad_request(
                            "Custom public URL is required for Custom Tunnel mode",
                            CODE_TUNNEL_INVALID_CONFIG,
                        )
                    })?;
                self.process
                    .start_custom(custom_url, self.hub.clone())
                    .await;
            }
            _ => {
                return Err(AppError::bad_request(
                    "Unsupported tunnel mode",
                    CODE_TUNNEL_INVALID_CONFIG,
                ));
            }
        }

        self.get_status().await
    }

    pub async fn stop_tunnel(&self) -> Result<TunnelStatusResponse, AppError> {
        self.process.stop(self.hub.clone()).await;
        self.get_status().await
    }

    pub async fn install_cloudflared(&self) -> Result<InstallCloudflaredResponse, AppError> {
        let path = download_cloudflared(&self.bin_dir).await?;
        Ok(InstallCloudflaredResponse {
            installed: true,
            path: path.to_string_lossy().to_string(),
        })
    }

    pub async fn auto_start_if_enabled(&self) {
        let Ok(map) = self.repo.get_all().await else {
            return;
        };
        let auto_start = map
            .get(KEY_TUNNEL_AUTO_START)
            .is_some_and(|v| v.eq_ignore_ascii_case("true"));
        let mode = map
            .get(KEY_TUNNEL_MODE)
            .map(String::as_str)
            .unwrap_or(MODE_OFF);

        if auto_start && mode != MODE_OFF {
            tracing::info!(mode = %mode, "Auto-starting configured online tunnel");
            if let Err(err) = self.start_tunnel().await {
                tracing::warn!(error = %err, "Tunnel auto-start failed");
            }
        }
    }

    pub async fn active_public_url(&self) -> Option<String> {
        self.process.active_public_url().await
    }

    pub async fn remote_pin_hash(&self) -> Option<String> {
        self.repo
            .get_all()
            .await
            .ok()
            .and_then(|m| m.get(KEY_REMOTE_PIN_HASH).cloned())
            .filter(|s| !s.trim().is_empty())
    }

    pub async fn verify_remote_pin(&self, pin: &str) -> Result<Option<String>, AppError> {
        let Some(expected_hash) = self.remote_pin_hash().await else {
            return Ok(None);
        };
        let candidate = hash_pin(pin);
        if secure_eq(&candidate, &expected_hash) {
            Ok(Some(expected_hash))
        } else {
            Ok(None)
        }
    }

    pub async fn generate_qr_svg(&self, target: Option<&str>) -> Result<String, AppError> {
        self.generate_qr_svg_from_query(&QrQuery {
            target: target.map(str::to_string),
            ..Default::default()
        })
        .await
    }

    pub async fn generate_qr_svg_from_query(&self, query: &QrQuery) -> Result<String, AppError> {
        let mode = query
            .target
            .as_deref()
            .map(|s| s.trim().to_ascii_lowercase())
            .unwrap_or_default();

        let payload = match mode.as_str() {
            "wifi" => {
                let ssid = query.ssid.as_deref().unwrap_or("PRINT-EXADROP");
                build_wifi_qr_payload(ssid, query.password.as_deref())
            }
            "domain" | "custom" => {
                let custom = query
                    .text
                    .as_deref()
                    .map(str::trim)
                    .filter(|s| {
                        !s.is_empty()
                            && s.len() <= 256
                            && (s.starts_with("http://") || s.starts_with("https://"))
                    })
                    .map(str::to_string);
                custom.unwrap_or_else(|| {
                    if self.local_port == 80 {
                        "http://print.lokal".to_string()
                    } else {
                        format!("http://print.lokal:{}", self.local_port)
                    }
                })
            }
            "tunnel" | "online" => self
                .active_public_url()
                .await
                .unwrap_or_else(|| self.lan_url.clone()),
            _ => self.lan_url.clone(),
        };

        let code = QrCode::new(payload.as_bytes()).map_err(|e| {
            AppError::internal(format!("Failed to generate QR code for payload: {}", e))
        })?;

        let svg_xml = code
            .render::<svg::Color>()
            .min_dimensions(240, 240)
            .quiet_zone(true)
            .dark_color(svg::Color("#0f172a"))
            .light_color(svg::Color("#ffffff"))
            .build();

        Ok(svg_xml)
    }
}

/// Escapes special characters per the standard ZXing `WIFI:` QR code specification.
fn escape_wifi_qr_field(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    for ch in input.chars() {
        if ch.is_control() {
            continue;
        }
        if matches!(ch, '\\' | ';' | ',' | ':' | '"') {
            out.push('\\');
        }
        out.push(ch);
    }
    out
}

/// Builds a standard Wi-Fi auto-connect QR string (`WIFI:T:nopass;S:...;;` or `WPA`).
pub fn build_wifi_qr_payload(ssid: &str, password: Option<&str>) -> String {
    let clean_ssid: String = ssid
        .trim()
        .chars()
        .filter(|c| !c.is_control())
        .take(32)
        .collect();
    let final_ssid = if clean_ssid.is_empty() {
        "PRINT-EXADROP"
    } else {
        clean_ssid.as_str()
    };
    let esc_ssid = escape_wifi_qr_field(final_ssid);
    let clean_pw = password.map(str::trim).filter(|s| !s.is_empty());
    match clean_pw {
        Some(pw) => format!("WIFI:T:WPA;S:{};P:{};;", esc_ssid, escape_wifi_qr_field(pw)),
        None => format!("WIFI:T:nopass;S:{};;", esc_ssid),
    }
}

fn build_settings_view(map: &HashMap<String, String>) -> TunnelSettingsView {
    let tunnel_mode = map
        .get(KEY_TUNNEL_MODE)
        .filter(|m| is_valid_tunnel_mode(m))
        .cloned()
        .unwrap_or_else(|| MODE_OFF.to_string());
    let has_tunnel_token = map
        .get(KEY_TUNNEL_TOKEN)
        .is_some_and(|s| !s.trim().is_empty());
    let tunnel_custom_url = map.get(KEY_TUNNEL_CUSTOM_URL).cloned().unwrap_or_default();
    let tunnel_auto_start = map
        .get(KEY_TUNNEL_AUTO_START)
        .is_some_and(|v| v.eq_ignore_ascii_case("true"));
    let has_remote_dashboard_pin = map
        .get(KEY_REMOTE_PIN_HASH)
        .is_some_and(|s| !s.trim().is_empty());

    TunnelSettingsView {
        tunnel_mode,
        has_tunnel_token,
        tunnel_custom_url,
        tunnel_auto_start,
        has_remote_dashboard_pin,
    }
}

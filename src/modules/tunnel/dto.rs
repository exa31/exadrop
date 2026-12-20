use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use validator::Validate;

pub const MODE_OFF: &str = "off";
pub const MODE_CLOUDFLARE_QUICK: &str = "cloudflare_quick";
pub const MODE_CLOUDFLARE_NAMED: &str = "cloudflare_named";
pub const MODE_CUSTOM: &str = "custom";

pub const STATE_STOPPED: &str = "stopped";
pub const STATE_STARTING: &str = "starting";
pub const STATE_RUNNING: &str = "running";
pub const STATE_ERROR: &str = "error";

pub fn is_valid_tunnel_mode(mode: &str) -> bool {
    matches!(
        mode,
        MODE_OFF | MODE_CLOUDFLARE_QUICK | MODE_CLOUDFLARE_NAMED | MODE_CUSTOM
    )
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TunnelSettingsView {
    pub tunnel_mode: String,
    pub has_tunnel_token: bool,
    pub tunnel_custom_url: String,
    pub tunnel_auto_start: bool,
    pub upload_access_code_enabled: bool,
    pub upload_access_code: String,
    pub has_remote_dashboard_pin: bool,
}

#[derive(Debug, Clone, Deserialize, Validate)]
pub struct UpdateTunnelSettingsRequest {
    #[validate(length(min = 1, max = 40, message = "Tunnel mode is required"))]
    pub tunnel_mode: String,
    pub tunnel_token: Option<String>,
    pub clear_tunnel_token: Option<bool>,
    pub tunnel_custom_url: Option<String>,
    pub tunnel_auto_start: Option<bool>,
    pub upload_access_code: Option<String>,
    pub remote_dashboard_pin: Option<String>,
    pub clear_remote_dashboard_pin: Option<bool>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TunnelStatusResponse {
    pub state: String,
    pub mode: String,
    pub public_url: Option<String>,
    pub lan_url: String,
    pub cloudflared_installed: bool,
    pub cloudflared_path: Option<String>,
    pub started_at: Option<DateTime<Utc>>,
    pub last_error: Option<String>,
    pub settings: TunnelSettingsView,
}

#[derive(Debug, Clone, Deserialize, Validate)]
pub struct VerifyPinRequest {
    #[validate(length(min = 1, max = 32, message = "PIN is required"))]
    pub pin: String,
}

#[derive(Debug, Clone, Deserialize)]
pub struct QrQuery {
    pub target: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct InstallCloudflaredResponse {
    pub installed: bool,
    pub path: String,
}

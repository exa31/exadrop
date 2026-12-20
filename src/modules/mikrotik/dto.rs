use serde::{Deserialize, Serialize};
use validator::Validate;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DiscoveredRouter {
    pub host: String,
    pub api_port: u16,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub identity: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub mac: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub board: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub version: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub interface: Option<String>,
    pub source: String,
}

#[derive(Debug, Clone, Deserialize, Validate)]
pub struct MikrotikConnectRequest {
    #[validate(length(min = 1, max = 100, message = "Router IP/host is required"))]
    pub host: String,
    pub port: Option<u16>,
    pub ftp_port: Option<u16>,
    #[validate(length(min = 1, max = 64, message = "Username is required"))]
    pub username: String,
    #[serde(default)]
    pub password: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct HotspotInfo {
    pub name: String,
    pub interface: String,
    pub profile: String,
    pub html_directory: String,
    pub disabled: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DhcpLeaseInfo {
    pub id: String,
    pub address: String,
    pub host_name: String,
    pub mac_address: String,
    pub server: String,
    pub status: String,
    pub dynamic: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WirelessInterfaceInfo {
    pub name: String,
    pub ssid: String,
    pub mode: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub master_interface: Option<String>,
    pub disabled: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MikrotikInspectResponse {
    pub host: String,
    pub port: u16,
    pub identity: String,
    pub board_name: String,
    pub version: String,
    pub uptime: String,
    pub ftp_enabled: bool,
    pub ftp_port: u16,
    pub ip_addresses: Vec<String>,
    pub hotspots: Vec<HotspotInfo>,
    pub dhcp_leases: Vec<DhcpLeaseInfo>,
    pub wireless_interfaces: Vec<WirelessInterfaceInfo>,
    pub has_virtual_ap: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub virtual_ap_ssid: Option<String>,
    pub has_exadrop_walled_garden: bool,
    pub has_exadrop_dns: bool,
    pub suggested_server_ip: String,
    pub server_port: u16,
}

#[derive(Debug, Clone, Deserialize, Validate)]
pub struct MikrotikApplyRequest {
    #[validate(length(min = 1, max = 100, message = "Router IP/host is required"))]
    pub host: String,
    pub port: Option<u16>,
    pub ftp_port: Option<u16>,
    #[validate(length(min = 1, max = 64, message = "Username is required"))]
    pub username: String,
    #[serde(default)]
    pub password: String,
    #[validate(length(min = 7, max = 45, message = "Valid cashier server IP is required"))]
    pub server_ip: String,
    pub server_port: Option<u16>,
    #[serde(default = "default_true")]
    pub add_walled_garden: bool,
    #[serde(default)]
    pub add_dns_static: bool,
    pub dns_name: Option<String>,
    #[serde(default)]
    pub make_dhcp_static: bool,
    #[serde(default = "default_setup_mode")]
    pub setup_mode: String,
    pub virtual_ap_master_iface: Option<String>,
    pub virtual_ap_ssid: Option<String>,
    pub virtual_ap_subnet: Option<String>,
    #[serde(default = "default_true")]
    pub block_internet: bool,
    #[serde(default = "default_login_mode")]
    pub login_html_mode: String,
    pub hotspot_html_dir: Option<String>,
}

fn default_true() -> bool {
    true
}

fn default_setup_mode() -> String {
    "existing_hotspot".to_string()
}

fn default_login_mode() -> String {
    "inject_button".to_string()
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ApplyStepResult {
    pub step: String,
    pub status: String,
    pub detail: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MikrotikApplyResponse {
    pub steps: Vec<ApplyStepResult>,
    pub exadrop_url: String,
}

#[derive(Debug, Clone, Deserialize, Validate)]
pub struct MikrotikRestoreRequest {
    #[validate(length(min = 1, max = 100, message = "Router IP/host is required"))]
    pub host: String,
    pub ftp_port: Option<u16>,
    #[validate(length(min = 1, max = 64, message = "Username is required"))]
    pub username: String,
    #[serde(default)]
    pub password: String,
    pub hotspot_html_dir: Option<String>,
}

#[derive(Debug, Clone, Deserialize, Validate)]
pub struct MikrotikRemoveVirtualApRequest {
    #[validate(length(min = 1, max = 100, message = "Router IP/host is required"))]
    pub host: String,
    pub port: Option<u16>,
    pub ftp_port: Option<u16>,
    #[validate(length(min = 1, max = 64, message = "Username is required"))]
    pub username: String,
    #[serde(default)]
    pub password: String,
    pub hotspot_html_dir: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MikrotikRemoveVirtualApResponse {
    pub steps: Vec<ApplyStepResult>,
}

#[derive(Debug, Clone, Deserialize, Validate)]
pub struct MikrotikSwitchServerRequest {
    #[validate(length(min = 1, max = 100, message = "Router IP/host is required"))]
    pub host: String,
    pub port: Option<u16>,
    #[validate(length(min = 1, max = 64, message = "Username is required"))]
    pub username: String,
    #[serde(default)]
    pub password: String,
    #[validate(length(min = 7, max = 45, message = "Valid cashier server IP is required"))]
    pub server_ip: String,
    pub server_port: Option<u16>,
    pub dns_name: Option<String>,
    #[serde(default)]
    pub make_dhcp_static: bool,
}

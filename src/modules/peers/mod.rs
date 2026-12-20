use axum::{
    extract::State,
    response::IntoResponse,
    routing::{get, post},
    Router,
};
use serde::{Deserialize, Serialize};
use socket2::{Domain, Protocol, Socket, Type};
use std::{
    collections::BTreeMap,
    net::{IpAddr, Ipv4Addr, SocketAddr},
    sync::Arc,
    time::{Duration, Instant},
};
use tokio::net::UdpSocket;
use validator::Validate;

use crate::{
    constants::codes::CODE_BAD_REQUEST,
    modules::{print_queue::storage::detect_local_ipv4, tunnel::service::TunnelService},
    pkg::{errors::AppError, response::BaseResponse, validation::ValidatedJson},
};

pub const PEER_DISCOVERY_PORT: u16 = 45871;
pub const PEER_PROBE_MAGIC: &[u8] = b"EXADROP_DISCOVER_V1";
pub const PEER_ANNOUNCE_MAGIC: &str = "EXADROP_SERVER_V1";

#[derive(Debug, Clone, Serialize, Deserialize)]
struct PeerAnnouncementPacket {
    pub magic: String,
    pub shop_name: String,
    pub host: String,
    pub port: u16,
    pub hostname: String,
    pub version: String,
    pub has_remote_pin: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct DiscoveredPeer {
    pub host: String,
    pub port: u16,
    pub shop_name: String,
    pub hostname: String,
    pub version: String,
    pub has_remote_pin: bool,
    pub dashboard_url: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PeerDiscoveryResponse {
    pub self_ip: String,
    pub self_port: u16,
    pub self_hostname: String,
    pub self_has_remote_pin: bool,
    pub peers: Vec<DiscoveredPeer>,
}

#[derive(Clone)]
struct PeersState {
    local_port: u16,
    tunnel: Option<Arc<TunnelService>>,
}

/// Parses a UDP peer announcement packet into a `DiscoveredPeer`.
/// Falls back to `sender_ip` if the announced host is empty or loopback.
pub fn parse_peer_announcement(payload: &[u8], sender_ip: IpAddr) -> Option<DiscoveredPeer> {
    let pkt: PeerAnnouncementPacket = serde_json::from_slice(payload).ok()?;
    if pkt.magic != PEER_ANNOUNCE_MAGIC || pkt.port == 0 {
        return None;
    }
    let trimmed = pkt.host.trim();
    let host =
        if trimmed.is_empty() || trimmed == "127.0.0.1" || trimmed == "0.0.0.0" || trimmed == "::1"
        {
            sender_ip.to_string()
        } else {
            trimmed.to_string()
        };
    let dashboard_url = if pkt.port == 80 {
        format!("http://{}/dashboard", host)
    } else {
        format!("http://{}:{}/dashboard", host, pkt.port)
    };
    Some(DiscoveredPeer {
        host,
        port: pkt.port,
        shop_name: pkt.shop_name,
        hostname: pkt.hostname,
        version: pkt.version,
        has_remote_pin: pkt.has_remote_pin,
        dashboard_url,
    })
}

/// Returns a clean local hostname without spawning external commands or panicking.
pub fn detect_hostname() -> String {
    for key in ["COMPUTERNAME", "HOSTNAME"] {
        if let Ok(val) = std::env::var(key) {
            let trimmed = val.trim();
            if !trimmed.is_empty() {
                return trimmed.chars().take(64).collect();
            }
        }
    }
    if let Ok(content) = std::fs::read_to_string("/etc/hostname") {
        let trimmed = content.trim();
        if !trimmed.is_empty() {
            return trimmed.chars().take(64).collect();
        }
    }
    "ExaDrop-PC".to_string()
}

fn collect_broadcast_targets(target_port: u16) -> Vec<SocketAddr> {
    let mut targets = vec![SocketAddr::new(
        IpAddr::V4(Ipv4Addr::BROADCAST),
        target_port,
    )];
    if let Ok(ifaces) = if_addrs::get_if_addrs() {
        for iface in ifaces {
            if iface.is_loopback() {
                continue;
            }
            if let if_addrs::IfAddr::V4(v4) = iface.addr {
                if let Some(bcast) = v4.broadcast {
                    let addr = SocketAddr::new(IpAddr::V4(bcast), target_port);
                    if !targets.contains(&addr) {
                        targets.push(addr);
                    }
                } else {
                    let ip_u = u32::from(v4.ip);
                    let mask_u = u32::from(v4.netmask);
                    if mask_u != u32::MAX && mask_u != 0 {
                        let bcast = Ipv4Addr::from(ip_u | !mask_u);
                        let addr = SocketAddr::new(IpAddr::V4(bcast), target_port);
                        if !targets.contains(&addr) {
                            targets.push(addr);
                        }
                    }
                }
            }
        }
    }
    // Include loopback probe only on non-default ports (used by deterministic integration tests).
    if target_port != PEER_DISCOVERY_PORT {
        targets.push(SocketAddr::new(
            IpAddr::V4(Ipv4Addr::LOCALHOST),
            target_port,
        ));
    }
    targets
}

/// Spawns a lightweight background UDP responder answering `EXADROP_DISCOVER_V1` probes
/// so other ExaDrop cashier PCs on the same LAN can auto-discover this server.
pub fn spawn_peer_responder(
    shop_name: String,
    local_port: u16,
    tunnel: Option<Arc<TunnelService>>,
    bind_port: u16,
) {
    tokio::spawn(async move {
        let std_sock = match bind_reusable_udp(bind_port) {
            Ok(s) => s,
            Err(e) => {
                tracing::debug!(port = bind_port, error = %e, "LAN peer discovery responder skipped");
                return;
            }
        };
        let sock = match UdpSocket::from_std(std_sock) {
            Ok(s) => s,
            Err(e) => {
                tracing::debug!(port = bind_port, error = %e, "Failed to wrap UDP discovery socket");
                return;
            }
        };

        tracing::info!(
            udp_port = bind_port,
            http_port = local_port,
            "ExaDrop LAN peer discovery responder listening"
        );

        let hostname = detect_hostname();
        let mut buf = [0u8; 512];
        loop {
            let Ok((len, src)) = sock.recv_from(&mut buf).await else {
                continue;
            };
            if &buf[..len] != PEER_PROBE_MAGIC {
                continue;
            }
            let has_remote_pin = match &tunnel {
                Some(svc) => svc.remote_pin_hash().await.is_some(),
                None => false,
            };
            let host = detect_local_ipv4().unwrap_or_default();
            let pkt = PeerAnnouncementPacket {
                magic: PEER_ANNOUNCE_MAGIC.to_string(),
                shop_name: shop_name.clone(),
                host,
                port: local_port,
                hostname: hostname.clone(),
                version: env!("CARGO_PKG_VERSION").to_string(),
                has_remote_pin,
            };
            if let Ok(json) = serde_json::to_vec(&pkt) {
                let _ = sock.send_to(&json, src).await;
            }
        }
    });
}

fn bind_reusable_udp(port: u16) -> std::io::Result<std::net::UdpSocket> {
    let socket = Socket::new(Domain::IPV4, Type::DGRAM, Some(Protocol::UDP))?;
    let _ = socket.set_reuse_address(true);
    #[cfg(unix)]
    let _ = socket.set_reuse_port(true);
    let _ = socket.set_broadcast(true);
    let addr: SocketAddr = SocketAddr::new(IpAddr::V4(Ipv4Addr::UNSPECIFIED), port);
    socket.bind(&addr.into())?;
    let std_sock: std::net::UdpSocket = socket.into();
    std_sock.set_nonblocking(true)?;
    Ok(std_sock)
}

/// Broadcasts `EXADROP_DISCOVER_V1` across all local LAN/Wi-Fi subnets and collects replies.
pub async fn discover_peers(
    self_ip: &str,
    self_port: u16,
    target_port: u16,
    timeout_ms: u64,
) -> Vec<DiscoveredPeer> {
    let sock = match UdpSocket::bind("0.0.0.0:0").await {
        Ok(s) => s,
        Err(e) => {
            tracing::warn!(error = %e, "Failed to open UDP socket for peer discovery");
            return Vec::new();
        }
    };
    let _ = sock.set_broadcast(true);

    for target in collect_broadcast_targets(target_port) {
        let _ = sock.send_to(PEER_PROBE_MAGIC, target).await;
    }

    let deadline = Instant::now() + Duration::from_millis(timeout_ms);
    let mut found: BTreeMap<(String, u16), DiscoveredPeer> = BTreeMap::new();
    let mut buf = [0u8; 2048];

    while let Some(remaining) = deadline.checked_duration_since(Instant::now()) {
        if remaining.is_zero() {
            break;
        }
        match tokio::time::timeout(remaining, sock.recv_from(&mut buf)).await {
            Ok(Ok((len, src))) => {
                if let Some(peer) = parse_peer_announcement(&buf[..len], src.ip()) {
                    if peer.host == self_ip && peer.port == self_port {
                        continue;
                    }
                    found.insert((peer.host.clone(), peer.port), peer);
                }
            }
            _ => break,
        }
    }

    found.into_values().collect()
}

#[derive(Debug, Clone, Deserialize, Validate)]
pub struct OpenBrowserRequest {
    #[validate(length(min = 8, max = 512, message = "Valid URL is required"))]
    pub url: String,
}

/// Validates that a URL is strictly `http://` or `https://` with no whitespace or control characters.
pub fn validate_browser_url(raw: &str) -> Result<String, AppError> {
    let trimmed = raw.trim();
    if trimmed.is_empty() || trimmed.len() > 512 {
        return Err(AppError::bad_request(
            "Invalid URL length",
            CODE_BAD_REQUEST,
        ));
    }
    if trimmed
        .chars()
        .any(|c| c.is_control() || c.is_ascii_whitespace())
    {
        return Err(AppError::bad_request(
            "URL must not contain whitespace or control characters",
            CODE_BAD_REQUEST,
        ));
    }
    let rest = trimmed
        .strip_prefix("http://")
        .or_else(|| trimmed.strip_prefix("https://"))
        .ok_or_else(|| {
            AppError::bad_request(
                "Only http:// and https:// URLs can be opened in the browser",
                CODE_BAD_REQUEST,
            )
        })?;
    let host_part = rest.split('/').next().unwrap_or("");
    if host_part.is_empty() {
        return Err(AppError::bad_request(
            "URL must include a valid host",
            CODE_BAD_REQUEST,
        ));
    }
    Ok(trimmed.to_string())
}

/// Opens a validated `http(s)://` URL in the OS default browser (Chrome / Safari / Edge).
/// Uses `rundll32 url.dll,FileProtocolHandler` on Windows (never `cmd /C start`) to prevent
/// `&` query parameter truncation or shell injection.
pub fn open_url_in_os_browser(url: &str) -> Result<(), AppError> {
    let clean = validate_browser_url(url)?;

    #[cfg(target_os = "macos")]
    let mut cmd = {
        let mut c = tokio::process::Command::new("open");
        c.arg(&clean);
        c
    };

    #[cfg(target_os = "windows")]
    let mut cmd = {
        let mut c = tokio::process::Command::new("rundll32");
        c.args(["url.dll,FileProtocolHandler", &clean]);
        c
    };

    #[cfg(all(unix, not(target_os = "macos")))]
    let mut cmd = {
        let mut c = tokio::process::Command::new("xdg-open");
        c.arg(&clean);
        c
    };

    cmd.spawn().map_err(|e| {
        tracing::error!(error = %e, url = %clean, "Failed to open URL in OS browser");
        AppError::internal(format!("Failed to launch system browser: {}", e))
    })?;

    tracing::info!(url = %clean, "Opened URL in OS default browser");
    Ok(())
}

pub fn peers_router(local_port: u16, tunnel: Option<Arc<TunnelService>>) -> Router {
    let state = PeersState { local_port, tunnel };
    Router::new()
        .route("/discover", get(discover_peers_handler))
        .route("/open-browser", post(open_browser_handler))
        .with_state(state)
}

async fn open_browser_handler(
    ValidatedJson(payload): ValidatedJson<OpenBrowserRequest>,
) -> Result<impl IntoResponse, AppError> {
    open_url_in_os_browser(&payload.url)?;
    Ok(BaseResponse::ok_msg("Opened URL in system browser"))
}

async fn discover_peers_handler(State(state): State<PeersState>) -> impl IntoResponse {
    let self_ip = detect_local_ipv4().unwrap_or_else(|| "127.0.0.1".to_string());
    let self_has_remote_pin = match &state.tunnel {
        Some(svc) => svc.remote_pin_hash().await.is_some(),
        None => false,
    };
    let peers = discover_peers(&self_ip, state.local_port, PEER_DISCOVERY_PORT, 900).await;
    BaseResponse::success(
        PeerDiscoveryResponse {
            self_ip,
            self_port: state.local_port,
            self_hostname: detect_hostname(),
            self_has_remote_pin,
            peers,
        },
        "LAN ExaDrop peers scan completed",
    )
}

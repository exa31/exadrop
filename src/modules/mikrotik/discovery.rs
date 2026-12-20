use socket2::{Domain, Protocol, Socket, Type};
use std::{
    collections::{BTreeMap, BTreeSet, HashSet},
    net::{IpAddr, Ipv4Addr, SocketAddr, SocketAddrV4},
    sync::Arc,
    time::Duration,
};
use tokio::{
    net::{TcpStream, UdpSocket},
    sync::mpsc,
    task::JoinSet,
    time::{sleep, timeout, Instant},
};

use crate::{
    constants::codes::CODE_MIKROTIK_CONNECT_FAILED, modules::mikrotik::dto::DiscoveredRouter,
    pkg::errors::AppError,
};

const DEFAULT_API_PORT: u16 = 8728;
const MNDP_PORT: u16 = 5678;
const TCP_PROBE_TIMEOUT: Duration = Duration::from_millis(450);
const TCP_MAX_CONCURRENCY: usize = 64;

/// Classic 4-byte MNDP probe + WinBox 4 8-byte MNDP probe (TLV type 6, len 0).
const PROBE_CLASSIC: [u8; 4] = [0x00, 0x00, 0x00, 0x00];
const PROBE_WINBOX4: [u8; 8] = [0x00, 0x00, 0x00, 0x00, 0x00, 0x06, 0x00, 0x00];

#[derive(Debug, Clone)]
pub struct LocalLanIface {
    pub ip: Ipv4Addr,
    pub mask: u32,
    pub broadcast: Ipv4Addr,
}

/// Enumerates active non-loopback IPv4 LAN/Wi-Fi interfaces (skipping /32 VPN tunnels & link-local).
pub fn get_lan_interfaces() -> Vec<LocalLanIface> {
    let mut out = Vec::new();
    let mut seen_ips = HashSet::new();

    if let Ok(ifaces) = if_addrs::get_if_addrs() {
        for iface in ifaces {
            if iface.is_loopback() {
                continue;
            }
            if let if_addrs::IfAddr::V4(v4) = iface.addr {
                let ip = v4.ip;
                let mask = u32::from(v4.netmask);
                if mask == u32::MAX || ip.is_link_local() || ip.is_unspecified() {
                    continue;
                }
                if seen_ips.insert(ip) {
                    let broadcast = Ipv4Addr::from(u32::from(ip) | !mask);
                    out.push(LocalLanIface {
                        ip,
                        mask,
                        broadcast,
                    });
                }
            }
        }
    }

    out
}

fn create_udp_socket(bind_ip: Ipv4Addr, port: u16) -> Result<UdpSocket, String> {
    let sock = Socket::new(Domain::IPV4, Type::DGRAM, Some(Protocol::UDP))
        .map_err(|e| format!("Failed to create UDP socket: {}", e))?;
    let _ = sock.set_reuse_address(true);
    #[cfg(unix)]
    let _ = sock.set_reuse_port(true);
    sock.set_broadcast(true)
        .map_err(|e| format!("Failed to enable UDP broadcast: {}", e))?;
    sock.set_nonblocking(true)
        .map_err(|e| format!("Failed to set UDP socket nonblocking: {}", e))?;

    let addr = SocketAddrV4::new(bind_ip, port);
    sock.bind(&addr.into())
        .map_err(|e| format!("Failed to bind UDP {}:{}: {}", bind_ip, port, e))?;

    let std_sock: std::net::UdpSocket = sock.into();
    UdpSocket::from_std(std_sock).map_err(|e| format!("Failed to wrap Tokio UDP socket: {}", e))
}

/// Parses a MikroTik MNDP TLV packet (UDP port 5678) into a `DiscoveredRouter`.
pub fn parse_mndp_packet(data: &[u8], src_ip: IpAddr) -> Option<DiscoveredRouter> {
    if data.len() < 4 {
        return None;
    }

    let mut host = match src_ip {
        IpAddr::V4(v4) => v4.to_string(),
        IpAddr::V6(v6) => v6.to_string(),
    };
    let mut mac: Option<String> = None;
    let mut identity: Option<String> = None;
    let mut version: Option<String> = None;
    let mut board: Option<String> = None;
    let mut interface: Option<String> = None;

    let mut idx = 4usize;
    let mut parsed_tlv = false;

    while idx + 4 <= data.len() {
        let tlv_type = u16::from_be_bytes([data[idx], data[idx + 1]]);
        let tlv_len = u16::from_be_bytes([data[idx + 2], data[idx + 3]]) as usize;
        idx += 4;

        if idx + tlv_len > data.len() {
            break;
        }
        let val = &data[idx..idx + tlv_len];
        idx += tlv_len;
        parsed_tlv = true;

        match tlv_type {
            1 => {
                mac = Some(
                    val.iter()
                        .map(|b| format!("{:02X}", b))
                        .collect::<Vec<_>>()
                        .join(":"),
                );
            }
            5 => {
                let s = String::from_utf8_lossy(val).trim().to_string();
                if !s.is_empty() {
                    identity = Some(s);
                }
            }
            7 => {
                let s = String::from_utf8_lossy(val).trim().to_string();
                if !s.is_empty() {
                    version = Some(s);
                }
            }
            12 => {
                let s = String::from_utf8_lossy(val).trim().to_string();
                if !s.is_empty() {
                    board = Some(s);
                }
            }
            16 => {
                let s = String::from_utf8_lossy(val).trim().to_string();
                if !s.is_empty() {
                    interface = Some(s);
                }
            }
            17 if val.len() == 4 => {
                let ip = Ipv4Addr::new(val[0], val[1], val[2], val[3]);
                if !ip.is_unspecified() {
                    host = ip.to_string();
                }
            }
            _ => {}
        }
    }

    if !parsed_tlv || (mac.is_none() && version.is_none() && board.is_none()) {
        return None;
    }

    Some(DiscoveredRouter {
        host,
        api_port: DEFAULT_API_PORT,
        identity,
        mac,
        board,
        version,
        interface,
        source: "mndp".to_string(),
    })
}

async fn send_mndp_probes(sockets: &[(Arc<UdpSocket>, Vec<Ipv4Addr>)]) -> (usize, Option<String>) {
    let mut sent_ok = 0usize;
    let mut last_err: Option<String> = None;
    for (sock, targets) in sockets {
        for bcast in targets {
            let dst = SocketAddr::V4(SocketAddrV4::new(*bcast, MNDP_PORT));
            match sock.send_to(&PROBE_CLASSIC, dst).await {
                Ok(_) => sent_ok += 1,
                Err(e) => last_err = Some(e.to_string()),
            }
            match sock.send_to(&PROBE_WINBOX4, dst).await {
                Ok(_) => sent_ok += 1,
                Err(e) => last_err = Some(e.to_string()),
            }
        }
    }
    (sent_ok, last_err)
}

async fn discover_via_mndp(
    lan_ifaces: &[LocalLanIface],
    timeout_ms: u64,
) -> Result<Vec<DiscoveredRouter>, AppError> {
    let primary = create_udp_socket(Ipv4Addr::UNSPECIFIED, MNDP_PORT)
        .or_else(|_| create_udp_socket(Ipv4Addr::UNSPECIFIED, 0))
        .map_err(|e| {
            AppError::bad_request(
                format!(
                    "Local network UDP socket failed ({}). On macOS, enable System Settings -> Privacy & Security -> Local Network -> ExaDrop.",
                    e
                ),
                CODE_MIKROTIK_CONNECT_FAILED,
            )
        })?;
    let primary = Arc::new(primary);

    let mut all_broadcasts = vec![Ipv4Addr::BROADCAST];
    for iface in lan_ifaces {
        if !all_broadcasts.contains(&iface.broadcast) {
            all_broadcasts.push(iface.broadcast);
        }
    }

    let mut sockets: Vec<(Arc<UdpSocket>, Vec<Ipv4Addr>)> =
        vec![(Arc::clone(&primary), all_broadcasts)];

    for iface in lan_ifaces {
        if let Ok(if_sock) = create_udp_socket(iface.ip, 0) {
            sockets.push((
                Arc::new(if_sock),
                vec![iface.broadcast, Ipv4Addr::BROADCAST],
            ));
        }
    }

    let (tx, mut rx) = mpsc::channel::<DiscoveredRouter>(64);
    let mut handles = Vec::with_capacity(sockets.len());

    for (sock, _) in &sockets {
        let sock_clone = Arc::clone(sock);
        let tx_clone = tx.clone();
        handles.push(tokio::spawn(async move {
            let mut buf = vec![0u8; 2048];
            while let Ok((len, src)) = sock_clone.recv_from(&mut buf).await {
                if let Some(router) = parse_mndp_packet(&buf[..len], src.ip()) {
                    if tx_clone.send(router).await.is_err() {
                        break;
                    }
                }
            }
        }));
    }
    drop(tx);

    let (mut total_sent, mut last_err) = send_mndp_probes(&sockets).await;
    let start = Instant::now();
    let deadline = start + Duration::from_millis(timeout_ms.max(2200));
    let probe_2_at = start + Duration::from_millis(700);
    let probe_3_at = start + Duration::from_millis(1500);
    let mut sent_2 = false;
    let mut sent_3 = false;

    let mut found: BTreeMap<String, DiscoveredRouter> = BTreeMap::new();

    loop {
        let now = Instant::now();
        if now >= deadline {
            break;
        }
        if !sent_2 && now >= probe_2_at {
            sent_2 = true;
            let (s, e) = send_mndp_probes(&sockets).await;
            total_sent += s;
            if e.is_some() {
                last_err = e;
            }
        } else if !sent_3 && now >= probe_3_at {
            sent_3 = true;
            let (s, e) = send_mndp_probes(&sockets).await;
            total_sent += s;
            if e.is_some() {
                last_err = e;
            }
        }

        let wait_step = deadline
            .saturating_duration_since(now)
            .min(Duration::from_millis(160));
        tokio::select! {
            maybe = rx.recv() => {
                match maybe {
                    Some(router) => {
                        let key = router.mac.clone().unwrap_or_else(|| router.host.clone());
                        let should_insert = match found.get(&key) {
                            None => true,
                            Some(existing) => {
                                (existing.host == "0.0.0.0" && router.host != "0.0.0.0")
                                    || (existing.board.is_none() && router.board.is_some())
                                    || (existing.version.is_none() && router.version.is_some())
                            }
                        };
                        if should_insert {
                            found.insert(key, router);
                        }
                    }
                    None => break,
                }
            }
            _ = sleep(wait_step) => {}
        }
    }

    for h in handles {
        h.abort();
    }

    if found.is_empty() && total_sent == 0 {
        if let Some(err) = last_err {
            return Err(AppError::bad_request(
                format!(
                    "Local network broadcast was blocked by OS ({}). On macOS, enable System Settings -> Privacy & Security -> Local Network -> ExaDrop and reopen the app.",
                    err
                ),
                CODE_MIKROTIK_CONNECT_FAILED,
            ));
        }
    }

    Ok(found.into_values().collect())
}

async fn discover_via_tcp_8728(lan_ifaces: &[LocalLanIface]) -> Vec<DiscoveredRouter> {
    let mut candidates = BTreeSet::new();

    for gw in [
        "192.168.88.1",
        "192.168.1.1",
        "192.168.2.1",
        "192.168.2.2",
        "10.0.0.1",
    ] {
        candidates.insert(gw.to_string());
    }

    for iface in lan_ifaces {
        let octets = iface.ip.octets();
        let prefix = format!("{}.{}.{}", octets[0], octets[1], octets[2]);
        for host_octet in 1u8..=254u8 {
            let ip = format!("{}.{}", prefix, host_octet);
            if ip != iface.ip.to_string() {
                candidates.insert(ip);
            }
        }
    }

    let mut found = Vec::new();
    let list: Vec<String> = candidates.into_iter().collect();

    for chunk in list.chunks(TCP_MAX_CONCURRENCY) {
        let mut set = JoinSet::new();
        for ip in chunk {
            let ip_owned = ip.clone();
            set.spawn(async move {
                let addr = format!("{}:{}", ip_owned, DEFAULT_API_PORT);
                if let Ok(Ok(_)) = timeout(TCP_PROBE_TIMEOUT, TcpStream::connect(&addr)).await {
                    Some(DiscoveredRouter {
                        host: ip_owned,
                        api_port: DEFAULT_API_PORT,
                        identity: None,
                        mac: None,
                        board: None,
                        version: None,
                        interface: None,
                        source: "api_scan".to_string(),
                    })
                } else {
                    None
                }
            });
        }

        while let Some(res) = set.join_next().await {
            if let Ok(Some(router)) = res {
                found.push(router);
            }
        }
    }

    found
}

/// Discovers MikroTik routers on all active LAN/Wi-Fi interfaces by running active MNDP
/// (UDP 5678) broadcast discovery and TCP 8728 subnet probing concurrently.
pub async fn discover_mikrotik_routers() -> Result<Vec<DiscoveredRouter>, AppError> {
    let lan_ifaces = get_lan_interfaces();

    let (mndp_res, tcp_found) = tokio::join!(
        discover_via_mndp(&lan_ifaces, 2600),
        discover_via_tcp_8728(&lan_ifaces)
    );

    let mut merged: BTreeMap<String, DiscoveredRouter> = BTreeMap::new();
    let mndp_err = match mndp_res {
        Ok(list) => {
            for r in list {
                merged.insert(r.host.clone(), r);
            }
            None
        }
        Err(e) => Some(e),
    };

    for r in tcp_found {
        if let Some(existing) = merged.get_mut(&r.host) {
            existing.source = "mndp+api".to_string();
        } else {
            merged.insert(r.host.clone(), r);
        }
    }

    if merged.is_empty() {
        if let Some(err) = mndp_err {
            return Err(err);
        }
    }

    let mut out: Vec<DiscoveredRouter> = merged.into_values().collect();
    out.sort_by(|a, b| {
        let ai = a.identity.as_deref().unwrap_or("zzz");
        let bi = b.identity.as_deref().unwrap_or("zzz");
        ai.cmp(bi).then_with(|| a.host.cmp(&b.host))
    });
    Ok(out)
}

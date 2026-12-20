use std::{collections::BTreeSet, time::Duration};
use tokio::{net::TcpStream, task::JoinSet, time::timeout};

use crate::modules::{mikrotik::dto::DiscoveredRouter, print_queue::storage::detect_local_ipv4};

const DEFAULT_API_PORT: u16 = 8728;
const PROBE_TIMEOUT: Duration = Duration::from_millis(260);
const MAX_CONCURRENCY: usize = 64;

/// Scans the local `/24` subnet and common MikroTik default gateways for open RouterOS API port 8728.
pub async fn discover_mikrotik_routers() -> Vec<DiscoveredRouter> {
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

    if let Some(local_ip) = detect_local_ipv4() {
        let parts: Vec<&str> = local_ip.split('.').collect();
        if parts.len() == 4 {
            let prefix = format!("{}.{}.{}", parts[0], parts[1], parts[2]);
            for host_octet in 1u8..=254u8 {
                let ip = format!("{}.{}", prefix, host_octet);
                if ip != local_ip {
                    candidates.insert(ip);
                }
            }
        }
    }

    let mut found = Vec::new();
    let list: Vec<String> = candidates.into_iter().collect();

    for chunk in list.chunks(MAX_CONCURRENCY) {
        let mut set = JoinSet::new();
        for ip in chunk {
            let ip_owned = ip.clone();
            set.spawn(async move {
                let addr = format!("{}:{}", ip_owned, DEFAULT_API_PORT);
                if let Ok(Ok(_)) = timeout(PROBE_TIMEOUT, TcpStream::connect(&addr)).await {
                    Some(DiscoveredRouter {
                        host: ip_owned,
                        api_port: DEFAULT_API_PORT,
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

    found.sort_by(|a, b| a.host.cmp(&b.host));
    found
}

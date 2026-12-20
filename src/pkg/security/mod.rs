use axum::http::{header, HeaderMap};
use sha2::{Digest, Sha256};
use std::{
    collections::{HashMap, VecDeque},
    net::{IpAddr, SocketAddr},
    sync::Arc,
    time::{Duration, Instant},
};
use tokio::sync::Mutex;

use crate::{constants::codes::CODE_RATE_LIMITED, pkg::errors::AppError};

pub const CASHIER_COOKIE_NAME: &str = "exadrop_cashier";

/// Extracts the real client IP, prioritizing Cloudflare Tunnel headers before generic proxy headers.
pub fn extract_real_client_ip(headers: &HeaderMap, peer: Option<SocketAddr>) -> Option<String> {
    if let Some(cf_ip) = headers
        .get("cf-connecting-ip")
        .and_then(|v| v.to_str().ok())
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        return Some(cf_ip.chars().take(45).collect());
    }

    if let Some(xff) = headers.get("x-forwarded-for").and_then(|v| v.to_str().ok()) {
        if let Some(first) = xff
            .split(',')
            .next()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            return Some(first.chars().take(45).collect());
        }
    }

    if let Some(xri) = headers
        .get("x-real-ip")
        .and_then(|v| v.to_str().ok())
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        return Some(xri.chars().take(45).collect());
    }

    peer.map(|addr| addr.ip().to_string())
}

/// Returns true if the request carries any reverse-proxy / tunnel forwarding headers.
pub fn has_proxy_headers(headers: &HeaderMap) -> bool {
    for name in [
        "cf-connecting-ip",
        "x-forwarded-for",
        "x-real-ip",
        "forwarded",
    ] {
        if headers
            .get(name)
            .and_then(|v| v.to_str().ok())
            .map(str::trim)
            .is_some_and(|s| !s.is_empty())
        {
            return true;
        }
    }
    false
}

/// Returns true for loopback, RFC1918 private, link-local, or IPv6 unique-local addresses.
pub fn is_private_or_loopback_ip(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v4) => {
            v4.is_loopback() || v4.is_private() || v4.is_link_local() || v4.is_unspecified()
        }
        IpAddr::V6(v6) => {
            if let Some(mapped) = v6.to_ipv4_mapped() {
                return mapped.is_loopback()
                    || mapped.is_private()
                    || mapped.is_link_local()
                    || mapped.is_unspecified();
            }
            let seg0 = v6.segments()[0];
            v6.is_loopback()
                || v6.is_unspecified()
                || (seg0 & 0xfe00) == 0xfc00
                || (seg0 & 0xffc0) == 0xfe80
        }
    }
}

/// Returns true when the request likely arrived via a public tunnel / reverse proxy or public IP.
pub fn is_public_tunnel_request(headers: &HeaderMap, peer: Option<SocketAddr>) -> bool {
    if has_proxy_headers(headers) {
        return true;
    }
    match peer {
        Some(addr) => !is_private_or_loopback_ip(addr.ip()),
        None => false,
    }
}

/// Returns true only for direct loopback connections (127.0.0.1 / ::1) with no proxy headers.
/// In unit/integration tests where `ConnectInfo` is omitted (`peer == None`), requests without
/// proxy headers are treated as direct local.
pub fn is_direct_loopback_request(headers: &HeaderMap, peer: Option<SocketAddr>) -> bool {
    if has_proxy_headers(headers) {
        return false;
    }
    match peer {
        Some(addr) => {
            let ip = addr.ip();
            match ip {
                IpAddr::V4(v4) => v4.is_loopback(),
                IpAddr::V6(v6) => {
                    v6.is_loopback() || v6.to_ipv4_mapped().is_some_and(|v4| v4.is_loopback())
                }
            }
        }
        None => true,
    }
}

/// Hashes a cashier PIN with a domain salt using SHA-256 (hex-encoded).
pub fn hash_pin(pin: &str) -> String {
    let mut hasher = Sha256::new();
    hasher.update(b"exadrop-pin-v1:");
    hasher.update(pin.trim().as_bytes());
    hex::encode(hasher.finalize())
}

/// Parses a single cookie value from the HTTP `Cookie` header.
pub fn extract_cookie(headers: &HeaderMap, name: &str) -> Option<String> {
    let raw = headers.get(header::COOKIE)?.to_str().ok()?;
    for pair in raw.split(';') {
        if let Some((k, v)) = pair.trim().split_once('=') {
            if k.trim() == name {
                return Some(v.trim().to_string());
            }
        }
    }
    None
}

/// Constant-time-style byte comparison to avoid trivial timing leaks on PIN/access codes.
pub fn secure_eq(a: &str, b: &str) -> bool {
    let ab = a.as_bytes();
    let bb = b.as_bytes();
    if ab.len() != bb.len() {
        return false;
    }
    let mut diff = 0u8;
    for (x, y) in ab.iter().zip(bb.iter()) {
        diff |= x ^ y;
    }
    diff == 0
}

#[derive(Clone)]
pub struct UploadRateLimiter {
    max_requests: usize,
    window: Duration,
    buckets: Arc<Mutex<HashMap<String, VecDeque<Instant>>>>,
}

impl UploadRateLimiter {
    pub fn new(max_requests: usize, window: Duration) -> Self {
        Self {
            max_requests: max_requests.max(1),
            window,
            buckets: Arc::new(Mutex::new(HashMap::new())),
        }
    }

    pub async fn check_and_record(&self, key: &str) -> Result<(), AppError> {
        let now = Instant::now();
        let mut buckets = self.buckets.lock().await;

        // Occasional lightweight cleanup when map grows large.
        if buckets.len() > 2048 {
            buckets.retain(|_, q| {
                q.front()
                    .is_some_and(|t| now.saturating_duration_since(*t) < self.window)
            });
        }

        let queue = buckets.entry(key.to_string()).or_default();
        while let Some(oldest) = queue.front() {
            if now.saturating_duration_since(*oldest) >= self.window {
                queue.pop_front();
            } else {
                break;
            }
        }

        if queue.len() >= self.max_requests {
            return Err(AppError::too_many_requests(
                "Too many requests from this IP. Please wait a moment and try again.",
                CODE_RATE_LIMITED,
            ));
        }

        queue.push_back(now);
        Ok(())
    }
}

impl Default for UploadRateLimiter {
    fn default() -> Self {
        Self::new(20, Duration::from_secs(600))
    }
}

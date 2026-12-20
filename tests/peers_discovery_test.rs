use exadrop::modules::peers::{
    discover_peers, parse_peer_announcement, spawn_peer_responder, validate_browser_url,
    PEER_ANNOUNCE_MAGIC,
};
use std::net::{IpAddr, Ipv4Addr, UdpSocket};

#[test]
fn test_parse_peer_announcement_valid_and_fallback() {
    let sender = IpAddr::V4(Ipv4Addr::new(192, 168, 1, 35));
    let payload = serde_json::json!({
        "magic": PEER_ANNOUNCE_MAGIC,
        "shop_name": "ExaDrop Print Center",
        "host": "127.0.0.1",
        "port": 8080,
        "hostname": "PC-KASIR-1",
        "version": "0.5.0",
        "has_remote_pin": true
    })
    .to_string();

    let parsed = parse_peer_announcement(payload.as_bytes(), sender).expect("should parse peer");
    // Loopback host should fall back cleanly to actual UDP sender IP
    assert_eq!(parsed.host, "192.168.1.35");
    assert_eq!(parsed.port, 8080);
    assert_eq!(parsed.hostname, "PC-KASIR-1");
    assert!(parsed.has_remote_pin);
    assert_eq!(parsed.dashboard_url, "http://192.168.1.35:8080/dashboard");

    // Reject wrong magic
    let bad = serde_json::json!({
        "magic": "OTHER",
        "shop_name": "X",
        "host": "192.168.1.35",
        "port": 8080,
        "hostname": "H",
        "version": "0.5.0",
        "has_remote_pin": false
    })
    .to_string();
    assert!(parse_peer_announcement(bad.as_bytes(), sender).is_none());
}

#[tokio::test]
async fn test_udp_peer_responder_and_discovery_loopback() {
    // Pick an available ephemeral UDP port
    let probe = UdpSocket::bind("127.0.0.1:0").unwrap();
    let test_port = probe.local_addr().unwrap().port();
    drop(probe);

    spawn_peer_responder("Toko Test Peer".to_string(), 9091, None, test_port);
    tokio::time::sleep(std::time::Duration::from_millis(80)).await;

    let peers = discover_peers("10.0.0.99", 8080, test_port, 600).await;
    let found = peers
        .iter()
        .find(|p| p.port == 9091 && p.shop_name == "Toko Test Peer");
    assert!(
        found.is_some(),
        "expected to discover spawned peer on port {}, got: {:?}",
        test_port,
        peers
    );
}

#[test]
fn test_validate_browser_url_security() {
    assert_eq!(
        validate_browser_url("http://127.0.0.1:8080/poster-qr?target=wifi&ssid=PRINT-EXADROP")
            .unwrap(),
        "http://127.0.0.1:8080/poster-qr?target=wifi&ssid=PRINT-EXADROP"
    );
    assert_eq!(
        validate_browser_url("  https://print.tokoku.com/  ").unwrap(),
        "https://print.tokoku.com/"
    );
    assert!(validate_browser_url("file:///etc/passwd").is_err());
    assert!(validate_browser_url("javascript:alert(1)").is_err());
    assert!(validate_browser_url("http://127.0.0.1:8080/a b").is_err());
    assert!(validate_browser_url("http://").is_err());
    assert!(validate_browser_url("cmd.exe").is_err());
}

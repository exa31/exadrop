use crate::{
    constants::codes::{CODE_BAD_REQUEST, CODE_MIKROTIK_BACKUP_NOT_FOUND},
    modules::{
        mikrotik::{
            client::RouterOsClient,
            discovery::discover_mikrotik_routers,
            dto::{
                ApplyStepResult, DhcpLeaseInfo, DiscoveredRouter, HotspotInfo,
                MikrotikApplyRequest, MikrotikApplyResponse, MikrotikConnectRequest,
                MikrotikInspectResponse, MikrotikRemoveVirtualApRequest,
                MikrotikRemoveVirtualApResponse, MikrotikRestoreRequest,
                MikrotikSwitchServerRequest, WirelessInterfaceInfo,
            },
            ftp::FtpClient,
        },
        print_queue::storage::detect_local_ipv4,
    },
    pkg::errors::AppError,
};

pub const EXADROP_WG_COMMENT: &str = "ExaDrop Print Server";
pub const EXADROP_DNS_COMMENT: &str = "ExaDrop Portal Alias";
pub const EXADROP_HTML_START: &str = "<!-- EXADROP-BUTTON-START -->";
pub const EXADROP_HTML_END: &str = "<!-- EXADROP-BUTTON-END -->";

pub const EXADROP_VAP_COMMENT: &str = "ExaDrop Virtual Print";
pub const EXADROP_VAP_IFACE: &str = "wlan-exadrop";
pub const EXADROP_VAP_SEC_PROFILE: &str = "exadrop-open";
pub const EXADROP_VAP_POOL: &str = "exadrop-pool";
pub const EXADROP_VAP_DHCP: &str = "dhcp-exadrop";
pub const EXADROP_VAP_HS_PROFILE: &str = "exadrop-hs-profile";
pub const EXADROP_VAP_HS_SERVER: &str = "hotspot-exadrop";
pub const EXADROP_VAP_HTML_DIR: &str = "hotspot-exadrop";

/// Parses a `/24` IPv4 subnet prefix (e.g. `"192.168.201"`, `"192.168.201.0/24"`, `"10.50.99.1"`).
pub fn parse_subnet_prefix(input: Option<&str>) -> Result<String, AppError> {
    let raw = input.map(str::trim).unwrap_or("");
    if raw.is_empty() {
        return Ok("192.168.201".to_string());
    }
    let without_cidr = raw.split('/').next().unwrap_or(raw).trim();
    let parts: Vec<&str> = without_cidr.split('.').collect();
    if parts.len() != 3 && parts.len() != 4 {
        return Err(AppError::bad_request(
            format!(
                "Invalid subnet prefix '{}'. Use format like 192.168.201 or 192.168.201.0/24",
                raw
            ),
            CODE_BAD_REQUEST,
        ));
    }
    let mut octets = Vec::with_capacity(parts.len());
    for part in parts {
        let octet = part.parse::<u8>().map_err(|_| {
            AppError::bad_request(
                format!(
                    "Invalid subnet octet '{}' in '{}'. Each octet must be 0..=255",
                    part, raw
                ),
                CODE_BAD_REQUEST,
            )
        })?;
        octets.push(octet);
    }
    Ok(format!("{}.{}.{}", octets[0], octets[1], octets[2]))
}

/// Builds the portal redirect URL, preferring the local DNS alias (e.g. `http://print.lokal:8080`)
/// when static DNS is enabled so switching active cashier PCs never requires re-uploading HTML via FTP.
pub fn build_portal_url(
    add_dns_static: bool,
    dns_name: Option<&str>,
    server_ip: &str,
    server_port: u16,
) -> String {
    let host = if add_dns_static {
        dns_name
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or("print.lokal")
    } else {
        server_ip.trim()
    };
    if server_port == 80 {
        format!("http://{}", host)
    } else {
        format!("http://{}:{}", host, server_port)
    }
}

/// Resolves the isolated Hotspot HTML directory name on MikroTik, preserving `flash/` if used.
pub fn resolve_vap_html_dir(existing_hotspot_dir: Option<&str>) -> String {
    let trimmed = existing_hotspot_dir
        .map(str::trim)
        .unwrap_or("")
        .trim_matches('/');
    if trimmed.starts_with("flash/") {
        format!("flash/{}", EXADROP_VAP_HTML_DIR)
    } else {
        EXADROP_VAP_HTML_DIR.to_string()
    }
}

/// Injects (or idempotently replaces) a prominent ExaDrop Upload button inside an existing
/// MikroTik `hotspot/login.html` without breaking existing voucher/QRIS markup.
pub fn inject_exadrop_button_html(original: &str, exadrop_url: &str, shop_name: &str) -> String {
    let snippet = format!(
        r#"{start}
<div style="max-width:420px;margin:12px auto;padding:12px 14px;background:#eff6ff;border:2px solid #93c5fd;border-radius:14px;text-align:center;font-family:system-ui,-apple-system,sans-serif;">
  <div style="font-size:13px;font-weight:700;color:#1e3a8a;margin-bottom:6px;">Mau Print / Fotokopi? ({shop})</div>
  <a href="{url}/" style="display:inline-block;width:100%;box-sizing:border-box;padding:12px 16px;background:#1d4ed8;color:#ffffff;text-decoration:none;border-radius:10px;font-weight:700;font-size:15px;">Upload File Print (Gratis / Tanpa Kuota)</a>
  <div style="font-size:11px;color:#475569;margin-top:6px;">Atau buka di Chrome/Safari: <strong>{url}</strong></div>
</div>
{end}"#,
        start = EXADROP_HTML_START,
        end = EXADROP_HTML_END,
        url = exadrop_url.trim_end_matches('/'),
        shop = escape_html(shop_name),
    );

    if let (Some(start_idx), Some(end_idx)) = (
        original.find(EXADROP_HTML_START),
        original.find(EXADROP_HTML_END),
    ) {
        if end_idx >= start_idx {
            let mut out = String::with_capacity(original.len() + snippet.len());
            out.push_str(&original[..start_idx]);
            out.push_str(&snippet);
            out.push_str(&original[end_idx + EXADROP_HTML_END.len()..]);
            return out;
        }
    }

    let lower = original.to_ascii_lowercase();
    if let Some(body_pos) = lower.find("<body") {
        if let Some(gt_rel) = original[body_pos..].find('>') {
            let insert_at = body_pos + gt_rel + 1;
            let mut out = String::with_capacity(original.len() + snippet.len() + 2);
            out.push_str(&original[..insert_at]);
            out.push('\n');
            out.push_str(&snippet);
            out.push('\n');
            out.push_str(&original[insert_at..]);
            return out;
        }
    }

    format!("{}\n{}", snippet, original)
}

/// Generates a full redirect `hotspot/login.html` page pointing directly to ExaDrop.
pub fn build_redirect_login_html(exadrop_url: &str, shop_name: &str) -> String {
    let url = exadrop_url.trim_end_matches('/');
    let shop = escape_html(shop_name);
    format!(
        r#"<!DOCTYPE html>
<html lang="id">
<head>
  <meta charset="UTF-8">
  <meta name="viewport" content="width=device-width, initial-scale=1.0">
  <meta http-equiv="refresh" content="0;url={url}/">
  <title>{shop} — Mengarahkan ke Upload Print...</title>
  <script>window.location.replace("{url}/");</script>
</head>
<body style="font-family:system-ui,-apple-system,sans-serif;text-align:center;padding:40px 20px;background:#f1f5f9;color:#0f172a;">
  <div style="max-width:420px;margin:0 auto;background:#fff;padding:28px 20px;border-radius:16px;border:1px solid #e2e8f0;">
    <h1 style="margin:0 0 8px;font-size:22px;">Membuka {shop}...</h1>
    <p style="margin:0 0 20px;color:#475569;font-size:15px;">Tidak perlu login atau kuota internet. Ketuk tombol di bawah jika belum berpindah otomatis:</p>
    <a href="{url}/" style="display:inline-block;padding:16px 28px;background:#1d4ed8;color:#fff;border-radius:12px;text-decoration:none;font-weight:700;font-size:17px;">Buka Upload File</a>
    <p style="margin:20px 0 0;color:#64748b;font-size:13px;">Alamat lokal: <strong style="color:#0f172a;">{url}</strong></p>
  </div>
</body>
</html>
"#,
        url = url,
        shop = shop
    )
}

fn escape_html(input: &str) -> String {
    input
        .replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        .replace('\'', "&#39;")
}

pub struct MikrotikService {
    shop_name: String,
    server_port: u16,
}

impl MikrotikService {
    pub fn new(shop_name: String, server_port: u16) -> Self {
        Self {
            shop_name,
            server_port,
        }
    }

    pub async fn discover(&self) -> Result<Vec<DiscoveredRouter>, AppError> {
        discover_mikrotik_routers().await
    }

    pub async fn inspect(
        &self,
        req: &MikrotikConnectRequest,
    ) -> Result<MikrotikInspectResponse, AppError> {
        let port = req.port.unwrap_or(8728);
        let mut client = RouterOsClient::connect(&req.host, port).await?;
        client.login(&req.username, &req.password).await?;

        let identity = client
            .command(&["/system/identity/print".into()])
            .await
            .unwrap_or_default()
            .into_iter()
            .next()
            .and_then(|m| m.get("name").cloned())
            .unwrap_or_else(|| "MikroTik".to_string());

        let resource = client
            .command(&["/system/resource/print".into()])
            .await
            .unwrap_or_default()
            .into_iter()
            .next()
            .unwrap_or_default();

        let services = client
            .command(&["/ip/service/print".into()])
            .await
            .unwrap_or_default();
        let (ftp_enabled, ftp_port) = services
            .iter()
            .find(|s| s.get("name").map(String::as_str) == Some("ftp"))
            .map(|s| {
                let disabled = s.get("disabled").is_some_and(|v| v == "true");
                let p = s
                    .get("port")
                    .and_then(|v| v.parse::<u16>().ok())
                    .unwrap_or(req.ftp_port.unwrap_or(21));
                (!disabled, p)
            })
            .unwrap_or((false, req.ftp_port.unwrap_or(21)));

        let ip_addresses = client
            .command(&["/ip/address/print".into()])
            .await
            .unwrap_or_default()
            .into_iter()
            .filter_map(|r| {
                let addr = r.get("address")?;
                let iface = r.get("interface").map(String::as_str).unwrap_or("");
                Some(format!("{} ({})", addr, iface))
            })
            .collect();

        let profiles = client
            .command(&["/ip/hotspot/profile/print".into()])
            .await
            .unwrap_or_default();

        let hotspots = client
            .command(&["/ip/hotspot/print".into()])
            .await
            .unwrap_or_default()
            .into_iter()
            .map(|r| {
                let prof_name = r.get("profile").cloned().unwrap_or_default();
                let html_dir = profiles
                    .iter()
                    .find(|p| p.get("name") == Some(&prof_name))
                    .and_then(|p| p.get("html-directory").cloned())
                    .filter(|s| !s.is_empty())
                    .unwrap_or_else(|| "hotspot".to_string());
                HotspotInfo {
                    name: r.get("name").cloned().unwrap_or_default(),
                    interface: r.get("interface").cloned().unwrap_or_default(),
                    profile: prof_name,
                    html_directory: html_dir,
                    disabled: r.get("disabled").is_some_and(|v| v == "true"),
                }
            })
            .collect();

        let dhcp_leases = client
            .command(&["/ip/dhcp-server/lease/print".into()])
            .await
            .unwrap_or_default()
            .into_iter()
            .filter(|r| r.get("status").map(String::as_str) == Some("bound"))
            .map(|r| DhcpLeaseInfo {
                id: r.get(".id").cloned().unwrap_or_default(),
                address: r.get("address").cloned().unwrap_or_default(),
                host_name: r.get("host-name").cloned().unwrap_or_default(),
                mac_address: r.get("mac-address").cloned().unwrap_or_default(),
                server: r.get("server").cloned().unwrap_or_default(),
                status: r.get("status").cloned().unwrap_or_default(),
                dynamic: r.get("dynamic").is_some_and(|v| v == "true"),
            })
            .collect();

        let wireless_rows = client
            .command(&["/interface/wireless/print".into()])
            .await
            .unwrap_or_default();
        let mut has_virtual_ap = false;
        let mut virtual_ap_ssid = None;
        let wireless_interfaces: Vec<WirelessInterfaceInfo> = wireless_rows
            .into_iter()
            .map(|r| {
                let name = r.get("name").cloned().unwrap_or_default();
                let ssid = r.get("ssid").cloned().unwrap_or_default();
                let mode = r.get("mode").cloned().unwrap_or_default();
                let master_interface = r
                    .get("master-interface")
                    .map(|s| s.trim().to_string())
                    .filter(|s| !s.is_empty());
                let disabled = r.get("disabled").is_some_and(|v| v == "true");
                if name == EXADROP_VAP_IFACE
                    || r.get("comment").map(String::as_str) == Some(EXADROP_VAP_COMMENT)
                {
                    has_virtual_ap = true;
                    if !ssid.is_empty() {
                        virtual_ap_ssid = Some(ssid.clone());
                    }
                }
                WirelessInterfaceInfo {
                    name,
                    ssid,
                    mode,
                    master_interface,
                    disabled,
                }
            })
            .collect();

        let wg_rules = client
            .command(&["/ip/hotspot/walled-garden/ip/print".into()])
            .await
            .unwrap_or_default();
        let has_exadrop_walled_garden = wg_rules
            .iter()
            .any(|r| r.get("comment").map(String::as_str) == Some(EXADROP_WG_COMMENT));

        let dns_rules = client
            .command(&["/ip/dns/static/print".into()])
            .await
            .unwrap_or_default();
        let has_exadrop_dns = dns_rules
            .iter()
            .any(|r| r.get("comment").map(String::as_str) == Some(EXADROP_DNS_COMMENT));

        let suggested_server_ip = detect_local_ipv4().unwrap_or_else(|| "192.168.1.10".to_string());

        tracing::info!(
            host = %req.host,
            identity = %identity,
            wireless_count = wireless_interfaces.len(),
            has_virtual_ap,
            "Inspected MikroTik router via RouterOS API"
        );

        Ok(MikrotikInspectResponse {
            host: req.host.trim().to_string(),
            port,
            identity,
            board_name: resource.get("board-name").cloned().unwrap_or_default(),
            version: resource.get("version").cloned().unwrap_or_default(),
            uptime: resource.get("uptime").cloned().unwrap_or_default(),
            ftp_enabled,
            ftp_port,
            ip_addresses,
            hotspots,
            dhcp_leases,
            wireless_interfaces,
            has_virtual_ap,
            virtual_ap_ssid,
            has_exadrop_walled_garden,
            has_exadrop_dns,
            suggested_server_ip,
            server_port: self.server_port,
        })
    }

    pub async fn apply_setup(
        &self,
        req: &MikrotikApplyRequest,
    ) -> Result<MikrotikApplyResponse, AppError> {
        let port = req.port.unwrap_or(8728);
        let ftp_port = req.ftp_port.unwrap_or(21);
        let server_ip = req.server_ip.trim();
        let server_port = req.server_port.unwrap_or(self.server_port);
        let portal_url = build_portal_url(
            req.add_dns_static,
            req.dns_name.as_deref(),
            server_ip,
            server_port,
        );

        let mut client = RouterOsClient::connect(&req.host, port).await?;
        client.login(&req.username, &req.password).await?;

        let mut steps = Vec::new();
        let setup_mode = req.setup_mode.trim().to_ascii_lowercase();

        // 1. Static DNS Alias (+ ensure MikroTik DNS remote requests enabled)
        if req.add_dns_static {
            let dns_cfg = client
                .command(&["/ip/dns/print".into()])
                .await
                .unwrap_or_default();
            let remote_on = dns_cfg
                .first()
                .and_then(|r| r.get("allow-remote-requests"))
                .is_some_and(|v| v == "true");
            if !remote_on {
                let _ = client
                    .command(&["/ip/dns/set".into(), "=allow-remote-requests=yes".into()])
                    .await;
            }
            let dns_name = req
                .dns_name
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .unwrap_or("print.lokal");
            let existing = client
                .command(&["/ip/dns/static/print".into()])
                .await
                .unwrap_or_default();
            let matched = existing.iter().find(|r| {
                r.get("comment").map(String::as_str) == Some(EXADROP_DNS_COMMENT)
                    || r.get("name").map(String::as_str) == Some(dns_name)
            });

            let res = if let Some(rule) = matched {
                let id = rule.get(".id").cloned().unwrap_or_default();
                client
                    .command(&[
                        "/ip/dns/static/set".into(),
                        format!("=.id={}", id),
                        format!("=name={}", dns_name),
                        format!("=address={}", server_ip),
                        format!("=comment={}", EXADROP_DNS_COMMENT),
                    ])
                    .await
                    .map(|_| {
                        (
                            "updated",
                            format!("Diperbarui {} -> {}", dns_name, server_ip),
                        )
                    })
            } else {
                client
                    .command(&[
                        "/ip/dns/static/add".into(),
                        format!("=name={}", dns_name),
                        format!("=address={}", server_ip),
                        format!("=comment={}", EXADROP_DNS_COMMENT),
                    ])
                    .await
                    .map(|_| {
                        (
                            "applied",
                            format!("Ditambahkan {} -> {}", dns_name, server_ip),
                        )
                    })
            };

            match res {
                Ok((status, detail)) => steps.push(ApplyStepResult {
                    step: "DNS Static".to_string(),
                    status: status.to_string(),
                    detail,
                }),
                Err(e) => steps.push(ApplyStepResult {
                    step: "DNS Static".to_string(),
                    status: "failed".to_string(),
                    detail: e.to_string(),
                }),
            }
        }

        // 3. Make DHCP lease static
        if req.make_dhcp_static {
            let leases = client
                .command(&["/ip/dhcp-server/lease/print".into()])
                .await
                .unwrap_or_default();
            match leases
                .iter()
                .find(|r| r.get("address").map(String::as_str) == Some(server_ip))
            {
                Some(lease) if lease.get("dynamic").is_some_and(|v| v == "true") => {
                    let id = lease.get(".id").cloned().unwrap_or_default();
                    match client
                        .command(&[
                            "/ip/dhcp-server/lease/make-static".into(),
                            format!("=.id={}", id),
                        ])
                        .await
                    {
                        Ok(_) => steps.push(ApplyStepResult {
                            step: "DHCP Static Lease".to_string(),
                            status: "applied".to_string(),
                            detail: format!("IP {} dijadikan statis", server_ip),
                        }),
                        Err(e) => steps.push(ApplyStepResult {
                            step: "DHCP Static Lease".to_string(),
                            status: "failed".to_string(),
                            detail: e.to_string(),
                        }),
                    }
                }
                Some(_) => steps.push(ApplyStepResult {
                    step: "DHCP Static Lease".to_string(),
                    status: "skipped".to_string(),
                    detail: format!("IP {} sudah statis", server_ip),
                }),
                None => steps.push(ApplyStepResult {
                    step: "DHCP Static Lease".to_string(),
                    status: "skipped".to_string(),
                    detail: format!("Lease untuk {} tidak ditemukan di router", server_ip),
                }),
            }
        }

        // 3. Either Opsi 2 (Dedicated Virtual Wi-Fi Print AP) or Opsi 1 (existing Hotspot login.html)
        if setup_mode == "virtual_ap" {
            self.apply_virtual_ap(
                &mut client,
                req,
                ftp_port,
                server_ip,
                server_port,
                &portal_url,
                &mut steps,
            )
            .await?;
        }

        // 4. Walled Garden IP (idempotent, never touches unrelated rules like QRIS).
        // When in `virtual_ap` mode, scope strictly to `server=hotspot-exadrop` so clients on the
        // main hotspot interface (`wlan1`) cannot bypass voucher/auth rules to reach ExaDrop.
        if req.add_walled_garden {
            let existing = client
                .command(&["/ip/hotspot/walled-garden/ip/print".into()])
                .await
                .unwrap_or_default();
            let matched = existing
                .iter()
                .find(|r| r.get("comment").map(String::as_str) == Some(EXADROP_WG_COMMENT));
            let scope_server = if setup_mode == "virtual_ap" {
                Some(EXADROP_VAP_HS_SERVER)
            } else {
                None
            };

            let res = if let Some(rule) = matched {
                let id = rule.get(".id").cloned().unwrap_or_default();
                let mut cmd = vec![
                    "/ip/hotspot/walled-garden/ip/set".into(),
                    format!("=.id={}", id),
                    format!("=dst-address={}", server_ip),
                    "=protocol=tcp".into(),
                    format!("=dst-port={}", server_port),
                    "=action=accept".into(),
                    "=disabled=no".into(),
                    format!("=comment={}", EXADROP_WG_COMMENT),
                ];
                if let Some(srv) = scope_server {
                    cmd.push(format!("=server={}", srv));
                }
                client.command(&cmd).await.map(|_| {
                    let suffix = scope_server
                        .map(|s| format!(" (khusus {})", s))
                        .unwrap_or_default();
                    (
                        "updated",
                        format!("Diperbarui -> {}:{}{}", server_ip, server_port, suffix),
                    )
                })
            } else {
                let mut cmd = vec![
                    "/ip/hotspot/walled-garden/ip/add".into(),
                    "=action=accept".into(),
                    "=disabled=no".into(),
                    "=protocol=tcp".into(),
                    format!("=dst-address={}", server_ip),
                    format!("=dst-port={}", server_port),
                    format!("=comment={}", EXADROP_WG_COMMENT),
                ];
                if let Some(srv) = scope_server {
                    cmd.push(format!("=server={}", srv));
                }
                client.command(&cmd).await.map(|_| {
                    let suffix = scope_server
                        .map(|s| format!(" (khusus {})", s))
                        .unwrap_or_default();
                    (
                        "applied",
                        format!("Ditambahkan -> {}:{}{}", server_ip, server_port, suffix),
                    )
                })
            };

            match res {
                Ok((status, detail)) => steps.push(ApplyStepResult {
                    step: "Walled Garden IP".to_string(),
                    status: status.to_string(),
                    detail,
                }),
                Err(e) => steps.push(ApplyStepResult {
                    step: "Walled Garden IP".to_string(),
                    status: "failed".to_string(),
                    detail: e.to_string(),
                }),
            }
        }

        if setup_mode != "virtual_ap" {
            let mode = req.login_html_mode.trim().to_ascii_lowercase();
            if mode == "inject_button" || mode == "full_redirect" {
                let html_dir = req
                    .hotspot_html_dir
                    .as_deref()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .unwrap_or("hotspot")
                    .trim_matches('/');
                let login_path = format!("{}/login.html", html_dir);
                let backup_path = format!("{}/login.html.exadrop.bak", html_dir);

                match FtpClient::connect_and_login(
                    &req.host,
                    ftp_port,
                    &req.username,
                    &req.password,
                )
                .await
                {
                    Ok(mut ftp) => {
                        let step_res: Result<String, AppError> = async {
                            let existing_bytes = ftp.download_file(&login_path).await?;
                            let has_backup = ftp.download_file(&backup_path).await?.is_some();

                            if !has_backup {
                                if let Some(ref orig) = existing_bytes {
                                    ftp.upload_file(&backup_path, orig).await?;
                                }
                            }

                            let new_html = if mode == "inject_button" {
                                let orig_str = existing_bytes
                                    .as_deref()
                                    .map(|b| String::from_utf8_lossy(b).into_owned())
                                    .unwrap_or_default();
                                inject_exadrop_button_html(&orig_str, &portal_url, &self.shop_name)
                            } else {
                                build_redirect_login_html(&portal_url, &self.shop_name)
                            };

                            ftp.upload_file(&login_path, new_html.as_bytes()).await?;
                            let label = if mode == "inject_button" {
                                format!(
                                    "Tombol ExaDrop ditambahkan ke {} (backup: {})",
                                    login_path, backup_path
                                )
                            } else {
                                format!(
                                    "Redirect penuh dipasang di {} (backup: {})",
                                    login_path, backup_path
                                )
                            };
                            Ok(label)
                        }
                        .await;

                        ftp.quit().await;

                        match step_res {
                            Ok(detail) => steps.push(ApplyStepResult {
                                step: "Hotspot login.html".to_string(),
                                status: "applied".to_string(),
                                detail,
                            }),
                            Err(e) => steps.push(ApplyStepResult {
                                step: "Hotspot login.html".to_string(),
                                status: "failed".to_string(),
                                detail: e.to_string(),
                            }),
                        }
                    }
                    Err(e) => steps.push(ApplyStepResult {
                        step: "Hotspot login.html".to_string(),
                        status: "failed".to_string(),
                        detail: format!(
                            "Gagal konek FTP port {} (pastikan service ftp aktif): {}",
                            ftp_port, e
                        ),
                    }),
                }
            }
        }

        tracing::info!(
            host = %req.host,
            server_ip = %server_ip,
            portal_url = %portal_url,
            setup_mode = %setup_mode,
            steps = steps.len(),
            "Applied ExaDrop setup to MikroTik router"
        );

        Ok(MikrotikApplyResponse {
            steps,
            exadrop_url: portal_url,
        })
    }

    /// Quickly points an already-configured MikroTik router to a different cashier PC IP
    /// via RouterOS API only (no FTP upload, no Wi-Fi/Hotspot recreation).
    pub async fn switch_server(
        &self,
        req: &MikrotikSwitchServerRequest,
    ) -> Result<MikrotikApplyResponse, AppError> {
        let port = req.port.unwrap_or(8728);
        let server_ip = req.server_ip.trim();
        let server_port = req.server_port.unwrap_or(self.server_port);
        let dns_name = req
            .dns_name
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or("print.lokal");
        let portal_url = build_portal_url(true, Some(dns_name), server_ip, server_port);

        let mut client = RouterOsClient::connect(&req.host, port).await?;
        client.login(&req.username, &req.password).await?;

        let mut steps = Vec::new();

        // 1. Ensure DNS remote requests enabled + update Static DNS alias
        let dns_cfg = client
            .command(&["/ip/dns/print".into()])
            .await
            .unwrap_or_default();
        let remote_on = dns_cfg
            .first()
            .and_then(|r| r.get("allow-remote-requests"))
            .is_some_and(|v| v == "true");
        if !remote_on {
            let _ = client
                .command(&["/ip/dns/set".into(), "=allow-remote-requests=yes".into()])
                .await;
        }
        let dns_rows = client
            .command(&["/ip/dns/static/print".into()])
            .await
            .unwrap_or_default();
        let matched_dns = dns_rows.iter().find(|r| {
            r.get("comment").map(String::as_str) == Some(EXADROP_DNS_COMMENT)
                || r.get("name").map(String::as_str) == Some(dns_name)
        });
        let dns_res = if let Some(rule) = matched_dns {
            let id = rule.get(".id").cloned().unwrap_or_default();
            client
                .command(&[
                    "/ip/dns/static/set".into(),
                    format!("=.id={}", id),
                    format!("=name={}", dns_name),
                    format!("=address={}", server_ip),
                    format!("=comment={}", EXADROP_DNS_COMMENT),
                ])
                .await
                .map(|_| {
                    (
                        "updated",
                        format!("{} diarahkan ke {}", dns_name, server_ip),
                    )
                })
        } else {
            client
                .command(&[
                    "/ip/dns/static/add".into(),
                    format!("=name={}", dns_name),
                    format!("=address={}", server_ip),
                    format!("=comment={}", EXADROP_DNS_COMMENT),
                ])
                .await
                .map(|_| {
                    (
                        "applied",
                        format!("{} ditambahkan -> {}", dns_name, server_ip),
                    )
                })
        };
        match dns_res {
            Ok((status, detail)) => steps.push(ApplyStepResult {
                step: "DNS Static".to_string(),
                status: status.to_string(),
                detail,
            }),
            Err(e) => steps.push(ApplyStepResult {
                step: "DNS Static".to_string(),
                status: "failed".to_string(),
                detail: e.to_string(),
            }),
        }

        // 2. Update Walled Garden IP (scoped to hotspot-exadrop if it exists)
        let hotspots = client
            .command(&["/ip/hotspot/print".into()])
            .await
            .unwrap_or_default();
        let scope_server = if hotspots
            .iter()
            .any(|h| h.get("name").map(String::as_str) == Some(EXADROP_VAP_HS_SERVER))
        {
            Some(EXADROP_VAP_HS_SERVER)
        } else {
            None
        };
        let wg_rows = client
            .command(&["/ip/hotspot/walled-garden/ip/print".into()])
            .await
            .unwrap_or_default();
        let matched_wg = wg_rows
            .iter()
            .find(|r| r.get("comment").map(String::as_str) == Some(EXADROP_WG_COMMENT));
        let wg_res = if let Some(rule) = matched_wg {
            let id = rule.get(".id").cloned().unwrap_or_default();
            let mut cmd = vec![
                "/ip/hotspot/walled-garden/ip/set".into(),
                format!("=.id={}", id),
                format!("=dst-address={}", server_ip),
                "=protocol=tcp".into(),
                format!("=dst-port={}", server_port),
                "=action=accept".into(),
                "=disabled=no".into(),
                format!("=comment={}", EXADROP_WG_COMMENT),
            ];
            if let Some(srv) = scope_server {
                cmd.push(format!("=server={}", srv));
            }
            client.command(&cmd).await.map(|_| {
                (
                    "updated",
                    format!("Diarahkan ke {}:{}", server_ip, server_port),
                )
            })
        } else {
            let mut cmd = vec![
                "/ip/hotspot/walled-garden/ip/add".into(),
                "=action=accept".into(),
                "=disabled=no".into(),
                "=protocol=tcp".into(),
                format!("=dst-address={}", server_ip),
                format!("=dst-port={}", server_port),
                format!("=comment={}", EXADROP_WG_COMMENT),
            ];
            if let Some(srv) = scope_server {
                cmd.push(format!("=server={}", srv));
            }
            client.command(&cmd).await.map(|_| {
                (
                    "applied",
                    format!("Ditambahkan -> {}:{}", server_ip, server_port),
                )
            })
        };
        match wg_res {
            Ok((status, detail)) => steps.push(ApplyStepResult {
                step: "Walled Garden IP".to_string(),
                status: status.to_string(),
                detail,
            }),
            Err(e) => steps.push(ApplyStepResult {
                step: "Walled Garden IP".to_string(),
                status: "failed".to_string(),
                detail: e.to_string(),
            }),
        }

        // 3. Update Virtual AP Firewall allow rule (no drop/input rules modified)
        let fw_rows = client
            .command(&["/ip/firewall/filter/print".into()])
            .await
            .unwrap_or_default();
        let allow_rules: Vec<String> = fw_rows
            .iter()
            .filter(|r| {
                r.get("comment").map(String::as_str) == Some(EXADROP_VAP_COMMENT)
                    && r.get("chain").map(String::as_str) == Some("forward")
                    && r.get("action").map(String::as_str) == Some("accept")
            })
            .filter_map(|r| r.get(".id").cloned())
            .collect();
        if allow_rules.is_empty() {
            steps.push(ApplyStepResult {
                step: "Firewall Isolasi Print".to_string(),
                status: "skipped".to_string(),
                detail: "Rule Virtual AP tidak ditemukan (dilewati)".to_string(),
            });
        } else {
            let mut last_err = None;
            for id in &allow_rules {
                if let Err(e) = client
                    .command(&[
                        "/ip/firewall/filter/set".into(),
                        format!("=.id={}", id),
                        format!("=dst-address={}", server_ip),
                        "=protocol=tcp".into(),
                        format!("=dst-port={}", server_port),
                    ])
                    .await
                {
                    last_err = Some(e.to_string());
                }
            }
            if let Some(err) = last_err {
                steps.push(ApplyStepResult {
                    step: "Firewall Isolasi Print".to_string(),
                    status: "failed".to_string(),
                    detail: err,
                });
            } else {
                steps.push(ApplyStepResult {
                    step: "Firewall Isolasi Print".to_string(),
                    status: "updated".to_string(),
                    detail: format!("Allow rule diarahkan ke {}:{}", server_ip, server_port),
                });
            }
        }

        // 4. Optional DHCP Static Lease
        if req.make_dhcp_static {
            let leases = client
                .command(&["/ip/dhcp-server/lease/print".into()])
                .await
                .unwrap_or_default();
            match leases
                .iter()
                .find(|r| r.get("address").map(String::as_str) == Some(server_ip))
            {
                Some(lease) if lease.get("dynamic").is_some_and(|v| v == "true") => {
                    let id = lease.get(".id").cloned().unwrap_or_default();
                    match client
                        .command(&[
                            "/ip/dhcp-server/lease/make-static".into(),
                            format!("=.id={}", id),
                        ])
                        .await
                    {
                        Ok(_) => steps.push(ApplyStepResult {
                            step: "DHCP Static Lease".to_string(),
                            status: "applied".to_string(),
                            detail: format!("IP {} dijadikan statis", server_ip),
                        }),
                        Err(e) => steps.push(ApplyStepResult {
                            step: "DHCP Static Lease".to_string(),
                            status: "failed".to_string(),
                            detail: e.to_string(),
                        }),
                    }
                }
                Some(_) => steps.push(ApplyStepResult {
                    step: "DHCP Static Lease".to_string(),
                    status: "skipped".to_string(),
                    detail: format!("IP {} sudah statis", server_ip),
                }),
                None => steps.push(ApplyStepResult {
                    step: "DHCP Static Lease".to_string(),
                    status: "skipped".to_string(),
                    detail: format!("Lease untuk {} tidak ditemukan di router", server_ip),
                }),
            }
        }

        tracing::info!(
            host = %req.host,
            server_ip = %server_ip,
            portal_url = %portal_url,
            steps = steps.len(),
            "Switched active ExaDrop server on MikroTik router"
        );

        Ok(MikrotikApplyResponse {
            steps,
            exadrop_url: portal_url,
        })
    }

    #[allow(clippy::too_many_arguments)]
    async fn apply_virtual_ap(
        &self,
        client: &mut RouterOsClient,
        req: &MikrotikApplyRequest,
        ftp_port: u16,
        server_ip: &str,
        server_port: u16,
        exadrop_url: &str,
        steps: &mut Vec<ApplyStepResult>,
    ) -> Result<(), AppError> {
        let subnet = parse_subnet_prefix(req.virtual_ap_subnet.as_deref())?;
        let ssid: String = req
            .virtual_ap_ssid
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or("PRINT-EXADROP")
            .chars()
            .filter(|c| !c.is_control())
            .take(32)
            .collect();
        let ssid = if ssid.is_empty() {
            "PRINT-EXADROP".to_string()
        } else {
            ssid
        };
        let vap_html_dir = resolve_vap_html_dir(req.hotspot_html_dir.as_deref());

        let wireless_rows = client
            .command(&["/interface/wireless/print".into()])
            .await
            .unwrap_or_default();

        let requested_master = req
            .virtual_ap_master_iface
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty());

        let master_iface = match requested_master {
            Some(m) => m.to_string(),
            None => match wireless_rows.iter().find(|r| {
                let name = r.get("name").map(String::as_str).unwrap_or("");
                let has_master = r
                    .get("master-interface")
                    .map(|s| !s.trim().is_empty())
                    .unwrap_or(false);
                !name.is_empty() && name != EXADROP_VAP_IFACE && !has_master
            }) {
                Some(row) => row.get("name").cloned().unwrap_or_default(),
                None => {
                    steps.push(ApplyStepResult {
                        step: "Virtual Wi-Fi AP".to_string(),
                        status: "failed".to_string(),
                        detail: "Router tidak memiliki interface Wi-Fi master (/interface/wireless). Gunakan Opsi 1 atau periksa paket wireless.".to_string(),
                    });
                    return Ok(());
                }
            },
        };

        // 4.1 Security Profile (open Wi-Fi; RouterOS 6 rejects =comment= on security-profiles)
        let sec_rows = client
            .command(&["/interface/wireless/security-profiles/print".into()])
            .await
            .unwrap_or_default();
        if sec_rows
            .iter()
            .any(|r| r.get("name").map(String::as_str) == Some(EXADROP_VAP_SEC_PROFILE))
        {
            steps.push(ApplyStepResult {
                step: "Security Profile Wi-Fi".to_string(),
                status: "skipped".to_string(),
                detail: format!("Profile '{}' sudah ada (open)", EXADROP_VAP_SEC_PROFILE),
            });
        } else {
            match client
                .command(&[
                    "/interface/wireless/security-profiles/add".into(),
                    format!("=name={}", EXADROP_VAP_SEC_PROFILE),
                    "=mode=none".into(),
                ])
                .await
            {
                Ok(_) => steps.push(ApplyStepResult {
                    step: "Security Profile Wi-Fi".to_string(),
                    status: "applied".to_string(),
                    detail: format!("Dibuat '{}' (mode=none)", EXADROP_VAP_SEC_PROFILE),
                }),
                Err(e) => {
                    steps.push(ApplyStepResult {
                        step: "Security Profile Wi-Fi".to_string(),
                        status: "failed".to_string(),
                        detail: e.to_string(),
                    });
                    return Ok(());
                }
            }
        }

        // 4.2 Virtual Wi-Fi AP Interface
        let existing_vap = wireless_rows
            .iter()
            .find(|r| r.get("name").map(String::as_str) == Some(EXADROP_VAP_IFACE));
        let vap_res = if let Some(row) = existing_vap {
            let id = row.get(".id").cloned().unwrap_or_default();
            client
                .command(&[
                    "/interface/wireless/set".into(),
                    format!("=.id={}", id),
                    format!("=master-interface={}", master_iface),
                    format!("=ssid={}", ssid),
                    format!("=security-profile={}", EXADROP_VAP_SEC_PROFILE),
                    "=default-forwarding=no".into(),
                    "=disabled=no".into(),
                    format!("=comment={}", EXADROP_VAP_COMMENT),
                ])
                .await
                .map(|_| {
                    (
                        "updated",
                        format!("Diperbarui {} (SSID: {})", EXADROP_VAP_IFACE, ssid),
                    )
                })
        } else {
            client
                .command(&[
                    "/interface/wireless/add".into(),
                    format!("=name={}", EXADROP_VAP_IFACE),
                    format!("=master-interface={}", master_iface),
                    format!("=ssid={}", ssid),
                    format!("=security-profile={}", EXADROP_VAP_SEC_PROFILE),
                    "=default-forwarding=no".into(),
                    "=disabled=no".into(),
                    format!("=comment={}", EXADROP_VAP_COMMENT),
                ])
                .await
                .map(|_| {
                    (
                        "applied",
                        format!(
                            "Dibuat {} di atas {} (SSID: {})",
                            EXADROP_VAP_IFACE, master_iface, ssid
                        ),
                    )
                })
        };
        match vap_res {
            Ok((status, detail)) => steps.push(ApplyStepResult {
                step: "Virtual Wi-Fi AP".to_string(),
                status: status.to_string(),
                detail,
            }),
            Err(e) => {
                steps.push(ApplyStepResult {
                    step: "Virtual Wi-Fi AP".to_string(),
                    status: "failed".to_string(),
                    detail: e.to_string(),
                });
                return Ok(());
            }
        }

        // 4.3 IP Address on Virtual AP
        let gateway_ip = format!("{}.1", subnet);
        let addr_cidr = format!("{}/24", gateway_ip);
        let addr_rows = client
            .command(&["/ip/address/print".into()])
            .await
            .unwrap_or_default();
        let existing_addr = addr_rows.iter().find(|r| {
            r.get("interface").map(String::as_str) == Some(EXADROP_VAP_IFACE)
                || r.get("comment").map(String::as_str) == Some(EXADROP_VAP_COMMENT)
        });
        let addr_res = if let Some(row) = existing_addr {
            let id = row.get(".id").cloned().unwrap_or_default();
            client
                .command(&[
                    "/ip/address/set".into(),
                    format!("=.id={}", id),
                    format!("=address={}", addr_cidr),
                    format!("=interface={}", EXADROP_VAP_IFACE),
                    "=disabled=no".into(),
                    format!("=comment={}", EXADROP_VAP_COMMENT),
                ])
                .await
                .map(|_| {
                    (
                        "updated",
                        format!("Diperbarui {} pada {}", addr_cidr, EXADROP_VAP_IFACE),
                    )
                })
        } else {
            client
                .command(&[
                    "/ip/address/add".into(),
                    format!("=address={}", addr_cidr),
                    format!("=interface={}", EXADROP_VAP_IFACE),
                    "=disabled=no".into(),
                    format!("=comment={}", EXADROP_VAP_COMMENT),
                ])
                .await
                .map(|_| {
                    (
                        "applied",
                        format!("Ditambahkan {} pada {}", addr_cidr, EXADROP_VAP_IFACE),
                    )
                })
        };
        match addr_res {
            Ok((status, detail)) => steps.push(ApplyStepResult {
                step: "IP Address Virtual AP".to_string(),
                status: status.to_string(),
                detail,
            }),
            Err(e) => steps.push(ApplyStepResult {
                step: "IP Address Virtual AP".to_string(),
                status: "failed".to_string(),
                detail: e.to_string(),
            }),
        }

        // 4.4 IP Pool (RouterOS 6 rejects =comment= on /ip/pool)
        let pool_ranges = format!("{}.10-{}.250", subnet, subnet);
        let pool_rows = client
            .command(&["/ip/pool/print".into()])
            .await
            .unwrap_or_default();
        let pool_res = if let Some(row) = pool_rows
            .iter()
            .find(|r| r.get("name").map(String::as_str) == Some(EXADROP_VAP_POOL))
        {
            let id = row.get(".id").cloned().unwrap_or_default();
            client
                .command(&[
                    "/ip/pool/set".into(),
                    format!("=.id={}", id),
                    format!("=name={}", EXADROP_VAP_POOL),
                    format!("=ranges={}", pool_ranges),
                ])
                .await
                .map(|_| ("updated", format!("{} ({})", EXADROP_VAP_POOL, pool_ranges)))
        } else {
            client
                .command(&[
                    "/ip/pool/add".into(),
                    format!("=name={}", EXADROP_VAP_POOL),
                    format!("=ranges={}", pool_ranges),
                ])
                .await
                .map(|_| ("applied", format!("{} ({})", EXADROP_VAP_POOL, pool_ranges)))
        };
        match pool_res {
            Ok((status, detail)) => steps.push(ApplyStepResult {
                step: "IP Pool Virtual AP".to_string(),
                status: status.to_string(),
                detail,
            }),
            Err(e) => steps.push(ApplyStepResult {
                step: "IP Pool Virtual AP".to_string(),
                status: "failed".to_string(),
                detail: e.to_string(),
            }),
        }

        // 4.5 DHCP Network & DHCP Server
        let network_cidr = format!("{}.0/24", subnet);
        let net_rows = client
            .command(&["/ip/dhcp-server/network/print".into()])
            .await
            .unwrap_or_default();
        let existing_net = net_rows.iter().find(|r| {
            r.get("comment").map(String::as_str) == Some(EXADROP_VAP_COMMENT)
                || r.get("address").map(String::as_str) == Some(network_cidr.as_str())
        });
        let net_res = if let Some(row) = existing_net {
            let id = row.get(".id").cloned().unwrap_or_default();
            client
                .command(&[
                    "/ip/dhcp-server/network/set".into(),
                    format!("=.id={}", id),
                    format!("=address={}", network_cidr),
                    format!("=gateway={}", gateway_ip),
                    format!("=dns-server={}", gateway_ip),
                    format!("=comment={}", EXADROP_VAP_COMMENT),
                ])
                .await
                .map(|_| ("updated", format!("Network {}", network_cidr)))
        } else {
            client
                .command(&[
                    "/ip/dhcp-server/network/add".into(),
                    format!("=address={}", network_cidr),
                    format!("=gateway={}", gateway_ip),
                    format!("=dns-server={}", gateway_ip),
                    format!("=comment={}", EXADROP_VAP_COMMENT),
                ])
                .await
                .map(|_| ("applied", format!("Network {}", network_cidr)))
        };
        if let Err(e) = &net_res {
            steps.push(ApplyStepResult {
                step: "DHCP Network Virtual AP".to_string(),
                status: "failed".to_string(),
                detail: e.to_string(),
            });
        }

        let dhcp_rows = client
            .command(&["/ip/dhcp-server/print".into()])
            .await
            .unwrap_or_default();
        let dhcp_res = if let Some(row) = dhcp_rows
            .iter()
            .find(|r| r.get("name").map(String::as_str) == Some(EXADROP_VAP_DHCP))
        {
            let id = row.get(".id").cloned().unwrap_or_default();
            client
                .command(&[
                    "/ip/dhcp-server/set".into(),
                    format!("=.id={}", id),
                    format!("=name={}", EXADROP_VAP_DHCP),
                    format!("=interface={}", EXADROP_VAP_IFACE),
                    format!("=address-pool={}", EXADROP_VAP_POOL),
                    "=lease-time=1h".into(),
                    "=disabled=no".into(),
                ])
                .await
                .map(|_| {
                    (
                        "updated",
                        format!("Diperbarui {} ({})", EXADROP_VAP_DHCP, network_cidr),
                    )
                })
        } else {
            client
                .command(&[
                    "/ip/dhcp-server/add".into(),
                    format!("=name={}", EXADROP_VAP_DHCP),
                    format!("=interface={}", EXADROP_VAP_IFACE),
                    format!("=address-pool={}", EXADROP_VAP_POOL),
                    "=lease-time=1h".into(),
                    "=disabled=no".into(),
                ])
                .await
                .map(|_| {
                    (
                        "applied",
                        format!("Dibuat {} ({})", EXADROP_VAP_DHCP, network_cidr),
                    )
                })
        };
        match dhcp_res {
            Ok((status, detail)) => steps.push(ApplyStepResult {
                step: "DHCP Server Virtual AP".to_string(),
                status: status.to_string(),
                detail,
            }),
            Err(e) => steps.push(ApplyStepResult {
                step: "DHCP Server Virtual AP".to_string(),
                status: "failed".to_string(),
                detail: e.to_string(),
            }),
        }

        // 4.6 Dedicated Portal HTML via FTP (hotspot-exadrop/login.html & rlogin.html)
        match FtpClient::connect_and_login(&req.host, ftp_port, &req.username, &req.password).await
        {
            Ok(mut ftp) => {
                let html = build_redirect_login_html(exadrop_url, &self.shop_name);
                let login_path = format!("{}/login.html", vap_html_dir);
                let rlogin_path = format!("{}/rlogin.html", vap_html_dir);
                let ftp_res: Result<String, AppError> = async {
                    ftp.ensure_dir(&vap_html_dir).await?;
                    ftp.upload_file(&login_path, html.as_bytes()).await?;
                    ftp.upload_file(&rlogin_path, html.as_bytes()).await?;
                    Ok(format!(
                        "Redirect dipasang di {} & {} (hotspot lama tidak disentuh)",
                        login_path, rlogin_path
                    ))
                }
                .await;
                ftp.quit().await;

                match ftp_res {
                    Ok(detail) => steps.push(ApplyStepResult {
                        step: "Portal HTML Virtual AP".to_string(),
                        status: "applied".to_string(),
                        detail,
                    }),
                    Err(e) => steps.push(ApplyStepResult {
                        step: "Portal HTML Virtual AP".to_string(),
                        status: "failed".to_string(),
                        detail: e.to_string(),
                    }),
                }
            }
            Err(e) => steps.push(ApplyStepResult {
                step: "Portal HTML Virtual AP".to_string(),
                status: "failed".to_string(),
                detail: format!(
                    "Gagal konek FTP port {} (pastikan service ftp aktif): {}",
                    ftp_port, e
                ),
            }),
        }

        // 4.7 Separate Hotspot Profile & Server (RouterOS 6 rejects =comment= on both)
        let hs_prof_rows = client
            .command(&["/ip/hotspot/profile/print".into()])
            .await
            .unwrap_or_default();
        let hs_prof_res = if let Some(row) = hs_prof_rows
            .iter()
            .find(|r| r.get("name").map(String::as_str) == Some(EXADROP_VAP_HS_PROFILE))
        {
            let id = row.get(".id").cloned().unwrap_or_default();
            client
                .command(&[
                    "/ip/hotspot/profile/set".into(),
                    format!("=.id={}", id),
                    format!("=name={}", EXADROP_VAP_HS_PROFILE),
                    format!("=hotspot-address={}", gateway_ip),
                    "=dns-name=".into(),
                    format!("=html-directory={}", vap_html_dir),
                    "=login-by=http-chap".into(),
                ])
                .await
                .map(|_| ("updated", format!("Profile {}", EXADROP_VAP_HS_PROFILE)))
        } else {
            client
                .command(&[
                    "/ip/hotspot/profile/add".into(),
                    format!("=name={}", EXADROP_VAP_HS_PROFILE),
                    format!("=hotspot-address={}", gateway_ip),
                    "=dns-name=".into(),
                    format!("=html-directory={}", vap_html_dir),
                    "=login-by=http-chap".into(),
                ])
                .await
                .map(|_| ("applied", format!("Profile {}", EXADROP_VAP_HS_PROFILE)))
        };
        if let Err(e) = &hs_prof_res {
            steps.push(ApplyStepResult {
                step: "Hotspot Profile Virtual AP".to_string(),
                status: "failed".to_string(),
                detail: e.to_string(),
            });
        }

        let hs_rows = client
            .command(&["/ip/hotspot/print".into()])
            .await
            .unwrap_or_default();
        let hs_res = if let Some(row) = hs_rows
            .iter()
            .find(|r| r.get("name").map(String::as_str) == Some(EXADROP_VAP_HS_SERVER))
        {
            let id = row.get(".id").cloned().unwrap_or_default();
            client
                .command(&[
                    "/ip/hotspot/set".into(),
                    format!("=.id={}", id),
                    format!("=name={}", EXADROP_VAP_HS_SERVER),
                    format!("=interface={}", EXADROP_VAP_IFACE),
                    format!("=address-pool={}", EXADROP_VAP_POOL),
                    format!("=profile={}", EXADROP_VAP_HS_PROFILE),
                    "=disabled=no".into(),
                ])
                .await
                .map(|_| {
                    (
                        "updated",
                        format!(
                            "Hotspot {} aktif di {}",
                            EXADROP_VAP_HS_SERVER, EXADROP_VAP_IFACE
                        ),
                    )
                })
        } else {
            client
                .command(&[
                    "/ip/hotspot/add".into(),
                    format!("=name={}", EXADROP_VAP_HS_SERVER),
                    format!("=interface={}", EXADROP_VAP_IFACE),
                    format!("=address-pool={}", EXADROP_VAP_POOL),
                    format!("=profile={}", EXADROP_VAP_HS_PROFILE),
                    "=disabled=no".into(),
                ])
                .await
                .map(|_| {
                    (
                        "applied",
                        format!(
                            "Hotspot {} dibuat di {}",
                            EXADROP_VAP_HS_SERVER, EXADROP_VAP_IFACE
                        ),
                    )
                })
        };
        match hs_res {
            Ok((status, detail)) => steps.push(ApplyStepResult {
                step: "Hotspot Server Virtual AP".to_string(),
                status: status.to_string(),
                detail,
            }),
            Err(e) => steps.push(ApplyStepResult {
                step: "Hotspot Server Virtual AP".to_string(),
                status: "failed".to_string(),
                detail: e.to_string(),
            }),
        }

        // 4.8 Firewall Isolation (block internet & other LAN devices)
        if req.block_internet {
            let fw_rows = client
                .command(&["/ip/firewall/filter/print".into()])
                .await
                .unwrap_or_default();
            for row in fw_rows
                .iter()
                .filter(|r| r.get("comment").map(String::as_str) == Some(EXADROP_VAP_COMMENT))
            {
                if let Some(id) = row.get(".id") {
                    let _ = client
                        .command(&["/ip/firewall/filter/remove".into(), format!("=.id={}", id)])
                        .await;
                }
            }

            let allow_res = client
                .command(&[
                    "/ip/firewall/filter/add".into(),
                    "=chain=forward".into(),
                    format!("=in-interface={}", EXADROP_VAP_IFACE),
                    format!("=dst-address={}", server_ip),
                    "=protocol=tcp".into(),
                    format!("=dst-port={}", server_port),
                    "=action=accept".into(),
                    format!("=comment={}", EXADROP_VAP_COMMENT),
                ])
                .await;
            let drop_res = client
                .command(&[
                    "/ip/firewall/filter/add".into(),
                    "=chain=forward".into(),
                    format!("=in-interface={}", EXADROP_VAP_IFACE),
                    "=action=drop".into(),
                    format!("=comment={}", EXADROP_VAP_COMMENT),
                ])
                .await;
            let mgmt_drop_res = client
                .command(&[
                    "/ip/firewall/filter/add".into(),
                    "=chain=input".into(),
                    format!("=in-interface={}", EXADROP_VAP_IFACE),
                    "=protocol=tcp".into(),
                    "=dst-port=21,22,23,2006,3108,8291,8728,8729".into(),
                    "=action=drop".into(),
                    format!("=comment={}", EXADROP_VAP_COMMENT),
                ])
                .await;

            match (allow_res, drop_res, mgmt_drop_res) {
                (Ok(_), Ok(_), Ok(_)) => steps.push(ApplyStepResult {
                    step: "Firewall Isolasi Print".to_string(),
                    status: "applied".to_string(),
                    detail: format!(
                        "Hanya izinkan {}:{} dari {}, internet/LAN lain & port manajemen router diblokir",
                        server_ip, server_port, EXADROP_VAP_IFACE
                    ),
                }),
                (Err(e), _, _) | (_, Err(e), _) | (_, _, Err(e)) => steps.push(ApplyStepResult {
                    step: "Firewall Isolasi Print".to_string(),
                    status: "failed".to_string(),
                    detail: e.to_string(),
                }),
            }
        }

        Ok(())
    }

    pub async fn remove_virtual_ap(
        &self,
        req: &MikrotikRemoveVirtualApRequest,
    ) -> Result<MikrotikRemoveVirtualApResponse, AppError> {
        let port = req.port.unwrap_or(8728);
        let ftp_port = req.ftp_port.unwrap_or(21);
        let vap_html_dir = resolve_vap_html_dir(req.hotspot_html_dir.as_deref());

        let mut client = RouterOsClient::connect(&req.host, port).await?;
        client.login(&req.username, &req.password).await?;

        let mut steps = Vec::new();

        // Remove in reverse dependency order
        type RowMatcher = fn(&std::collections::HashMap<String, String>) -> bool;
        let cleanup_targets: Vec<(&str, &str, &str, RowMatcher)> = vec![
            (
                "Firewall Isolasi Print",
                "/ip/firewall/filter/print",
                "/ip/firewall/filter/remove",
                |r| r.get("comment").map(String::as_str) == Some(EXADROP_VAP_COMMENT),
            ),
            (
                "Hotspot Server Virtual AP",
                "/ip/hotspot/print",
                "/ip/hotspot/remove",
                |r| r.get("name").map(String::as_str) == Some(EXADROP_VAP_HS_SERVER),
            ),
            (
                "Hotspot Profile Virtual AP",
                "/ip/hotspot/profile/print",
                "/ip/hotspot/profile/remove",
                |r| r.get("name").map(String::as_str) == Some(EXADROP_VAP_HS_PROFILE),
            ),
            (
                "DHCP Server Virtual AP",
                "/ip/dhcp-server/print",
                "/ip/dhcp-server/remove",
                |r| r.get("name").map(String::as_str) == Some(EXADROP_VAP_DHCP),
            ),
            (
                "DHCP Network Virtual AP",
                "/ip/dhcp-server/network/print",
                "/ip/dhcp-server/network/remove",
                |r| r.get("comment").map(String::as_str) == Some(EXADROP_VAP_COMMENT),
            ),
            (
                "IP Pool Virtual AP",
                "/ip/pool/print",
                "/ip/pool/remove",
                |r| r.get("name").map(String::as_str) == Some(EXADROP_VAP_POOL),
            ),
            (
                "IP Address Virtual AP",
                "/ip/address/print",
                "/ip/address/remove",
                |r| {
                    r.get("interface").map(String::as_str) == Some(EXADROP_VAP_IFACE)
                        || r.get("comment").map(String::as_str) == Some(EXADROP_VAP_COMMENT)
                },
            ),
            (
                "Virtual Wi-Fi AP",
                "/interface/wireless/print",
                "/interface/wireless/remove",
                |r| r.get("name").map(String::as_str) == Some(EXADROP_VAP_IFACE),
            ),
            (
                "Security Profile Wi-Fi",
                "/interface/wireless/security-profiles/print",
                "/interface/wireless/security-profiles/remove",
                |r| r.get("name").map(String::as_str) == Some(EXADROP_VAP_SEC_PROFILE),
            ),
        ];

        for (label, print_cmd, remove_cmd, predicate) in cleanup_targets {
            let rows = client
                .command(&[print_cmd.to_string()])
                .await
                .unwrap_or_default();
            let matching_ids: Vec<String> = rows
                .iter()
                .filter(|r| predicate(r))
                .filter_map(|r| r.get(".id").cloned())
                .collect();

            if matching_ids.is_empty() {
                steps.push(ApplyStepResult {
                    step: label.to_string(),
                    status: "skipped".to_string(),
                    detail: "Tidak ditemukan (sudah bersih)".to_string(),
                });
                continue;
            }

            let mut removed = 0usize;
            let mut last_err = None;
            for id in matching_ids {
                match client
                    .command(&[remove_cmd.to_string(), format!("=.id={}", id)])
                    .await
                {
                    Ok(_) => removed += 1,
                    Err(e) => last_err = Some(e.to_string()),
                }
            }
            if let Some(err) = last_err {
                steps.push(ApplyStepResult {
                    step: label.to_string(),
                    status: "failed".to_string(),
                    detail: err,
                });
            } else {
                steps.push(ApplyStepResult {
                    step: label.to_string(),
                    status: "applied".to_string(),
                    detail: format!("{} item dihapus", removed),
                });
            }
        }

        // Best-effort FTP cleanup of hotspot-exadrop folder
        match FtpClient::connect_and_login(&req.host, ftp_port, &req.username, &req.password).await
        {
            Ok(mut ftp) => {
                let res: Result<(), AppError> = async {
                    ftp.delete_file(&format!("{}/login.html", vap_html_dir))
                        .await?;
                    ftp.delete_file(&format!("{}/rlogin.html", vap_html_dir))
                        .await?;
                    ftp.remove_dir(&vap_html_dir).await?;
                    Ok(())
                }
                .await;
                ftp.quit().await;
                match res {
                    Ok(()) => steps.push(ApplyStepResult {
                        step: "Portal HTML Virtual AP".to_string(),
                        status: "applied".to_string(),
                        detail: format!("Folder {} dibersihkan", vap_html_dir),
                    }),
                    Err(e) => steps.push(ApplyStepResult {
                        step: "Portal HTML Virtual AP".to_string(),
                        status: "skipped".to_string(),
                        detail: format!("Lewati hapus folder FTP: {}", e),
                    }),
                }
            }
            Err(e) => steps.push(ApplyStepResult {
                step: "Portal HTML Virtual AP".to_string(),
                status: "skipped".to_string(),
                detail: format!("FTP tidak terhubung, hapus folder manual jika perlu: {}", e),
            }),
        }

        tracing::info!(
            host = %req.host,
            steps = steps.len(),
            "Removed ExaDrop Virtual Wi-Fi AP from MikroTik router"
        );

        Ok(MikrotikRemoveVirtualApResponse { steps })
    }

    pub async fn restore_login_html(
        &self,
        req: &MikrotikRestoreRequest,
    ) -> Result<String, AppError> {
        let ftp_port = req.ftp_port.unwrap_or(21);
        let html_dir = req
            .hotspot_html_dir
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or("hotspot")
            .trim_matches('/');
        let login_path = format!("{}/login.html", html_dir);
        let backup_path = format!("{}/login.html.exadrop.bak", html_dir);

        let mut ftp =
            FtpClient::connect_and_login(&req.host, ftp_port, &req.username, &req.password).await?;
        let backup_bytes = ftp.download_file(&backup_path).await?;
        let Some(orig) = backup_bytes else {
            ftp.quit().await;
            return Err(AppError::not_found(
                format!("Backup file '{}' not found on router", backup_path),
                CODE_MIKROTIK_BACKUP_NOT_FOUND,
            ));
        };

        let res = ftp.upload_file(&login_path, &orig).await;
        ftp.quit().await;
        res?;

        tracing::info!(host = %req.host, path = %login_path, "Restored hotspot/login.html from backup");
        Ok(format!("{} dipulihkan dari {}", login_path, backup_path))
    }
}

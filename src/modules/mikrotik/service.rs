use crate::{
    constants::codes::CODE_MIKROTIK_BACKUP_NOT_FOUND,
    modules::{
        mikrotik::{
            client::RouterOsClient,
            discovery::discover_mikrotik_routers,
            dto::{
                ApplyStepResult, DhcpLeaseInfo, DiscoveredRouter, HotspotInfo,
                MikrotikApplyRequest, MikrotikApplyResponse, MikrotikConnectRequest,
                MikrotikInspectResponse, MikrotikRestoreRequest,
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
        let exadrop_url = if server_port == 80 {
            format!("http://{}", server_ip)
        } else {
            format!("http://{}:{}", server_ip, server_port)
        };

        let mut client = RouterOsClient::connect(&req.host, port).await?;
        client.login(&req.username, &req.password).await?;

        let mut steps = Vec::new();

        // 1. Walled Garden IP (idempotent, never touches unrelated rules like QRIS)
        if req.add_walled_garden {
            let existing = client
                .command(&["/ip/hotspot/walled-garden/ip/print".into()])
                .await
                .unwrap_or_default();
            let matched = existing
                .iter()
                .find(|r| r.get("comment").map(String::as_str) == Some(EXADROP_WG_COMMENT));

            let res = if let Some(rule) = matched {
                let id = rule.get(".id").cloned().unwrap_or_default();
                client
                    .command(&[
                        "/ip/hotspot/walled-garden/ip/set".into(),
                        format!("=.id={}", id),
                        format!("=dst-address={}", server_ip),
                        "=protocol=tcp".into(),
                        format!("=dst-port={}", server_port),
                        "=action=accept".into(),
                        "=disabled=no".into(),
                        format!("=comment={}", EXADROP_WG_COMMENT),
                    ])
                    .await
                    .map(|_| {
                        (
                            "updated",
                            format!("Diperbarui -> {}:{}", server_ip, server_port),
                        )
                    })
            } else {
                client
                    .command(&[
                        "/ip/hotspot/walled-garden/ip/add".into(),
                        "=action=accept".into(),
                        "=disabled=no".into(),
                        "=protocol=tcp".into(),
                        format!("=dst-address={}", server_ip),
                        format!("=dst-port={}", server_port),
                        format!("=comment={}", EXADROP_WG_COMMENT),
                    ])
                    .await
                    .map(|_| {
                        (
                            "applied",
                            format!("Ditambahkan -> {}:{}", server_ip, server_port),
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

        // 2. Static DNS Alias
        if req.add_dns_static {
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

        // 4. Hotspot login.html update via FTP with automatic backup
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

            match FtpClient::connect_and_login(&req.host, ftp_port, &req.username, &req.password)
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
                            inject_exadrop_button_html(&orig_str, &exadrop_url, &self.shop_name)
                        } else {
                            build_redirect_login_html(&exadrop_url, &self.shop_name)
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

        tracing::info!(
            host = %req.host,
            server_ip = %server_ip,
            steps = steps.len(),
            "Applied ExaDrop setup to MikroTik router"
        );

        Ok(MikrotikApplyResponse { steps, exadrop_url })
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

use chrono::{DateTime, Utc};
use flate2::read::GzDecoder;
use futures_util::StreamExt;
use std::{
    env,
    io::Cursor,
    path::{Path, PathBuf},
    process::Stdio,
    sync::Arc,
};
use tar::Archive;
use tokio::{
    io::{AsyncBufReadExt, AsyncWriteExt, BufReader},
    process::{Child, Command},
    sync::Mutex,
};

use crate::{
    constants::codes::CODE_TUNNEL_START_FAILED,
    modules::{
        print_queue::dto::RealtimeQueueEvent,
        tunnel::dto::{MODE_CLOUDFLARE_NAMED, MODE_CLOUDFLARE_QUICK, MODE_CUSTOM, MODE_OFF},
    },
    pkg::{errors::AppError, realtime::RealtimeHub},
};

use super::dto::{STATE_ERROR, STATE_RUNNING, STATE_STARTING, STATE_STOPPED};

const CLOUDFLARED_BIN_NAME: &str = if cfg!(windows) {
    "cloudflared.exe"
} else {
    "cloudflared"
};

/// Locates `cloudflared` in the app's managed `bin_dir` or on system `PATH`.
pub fn find_cloudflared_binary(bin_dir: &Path) -> Option<PathBuf> {
    let local_candidate = bin_dir.join(CLOUDFLARED_BIN_NAME);
    if local_candidate.is_file() {
        return Some(local_candidate);
    }

    if let Some(paths) = env::var_os("PATH") {
        for dir in env::split_paths(&paths) {
            let candidate = dir.join(CLOUDFLARED_BIN_NAME);
            if candidate.is_file() {
                return Some(candidate);
            }
        }
    }

    None
}

/// Parses a `https://<subdomain>.trycloudflare.com` URL from a `cloudflared` stderr log line.
pub fn parse_trycloudflare_url(line: &str) -> Option<String> {
    let marker = "https://";
    let mut rest = line;

    while let Some(idx) = rest.find(marker) {
        let after = &rest[idx..];
        let end = after
            .find(|c: char| !(c.is_ascii_alphanumeric() || matches!(c, '-' | '.' | ':' | '/')))
            .unwrap_or(after.len());
        let candidate = after[..end].trim_end_matches(['.', ',', '|', ')', ']', '"', '\'']);
        if let Some(host) = candidate
            .strip_prefix("https://")
            .and_then(|s| s.split('/').next())
        {
            if host.ends_with(".trycloudflare.com") && host.len() > ".trycloudflare.com".len() {
                return Some(format!("https://{}", host));
            }
        }
        rest = &after[marker.len()..];
    }

    None
}

fn cloudflared_download_url() -> Result<(&'static str, bool), AppError> {
    let os = env::consts::OS;
    let arch = env::consts::ARCH;

    match (os, arch) {
        ("macos", "aarch64") => Ok((
            "https://github.com/cloudflare/cloudflared/releases/latest/download/cloudflared-darwin-arm64.tgz",
            true,
        )),
        ("macos", "x86_64") => Ok((
            "https://github.com/cloudflare/cloudflared/releases/latest/download/cloudflared-darwin-amd64.tgz",
            true,
        )),
        ("windows", "x86_64") => Ok((
            "https://github.com/cloudflare/cloudflared/releases/latest/download/cloudflared-windows-amd64.exe",
            false,
        )),
        ("linux", "x86_64") => Ok((
            "https://github.com/cloudflare/cloudflared/releases/latest/download/cloudflared-linux-amd64",
            false,
        )),
        ("linux", "aarch64") => Ok((
            "https://github.com/cloudflare/cloudflared/releases/latest/download/cloudflared-linux-arm64",
            false,
        )),
        _ => Err(AppError::bad_request(
            format!(
                "Automatic cloudflared download is not supported for {}-{}. Please install cloudflared manually.",
                os, arch
            ),
            CODE_TUNNEL_START_FAILED,
        )),
    }
}

/// Downloads the official `cloudflared` binary into `bin_dir`.
pub async fn download_cloudflared(bin_dir: &Path) -> Result<PathBuf, AppError> {
    let (url, is_tgz) = cloudflared_download_url()?;

    tokio::fs::create_dir_all(bin_dir).await.map_err(|e| {
        AppError::internal(format!("Failed to create cloudflared bin directory: {}", e))
    })?;

    tracing::info!(url = %url, "Downloading official cloudflared binary");

    let client = reqwest::Client::builder()
        .timeout(std::time::Duration::from_secs(180))
        .build()
        .map_err(|e| AppError::internal(format!("Failed to initialize HTTP client: {}", e)))?;

    let resp = client.get(url).send().await.map_err(|e| {
        AppError::bad_request(
            format!("Failed to download cloudflared: {}", e),
            CODE_TUNNEL_START_FAILED,
        )
    })?;

    if !resp.status().is_success() {
        return Err(AppError::bad_request(
            format!("cloudflared download returned HTTP {}", resp.status()),
            CODE_TUNNEL_START_FAILED,
        ));
    }

    let dest_path = bin_dir.join(CLOUDFLARED_BIN_NAME);
    let tmp_path = bin_dir.join(format!("{}.tmp", CLOUDFLARED_BIN_NAME));

    if is_tgz {
        let mut bytes = Vec::new();
        let mut stream = resp.bytes_stream();
        while let Some(chunk) = stream.next().await {
            let chunk = chunk.map_err(|e| {
                AppError::bad_request(
                    format!("Failed while downloading cloudflared archive: {}", e),
                    CODE_TUNNEL_START_FAILED,
                )
            })?;
            bytes.extend_from_slice(&chunk);
        }

        let extracted = tokio::task::spawn_blocking(move || -> Result<Vec<u8>, String> {
            let gz = GzDecoder::new(Cursor::new(bytes));
            let mut archive = Archive::new(gz);
            for entry in archive.entries().map_err(|e| e.to_string())? {
                let mut entry = entry.map_err(|e| e.to_string())?;
                let path = entry.path().map_err(|e| e.to_string())?;
                if path
                    .file_name()
                    .and_then(|n| n.to_str())
                    .is_some_and(|n| n == "cloudflared")
                {
                    let mut out = Vec::new();
                    std::io::Read::read_to_end(&mut entry, &mut out).map_err(|e| e.to_string())?;
                    return Ok(out);
                }
            }
            Err("cloudflared binary not found inside downloaded archive".to_string())
        })
        .await
        .map_err(|e| AppError::internal(format!("Archive extraction task failed: {}", e)))?
        .map_err(|e| AppError::bad_request(e, CODE_TUNNEL_START_FAILED))?;

        tokio::fs::write(&tmp_path, extracted).await.map_err(|e| {
            AppError::internal(format!("Failed to write cloudflared binary: {}", e))
        })?;
    } else {
        let mut file = tokio::fs::File::create(&tmp_path).await.map_err(|e| {
            AppError::internal(format!(
                "Failed to create temporary cloudflared file: {}",
                e
            ))
        })?;
        let mut stream = resp.bytes_stream();
        while let Some(chunk) = stream.next().await {
            let chunk = chunk.map_err(|e| {
                AppError::bad_request(
                    format!("Failed while downloading cloudflared: {}", e),
                    CODE_TUNNEL_START_FAILED,
                )
            })?;
            file.write_all(&chunk).await.map_err(|e| {
                AppError::internal(format!("Failed writing cloudflared binary: {}", e))
            })?;
        }
        file.flush().await.map_err(|e| {
            AppError::internal(format!("Failed flushing cloudflared binary: {}", e))
        })?;
    }

    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let perms = std::fs::Permissions::from_mode(0o755);
        std::fs::set_permissions(&tmp_path, perms).map_err(|e| {
            AppError::internal(format!("Failed to mark cloudflared executable: {}", e))
        })?;
    }

    tokio::fs::rename(&tmp_path, &dest_path)
        .await
        .map_err(|e| AppError::internal(format!("Failed to finalize cloudflared binary: {}", e)))?;

    tracing::info!(path = %dest_path.display(), "cloudflared installed successfully");
    Ok(dest_path)
}

#[derive(Debug, Clone)]
pub struct TunnelRuntimeSnapshot {
    pub state: String,
    pub mode: String,
    pub public_url: Option<String>,
    pub started_at: Option<DateTime<Utc>>,
    pub last_error: Option<String>,
}

struct TunnelProcessInner {
    child: Option<Child>,
    state: String,
    mode: String,
    public_url: Option<String>,
    started_at: Option<DateTime<Utc>>,
    last_error: Option<String>,
    generation: u64,
}

impl Default for TunnelProcessInner {
    fn default() -> Self {
        Self {
            child: None,
            state: STATE_STOPPED.to_string(),
            mode: MODE_OFF.to_string(),
            public_url: None,
            started_at: None,
            last_error: None,
            generation: 0,
        }
    }
}

#[derive(Clone, Default)]
pub struct TunnelProcessManager {
    inner: Arc<Mutex<TunnelProcessInner>>,
}

impl TunnelProcessManager {
    pub fn new() -> Self {
        Self::default()
    }

    pub async fn snapshot(&self) -> TunnelRuntimeSnapshot {
        let mut inner = self.inner.lock().await;
        // Reap exited child process lazily so status reflects real process state.
        if let Some(child) = inner.child.as_mut() {
            if let Ok(Some(exit)) = child.try_wait() {
                inner.child = None;
                if inner.state != STATE_STOPPED {
                    inner.state = if exit.success() {
                        STATE_STOPPED.to_string()
                    } else {
                        STATE_ERROR.to_string()
                    };
                    inner.public_url = None;
                    if !exit.success() && inner.last_error.is_none() {
                        inner.last_error = Some(format!("cloudflared exited with status {}", exit));
                    }
                }
            }
        }

        TunnelRuntimeSnapshot {
            state: inner.state.clone(),
            mode: inner.mode.clone(),
            public_url: inner.public_url.clone(),
            started_at: inner.started_at,
            last_error: inner.last_error.clone(),
        }
    }

    pub async fn active_public_url(&self) -> Option<String> {
        let snap = self.snapshot().await;
        if snap.state == STATE_RUNNING {
            snap.public_url
        } else {
            None
        }
    }

    pub async fn start_quick(
        &self,
        binary: &Path,
        local_port: u16,
        hub: Arc<RealtimeHub>,
    ) -> Result<(), AppError> {
        self.stop_internal().await;

        let local_target = format!("http://127.0.0.1:{}", local_port);
        let mut cmd = Command::new(binary);
        cmd.args(["tunnel", "--no-autoupdate", "--url", &local_target])
            .stdout(Stdio::null())
            .stderr(Stdio::piped())
            .kill_on_drop(true);

        let mut child = cmd.spawn().map_err(|e| {
            tracing::error!(error = %e, binary = %binary.display(), "Failed to spawn cloudflared quick tunnel");
            AppError::bad_request(
                format!("Failed to start cloudflared: {}", e),
                CODE_TUNNEL_START_FAILED,
            )
        })?;

        let stderr = child.stderr.take();
        let generation = {
            let mut inner = self.inner.lock().await;
            inner.generation += 1;
            inner.child = Some(child);
            inner.state = STATE_STARTING.to_string();
            inner.mode = MODE_CLOUDFLARE_QUICK.to_string();
            inner.public_url = None;
            inner.started_at = Some(Utc::now());
            inner.last_error = None;
            inner.generation
        };

        broadcast_tunnel_event(&hub, STATE_STARTING, None).await;

        if let Some(stderr) = stderr {
            let inner_arc = self.inner.clone();
            tokio::spawn(async move {
                let mut lines = BufReader::new(stderr).lines();
                let mut last_line = None;
                while let Ok(Some(line)) = lines.next_line().await {
                    if let Some(url) = parse_trycloudflare_url(&line) {
                        let should_emit = {
                            let mut inner = inner_arc.lock().await;
                            if inner.generation == generation {
                                inner.state = STATE_RUNNING.to_string();
                                inner.public_url = Some(url.clone());
                                inner.last_error = None;
                                true
                            } else {
                                false
                            }
                        };
                        if should_emit {
                            tracing::info!(public_url = %url, "Cloudflare Quick Tunnel active");
                            broadcast_tunnel_event(&hub, STATE_RUNNING, Some(url)).await;
                        }
                    } else if !line.trim().is_empty() {
                        last_line = Some(line);
                    }
                }

                // Stream ended: mark stopped or error if this generation is still active.
                let emit_stopped = {
                    let mut inner = inner_arc.lock().await;
                    if inner.generation == generation && inner.state != STATE_STOPPED {
                        inner.child = None;
                        if inner.public_url.is_none() {
                            inner.state = STATE_ERROR.to_string();
                            inner.last_error = last_line.or_else(|| {
                                Some(
                                    "cloudflared stopped before returning a tunnel URL".to_string(),
                                )
                            });
                            Some((STATE_ERROR, None))
                        } else {
                            inner.state = STATE_STOPPED.to_string();
                            inner.public_url = None;
                            Some((STATE_STOPPED, None))
                        }
                    } else {
                        None
                    }
                };

                if let Some((st, url)) = emit_stopped {
                    broadcast_tunnel_event(&hub, st, url).await;
                }
            });
        }

        Ok(())
    }

    pub async fn start_named(
        &self,
        binary: &Path,
        token: &str,
        custom_url: Option<String>,
        hub: Arc<RealtimeHub>,
    ) -> Result<(), AppError> {
        self.stop_internal().await;

        let mut cmd = Command::new(binary);
        // Never log the tunnel token!
        cmd.args(["tunnel", "--no-autoupdate", "run", "--token", token])
            .stdout(Stdio::null())
            .stderr(Stdio::piped())
            .kill_on_drop(true);

        let mut child = cmd.spawn().map_err(|e| {
            tracing::error!(error = %e, "Failed to spawn cloudflared named tunnel");
            AppError::bad_request(
                format!("Failed to start cloudflared named tunnel: {}", e),
                CODE_TUNNEL_START_FAILED,
            )
        })?;

        let stderr = child.stderr.take();
        let clean_url = custom_url.filter(|s| !s.trim().is_empty());
        let generation = {
            let mut inner = self.inner.lock().await;
            inner.generation += 1;
            inner.child = Some(child);
            inner.state = STATE_RUNNING.to_string();
            inner.mode = MODE_CLOUDFLARE_NAMED.to_string();
            inner.public_url = clean_url.clone();
            inner.started_at = Some(Utc::now());
            inner.last_error = None;
            inner.generation
        };

        tracing::info!(public_url = ?clean_url, "Cloudflare Named Tunnel started");
        broadcast_tunnel_event(&hub, STATE_RUNNING, clean_url).await;

        if let Some(stderr) = stderr {
            let inner_arc = self.inner.clone();
            tokio::spawn(async move {
                let mut lines = BufReader::new(stderr).lines();
                let mut last_err = None;
                while let Ok(Some(line)) = lines.next_line().await {
                    if line.contains("ERR") || line.contains("failed") || line.contains("error") {
                        last_err = Some(line);
                    }
                }
                let emit_stopped = {
                    let mut inner = inner_arc.lock().await;
                    if inner.generation == generation && inner.state != STATE_STOPPED {
                        inner.child = None;
                        inner.state = if last_err.is_some() {
                            STATE_ERROR.to_string()
                        } else {
                            STATE_STOPPED.to_string()
                        };
                        inner.public_url = None;
                        inner.last_error = last_err;
                        Some(inner.state.clone())
                    } else {
                        None
                    }
                };
                if let Some(st) = emit_stopped {
                    broadcast_tunnel_event(&hub, &st, None).await;
                }
            });
        }

        Ok(())
    }

    pub async fn start_custom(&self, custom_url: String, hub: Arc<RealtimeHub>) {
        self.stop_internal().await;
        {
            let mut inner = self.inner.lock().await;
            inner.generation += 1;
            inner.state = STATE_RUNNING.to_string();
            inner.mode = MODE_CUSTOM.to_string();
            inner.public_url = Some(custom_url.clone());
            inner.started_at = Some(Utc::now());
            inner.last_error = None;
        }
        tracing::info!(public_url = %custom_url, "Custom external tunnel mode enabled");
        broadcast_tunnel_event(&hub, STATE_RUNNING, Some(custom_url)).await;
    }

    pub async fn stop(&self, hub: Arc<RealtimeHub>) {
        self.stop_internal().await;
        broadcast_tunnel_event(&hub, STATE_STOPPED, None).await;
    }

    async fn stop_internal(&self) {
        let mut child_to_kill = {
            let mut inner = self.inner.lock().await;
            inner.generation += 1;
            inner.state = STATE_STOPPED.to_string();
            inner.public_url = None;
            inner.started_at = None;
            inner.last_error = None;
            inner.child.take()
        };

        if let Some(ref mut child) = child_to_kill {
            let _ = child.kill().await;
            let _ = child.wait().await;
            tracing::info!("cloudflared process stopped cleanly");
        }
    }
}

async fn broadcast_tunnel_event(hub: &Arc<RealtimeHub>, state: &str, public_url: Option<String>) {
    let evt = RealtimeQueueEvent::TunnelStatusChanged {
        state: state.to_string(),
        public_url,
    };
    if let Ok(payload) = serde_json::to_string(&evt) {
        hub.broadcast(payload).await;
    }
}

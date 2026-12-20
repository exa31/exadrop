use std::{
    net::UdpSocket,
    path::{Component, Path, PathBuf},
};
use uuid::Uuid;

use crate::{
    constants::codes::{CODE_EXPLORER_OPEN_FAILED, CODE_STORAGE_ERROR},
    pkg::errors::AppError,
};

const MAX_STEM_CHARS: usize = 120;
const MAX_EXT_CHARS: usize = 15;

const WINDOWS_RESERVED_NAMES: &[&str] = &[
    "CON", "PRN", "AUX", "NUL", "COM1", "COM2", "COM3", "COM4", "COM5", "COM6", "COM7", "COM8",
    "COM9", "LPT1", "LPT2", "LPT3", "LPT4", "LPT5", "LPT6", "LPT7", "LPT8", "LPT9",
];

/// Sanitizes an untrusted filename so it is safe to display and store on macOS, Linux, and Windows.
pub fn sanitize_filename(raw: &str) -> String {
    // Take only the basename after both POSIX and Windows separators.
    let base = raw.rsplit(['/', '\\']).next().unwrap_or("").trim();

    // Remove control characters and Windows-illegal characters.
    let mut cleaned = String::with_capacity(base.len());
    for ch in base.chars() {
        let is_control = ch.is_control() || ch == '\u{7f}';
        let is_illegal = matches!(ch, '<' | '>' | ':' | '"' | '|' | '?' | '*');
        if is_control || is_illegal {
            cleaned.push('_');
        } else {
            cleaned.push(ch);
        }
    }

    // Collapse consecutive whitespace and underscores for clean filenames.
    let mut collapsed = String::with_capacity(cleaned.len());
    let mut prev_space = false;
    let mut prev_underscore = false;
    for ch in cleaned.chars() {
        if ch.is_whitespace() {
            if !prev_space {
                collapsed.push(' ');
            }
            prev_space = true;
            prev_underscore = false;
        } else if ch == '_' {
            if !prev_underscore {
                collapsed.push('_');
            }
            prev_underscore = true;
            prev_space = false;
        } else {
            collapsed.push(ch);
            prev_space = false;
            prev_underscore = false;
        }
    }

    let trimmed = collapsed.trim_matches(|c: char| c == ' ' || c == '.' || c == '_');
    if trimmed.is_empty() {
        return "document".to_string();
    }

    // Split stem and extension cleanly while preserving useful extensions.
    let (raw_stem, raw_ext) = match trimmed.rsplit_once('.') {
        Some((stem, ext))
            if !stem.is_empty()
                && !ext.is_empty()
                && ext.chars().count() <= MAX_EXT_CHARS
                && ext.chars().all(|c| c.is_ascii_alphanumeric()) =>
        {
            (stem, Some(ext))
        }
        _ => (trimmed, None),
    };

    let stem_clean = raw_stem.trim_matches(|c: char| c == ' ' || c == '.' || c == '_');
    let mut stem: String = stem_clean.chars().take(MAX_STEM_CHARS).collect();
    if stem.is_empty() {
        stem = "document".to_string();
    }

    // Guard against Windows reserved device names (e.g. CON, NUL, COM1.txt).
    let upper = stem.to_ascii_uppercase();
    if WINDOWS_RESERVED_NAMES.contains(&upper.as_str()) {
        stem = format!("file_{}", stem);
    }

    match raw_ext {
        Some(ext) => format!("{}.{}", stem, ext),
        None => stem,
    }
}

/// Classifies a file into (safe_mime_type, category, is_previewable).
///
/// Security: SVG, HTML, XML, and scripts are NEVER marked previewable inline
/// to prevent stored XSS on the cashier dashboard origin.
pub fn classify_file(filename: &str, declared_mime: Option<&str>) -> (String, String, bool) {
    let ext = filename
        .rsplit_once('.')
        .map(|(_, e)| e.to_ascii_lowercase())
        .unwrap_or_default();

    let (mime, category, previewable) = match ext.as_str() {
        "jpg" | "jpeg" => ("image/jpeg", "image", true),
        "png" => ("image/png", "image", true),
        "gif" => ("image/gif", "image", true),
        "webp" => ("image/webp", "image", true),
        "bmp" => ("image/bmp", "image", true),
        "heic" => ("image/heic", "image", false),
        "heif" => ("image/heif", "image", false),
        "svg" | "svgz" => ("application/octet-stream", "image", false),
        "pdf" => ("application/pdf", "pdf", true),
        "doc" => ("application/msword", "word", false),
        "docx" => (
            "application/vnd.openxmlformats-officedocument.wordprocessingml.document",
            "word",
            false,
        ),
        "odt" => ("application/vnd.oasis.opendocument.text", "word", false),
        "rtf" => ("application/rtf", "word", false),
        "xls" => ("application/vnd.ms-excel", "excel", false),
        "xlsx" => (
            "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet",
            "excel",
            false,
        ),
        "ods" => (
            "application/vnd.oasis.opendocument.spreadsheet",
            "excel",
            false,
        ),
        "csv" => ("text/csv", "excel", false),
        "ppt" => ("application/vnd.ms-powerpoint", "powerpoint", false),
        "pptx" => (
            "application/vnd.openxmlformats-officedocument.presentationml.presentation",
            "powerpoint",
            false,
        ),
        "odp" => (
            "application/vnd.oasis.opendocument.presentation",
            "powerpoint",
            false,
        ),
        "txt" | "md" => ("text/plain; charset=utf-8", "document", true),
        "html" | "htm" | "xhtml" | "xml" | "js" | "mjs" => {
            ("application/octet-stream", "other", false)
        }
        _ => {
            if let Some(m) = declared_mime {
                let lower = m
                    .split(';')
                    .next()
                    .unwrap_or("")
                    .trim()
                    .to_ascii_lowercase();
                match lower.as_str() {
                    "image/jpeg" | "image/png" | "image/gif" | "image/webp" | "image/bmp" => {
                        return (lower, "image".to_string(), true);
                    }
                    "application/pdf" => {
                        return ("application/pdf".to_string(), "pdf".to_string(), true);
                    }
                    _ => {}
                }
            }
            ("application/octet-stream", "other", false)
        }
    };

    (mime.to_string(), category.to_string(), previewable)
}

/// Checks whether a MIME type is safe to serve inline for browser preview.
pub fn is_safe_inline_mime(mime_type: &str) -> bool {
    let base = mime_type
        .split(';')
        .next()
        .unwrap_or("")
        .trim()
        .to_ascii_lowercase();
    matches!(
        base.as_str(),
        "image/jpeg"
            | "image/png"
            | "image/gif"
            | "image/webp"
            | "image/bmp"
            | "application/pdf"
            | "text/plain"
    )
}

/// Builds a safe Content-Disposition header value.
pub fn build_content_disposition(disposition: &str, filename: &str) -> String {
    let safe_ascii: String = filename
        .chars()
        .map(|c| {
            if c.is_ascii_graphic() || c == ' ' {
                if c == '"' || c == '\\' {
                    '_'
                } else {
                    c
                }
            } else {
                '_'
            }
        })
        .collect();
    let trimmed = safe_ascii.trim();
    let fallback = if trimmed.is_empty() {
        "document"
    } else {
        trimmed
    };
    format!("{}; filename=\"{}\"", disposition, fallback)
}

/// Detects the machine's primary LAN IPv4 address without sending any network traffic.
/// Works 100% offline using the local routing table, falling back to `if_addrs`.
pub fn detect_local_ipv4() -> Option<String> {
    if let Ok(socket) = UdpSocket::bind("0.0.0.0:0") {
        for target in [
            "192.168.88.1:80",
            "10.255.255.255:80",
            "192.168.1.1:80",
            "8.8.8.8:80",
        ] {
            if socket.connect(target).is_ok() {
                if let Ok(local_addr) = socket.local_addr() {
                    let ip = local_addr.ip();
                    if ip.is_ipv4() && !ip.is_loopback() && !ip.is_unspecified() {
                        return Some(ip.to_string());
                    }
                }
            }
        }
    }

    if let Ok(ifaces) = if_addrs::get_if_addrs() {
        for iface in ifaces {
            if iface.is_loopback() {
                continue;
            }
            if let if_addrs::IfAddr::V4(v4) = iface.addr {
                let mask = u32::from(v4.netmask);
                if mask != u32::MAX && !v4.ip.is_link_local() && !v4.ip.is_unspecified() {
                    return Some(v4.ip.to_string());
                }
            }
        }
    }

    None
}

#[derive(Debug, Clone)]
pub struct StorageManager {
    base_dir: PathBuf,
}

impl StorageManager {
    pub fn new(base_dir: impl Into<PathBuf>) -> Result<Self, AppError> {
        let base_dir = base_dir.into();
        std::fs::create_dir_all(&base_dir).map_err(|e| {
            tracing::error!(error = %e, path = %base_dir.display(), "Failed to create storage directory");
            AppError::internal(format!("Failed to initialize storage directory: {}", e))
        })?;
        let canonical = std::fs::canonicalize(&base_dir).unwrap_or(base_dir);
        Ok(Self {
            base_dir: canonical,
        })
    }

    pub fn base_dir(&self) -> &Path {
        &self.base_dir
    }

    pub fn temp_upload_dir(&self, upload_id: Uuid) -> PathBuf {
        self.base_dir.join(".tmp").join(upload_id.to_string())
    }

    /// Builds a clean relative session directory: `<YYYY-MM-DD>/Q04_<short_uuid>`.
    pub fn build_session_rel_dir(date_str: &str, queue_code: &str, job_id: Uuid) -> PathBuf {
        let code_clean: String = queue_code
            .chars()
            .filter(|c| c.is_ascii_alphanumeric())
            .collect();
        let short_id = &job_id.simple().to_string()[..8];
        let folder_name = format!("Q{}_{}", code_clean, short_id);
        PathBuf::from(date_str).join(folder_name)
    }

    /// Resolves a stored relative path safely inside `self.base_dir`, rejecting traversal attempts.
    pub fn resolve_safe_path(&self, rel_path: &str) -> Result<PathBuf, AppError> {
        let rel = Path::new(rel_path);
        if rel.is_absolute() {
            return Err(AppError::bad_request(
                "Absolute file paths are not allowed",
                CODE_STORAGE_ERROR,
            ));
        }

        let mut normalized = PathBuf::new();
        for comp in rel.components() {
            match comp {
                Component::Normal(part) => normalized.push(part),
                Component::CurDir => {}
                Component::ParentDir | Component::RootDir | Component::Prefix(_) => {
                    return Err(AppError::bad_request(
                        "Invalid file path traversal attempt",
                        CODE_STORAGE_ERROR,
                    ));
                }
            }
        }

        if normalized.as_os_str().is_empty() {
            return Err(AppError::bad_request(
                "Empty file path is not allowed",
                CODE_STORAGE_ERROR,
            ));
        }

        let joined = self.base_dir.join(&normalized);
        // If the path exists, canonicalize to also guard against symlinks escaping base_dir.
        if joined.exists() {
            let canonical = std::fs::canonicalize(&joined).map_err(|e| {
                AppError::bad_request(
                    format!("Failed to resolve file path: {}", e),
                    CODE_STORAGE_ERROR,
                )
            })?;
            if !canonical.starts_with(&self.base_dir) {
                return Err(AppError::bad_request(
                    "Resolved path escapes storage directory",
                    CODE_STORAGE_ERROR,
                ));
            }
            return Ok(canonical);
        }

        if !joined.starts_with(&self.base_dir) {
            return Err(AppError::bad_request(
                "Resolved path escapes storage directory",
                CODE_STORAGE_ERROR,
            ));
        }

        Ok(joined)
    }

    /// Deletes the given relative files and prunes empty parent session/date directories.
    pub async fn delete_relative_files(&self, rel_paths: &[String]) {
        for rel in rel_paths {
            let full_path = match self.resolve_safe_path(rel) {
                Ok(p) => p,
                Err(e) => {
                    tracing::warn!(error = %e, rel_path = %rel, "Skipping invalid relative path during cleanup");
                    continue;
                }
            };

            if full_path.is_file() {
                if let Err(e) = tokio::fs::remove_file(&full_path).await {
                    tracing::warn!(error = %e, path = %full_path.display(), "Failed to remove uploaded file");
                }
            }

            // Prune up to 2 empty parent directories (session dir, then date dir) without touching base_dir.
            let mut current = full_path.parent().map(Path::to_path_buf);
            for _ in 0..2 {
                if let Some(dir) = current {
                    if dir == self.base_dir || !dir.starts_with(&self.base_dir) {
                        break;
                    }
                    match tokio::fs::remove_dir(&dir).await {
                        Ok(()) => {
                            current = dir.parent().map(Path::to_path_buf);
                        }
                        Err(_) => break,
                    }
                } else {
                    break;
                }
            }
        }
    }

    /// Opens a file or folder inside the storage directory using the host OS file manager.
    pub async fn open_path_in_explorer(
        &self,
        target: &Path,
        reveal_file: bool,
    ) -> Result<(), AppError> {
        let canonical_target = std::fs::canonicalize(target).map_err(|e| {
            AppError::bad_request(
                format!("Target path does not exist: {}", e),
                CODE_EXPLORER_OPEN_FAILED,
            )
        })?;

        if !canonical_target.starts_with(&self.base_dir) {
            return Err(AppError::bad_request(
                "Target path is outside storage directory",
                CODE_EXPLORER_OPEN_FAILED,
            ));
        }

        #[cfg(target_os = "macos")]
        let mut cmd = {
            let mut c = tokio::process::Command::new("open");
            if reveal_file {
                c.arg("-R").arg(&canonical_target);
            } else {
                c.arg(&canonical_target);
            }
            c
        };

        #[cfg(target_os = "windows")]
        let mut cmd = {
            let mut c = tokio::process::Command::new("explorer");
            if reveal_file {
                c.arg(format!("/select,{}", canonical_target.display()));
            } else {
                c.arg(&canonical_target);
            }
            c
        };

        #[cfg(all(unix, not(target_os = "macos")))]
        let mut cmd = {
            let mut c = tokio::process::Command::new("xdg-open");
            let open_dir = if reveal_file {
                canonical_target.parent().unwrap_or(&canonical_target)
            } else {
                &canonical_target
            };
            c.arg(open_dir);
            c
        };

        cmd.spawn().map_err(|e| {
            tracing::error!(error = %e, path = %canonical_target.display(), "Failed to launch OS file explorer");
            AppError::internal(format!("Failed to open file explorer: {}", e))
        })?;

        Ok(())
    }
}

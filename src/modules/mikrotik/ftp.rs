use std::time::Duration;
use tokio::{
    io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader},
    net::TcpStream,
    time::timeout,
};

use crate::{constants::codes::CODE_MIKROTIK_FTP_ERROR, pkg::errors::AppError};

const FTP_TIMEOUT: Duration = Duration::from_secs(8);

/// Parses an RFC 959 `227 Entering Passive Mode (h1,h2,h3,h4,p1,p2)` response.
pub fn parse_pasv_addr(resp: &str, fallback_host: &str) -> Option<(String, u16)> {
    let start = resp.find('(')?;
    let end = resp[start + 1..].find(')')?;
    let inside = &resp[start + 1..start + 1 + end];
    let nums: Vec<u16> = inside
        .split(',')
        .filter_map(|s| s.trim().parse::<u16>().ok())
        .collect();
    if nums.len() != 6 {
        return None;
    }
    let ip = format!("{}.{}.{}.{}", nums[0], nums[1], nums[2], nums[3]);
    let host = if ip == "0.0.0.0" {
        fallback_host.to_string()
    } else {
        ip
    };
    let port = (nums[4] << 8) | nums[5];
    Some((host, port))
}

/// Minimal async passive FTP client used exclusively to back up and update `hotspot/login.html`.
pub struct FtpClient {
    reader: BufReader<tokio::net::tcp::OwnedReadHalf>,
    writer: tokio::net::tcp::OwnedWriteHalf,
    host: String,
}

impl FtpClient {
    pub async fn connect_and_login(
        host: &str,
        port: u16,
        username: &str,
        password: &str,
    ) -> Result<Self, AppError> {
        let addr = format!("{}:{}", host.trim(), port);
        let stream = timeout(FTP_TIMEOUT, TcpStream::connect(&addr))
            .await
            .map_err(|_| {
                AppError::bad_request(
                    format!("Timed out connecting to MikroTik FTP at {}", addr),
                    CODE_MIKROTIK_FTP_ERROR,
                )
            })?
            .map_err(|e| {
                AppError::bad_request(
                    format!("Failed to connect to MikroTik FTP at {}: {}", addr, e),
                    CODE_MIKROTIK_FTP_ERROR,
                )
            })?;

        let (read_half, write_half) = stream.into_split();
        let mut client = Self {
            reader: BufReader::new(read_half),
            writer: write_half,
            host: host.trim().to_string(),
        };

        let (code, msg) = client.read_response().await?;
        if code >= 400 {
            return Err(AppError::bad_request(
                format!("FTP greeting rejected ({}): {}", code, msg),
                CODE_MIKROTIK_FTP_ERROR,
            ));
        }

        let (user_code, user_msg) = client.send_cmd(&format!("USER {}", username)).await?;
        if user_code == 331 {
            let (pass_code, pass_msg) = client.send_cmd(&format!("PASS {}", password)).await?;
            if pass_code >= 400 {
                return Err(AppError::bad_request(
                    format!("FTP login failed ({}): {}", pass_code, pass_msg),
                    CODE_MIKROTIK_FTP_ERROR,
                ));
            }
        } else if user_code >= 400 {
            return Err(AppError::bad_request(
                format!("FTP username rejected ({}): {}", user_code, user_msg),
                CODE_MIKROTIK_FTP_ERROR,
            ));
        }

        let _ = client.send_cmd("TYPE I").await?;
        Ok(client)
    }

    pub async fn download_file(&mut self, remote_path: &str) -> Result<Option<Vec<u8>>, AppError> {
        let mut data_stream = self.open_pasv().await?;
        let (code, msg) = self.send_cmd(&format!("RETR {}", remote_path)).await?;
        if code == 550 {
            return Ok(None);
        }
        if code >= 400 {
            return Err(AppError::bad_request(
                format!("FTP RETR failed ({}): {}", code, msg),
                CODE_MIKROTIK_FTP_ERROR,
            ));
        }

        let mut buf = Vec::new();
        timeout(FTP_TIMEOUT, data_stream.read_to_end(&mut buf))
            .await
            .map_err(|_| {
                AppError::bad_request(
                    "Timed out downloading file from MikroTik FTP",
                    CODE_MIKROTIK_FTP_ERROR,
                )
            })?
            .map_err(|e| {
                AppError::bad_request(
                    format!("Error reading FTP data stream: {}", e),
                    CODE_MIKROTIK_FTP_ERROR,
                )
            })?;
        drop(data_stream);

        let _ = self.read_response().await?;
        Ok(Some(buf))
    }

    pub async fn upload_file(&mut self, remote_path: &str, data: &[u8]) -> Result<(), AppError> {
        let mut data_stream = self.open_pasv().await?;
        let (code, msg) = self.send_cmd(&format!("STOR {}", remote_path)).await?;
        if code >= 400 {
            return Err(AppError::bad_request(
                format!("FTP STOR failed ({}): {}", code, msg),
                CODE_MIKROTIK_FTP_ERROR,
            ));
        }

        timeout(FTP_TIMEOUT, data_stream.write_all(data))
            .await
            .map_err(|_| {
                AppError::bad_request(
                    "Timed out uploading file to MikroTik FTP",
                    CODE_MIKROTIK_FTP_ERROR,
                )
            })?
            .map_err(|e| {
                AppError::bad_request(
                    format!("Error writing FTP data stream: {}", e),
                    CODE_MIKROTIK_FTP_ERROR,
                )
            })?;
        let _ = data_stream.shutdown().await;
        drop(data_stream);

        let (done_code, done_msg) = self.read_response().await?;
        if done_code >= 400 {
            return Err(AppError::bad_request(
                format!(
                    "FTP upload did not finish cleanly ({}): {}",
                    done_code, done_msg
                ),
                CODE_MIKROTIK_FTP_ERROR,
            ));
        }
        Ok(())
    }

    pub async fn ensure_dir(&mut self, dir: &str) -> Result<(), AppError> {
        let mut current = String::new();
        for segment in dir.trim_matches('/').split('/').filter(|s| !s.is_empty()) {
            if !current.is_empty() {
                current.push('/');
            }
            current.push_str(segment);
            let (code, msg) = self.send_cmd(&format!("MKD {}", current)).await?;
            if code >= 400 && code != 550 {
                return Err(AppError::bad_request(
                    format!("FTP MKD '{}' failed ({}): {}", current, code, msg),
                    CODE_MIKROTIK_FTP_ERROR,
                ));
            }
        }
        Ok(())
    }

    pub async fn delete_file(&mut self, remote_path: &str) -> Result<(), AppError> {
        let (code, msg) = self.send_cmd(&format!("DELE {}", remote_path)).await?;
        if code >= 400 && code != 550 {
            return Err(AppError::bad_request(
                format!("FTP DELE '{}' failed ({}): {}", remote_path, code, msg),
                CODE_MIKROTIK_FTP_ERROR,
            ));
        }
        Ok(())
    }

    pub async fn remove_dir(&mut self, dir: &str) -> Result<(), AppError> {
        let (code, msg) = self
            .send_cmd(&format!("RMD {}", dir.trim_matches('/')))
            .await?;
        if code >= 400 && code != 550 {
            return Err(AppError::bad_request(
                format!("FTP RMD '{}' failed ({}): {}", dir, code, msg),
                CODE_MIKROTIK_FTP_ERROR,
            ));
        }
        Ok(())
    }

    pub async fn quit(mut self) {
        let _ = self.writer.write_all(b"QUIT\r\n").await;
        let _ = self.writer.flush().await;
    }

    async fn open_pasv(&mut self) -> Result<TcpStream, AppError> {
        let (code, msg) = self.send_cmd("PASV").await?;
        if code >= 400 {
            return Err(AppError::bad_request(
                format!("FTP PASV failed ({}): {}", code, msg),
                CODE_MIKROTIK_FTP_ERROR,
            ));
        }
        let (host, port) = parse_pasv_addr(&msg, &self.host).ok_or_else(|| {
            AppError::bad_request(
                format!("Unable to parse FTP PASV response: {}", msg),
                CODE_MIKROTIK_FTP_ERROR,
            )
        })?;
        timeout(FTP_TIMEOUT, TcpStream::connect((host.as_str(), port)))
            .await
            .map_err(|_| {
                AppError::bad_request(
                    "Timed out opening FTP passive data channel",
                    CODE_MIKROTIK_FTP_ERROR,
                )
            })?
            .map_err(|e| {
                AppError::bad_request(
                    format!("Failed opening FTP passive data channel: {}", e),
                    CODE_MIKROTIK_FTP_ERROR,
                )
            })
    }

    async fn send_cmd(&mut self, cmd: &str) -> Result<(u16, String), AppError> {
        timeout(
            FTP_TIMEOUT,
            self.writer.write_all(format!("{}\r\n", cmd).as_bytes()),
        )
        .await
        .map_err(|_| {
            AppError::bad_request("Timed out sending FTP command", CODE_MIKROTIK_FTP_ERROR)
        })?
        .map_err(|e| {
            AppError::bad_request(
                format!("Failed writing FTP command: {}", e),
                CODE_MIKROTIK_FTP_ERROR,
            )
        })?;
        let _ = self.writer.flush().await;
        self.read_response().await
    }

    async fn read_response(&mut self) -> Result<(u16, String), AppError> {
        let mut last_line = String::new();
        let mut code_str: Option<String> = None;

        loop {
            last_line.clear();
            let n = timeout(FTP_TIMEOUT, self.reader.read_line(&mut last_line))
                .await
                .map_err(|_| {
                    AppError::bad_request("Timed out reading FTP response", CODE_MIKROTIK_FTP_ERROR)
                })?
                .map_err(|e| {
                    AppError::bad_request(
                        format!("Failed reading FTP response: {}", e),
                        CODE_MIKROTIK_FTP_ERROR,
                    )
                })?;

            if n == 0 {
                return Err(AppError::bad_request(
                    "FTP connection closed unexpectedly",
                    CODE_MIKROTIK_FTP_ERROR,
                ));
            }

            let trimmed = last_line.trim().to_string();
            if trimmed.len() >= 3 && trimmed.as_bytes()[..3].iter().all(|b| b.is_ascii_digit()) {
                let prefix = &trimmed[..3];
                let fourth = trimmed.as_bytes().get(3).copied();
                if fourth == Some(b'-') {
                    code_str = Some(prefix.to_string());
                    continue;
                }
                if code_str.is_none() || code_str.as_deref() == Some(prefix) {
                    let code = prefix.parse::<u16>().unwrap_or(500);
                    return Ok((code, trimmed));
                }
            }
        }
    }
}

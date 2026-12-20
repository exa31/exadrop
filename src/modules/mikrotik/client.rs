use std::{collections::HashMap, time::Duration};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::TcpStream,
    time::timeout,
};

use crate::{
    constants::codes::{
        CODE_MIKROTIK_API_ERROR, CODE_MIKROTIK_AUTH_FAILED, CODE_MIKROTIK_CONNECT_FAILED,
    },
    pkg::errors::AppError,
};

const IO_TIMEOUT: Duration = Duration::from_secs(6);

/// Encodes a RouterOS API word length according to the official MikroTik binary protocol.
pub fn encode_word_len(len: usize) -> Vec<u8> {
    if len < 0x80 {
        vec![len as u8]
    } else if len < 0x4000 {
        let v = (len as u16) | 0x8000;
        vec![(v >> 8) as u8, (v & 0xff) as u8]
    } else if len < 0x20_0000 {
        let v = (len as u32) | 0x00c0_0000;
        vec![
            ((v >> 16) & 0xff) as u8,
            ((v >> 8) & 0xff) as u8,
            (v & 0xff) as u8,
        ]
    } else {
        let v = (len as u32) | 0xe000_0000;
        vec![
            ((v >> 24) & 0xff) as u8,
            ((v >> 16) & 0xff) as u8,
            ((v >> 8) & 0xff) as u8,
            (v & 0xff) as u8,
        ]
    }
}

/// Decodes a RouterOS API word length from an async stream.
pub async fn read_word_len<R: AsyncReadExt + Unpin>(reader: &mut R) -> std::io::Result<usize> {
    let first = reader.read_u8().await?;
    if (first & 0x80) == 0 {
        Ok(first as usize)
    } else if (first & 0xc0) == 0x80 {
        let second = reader.read_u8().await?;
        Ok((((first & !0xc0) as usize) << 8) + second as usize)
    } else if (first & 0xe0) == 0xc0 {
        let mut buf = [0u8; 2];
        reader.read_exact(&mut buf).await?;
        Ok((((first & !0xe0) as usize) << 16) + ((buf[0] as usize) << 8) + buf[1] as usize)
    } else if (first & 0xf0) == 0xe0 {
        let mut buf = [0u8; 3];
        reader.read_exact(&mut buf).await?;
        Ok((((first & !0xf0) as usize) << 24)
            + ((buf[0] as usize) << 16)
            + ((buf[1] as usize) << 8)
            + buf[2] as usize)
    } else {
        let mut buf = [0u8; 4];
        reader.read_exact(&mut buf).await?;
        Ok(u32::from_be_bytes(buf) as usize)
    }
}

/// Minimal async RouterOS v6/v7 binary API client (pure Rust, zero external crates).
pub struct RouterOsClient {
    stream: TcpStream,
}

impl RouterOsClient {
    pub async fn connect(host: &str, port: u16) -> Result<Self, AppError> {
        let addr = format!("{}:{}", host.trim(), port);
        let stream = timeout(IO_TIMEOUT, TcpStream::connect(&addr))
            .await
            .map_err(|_| {
                AppError::bad_request(
                    format!("Timed out connecting to MikroTik API at {}", addr),
                    CODE_MIKROTIK_CONNECT_FAILED,
                )
            })?
            .map_err(|e| {
                AppError::bad_request(
                    format!("Failed to connect to MikroTik API at {}: {}", addr, e),
                    CODE_MIKROTIK_CONNECT_FAILED,
                )
            })?;

        Ok(Self { stream })
    }

    pub async fn login(&mut self, username: &str, password: &str) -> Result<(), AppError> {
        let words = vec![
            "/login".to_string(),
            format!("=name={}", username),
            format!("=password={}", password),
        ];
        match self.command(&words).await {
            Ok(_) => Ok(()),
            Err(AppError::BadRequest(msg, _)) => Err(AppError::unauthorized(
                format!("MikroTik login failed: {}", msg),
                CODE_MIKROTIK_AUTH_FAILED,
            )),
            Err(err) => Err(err),
        }
    }

    pub async fn command(
        &mut self,
        words: &[String],
    ) -> Result<Vec<HashMap<String, String>>, AppError> {
        timeout(IO_TIMEOUT, self.write_sentence(words))
            .await
            .map_err(|_| {
                AppError::bad_request(
                    "Timed out sending command to MikroTik",
                    CODE_MIKROTIK_API_ERROR,
                )
            })?
            .map_err(|e| {
                AppError::bad_request(
                    format!("Failed writing to MikroTik API: {}", e),
                    CODE_MIKROTIK_API_ERROR,
                )
            })?;

        let mut rows = Vec::new();
        let mut trap_message: Option<String> = None;

        loop {
            let sentence = timeout(IO_TIMEOUT, self.read_sentence())
                .await
                .map_err(|_| {
                    AppError::bad_request(
                        "Timed out reading response from MikroTik",
                        CODE_MIKROTIK_API_ERROR,
                    )
                })?
                .map_err(|e| {
                    AppError::bad_request(
                        format!("Failed reading from MikroTik API: {}", e),
                        CODE_MIKROTIK_API_ERROR,
                    )
                })?;

            if sentence.is_empty() {
                continue;
            }

            let tag = sentence[0].as_str();
            let mut item = HashMap::new();
            for word in &sentence[1..] {
                if let Some(rest) = word.strip_prefix('=') {
                    if let Some((k, v)) = rest.split_once('=') {
                        item.insert(k.to_string(), v.to_string());
                    }
                }
            }

            match tag {
                "!re" => rows.push(item),
                "!trap" | "!fatal" => {
                    trap_message = item
                        .get("message")
                        .cloned()
                        .or_else(|| Some("RouterOS returned an error".to_string()));
                    if tag == "!fatal" {
                        return Err(AppError::bad_request(
                            trap_message.unwrap_or_default(),
                            CODE_MIKROTIK_API_ERROR,
                        ));
                    }
                }
                "!done" => {
                    if let Some(msg) = trap_message {
                        return Err(AppError::bad_request(msg, CODE_MIKROTIK_API_ERROR));
                    }
                    return Ok(rows);
                }
                _ => {}
            }
        }
    }

    async fn write_sentence(&mut self, words: &[String]) -> std::io::Result<()> {
        for word in words {
            let bytes = word.as_bytes();
            self.stream.write_all(&encode_word_len(bytes.len())).await?;
            self.stream.write_all(bytes).await?;
        }
        self.stream.write_all(&[0u8]).await?;
        self.stream.flush().await
    }

    async fn read_sentence(&mut self) -> std::io::Result<Vec<String>> {
        let mut words = Vec::new();
        loop {
            let len = read_word_len(&mut self.stream).await?;
            if len == 0 {
                return Ok(words);
            }
            let mut buf = vec![0u8; len];
            self.stream.read_exact(&mut buf).await?;
            words.push(String::from_utf8_lossy(&buf).into_owned());
        }
    }
}

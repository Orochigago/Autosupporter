use std::net::{IpAddr, SocketAddr};
use std::sync::Arc;
use std::time::Duration;

use async_trait::async_trait;
use futures_util::{SinkExt, StreamExt};
use serde::{Deserialize, Serialize};
use thiserror::Error;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpStream, UdpSocket};
use tokio::sync::{watch, Mutex};
use tokio::time::timeout;
use tokio_tungstenite::tungstenite::Message;

pub const SDCP_DISCOVERY_PORT: u16 = 3000;
pub const SDCP_DISCOVERY_PAYLOAD: &[u8] = b"M99999";
pub const SDCP_WS_PORT: u16 = 3030;
pub const SDCP_WS_PATH: &str = "/websocket";
pub const SDCP_HTTP_PORT: u16 = 80;
pub const SDCP_HTTP_UPLOAD_PATH: &str = "/uploadFile/upload"; // TODO(hw): confirm on resin firmware
pub const SDCP_CAMERA_PORT: u16 = 3031; // TODO(hw): confirm MJPEG path per resin firmware
pub const WIFI_TYPICAL_LIMIT_MB_S: f64 = 8.0;
pub const LARGE_FILE_WARNING_BYTES: u64 = 200 * 1024 * 1024;

/// Documented SDCP v3.0 command IDs from the architecture spec.
/// TODO(hw): verify exact command-to-action mapping against Saturn 4 Ultra / Mars 5 Ultra resin firmware.
pub mod sdcp_commands {
    pub const CMD_STATUS_OR_INFO: u16 = 0; // TODO(hw): confirm exact resin firmware ID
    pub const CMD_START_OR_CONTROL: u16 = 1; // TODO(hw): confirm exact resin firmware ID
    pub const CMD_PRINT_CONTROL_ALT: u16 = 258; // TODO(hw): confirm exact resin firmware ID
    pub const CMD_PAUSE_OR_RESUME: u16 = 320; // TODO(hw): confirm exact resin firmware ID
    pub const CMD_STOP_PRIORITY: u16 = 321; // TODO(hw): confirm exact resin firmware ID
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct DiscoveredPrinter {
    pub ip: String,
    pub model: Option<String>,
    pub protocol: String,
    pub source: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct PrinterStatus {
    pub state: String,
    pub vat_temp_c: Option<f64>,
    pub vat_preheating: bool,
    pub vat_preheat_ready: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct UploadEstimate {
    pub file_size_bytes: u64,
    pub file_size_mb: f64,
    pub estimated_seconds: f64,
    pub throughput_limit_mb_s: f64,
    pub large_file_warning: bool,
    pub warning_message: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct UploadResult {
    pub endpoint: String,
    pub bytes_sent: u64,
    pub estimate: UploadEstimate,
}

#[derive(Debug, Error)]
pub enum NetworkError {
    #[error("no printer IP available (UDP discovery returned nothing and no static_ip provided)")]
    NoTargetIp,
    #[error("discovery error: {0}")]
    Discovery(String),
    #[error("websocket error: {0}")]
    WebSocket(String),
    #[error("http upload error: {0}")]
    Upload(String),
    #[error("printer not ready: {0}")]
    PrinterNotReady(String),
    #[error("command cancelled by priority Stop")]
    PreemptedByStop,
}

#[async_trait]
pub trait NetworkPrinterClient: Send + Sync {
    async fn discover(&self, timeout_ms: u64) -> Result<Vec<DiscoveredPrinter>, NetworkError>;
    async fn get_status(&self) -> Result<PrinterStatus, NetworkError>;
    async fn upload_file(
        &self,
        filename: &str,
        bytes: &[u8],
        on_progress: Option<Box<dyn Fn(u64, u64) + Send + Sync>>,
    ) -> Result<UploadResult, NetworkError>;
    async fn start_print(&self, filename: &str) -> Result<(), NetworkError>;
    async fn pause(&self) -> Result<(), NetworkError>;
    async fn resume(&self) -> Result<(), NetworkError>;
    async fn stop(&self) -> Result<(), NetworkError>;
    async fn close(&self) -> Result<(), NetworkError>;
}

#[async_trait]
pub trait DiscoveryTransport: Send + Sync {
    async fn broadcast_m99999(&self, timeout_ms: u64) -> Result<Vec<DiscoveredPrinter>, NetworkError>;
}

#[async_trait]
pub trait WsSession: Send + Sync {
    async fn send_command(&mut self, cmd_id: u16, payload_json: &str) -> Result<String, NetworkError>;
    async fn close(&mut self) -> Result<(), NetworkError>;
}

#[async_trait]
pub trait WsConnector: Send + Sync {
    async fn connect(&self, url: &str) -> Result<Box<dyn WsSession>, NetworkError>;
}

#[async_trait]
pub trait HttpUploader: Send + Sync {
    async fn post_upload(
        &self,
        ip: &str,
        port: u16,
        path: &str,
        filename: &str,
        bytes: &[u8],
        on_progress: Option<Box<dyn Fn(u64, u64) + Send + Sync>>,
    ) -> Result<(), NetworkError>;
}

pub fn estimate_upload(file_size_bytes: u64) -> UploadEstimate {
    let file_size_mb = file_size_bytes as f64 / (1024.0 * 1024.0);
    let estimated_seconds = file_size_mb / WIFI_TYPICAL_LIMIT_MB_S;
    let large_file_warning = file_size_bytes > LARGE_FILE_WARNING_BYTES;
    let warning_message = large_file_warning.then(|| {
        format!(
            "Large file ({file_size_mb:.1} MB): Wi-Fi module limit ~{WIFI_TYPICAL_LIMIT_MB_S:.0} MB/s (~{estimated_seconds:.0} s transfer)."
        )
    });
    UploadEstimate {
        file_size_bytes,
        file_size_mb: (file_size_mb * 100.0).round() / 100.0,
        estimated_seconds: (estimated_seconds * 10.0).round() / 10.0,
        throughput_limit_mb_s: WIFI_TYPICAL_LIMIT_MB_S,
        large_file_warning,
        warning_message,
    }
}

pub struct TokioUdpDiscovery;

#[async_trait]
impl DiscoveryTransport for TokioUdpDiscovery {
    async fn broadcast_m99999(&self, timeout_ms: u64) -> Result<Vec<DiscoveredPrinter>, NetworkError> {
        let sock = UdpSocket::bind("0.0.0.0:0")
            .await
            .map_err(|e| NetworkError::Discovery(e.to_string()))?;
        sock.set_broadcast(true)
            .map_err(|e| NetworkError::Discovery(e.to_string()))?;
        let target: SocketAddr = format!("255.255.255.255:{SDCP_DISCOVERY_PORT}")
            .parse()
            .map_err(|e: std::net::AddrParseError| NetworkError::Discovery(e.to_string()))?;
        sock.send_to(SDCP_DISCOVERY_PAYLOAD, target)
            .await
            .map_err(|e| NetworkError::Discovery(e.to_string()))?;

        let mut found = Vec::new();
        let mut buf = [0u8; 2048];
        let deadline = Duration::from_millis(timeout_ms.max(50));
        while let Ok(Ok((len, addr))) = timeout(deadline, sock.recv_from(&mut buf)).await {
            let raw = String::from_utf8_lossy(&buf[..len]);
            found.push(DiscoveredPrinter {
                ip: addr.ip().to_string(),
                model: serde_json::from_str::<serde_json::Value>(&raw)
                    .ok()
                    .and_then(|v| v.get("Data")?.get("Name")?.as_str().map(str::to_string)),
                protocol: "sdcp_v3".to_string(),
                source: "udp_3000".to_string(),
            });
        }
        Ok(found)
    }
}

struct TokioWsSession {
    stream: tokio_tungstenite::WebSocketStream<tokio_tungstenite::MaybeTlsStream<TcpStream>>,
}

#[async_trait]
impl WsSession for TokioWsSession {
    async fn send_command(&mut self, _cmd_id: u16, payload_json: &str) -> Result<String, NetworkError> {
        self.stream
            .send(Message::Text(payload_json.to_string().into()))
            .await
            .map_err(|e| NetworkError::WebSocket(e.to_string()))?;
        match timeout(Duration::from_secs(5), self.stream.next()).await {
            Ok(Some(Ok(msg))) => Ok(msg.to_string()),
            Ok(Some(Err(e))) => Err(NetworkError::WebSocket(e.to_string())),
            Ok(None) => Err(NetworkError::WebSocket("websocket closed by peer".to_string())),
            Err(_) => Err(NetworkError::WebSocket("websocket response timeout".to_string())),
        }
    }

    async fn close(&mut self) -> Result<(), NetworkError> {
        self.stream
            .close(None)
            .await
            .map_err(|e| NetworkError::WebSocket(e.to_string()))
    }
}

pub struct TokioWsConnector;

#[async_trait]
impl WsConnector for TokioWsConnector {
    async fn connect(&self, url: &str) -> Result<Box<dyn WsSession>, NetworkError> {
        let (stream, _) = tokio_tungstenite::connect_async(url)
            .await
            .map_err(|e| NetworkError::WebSocket(e.to_string()))?;
        Ok(Box::new(TokioWsSession { stream }))
    }
}

pub struct RawHttpUploader;

#[async_trait]
impl HttpUploader for RawHttpUploader {
    async fn post_upload(
        &self,
        ip: &str,
        port: u16,
        path: &str,
        filename: &str,
        bytes: &[u8],
        on_progress: Option<Box<dyn Fn(u64, u64) + Send + Sync>>,
    ) -> Result<(), NetworkError> {
        let mut stream = TcpStream::connect((ip, port))
            .await
            .map_err(|e| NetworkError::Upload(e.to_string()))?;
        let boundary = "----AutosupporterSDCPBoundary";
        let header_part = format!(
            "--{boundary}\r\nContent-Disposition: form-data; name=\"File\"; filename=\"{filename}\"\r\nContent-Type: application/octet-stream\r\n\r\n"
        );
        let footer_part = format!("\r\n--{boundary}--\r\n");
        let content_len = header_part.len() + bytes.len() + footer_part.len();
        let req_head = format!(
            "POST {path} HTTP/1.1\r\nHost: {ip}:{port}\r\nContent-Type: multipart/form-data; boundary={boundary}\r\nContent-Length: {content_len}\r\nConnection: close\r\n\r\n"
        );

        stream
            .write_all(req_head.as_bytes())
            .await
            .map_err(|e| NetworkError::Upload(e.to_string()))?;
        stream
            .write_all(header_part.as_bytes())
            .await
            .map_err(|e| NetworkError::Upload(e.to_string()))?;

        let total = bytes.len() as u64;
        let mut sent = 0u64;
        for chunk in bytes.chunks(64 * 1024) {
            stream
                .write_all(chunk)
                .await
                .map_err(|e| NetworkError::Upload(e.to_string()))?;
            sent += chunk.len() as u64;
            if let Some(cb) = &on_progress {
                cb(sent, total);
            }
        }
        stream
            .write_all(footer_part.as_bytes())
            .await
            .map_err(|e| NetworkError::Upload(e.to_string()))?;

        let mut resp = [0u8; 512];
        let n = stream
            .read(&mut resp)
            .await
            .map_err(|e| NetworkError::Upload(e.to_string()))?;
        let head = String::from_utf8_lossy(&resp[..n]);
        if !head.starts_with("HTTP/1.1 200") && !head.starts_with("HTTP/1.0 200") {
            return Err(NetworkError::Upload(format!(
                "unexpected HTTP response: {}",
                head.lines().next().unwrap_or("<empty>")
            )));
        }
        Ok(())
    }
}

pub struct SdcpV3Client {
    static_ip: Option<String>,
    discovery: Arc<dyn DiscoveryTransport>,
    ws_connector: Arc<dyn WsConnector>,
    http_uploader: Arc<dyn HttpUploader>,
    /// Serializes normal queued commands; priority Stop bypasses this via `stop_tx`.
    command_lock: Arc<Mutex<()>>,
    stop_tx: watch::Sender<u64>,
    active_session: Arc<Mutex<Option<Box<dyn WsSession>>>>,
}

impl SdcpV3Client {
    pub fn new(static_ip: Option<String>) -> Self {
        Self::with_transports(
            static_ip,
            Arc::new(TokioUdpDiscovery),
            Arc::new(TokioWsConnector),
            Arc::new(RawHttpUploader),
        )
    }

    pub fn with_transports(
        static_ip: Option<String>,
        discovery: Arc<dyn DiscoveryTransport>,
        ws_connector: Arc<dyn WsConnector>,
        http_uploader: Arc<dyn HttpUploader>,
    ) -> Self {
        let (stop_tx, _) = watch::channel(0u64);
        Self {
            static_ip: static_ip.filter(|s| !s.trim().is_empty()),
            discovery,
            ws_connector,
            http_uploader,
            command_lock: Arc::new(Mutex::new(())),
            stop_tx,
            active_session: Arc::new(Mutex::new(None)),
        }
    }

    pub fn ws_url(ip: &str) -> String {
        format!("ws://{ip}:{SDCP_WS_PORT}{SDCP_WS_PATH}")
    }

    pub fn upload_url(ip: &str) -> String {
        format!("http://{ip}:{SDCP_HTTP_PORT}{SDCP_HTTP_UPLOAD_PATH}")
    }

    pub fn camera_url(ip: &str) -> String {
        format!("http://{ip}:{SDCP_CAMERA_PORT}")
    }

    async fn resolve_ip(&self) -> Result<String, NetworkError> {
        if let Some(ip) = &self.static_ip {
            ip.parse::<IpAddr>()
                .map_err(|e| NetworkError::Discovery(format!("invalid static_ip '{ip}': {e}")))?;
            return Ok(ip.clone());
        }
        let discovered = self.discovery.broadcast_m99999(600).await?;
        discovered
            .into_iter()
            .next()
            .map(|d| d.ip)
            .ok_or(NetworkError::NoTargetIp)
    }

    /// Runs a single WebSocket command and guarantees immediate session close even on error.
    async fn run_ws_scoped(&self, cmd_id: u16, payload_json: &str) -> Result<String, NetworkError> {
        let ip = self.resolve_ip().await?;
        let url = Self::ws_url(&ip);
        let mut session = self.ws_connector.connect(&url).await?;
        let res = session.send_command(cmd_id, payload_json).await;
        let close_res = session.close().await;
        match (res, close_res) {
            (Ok(reply), Ok(())) => Ok(reply),
            (Ok(_), Err(ce)) => Err(ce),
            (Err(e), _) => Err(e),
        }
    }

    async fn run_queued_command(&self, cmd_id: u16, payload_json: &str) -> Result<String, NetworkError> {
        let mut stop_rx = self.stop_tx.subscribe();
        let start_epoch = *stop_rx.borrow();
        let _guard = tokio::select! {
            g = self.command_lock.lock() => g,
            _ = stop_rx.changed() => {
                if *stop_rx.borrow() > start_epoch {
                    return Err(NetworkError::PreemptedByStop);
                }
                self.command_lock.lock().await
            }
        };
        if *stop_rx.borrow() > start_epoch {
            return Err(NetworkError::PreemptedByStop);
        }
        self.run_ws_scoped(cmd_id, payload_json).await
    }
}

#[async_trait]
impl NetworkPrinterClient for SdcpV3Client {
    async fn discover(&self, timeout_ms: u64) -> Result<Vec<DiscoveredPrinter>, NetworkError> {
        let mut list = self.discovery.broadcast_m99999(timeout_ms).await.unwrap_or_default();
        if list.is_empty() {
            if let Some(ip) = &self.static_ip {
                list.push(DiscoveredPrinter {
                    ip: ip.clone(),
                    model: None,
                    protocol: "sdcp_v3".to_string(),
                    source: "static_ip_fallback".to_string(),
                });
            }
        }
        Ok(list)
    }

    async fn get_status(&self) -> Result<PrinterStatus, NetworkError> {
        let payload = serde_json::json!({
            "Cmd": sdcp_commands::CMD_STATUS_OR_INFO,
            "Data": {}
        })
        .to_string();
        let raw = self.run_ws_scoped(sdcp_commands::CMD_STATUS_OR_INFO, &payload).await?;
        let parsed: serde_json::Value = serde_json::from_str(&raw).unwrap_or_default();
        Ok(PrinterStatus {
            state: parsed
                .get("state")
                .and_then(|v| v.as_str())
                .unwrap_or("unknown")
                .to_string(),
            vat_temp_c: parsed.get("vat_temp_c").and_then(|v| v.as_f64()),
            vat_preheating: parsed
                .get("vat_preheating")
                .and_then(|v| v.as_bool())
                .unwrap_or(false),
            vat_preheat_ready: parsed
                .get("vat_preheat_ready")
                .and_then(|v| v.as_bool())
                .unwrap_or(true),
        })
    }

    async fn upload_file(
        &self,
        filename: &str,
        bytes: &[u8],
        on_progress: Option<Box<dyn Fn(u64, u64) + Send + Sync>>,
    ) -> Result<UploadResult, NetworkError> {
        let ip = self.resolve_ip().await?;
        let estimate = estimate_upload(bytes.len() as u64);
        self.http_uploader
            .post_upload(
                &ip,
                SDCP_HTTP_PORT,
                SDCP_HTTP_UPLOAD_PATH,
                filename,
                bytes,
                on_progress,
            )
            .await?;
        Ok(UploadResult {
            endpoint: Self::upload_url(&ip),
            bytes_sent: bytes.len() as u64,
            estimate,
        })
    }

    async fn start_print(&self, filename: &str) -> Result<(), NetworkError> {
        let status = self.get_status().await?;
        if status.vat_preheating && !status.vat_preheat_ready {
            return Err(NetworkError::PrinterNotReady(
                "vat preheating in progress; wait until target temperature is reached".to_string(),
            ));
        }
        let payload = serde_json::json!({
            "Cmd": sdcp_commands::CMD_START_OR_CONTROL,
            "Data": { "Filename": filename }
        })
        .to_string();
        self.run_queued_command(sdcp_commands::CMD_START_OR_CONTROL, &payload)
            .await?;
        Ok(())
    }

    async fn pause(&self) -> Result<(), NetworkError> {
        let _status = self.get_status().await?;
        let payload = serde_json::json!({
            "Cmd": sdcp_commands::CMD_PAUSE_OR_RESUME,
            "Data": { "Action": "pause" }
        })
        .to_string();
        self.run_queued_command(sdcp_commands::CMD_PAUSE_OR_RESUME, &payload)
            .await?;
        Ok(())
    }

    async fn resume(&self) -> Result<(), NetworkError> {
        let _status = self.get_status().await?;
        let payload = serde_json::json!({
            "Cmd": sdcp_commands::CMD_PAUSE_OR_RESUME,
            "Data": { "Action": "resume" }
        })
        .to_string();
        self.run_queued_command(sdcp_commands::CMD_PAUSE_OR_RESUME, &payload)
            .await?;
        Ok(())
    }

    async fn stop(&self) -> Result<(), NetworkError> {
        // Priority Stop: signal queued commands to abort immediately and bypass `command_lock`.
        let next = *self.stop_tx.borrow() + 1;
        let _ = self.stop_tx.send(next);
        let payload = serde_json::json!({
            "Cmd": sdcp_commands::CMD_STOP_PRIORITY,
            "Data": { "Priority": true }
        })
        .to_string();
        self.run_ws_scoped(sdcp_commands::CMD_STOP_PRIORITY, &payload)
            .await?;
        Ok(())
    }

    async fn close(&self) -> Result<(), NetworkError> {
        let mut guard = self.active_session.lock().await;
        if let Some(mut sess) = guard.take() {
            sess.close().await?;
        }
        Ok(())
    }
}

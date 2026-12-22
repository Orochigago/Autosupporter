use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::Arc;

use async_trait::async_trait;
use autosupporter::net::sdcp_client::{
    estimate_upload, DiscoveredPrinter, DiscoveryTransport, HttpUploader, NetworkError,
    NetworkPrinterClient, SdcpV3Client, WsConnector, WsSession,
};
use tokio::sync::Mutex;

struct EmptyDiscovery;
#[async_trait]
impl DiscoveryTransport for EmptyDiscovery {
    async fn broadcast_m99999(&self, _timeout_ms: u64) -> Result<Vec<DiscoveredPrinter>, NetworkError> {
        Ok(vec![])
    }
}

struct MockWsSession {
    log: Arc<Mutex<Vec<u16>>>,
    closed: Arc<AtomicBool>,
    fail_on_send: bool,
    status_reply: String,
}

#[async_trait]
impl WsSession for MockWsSession {
    async fn send_command(&mut self, cmd_id: u16, _payload_json: &str) -> Result<String, NetworkError> {
        self.log.lock().await.push(cmd_id);
        if self.fail_on_send {
            return Err(NetworkError::WebSocket("simulated send failure".to_string()));
        }
        Ok(self.status_reply.clone())
    }

    async fn close(&mut self) -> Result<(), NetworkError> {
        self.closed.store(true, Ordering::SeqCst);
        Ok(())
    }
}

struct MockWsConnector {
    log: Arc<Mutex<Vec<u16>>>,
    closes: Arc<AtomicUsize>,
    fail_on_send: bool,
    status_reply: String,
}

#[async_trait]
impl WsConnector for MockWsConnector {
    async fn connect(&self, _url: &str) -> Result<Box<dyn WsSession>, NetworkError> {
        let closed = Arc::new(AtomicBool::new(false));
        let closes = self.closes.clone();
        // Track close via wrapper or shared flag; increment on close in MockWsSession
        struct TrackedSession {
            inner: MockWsSession,
            closes: Arc<AtomicUsize>,
        }
        #[async_trait]
        impl WsSession for TrackedSession {
            async fn send_command(&mut self, cmd_id: u16, payload_json: &str) -> Result<String, NetworkError> {
                self.inner.send_command(cmd_id, payload_json).await
            }
            async fn close(&mut self) -> Result<(), NetworkError> {
                self.inner.close().await?;
                self.closes.fetch_add(1, Ordering::SeqCst);
                Ok(())
            }
        }
        Ok(Box::new(TrackedSession {
            inner: MockWsSession {
                log: self.log.clone(),
                closed,
                fail_on_send: self.fail_on_send,
                status_reply: self.status_reply.clone(),
            },
            closes,
        }))
    }
}

struct MockHttpUploader;
#[async_trait]
impl HttpUploader for MockHttpUploader {
    async fn post_upload(
        &self,
        _ip: &str,
        _port: u16,
        _path: &str,
        _filename: &str,
        bytes: &[u8],
        on_progress: Option<Box<dyn Fn(u64, u64) + Send + Sync>>,
    ) -> Result<(), NetworkError> {
        if let Some(cb) = on_progress {
            cb(bytes.len() as u64, bytes.len() as u64);
        }
        Ok(())
    }
}

#[tokio::test]
async fn falls_back_to_static_ip_when_udp_empty() {
    let client = SdcpV3Client::with_transports(
        Some("192.168.1.77".to_string()),
        Arc::new(EmptyDiscovery),
        Arc::new(MockWsConnector {
            log: Arc::new(Mutex::new(vec![])),
            closes: Arc::new(AtomicUsize::new(0)),
            fail_on_send: false,
            status_reply: "{}".to_string(),
        }),
        Arc::new(MockHttpUploader),
    );
    let found = client.discover(100).await.expect("discover ok");
    assert_eq!(found.len(), 1);
    assert_eq!(found[0].ip, "192.168.1.77");
    assert_eq!(found[0].source, "static_ip_fallback");
}

#[tokio::test]
async fn upload_estimate_warns_above_200mb_at_8mbs() {
    let est = estimate_upload(240 * 1024 * 1024);
    assert!(est.large_file_warning);
    assert!((est.estimated_seconds - 30.0).abs() < 0.1);
    assert!(est.warning_message.is_some());
}

#[tokio::test]
async fn start_print_checks_fresh_status_and_blocks_during_preheat() {
    let log = Arc::new(Mutex::new(vec![]));
    let closes = Arc::new(AtomicUsize::new(0));
    let client = SdcpV3Client::with_transports(
        Some("192.168.1.77".to_string()),
        Arc::new(EmptyDiscovery),
        Arc::new(MockWsConnector {
            log: log.clone(),
            closes: closes.clone(),
            fail_on_send: false,
            status_reply: r#"{"state":"heating","vat_preheating":true,"vat_preheat_ready":false}"#.to_string(),
        }),
        Arc::new(MockHttpUploader),
    );
    let err = client.start_print("test.goo").await.expect_err("must block");
    assert!(matches!(err, NetworkError::PrinterNotReady(_)));
    assert_eq!(closes.load(Ordering::SeqCst), 1);
}

#[tokio::test]
async fn closes_websocket_even_when_send_fails_and_stop_works_prioritized() {
    let log = Arc::new(Mutex::new(vec![]));
    let closes = Arc::new(AtomicUsize::new(0));
    let fail_client = SdcpV3Client::with_transports(
        Some("192.168.1.77".to_string()),
        Arc::new(EmptyDiscovery),
        Arc::new(MockWsConnector {
            log: log.clone(),
            closes: closes.clone(),
            fail_on_send: true,
            status_reply: "{}".to_string(),
        }),
        Arc::new(MockHttpUploader),
    );
    assert!(fail_client.get_status().await.is_err());
    assert_eq!(closes.load(Ordering::SeqCst), 1);

    let ok_log = Arc::new(Mutex::new(vec![]));
    let ok_closes = Arc::new(AtomicUsize::new(0));
    let ok_client = SdcpV3Client::with_transports(
        Some("192.168.1.77".to_string()),
        Arc::new(EmptyDiscovery),
        Arc::new(MockWsConnector {
            log: ok_log.clone(),
            closes: ok_closes.clone(),
            fail_on_send: false,
            status_reply: "{}".to_string(),
        }),
        Arc::new(MockHttpUploader),
    );
    ok_client.stop().await.expect("priority stop succeeds");
    assert_eq!(*ok_log.lock().await, vec![321]);
    assert_eq!(ok_closes.load(Ordering::SeqCst), 1);
}

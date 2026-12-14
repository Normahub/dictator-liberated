use std::collections::BTreeMap;
use std::net::IpAddr;
use std::path::Path;

use async_trait::async_trait;
use serde::{Deserialize, Serialize};

use std::time::Duration;

use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
use tokio::net::TcpListener;
use tokio::sync::Notify;

use crate::error::{PlatformError, PlatformResult};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum VpnTopology {
    None,
    FullTunnel,
    SplitTunnel,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HostTelemetry {
    pub os_version: String,
    pub hardware_model: String,
    pub processor_brand: String,
    pub physical_ram_bytes: u64,
    pub logical_cpus: u32,
    pub locale: String,
    pub timezone: String,
    pub free_disk_bytes: u64,
}

/// Contract 2.8: Network, VPN Topology & Host System Telemetry.
#[async_trait]
pub trait NetworkAndTelemetry: Send + Sync {
    async fn classify_vpn(&self) -> PlatformResult<VpnTopology>;
    async fn list_host_interface_ips(&self) -> PlatformResult<Vec<IpAddr>>;
    async fn collect_host_telemetry(
        &self,
        storage_path: Option<&Path>,
    ) -> PlatformResult<HostTelemetry>;
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum HttpMethod {
    Get,
    Post,
    Put,
    Patch,
    Delete,
    Head,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HttpPoolPolicy {
    pub zero_cookies: bool,
    pub zero_url_cache: bool,
    pub zero_os_credentials: bool,
    pub max_conns_per_host: usize,
}

impl Default for HttpPoolPolicy {
    fn default() -> Self {
        Self {
            zero_cookies: true,
            zero_url_cache: true,
            zero_os_credentials: true,
            max_conns_per_host: 4,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct EphemeralHttpRequest {
    pub method: HttpMethod,
    pub url: String,
    pub headers: BTreeMap<String, String>,
    pub body: Vec<u8>,
    pub timeout_ms: u64,
    pub follow_redirects: bool,
    pub verify_remote_ip_within_ms: Option<u64>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct EphemeralHttpResponse {
    pub status: u16,
    pub headers: BTreeMap<String, String>,
    pub body: Vec<u8>,
    pub resolved_remote_ip: Option<IpAddr>,
}

#[derive(Debug)]
pub struct EphemeralHttpStreamResponse {
    pub status: u16,
    pub headers: BTreeMap<String, String>,
    pub resolved_remote_ip: Option<IpAddr>,
    pub chunks: tokio::sync::mpsc::Receiver<PlatformResult<Vec<u8>>>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct OAuthCallbackResult {
    pub raw_path: String,
    pub query_params: BTreeMap<String, String>,
}

#[async_trait]
pub trait LoopbackOAuthListener: Send + Sync {
    fn bound_port(&self) -> u16;
    fn redirect_uri(&self) -> String;
    async fn wait_for_callback(&self, expected_state: &str) -> PlatformResult<OAuthCallbackResult>;
    async fn cancel(&self) -> PlatformResult<()>;
}

/// Contract 2.9: Ephemeral HTTP/WebSocket Client & Loopback OAuth Listener.
#[async_trait]
pub trait EphemeralHttpClient: Send + Sync {
    fn pool_policy(&self) -> HttpPoolPolicy;
    async fn send_request(
        &self,
        req: EphemeralHttpRequest,
    ) -> PlatformResult<EphemeralHttpResponse>;
    async fn send_request_stream(
        &self,
        req: EphemeralHttpRequest,
    ) -> PlatformResult<EphemeralHttpStreamResponse> {
        let resp = self.send_request(req).await?;
        let (tx, rx) = tokio::sync::mpsc::channel(4);
        if !resp.body.is_empty() {
            let _ = tx.send(Ok(resp.body)).await;
        }
        Ok(EphemeralHttpStreamResponse {
            status: resp.status,
            headers: resp.headers,
            resolved_remote_ip: resp.resolved_remote_ip,
            chunks: rx,
        })
    }
    async fn open_external_https(&self, url: &str) -> PlatformResult<()>;
}

#[async_trait]
pub trait LoopbackOAuthServer: Send + Sync {
    async fn bind_ipv4_loopback_oauth(
        &self,
        preferred_port: Option<u16>,
        timeout_secs: u64,
        completion_html: &str,
    ) -> PlatformResult<Box<dyn LoopbackOAuthListener>>;
}


/// Accept a callback only when it carries the nonce for this OAuth flow.
pub async fn receive_loopback_oauth_callback(
    listener: TcpListener,
    cancelled: &Notify,
    timeout: Duration,
    expected_state: &str,
    completion_html: &str,
) -> PlatformResult<OAuthCallbackResult> {
    let receive = async {
        loop {
            let (mut stream, _) = listener.accept().await?;
            let read_request = async {
                let mut reader = BufReader::new(&mut stream).take(16 * 1024);
                let mut line = String::new();
                reader.read_line(&mut line).await.ok()?;
                let mut parts = line.split_whitespace();
                if parts.next()? != "GET" {
                    return None;
                }
                let raw_path = parts.next()?.to_owned();
                if !raw_path.starts_with("/callback?") {
                    return None;
                }
                let url = url::Url::parse(&format!("http://127.0.0.1{raw_path}")).ok()?;
                let query_params = url.query_pairs().into_owned().collect::<BTreeMap<_, _>>();
                if expected_state.is_empty()
                    || url.query_pairs().filter(|(name, _)| name == "state").count() != 1
                    || query_params.get("state").map(String::as_str) != Some(expected_state)
                {
                    return None;
                }
                loop {
                    line.clear();
                    if reader.read_line(&mut line).await.ok()? == 0 {
                        return None;
                    }
                    if line == "\r\n" {
                        break;
                    }
                }
                Some(OAuthCallbackResult { raw_path, query_params })
            };
            let Ok(Some(callback)) = tokio::time::timeout(Duration::from_secs(2), read_request).await else {
                let _ = stream.try_write(b"HTTP/1.1 400 Bad Request\r\nContent-Length: 0\r\nConnection: close\r\n\r\n");
                continue;
            };
            let response = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: text/html; charset=utf-8\r\nCache-Control: no-store\r\nReferrer-Policy: no-referrer\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{completion_html}",
                completion_html.len(),
            );
            let _ = tokio::time::timeout(Duration::from_secs(2), stream.write_all(response.as_bytes())).await;
            return Ok(callback);
        }
    };
    tokio::select! {
        _ = cancelled.notified() => Err(PlatformError::Cancelled),
        result = tokio::time::timeout(timeout, receive) => {
            result.map_err(|_| PlatformError::Timeout(timeout.as_millis() as u64))?
        }
    }
}

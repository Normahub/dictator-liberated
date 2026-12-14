use std::collections::BTreeMap;
use std::net::{IpAddr, Ipv4Addr};
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::sync::Arc;
use std::time::Duration;

use async_trait::async_trait;
use chrono::Utc;
use dictator_liberated_core::config::{HarnessConfig, StorageRoots};
use dictator_liberated_core::ipc_server::{is_setup_route, IpcRequest, LocalIpcServer};
use dictator_liberated_core::plugins::builtin_vm_plugins;
use dictator_liberated_core::ssrf::nfkc_normalize_url_input;
use dictator_liberated_platform_common::{MockPlatformBundle, PeerCredential, PlatformServices};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use thiserror::Error;
use tokio::io::{AsyncBufReadExt, AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt, BufReader};
use tokio::sync::Mutex;

use crate::doctor::{collect_doctor_input, evaluate_doctor, format_doctor_human, DoctorReport};

pub const IPC_CLIENT_TIMEOUT_SECS: u64 = 600;
pub const MAX_HTTP1_BODY_BYTES: usize = 16 * 1024 * 1024;
pub const MCP_SUPPORTED_PROTOCOL_VERSIONS: [&str; 3] = ["2024-11-05", "2025-03-26", "2025-06-18"];
pub const MCP_TOOL_COUNT: usize = 11;
pub const SETUP_GUIDE_PROMPT_NAME: &str = "dictator_liberated_setup_guide";
pub const SETUP_GUIDE_RESOURCE_URI: &str = "dictator-liberated://setup/guide";

pub const ALLOWED_SETUP_PROVIDERS: [&str; 8] = [
    "normahub",
    "openrouter",
    "anthropic",
    "openai",
    "xai",
    "ollama-cloud",
    "ollama",
    "lm-studio",
];

pub const ALLOWED_OPEN_TARGETS: [&str; 15] = [
    "overview",
    "dictation",
    "plugins",
    "model",
    "computer",
    "telegram",
    "host-desktop",
    "memory",
    "updates",
    "accessibility",
    "microphone",
    "speech-recognition",
    "application-automation",
    "screen-audio-recording",
    "login-items",
];

/// Canonical exit codes for `dictator-liberated-setup-helper` (`SPEC.md` Section 2.4).
#[repr(u8)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SetupHelperExit {
    Success = 0,
    OperationFailed = 1,
    UsageError = 2,
    MainAppNotRunning = 3,
    SecurityRefusal = 4,
}

impl From<SetupHelperExit> for ExitCode {
    fn from(code: SetupHelperExit) -> Self {
        ExitCode::from(code as u8)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct IpcHttpResponse {
    pub status: u16,
    pub headers: BTreeMap<String, String>,
    pub body: Vec<u8>,
}

impl IpcHttpResponse {
    #[must_use]
    pub fn json_value(&self) -> Value {
        serde_json::from_slice(&self.body).unwrap_or_else(|_| {
            json!({
                "raw": String::from_utf8_lossy(&self.body).to_string()
            })
        })
    }
}

#[derive(Debug, Error, Clone, PartialEq, Eq)]
pub enum SetupHelperError {
    #[error("main application is not running: {0}")]
    MainAppNotRunning(String),

    #[error("security refusal (HTTP 403): {0}")]
    SecurityRefusal(String),

    #[error("usage error: {0}")]
    UsageError(String),

    #[error("operation failed: {0}")]
    OperationFailed(String),
}

impl SetupHelperError {
    #[must_use]
    pub const fn exit_code(&self) -> SetupHelperExit {
        match self {
            Self::MainAppNotRunning(_) => SetupHelperExit::MainAppNotRunning,
            Self::SecurityRefusal(_) => SetupHelperExit::SecurityRefusal,
            Self::UsageError(_) => SetupHelperExit::UsageError,
            Self::OperationFailed(_) => SetupHelperExit::OperationFailed,
        }
    }

    #[must_use]
    pub const fn code_str(&self) -> &'static str {
        match self {
            Self::MainAppNotRunning(_) => "MainAppNotRunning",
            Self::SecurityRefusal(_) => "SecurityRefusal",
            Self::UsageError(_) => "UsageError",
            Self::OperationFailed(_) => "OperationFailed",
        }
    }

    #[must_use]
    pub const fn http_status(&self) -> Option<u16> {
        match self {
            Self::SecurityRefusal(_) => Some(403),
            Self::MainAppNotRunning(_) => Some(503),
            Self::UsageError(_) => Some(400),
            Self::OperationFailed(_) => None,
        }
    }
}

pub type SetupResult<T> = std::result::Result<T, SetupHelperError>;

#[async_trait]
pub trait SetupIpcClient: Send + Sync {
    async fn send_raw(
        &self,
        method: &str,
        path: &str,
        body: Option<Value>,
    ) -> SetupResult<IpcHttpResponse>;
}

#[async_trait]
pub trait AppLauncher: Send + Sync {
    async fn launch_main_app(&self) -> SetupResult<()>;
}

pub struct DefaultAppLauncher {
    pub executable: PathBuf,
}

impl DefaultAppLauncher {
    #[must_use]
    pub fn resolve_default_executable() -> PathBuf {
        #[cfg(target_os = "windows")]
        let candidates: &[&str] = &["Dictator.exe", "dictator-liberated-desktop.exe"];
        #[cfg(not(target_os = "windows"))]
        let candidates: &[&str] = &["dictator-liberated-desktop"];

        if let Ok(cur) = std::env::current_exe() {
            if let Some(dir) = cur.parent() {
                for name in candidates {
                    let sibling = dir.join(name);
                    if sibling.is_file() {
                        return sibling;
                    }
                }
            }
        }
        PathBuf::from(candidates[0])
    }
}

impl Default for DefaultAppLauncher {
    fn default() -> Self {
        Self {
            executable: Self::resolve_default_executable(),
        }
    }
}

#[async_trait]
impl AppLauncher for DefaultAppLauncher {
    async fn launch_main_app(&self) -> SetupResult<()> {
        let mut cmd = tokio::process::Command::new(&self.executable);
        cmd.stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null());
        #[cfg(unix)]
        {
            use std::os::unix::process::CommandExt as _;
            cmd.as_std_mut().process_group(0);
        }
        #[cfg(target_os = "windows")]
        {
            const DETACHED_PROCESS: u32 = 0x0000_0008;
            const CREATE_NEW_PROCESS_GROUP: u32 = 0x0000_0200;
            const CREATE_NO_WINDOW: u32 = 0x0800_0000;
            cmd.creation_flags(DETACHED_PROCESS | CREATE_NEW_PROCESS_GROUP | CREATE_NO_WINDOW);
        }
        let mut child = cmd.spawn().map_err(|e| {
            SetupHelperError::OperationFailed(format!(
                "failed to launch {}: {e}",
                self.executable.display()
            ))
        })?;
        // Reap spawned child asynchronously so no zombie accumulates while setup-helper remains alive.
        if let Ok(handle) = tokio::runtime::Handle::try_current() {
            handle.spawn(async move {
                let _ = child.wait().await;
            });
        }
        Ok(())
    }
}

/// Real Unix-domain socket HTTP/1.1 client with 600s timeout and Content-Length / chunked decoding.
pub struct UnixSocketIpcClient {
    socket_path: PathBuf,
    timeout: Duration,
}

impl UnixSocketIpcClient {
    #[must_use]
    pub fn new(socket_path: PathBuf) -> Self {
        Self {
            socket_path,
            timeout: Duration::from_secs(IPC_CLIENT_TIMEOUT_SECS),
        }
    }

    #[must_use]
    pub fn with_timeout(mut self, timeout: Duration) -> Self {
        self.timeout = timeout;
        self
    }
}

#[cfg(unix)]
#[async_trait]
impl SetupIpcClient for UnixSocketIpcClient {
    async fn send_raw(
        &self,
        method: &str,
        path: &str,
        body: Option<Value>,
    ) -> SetupResult<IpcHttpResponse> {
        if !self.socket_path.exists() {
            return Err(SetupHelperError::MainAppNotRunning(format!(
                "IPC socket does not exist at {}",
                self.socket_path.display()
            )));
        }

        let mut stream = tokio::time::timeout(
            self.timeout,
            tokio::net::UnixStream::connect(&self.socket_path),
        )
        .await
        .map_err(|_| {
            SetupHelperError::OperationFailed("timed out connecting to local IPC socket".into())
        })?
        .map_err(|e| {
            if matches!(
                e.kind(),
                std::io::ErrorKind::NotFound | std::io::ErrorKind::ConnectionRefused
            ) {
                SetupHelperError::MainAppNotRunning(format!(
                    "main app offline on {}: {e}",
                    self.socket_path.display()
                ))
            } else {
                SetupHelperError::OperationFailed(format!("IPC connect failed: {e}"))
            }
        })?;

        let body_bytes = match body {
            Some(v) => serde_json::to_vec(&v)
                .map_err(|e| SetupHelperError::OperationFailed(e.to_string()))?,
            None => Vec::new(),
        };

        let mut req = format!(
            "{method} {path} HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n",
            body_bytes.len()
        )
        .into_bytes();
        req.extend_from_slice(&body_bytes);

        tokio::time::timeout(self.timeout, async {
            stream.write_all(&req).await?;
            stream.flush().await?;
            read_http1_response(&mut stream).await
        })
        .await
        .map_err(|_| SetupHelperError::OperationFailed("IPC request timed out".into()))?
        .map_err(|e| SetupHelperError::OperationFailed(format!("IPC I/O error: {e}")))
    }
}

#[cfg(target_os = "windows")]
impl UnixSocketIpcClient {
    fn resolve_windows_pipe_name(&self) -> Option<String> {
        let raw = self.socket_path.to_string_lossy();
        if raw.starts_with(r"\\.\pipe\") || raw.starts_with(r"\\?\pipe\") {
            return Some(raw.into_owned());
        }
        if self
            .socket_path
            .file_name()
            .and_then(|n| n.to_str())
            .is_some_and(|name| name == "control.sock")
        {
            return Some(r"\\.\pipe\dictator-liberated-control".to_string());
        }
        None
    }
}

#[cfg(target_os = "windows")]
#[async_trait]
impl SetupIpcClient for UnixSocketIpcClient {
    async fn send_raw(
        &self,
        method: &str,
        path: &str,
        body: Option<Value>,
    ) -> SetupResult<IpcHttpResponse> {
        use tokio::net::windows::named_pipe::ClientOptions;

        const ERROR_PIPE_BUSY: i32 = 231;
        let Some(pipe_name) = self.resolve_windows_pipe_name() else {
            return Err(SetupHelperError::MainAppNotRunning(format!(
                "main app IPC pipe not active at {}",
                self.socket_path.display()
            )));
        };

        let connect_budget = self.timeout.min(Duration::from_secs(5));
        let deadline = tokio::time::Instant::now() + connect_budget;
        let mut stream = loop {
            match ClientOptions::new().open(&pipe_name) {
                Ok(client) => break client,
                Err(err) if err.raw_os_error() == Some(ERROR_PIPE_BUSY) => {
                    if tokio::time::Instant::now() >= deadline {
                        return Err(SetupHelperError::OperationFailed(format!(
                            "timed out waiting for busy named pipe {pipe_name}"
                        )));
                    }
                    tokio::time::sleep(Duration::from_millis(25)).await;
                }
                Err(err)
                    if matches!(
                        err.kind(),
                        std::io::ErrorKind::NotFound | std::io::ErrorKind::ConnectionRefused
                    ) =>
                {
                    return Err(SetupHelperError::MainAppNotRunning(format!(
                        "main app offline on {pipe_name}: {err}"
                    )));
                }
                Err(err) => {
                    return Err(SetupHelperError::OperationFailed(format!(
                        "IPC named pipe connect failed on {pipe_name}: {err}"
                    )));
                }
            }
        };

        let body_bytes = match body {
            Some(v) => serde_json::to_vec(&v)
                .map_err(|e| SetupHelperError::OperationFailed(e.to_string()))?,
            None => Vec::new(),
        };

        let mut req = format!(
            "{method} {path} HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n",
            body_bytes.len()
        )
        .into_bytes();
        req.extend_from_slice(&body_bytes);

        tokio::time::timeout(self.timeout, async {
            stream.write_all(&req).await?;
            stream.flush().await?;
            read_http1_response(&mut stream).await
        })
        .await
        .map_err(|_| SetupHelperError::OperationFailed("IPC request timed out".into()))?
        .map_err(|e| SetupHelperError::OperationFailed(format!("IPC I/O error: {e}")))
    }
}

#[cfg(not(any(unix, target_os = "windows")))]
#[async_trait]
impl SetupIpcClient for UnixSocketIpcClient {
    async fn send_raw(
        &self,
        _method: &str,
        _path: &str,
        _body: Option<Value>,
    ) -> SetupResult<IpcHttpResponse> {
        Err(SetupHelperError::MainAppNotRunning(format!(
            "main app IPC pipe not active at {}",
            self.socket_path.display()
        )))
    }
}

/// Parses an HTTP/1.1 response supporting `Content-Length`, `Transfer-Encoding: chunked`, and EOF close.
pub async fn read_http1_response<R: AsyncRead + Unpin>(
    reader: &mut R,
) -> std::io::Result<IpcHttpResponse> {
    let mut raw = Vec::new();
    let mut buf = [0_u8; 8192];
    let header_end;
    loop {
        if let Some(pos) = find_crlf_crlf(&raw) {
            header_end = pos;
            break;
        }
        if raw.len() >= 64 * 1024 {
            return Err(std::io::Error::new(
                std::io::ErrorKind::InvalidData,
                "HTTP response headers exceed 64 KiB",
            ));
        }
        let n = reader.read(&mut buf).await?;
        if n == 0 {
            return Err(std::io::Error::new(
                std::io::ErrorKind::UnexpectedEof,
                "EOF before HTTP headers",
            ));
        }
        raw.extend_from_slice(&buf[..n]);
    }

    let header_str = std::str::from_utf8(&raw[..header_end])
        .map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidData, e))?;
    let mut lines = header_str.split("\r\n");
    let status_line = lines.next().ok_or_else(|| {
        std::io::Error::new(std::io::ErrorKind::InvalidData, "missing HTTP status line")
    })?;
    let status = status_line
        .split_whitespace()
        .nth(1)
        .and_then(|s| s.parse::<u16>().ok())
        .ok_or_else(|| {
            std::io::Error::new(std::io::ErrorKind::InvalidData, "invalid HTTP status code")
        })?;

    let mut headers = BTreeMap::new();
    let mut content_length: Option<usize> = None;
    let mut is_chunked = false;
    for line in lines {
        if let Some((k, v)) = line.split_once(':') {
            let key = k.trim().to_ascii_lowercase();
            let val = v.trim().to_string();
            if key == "content-length" {
                content_length = val.parse::<usize>().ok();
            } else if key == "transfer-encoding" && val.to_ascii_lowercase().contains("chunked") {
                is_chunked = true;
            }
            headers.insert(key, val);
        }
    }

    let mut body_rest = raw[header_end + 4..].to_vec();
    let body = if is_chunked {
        let max_wire = MAX_HTTP1_BODY_BYTES.saturating_add(128 * 1024);
        while !is_chunked_complete(&body_rest)? {
            if body_rest.len() > max_wire {
                return Err(std::io::Error::new(
                    std::io::ErrorKind::InvalidData,
                    "chunked HTTP response exceeds 16 MiB limit",
                ));
            }
            let n = reader.read(&mut buf).await?;
            if n == 0 {
                break;
            }
            body_rest.extend_from_slice(&buf[..n]);
            if body_rest.len() > max_wire {
                return Err(std::io::Error::new(
                    std::io::ErrorKind::InvalidData,
                    "chunked HTTP response exceeds 16 MiB limit",
                ));
            }
        }
        decode_chunked_body(&body_rest)?
    } else if let Some(len) = content_length {
        if len > MAX_HTTP1_BODY_BYTES {
            return Err(std::io::Error::new(
                std::io::ErrorKind::InvalidData,
                "HTTP Content-Length exceeds 16 MiB limit",
            ));
        }
        while body_rest.len() < len {
            let n = reader.read(&mut buf).await?;
            if n == 0 {
                return Err(std::io::Error::new(
                    std::io::ErrorKind::UnexpectedEof,
                    "EOF before Content-Length reached",
                ));
            }
            body_rest.extend_from_slice(&buf[..n]);
        }
        body_rest.truncate(len);
        body_rest
    } else {
        if body_rest.len() > MAX_HTTP1_BODY_BYTES {
            return Err(std::io::Error::new(
                std::io::ErrorKind::InvalidData,
                "HTTP response body exceeds 16 MiB limit",
            ));
        }
        loop {
            let n = reader.read(&mut buf).await?;
            if n == 0 {
                break;
            }
            if body_rest.len().saturating_add(n) > MAX_HTTP1_BODY_BYTES {
                return Err(std::io::Error::new(
                    std::io::ErrorKind::InvalidData,
                    "HTTP response body exceeds 16 MiB limit",
                ));
            }
            body_rest.extend_from_slice(&buf[..n]);
        }
        body_rest
    };

    Ok(IpcHttpResponse {
        status,
        headers,
        body,
    })
}

fn find_crlf_crlf(haystack: &[u8]) -> Option<usize> {
    haystack.windows(4).position(|w| w == b"\r\n\r\n")
}

fn is_chunked_complete(data: &[u8]) -> std::io::Result<bool> {
    let mut pos = 0_usize;
    let mut decoded_len = 0_usize;
    loop {
        let Some(rel_end) = data[pos..].windows(2).position(|w| w == b"\r\n") else {
            if data.len().saturating_sub(pos) > 1024 {
                return Err(std::io::Error::new(
                    std::io::ErrorKind::InvalidData,
                    "chunk size line exceeds 1 KiB",
                ));
            }
            return Ok(false);
        };
        if rel_end > 1024 {
            return Err(std::io::Error::new(
                std::io::ErrorKind::InvalidData,
                "chunk size line exceeds 1 KiB",
            ));
        }
        let size_line = std::str::from_utf8(&data[pos..pos + rel_end])
            .map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidData, e))?;
        let hex_len = size_line.split(';').next().unwrap_or("").trim();
        let chunk_len = usize::from_str_radix(hex_len, 16)
            .map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidData, e))?;
        pos += rel_end + 2;

        if chunk_len == 0 {
            let rem = &data[pos..];
            if rem.starts_with(b"\r\n") {
                return Ok(true);
            }
            if let Some(tr_end) = rem.windows(4).position(|w| w == b"\r\n\r\n") {
                if tr_end + 4 > 16 * 1024 {
                    return Err(std::io::Error::new(
                        std::io::ErrorKind::InvalidData,
                        "chunked trailer block exceeds 16 KiB",
                    ));
                }
                return Ok(true);
            }
            if rem.len() > 16 * 1024 {
                return Err(std::io::Error::new(
                    std::io::ErrorKind::InvalidData,
                    "chunked trailer block exceeds 16 KiB",
                ));
            }
            return Ok(false);
        }

        decoded_len = decoded_len.saturating_add(chunk_len);
        if decoded_len > MAX_HTTP1_BODY_BYTES {
            return Err(std::io::Error::new(
                std::io::ErrorKind::InvalidData,
                "chunked HTTP response exceeds 16 MiB limit",
            ));
        }
        let next_pos = pos
            .checked_add(chunk_len)
            .and_then(|v| v.checked_add(2))
            .ok_or_else(|| {
                std::io::Error::new(std::io::ErrorKind::InvalidData, "chunk size overflow")
            })?;
        if data.len() < next_pos {
            return Ok(false);
        }
        if &data[pos + chunk_len..next_pos] != b"\r\n" {
            return Err(std::io::Error::new(
                std::io::ErrorKind::InvalidData,
                "missing CRLF after chunk payload",
            ));
        }
        pos = next_pos;
    }
}

fn decode_chunked_body(mut slice: &[u8]) -> std::io::Result<Vec<u8>> {
    let mut out = Vec::new();
    loop {
        let Some(crlf) = slice.windows(2).position(|w| w == b"\r\n") else {
            return Err(std::io::Error::new(
                std::io::ErrorKind::InvalidData,
                "malformed chunked header",
            ));
        };
        if crlf > 1024 {
            return Err(std::io::Error::new(
                std::io::ErrorKind::InvalidData,
                "chunk size line exceeds 1 KiB",
            ));
        }
        let size_line = std::str::from_utf8(&slice[..crlf])
            .map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidData, e))?;
        let hex_len = size_line.split(';').next().unwrap_or("").trim();
        let chunk_len = usize::from_str_radix(hex_len, 16)
            .map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidData, e))?;
        slice = &slice[crlf + 2..];
        if chunk_len == 0 {
            break;
        }
        if out.len().saturating_add(chunk_len) > MAX_HTTP1_BODY_BYTES {
            return Err(std::io::Error::new(
                std::io::ErrorKind::InvalidData,
                "chunked HTTP response exceeds 16 MiB limit",
            ));
        }
        if slice.len() < chunk_len + 2 {
            return Err(std::io::Error::new(
                std::io::ErrorKind::UnexpectedEof,
                "truncated chunk payload",
            ));
        }
        out.extend_from_slice(&slice[..chunk_len]);
        if &slice[chunk_len..chunk_len + 2] != b"\r\n" {
            return Err(std::io::Error::new(
                std::io::ErrorKind::InvalidData,
                "missing CRLF after chunk payload",
            ));
        }
        slice = &slice[chunk_len + 2..];
    }
    Ok(out)
}

/// In-process IPC bridge wired directly to `LocalIpcServer` for deterministic testing.
pub struct InProcessSetupIpcClient {
    server: Arc<LocalIpcServer>,
    peer: PeerCredential,
    config: Arc<Mutex<HarnessConfig>>,
}

impl InProcessSetupIpcClient {
    #[must_use]
    pub fn new(
        server: Arc<LocalIpcServer>,
        peer: PeerCredential,
        config: Arc<Mutex<HarnessConfig>>,
    ) -> Self {
        Self {
            server,
            peer,
            config,
        }
    }
}

#[async_trait]
impl SetupIpcClient for InProcessSetupIpcClient {
    async fn send_raw(
        &self,
        method: &str,
        path: &str,
        body: Option<Value>,
    ) -> SetupResult<IpcHttpResponse> {
        let body_bytes = match body {
            Some(v) => serde_json::to_vec(&v)
                .map_err(|e| SetupHelperError::OperationFailed(e.to_string()))?,
            None => Vec::new(),
        };
        let req = IpcRequest {
            method: method.to_string(),
            path: path.to_string(),
            query: BTreeMap::new(),
            body: body_bytes,
            peer: self.peer.clone(),
        };
        let cfg = self.config.lock().await.clone();
        let resp = self.server.handle_request(&req, &cfg, Utc::now()).await;
        Ok(IpcHttpResponse {
            status: resp.status,
            headers: resp.headers,
            body: resp.body,
        })
    }
}

/// Checks if a route is within the Setup Helper's authorized peer-tier boundary.
#[must_use]
pub fn is_setup_allowed_route(method: &str, path: &str) -> bool {
    (method == "GET" && path == "/v1/status") || is_setup_route(method, path)
}

/// Normalizes and validates an open target (`overview`, OS panes, etc.).
pub fn normalize_open_target(raw: &str) -> SetupResult<String> {
    let norm = raw.trim().to_ascii_lowercase().replace('_', "-");
    if ALLOWED_OPEN_TARGETS.contains(&norm.as_str()) {
        Ok(norm)
    } else {
        Err(SetupHelperError::UsageError(format!(
            "unknown open target '{raw}'; expected one of: {}",
            ALLOWED_OPEN_TARGETS.join(", ")
        )))
    }
}

/// Validates provider selection under Setup Helper scope rules (`CLEAN_ROOM_TECHNICAL_MAP.md` 4.3.3).
pub fn validate_setup_provider(
    provider: &str,
    base_url: Option<&str>,
    api_key: Option<&str>,
) -> SetupResult<String> {
    let norm = provider.trim().to_ascii_lowercase();
    if norm == "custom" || norm == "multi-router" || norm == "omniroute" {
        return Err(SetupHelperError::SecurityRefusal(format!(
            "provider '{norm}' (custom/multi-router endpoint) is refused in setup-helper scope (HTTP 403); configure via desktop Settings -> Model"
        )));
    }
    if !ALLOWED_SETUP_PROVIDERS.contains(&norm.as_str()) {
        return Err(SetupHelperError::UsageError(format!(
            "unsupported setup provider '{provider}'; allowed: {}",
            ALLOWED_SETUP_PROVIDERS.join(", ")
        )));
    }

    let is_local = matches!(norm.as_str(), "ollama" | "lm-studio");
    if let Some(url_str) = base_url {
        let normalized = nfkc_normalize_url_input(url_str);
        if normalized.chars().any(char::is_control) || normalized.chars().any(char::is_whitespace) {
            return Err(SetupHelperError::UsageError(format!(
                "invalid base_url '{url_str}': contains whitespace or control characters"
            )));
        }

        // Check raw authority before path/query/fragment for '@' (userinfo) or '\' (backslash confusion).
        if let Some((_, after_scheme)) = normalized.split_once("://") {
            let raw_authority = after_scheme.split(['/', '?', '#']).next().unwrap_or("");
            if raw_authority.contains('@') || raw_authority.contains('\\') {
                return Err(SetupHelperError::SecurityRefusal(
                    "URL userinfo ('@') or backslash authority is forbidden in base_url (HTTP 403)"
                        .into(),
                ));
            }
        }

        let parsed = url::Url::parse(&normalized).map_err(|e| {
            SetupHelperError::UsageError(format!("invalid base_url '{url_str}': {e}"))
        })?;
        if !parsed.username().is_empty() || parsed.password().is_some() {
            return Err(SetupHelperError::SecurityRefusal(
                "URL userinfo ('user:pass@') is forbidden in base_url (HTTP 403)".into(),
            ));
        }

        let host = parsed.host_str().filter(|h| !h.is_empty()).ok_or_else(|| {
            SetupHelperError::UsageError(format!("invalid base_url '{url_str}': missing host"))
        })?;

        match parsed.scheme() {
            "https" => {}
            "http" => {
                if !is_loopback_or_lan_host(host) {
                    return Err(SetupHelperError::SecurityRefusal(
                        "plain HTTP base_url is restricted to loopback, .local, or RFC1918 LAN addresses (HTTP 403)".into(),
                    ));
                }
            }
            other => {
                return Err(SetupHelperError::UsageError(format!(
                    "unsupported URL scheme '{other}'"
                )));
            }
        }
    }

    if !is_local {
        let key = api_key.map(str::trim).unwrap_or("");
        if key.is_empty() {
            return Err(SetupHelperError::UsageError(format!(
                "provider '{norm}' requires a non-empty API key via stdin or environment variable"
            )));
        }
    }

    Ok(norm)
}

fn is_loopback_or_lan_host(host: &str) -> bool {
    let h = host
        .trim_matches(['[', ']'])
        .trim_end_matches('.')
        .to_ascii_lowercase();
    if h.is_empty() {
        return false;
    }
    if h == "localhost" || h.ends_with(".localhost") || h.ends_with(".local") {
        return true;
    }
    if let Ok(ip) = h.parse::<IpAddr>() {
        return match ip {
            IpAddr::V4(v4) => is_local_v4(v4),
            IpAddr::V6(v6) => {
                v6.is_loopback()
                    || (v6.segments()[0] & 0xfe00) == 0xfc00
                    || v6.to_ipv4_mapped().is_some_and(is_local_v4)
            }
        };
    }
    false
}

fn is_local_v4(ip: Ipv4Addr) -> bool {
    let [a, b, _, _] = ip.octets();
    ip.is_loopback() || a == 10 || (a == 172 && (16..=31).contains(&b)) || (a == 192 && b == 168)
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct SetupPreferencesUpdate {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub launch_at_login: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tray_only: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub keep_awake: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub auto_update_agent: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub auto_install_app_updates: Option<bool>,
}

impl SetupPreferencesUpdate {
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.launch_at_login.is_none()
            && self.tray_only.is_none()
            && self.keep_awake.is_none()
            && self.auto_update_agent.is_none()
            && self.auto_install_app_updates.is_none()
    }

    pub fn validate_security_boundary(&self) -> SetupResult<()> {
        if self.auto_update_agent == Some(false) || self.auto_install_app_updates == Some(false) {
            return Err(SetupHelperError::SecurityRefusal(
                "setup helper cannot disable automatic updates (HTTP 403)".into(),
            ));
        }
        Ok(())
    }
}

pub const SETUP_GUIDE_MARKDOWN: &str = r#"# Dictator Setup Helper Playbook (v1 BotFather Transport)

## Recommended Setup Order
1. **Check Status / Launch**: Run `status` or `doctor`. If the main app is offline, run `launch` (waits up to 60s by default).
2. **Configure AI Model**:
   - API key provider (`normahub`, `openrouter`, `anthropic`, `openai`, `xai`, `ollama-cloud`, `ollama`, `lm-studio`): pass key strictly via `--api-key-stdin` or `--api-key-env <VAR>` (never place keys in CLI args or files).
   - Or ChatGPT Plan OAuth: run `chatgpt-signin` (human completes browser sign-in).
3. **Provision & Boot VM**: Run `provision` to acquire/personalize the guest Linux VM and start the agent gateway.
4. **Telegram Pairing (v1 BotFatherTransport)**:
   - Telegram Desktop client local IPC, TDLib userbot, client hooks, and design lane are excluded in v1.
   - Human saves the `@BotFather` token in Dictator Settings -> Messaging, then `connect` requests an 8-char `XXXX-XXXX` pairing code; the owner sends `/start <CODE>` to the bot in Telegram DM.
5. **Optional Add-ons & OS Permissions**: Use `plugins install <slug>` and `open <target>` for OS privacy panes.

## Non-Negotiable Security Boundaries (HTTP 403 / Exit Code 4)
- Never pass raw API keys in command-line arguments.
- Never attempt to click Approve/Allow, loosen permissions, read/send Telegram messages, approve pairing, register custom/multi-router endpoints, or disable automatic updates (`auto_update_agent` / `auto_install_app_updates`).
- Respect HTTP `403` refusals and HTTP `429` `retry_after_seconds` backoff on `open`.
"#;

/// Shared core service powering both CLI subcommands and the 11 stdio MCP tools.
pub struct SetupHelperService {
    ipc: Arc<dyn SetupIpcClient>,
    launcher: Arc<dyn AppLauncher>,
    platform: Arc<dyn PlatformServices>,
    roots: StorageRoots,
    poll_interval: Duration,
}

impl SetupHelperService {
    #[must_use]
    pub fn new(
        ipc: Arc<dyn SetupIpcClient>,
        launcher: Arc<dyn AppLauncher>,
        platform: Arc<dyn PlatformServices>,
        roots: StorageRoots,
    ) -> Self {
        Self {
            ipc,
            launcher,
            platform,
            roots,
            poll_interval: Duration::from_millis(500),
        }
    }

    #[must_use]
    pub fn with_default_local(roots: StorageRoots) -> Self {
        let ipc = Arc::new(UnixSocketIpcClient::new(roots.ipc_socket_path()));
        let launcher = Arc::new(DefaultAppLauncher::default());
        let platform = Arc::new(MockPlatformBundle::new());
        Self::new(ipc, launcher, platform, roots)
    }

    #[must_use]
    pub fn with_poll_interval(mut self, interval: Duration) -> Self {
        self.poll_interval = interval;
        self
    }

    /// Enforces peer-tier route boundary locally and maps IPC HTTP responses (`403` -> `SecurityRefusal`).
    pub async fn call_ipc(
        &self,
        method: &str,
        path: &str,
        body: Option<Value>,
    ) -> SetupResult<Value> {
        if !is_setup_allowed_route(method, path) {
            return Err(SetupHelperError::SecurityRefusal(format!(
                "route '{method} {path}' is outside authorized setup scope (HTTP 403)"
            )));
        }

        let resp = self.ipc.send_raw(method, path, body).await?;
        let val = resp.json_value();
        match resp.status {
            200..=299 => Ok(val),
            403 => {
                let msg = val
                    .get("error")
                    .and_then(Value::as_str)
                    .unwrap_or("forbidden by main app setup boundary");
                Err(SetupHelperError::SecurityRefusal(msg.to_string()))
            }
            429 => {
                let retry = val
                    .get("retry_after_seconds")
                    .and_then(Value::as_u64)
                    .unwrap_or(60);
                Err(SetupHelperError::OperationFailed(format!(
                    "rate-limited (HTTP 429); retry after {retry}s"
                )))
            }
            status => {
                let msg = val
                    .get("error")
                    .and_then(Value::as_str)
                    .unwrap_or("IPC request failed");
                Err(SetupHelperError::OperationFailed(format!(
                    "HTTP {status}: {msg}"
                )))
            }
        }
    }

    pub async fn status(&self) -> SetupResult<Value> {
        let status = self.call_ipc("GET", "/v1/status", None).await?;
        let setup = self.call_ipc("GET", "/v1/setup", None).await.ok();
        Ok(json!({
            "ok": status.get("ok").and_then(Value::as_bool).unwrap_or(true),
            "ready": status.get("ready").and_then(Value::as_bool).unwrap_or(false),
            "telegram_transport": status.get("telegram_transport").and_then(Value::as_str).unwrap_or("BotFatherV1"),
            "paired": setup.as_ref().and_then(|s| s.get("paired")).and_then(Value::as_bool).unwrap_or(false),
            "provider_configured": setup.as_ref().and_then(|s| s.get("provider_configured")).and_then(Value::as_bool).unwrap_or(false),
            "raw_status": status,
        }))
    }

    pub async fn doctor(&self, offline: bool) -> SetupResult<DoctorReport> {
        let (live_status, live_setup) = if offline {
            (None, None)
        } else {
            let st = self.call_ipc("GET", "/v1/status", None).await?;
            let se = self.call_ipc("GET", "/v1/setup", None).await?;
            if se.get("categories").and_then(Value::as_array).is_some() {
                if let Ok(report) = serde_json::from_value::<DoctorReport>(se.clone()) {
                    if report.categories.len() == 14 {
                        return Ok(report);
                    }
                }
            }
            (Some(st), Some(se))
        };

        let input = collect_doctor_input(
            &self.roots,
            self.platform.as_ref(),
            live_status.as_ref(),
            live_setup.as_ref(),
        )
        .await;
        Ok(evaluate_doctor(&input))
    }

    pub async fn launch(&self, timeout_secs: u64) -> SetupResult<Value> {
        if !(1..=600).contains(&timeout_secs) {
            return Err(SetupHelperError::UsageError(
                "launch timeout must be between 1 and 600 seconds".into(),
            ));
        }

        if let Ok(st) = self.call_ipc("GET", "/v1/status", None).await {
            return Ok(json!({
                "ok": true,
                "already_running": true,
                "status": st,
            }));
        }

        self.launcher.launch_main_app().await?;
        let deadline = tokio::time::Instant::now() + Duration::from_secs(timeout_secs);
        loop {
            match self.call_ipc("GET", "/v1/status", None).await {
                Ok(st) => {
                    return Ok(json!({
                        "ok": true,
                        "already_running": false,
                        "status": st,
                    }));
                }
                Err(SetupHelperError::SecurityRefusal(msg)) => {
                    return Err(SetupHelperError::SecurityRefusal(msg));
                }
                Err(_) => {
                    if tokio::time::Instant::now() >= deadline {
                        return Err(SetupHelperError::MainAppNotRunning(format!(
                            "main app did not become responsive within {timeout_secs}s"
                        )));
                    }
                    tokio::time::sleep(self.poll_interval).await;
                }
            }
        }
    }

    pub async fn provision(&self, force: bool) -> SetupResult<Value> {
        self.call_ipc(
            "POST",
            "/v1/setup/provision",
            Some(json!({ "force": force })),
        )
        .await
    }

    pub async fn set_provider(
        &self,
        provider: &str,
        model: Option<&str>,
        base_url: Option<&str>,
        api_key: Option<&str>,
    ) -> SetupResult<Value> {
        let norm_provider = validate_setup_provider(provider, base_url, api_key)?;

        // Refuse if any provider is already configured on the running main app.
        let setup = self.call_ipc("GET", "/v1/setup", None).await?;
        if setup.get("provider_configured").and_then(Value::as_bool) == Some(true) {
            return Err(SetupHelperError::OperationFailed(
                "a model provider is already configured; switch providers in desktop Settings -> Model".into(),
            ));
        }

        let mut payload = serde_json::Map::new();
        payload.insert("provider".into(), Value::String(norm_provider));
        if let Some(m) = model.map(str::trim).filter(|s| !s.is_empty()) {
            payload.insert("model".into(), Value::String(m.to_string()));
        }
        if let Some(u) = base_url.map(str::trim).filter(|s| !s.is_empty()) {
            payload.insert("base_url".into(), Value::String(u.to_string()));
        }
        if let Some(k) = api_key.map(str::trim).filter(|s| !s.is_empty()) {
            payload.insert("api_key".into(), Value::String(k.to_string()));
        }

        self.call_ipc("POST", "/v1/setup/provider", Some(Value::Object(payload)))
            .await
    }

    pub async fn chatgpt_signin(&self, model: Option<&str>) -> SetupResult<Value> {
        let mut payload = serde_json::Map::new();
        if let Some(m) = model.map(str::trim).filter(|s| !s.is_empty()) {
            payload.insert("model".into(), Value::String(m.to_string()));
        }
        self.call_ipc(
            "POST",
            "/v1/setup/chatgpt/start",
            Some(Value::Object(payload)),
        )
        .await
    }

    pub async fn connect(&self) -> SetupResult<Value> {
        self.call_ipc("POST", "/v1/setup/connect", Some(json!({})))
            .await
    }

    pub async fn open_target(&self, target: &str) -> SetupResult<Value> {
        let normalized = normalize_open_target(target)?;
        self.call_ipc(
            "POST",
            "/v1/setup/open",
            Some(json!({ "target": normalized })),
        )
        .await
    }

    pub async fn install_plugin(&self, plugin_id: &str) -> SetupResult<Value> {
        let raw_slug = plugin_id.trim().to_ascii_lowercase();
        let slug = match raw_slug.as_str() {
            "desktop-xfce" | "xfce" | "vm-desktop" => "desktop".to_string(),
            _ => raw_slug,
        };
        let valid = builtin_vm_plugins().iter().any(|p| p.slug == slug);
        if !valid {
            return Err(SetupHelperError::UsageError(format!(
                "unknown built-in VM plugin '{plugin_id}'"
            )));
        }
        self.call_ipc(
            "POST",
            "/v1/setup/plugins/install",
            Some(json!({ "plugin_id": slug })),
        )
        .await
    }

    pub async fn set_preferences(&self, prefs: &SetupPreferencesUpdate) -> SetupResult<Value> {
        if prefs.is_empty() {
            return Err(SetupHelperError::UsageError(
                "at least one preference toggle must be provided".into(),
            ));
        }
        prefs.validate_security_boundary()?;
        let val = serde_json::to_value(prefs)
            .map_err(|e| SetupHelperError::OperationFailed(e.to_string()))?;
        self.call_ipc("POST", "/v1/setup/preferences", Some(val))
            .await
    }

    #[must_use]
    pub fn guide(&self) -> Value {
        json!({
            "ok": true,
            "transport_mode": "BotFatherV1",
            "desktop_client_ipc_in_v1": false,
            "markdown": SETUP_GUIDE_MARKDOWN,
        })
    }

    /// Exposes a checked arbitrary IPC dispatch strictly for boundary enforcement testing.
    pub async fn attempt_ipc_route(
        &self,
        method: &str,
        path: &str,
        body: Option<Value>,
    ) -> SetupResult<Value> {
        self.call_ipc(method, path, body).await
    }

    #[must_use]
    pub fn format_doctor_human(report: &DoctorReport) -> String {
        format_doctor_human(report)
    }
}

pub type EnvLookupFn = Arc<dyn Fn(&str) -> Option<String> + Send + Sync>;

/// JSON-RPC 2.0 MCP Server exposing all 11 Setup Helper tools, prompt, and resource.
pub struct McpServer {
    service: Arc<SetupHelperService>,
    env_lookup: EnvLookupFn,
    initialized: Mutex<bool>,
}

impl McpServer {
    #[must_use]
    pub fn new(service: Arc<SetupHelperService>) -> Self {
        Self {
            service,
            env_lookup: Arc::new(|k| std::env::var(k).ok()),
            initialized: Mutex::new(false),
        }
    }

    #[must_use]
    pub fn with_env_lookup(mut self, lookup: EnvLookupFn) -> Self {
        self.env_lookup = lookup;
        self
    }

    #[must_use]
    pub fn tool_definitions() -> Vec<Value> {
        vec![
            json!({
                "name": "dictator_liberated_setup_doctor",
                "description": "Run the 14-category Dictator Setup Doctor report (BotFatherTransport v1 readiness; Telegram Desktop IPC marked N/A in v1).",
                "inputSchema": {
                    "type": "object",
                    "properties": {
                        "offline": { "type": "boolean", "description": "Inspect local storage roots without requiring running main app." }
                    },
                    "additionalProperties": false
                }
            }),
            json!({
                "name": "dictator_liberated_setup_status",
                "description": "Query running Dictator main app readiness, VM phase, BotFather pairing, and provider status.",
                "inputSchema": {
                    "type": "object",
                    "properties": {},
                    "additionalProperties": false
                }
            }),
            json!({
                "name": "dictator_liberated_setup_launch",
                "description": "Launch the Dictator desktop application in the background and poll until responsive.",
                "inputSchema": {
                    "type": "object",
                    "properties": {
                        "timeout_secs": { "type": "integer", "minimum": 1, "maximum": 600, "default": 60 }
                    },
                    "additionalProperties": false
                }
            }),
            json!({
                "name": "dictator_liberated_setup_provision",
                "description": "Trigger VM/agent download and provisioning or start a stopped VM.",
                "inputSchema": {
                    "type": "object",
                    "properties": {
                        "force": { "type": "boolean", "default": false }
                    },
                    "additionalProperties": false
                }
            }),
            json!({
                "name": "dictator_liberated_setup_provider",
                "description": "Configure an unconfigured model provider (normahub, openrouter, anthropic, openai, xai, ollama-cloud, ollama, lm-studio). Refuses custom endpoints or already-configured providers.",
                "inputSchema": {
                    "type": "object",
                    "required": ["provider"],
                    "properties": {
                        "provider": { "type": "string" },
                        "model": { "type": "string" },
                        "base_url": { "type": "string" },
                        "api_key_env": { "type": "string", "description": "Name of host environment variable holding the API key." }
                    },
                    "additionalProperties": false
                }
            }),
            json!({
                "name": "dictator_liberated_setup_chatgpt_signin",
                "description": "Start browser OAuth PKCE sign-in flow for ChatGPT Plan usage.",
                "inputSchema": {
                    "type": "object",
                    "properties": {
                        "model": { "type": "string" }
                    },
                    "additionalProperties": false
                }
            }),
            json!({
                "name": "dictator_liberated_setup_connect",
                "description": "Request BotFather owner pairing confirmation (generates 8-char XXXX-XXXX code for owner DM).",
                "inputSchema": {
                    "type": "object",
                    "properties": {},
                    "additionalProperties": false
                }
            }),
            json!({
                "name": "dictator_liberated_setup_open",
                "description": "Open an internal Dictator UI section or OS privacy settings pane (rate-limited per target).",
                "inputSchema": {
                    "type": "object",
                    "required": ["target"],
                    "properties": {
                        "target": { "type": "string", "enum": ALLOWED_OPEN_TARGETS }
                    },
                    "additionalProperties": false
                }
            }),
            json!({
                "name": "dictator_liberated_setup_install_plugin",
                "description": "Install a built-in VM system plugin by slug (e.g. whisper, deep-memory, toolbox).",
                "inputSchema": {
                    "type": "object",
                    "required": ["plugin_id"],
                    "properties": {
                        "plugin_id": { "type": "string" }
                    },
                    "additionalProperties": false
                }
            }),
            json!({
                "name": "dictator_liberated_setup_preferences",
                "description": "Update safe non-security presence/update toggles. Disabling automatic updates is refused with HTTP 403.",
                "inputSchema": {
                    "type": "object",
                    "properties": {
                        "launch_at_login": { "type": "boolean" },
                        "tray_only": { "type": "boolean" },
                        "keep_awake": { "type": "boolean" },
                        "auto_update_agent": { "type": "boolean" },
                        "auto_install_app_updates": { "type": "boolean" }
                    },
                    "additionalProperties": false
                }
            }),
            json!({
                "name": "dictator_liberated_setup_guide",
                "description": "Return the AI-agent setup playbook, human-only steps, secret hygiene rules, and HTTP 403 boundary rules.",
                "inputSchema": {
                    "type": "object",
                    "properties": {},
                    "additionalProperties": false
                }
            }),
        ]
    }

    pub async fn handle_json_line(&self, line: &str) -> Option<Value> {
        let req: Value = match serde_json::from_str(line) {
            Ok(v) => v,
            Err(e) => {
                return Some(json_rpc_error(
                    Value::Null,
                    -32700,
                    &format!("parse error: {e}"),
                ));
            }
        };

        let id = req.get("id").cloned();
        if req.get("jsonrpc").and_then(Value::as_str) != Some("2.0") {
            return id.map(|req_id| json_rpc_error(req_id, -32600, "invalid JSON-RPC 2.0 request"));
        }

        let Some(method) = req.get("method").and_then(Value::as_str) else {
            return id.map(|req_id| json_rpc_error(req_id, -32600, "missing method"));
        };
        let params = req.get("params").cloned().unwrap_or_else(|| json!({}));

        // Notifications have no `id` and expect no reply.
        if id.is_none() {
            if method == "notifications/initialized" {
                *self.initialized.lock().await = true;
            }
            return None;
        }
        let req_id = id.unwrap_or(Value::Null);

        let resp = match method {
            "initialize" => self.handle_initialize(req_id, &params),
            "ping" => json_rpc_result(req_id, json!({})),
            "tools/list" => json_rpc_result(req_id, json!({ "tools": Self::tool_definitions() })),
            "tools/call" => self.handle_tools_call(req_id, &params).await,
            "prompts/list" => json_rpc_result(
                req_id,
                json!({
                    "prompts": [{
                        "name": SETUP_GUIDE_PROMPT_NAME,
                        "description": "Dictator v1 BotFather Setup Playbook & Security Boundaries"
                    }]
                }),
            ),
            "prompts/get" => {
                let name = params.get("name").and_then(Value::as_str).unwrap_or("");
                if name == SETUP_GUIDE_PROMPT_NAME {
                    json_rpc_result(
                        req_id,
                        json!({
                            "description": "Dictator Setup Playbook",
                            "messages": [{
                                "role": "user",
                                "content": {
                                    "type": "text",
                                    "text": SETUP_GUIDE_MARKDOWN
                                }
                            }]
                        }),
                    )
                } else {
                    json_rpc_error(req_id, -32602, &format!("unknown prompt '{name}'"))
                }
            }
            "resources/list" => json_rpc_result(
                req_id,
                json!({
                    "resources": [{
                        "uri": SETUP_GUIDE_RESOURCE_URI,
                        "name": "Dictator Setup Playbook",
                        "mimeType": "text/markdown"
                    }]
                }),
            ),
            "resources/read" => {
                let uri = params.get("uri").and_then(Value::as_str).unwrap_or("");
                if uri == SETUP_GUIDE_RESOURCE_URI {
                    json_rpc_result(
                        req_id,
                        json!({
                            "contents": [{
                                "uri": SETUP_GUIDE_RESOURCE_URI,
                                "mimeType": "text/markdown",
                                "text": SETUP_GUIDE_MARKDOWN
                            }]
                        }),
                    )
                } else {
                    json_rpc_error(req_id, -32602, &format!("unknown resource '{uri}'"))
                }
            }
            other => json_rpc_error(req_id, -32601, &format!("method not found: {other}")),
        };
        Some(resp)
    }

    fn handle_initialize(&self, req_id: Value, params: &Value) -> Value {
        let requested = params
            .get("protocolVersion")
            .and_then(Value::as_str)
            .unwrap_or("2025-06-18");
        let negotiated = if MCP_SUPPORTED_PROTOCOL_VERSIONS.contains(&requested) {
            requested
        } else {
            "2025-06-18"
        };
        json_rpc_result(
            req_id,
            json!({
                "protocolVersion": negotiated,
                "capabilities": {
                    "tools": { "listChanged": false },
                    "prompts": { "listChanged": false },
                    "resources": { "subscribe": false, "listChanged": false }
                },
                "serverInfo": {
                    "name": "dictator-liberated-setup-helper",
                    "version": env!("CARGO_PKG_VERSION")
                }
            }),
        )
    }

    async fn handle_tools_call(&self, req_id: Value, params: &Value) -> Value {
        let Some(name) = params.get("name").and_then(Value::as_str) else {
            return json_rpc_error(req_id, -32602, "missing tool name");
        };
        let args = params
            .get("arguments")
            .cloned()
            .unwrap_or_else(|| json!({}));

        // Explicit peer-tier isolation check for disallowed action families invoked via MCP.
        if is_disallowed_privileged_tool_name(name) {
            let err = SetupHelperError::SecurityRefusal(format!(
                "tool '{name}' is outside setup-helper peer tier (HTTP 403); only the 11 authorized setup tools are permitted"
            ));
            return json_rpc_result(req_id, mcp_error_tool_result(&err));
        }

        let res: SetupResult<Value> = match name {
            "dictator_liberated_setup_doctor" => {
                let offline = args
                    .get("offline")
                    .and_then(Value::as_bool)
                    .unwrap_or(false);
                self.service.doctor(offline).await.and_then(|r| {
                    serde_json::to_value(r)
                        .map_err(|e| SetupHelperError::OperationFailed(e.to_string()))
                })
            }
            "dictator_liberated_setup_status" => self.service.status().await,
            "dictator_liberated_setup_launch" => {
                let timeout = args
                    .get("timeout_secs")
                    .and_then(Value::as_u64)
                    .unwrap_or(60);
                self.service.launch(timeout).await
            }
            "dictator_liberated_setup_provision" => {
                let force = args.get("force").and_then(Value::as_bool).unwrap_or(false);
                self.service.provision(force).await
            }
            "dictator_liberated_setup_provider" => {
                let Some(provider) = args.get("provider").and_then(Value::as_str) else {
                    return json_rpc_error(req_id, -32602, "missing required argument 'provider'");
                };
                if args.get("api_key").is_some() {
                    let err = SetupHelperError::SecurityRefusal(
                        "passing raw 'api_key' in MCP arguments is forbidden; pass 'api_key_env' naming a host environment variable".into(),
                    );
                    return json_rpc_result(req_id, mcp_error_tool_result(&err));
                }
                let model = args.get("model").and_then(Value::as_str);
                let base_url = args.get("base_url").and_then(Value::as_str);
                let api_key_owned = args
                    .get("api_key_env")
                    .and_then(Value::as_str)
                    .and_then(|var| (self.env_lookup)(var));
                self.service
                    .set_provider(provider, model, base_url, api_key_owned.as_deref())
                    .await
            }
            "dictator_liberated_setup_chatgpt_signin" => {
                let model = args.get("model").and_then(Value::as_str);
                self.service.chatgpt_signin(model).await
            }
            "dictator_liberated_setup_connect" => self.service.connect().await,
            "dictator_liberated_setup_open" => {
                let Some(target) = args.get("target").and_then(Value::as_str) else {
                    return json_rpc_error(req_id, -32602, "missing required argument 'target'");
                };
                self.service.open_target(target).await
            }
            "dictator_liberated_setup_install_plugin" => {
                let Some(plugin_id) = args.get("plugin_id").and_then(Value::as_str) else {
                    return json_rpc_error(req_id, -32602, "missing required argument 'plugin_id'");
                };
                self.service.install_plugin(plugin_id).await
            }
            "dictator_liberated_setup_preferences" => {
                let prefs: SetupPreferencesUpdate = match serde_json::from_value(args) {
                    Ok(p) => p,
                    Err(e) => {
                        return json_rpc_error(
                            req_id,
                            -32602,
                            &format!("invalid preferences arguments: {e}"),
                        );
                    }
                };
                self.service.set_preferences(&prefs).await
            }
            "dictator_liberated_setup_guide" => Ok(self.service.guide()),
            other => {
                return json_rpc_error(req_id, -32602, &format!("unknown tool '{other}'"));
            }
        };

        let result_val = match res {
            Ok(payload) => mcp_ok_tool_result(&payload),
            Err(err) => mcp_error_tool_result(&err),
        };
        json_rpc_result(req_id, result_val)
    }

    pub async fn run_stdio_loop<R, W>(&self, input: R, mut output: W) -> std::io::Result<()>
    where
        R: AsyncRead + Unpin,
        W: AsyncWrite + Unpin,
    {
        let mut reader = BufReader::new(input);
        let mut line = String::new();
        loop {
            line.clear();
            let n = reader.read_line(&mut line).await?;
            if n == 0 {
                break;
            }
            let trimmed = line.trim();
            if trimmed.is_empty() {
                continue;
            }
            if let Some(resp) = self.handle_json_line(trimmed).await {
                let encoded = serde_json::to_string(&resp)
                    .map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidData, e))?;
                output.write_all(encoded.as_bytes()).await?;
                output.write_all(b"\n").await?;
                output.flush().await?;
            }
        }
        Ok(())
    }
}

fn is_disallowed_privileged_tool_name(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    lower.contains("send_message")
        || lower.contains("telegram_action")
        || lower.contains("approve_pairing")
        || lower.contains("permissions")
        || lower.contains("hooks")
        || lower.contains("addons_draft")
        || lower.contains("credentials")
        || lower.contains("disconnect")
}

fn mcp_ok_tool_result(payload: &Value) -> Value {
    let text = serde_json::to_string_pretty(payload).unwrap_or_else(|_| "{}".into());
    json!({
        "content": [{
            "type": "text",
            "text": text
        }],
        "structuredContent": payload,
        "isError": false
    })
}

fn mcp_error_tool_result(err: &SetupHelperError) -> Value {
    let payload = json!({
        "ok": false,
        "code": err.code_str(),
        "exit_code": err.exit_code() as u8,
        "http_status": err.http_status(),
        "error": err.to_string(),
        "hint": match err {
            SetupHelperError::MainAppNotRunning(_) => "Launch Dictator first (`dictator_liberated_setup_launch`) or pass `offline: true` to `dictator_liberated_setup_doctor`.",
            SetupHelperError::SecurityRefusal(_) => "Refused by setup-helper HTTP 403 peer-tier isolation boundary; human action in Dictator UI is required.",
            SetupHelperError::UsageError(_) => "Check tool arguments and schema constraints.",
            SetupHelperError::OperationFailed(_) => "Inspect Dictator diagnostics/activity logs for details.",
        }
    });
    let text = serde_json::to_string_pretty(&payload).unwrap_or_else(|_| "{}".into());
    json!({
        "content": [{
            "type": "text",
            "text": text
        }],
        "structuredContent": payload,
        "isError": true
    })
}

fn json_rpc_result(id: Value, result: Value) -> Value {
    json!({
        "jsonrpc": "2.0",
        "id": id,
        "result": result
    })
}

fn json_rpc_error(id: Value, code: i32, message: &str) -> Value {
    json!({
        "jsonrpc": "2.0",
        "id": id,
        "error": {
            "code": code,
            "message": message
        }
    })
}

/// Resolves default `StorageRoots` (respecting debug-only `DICTATOR_LIBERATED_HOME` via `StorageRoots::resolve`).
#[must_use]
pub fn default_setup_roots(home_override: Option<&Path>) -> StorageRoots {
    let base = if let Some(h) = home_override {
        h.to_path_buf()
    } else {
        std::env::var_os("HOME")
            .or_else(|| std::env::var_os("USERPROFILE"))
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from("."))
            .join(".dictator-liberated")
    };
    StorageRoots::resolve(&base, None)
}

#[cfg(test)]
mod tests {
    use super::*;
    use async_trait::async_trait;
    use dictator_liberated_core::ipc_server::PeerAuthSettings;
    use dictator_liberated_core::persistence::PersistenceManager;
    use dictator_liberated_platform_common::{PeerTrustVerifier, PeerVerdict, PlatformResult};
    use std::sync::atomic::{AtomicUsize, Ordering};
    use tokio::io::duplex;

    struct SetupPeerTrust;

    #[async_trait]
    impl PeerTrustVerifier for SetupPeerTrust {
        async fn verify_ipc_peer(&self, cred: &PeerCredential) -> PlatformResult<PeerVerdict> {
            match cred.pid {
                100 => Ok(PeerVerdict::Setup),
                200 => Ok(PeerVerdict::Trusted),
                _ => Ok(PeerVerdict::Stranger),
            }
        }
    }

    struct MockLauncher {
        calls: AtomicUsize,
        should_fail: bool,
    }

    #[async_trait]
    impl AppLauncher for MockLauncher {
        async fn launch_main_app(&self) -> SetupResult<()> {
            self.calls.fetch_add(1, Ordering::SeqCst);
            if self.should_fail {
                Err(SetupHelperError::OperationFailed("spawn failed".into()))
            } else {
                Ok(())
            }
        }
    }

    struct OfflineThenOnlineIpc {
        attempts: AtomicUsize,
        online_after: usize,
    }

    #[async_trait]
    impl SetupIpcClient for OfflineThenOnlineIpc {
        async fn send_raw(
            &self,
            method: &str,
            path: &str,
            _body: Option<Value>,
        ) -> SetupResult<IpcHttpResponse> {
            let n = self.attempts.fetch_add(1, Ordering::SeqCst) + 1;
            if n < self.online_after {
                return Err(SetupHelperError::MainAppNotRunning("offline".into()));
            }
            if method == "GET" && path == "/v1/status" {
                return Ok(IpcHttpResponse {
                    status: 200,
                    headers: BTreeMap::new(),
                    body: serde_json::to_vec(&json!({
                        "ok": true,
                        "ready": true,
                        "telegram_transport": "BotFatherV1"
                    }))
                    .unwrap(),
                });
            }
            Ok(IpcHttpResponse {
                status: 404,
                headers: BTreeMap::new(),
                body: b"{}".to_vec(),
            })
        }
    }

    fn make_setup_service(
        dir: &Path,
        pid: u32,
        cfg: HarnessConfig,
    ) -> (Arc<SetupHelperService>, Arc<LocalIpcServer>) {
        let platform = Arc::new(MockPlatformBundle::new());
        let persistence = Arc::new(PersistenceManager::new(platform.atomic_fs()));
        let server = Arc::new(LocalIpcServer::new(
            Arc::new(SetupPeerTrust),
            persistence,
            dir.join("setup_open_backoff.json"),
            PeerAuthSettings::default(),
        ));
        let peer = PeerCredential {
            pid,
            uid: Some(1000),
            gid: Some(1000),
            exe_path: Some(PathBuf::from("/app/dictator-liberated-setup-helper")),
            token_bytes: vec![],
        };
        let ipc = Arc::new(InProcessSetupIpcClient::new(
            Arc::clone(&server),
            peer,
            Arc::new(Mutex::new(cfg)),
        ));
        let roots = StorageRoots::resolve(dir, None);
        let launcher = Arc::new(MockLauncher {
            calls: AtomicUsize::new(0),
            should_fail: false,
        });
        let svc = Arc::new(
            SetupHelperService::new(ipc, launcher, platform, roots)
                .with_poll_interval(Duration::from_millis(5)),
        );
        (svc, server)
    }

    #[tokio::test]
    async fn mcp_exposes_all_11_tools_and_negotiates_protocol_versions() {
        let tmp = tempfile::tempdir().unwrap();
        let (svc, _) = make_setup_service(tmp.path(), 100, HarnessConfig::default());
        let server = McpServer::new(svc);

        for ver in MCP_SUPPORTED_PROTOCOL_VERSIONS {
            let init = server
                .handle_json_line(
                    &json!({
                        "jsonrpc": "2.0",
                        "id": 1,
                        "method": "initialize",
                        "params": { "protocolVersion": ver }
                    })
                    .to_string(),
                )
                .await
                .unwrap();
            assert_eq!(init["result"]["protocolVersion"], ver);
        }

        let list = server
            .handle_json_line(
                &json!({"jsonrpc": "2.0", "id": 2, "method": "tools/list"}).to_string(),
            )
            .await
            .unwrap();
        let tools = list["result"]["tools"].as_array().unwrap();
        assert_eq!(tools.len(), MCP_TOOL_COUNT);

        let names: Vec<&str> = tools.iter().filter_map(|t| t["name"].as_str()).collect();
        for expected in [
            "dictator_liberated_setup_doctor",
            "dictator_liberated_setup_status",
            "dictator_liberated_setup_launch",
            "dictator_liberated_setup_provision",
            "dictator_liberated_setup_provider",
            "dictator_liberated_setup_chatgpt_signin",
            "dictator_liberated_setup_connect",
            "dictator_liberated_setup_open",
            "dictator_liberated_setup_install_plugin",
            "dictator_liberated_setup_preferences",
            "dictator_liberated_setup_guide",
        ] {
            assert!(names.contains(&expected), "missing MCP tool {expected}");
        }

        // Prompts and resources
        let prompt = server
            .handle_json_line(
                &json!({"jsonrpc": "2.0", "id": 3, "method": "prompts/get", "params": {"name": SETUP_GUIDE_PROMPT_NAME}})
                    .to_string(),
            )
            .await
            .unwrap();
        assert!(prompt["result"]["messages"][0]["content"]["text"]
            .as_str()
            .unwrap()
            .contains("BotFatherTransport"));

        let res = server
            .handle_json_line(
                &json!({"jsonrpc": "2.0", "id": 4, "method": "resources/read", "params": {"uri": SETUP_GUIDE_RESOURCE_URI}})
                    .to_string(),
            )
            .await
            .unwrap();
        assert!(res["result"]["contents"][0]["text"]
            .as_str()
            .unwrap()
            .contains("HTTP 403"));
    }

    #[tokio::test]
    async fn mcp_calls_all_11_tools_and_enforces_http_403_peer_isolation() {
        let tmp = tempfile::tempdir().unwrap();
        let cfg = HarnessConfig {
            provider_configured: false,
            ..HarnessConfig::default()
        };
        let (svc, server) = make_setup_service(tmp.path(), 100, cfg);
        let mcp = McpServer::new(Arc::clone(&svc)).with_env_lookup(Arc::new(|k| {
            if k == "TEST_OPENROUTER_KEY" {
                Some("sk-or-v1-test-key-123456".into())
            } else {
                None
            }
        }));

        // 1. status
        let r1 = mcp
            .handle_json_line(
                &json!({"jsonrpc":"2.0","id":1,"method":"tools/call","params":{"name":"dictator_liberated_setup_status","arguments":{}}}).to_string(),
            )
            .await
            .unwrap();
        assert_eq!(r1["result"]["isError"], false);
        assert_eq!(
            r1["result"]["structuredContent"]["telegram_transport"],
            "BotFatherV1"
        );

        // 2. doctor
        let r2 = mcp
            .handle_json_line(
                &json!({"jsonrpc":"2.0","id":2,"method":"tools/call","params":{"name":"dictator_liberated_setup_doctor","arguments":{}}}).to_string(),
            )
            .await
            .unwrap();
        assert_eq!(r2["result"]["isError"], false);
        assert_eq!(
            r2["result"]["structuredContent"]["categories"]
                .as_array()
                .unwrap()
                .len(),
            14
        );
        assert_eq!(
            r2["result"]["structuredContent"]["desktop_client_ipc_in_v1"],
            false
        );

        // 3. launch (already running via in-process IPC)
        let r3 = mcp
            .handle_json_line(
                &json!({"jsonrpc":"2.0","id":3,"method":"tools/call","params":{"name":"dictator_liberated_setup_launch","arguments":{"timeout_secs":5}}}).to_string(),
            )
            .await
            .unwrap();
        assert_eq!(r3["result"]["isError"], false);

        // 4. provision
        let r4 = mcp
            .handle_json_line(
                &json!({"jsonrpc":"2.0","id":4,"method":"tools/call","params":{"name":"dictator_liberated_setup_provision","arguments":{"force":false}}}).to_string(),
            )
            .await
            .unwrap();
        assert_eq!(r4["result"]["isError"], false);

        // 5. provider (valid via env var)
        let r5 = mcp
            .handle_json_line(
                &json!({"jsonrpc":"2.0","id":5,"method":"tools/call","params":{"name":"dictator_liberated_setup_provider","arguments":{"provider":"openrouter","api_key_env":"TEST_OPENROUTER_KEY"}}}).to_string(),
            )
            .await
            .unwrap();
        assert_eq!(r5["result"]["isError"], false);

        // 6. chatgpt signin
        let r6 = mcp
            .handle_json_line(
                &json!({"jsonrpc":"2.0","id":6,"method":"tools/call","params":{"name":"dictator_liberated_setup_chatgpt_signin","arguments":{}}}).to_string(),
            )
            .await
            .unwrap();
        assert_eq!(r6["result"]["isError"], false);

        // 7. connect
        let r7 = mcp
            .handle_json_line(
                &json!({"jsonrpc":"2.0","id":7,"method":"tools/call","params":{"name":"dictator_liberated_setup_connect","arguments":{}}}).to_string(),
            )
            .await
            .unwrap();
        assert_eq!(r7["result"]["isError"], false);

        // 8. open
        let r8 = mcp
            .handle_json_line(
                &json!({"jsonrpc":"2.0","id":8,"method":"tools/call","params":{"name":"dictator_liberated_setup_open","arguments":{"target":"telegram"}}}).to_string(),
            )
            .await
            .unwrap();
        assert_eq!(r8["result"]["isError"], false);

        // 9. install plugin
        let r9 = mcp
            .handle_json_line(
                &json!({"jsonrpc":"2.0","id":9,"method":"tools/call","params":{"name":"dictator_liberated_setup_install_plugin","arguments":{"plugin_id":"whisper"}}}).to_string(),
            )
            .await
            .unwrap();
        assert_eq!(r9["result"]["isError"], false);

        // 10. preferences (safe enable)
        let r10 = mcp
            .handle_json_line(
                &json!({"jsonrpc":"2.0","id":10,"method":"tools/call","params":{"name":"dictator_liberated_setup_preferences","arguments":{"tray_only":true,"auto_update_agent":true}}}).to_string(),
            )
            .await
            .unwrap();
        assert_eq!(r10["result"]["isError"], false);

        // 11. guide
        let r11 = mcp
            .handle_json_line(
                &json!({"jsonrpc":"2.0","id":11,"method":"tools/call","params":{"name":"dictator_liberated_setup_guide","arguments":{}}}).to_string(),
            )
            .await
            .unwrap();
        assert_eq!(r11["result"]["isError"], false);

        // HTTP 403 peer-tier boundary checks:
        // a) Disabling auto_update_agent -> SecurityRefusal (HTTP 403 -> exit code 4)
        let refused_prefs = mcp
            .handle_json_line(
                &json!({"jsonrpc":"2.0","id":12,"method":"tools/call","params":{"name":"dictator_liberated_setup_preferences","arguments":{"auto_update_agent":false}}}).to_string(),
            )
            .await
            .unwrap();
        assert_eq!(refused_prefs["result"]["isError"], true);
        assert_eq!(
            refused_prefs["result"]["structuredContent"]["code"],
            "SecurityRefusal"
        );
        assert_eq!(
            refused_prefs["result"]["structuredContent"]["http_status"],
            403
        );
        assert_eq!(refused_prefs["result"]["structuredContent"]["exit_code"], 4);

        // b) Custom provider endpoint -> SecurityRefusal (HTTP 403 -> exit code 4)
        let refused_custom = mcp
            .handle_json_line(
                &json!({"jsonrpc":"2.0","id":13,"method":"tools/call","params":{"name":"dictator_liberated_setup_provider","arguments":{"provider":"custom","base_url":"https://example.com"}}}).to_string(),
            )
            .await
            .unwrap();
        assert_eq!(refused_custom["result"]["isError"], true);
        assert_eq!(
            refused_custom["result"]["structuredContent"]["exit_code"],
            4
        );

        // c) Disallowed privileged tool -> SecurityRefusal (HTTP 403 -> exit code 4)
        let refused_priv = mcp
            .handle_json_line(
                &json!({"jsonrpc":"2.0","id":14,"method":"tools/call","params":{"name":"dictator_liberated_permissions_override","arguments":{}}}).to_string(),
            )
            .await
            .unwrap();
        assert_eq!(refused_priv["result"]["isError"], true);
        assert_eq!(
            refused_priv["result"]["structuredContent"]["http_status"],
            403
        );
        assert_eq!(refused_priv["result"]["structuredContent"]["exit_code"], 4);

        // d) Direct disallowed IPC route blocked both locally and on LocalIpcServer with PeerVerdict::Setup
        let route_err = svc
            .attempt_ipc_route("POST", "/v1/message", Some(json!({"text": "hi"})))
            .await
            .unwrap_err();
        assert_eq!(route_err.exit_code(), SetupHelperExit::SecurityRefusal);

        // e) Verify LocalIpcServer itself returns HTTP 403 when PeerVerdict::Setup hits /v1/message
        let direct_server_resp = server
            .handle_request(
                &IpcRequest {
                    method: "POST".into(),
                    path: "/v1/message".into(),
                    query: BTreeMap::new(),
                    body: b"{}".to_vec(),
                    peer: PeerCredential {
                        pid: 100,
                        uid: Some(1000),
                        gid: Some(1000),
                        exe_path: None,
                        token_bytes: vec![],
                    },
                },
                &HarnessConfig::default(),
                Utc::now(),
            )
            .await;
        assert_eq!(direct_server_resp.status, 403);
    }

    #[tokio::test]
    async fn mcp_maps_main_app_not_running_to_exit_code_3_and_launches_with_polling() {
        let tmp = tempfile::tempdir().unwrap();
        let roots = StorageRoots::resolve(tmp.path(), None);
        let offline_ipc = Arc::new(UnixSocketIpcClient::new(tmp.path().join("missing.sock")));
        let launcher = Arc::new(MockLauncher {
            calls: AtomicUsize::new(0),
            should_fail: false,
        });
        let svc = Arc::new(SetupHelperService::new(
            offline_ipc,
            launcher,
            Arc::new(MockPlatformBundle::new()),
            roots.clone(),
        ));
        let mcp = McpServer::new(Arc::clone(&svc));

        let resp = mcp
            .handle_json_line(
                &json!({"jsonrpc":"2.0","id":1,"method":"tools/call","params":{"name":"dictator_liberated_setup_status","arguments":{}}}).to_string(),
            )
            .await
            .unwrap();
        assert_eq!(resp["result"]["isError"], true);
        assert_eq!(
            resp["result"]["structuredContent"]["code"],
            "MainAppNotRunning"
        );
        assert_eq!(resp["result"]["structuredContent"]["exit_code"], 3);

        // Offline doctor succeeds even when main app is not running
        let offline_doc = mcp
            .handle_json_line(
                &json!({"jsonrpc":"2.0","id":2,"method":"tools/call","params":{"name":"dictator_liberated_setup_doctor","arguments":{"offline":true}}}).to_string(),
            )
            .await
            .unwrap();
        assert_eq!(offline_doc["result"]["isError"], false);
        assert_eq!(
            offline_doc["result"]["structuredContent"]["categories"]
                .as_array()
                .unwrap()
                .len(),
            14
        );

        // Launch polling succeeds when main app becomes responsive after 3 polls
        let flaky_ipc = Arc::new(OfflineThenOnlineIpc {
            attempts: AtomicUsize::new(0),
            online_after: 3,
        });
        let launcher2 = Arc::new(MockLauncher {
            calls: AtomicUsize::new(0),
            should_fail: false,
        });
        let svc2 = SetupHelperService::new(
            flaky_ipc,
            Arc::clone(&launcher2) as Arc<dyn AppLauncher>,
            Arc::new(MockPlatformBundle::new()),
            roots,
        )
        .with_poll_interval(Duration::from_millis(2));
        let launched = svc2.launch(5).await.unwrap();
        assert_eq!(launched["ok"], true);
        assert_eq!(launched["already_running"], false);
        assert_eq!(launcher2.calls.load(Ordering::SeqCst), 1);
    }

    #[tokio::test]
    async fn stdio_loop_handles_ping_and_initialize_over_duplex_streams() {
        let tmp = tempfile::tempdir().unwrap();
        let (svc, _) = make_setup_service(tmp.path(), 100, HarnessConfig::default());
        let mcp = McpServer::new(svc);

        let (mut client_w, server_r) = duplex(4096);
        let (server_w, mut client_r) = duplex(4096);

        let handle = tokio::spawn(async move { mcp.run_stdio_loop(server_r, server_w).await });

        client_w
            .write_all(b"{\"jsonrpc\":\"2.0\",\"id\":1,\"method\":\"initialize\",\"params\":{\"protocolVersion\":\"2024-11-05\"}}\n")
            .await
            .unwrap();
        client_w
            .write_all(b"{\"jsonrpc\":\"2.0\",\"method\":\"notifications/initialized\"}\n")
            .await
            .unwrap();
        client_w
            .write_all(b"{\"jsonrpc\":\"2.0\",\"id\":2,\"method\":\"ping\"}\n")
            .await
            .unwrap();
        client_w.shutdown().await.unwrap();

        let mut out = String::new();
        client_r.read_to_string(&mut out).await.unwrap();
        handle.await.unwrap().unwrap();

        let lines: Vec<&str> = out.lines().collect();
        assert_eq!(lines.len(), 2);
        let v1: Value = serde_json::from_str(lines[0]).unwrap();
        let v2: Value = serde_json::from_str(lines[1]).unwrap();
        assert_eq!(v1["result"]["protocolVersion"], "2024-11-05");
        assert_eq!(v2["id"], 2);
    }

    #[tokio::test]
    async fn http1_response_parser_supports_content_length_and_chunked() {
        let raw_cl = b"HTTP/1.1 200 OK\r\nContent-Length: 11\r\n\r\n{\"ok\":true}";
        let mut slice_cl: &[u8] = raw_cl;
        let resp_cl = read_http1_response(&mut slice_cl).await.unwrap();
        assert_eq!(resp_cl.status, 200);
        assert_eq!(resp_cl.json_value()["ok"], true);

        let raw_chunked =
            b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n5\r\n{\"ok\"\r\n6\r\n:true}\r\n0\r\n\r\n";
        let mut slice_ch: &[u8] = raw_chunked;
        let resp_ch = read_http1_response(&mut slice_ch).await.unwrap();
        assert_eq!(resp_ch.status, 200);
        assert_eq!(resp_ch.json_value()["ok"], true);

        // Embedded "0\r\n\r\n" inside chunk payload must not cause premature truncation.
        let embedded = b"hello\r\n0\r\n\r\nworld";
        let raw_embedded = format!(
            "HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n{:x}\r\n",
            embedded.len()
        );
        let mut wire_embedded = raw_embedded.into_bytes();
        wire_embedded.extend_from_slice(embedded);
        wire_embedded.extend_from_slice(b"\r\n0\r\n\r\n");
        let mut slice_emb: &[u8] = &wire_embedded;
        let resp_emb = read_http1_response(&mut slice_emb).await.unwrap();
        assert_eq!(resp_emb.body, embedded);

        // Oversized Content-Length is rejected immediately.
        let oversized_hdr = format!(
            "HTTP/1.1 200 OK\r\nContent-Length: {}\r\n\r\n",
            MAX_HTTP1_BODY_BYTES + 1
        );
        let mut slice_over: &[u8] = oversized_hdr.as_bytes();
        assert!(read_http1_response(&mut slice_over).await.is_err());
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn unix_socket_ipc_client_parses_chunked_and_403_responses() {
        let tmp = tempfile::tempdir().unwrap();
        let sock_path = tmp.path().join("control.sock");
        let listener = tokio::net::UnixListener::bind(&sock_path).unwrap();

        let server_task = tokio::spawn(async move {
            for idx in 0..2 {
                let (mut stream, _) = listener.accept().await.unwrap();
                let mut req_buf = vec![0_u8; 4096];
                let _ = stream.read(&mut req_buf).await.unwrap();
                if idx == 0 {
                    let payload = r#"{"ok":true,"telegram_transport":"BotFatherV1"}"#;
                    let chunked = format!(
                        "HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n{:x}\r\n{payload}\r\n0\r\n\r\n",
                        payload.len()
                    );
                    stream.write_all(chunked.as_bytes()).await.unwrap();
                } else {
                    stream
                        .write_all(
                            b"HTTP/1.1 403 Forbidden\r\nContent-Length: 27\r\n\r\n{\"error\":\"setup-only scope\"}",
                        )
                        .await
                        .unwrap();
                }
            }
        });

        let client = UnixSocketIpcClient::new(sock_path);
        let ok_resp = client.send_raw("GET", "/v1/status", None).await.unwrap();
        assert_eq!(ok_resp.status, 200);
        assert_eq!(ok_resp.json_value()["telegram_transport"], "BotFatherV1");

        let forbidden_resp = client.send_raw("GET", "/v1/setup", None).await.unwrap();
        assert_eq!(forbidden_resp.status, 403);
        server_task.await.unwrap();
    }

    #[test]
    fn validate_setup_provider_rejects_userinfo_and_non_local_http() {
        for bypass_url in [
            "http://127.0.0.1:80@evil.example.com/v1",
            "http://localhost:11434@evil.example.com/v1",
            "http://@evil.example.com/v1",
            "https://user:pass@api.openai.com/v1",
            "http://127.0.0.1\\@evil.example.com/v1",
            "http://evil.example.com/v1",
            "http://8.8.8.8:11434/v1",
            "http://[::ffff:8.8.8.8]:11434/v1",
            "http://172.32.0.1:11434/v1",
        ] {
            let err = validate_setup_provider("ollama", Some(bypass_url), None).unwrap_err();
            assert!(
                matches!(err, SetupHelperError::SecurityRefusal(_)),
                "expected SecurityRefusal for {bypass_url}, got {err:?}"
            );
            assert_eq!(err.http_status(), Some(403));
            assert_eq!(err.exit_code(), SetupHelperExit::SecurityRefusal);
        }

        for valid_local in [
            "http://127.0.0.1:11434/v1",
            "http://localhost:11434/v1",
            "http://localhost.:11434/v1",
            "http://[::1]:11434/v1",
            "http://192.168.1.50:1234/v1",
            "http://10.0.0.5:11434/v1",
            "http://172.16.0.5:11434/v1",
            "http://ollama.local./v1",
            "https://api.example.com/v1",
        ] {
            assert_eq!(
                validate_setup_provider("ollama", Some(valid_local), None).unwrap(),
                "ollama",
                "expected {valid_local} to be accepted"
            );
        }
    }
}

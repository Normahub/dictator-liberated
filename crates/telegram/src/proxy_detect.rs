//! Cross-platform system & environment proxy detection for Telegram MTProto (`grammers-client`).
//!
//! Supports:
//! - Explicit environment proxies (`DICTATOR_LIBERATED_TELEGRAM_PROXY`, `ALL_PROXY`, `SOCKS5_PROXY`,
//!   `SOCKS_PROXY`, `HTTPS_PROXY`, `HTTP_PROXY`, case-insensitive).
//! - Native Windows System Proxy (`HKCU\Software\Microsoft\Windows\CurrentVersion\Internet Settings`:
//!   `ProxyEnable == 1`, `ProxyServer`) via Win32 `advapi32` FFI (zero subprocesses, zero console flash).
//! - Fast SOCKS5 protocol detection on mixed-port VPN proxies (Clash, Hiddify, Sing-box, v2rayN, Nekoray).
//! - Automatic in-process loopback SOCKS5-to-HTTP-CONNECT bridge when the system proxy speaks HTTP CONNECT only.

use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};
use std::sync::{Arc, Mutex as StdMutex};
#[cfg(target_os = "linux")]
use std::sync::OnceLock;
use std::time::Duration;
#[cfg(target_os = "linux")]
use std::time::Instant;

use base64::engine::general_purpose::STANDARD;
use base64::Engine as _;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio::task::{AbortHandle, JoinHandle};
use url::Url;

const SOCKS5_PROBE_TIMEOUT: Duration = Duration::from_millis(600);
const HTTP_CONNECT_TIMEOUT: Duration = Duration::from_secs(10);

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DetectedProxy {
    /// Direct SOCKS5 proxy URL (`socks5://...`) accepted natively by `grammers-mtsender`.
    Socks5(String),
    /// Proxy specified as HTTP/HTTPS or bare `host:port` (may be mixed HTTP+SOCKS5 or HTTP-only).
    HttpOrMixed {
        host_port: String,
        auth_header: Option<String>,
    },
}

/// Active proxy configuration ready for `grammers_client::InitParams::proxy_url`.
pub struct ResolvedGrammersProxy {
    pub proxy_url: String,
    pub bridge: Option<Arc<HttpConnectToSocks5Bridge>>,
}

/// Lightweight loopback SOCKS5 server forwarding `CONNECT` tunnels over an upstream HTTP `CONNECT` proxy.
pub struct HttpConnectToSocks5Bridge {
    local_addr: SocketAddr,
    password: Arc<String>,
    task: JoinHandle<()>,
    active_tunnels: Arc<StdMutex<Vec<AbortHandle>>>,
}

impl HttpConnectToSocks5Bridge {
    /// Spawns a loopback SOCKS5 bridge on `127.0.0.1:0` forwarding to `upstream_host_port`.
    pub async fn start(
        upstream_host_port: String,
        auth_header: Option<String>,
    ) -> std::io::Result<Self> {
        let listener = TcpListener::bind(("127.0.0.1", 0)).await?;
        let local_addr = listener.local_addr()?;
        let active_tunnels: Arc<StdMutex<Vec<AbortHandle>>> =
            Arc::new(StdMutex::new(Vec::new()));
        let tunnels_for_loop = Arc::clone(&active_tunnels);
        let password = Arc::new(uuid::Uuid::new_v4().simple().to_string());
        let listener_password = Arc::clone(&password);
        let task = tokio::spawn(async move {
            loop {
                let Ok((client_stream, _)) = listener.accept().await else {
                    break;
                };
                let upstream = upstream_host_port.clone();
                let auth = auth_header.clone();
                let password = Arc::clone(&listener_password);
                let tunnel_handle = tokio::spawn(async move {
                    let _ = handle_socks5_to_http_connect(client_stream, &upstream, auth.as_deref(), &password)
                        .await;
                });
                let mut guard = tunnels_for_loop
                    .lock()
                    .unwrap_or_else(|poisoned| poisoned.into_inner());
                guard.retain(|h| !h.is_finished());
                guard.push(tunnel_handle.abort_handle());
            }
        });
        Ok(Self {
            local_addr,
            password,
            task,
            active_tunnels,
        })
    }

    #[must_use]
    pub fn socks5_url(&self) -> String {
        format!("socks5://telegram:{}@{}", self.password, self.local_addr)
    }

    /// Aborts the accept loop and every active forwarded tunnel task immediately so all
    /// underlying TCP sockets are closed without lingering in `CLOSE-WAIT`.
    pub fn abort(&self) {
        self.task.abort();
        let mut guard = self
            .active_tunnels
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        for handle in guard.drain(..) {
            handle.abort();
        }
    }

    #[cfg(test)]
    pub(crate) fn active_tunnel_count(&self) -> usize {
        let mut guard = self
            .active_tunnels
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        guard.retain(|h| !h.is_finished());
        guard.len()
    }
}

impl Drop for HttpConnectToSocks5Bridge {
    fn drop(&mut self) {
        self.abort();
    }
}

async fn authenticate_socks5(client: &mut TcpStream, password: &str) -> std::io::Result<bool> {
    let mut header = [0; 2];
    client.read_exact(&mut header).await?;
    if header[0] != 5 {
        return Ok(false);
    }
    let mut methods = vec![0; usize::from(header[1])];
    client.read_exact(&mut methods).await?;
    if !methods.contains(&2) {
        client.write_all(&[5, 0xff]).await?;
        return Ok(false);
    }
    client.write_all(&[5, 2]).await?;
    client.read_exact(&mut header).await?;
    if header[0] != 1 {
        return Ok(false);
    }
    let mut username = vec![0; usize::from(header[1])];
    client.read_exact(&mut username).await?;
    let length = usize::from(client.read_u8().await?);
    let mut supplied_password = vec![0; length];
    client.read_exact(&mut supplied_password).await?;
    let authenticated = username == b"telegram" && supplied_password == password.as_bytes();
    client.write_all(&[1, u8::from(!authenticated)]).await?;
    Ok(authenticated)
}

async fn handle_socks5_to_http_connect(
    mut client: TcpStream,
    upstream_host_port: &str,
    auth_header: Option<&str>,
    password: &str,
) -> std::io::Result<()> {
    if !tokio::time::timeout(HTTP_CONNECT_TIMEOUT, authenticate_socks5(&mut client, password))
        .await
        .unwrap_or(Ok(false))?
    {
        return Ok(());
    }

    // 2. SOCKS5 CONNECT request
    let mut req = [0u8; 4];
    client.read_exact(&mut req).await?;
    if req[0] != 0x05 || req[1] != 0x01 {
        let _ = client
            .write_all(&[0x05, 0x07, 0x00, 0x01, 0, 0, 0, 0, 0, 0])
            .await;
        return Ok(());
    }

    let target_host = match req[3] {
        0x01 => {
            let mut b = [0u8; 4];
            client.read_exact(&mut b).await?;
            Ipv4Addr::from(b).to_string()
        }
        0x03 => {
            let mut len = [0u8; 1];
            client.read_exact(&mut len).await?;
            let mut domain = vec![0u8; len[0] as usize];
            client.read_exact(&mut domain).await?;
            String::from_utf8_lossy(&domain).into_owned()
        }
        0x04 => {
            let mut b = [0u8; 16];
            client.read_exact(&mut b).await?;
            format!("[{}]", Ipv6Addr::from(b))
        }
        _ => {
            let _ = client
                .write_all(&[0x05, 0x08, 0x00, 0x01, 0, 0, 0, 0, 0, 0])
                .await;
            return Ok(());
        }
    };
    let mut port_buf = [0u8; 2];
    client.read_exact(&mut port_buf).await?;
    let target_port = u16::from_be_bytes(port_buf);
    let authority = format!("{target_host}:{target_port}");

    // 3. Connect to upstream HTTP proxy and issue CONNECT
    let mut upstream = match tokio::time::timeout(
        HTTP_CONNECT_TIMEOUT,
        TcpStream::connect(upstream_host_port),
    )
    .await
    {
        Ok(Ok(s)) => s,
        _ => {
            let _ = client
                .write_all(&[0x05, 0x05, 0x00, 0x01, 0, 0, 0, 0, 0, 0])
                .await;
            return Ok(());
        }
    };

    let mut connect_req = format!(
        "CONNECT {authority} HTTP/1.1\r\nHost: {authority}\r\nProxy-Connection: Keep-Alive\r\n"
    );
    if let Some(auth) = auth_header {
        connect_req.push_str("Proxy-Authorization: ");
        connect_req.push_str(auth);
        connect_req.push_str("\r\n");
    }
    connect_req.push_str("\r\n");

    if upstream.write_all(connect_req.as_bytes()).await.is_err() {
        let _ = client
            .write_all(&[0x05, 0x01, 0x00, 0x01, 0, 0, 0, 0, 0, 0])
            .await;
        return Ok(());
    }

    // Read HTTP response headers up to \r\n\r\n (bounded to 8 KiB)
    let mut resp_buf = Vec::with_capacity(256);
    let mut byte = [0u8; 1];
    let header_ok = tokio::time::timeout(HTTP_CONNECT_TIMEOUT, async {
        while resp_buf.len() < 8192 {
            let n = upstream.read(&mut byte).await?;
            if n == 0 {
                return Ok::<bool, std::io::Error>(false);
            }
            resp_buf.push(byte[0]);
            if resp_buf.ends_with(b"\r\n\r\n") {
                return Ok(true);
            }
        }
        Ok(false)
    })
    .await;

    let status_ok = matches!(header_ok, Ok(Ok(true))) && {
        let head = String::from_utf8_lossy(&resp_buf);
        let first_line = head.lines().next().unwrap_or("");
        first_line
            .split_whitespace()
            .nth(1)
            .is_some_and(|code| code == "200")
    };

    if !status_ok {
        let _ = client
            .write_all(&[0x05, 0x05, 0x00, 0x01, 0, 0, 0, 0, 0, 0])
            .await;
        return Ok(());
    }

    // 4. Reply SOCKS5 success and tunnel bidirectionally
    client
        .write_all(&[0x05, 0x00, 0x00, 0x01, 0, 0, 0, 0, 0, 0])
        .await?;
    let _ = tokio::io::copy_bidirectional(&mut client, &mut upstream).await;
    Ok(())
}

/// Parses a single proxy URL or bare `host:port` string.
#[must_use]
pub fn parse_proxy_value(raw: &str) -> Option<DetectedProxy> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }

    if trimmed.contains("://") {
        let parsed = Url::parse(trimmed).ok()?;
        let scheme = parsed.scheme().to_ascii_lowercase();
        let host = parsed.host_str()?.trim();
        let port = parsed.port()?;
        let host_port = if host.contains(':') && !host.starts_with('[') {
            format!("[{host}]:{port}")
        } else {
            format!("{host}:{port}")
        };

        if scheme == "socks5" || scheme == "socks5h" || scheme == "socks" {
            let mut normalized = parsed;
            let _ = normalized.set_scheme("socks5");
            return Some(DetectedProxy::Socks5(normalized.to_string()));
        }
        if scheme == "http" || scheme == "https" {
            let auth_header = if !parsed.username().is_empty() {
                let creds = format!("{}:{}", parsed.username(), parsed.password().unwrap_or(""));
                Some(format!("Basic {}", STANDARD.encode(creds.as_bytes())))
            } else {
                None
            };
            return Some(DetectedProxy::HttpOrMixed {
                host_port,
                auth_header,
            });
        }
        return None;
    }

    // Bare host:port (e.g. "127.0.0.1:7890" or "[::1]:7890")
    let test_url = Url::parse(&format!("http://{trimmed}")).ok()?;
    let host = test_url.host_str()?.trim();
    let port = test_url.port()?;
    let host_port = if host.contains(':') && !host.starts_with('[') {
        format!("[{host}]:{port}")
    } else {
        format!("{host}:{port}")
    };
    Some(DetectedProxy::HttpOrMixed {
        host_port,
        auth_header: None,
    })
}

/// Parses Windows `Internet Settings\ProxyServer` string, which can be either:
/// - Bare `host:port` (e.g. `127.0.0.1:7890` — common for Clash, Hiddify, Sing-box, v2rayN)
/// - Semicolon-delimited per-protocol list (`http=127.0.0.1:10809;https=127.0.0.1:10809;socks=127.0.0.1:10808`)
#[must_use]
pub fn parse_windows_proxy_server(raw: &str) -> Option<DetectedProxy> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }

    if !trimmed.contains('=') {
        return parse_proxy_value(trimmed);
    }

    let mut socks_candidate: Option<String> = None;
    let mut https_candidate: Option<String> = None;
    let mut http_candidate: Option<String> = None;

    for part in trimmed.split(';') {
        let entry = part.trim();
        let Some((proto, addr)) = entry.split_once('=') else {
            continue;
        };
        let proto = proto.trim().to_ascii_lowercase();
        let addr = addr.trim();
        if addr.is_empty() {
            continue;
        }
        match proto.as_str() {
            "socks" | "socks5" => {
                if socks_candidate.is_none() {
                    socks_candidate = Some(addr.to_string());
                }
            }
            "https" => {
                if https_candidate.is_none() {
                    https_candidate = Some(addr.to_string());
                }
            }
            "http" => {
                if http_candidate.is_none() {
                    http_candidate = Some(addr.to_string());
                }
            }
            _ => {}
        }
    }

    if let Some(socks) = socks_candidate {
        let url_str = if socks.contains("://") {
            socks
        } else {
            format!("socks5://{socks}")
        };
        if let Some(parsed) = parse_proxy_value(&url_str) {
            return Some(parsed);
        }
    }
    if let Some(https) = https_candidate {
        if let Some(parsed) = parse_proxy_value(&https) {
            return Some(parsed);
        }
    }
    if let Some(http) = http_candidate {
        if let Some(parsed) = parse_proxy_value(&http) {
            return Some(parsed);
        }
    }
    None
}

/// Parses a local PAC script body for `SOCKS5 host:port`, `SOCKS host:port`, or `PROXY host:port`.
#[must_use]
pub fn parse_pac_proxy_directive(pac_body: &str) -> Option<DetectedProxy> {
    let mut http_candidate: Option<DetectedProxy> = None;
    for raw_seg in pac_body.split([';', '"', '\'', '\n', '\r']) {
        let seg = raw_seg.trim();
        let mut parts = seg.split_whitespace();
        let Some(kind) = parts.next() else {
            continue;
        };
        let Some(addr) = parts.next() else {
            continue;
        };
        let kind_upper = kind.to_ascii_uppercase();
        if kind_upper == "SOCKS5" || kind_upper == "SOCKS" {
            let candidate = if addr.contains("://") {
                addr.to_string()
            } else {
                format!("socks5://{addr}")
            };
            if let Some(p) = parse_proxy_value(&candidate) {
                return Some(p);
            }
        } else if (kind_upper == "PROXY" || kind_upper == "HTTPS") && http_candidate.is_none() {
            http_candidate = parse_proxy_value(addr);
        }
    }
    http_candidate
}

#[cfg(target_os = "windows")]
fn read_windows_system_proxy() -> (Option<DetectedProxy>, Option<String>) {
    use std::ffi::OsStr;
    use std::os::windows::ffi::OsStrExt;

    const HKEY_CURRENT_USER: isize = -2_147_483_647_isize; // 0x80000001
    const KEY_READ: u32 = 0x20019;
    const REG_DWORD: u32 = 4;
    const REG_SZ: u32 = 1;
    const REG_EXPAND_SZ: u32 = 2;

    #[link(name = "advapi32")]
    extern "system" {
        fn RegOpenKeyExW(
            hkey: isize,
            lp_sub_key: *const u16,
            ul_options: u32,
            sam_desired: u32,
            phk_result: *mut isize,
        ) -> i32;
        fn RegQueryValueExW(
            hkey: isize,
            lp_value_name: *const u16,
            lp_reserved: *mut u32,
            lp_type: *mut u32,
            lp_data: *mut u8,
            lpcb_data: *mut u32,
        ) -> i32;
        fn RegCloseKey(hkey: isize) -> i32;
    }

    fn to_wide(s: &str) -> Vec<u16> {
        OsStr::new(s).encode_wide().chain(Some(0)).collect()
    }

    fn query_reg_sz(hkey: isize, value_name: &str) -> Option<String> {
        let name = to_wide(value_name);
        let mut srv_type: u32 = 0;
        let mut srv_bytes: u32 = 0;
        let rc_sz = unsafe {
            RegQueryValueExW(
                hkey,
                name.as_ptr(),
                std::ptr::null_mut(),
                &raw mut srv_type,
                std::ptr::null_mut(),
                &raw mut srv_bytes,
            )
        };
        if rc_sz != 0
            || srv_bytes == 0
            || srv_bytes > 8192
            || (srv_type != REG_SZ && srv_type != REG_EXPAND_SZ)
        {
            return None;
        }
        let mut buf = vec![0u16; (srv_bytes as usize).div_ceil(2)];
        let rc_val = unsafe {
            RegQueryValueExW(
                hkey,
                name.as_ptr(),
                std::ptr::null_mut(),
                &raw mut srv_type,
                buf.as_mut_ptr().cast::<u8>(),
                &raw mut srv_bytes,
            )
        };
        if rc_val != 0 {
            return None;
        }
        let nul_pos = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
        Some(String::from_utf16_lossy(&buf[..nul_pos]))
    }

    let subkey = to_wide(r"Software\Microsoft\Windows\CurrentVersion\Internet Settings");
    let mut hkey: isize = 0;
    let rc = unsafe {
        RegOpenKeyExW(
            HKEY_CURRENT_USER,
            subkey.as_ptr(),
            0,
            KEY_READ,
            &raw mut hkey,
        )
    };
    if rc != 0 || hkey == 0 {
        return (None, None);
    }

    struct KeyGuard(isize);
    impl Drop for KeyGuard {
        fn drop(&mut self) {
            unsafe {
                RegCloseKey(self.0);
            }
        }
    }
    let _guard = KeyGuard(hkey);

    // Check ProxyEnable == 1
    let enable_name = to_wide("ProxyEnable");
    let mut reg_type: u32 = 0;
    let mut enable_val: u32 = 0;
    let mut enable_len: u32 = std::mem::size_of::<u32>() as u32;
    let rc_en = unsafe {
        RegQueryValueExW(
            hkey,
            enable_name.as_ptr(),
            std::ptr::null_mut(),
            &raw mut reg_type,
            (&raw mut enable_val).cast::<u8>(),
            &raw mut enable_len,
        )
    };
    let explicit_proxy = if rc_en == 0 && reg_type == REG_DWORD && enable_val != 0 {
        query_reg_sz(hkey, "ProxyServer").and_then(|s| parse_windows_proxy_server(&s))
    } else {
        None
    };

    let auto_config_url = query_reg_sz(hkey, "AutoConfigURL")
        .map(|s| s.trim().to_string())
        .filter(|s| {
            let lower = s.to_ascii_lowercase();
            lower.starts_with("http://127.0.0.1") || lower.starts_with("http://localhost")
        });

    (explicit_proxy, auto_config_url)
}

#[cfg(not(target_os = "windows"))]
fn read_windows_system_proxy() -> (Option<DetectedProxy>, Option<String>) {
    (None, None)
}

fn unquote_gsettings_value(raw: &str) -> &str {
    raw.trim().trim_matches(|c| c == '\'' || c == '"').trim()
}

fn format_host_port(host: &str, port: &str) -> Option<String> {
    let host = unquote_gsettings_value(host);
    if host.is_empty() {
        return None;
    }
    let port_num = unquote_gsettings_value(port).parse::<u16>().ok()?;
    if port_num == 0 {
        return None;
    }
    if host.contains(':') && !host.starts_with('[') {
        Some(format!("[{host}]:{port_num}"))
    } else {
        Some(format!("{host}:{port_num}"))
    }
}

/// Parses GNOME/Cinnamon `gsettings` proxy keys (`org.gnome.system.proxy`).
#[must_use]
pub fn parse_gsettings_proxy_values(
    mode: &str,
    socks_host: Option<&str>,
    socks_port: Option<&str>,
    https_host: Option<&str>,
    https_port: Option<&str>,
    http_host: Option<&str>,
    http_port: Option<&str>,
) -> Option<DetectedProxy> {
    if !unquote_gsettings_value(mode).eq_ignore_ascii_case("manual") {
        return None;
    }
    if let (Some(h), Some(p)) = (socks_host, socks_port) {
        if let Some(hp) = format_host_port(h, p) {
            if let Some(proxy) = parse_proxy_value(&format!("socks5://{hp}")) {
                return Some(proxy);
            }
        }
    }
    if let (Some(h), Some(p)) = (https_host, https_port) {
        if let Some(hp) = format_host_port(h, p) {
            if let Some(proxy) = parse_proxy_value(&hp) {
                return Some(proxy);
            }
        }
    }
    if let (Some(h), Some(p)) = (http_host, http_port) {
        if let Some(hp) = format_host_port(h, p) {
            if let Some(proxy) = parse_proxy_value(&hp) {
                return Some(proxy);
            }
        }
    }
    None
}

fn normalize_kde_proxy_entry(raw: &str, default_socks: bool) -> Option<DetectedProxy> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }
    let mut parts = trimmed.split_whitespace();
    let normalized = match (parts.next(), parts.next(), parts.next()) {
        (Some(host_part), Some(port_part), None) if port_part.parse::<u16>().is_ok() => {
            let host_clean = host_part.trim_end_matches('/');
            format!("{host_clean}:{port_part}")
        }
        _ => trimmed.to_string(),
    };
    if default_socks && !normalized.contains("://") {
        parse_proxy_value(&format!("socks5://{normalized}"))
    } else {
        parse_proxy_value(&normalized)
    }
}

/// Parses KDE `~/.config/kioslaverc` manual proxy settings (`ProxyType=1`).
#[must_use]
pub fn parse_kde_kioslaverc_proxy(contents: &str) -> Option<DetectedProxy> {
    let mut in_proxy_section = false;
    let mut saw_any_section = false;
    let mut proxy_type: Option<i32> = None;
    let mut socks_proxy: Option<String> = None;
    let mut https_proxy: Option<String> = None;
    let mut http_proxy: Option<String> = None;

    for raw_line in contents.lines() {
        let line = raw_line.trim();
        if line.is_empty() || line.starts_with('#') || line.starts_with(';') {
            continue;
        }
        if line.starts_with('[') && line.ends_with(']') {
            saw_any_section = true;
            in_proxy_section = line.eq_ignore_ascii_case("[Proxy Settings]");
            continue;
        }
        if saw_any_section && !in_proxy_section {
            continue;
        }
        let Some((key, val)) = line.split_once('=') else {
            continue;
        };
        let key = key.trim();
        let val = val.trim();
        if val.is_empty() {
            continue;
        }
        match key {
            "ProxyType" => {
                proxy_type = val.parse::<i32>().ok();
            }
            "socksProxy" => {
                socks_proxy = Some(val.to_string());
            }
            "httpsProxy" => {
                https_proxy = Some(val.to_string());
            }
            "httpProxy" => {
                http_proxy = Some(val.to_string());
            }
            _ => {}
        }
    }

    if proxy_type != Some(1) {
        return None;
    }
    if let Some(socks) = socks_proxy {
        if let Some(proxy) = normalize_kde_proxy_entry(&socks, true) {
            return Some(proxy);
        }
    }
    if let Some(https) = https_proxy {
        if let Some(proxy) = normalize_kde_proxy_entry(&https, false) {
            return Some(proxy);
        }
    }
    if let Some(http) = http_proxy {
        if let Some(proxy) = normalize_kde_proxy_entry(&http, false) {
            return Some(proxy);
        }
    }
    None
}

#[cfg(target_os = "linux")]
fn run_gsettings_get(schema: &str, key: &str) -> Option<String> {
    use std::io::Read as _;
    use std::process::{Command, Stdio};

    let mut child = Command::new("gsettings")
        .args(["get", schema, key])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .ok()?;

    let deadline = Instant::now() + Duration::from_millis(300);
    loop {
        match child.try_wait() {
            Ok(Some(status)) => {
                if !status.success() {
                    return None;
                }
                let mut out = String::new();
                child.stdout.take()?.read_to_string(&mut out).ok()?;
                return Some(out);
            }
            Ok(None) => {
                if Instant::now() >= deadline {
                    let _ = child.kill();
                    let _ = child.wait();
                    return None;
                }
                std::thread::sleep(Duration::from_millis(10));
            }
            Err(_) => {
                let _ = child.kill();
                let _ = child.wait();
                return None;
            }
        }
    }
}

#[cfg(target_os = "linux")]
fn read_linux_system_proxy_uncached() -> Option<DetectedProxy> {
    if let Some(mode) = run_gsettings_get("org.gnome.system.proxy", "mode") {
        if unquote_gsettings_value(&mode).eq_ignore_ascii_case("manual") {
            let socks_host = run_gsettings_get("org.gnome.system.proxy.socks", "host");
            let socks_port = run_gsettings_get("org.gnome.system.proxy.socks", "port");
            let https_host = run_gsettings_get("org.gnome.system.proxy.https", "host");
            let https_port = run_gsettings_get("org.gnome.system.proxy.https", "port");
            let http_host = run_gsettings_get("org.gnome.system.proxy.http", "host");
            let http_port = run_gsettings_get("org.gnome.system.proxy.http", "port");
            if let Some(proxy) = parse_gsettings_proxy_values(
                &mode,
                socks_host.as_deref(),
                socks_port.as_deref(),
                https_host.as_deref(),
                https_port.as_deref(),
                http_host.as_deref(),
                http_port.as_deref(),
            ) {
                return Some(proxy);
            }
        }
    }

    let config_dir = std::env::var_os("XDG_CONFIG_HOME")
        .filter(|v| !v.is_empty())
        .map(std::path::PathBuf::from)
        .or_else(|| {
            std::env::var_os("HOME")
                .filter(|v| !v.is_empty())
                .map(|home| std::path::PathBuf::from(home).join(".config"))
        })?;
    let kioslaverc = std::fs::read_to_string(config_dir.join("kioslaverc")).ok()?;
    parse_kde_kioslaverc_proxy(&kioslaverc)
}

#[cfg(target_os = "linux")]
fn read_linux_system_proxy() -> Option<DetectedProxy> {
    const CACHE_TTL: Duration = Duration::from_secs(5);
    static CACHE: OnceLock<StdMutex<Option<(Instant, Option<DetectedProxy>)>>> = OnceLock::new();

    let lock = CACHE.get_or_init(|| StdMutex::new(None));
    if let Ok(guard) = lock.lock() {
        if let Some((ts, ref cached)) = *guard {
            if ts.elapsed() < CACHE_TTL {
                return cached.clone();
            }
        }
    }

    let fresh = read_linux_system_proxy_uncached();
    if let Ok(mut guard) = lock.lock() {
        *guard = Some((Instant::now(), fresh.clone()));
    }
    fresh
}

#[cfg(not(target_os = "linux"))]
fn read_linux_system_proxy() -> Option<DetectedProxy> {
    None
}

async fn fetch_local_pac_proxy(pac_url: &str) -> Option<DetectedProxy> {
    let client = reqwest::Client::builder()
        .no_proxy()
        .timeout(Duration::from_millis(600))
        .build()
        .ok()?;
    let resp = client.get(pac_url).send().await.ok()?;
    if !resp.status().is_success() {
        return None;
    }
    let text = resp.text().await.ok()?;
    parse_pac_proxy_directive(&text)
}

/// Detects an active proxy from environment variables first, then OS System Proxy settings
/// (Windows Registry / Linux GNOME gsettings & KDE kioslaverc).
#[must_use]
pub fn detect_system_proxy() -> Option<DetectedProxy> {
    const ENV_KEYS: &[&str] = &[
        "DICTATOR_LIBERATED_TELEGRAM_PROXY",
        "ALL_PROXY",
        "all_proxy",
        "SOCKS5_PROXY",
        "socks5_proxy",
        "SOCKS_PROXY",
        "socks_proxy",
        "HTTPS_PROXY",
        "https_proxy",
        "HTTP_PROXY",
        "http_proxy",
    ];
    for key in ENV_KEYS {
        if let Ok(val) = std::env::var(key) {
            if let Some(proxy) = parse_proxy_value(&val) {
                return Some(proxy);
            }
        }
    }
    read_windows_system_proxy()
        .0
        .or_else(read_linux_system_proxy)
}

/// Probes whether `host_port` accepts a SOCKS5 no-auth greeting (true for mixed-port VPN proxies).
pub async fn probe_socks5_support(host_port: &str) -> bool {
    let probe = async {
        let mut stream = TcpStream::connect(host_port).await.ok()?;
        stream.write_all(&[0x05, 0x01, 0x00]).await.ok()?;
        let mut reply = [0u8; 2];
        stream.read_exact(&mut reply).await.ok()?;
        Some(reply[0] == 0x05 && reply[1] != 0xFF)
    };
    matches!(
        tokio::time::timeout(SOCKS5_PROBE_TIMEOUT, probe).await,
        Ok(Some(true))
    )
}

/// Resolves a `socks5://` proxy URL suitable for `grammers_client::InitParams::proxy_url`.
/// Automatically uses native SOCKS5 for SOCKS5/mixed ports and spawns a loopback
/// SOCKS5-to-HTTP-CONNECT bridge when the system proxy speaks HTTP CONNECT only.
pub async fn resolve_grammers_proxy() -> Option<ResolvedGrammersProxy> {
    let detected = match detect_system_proxy() {
        Some(p) => p,
        None => {
            let pac_url = read_windows_system_proxy().1?;
            fetch_local_pac_proxy(&pac_url).await?
        }
    };
    match detected {
        DetectedProxy::Socks5(url) => Some(ResolvedGrammersProxy {
            proxy_url: url,
            bridge: None,
        }),
        DetectedProxy::HttpOrMixed {
            host_port,
            auth_header,
        } => {
            if auth_header.is_none() && probe_socks5_support(&host_port).await {
                return Some(ResolvedGrammersProxy {
                    proxy_url: format!("socks5://{host_port}"),
                    bridge: None,
                });
            }
            let bridge = HttpConnectToSocks5Bridge::start(host_port, auth_header)
                .await
                .ok()?;
            let proxy_url = bridge.socks5_url();
            Some(ResolvedGrammersProxy {
                proxy_url,
                bridge: Some(Arc::new(bridge)),
            })
        }
    }
}

/// Extracts the proxy IP if a detected proxy points to a literal IP address.
#[must_use]
pub fn extract_proxy_literal_ip(proxy: &DetectedProxy) -> Option<IpAddr> {
    match proxy {
        DetectedProxy::Socks5(url) => Url::parse(url)
            .ok()
            .and_then(|u| u.host_str().map(str::to_string))
            .and_then(|h| h.trim_matches(['[', ']']).parse::<IpAddr>().ok()),
        DetectedProxy::HttpOrMixed { host_port, .. } => {
            let parsed = Url::parse(&format!("http://{host_port}")).ok()?;
            parsed
                .host_str()?
                .trim_matches(['[', ']'])
                .parse::<IpAddr>()
                .ok()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_windows_proxy_server_formats() {
        assert_eq!(
            parse_windows_proxy_server("127.0.0.1:7890"),
            Some(DetectedProxy::HttpOrMixed {
                host_port: "127.0.0.1:7890".into(),
                auth_header: None,
            })
        );
        assert_eq!(
            parse_windows_proxy_server(
                "http=127.0.0.1:10809;https=127.0.0.1:10809;socks=127.0.0.1:10808"
            ),
            Some(DetectedProxy::Socks5("socks5://127.0.0.1:10808".into()))
        );
        assert_eq!(
            parse_windows_proxy_server("http=127.0.0.1:10809;https=127.0.0.1:10809"),
            Some(DetectedProxy::HttpOrMixed {
                host_port: "127.0.0.1:10809".into(),
                auth_header: None,
            })
        );
        assert_eq!(
            parse_proxy_value("socks5h://user:pass@127.0.0.1:1080"),
            Some(DetectedProxy::Socks5(
                "socks5://user:pass@127.0.0.1:1080".into()
            ))
        );
        assert_eq!(parse_windows_proxy_server(""), None);
        assert_eq!(parse_windows_proxy_server("not-a-valid-proxy"), None);
        assert_eq!(
            parse_pac_proxy_directive(
                "function FindProxyForURL(u,h){ return \"SOCKS5 127.0.0.1:10808; DIRECT\"; }"
            ),
            Some(DetectedProxy::Socks5("socks5://127.0.0.1:10808".into()))
        );
        assert_eq!(
            parse_pac_proxy_directive(
                "function FindProxyForURL(u,h){ return \"PROXY 127.0.0.1:7890; DIRECT\"; }"
            ),
            Some(DetectedProxy::HttpOrMixed {
                host_port: "127.0.0.1:7890".into(),
                auth_header: None,
            })
        );
    }

    #[tokio::test]
    async fn socks5_to_http_connect_bridge_tunnels_payload() {
        // 1. Mock target echo server
        let target_listener = TcpListener::bind(("127.0.0.1", 0)).await.unwrap();
        let target_addr = target_listener.local_addr().unwrap();
        let target_task = tokio::spawn(async move {
            let (mut s, _) = target_listener.accept().await.unwrap();
            let mut buf = [0u8; 4];
            s.read_exact(&mut buf).await.unwrap();
            assert_eq!(&buf, b"PING");
            s.write_all(b"PONG").await.unwrap();
        });

        // 2. Mock HTTP CONNECT proxy server (handles multiple connections, including SOCKS5 probe)
        let proxy_listener = TcpListener::bind(("127.0.0.1", 0)).await.unwrap();
        let proxy_addr = proxy_listener.local_addr().unwrap();
        let proxy_task = tokio::spawn(async move {
            while let Ok((mut c, _)) = proxy_listener.accept().await {
                tokio::spawn(async move {
                    let mut req = Vec::new();
                    let mut b = [0u8; 1];
                    while !req.ends_with(b"\r\n\r\n") {
                        if c.read_exact(&mut b).await.is_err() {
                            return;
                        }
                        req.push(b[0]);
                        if req.len() > 4096 {
                            return;
                        }
                    }
                    let head = String::from_utf8_lossy(&req);
                    let Some(authority) = head
                        .lines()
                        .next()
                        .and_then(|l| l.split_whitespace().nth(1))
                        .map(ToString::to_string)
                    else {
                        return;
                    };
                    if let Ok(mut dst) = TcpStream::connect(&authority).await {
                        let _ = c
                            .write_all(b"HTTP/1.1 200 Connection Established\r\n\r\n")
                            .await;
                        let _ = tokio::io::copy_bidirectional(&mut c, &mut dst).await;
                    }
                });
            }
        });

        // 3. Start bridge pointing at mock HTTP proxy
        let bridge = HttpConnectToSocks5Bridge::start(proxy_addr.to_string(), None)
            .await
            .unwrap();
        assert!(!probe_socks5_support(&proxy_addr.to_string()).await);
        assert!(!probe_socks5_support(&bridge.local_addr.to_string()).await);

        // 4. Perform SOCKS5 handshake through bridge to target echo server
        let mut client = TcpStream::connect(bridge.local_addr).await.unwrap();
        client.write_all(&[0x05, 0x01, 0x02]).await.unwrap();
        let mut mresp = [0u8; 2];
        client.read_exact(&mut mresp).await.unwrap();
        assert_eq!(mresp, [0x05, 0x02]);
        let mut auth = b"\x01\x08telegram".to_vec();
        auth.push(bridge.password.len() as u8);
        auth.extend_from_slice(bridge.password.as_bytes());
        client.write_all(&auth).await.unwrap();
        client.read_exact(&mut mresp).await.unwrap();
        assert_eq!(mresp, [0x01, 0x00]);

        let IpAddr::V4(v4) = target_addr.ip() else {
            unreachable!()
        };
        let mut creq = vec![0x05, 0x01, 0x00, 0x01];
        creq.extend_from_slice(&v4.octets());
        creq.extend_from_slice(&target_addr.port().to_be_bytes());
        client.write_all(&creq).await.unwrap();

        let mut cresp = [0u8; 10];
        client.read_exact(&mut cresp).await.unwrap();
        assert_eq!(cresp[0], 0x05);
        assert_eq!(cresp[1], 0x00);

        client.write_all(b"PING").await.unwrap();
        let mut pong = [0u8; 4];
        client.read_exact(&mut pong).await.unwrap();
        assert_eq!(&pong, b"PONG");

        drop(client);
        let _ = tokio::time::timeout(Duration::from_secs(2), target_task).await;
        proxy_task.abort();
    }

    #[test]
    fn parses_gsettings_proxy_values() {
        // Non-manual mode returns None
        assert_eq!(
            parse_gsettings_proxy_values(
                "'none'\n",
                Some("'127.0.0.1'\n"),
                Some("10808\n"),
                None,
                None,
                None,
                None
            ),
            None
        );

        // Manual mode prefers SOCKS over HTTPS/HTTP
        assert_eq!(
            parse_gsettings_proxy_values(
                "'manual'\n",
                Some("'127.0.0.1'\n"),
                Some("10808\n"),
                Some("'127.0.0.1'\n"),
                Some("7890\n"),
                Some("'127.0.0.1'\n"),
                Some("7890\n"),
            ),
            Some(DetectedProxy::Socks5("socks5://127.0.0.1:10808".into()))
        );

        // Falls back to HTTPS when SOCKS host is empty or port is 0
        assert_eq!(
            parse_gsettings_proxy_values(
                "'manual'",
                Some("''"),
                Some("0"),
                Some("'127.0.0.1'"),
                Some("7890"),
                Some("'127.0.0.1'"),
                Some("8080"),
            ),
            Some(DetectedProxy::HttpOrMixed {
                host_port: "127.0.0.1:7890".into(),
                auth_header: None,
            })
        );

        // Falls back to HTTP when SOCKS and HTTPS are unset
        assert_eq!(
            parse_gsettings_proxy_values(
                "'manual'",
                None,
                None,
                Some("''"),
                Some("0"),
                Some("'::1'"),
                Some("8118"),
            ),
            Some(DetectedProxy::HttpOrMixed {
                host_port: "[::1]:8118".into(),
                auth_header: None,
            })
        );
    }

    #[test]
    fn parses_kde_kioslaverc_proxy() {
        let manual_socks = r#"
[Proxy Settings]
ProxyType=1
httpProxy=http://127.0.0.1 7890
httpsProxy=http://127.0.0.1 7890
socksProxy=socks://127.0.0.1 10808
"#;
        assert_eq!(
            parse_kde_kioslaverc_proxy(manual_socks),
            Some(DetectedProxy::Socks5("socks5://127.0.0.1:10808".into()))
        );

        let manual_https = r#"
[General]
Something=else

[Proxy Settings]
ProxyType=1
httpsProxy=http://127.0.0.1:7890
httpProxy=http://127.0.0.1:8080
"#;
        assert_eq!(
            parse_kde_kioslaverc_proxy(manual_https),
            Some(DetectedProxy::HttpOrMixed {
                host_port: "127.0.0.1:7890".into(),
                auth_header: None,
            })
        );

        let disabled = r#"
[Proxy Settings]
ProxyType=0
socksProxy=socks://127.0.0.1 10808
"#;
        assert_eq!(parse_kde_kioslaverc_proxy(disabled), None);
    }
}

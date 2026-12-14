//! Contract 2.9: Windows ephemeral HTTP client (reqwest + NFKC + pre-DNS SSRF + redirect hook + <=3s remote IP check)
//! and IPv4 loopback OAuth listener (`127.0.0.1`).

use std::net::{IpAddr, Ipv4Addr};

use dictator_liberated_platform_common::{PlatformError, PlatformResult};
use url::Url;

pub const MAX_POST_RESPONSE_VERIFY_MS: u64 = 3_000;

/// Normalizes Unicode compatibility characters (fullwidth ASCII, ideographic/halfwidth dots,
/// circled/superscript digits) prior to URL parsing to defeat homoglyph/NFKC SSRF bypasses.
#[must_use]
pub fn nfkc_normalize_url_input(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    for ch in raw.trim().chars() {
        match ch {
            '\u{FF01}'..='\u{FF5E}' => {
                let mapped = ((ch as u32) - 0xFF01 + 0x21) as u8 as char;
                out.push(mapped);
            }
            '\u{3002}' | '\u{FF61}' | '\u{FE52}' => out.push('.'),
            '\u{3000}' | '\u{00A0}' => out.push(' '),
            '\u{2070}' => out.push('0'),
            '\u{00B9}' => out.push('1'),
            '\u{00B2}' => out.push('2'),
            '\u{00B3}' => out.push('3'),
            '\u{2074}'..='\u{2079}' => {
                let d = ((ch as u32) - 0x2074 + b'4' as u32) as u8 as char;
                out.push(d);
            }
            '\u{2460}'..='\u{2468}' => {
                let d = ((ch as u32) - 0x2460 + b'1' as u32) as u8 as char;
                out.push(d);
            }
            '\u{24EA}' => out.push('0'),
            _ => out.push(ch),
        }
    }
    out
}

#[must_use]
pub fn is_ssrf_blocked_ip(ip: IpAddr, host_ips: &[IpAddr]) -> bool {
    if host_ips.contains(&ip) {
        return true;
    }
    match ip {
        IpAddr::V4(v4) => is_blocked_ipv4(v4),
        IpAddr::V6(v6) => {
            if let Some(mapped) = v6.to_ipv4_mapped() {
                return is_ssrf_blocked_ip(IpAddr::V4(mapped), host_ips);
            }
            let seg = v6.segments();
            let is_v4_compat_or_mapped = seg[0] == 0
                && seg[1] == 0
                && seg[2] == 0
                && seg[3] == 0
                && seg[4] == 0
                && (seg[5] == 0 || seg[5] == 0xffff);
            let is_v4_translated = seg[0] == 0
                && seg[1] == 0
                && seg[2] == 0
                && seg[3] == 0
                && seg[4] == 0xffff
                && seg[5] == 0;
            if is_v4_compat_or_mapped || is_v4_translated {
                let v4 = Ipv4Addr::new(
                    (seg[6] >> 8) as u8,
                    (seg[6] & 0xff) as u8,
                    (seg[7] >> 8) as u8,
                    (seg[7] & 0xff) as u8,
                );
                if v6.is_loopback()
                    || v6.is_unspecified()
                    || is_blocked_ipv4(v4)
                    || host_ips.contains(&IpAddr::V4(v4))
                {
                    return true;
                }
            }
            v6.is_loopback()
                || v6.is_unspecified()
                || v6.is_multicast()
                || (seg[0] & 0xfe00) == 0xfc00
                || (seg[0] & 0xffc0) == 0xfe80
                || (seg[0] == 0x2001 && seg[1] == 0x0db8)
                || (seg[0] == 0x0064 && seg[1] == 0xff9b)
        }
    }
}

fn is_blocked_ipv4(v4: Ipv4Addr) -> bool {
    let octets = v4.octets();
    v4.is_loopback()
        || v4.is_private()
        || v4.is_link_local()
        || v4.is_broadcast()
        || v4.is_multicast()
        || v4.is_unspecified()
        || v4.is_documentation()
        || octets[0] == 0
        || (octets[0] == 100 && (64..=127).contains(&octets[1]))
        || (octets[0] == 192 && octets[1] == 0 && octets[2] == 0)
        || (octets[0] == 198 && (octets[1] == 18 || octets[1] == 19))
        || octets[0] >= 240
}

pub fn parse_and_validate_ssrf_url(raw_url: &str, host_ips: &[IpAddr]) -> PlatformResult<Url> {
    let normalized = nfkc_normalize_url_input(raw_url);
    let parsed = Url::parse(&normalized)
        .map_err(|e| PlatformError::InvalidInput(format!("invalid URL: {e}")))?;

    if !parsed.username().is_empty() || parsed.password().is_some() {
        return Err(PlatformError::PermissionDenied(
            "SSRF guard rejected URL containing userinfo credentials".into(),
        ));
    }

    let scheme = parsed.scheme();
    if scheme != "https" && scheme != "http" {
        return Err(PlatformError::InvalidInput(format!(
            "unsupported URL scheme: {scheme}"
        )));
    }

    let host = parsed
        .host_str()
        .filter(|h| !h.is_empty())
        .ok_or_else(|| PlatformError::InvalidInput("URL missing host".into()))?;
    let stripped_host = host
        .trim_matches(['[', ']'])
        .trim_end_matches('.')
        .to_ascii_lowercase();

    if stripped_host.is_empty()
        || stripped_host == "localhost"
        || stripped_host.ends_with(".localhost")
        || stripped_host.ends_with(".local")
        || stripped_host.ends_with(".internal")
        || stripped_host == "metadata.google.internal"
    {
        return Err(PlatformError::PermissionDenied(format!(
            "SSRF guard blocked internal hostname '{host}'"
        )));
    }

    if let Ok(ip) = stripped_host.parse::<IpAddr>() {
        if is_ssrf_blocked_ip(ip, host_ips) {
            return Err(PlatformError::PermissionDenied(format!(
                "SSRF guard blocked literal IP {ip}"
            )));
        }
    }
    if let Some(url::Host::Ipv4(v4)) = parsed.host() {
        if is_ssrf_blocked_ip(IpAddr::V4(v4), host_ips) {
            return Err(PlatformError::PermissionDenied(format!(
                "SSRF guard blocked IPv4 host {v4}"
            )));
        }
    }
    if let Some(url::Host::Ipv6(v6)) = parsed.host() {
        if is_ssrf_blocked_ip(IpAddr::V6(v6), host_ips) {
            return Err(PlatformError::PermissionDenied(format!(
                "SSRF guard blocked IPv6 host {v6}"
            )));
        }
    }

    Ok(parsed)
}

pub fn validate_post_response_remote_ip(
    remote_ip: Option<IpAddr>,
    elapsed_ms: u64,
    max_sla_ms: u64,
    host_ips: &[IpAddr],
) -> PlatformResult<()> {
    let capped_sla = max_sla_ms.min(MAX_POST_RESPONSE_VERIFY_MS);
    if elapsed_ms > capped_sla {
        return Err(PlatformError::PermissionDenied(format!(
            "SSRF post-response remote IP verification exceeded {capped_sla}ms SLA ({elapsed_ms}ms)"
        )));
    }
    let ip = remote_ip.ok_or_else(|| {
        PlatformError::PermissionDenied("SSRF post-response check missing remote IP".into())
    })?;
    if is_ssrf_blocked_ip(ip, host_ips) {
        return Err(PlatformError::PermissionDenied(format!(
            "SSRF post-response check blocked remote IP {ip}"
        )));
    }
    Ok(())
}

#[cfg(target_os = "windows")]
mod win {
    use std::collections::BTreeMap;
    use std::ffi::OsStr;
    use std::net::{IpAddr, Ipv4Addr, SocketAddr};
    use std::os::windows::ffi::OsStrExt;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::Arc;
    use std::time::{Duration, Instant};

    use async_trait::async_trait;
    use reqwest::redirect::Policy;
    use dictator_liberated_platform_common::{
        EphemeralHttpClient, EphemeralHttpRequest, EphemeralHttpResponse,
        EphemeralHttpStreamResponse, HttpMethod, HttpPoolPolicy, LoopbackOAuthListener,
        LoopbackOAuthServer, NetworkAndTelemetry, OAuthCallbackResult, PlatformError,
        PlatformResult,
    };
    use tokio::net::TcpListener;
    use tokio::sync::Notify;
    use url::Url;

    use super::{
        is_ssrf_blocked_ip, nfkc_normalize_url_input, parse_and_validate_ssrf_url,
        validate_post_response_remote_ip, MAX_POST_RESPONSE_VERIFY_MS,
    };
    use crate::network_telemetry::WindowsNetworkAndTelemetry;

    #[link(name = "shell32")]
    extern "system" {
        fn ShellExecuteW(
            hwnd: *mut core::ffi::c_void,
            lpOperation: *const u16,
            lpFile: *const u16,
            lpParameters: *const u16,
            lpDirectory: *const u16,
            nShowCmd: i32,
        ) -> isize;
    }

    fn to_wide(s: &str) -> Vec<u16> {
        OsStr::new(s).encode_wide().chain(Some(0)).collect()
    }

    fn convert_method(method: HttpMethod) -> reqwest::Method {
        match method {
            HttpMethod::Get => reqwest::Method::GET,
            HttpMethod::Post => reqwest::Method::POST,
            HttpMethod::Put => reqwest::Method::PUT,
            HttpMethod::Patch => reqwest::Method::PATCH,
            HttpMethod::Delete => reqwest::Method::DELETE,
            HttpMethod::Head => reqwest::Method::HEAD,
        }
    }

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

    fn extract_proxy_ip_from_str(raw: &str) -> Option<IpAddr> {
        let trimmed = raw.trim();
        if trimmed.is_empty() {
            return None;
        }
        let candidate = if trimmed.contains('=') {
            trimmed
                .split(';')
                .find_map(|p| {
                    let (k, v) = p.trim().split_once('=')?;
                    let k = k.trim().to_ascii_lowercase();
                    if matches!(k.as_str(), "https" | "http" | "socks" | "socks5") {
                        Some(v.trim())
                    } else {
                        None
                    }
                })
                .unwrap_or("")
        } else {
            trimmed
        };
        let with_scheme = if candidate.contains("://") {
            candidate.to_string()
        } else {
            format!("http://{candidate}")
        };
        let parsed = Url::parse(&with_scheme).ok()?;
        parsed
            .host_str()?
            .trim_matches(['[', ']'])
            .parse::<IpAddr>()
            .ok()
    }

    fn detect_windows_http_proxy_ip() -> Option<IpAddr> {
        for key in ["HTTPS_PROXY", "https_proxy", "HTTP_PROXY", "http_proxy", "ALL_PROXY", "all_proxy"] {
            if let Ok(val) = std::env::var(key) {
                if let Some(ip) = extract_proxy_ip_from_str(&val) {
                    return Some(ip);
                }
            }
        }
        const HKEY_CURRENT_USER: isize = -2_147_483_647_isize;
        const KEY_READ: u32 = 0x20019;
        const REG_DWORD: u32 = 4;
        const REG_SZ: u32 = 1;
        const REG_EXPAND_SZ: u32 = 2;

        let subkey = to_wide(r"Software\Microsoft\Windows\CurrentVersion\Internet Settings");
        let mut hkey: isize = 0;
        if unsafe { RegOpenKeyExW(HKEY_CURRENT_USER, subkey.as_ptr(), 0, KEY_READ, &raw mut hkey) } != 0
            || hkey == 0
        {
            return None;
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

        let enable_name = to_wide("ProxyEnable");
        let mut reg_type: u32 = 0;
        let mut enable_val: u32 = 0;
        let mut enable_len: u32 = std::mem::size_of::<u32>() as u32;
        if unsafe {
            RegQueryValueExW(
                hkey,
                enable_name.as_ptr(),
                std::ptr::null_mut(),
                &raw mut reg_type,
                (&raw mut enable_val).cast::<u8>(),
                &raw mut enable_len,
            )
        } != 0
            || reg_type != REG_DWORD
            || enable_val == 0
        {
            return None;
        }

        let server_name = to_wide("ProxyServer");
        let mut srv_type: u32 = 0;
        let mut srv_bytes: u32 = 0;
        if unsafe {
            RegQueryValueExW(
                hkey,
                server_name.as_ptr(),
                std::ptr::null_mut(),
                &raw mut srv_type,
                std::ptr::null_mut(),
                &raw mut srv_bytes,
            )
        } != 0
            || srv_bytes == 0
            || srv_bytes > 8192
            || (srv_type != REG_SZ && srv_type != REG_EXPAND_SZ)
        {
            return None;
        }
        let mut buf = vec![0u16; (srv_bytes as usize).div_ceil(2)];
        if unsafe {
            RegQueryValueExW(
                hkey,
                server_name.as_ptr(),
                std::ptr::null_mut(),
                &raw mut srv_type,
                buf.as_mut_ptr().cast::<u8>(),
                &raw mut srv_bytes,
            )
        } != 0
        {
            return None;
        }
        let nul_pos = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
        let server_str = String::from_utf16_lossy(&buf[..nul_pos]);
        extract_proxy_ip_from_str(&server_str)
    }

    #[derive(Debug, Default, Clone)]
    pub struct WindowsEphemeralHttpClient;

    #[async_trait]
    impl EphemeralHttpClient for WindowsEphemeralHttpClient {
        fn pool_policy(&self) -> HttpPoolPolicy {
            HttpPoolPolicy {
                zero_cookies: true,
                zero_url_cache: true,
                zero_os_credentials: true,
                max_conns_per_host: 4,
            }
        }

        async fn send_request(
            &self,
            req: EphemeralHttpRequest,
        ) -> PlatformResult<EphemeralHttpResponse> {
            let host_ips = WindowsNetworkAndTelemetry
                .list_host_interface_ips()
                .await
                .unwrap_or_default();
            let mut current_url = parse_and_validate_ssrf_url(&req.url, &host_ips)?;
            let mut method = convert_method(req.method);
            let mut body = req.body.clone();
            let timeout = Duration::from_millis(req.timeout_ms.max(1000));
            let max_sla_ms = req
                .verify_remote_ip_within_ms
                .unwrap_or(MAX_POST_RESPONSE_VERIFY_MS)
                .min(MAX_POST_RESPONSE_VERIFY_MS);

            let active_proxy_ip = detect_windows_http_proxy_ip();

            for hop in 0..=10 {
                let raw_host = current_url
                    .host_str()
                    .ok_or_else(|| PlatformError::InvalidInput("missing host".into()))?
                    .to_string();
                let mut builder = reqwest::Client::builder()
                    .pool_max_idle_per_host(4)
                    .redirect(Policy::none())
                    .connect_timeout(timeout.min(Duration::from_secs(6)))
                    .timeout(timeout);
                let pinned = if active_proxy_ip.is_none() {
                    let lookup_host_str = raw_host
                        .trim_matches(['[', ']'])
                        .trim_end_matches('.')
                        .to_string();
                    let port = current_url
                        .port_or_known_default()
                        .ok_or_else(|| PlatformError::InvalidInput("missing port".into()))?;
                    let mut addrs: Vec<SocketAddr> =
                        tokio::net::lookup_host((lookup_host_str.as_str(), port))
                            .await
                            .map_err(|e| PlatformError::Other(e.to_string()))?
                            .collect();
                    if addrs.is_empty() {
                        return Err(PlatformError::Other("no DNS results".into()));
                    }
                    for a in &addrs {
                        if is_ssrf_blocked_ip(a.ip(), &host_ips) {
                            return Err(PlatformError::PermissionDenied("SSRF blocked IP".into()));
                        }
                    }
                    addrs.sort_by_key(|a| a.is_ipv6());
                    builder = builder.resolve_to_addrs(&raw_host, &addrs);
                    addrs.first().copied()
                } else {
                    None
                };
                let client = builder
                    .build()
                    .map_err(|e| PlatformError::Other(e.to_string()))?;

                let mut b = client.request(method.clone(), current_url.as_str());
                for (k, v) in &req.headers {
                    b = b.header(k.as_str(), v.as_str());
                }
                if !body.is_empty()
                    && method != reqwest::Method::GET
                    && method != reqwest::Method::HEAD
                {
                    b = b.body(body.clone());
                }
                let resp = b
                    .send()
                    .await
                    .map_err(|e| PlatformError::Other(e.to_string()))?;
                let verify_start = Instant::now();
                let remote_ip = resp
                    .remote_addr()
                    .map(|sa| sa.ip())
                    .or_else(|| pinned.map(|p| p.ip()));
                let elapsed_ms = verify_start.elapsed().as_millis() as u64;
                if active_proxy_ip.is_some() && remote_ip == active_proxy_ip {
                    // Routed via configured local OS/env VPN proxy; target URL & redirects were SSRF-validated.
                    if elapsed_ms > max_sla_ms.min(MAX_POST_RESPONSE_VERIFY_MS) {
                        return Err(PlatformError::PermissionDenied(
                            "SSRF post-response verification exceeded SLA".into(),
                        ));
                    }
                } else {
                    validate_post_response_remote_ip(remote_ip, elapsed_ms, max_sla_ms, &host_ips)?;
                }
                let status = resp.status();
                if req.follow_redirects && status.is_redirection() && hop < 10 {
                    if let Some(loc) = resp.headers().get(reqwest::header::LOCATION) {
                        let s = loc
                            .to_str()
                            .map_err(|_| PlatformError::InvalidInput("bad redirect".into()))?;
                        let joined = current_url
                            .join(&nfkc_normalize_url_input(s))
                            .map_err(|e| PlatformError::InvalidInput(e.to_string()))?;
                        current_url = parse_and_validate_ssrf_url(joined.as_str(), &host_ips)?;
                        if status == reqwest::StatusCode::SEE_OTHER {
                            method = reqwest::Method::GET;
                            body.clear();
                        }
                        continue;
                    }
                }
                let mut headers = BTreeMap::new();
                for (k, v) in resp.headers() {
                    if let Ok(vs) = v.to_str() {
                        headers.insert(k.as_str().to_string(), vs.to_string());
                    }
                }
                let bytes = resp
                    .bytes()
                    .await
                    .map_err(|e| PlatformError::Other(e.to_string()))?
                    .to_vec();
                return Ok(EphemeralHttpResponse {
                    status: status.as_u16(),
                    headers,
                    body: bytes,
                    resolved_remote_ip: remote_ip,
                });
            }
            Err(PlatformError::Other("max redirects exceeded".into()))
        }

        async fn send_request_stream(
            &self,
            req: EphemeralHttpRequest,
        ) -> PlatformResult<EphemeralHttpStreamResponse> {
            let host_ips = WindowsNetworkAndTelemetry
                .list_host_interface_ips()
                .await
                .unwrap_or_default();
            let mut current_url = parse_and_validate_ssrf_url(&req.url, &host_ips)?;
            let mut method = convert_method(req.method);
            let mut body = req.body.clone();
            let connect_timeout =
                Duration::from_millis(req.timeout_ms.max(1000)).min(Duration::from_secs(6));
            let max_sla_ms = req
                .verify_remote_ip_within_ms
                .unwrap_or(MAX_POST_RESPONSE_VERIFY_MS)
                .min(MAX_POST_RESPONSE_VERIFY_MS);

            let active_proxy_ip = detect_windows_http_proxy_ip();

            for hop in 0..=10 {
                let raw_host = current_url
                    .host_str()
                    .ok_or_else(|| PlatformError::InvalidInput("missing host".into()))?
                    .to_string();
                let mut builder = reqwest::Client::builder()
                    .pool_max_idle_per_host(4)
                    .redirect(Policy::none())
                    .connect_timeout(connect_timeout);
                let pinned = if active_proxy_ip.is_none() {
                    let lookup_host_str = raw_host
                        .trim_matches(['[', ']'])
                        .trim_end_matches('.')
                        .to_string();
                    let port = current_url
                        .port_or_known_default()
                        .ok_or_else(|| PlatformError::InvalidInput("missing port".into()))?;
                    let mut addrs: Vec<SocketAddr> =
                        tokio::net::lookup_host((lookup_host_str.as_str(), port))
                            .await
                            .map_err(|e| PlatformError::Other(e.to_string()))?
                            .collect();
                    if addrs.is_empty() {
                        return Err(PlatformError::Other("no DNS results".into()));
                    }
                    for a in &addrs {
                        if is_ssrf_blocked_ip(a.ip(), &host_ips) {
                            return Err(PlatformError::PermissionDenied("SSRF blocked IP".into()));
                        }
                    }
                    addrs.sort_by_key(|a| a.is_ipv6());
                    builder = builder.resolve_to_addrs(&raw_host, &addrs);
                    addrs.first().copied()
                } else {
                    None
                };
                let client = builder
                    .build()
                    .map_err(|e| PlatformError::Other(e.to_string()))?;

                let mut b = client.request(method.clone(), current_url.as_str());
                b = b.header(reqwest::header::CACHE_CONTROL, "no-store, no-cache");
                for (k, v) in &req.headers {
                    b = b.header(k.as_str(), v.as_str());
                }
                if !body.is_empty()
                    && method != reqwest::Method::GET
                    && method != reqwest::Method::HEAD
                {
                    b = b.body(body.clone());
                }
                let mut resp = b
                    .send()
                    .await
                    .map_err(|e| PlatformError::Other(e.to_string()))?;
                let verify_start = Instant::now();
                let remote_ip = resp
                    .remote_addr()
                    .map(|sa| sa.ip())
                    .or_else(|| pinned.map(|p| p.ip()));
                let elapsed_ms = verify_start.elapsed().as_millis() as u64;
                if active_proxy_ip.is_some() && remote_ip == active_proxy_ip {
                    if elapsed_ms > max_sla_ms.min(MAX_POST_RESPONSE_VERIFY_MS) {
                        return Err(PlatformError::PermissionDenied(
                            "SSRF post-response verification exceeded SLA".into(),
                        ));
                    }
                } else {
                    validate_post_response_remote_ip(remote_ip, elapsed_ms, max_sla_ms, &host_ips)?;
                }
                let status = resp.status();
                if req.follow_redirects && status.is_redirection() && hop < 10 {
                    if let Some(loc) = resp.headers().get(reqwest::header::LOCATION) {
                        let s = loc
                            .to_str()
                            .map_err(|_| PlatformError::InvalidInput("bad redirect".into()))?;
                        let joined = current_url
                            .join(&nfkc_normalize_url_input(s))
                            .map_err(|e| PlatformError::InvalidInput(e.to_string()))?;
                        current_url = parse_and_validate_ssrf_url(joined.as_str(), &host_ips)?;
                        if status == reqwest::StatusCode::SEE_OTHER {
                            method = reqwest::Method::GET;
                            body.clear();
                        }
                        continue;
                    }
                }
                let mut headers = BTreeMap::new();
                for (k, v) in resp.headers() {
                    if let Ok(vs) = v.to_str() {
                        headers.insert(k.as_str().to_string(), vs.to_string());
                    }
                }
                let (tx, rx) = tokio::sync::mpsc::channel(32);
                tokio::spawn(async move {
                    loop {
                        match resp.chunk().await {
                            Ok(Some(chunk)) => {
                                if !chunk.is_empty() && tx.send(Ok(chunk.to_vec())).await.is_err() {
                                    break;
                                }
                            }
                            Ok(None) => break,
                            Err(e) => {
                                let _ = tx
                                    .send(Err(PlatformError::Other(format!(
                                        "read HTTP stream chunk failed: {e}"
                                    ))))
                                    .await;
                                break;
                            }
                        }
                    }
                });
                return Ok(EphemeralHttpStreamResponse {
                    status: status.as_u16(),
                    headers,
                    resolved_remote_ip: remote_ip,
                    chunks: rx,
                });
            }
            Err(PlatformError::Other("max redirects exceeded".into()))
        }

        async fn open_external_https(&self, url: &str) -> PlatformResult<()> {
            let normalized = nfkc_normalize_url_input(url);
            let parsed =
                Url::parse(&normalized).map_err(|e| PlatformError::InvalidInput(e.to_string()))?;
            if parsed.scheme() != "https" {
                return Err(PlatformError::InvalidInput("URL must use https://".into()));
            }
            let op = to_wide("open");
            let target = to_wide(parsed.as_str());
            let rc = unsafe {
                ShellExecuteW(
                    std::ptr::null_mut(),
                    op.as_ptr(),
                    target.as_ptr(),
                    std::ptr::null(),
                    std::ptr::null(),
                    1,
                )
            };
            if rc <= 32 {
                return Err(PlatformError::Other(format!("ShellExecuteW failed: {rc}")));
            }
            Ok(())
        }
    }

    #[derive(Debug, Default, Clone)]
    pub struct WindowsLoopbackOAuthServer;

    struct WindowsLoopbackOAuthListener {
        port: u16,
        timeout_secs: u64,
        completion_html: String,
        listener: tokio::sync::Mutex<Option<TcpListener>>,
        cancelled: Arc<AtomicBool>,
        notify: Arc<Notify>,
    }

    #[async_trait]
    impl LoopbackOAuthListener for WindowsLoopbackOAuthListener {
        fn bound_port(&self) -> u16 {
            self.port
        }

        fn redirect_uri(&self) -> String {
            format!("http://127.0.0.1:{}/callback", self.port)
        }

        async fn wait_for_callback(&self, expected_state: &str) -> PlatformResult<OAuthCallbackResult> {
            if self.cancelled.load(Ordering::SeqCst) {
                return Err(PlatformError::Cancelled);
            }
            let listener = self
                .listener
                .lock()
                .await
                .take()
                .ok_or_else(|| PlatformError::Conflict("listener already consumed".into()))?;
            let timeout = Duration::from_secs(if self.timeout_secs == 0 {
                300
            } else {
                self.timeout_secs
            });
            dictator_liberated_platform_common::network::receive_loopback_oauth_callback(
                listener,
                &self.notify,
                timeout,
                expected_state,
                &self.completion_html,
            ).await
        }

        async fn cancel(&self) -> PlatformResult<()> {
            self.cancelled.store(true, Ordering::SeqCst);
            self.notify.notify_one();
            Ok(())
        }
    }

    #[async_trait]
    impl LoopbackOAuthServer for WindowsLoopbackOAuthServer {
        async fn bind_ipv4_loopback_oauth(
            &self,
            preferred_port: Option<u16>,
            timeout_secs: u64,
            completion_html: &str,
        ) -> PlatformResult<Box<dyn LoopbackOAuthListener>> {
            let addr =
                SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), preferred_port.unwrap_or(0));
            let listener = TcpListener::bind(addr).await?;
            let port = listener.local_addr()?.port();
            Ok(Box::new(WindowsLoopbackOAuthListener {
                port,
                timeout_secs,
                completion_html: completion_html.to_string(),
                listener: tokio::sync::Mutex::new(Some(listener)),
                cancelled: Arc::new(AtomicBool::new(false)),
                notify: Arc::new(Notify::new()),
            }))
        }
    }
}

#[cfg(target_os = "windows")]
pub use win::{WindowsEphemeralHttpClient, WindowsLoopbackOAuthServer};

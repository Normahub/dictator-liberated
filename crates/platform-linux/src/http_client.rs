//! Contract 2.9: Linux ephemeral HTTP client (reqwest + NFKC + pre-DNS SSRF + redirect hook + <=3s remote IP check)
//! and IPv4 loopback OAuth listener (`127.0.0.1`).

use std::collections::BTreeMap;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};
use std::process::Stdio;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use async_trait::async_trait;
use reqwest::redirect::Policy;
use dictator_liberated_platform_common::{
    EphemeralHttpClient, EphemeralHttpRequest, EphemeralHttpResponse, EphemeralHttpStreamResponse,
    HttpMethod, HttpPoolPolicy, LoopbackOAuthListener, LoopbackOAuthServer, NetworkAndTelemetry,
    OAuthCallbackResult, PlatformError, PlatformResult,
};
use tokio::net::TcpListener;
use tokio::sync::Notify;
use url::Url;

use crate::network_telemetry::LinuxNetworkAndTelemetry;

const MAX_REDIRECT_HOPS: usize = 10;
pub const MAX_POST_RESPONSE_VERIFY_MS: u64 = 3_000;

/// Normalizes Unicode compatibility characters (fullwidth ASCII, ideographic/halfwidth dots,
/// circled/superscript digits) prior to URL parsing to defeat homoglyph/NFKC SSRF bypasses.
#[must_use]
pub fn nfkc_normalize_url_input(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    for ch in raw.trim().chars() {
        match ch {
            // Fullwidth ASCII variants U+FF01..=U+FF5E -> ASCII U+0021..=U+007E
            '\u{FF01}'..='\u{FF5E}' => {
                let mapped = ((ch as u32) - 0xFF01 + 0x21) as u8 as char;
                out.push(mapped);
            }
            // Ideographic/halfwidth full stop variants -> '.'
            '\u{3002}' | '\u{FF61}' | '\u{FE52}' => out.push('.'),
            // Fullwidth / compatibility space -> space (rejected in URLs)
            '\u{3000}' | '\u{00A0}' => out.push(' '),
            // Superscript digits
            '\u{2070}' => out.push('0'),
            '\u{00B9}' => out.push('1'),
            '\u{00B2}' => out.push('2'),
            '\u{00B3}' => out.push('3'),
            '\u{2074}'..='\u{2079}' => {
                let d = ((ch as u32) - 0x2074 + b'4' as u32) as u8 as char;
                out.push(d);
            }
            // Circled digits 1..=9
            '\u{2460}'..='\u{2468}' => {
                let d = ((ch as u32) - 0x2460 + b'1' as u32) as u8 as char;
                out.push(d);
            }
            // Circled digit 0
            '\u{24EA}' => out.push('0'),
            _ => out.push(ch),
        }
    }
    out
}

/// Returns true if an IP address is unsafe for outbound SSRF-protected requests.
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
            // IPv4-compatible (::/96), IPv4-mapped (::ffff:0:0/96), or IPv4-translated (::ffff:0:0:0/96)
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
                if v6.is_loopback() || v6.is_unspecified() || is_blocked_ipv4(v4) {
                    return true;
                }
                if host_ips.contains(&IpAddr::V4(v4)) {
                    return true;
                }
            }
            v6.is_loopback()
                || v6.is_unspecified()
                || v6.is_multicast()
                || (seg[0] & 0xfe00) == 0xfc00 // ULA fc00::/7
                || (seg[0] & 0xffc0) == 0xfe80 // Link-local fe80::/10
                || (seg[0] == 0x2001 && seg[1] == 0x0db8) // Documentation 2001:db8::/32
                || (seg[0] == 0x0064 && seg[1] == 0xff9b) // NAT64 64:ff9b::/96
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
        || v4.is_documentation() // 192.0.2.0/24, 198.51.100.0/24, 203.0.113.0/24
        || octets[0] == 0 // "this" network 0.0.0.0/8
        || (octets[0] == 100 && (64..=127).contains(&octets[1])) // CGNAT 100.64.0.0/10
        || (octets[0] == 192 && octets[1] == 0 && octets[2] == 0) // IETF protocol 192.0.0.0/24
        || (octets[0] == 198 && (octets[1] == 18 || octets[1] == 19)) // Benchmarking 198.18.0.0/15
        || octets[0] >= 240 // Reserved / broadcast
}

/// Validates and parses an outbound URL after NFKC normalization and trailing-dot stripping.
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

/// Validates post-response remote IP within the <= 3,000ms SLA window.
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

/// Sorts SSRF-validated socket addresses so IPv4 addresses are attempted before IPv6,
/// preserving relative order within each address family.
pub fn sort_resolved_addrs_ipv4_first(addrs: &mut [SocketAddr]) {
    addrs.sort_by_key(|a| a.is_ipv6());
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
    if candidate.is_empty() {
        return None;
    }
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

fn detect_linux_http_proxy_ip() -> Option<IpAddr> {
    for key in [
        "HTTPS_PROXY",
        "https_proxy",
        "HTTP_PROXY",
        "http_proxy",
        "ALL_PROXY",
        "all_proxy",
    ] {
        if let Ok(val) = std::env::var(key) {
            if let Some(ip) = extract_proxy_ip_from_str(&val) {
                return Some(ip);
            }
        }
    }
    None
}

#[derive(Debug, Default, Clone)]
pub struct LinuxEphemeralHttpClient;

impl LinuxEphemeralHttpClient {
    async fn resolve_and_validate_ssrf(
        url: &Url,
        host_ips: &[IpAddr],
    ) -> PlatformResult<(String, Vec<SocketAddr>)> {
        let raw_host = url
            .host_str()
            .ok_or_else(|| PlatformError::InvalidInput("URL missing host".into()))?;
        let host = raw_host
            .trim_matches(['[', ']'])
            .trim_end_matches('.')
            .to_string();
        let port = url
            .port_or_known_default()
            .ok_or_else(|| PlatformError::InvalidInput("URL missing port".into()))?;

        if let Ok(ip) = host.parse::<IpAddr>() {
            if is_ssrf_blocked_ip(ip, host_ips) {
                return Err(PlatformError::PermissionDenied(format!(
                    "SSRF guard blocked direct target IP {ip}"
                )));
            }
            return Ok((raw_host.to_string(), vec![SocketAddr::new(ip, port)]));
        }

        let mut resolved: Vec<SocketAddr> = tokio::net::lookup_host((host.as_str(), port))
            .await
            .map_err(|e| PlatformError::Other(format!("DNS resolution failed for {host}: {e}")))?
            .collect();
        if resolved.is_empty() {
            return Err(PlatformError::Other(format!(
                "DNS returned no addresses for {host}"
            )));
        }
        for addr in &resolved {
            if is_ssrf_blocked_ip(addr.ip(), host_ips) {
                return Err(PlatformError::PermissionDenied(format!(
                    "SSRF guard blocked resolved IP {} for host {host}",
                    addr.ip()
                )));
            }
        }
        sort_resolved_addrs_ipv4_first(&mut resolved);
        Ok((raw_host.to_string(), resolved))
    }
}

#[async_trait]
impl EphemeralHttpClient for LinuxEphemeralHttpClient {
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
        let host_ips = LinuxNetworkAndTelemetry
            .list_host_interface_ips()
            .await
            .unwrap_or_else(|_| {
                vec![
                    IpAddr::V4(Ipv4Addr::LOCALHOST),
                    IpAddr::V6(Ipv6Addr::LOCALHOST),
                ]
            });

        let mut current_url = parse_and_validate_ssrf_url(&req.url, &host_ips)?;
        let mut current_method = convert_method(req.method);
        let mut current_body = req.body.clone();
        let timeout = Duration::from_millis(req.timeout_ms.max(1000));
        let connect_timeout = timeout.min(Duration::from_secs(6));
        let max_sla_ms = req
            .verify_remote_ip_within_ms
            .unwrap_or(MAX_POST_RESPONSE_VERIFY_MS)
            .min(MAX_POST_RESPONSE_VERIFY_MS);
        let active_proxy_ip = detect_linux_http_proxy_ip();

        for hop in 0..=MAX_REDIRECT_HOPS {
            let mut client_builder = reqwest::Client::builder()
                .pool_max_idle_per_host(4)
                .redirect(Policy::none())
                .connect_timeout(connect_timeout)
                .timeout(timeout);
            let fallback_ip = if active_proxy_ip.is_none() {
                let (host, addrs) =
                    Self::resolve_and_validate_ssrf(&current_url, &host_ips).await?;
                let first_ip = addrs.first().map(|sa| sa.ip());
                client_builder = client_builder.resolve_to_addrs(&host, &addrs);
                first_ip
            } else {
                None
            };

            let client = client_builder
                .build()
                .map_err(|e| PlatformError::Other(format!("reqwest build error: {e}")))?;

            let mut builder = client.request(current_method.clone(), current_url.as_str());
            builder = builder.header(reqwest::header::CACHE_CONTROL, "no-store, no-cache");
            for (k, v) in &req.headers {
                builder = builder.header(k.as_str(), v.as_str());
            }
            if !current_body.is_empty()
                && current_method != reqwest::Method::GET
                && current_method != reqwest::Method::HEAD
            {
                builder = builder.body(current_body.clone());
            }

            let resp = builder
                .send()
                .await
                .map_err(|e| PlatformError::Other(format!("HTTP request failed: {e}")))?;

            let verify_start = Instant::now();
            let remote_ip = resp.remote_addr().map(|sa| sa.ip()).or(fallback_ip);
            let elapsed_ms = verify_start.elapsed().as_millis() as u64;
            if active_proxy_ip.is_some() && remote_ip == active_proxy_ip {
                if elapsed_ms > max_sla_ms.min(MAX_POST_RESPONSE_VERIFY_MS) {
                    return Err(PlatformError::PermissionDenied(format!(
                        "SSRF post-response remote IP verification exceeded {}ms SLA ({elapsed_ms}ms)",
                        max_sla_ms.min(MAX_POST_RESPONSE_VERIFY_MS)
                    )));
                }
            } else {
                validate_post_response_remote_ip(remote_ip, elapsed_ms, max_sla_ms, &host_ips)?;
            }

            let status = resp.status();
            if req.follow_redirects && status.is_redirection() && hop < MAX_REDIRECT_HOPS {
                if let Some(loc) = resp.headers().get(reqwest::header::LOCATION) {
                    let loc_str = loc.to_str().map_err(|_| {
                        PlatformError::InvalidInput("non-UTF-8 redirect Location".into())
                    })?;
                    let normalized_loc = nfkc_normalize_url_input(loc_str);
                    let joined = current_url.join(&normalized_loc).map_err(|e| {
                        PlatformError::InvalidInput(format!("invalid redirect URL: {e}"))
                    })?;
                    current_url = parse_and_validate_ssrf_url(joined.as_str(), &host_ips)?;
                    if status == reqwest::StatusCode::SEE_OTHER {
                        current_method = reqwest::Method::GET;
                        current_body.clear();
                    }
                    continue;
                }
            }

            let mut out_headers = BTreeMap::new();
            for (k, v) in resp.headers() {
                if let Ok(val) = v.to_str() {
                    out_headers.insert(k.as_str().to_string(), val.to_string());
                }
            }
            let body = resp
                .bytes()
                .await
                .map_err(|e| PlatformError::Other(format!("read HTTP body failed: {e}")))?
                .to_vec();

            return Ok(EphemeralHttpResponse {
                status: status.as_u16(),
                headers: out_headers,
                body,
                resolved_remote_ip: remote_ip,
            });
        }

        Err(PlatformError::Other("exceeded max redirect hops".into()))
    }

    async fn send_request_stream(
        &self,
        req: EphemeralHttpRequest,
    ) -> PlatformResult<EphemeralHttpStreamResponse> {
        let host_ips = LinuxNetworkAndTelemetry
            .list_host_interface_ips()
            .await
            .unwrap_or_else(|_| {
                vec![
                    IpAddr::V4(Ipv4Addr::LOCALHOST),
                    IpAddr::V6(Ipv6Addr::LOCALHOST),
                ]
            });

        let mut current_url = parse_and_validate_ssrf_url(&req.url, &host_ips)?;
        let mut current_method = convert_method(req.method);
        let mut current_body = req.body.clone();
        let timeout = Duration::from_millis(req.timeout_ms.max(1000));
        let connect_timeout = timeout.min(Duration::from_secs(6));
        let max_sla_ms = req
            .verify_remote_ip_within_ms
            .unwrap_or(MAX_POST_RESPONSE_VERIFY_MS)
            .min(MAX_POST_RESPONSE_VERIFY_MS);
        let active_proxy_ip = detect_linux_http_proxy_ip();

        for hop in 0..=MAX_REDIRECT_HOPS {
            let mut client_builder = reqwest::Client::builder()
                .pool_max_idle_per_host(4)
                .redirect(Policy::none())
                .connect_timeout(connect_timeout)
                .timeout(timeout);
            let fallback_ip = if active_proxy_ip.is_none() {
                let (host, addrs) =
                    Self::resolve_and_validate_ssrf(&current_url, &host_ips).await?;
                let first_ip = addrs.first().map(|sa| sa.ip());
                client_builder = client_builder.resolve_to_addrs(&host, &addrs);
                first_ip
            } else {
                None
            };

            let client = client_builder
                .build()
                .map_err(|e| PlatformError::Other(format!("reqwest build error: {e}")))?;

            let mut builder = client.request(current_method.clone(), current_url.as_str());
            builder = builder.header(reqwest::header::CACHE_CONTROL, "no-store, no-cache");
            for (k, v) in &req.headers {
                builder = builder.header(k.as_str(), v.as_str());
            }
            if !current_body.is_empty()
                && current_method != reqwest::Method::GET
                && current_method != reqwest::Method::HEAD
            {
                builder = builder.body(current_body.clone());
            }

            let mut resp = builder
                .send()
                .await
                .map_err(|e| PlatformError::Other(format!("HTTP request failed: {e}")))?;

            let verify_start = Instant::now();
            let remote_ip = resp.remote_addr().map(|sa| sa.ip()).or(fallback_ip);
            let elapsed_ms = verify_start.elapsed().as_millis() as u64;
            if active_proxy_ip.is_some() && remote_ip == active_proxy_ip {
                if elapsed_ms > max_sla_ms.min(MAX_POST_RESPONSE_VERIFY_MS) {
                    return Err(PlatformError::PermissionDenied(format!(
                        "SSRF post-response remote IP verification exceeded {}ms SLA ({elapsed_ms}ms)",
                        max_sla_ms.min(MAX_POST_RESPONSE_VERIFY_MS)
                    )));
                }
            } else {
                validate_post_response_remote_ip(remote_ip, elapsed_ms, max_sla_ms, &host_ips)?;
            }

            let status = resp.status();
            if req.follow_redirects && status.is_redirection() && hop < MAX_REDIRECT_HOPS {
                if let Some(loc) = resp.headers().get(reqwest::header::LOCATION) {
                    let loc_str = loc.to_str().map_err(|_| {
                        PlatformError::InvalidInput("non-UTF-8 redirect Location".into())
                    })?;
                    let normalized_loc = nfkc_normalize_url_input(loc_str);
                    let joined = current_url.join(&normalized_loc).map_err(|e| {
                        PlatformError::InvalidInput(format!("invalid redirect URL: {e}"))
                    })?;
                    current_url = parse_and_validate_ssrf_url(joined.as_str(), &host_ips)?;
                    if status == reqwest::StatusCode::SEE_OTHER {
                        current_method = reqwest::Method::GET;
                        current_body.clear();
                    }
                    continue;
                }
            }

            let mut out_headers = BTreeMap::new();
            for (k, v) in resp.headers() {
                if let Ok(val) = v.to_str() {
                    out_headers.insert(k.as_str().to_string(), val.to_string());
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
                headers: out_headers,
                resolved_remote_ip: remote_ip,
                chunks: rx,
            });
        }

        Err(PlatformError::Other("exceeded max redirect hops".into()))
    }

    async fn open_external_https(&self, url: &str) -> PlatformResult<()> {
        let normalized = nfkc_normalize_url_input(url);
        let parsed = Url::parse(&normalized)
            .map_err(|e| PlatformError::InvalidInput(format!("invalid URL: {e}")))?;
        if parsed.scheme() != "https" {
            return Err(PlatformError::InvalidInput(
                "external URL must use https://".into(),
            ));
        }
        let mut child = std::process::Command::new("xdg-open")
            .arg(parsed.as_str())
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()?;
        std::thread::spawn(move || {
            let _ = child.wait();
        });
        Ok(())
    }
}

#[derive(Debug, Default, Clone)]
pub struct LinuxLoopbackOAuthServer;

struct LinuxLoopbackOAuthListener {
    port: u16,
    timeout_secs: u64,
    completion_html: String,
    listener: tokio::sync::Mutex<Option<TcpListener>>,
    cancelled: Arc<AtomicBool>,
    cancel_notify: Arc<Notify>,
}

#[async_trait]
impl LoopbackOAuthListener for LinuxLoopbackOAuthListener {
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
            .ok_or_else(|| PlatformError::Conflict("OAuth listener already consumed".into()))?;

        let timeout = Duration::from_secs(if self.timeout_secs == 0 {
            300
        } else {
            self.timeout_secs
        });
        dictator_liberated_platform_common::network::receive_loopback_oauth_callback(
            listener,
            &self.cancel_notify,
            timeout,
            expected_state,
            &self.completion_html,
        ).await
    }

    async fn cancel(&self) -> PlatformResult<()> {
        self.cancelled.store(true, Ordering::SeqCst);
        self.cancel_notify.notify_one();
        Ok(())
    }
}

#[async_trait]
impl LoopbackOAuthServer for LinuxLoopbackOAuthServer {
    async fn bind_ipv4_loopback_oauth(
        &self,
        preferred_port: Option<u16>,
        timeout_secs: u64,
        completion_html: &str,
    ) -> PlatformResult<Box<dyn LoopbackOAuthListener>> {
        let addr = SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), preferred_port.unwrap_or(0));
        let listener = TcpListener::bind(addr).await?;
        let bound_port = listener.local_addr()?.port();
        Ok(Box::new(LinuxLoopbackOAuthListener {
            port: bound_port,
            timeout_secs,
            completion_html: completion_html.to_string(),
            listener: tokio::sync::Mutex::new(Some(listener)),
            cancelled: Arc::new(AtomicBool::new(false)),
            cancel_notify: Arc::new(Notify::new()),
        }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sort_resolved_addrs_prefers_ipv4_and_preserves_family_order() {
        let v6_a = SocketAddr::new(IpAddr::V6("2001:67c:4e8:f004::9".parse().unwrap()), 443);
        let v4_a = SocketAddr::new(IpAddr::V4(Ipv4Addr::new(149, 154, 167, 220)), 443);
        let v6_b = SocketAddr::new(IpAddr::V6("2001:67c:4e8:f004::a".parse().unwrap()), 443);
        let v4_b = SocketAddr::new(IpAddr::V4(Ipv4Addr::new(149, 154, 167, 221)), 443);

        let mut addrs = vec![v6_a, v4_a, v6_b, v4_b];
        sort_resolved_addrs_ipv4_first(&mut addrs);
        assert_eq!(addrs, vec![v4_a, v4_b, v6_a, v6_b]);
    }

    #[test]
    fn extract_proxy_ip_parses_http_and_socks_and_rejects_empty_or_hostname() {
        assert_eq!(
            extract_proxy_ip_from_str("http://127.0.0.1:2080"),
            Some(IpAddr::V4(Ipv4Addr::LOCALHOST))
        );
        assert_eq!(
            extract_proxy_ip_from_str("socks5://127.0.0.1:1080"),
            Some(IpAddr::V4(Ipv4Addr::LOCALHOST))
        );
        assert_eq!(extract_proxy_ip_from_str(""), None);
        assert_eq!(extract_proxy_ip_from_str("   "), None);
        assert_eq!(extract_proxy_ip_from_str("http://proxy.example.com:8080"), None);
    }
}

use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};

use url::Url;

use crate::error::{CoreError, CoreResult};

pub const MAX_POST_RESPONSE_VERIFY_MS: u64 = 3_000;

/// Normalizes Unicode compatibility characters (fullwidth ASCII, ideographic dots, circled/compat forms)
/// prior to URL parsing so homoglyph/NFKC SSRF bypasses are caught reliably.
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

/// Returns `true` if `ip` is non-public (loopback, private, link-local, CGNAT, multicast, unspecified, etc.)
/// or belongs to `host_interface_ips`.
#[must_use]
pub fn is_blocked_ip(ip: IpAddr, host_interface_ips: &[IpAddr]) -> bool {
    if host_interface_ips.contains(&ip) {
        return true;
    }
    match ip {
        IpAddr::V4(v4) => is_blocked_ipv4(v4),
        IpAddr::V6(v6) => is_blocked_ipv6(v6, host_interface_ips),
    }
}

#[must_use]
fn is_blocked_ipv4(v4: Ipv4Addr) -> bool {
    let o = v4.octets();
    v4.is_loopback()
        || v4.is_private()
        || v4.is_link_local()
        || v4.is_multicast()
        || v4.is_broadcast()
        || v4.is_unspecified()
        || v4.is_documentation()
        || o[0] == 0 // "this" network 0.0.0.0/8
        || (o[0] == 100 && (64..=127).contains(&o[1])) // CGNAT 100.64.0.0/10
        || (o[0] == 192 && o[1] == 0 && o[2] == 0) // IETF protocol assignments
        || (o[0] == 198 && (o[1] == 18 || o[1] == 19)) // Benchmarking 198.18.0.0/15
        || o[0] >= 240 // Reserved / future use
}

#[must_use]
fn is_blocked_ipv6(v6: Ipv6Addr, host_interface_ips: &[IpAddr]) -> bool {
    if let Some(mapped) = v6.to_ipv4_mapped() {
        return is_blocked_ip(IpAddr::V4(mapped), host_interface_ips);
    }
    let seg = v6.segments();
    // IPv4-compatible IPv6 ::/96 (deprecated RFC 4291, e.g. ::127.0.0.1, ::169.254.169.254)
    if seg[..6] == [0, 0, 0, 0, 0, 0] {
        return true;
    }
    // IPv4-translated IPv6 ::ffff:0:0/96 (SIIT RFC 2765, e.g. ::ffff:0:127.0.0.1, ::ffff:0:169.254.169.254)
    if seg[..6] == [0, 0, 0, 0, 0xffff, 0] {
        return true;
    }
    // 6to4 2002::/16 carrying embedded IPv4 in segments 1..=2
    if seg[0] == 0x2002 {
        let embedded = Ipv4Addr::new(
            (seg[1] >> 8) as u8,
            seg[1] as u8,
            (seg[2] >> 8) as u8,
            seg[2] as u8,
        );
        if is_blocked_ip(IpAddr::V4(embedded), host_interface_ips) {
            return true;
        }
    }
    v6.is_loopback()
        || v6.is_unspecified()
        || v6.is_multicast()
        || (seg[0] & 0xfe00) == 0xfc00 // Unique local fc00::/7
        || (seg[0] & 0xffc0) == 0xfe80 // Link-local fe80::/10
        || (seg[0] == 0x2001 && seg[1] == 0x0db8) // Documentation 2001:db8::/32
        || (seg[0] == 0x2001 && seg[1] == 0x0000) // Teredo 2001::/32
        || (seg[0] == 0x0064 && seg[1] == 0xff9b) // NAT64 well-known 64:ff9b::/96 & local 64:ff9b:1::/48
}

/// 3-stage SSRF defense guard (NFKC + pre-DNS + redirect hook + <= 3s post-response remote IP check).
pub struct SsrfGuard;

impl SsrfGuard {
    /// Stage 1: NFKC normalizes URL, validates HTTP/HTTPS scheme, rejects internal hostnames & literal private IPs.
    pub fn validate_url_stage1(raw_url: &str, host_interface_ips: &[IpAddr]) -> CoreResult<Url> {
        let normalized = nfkc_normalize_url_input(raw_url);
        let parsed = Url::parse(&normalized)
            .map_err(|e| CoreError::SsrfBlocked(format!("invalid URL: {e}")))?;

        match parsed.scheme() {
            "https" | "http" => {}
            other => {
                return Err(CoreError::SsrfBlocked(format!(
                    "disallowed URL scheme '{other}'"
                )));
            }
        }

        if !parsed.username().is_empty() || parsed.password().is_some() {
            return Err(CoreError::SsrfBlocked(
                "embedded URL userinfo is disallowed".into(),
            ));
        }

        let host = parsed
            .host_str()
            .filter(|h| !h.is_empty())
            .ok_or_else(|| CoreError::SsrfBlocked("URL missing host".into()))?;
        let lower = host
            .trim_matches(['[', ']'])
            .trim_end_matches('.')
            .to_ascii_lowercase();

        if lower == "localhost"
            || lower.ends_with(".localhost")
            || lower.ends_with(".local")
            || lower.ends_with(".internal")
            || lower == "metadata.google.internal"
        {
            return Err(CoreError::SsrfBlocked(format!(
                "blocked internal hostname '{host}'"
            )));
        }

        // Check numeric/obfuscated IP literal directly (including decimal/hex/octal IPv4 parsed by url::Url)
        if let Ok(ip) = lower.parse::<IpAddr>() {
            if is_blocked_ip(ip, host_interface_ips) {
                return Err(CoreError::SsrfBlocked(format!(
                    "blocked private/host IP literal {ip}"
                )));
            }
        }
        if let Some(url::Host::Ipv4(v4)) = parsed.host() {
            if is_blocked_ip(IpAddr::V4(v4), host_interface_ips) {
                return Err(CoreError::SsrfBlocked(format!("blocked IPv4 host {v4}")));
            }
        }
        if let Some(url::Host::Ipv6(v6)) = parsed.host() {
            if is_blocked_ip(IpAddr::V6(v6), host_interface_ips) {
                return Err(CoreError::SsrfBlocked(format!("blocked IPv6 host {v6}")));
            }
        }

        Ok(parsed)
    }

    /// Stage 2a: Pre-DNS check verifying every resolved IP address before socket connect.
    pub fn validate_pre_dns(
        raw_url: &str,
        resolved_ips: &[IpAddr],
        host_interface_ips: &[IpAddr],
    ) -> CoreResult<Url> {
        let parsed = Self::validate_url_stage1(raw_url, host_interface_ips)?;
        if resolved_ips.is_empty() {
            return Err(CoreError::SsrfBlocked(
                "DNS resolution returned zero addresses".into(),
            ));
        }
        for &ip in resolved_ips {
            if is_blocked_ip(ip, host_interface_ips) {
                return Err(CoreError::SsrfBlocked(format!(
                    "DNS resolved to blocked IP {ip} for host {}",
                    parsed.host_str().unwrap_or_default()
                )));
            }
        }
        Ok(parsed)
    }

    /// Stage 2b: Redirect target inspection (detects cross-host redirects and validates target URL).
    pub fn validate_redirect(
        from_url: &Url,
        to_raw_url: &str,
        resolved_ips: &[IpAddr],
        host_interface_ips: &[IpAddr],
        allow_cross_host: bool,
    ) -> CoreResult<(Url, bool)> {
        let normalized = nfkc_normalize_url_input(to_raw_url);
        let target = from_url
            .join(&normalized)
            .map_err(|e| CoreError::SsrfBlocked(format!("invalid redirect target: {e}")))?;
        let cross_host = from_url.host_str() != target.host_str();
        if cross_host && !allow_cross_host {
            return Err(CoreError::SsrfBlocked(format!(
                "cross-host redirect blocked from {:?} to {:?}",
                from_url.host_str(),
                target.host_str()
            )));
        }
        let validated = Self::validate_pre_dns(target.as_str(), resolved_ips, host_interface_ips)?;
        Ok((validated, cross_host))
    }

    /// Stage 3: Post-response remote IP verification within the 3-second SLA window.
    pub fn validate_post_response(
        remote_ip: Option<IpAddr>,
        verification_elapsed_ms: u64,
        host_interface_ips: &[IpAddr],
    ) -> CoreResult<()> {
        if verification_elapsed_ms > MAX_POST_RESPONSE_VERIFY_MS {
            return Err(CoreError::SsrfBlocked(format!(
                "post-response remote IP check exceeded {MAX_POST_RESPONSE_VERIFY_MS}ms SLA ({verification_elapsed_ms}ms)"
            )));
        }
        let ip = remote_ip.ok_or_else(|| {
            CoreError::SsrfBlocked("missing resolved remote IP on response".into())
        })?;
        if is_blocked_ip(ip, host_interface_ips) {
            return Err(CoreError::SsrfBlocked(format!(
                "DNS rebinding / post-response IP blocked: {ip}"
            )));
        }
        Ok(())
    }
}

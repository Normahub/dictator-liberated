//! Contract 2.8: Linux `/proc/net/route`, interface IPs (`getifaddrs`), VPN classification & host telemetry.

use std::collections::HashSet;
use std::ffi::CStr;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};
use std::path::Path;

use async_trait::async_trait;
use dictator_liberated_platform_common::{
    HostTelemetry, NetworkAndTelemetry, PlatformError, PlatformResult, VpnTopology,
};

#[derive(Debug, Default, Clone)]
pub struct LinuxNetworkAndTelemetry;

fn is_vpn_interface_name(iface: &str) -> bool {
    let lower = iface.to_ascii_lowercase();
    lower.starts_with("tun")
        || lower.starts_with("tap")
        || lower.starts_with("wg")
        || lower.starts_with("ppp")
        || lower.starts_with("utun")
        || lower.starts_with("tailscale")
        || lower.starts_with("nordlynx")
        || lower.starts_with("proton")
        || lower.starts_with("mullvad")
        || Path::new(&format!("/sys/class/net/{iface}/tun_flags")).exists()
}

/// Pure classifier over `/proc/net/route` contents and active VPN interface set.
#[must_use]
pub fn classify_vpn_from_routes(route_table: &str, vpn_ifaces: &HashSet<String>) -> VpnTopology {
    let mut default_ifaces = Vec::new();
    let mut active_vpn_routes = false;

    for line in route_table.lines().skip(1) {
        let cols: Vec<&str> = line.split_whitespace().collect();
        if cols.len() < 8 {
            continue;
        }
        let iface = cols[0];
        let dest = cols[1];
        let flags = u32::from_str_radix(cols[3], 16).unwrap_or(0);
        // RTF_UP = 0x1
        if (flags & 0x1) == 0 || iface == "lo" {
            continue;
        }
        let is_vpn = vpn_ifaces.contains(iface) || is_vpn_interface_name(iface);
        if dest == "00000000" {
            default_ifaces.push((iface.to_string(), is_vpn));
        } else if is_vpn {
            active_vpn_routes = true;
        }
    }

    if default_ifaces.iter().any(|(_, is_vpn)| *is_vpn) {
        VpnTopology::FullTunnel
    } else if active_vpn_routes || !vpn_ifaces.is_empty() {
        VpnTopology::SplitTunnel
    } else {
        VpnTopology::None
    }
}

fn active_vpn_interfaces_sysfs() -> HashSet<String> {
    let mut out = HashSet::new();
    let Ok(entries) = std::fs::read_dir("/sys/class/net") else {
        return out;
    };
    for entry in entries.flatten() {
        let name = entry.file_name().to_string_lossy().to_string();
        if name == "lo" {
            continue;
        }
        if is_vpn_interface_name(&name) {
            let operstate = std::fs::read_to_string(entry.path().join("operstate"))
                .unwrap_or_default()
                .trim()
                .to_string();
            if operstate == "up" || operstate == "unknown" || operstate.is_empty() {
                out.insert(name);
            }
        }
    }
    out
}

fn enumerate_interface_ips_sync() -> PlatformResult<Vec<IpAddr>> {
    struct IfAddrsGuard(*mut libc::ifaddrs);
    impl Drop for IfAddrsGuard {
        fn drop(&mut self) {
            if !self.0.is_null() {
                // SAFETY: `self.0` was allocated by `getifaddrs`.
                unsafe { libc::freeifaddrs(self.0) };
            }
        }
    }

    let mut head: *mut libc::ifaddrs = std::ptr::null_mut();
    // SAFETY: `head` receives linked list pointer from `getifaddrs`.
    let rc = unsafe { libc::getifaddrs(&raw mut head) };
    if rc != 0 {
        return Err(PlatformError::Io(std::io::Error::last_os_error()));
    }
    let _guard = IfAddrsGuard(head);

    let mut ips = Vec::new();
    let mut cur = head;
    while !cur.is_null() {
        // SAFETY: `cur` is a non-null node in the linked list returned by `getifaddrs`.
        let ifa = unsafe { &*cur };
        if !ifa.ifa_addr.is_null() {
            // SAFETY: `ifa_addr` points to a valid `sockaddr`.
            let family = unsafe { (*ifa.ifa_addr).sa_family as i32 };
            if family == libc::AF_INET {
                // SAFETY: `sa_family == AF_INET` guarantees `sockaddr_in` layout.
                let sa_in = unsafe { &*(ifa.ifa_addr.cast::<libc::sockaddr_in>()) };
                let ip = Ipv4Addr::from(u32::from_be(sa_in.sin_addr.s_addr));
                if !ips.contains(&IpAddr::V4(ip)) {
                    ips.push(IpAddr::V4(ip));
                }
            } else if family == libc::AF_INET6 {
                // SAFETY: `sa_family == AF_INET6` guarantees `sockaddr_in6` layout.
                let sa_in6 = unsafe { &*(ifa.ifa_addr.cast::<libc::sockaddr_in6>()) };
                let ip = Ipv6Addr::from(sa_in6.sin6_addr.s6_addr);
                if !ips.contains(&IpAddr::V6(ip)) {
                    ips.push(IpAddr::V6(ip));
                }
            }
        }
        cur = ifa.ifa_next;
    }
    Ok(ips)
}

fn read_os_version() -> String {
    if let Ok(os_release) = std::fs::read_to_string("/etc/os-release") {
        for line in os_release.lines() {
            if let Some(rest) = line.strip_prefix("PRETTY_NAME=") {
                return rest.trim().trim_matches('"').to_string();
            }
        }
    }
    // SAFETY: `uname` fills zeroed `utsname` struct.
    let mut uts: libc::utsname = unsafe { std::mem::zeroed() };
    if unsafe { libc::uname(&raw mut uts) } == 0 {
        let sys = unsafe { CStr::from_ptr(uts.sysname.as_ptr()) }.to_string_lossy();
        let rel = unsafe { CStr::from_ptr(uts.release.as_ptr()) }.to_string_lossy();
        return format!("{sys} {rel}");
    }
    "Linux".into()
}

fn read_hardware_model() -> String {
    for path in [
        "/sys/devices/virtual/dmi/id/product_name",
        "/sys/devices/virtual/dmi/id/board_name",
        "/proc/device-tree/model",
    ] {
        if let Ok(s) = std::fs::read_to_string(path) {
            let trimmed = s.trim_matches('\0').trim();
            if !trimmed.is_empty() {
                return trimmed.to_string();
            }
        }
    }
    format!("Linux {}", std::env::consts::ARCH)
}

fn read_processor_brand() -> String {
    if let Ok(cpuinfo) = std::fs::read_to_string("/proc/cpuinfo") {
        for line in cpuinfo.lines() {
            if let Some(rest) = line.strip_prefix("model name") {
                if let Some((_, val)) = rest.split_once(':') {
                    let trimmed = val.trim();
                    if !trimmed.is_empty() {
                        return trimmed.to_string();
                    }
                }
            }
        }
    }
    std::env::consts::ARCH.to_string()
}

fn read_physical_ram_bytes() -> u64 {
    if let Ok(meminfo) = std::fs::read_to_string("/proc/meminfo") {
        for line in meminfo.lines() {
            if let Some(rest) = line.strip_prefix("MemTotal:") {
                let kb = rest
                    .split_whitespace()
                    .next()
                    .and_then(|v| v.parse::<u64>().ok())
                    .unwrap_or(0);
                return kb.saturating_mul(1024);
            }
        }
    }
    0
}

fn read_timezone() -> String {
    if let Ok(tz) = std::env::var("TZ") {
        if !tz.trim().is_empty() {
            return tz;
        }
    }
    if let Ok(target) = std::fs::read_link("/etc/localtime") {
        let s = target.to_string_lossy();
        if let Some((_, zone)) = s.split_once("zoneinfo/") {
            return zone.to_string();
        }
    }
    if let Ok(tz) = std::fs::read_to_string("/etc/timezone") {
        let trimmed = tz.trim();
        if !trimmed.is_empty() {
            return trimmed.to_string();
        }
    }
    "UTC".into()
}

fn read_free_disk_bytes(path: &Path) -> u64 {
    let mut probe = path.to_path_buf();
    while !probe.exists() {
        if !probe.pop() {
            probe = Path::new("/").to_path_buf();
            break;
        }
    }
    let Ok(cpath) = std::ffi::CString::new(probe.as_os_str().as_encoded_bytes()) else {
        return 0;
    };
    // SAFETY: `statvfs` initialized to zero before kernel fills it.
    let mut vfs: libc::statvfs = unsafe { std::mem::zeroed() };
    if unsafe { libc::statvfs(cpath.as_ptr(), &raw mut vfs) } == 0 {
        (vfs.f_bavail as u64).saturating_mul(vfs.f_frsize as u64)
    } else {
        0
    }
}

#[async_trait]
impl NetworkAndTelemetry for LinuxNetworkAndTelemetry {
    async fn classify_vpn(&self) -> PlatformResult<VpnTopology> {
        let route_table = tokio::fs::read_to_string("/proc/net/route")
            .await
            .unwrap_or_default();
        let vpn_ifaces = active_vpn_interfaces_sysfs();
        Ok(classify_vpn_from_routes(&route_table, &vpn_ifaces))
    }

    async fn list_host_interface_ips(&self) -> PlatformResult<Vec<IpAddr>> {
        enumerate_interface_ips_sync()
    }

    async fn collect_host_telemetry(
        &self,
        storage_path: Option<&Path>,
    ) -> PlatformResult<HostTelemetry> {
        let logical_cpus = std::thread::available_parallelism()
            .map(|n| n.get() as u32)
            .unwrap_or(1);
        let locale = std::env::var("LC_ALL")
            .or_else(|_| std::env::var("LANG"))
            .unwrap_or_else(|_| "en_US.UTF-8".into());
        let free_disk_bytes = read_free_disk_bytes(storage_path.unwrap_or_else(|| Path::new("/")));

        Ok(HostTelemetry {
            os_version: read_os_version(),
            hardware_model: read_hardware_model(),
            processor_brand: read_processor_brand(),
            physical_ram_bytes: read_physical_ram_bytes(),
            logical_cpus,
            locale,
            timezone: read_timezone(),
            free_disk_bytes,
        })
    }
}

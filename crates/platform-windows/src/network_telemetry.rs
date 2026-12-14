//! Contract 2.8: Windows VPN topology, adapter IPs & host system telemetry.

#[cfg(target_os = "windows")]
mod win {
    use std::net::{IpAddr, UdpSocket};
    use std::path::{Path, PathBuf};
    use std::sync::{Mutex, OnceLock};
    use std::time::{Duration, Instant};

    use async_trait::async_trait;
    use dictator_liberated_platform_common::{
        HostTelemetry, NetworkAndTelemetry, PlatformResult, VpnTopology,
    };

    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    const IPCONFIG_TIMEOUT: Duration = Duration::from_secs(2);
    const HOST_IPS_CACHE_TTL: Duration = Duration::from_secs(30);
    static HOST_IPS_CACHE: OnceLock<Mutex<Option<(Instant, Vec<IpAddr>)>>> = OnceLock::new();

    #[repr(C)]
    struct MemoryStatusEx {
        dw_length: u32,
        dw_memory_load: u32,
        ull_total_phys: u64,
        ull_avail_phys: u64,
        ull_total_page_file: u64,
        ull_avail_page_file: u64,
        ull_total_virtual: u64,
        ull_avail_virtual: u64,
        ull_avail_extended_virtual: u64,
    }

    #[link(name = "kernel32")]
    extern "system" {
        fn GlobalMemoryStatusEx(lpBuffer: *mut MemoryStatusEx) -> i32;
    }

    #[derive(Debug, Default, Clone)]
    pub struct WindowsNetworkAndTelemetry;

    #[async_trait]
    impl NetworkAndTelemetry for WindowsNetworkAndTelemetry {
        async fn classify_vpn(&self) -> PlatformResult<VpnTopology> {
            let out = tokio::time::timeout(
                IPCONFIG_TIMEOUT,
                tokio::process::Command::new("ipconfig.exe")
                    .arg("/all")
                    .creation_flags(CREATE_NO_WINDOW)
                    .output(),
            )
            .await;
            if let Ok(Ok(o)) = out {
                let text = String::from_utf8_lossy(&o.stdout).to_ascii_lowercase();
                if text.contains("wireguard")
                    || text.contains("wintun")
                    || text.contains("openvpn")
                    || text.contains("tailscale")
                    || text.contains("vpn")
                {
                    return Ok(VpnTopology::SplitTunnel);
                }
            }
            Ok(VpnTopology::None)
        }

        async fn list_host_interface_ips(&self) -> PlatformResult<Vec<IpAddr>> {
            let cache = HOST_IPS_CACHE.get_or_init(|| Mutex::new(None));
            if let Ok(guard) = cache.lock() {
                if let Some((captured_at, cached)) = guard.as_ref() {
                    if captured_at.elapsed() < HOST_IPS_CACHE_TTL {
                        return Ok(cached.clone());
                    }
                }
            }
            let mut ips = vec![
                IpAddr::V4(std::net::Ipv4Addr::LOCALHOST),
                IpAddr::V6(std::net::Ipv6Addr::LOCALHOST),
            ];
            // Fast (<1ms) primary outbound local IP probe via UDP socket without sending packets.
            if let Ok(sock) = UdpSocket::bind("0.0.0.0:0") {
                if sock.connect("8.8.8.8:80").is_ok() {
                    if let Ok(addr) = sock.local_addr() {
                        let ip = addr.ip();
                        if !ips.contains(&ip) {
                            ips.push(ip);
                        }
                    }
                }
            }
            // Fast non-PowerShell interface IP enumeration via ipconfig.exe (bounded to 2s).
            if let Ok(Ok(out)) = tokio::time::timeout(
                IPCONFIG_TIMEOUT,
                tokio::process::Command::new("ipconfig.exe")
                    .creation_flags(CREATE_NO_WINDOW)
                    .output(),
            )
            .await
            {
                for line in String::from_utf8_lossy(&out.stdout).lines() {
                    let Some((_, rhs)) = line.split_once(':') else {
                        continue;
                    };
                    let token = rhs
                        .trim()
                        .split('(')
                        .next()
                        .unwrap_or("")
                        .trim();
                    let cleaned = token.split('%').next().unwrap_or(token).trim();
                    if let Ok(ip) = cleaned.parse::<IpAddr>() {
                        if !ips.contains(&ip) {
                            ips.push(ip);
                        }
                    }
                }
            }
            if let Ok(mut guard) = cache.lock() {
                *guard = Some((Instant::now(), ips.clone()));
            }
            Ok(ips)
        }

        async fn collect_host_telemetry(
            &self,
            storage_path: Option<&Path>,
        ) -> PlatformResult<HostTelemetry> {
            let mut mem = MemoryStatusEx {
                dw_length: std::mem::size_of::<MemoryStatusEx>() as u32,
                dw_memory_load: 0,
                ull_total_phys: 0,
                ull_avail_phys: 0,
                ull_total_page_file: 0,
                ull_avail_page_file: 0,
                ull_total_virtual: 0,
                ull_avail_virtual: 0,
                ull_avail_extended_virtual: 0,
            };
            unsafe {
                GlobalMemoryStatusEx(&raw mut mem);
            }
            let logical_cpus = std::thread::available_parallelism()
                .map(|n| n.get() as u32)
                .unwrap_or(1);
            let disk_probe_path = storage_path
                .map(Path::to_path_buf)
                .or_else(|| std::env::var_os("USERPROFILE").map(PathBuf::from))
                .or_else(|| std::env::var_os("HOMEDRIVE").map(|d| PathBuf::from(format!("{}\\", d.to_string_lossy()))))
                .unwrap_or_else(|| PathBuf::from(r"C:\"));
            let free_disk_bytes = crate::fs_atomic::free_disk_bytes_for_path(&disk_probe_path);
            Ok(HostTelemetry {
                os_version: "Windows 10/11 x86_64".into(),
                hardware_model: std::env::var("COMPUTERNAME").unwrap_or_else(|_| "PC".into()),
                processor_brand: std::env::var("PROCESSOR_IDENTIFIER")
                    .unwrap_or_else(|_| "x86_64".into()),
                physical_ram_bytes: mem.ull_total_phys,
                logical_cpus,
                locale: "en-US".into(),
                timezone: "UTC".into(),
                free_disk_bytes,
            })
        }
    }
}

#[cfg(target_os = "windows")]
pub use win::WindowsNetworkAndTelemetry;

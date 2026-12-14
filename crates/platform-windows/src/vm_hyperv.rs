//! Contract 2.1: Windows Hyper-V / WHPX / QEMU + SLIRP/loopback bridge hypervisor adapter.
//!
//! All Windows OS calls are strictly gated under `#[cfg(target_os = "windows")]`.

use std::path::{Path, PathBuf};
use std::time::Duration;

use dictator_liberated_platform_common::vm::detect_disk_format;
use dictator_liberated_platform_common::{DiskKind, VmBootSpec};
use tokio::io::AsyncReadExt;
use uuid::Uuid;

pub const SLIRP_BRIDGE_AUTH_PREFIX: &[u8] = b"DICTATOR-SLIRP-AUTH ";
pub const SLIRP_BRIDGE_TOKEN_HEX_LEN: usize = 64;
pub const SLIRP_BRIDGE_HANDSHAKE_LEN: usize =
    SLIRP_BRIDGE_AUTH_PREFIX.len() + SLIRP_BRIDGE_TOKEN_HEX_LEN + 1;

/// Generates a 256-bit (64 lowercase hex char) per-boot bridge authentication token.
#[must_use]
pub fn generate_bridge_token_hex() -> String {
    format!("{}{}", Uuid::new_v4().simple(), Uuid::new_v4().simple())
}

/// Constant-time byte-slice comparison for authentication tokens.
#[must_use]
pub fn constant_time_eq(a: &[u8], b: &[u8]) -> bool {
    if a.len() != b.len() {
        return false;
    }
    let mut diff = 0u8;
    for (&x, &y) in a.iter().zip(b.iter()) {
        diff |= x ^ y;
    }
    diff == 0
}

/// Validates a fixed-length `DICTATOR-SLIRP-AUTH <64-hex>\n` preamble in constant time.
#[must_use]
pub fn validate_slirp_bridge_handshake(preamble: &[u8], expected_token: &str) -> bool {
    if preamble.len() != SLIRP_BRIDGE_HANDSHAKE_LEN
        || expected_token.len() != SLIRP_BRIDGE_TOKEN_HEX_LEN
        || !expected_token.bytes().all(|b| b.is_ascii_hexdigit())
    {
        return false;
    }
    if !constant_time_eq(&preamble[..SLIRP_BRIDGE_AUTH_PREFIX.len()], SLIRP_BRIDGE_AUTH_PREFIX) {
        return false;
    }
    if preamble[SLIRP_BRIDGE_HANDSHAKE_LEN - 1] != b'\n' {
        return false;
    }
    let received =
        &preamble[SLIRP_BRIDGE_AUTH_PREFIX.len()..SLIRP_BRIDGE_HANDSHAKE_LEN - 1];
    let mut normalized_recv = [0u8; SLIRP_BRIDGE_TOKEN_HEX_LEN];
    let mut normalized_exp = [0u8; SLIRP_BRIDGE_TOKEN_HEX_LEN];
    for (dst, &src) in normalized_recv.iter_mut().zip(received.iter()) {
        *dst = src.to_ascii_lowercase();
    }
    for (dst, &src) in normalized_exp.iter_mut().zip(expected_token.as_bytes().iter()) {
        *dst = src.to_ascii_lowercase();
    }
    constant_time_eq(&normalized_recv, &normalized_exp)
}

/// Reads and verifies the fixed-length SLIRP bridge authentication preamble with a timeout,
/// leaving the stream positioned at byte 0 of the subsequent HTTP request.
pub async fn read_and_verify_slirp_handshake<S>(
    stream: &mut S,
    expected_token: &str,
    timeout: Duration,
) -> bool
where
    S: tokio::io::AsyncRead + Unpin,
{
    let mut buf = [0u8; SLIRP_BRIDGE_HANDSHAKE_LEN];
    match tokio::time::timeout(timeout, stream.read_exact(&mut buf)).await {
        Ok(Ok(_)) => validate_slirp_bridge_handshake(&buf, expected_token),
        _ => false,
    }
}

/// Encodes a minimal SMBIOS Type 2 (Baseboard Information) binary structure whose
/// Serial Number field (string index 1) carries `serial`. Linux exposes this at
/// `/sys/class/dmi/id/board_serial` with mode `0400 root:root`.
#[must_use]
pub fn encode_smbios_type2_board_serial(serial: &str) -> Vec<u8> {
    let sanitized: Vec<u8> = serial
        .bytes()
        .filter(|&b| b != 0 && b != b'\r' && b != b'\n')
        .collect();
    let mut table = Vec::with_capacity(15 + sanitized.len() + 2);
    table.push(2); // Type 2: Baseboard Information
    table.push(15); // Formatted section length
    table.extend_from_slice(&0x0200u16.to_le_bytes()); // Handle
    table.push(0); // Manufacturer
    table.push(0); // Product
    table.push(0); // Version
    table.push(1); // Serial Number -> string #1
    table.push(0); // Asset Tag
    table.push(0); // Feature Flags
    table.push(0); // Location in Chassis
    table.extend_from_slice(&0x0000u16.to_le_bytes()); // Chassis Handle
    table.push(0x0A); // Board Type: Motherboard
    table.push(0); // Number of Contained Object Handles
    table.extend_from_slice(&sanitized);
    table.push(0); // String #1 NUL terminator
    table.push(0); // Structure terminator
    table
}

/// Encodes a minimal SMBIOS Type 3 (System Enclosure / Chassis) binary structure whose
/// Serial Number field (string index 1) carries `serial`. Linux exposes this at
/// `/sys/class/dmi/id/chassis_serial` with mode `0400 root:root`.
#[must_use]
pub fn encode_smbios_type3_chassis_serial(serial: &str) -> Vec<u8> {
    let sanitized: Vec<u8> = serial
        .bytes()
        .filter(|&b| b != 0 && b != b'\r' && b != b'\n')
        .collect();
    let mut table = Vec::with_capacity(13 + sanitized.len() + 2);
    table.push(3); // Type 3: System Enclosure / Chassis
    table.push(13); // Formatted section length (SMBIOS 2.0)
    table.extend_from_slice(&0x0300u16.to_le_bytes()); // Handle
    table.push(0); // Manufacturer
    table.push(0x01); // Chassis Type: Other
    table.push(0); // Version
    table.push(1); // Serial Number -> string #1
    table.push(0); // Asset Tag Number
    table.push(0x03); // Boot-up State: Safe
    table.push(0x03); // Power Supply State: Safe
    table.push(0x03); // Thermal State: Safe
    table.push(0x03); // Security Status: None
    table.extend_from_slice(&sanitized);
    table.push(0); // String #1 NUL terminator
    table.push(0); // Structure terminator
    table
}

/// Dynamic loopback ports wired between Windows host and QEMU guest.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct WindowsQemuBridgePorts {
    pub qmp_port: u16,
    pub maint_port: Option<u16>,
    pub host_proxy_port: Option<u16>,
    /// Optional binary SMBIOS Type 2 file carrying per-boot host proxy bridge token (never in CLI args).
    pub host_proxy_smbios_file: Option<PathBuf>,
    /// Optional binary SMBIOS Type 3 file carrying per-boot maintenance console token (never in CLI args).
    pub maint_smbios_file: Option<PathBuf>,
    /// Pairs of `(guest_port, host_loopback_port)` forwarded via QEMU SLIRP `hostfwd`.
    pub hostfwd_guest_to_host: Vec<(u16, u16)>,
}

fn escape_qemu_opt_value(path: &Path) -> String {
    path.display().to_string().replace(',', ",,")
}

/// Builds deterministic WHPX/TCG QEMU command-line arguments on Windows 10/11 x86_64
/// with explicit loopback bridge ports (`qmp`, `maint`, `host_proxy`, and SLIRP `hostfwd`).
#[must_use]
pub fn build_whpx_qemu_args_with_ports(
    spec: &VmBootSpec,
    ovmf_code_path: Option<&Path>,
    ports: &WindowsQemuBridgePorts,
    whpx_available: bool,
) -> Vec<String> {
    let mut args = Vec::new();
    if whpx_available {
        args.push("-machine".into());
        args.push("q35,accel=whpx:tcg,kernel-irqchip=off".into());
    } else {
        args.push("-machine".into());
        args.push("q35".into());
        args.push("-accel".into());
        args.push("tcg,thread=multi".into());
        args.push("-cpu".into());
        args.push("max".into());
    }
    args.push("-smp".into());
    args.push(spec.cpus.max(1).to_string());
    args.push("-m".into());
    args.push(spec.ram_mb.max(256).to_string());
    args.push("-uuid".into());
    args.push(spec.machine_id.to_string());
    args.push("-nodefaults".into());

    if let Some(ovmf) = ovmf_code_path {
        args.push("-drive".into());
        args.push(format!(
            "if=pflash,format=raw,readonly=on,file={}",
            escape_qemu_opt_value(ovmf)
        ));
        args.push("-drive".into());
        args.push(format!(
            "if=pflash,format=raw,file={}",
            escape_qemu_opt_value(&spec.efi_vars_path)
        ));
    }

    for (idx, disk) in spec.disks.iter().enumerate() {
        let id = format!("disk{idx}");
        let escaped = escape_qemu_opt_value(&disk.path);
        match disk.kind {
            DiskKind::SeedIso => {
                args.push("-drive".into());
                args.push(format!(
                    "id={id},if=none,media=cdrom,readonly=on,file={escaped}"
                ));
                args.push("-device".into());
                args.push(format!("ide-cd,drive={id}"));
            }
            DiskKind::Base | DiskKind::Working | DiskKind::Maintenance => {
                let ro = if disk.read_only { ",readonly=on" } else { "" };
                args.push("-drive".into());
                let format = detect_disk_format(&disk.path);
                args.push(format!("id={id},if=none,format={format}{ro},file={escaped}"));
                args.push("-device".into());
                args.push(format!("virtio-blk-pci,drive={id}"));
            }
        }
    }

    args.push("-device".into());
    args.push("virtio-rng-pci".into());
    args.push("-device".into());
    args.push("virtio-balloon-pci,id=balloon0".into());

    // Always attach QEMU SLIRP user networking on Windows so hostfwd reaches guest services;
    // when internet is disabled, enable `restrict=on` to block outbound routing.
    let mut netdev = String::from("user,id=net0,ipv6=off");
    if !spec.nat_enabled {
        netdev.push_str(",restrict=on");
    }
    if ports.hostfwd_guest_to_host.is_empty() {
        netdev.push_str(",hostfwd=tcp:127.0.0.1:5900-:5900");
    } else {
        for &(guest_port, host_port) in &ports.hostfwd_guest_to_host {
            netdev.push_str(&format!(
                ",hostfwd=tcp:127.0.0.1:{host_port}-:{guest_port}"
            ));
        }
    }
    args.push("-netdev".into());
    args.push(netdev);
    args.push("-device".into());
    args.push("virtio-net-pci,netdev=net0".into());

    if let Some(proxy_port) = ports.host_proxy_port {
        args.push("-smbios".into());
        args.push(format!("type=1,version=dictator-proxy:{proxy_port}"));
    }
    if let Some(ref smbios_path) = ports.host_proxy_smbios_file {
        args.push("-smbios".into());
        args.push(format!("file={}", escape_qemu_opt_value(smbios_path)));
    }
    if let Some(ref smbios_path) = ports.maint_smbios_file {
        args.push("-smbios".into());
        args.push(format!("file={}", escape_qemu_opt_value(smbios_path)));
    }

    if spec.display_enabled {
        args.push("-device".into());
        args.push("virtio-vga".into());
        args.push("-device".into());
        args.push("virtio-keyboard-pci".into());
        args.push("-device".into());
        args.push("virtio-mouse-pci".into());
        args.push("-vnc".into());
        args.push("127.0.0.1:0".into());
    } else {
        args.push("-display".into());
        args.push("none".into());
    }

    args.push("-chardev".into());
    args.push(format!(
        "file,id=serial0,path={}",
        escape_qemu_opt_value(&spec.serial_log_path)
    ));
    args.push("-serial".into());
    args.push("chardev:serial0".into());

    if let Some(maint_port) = ports.maint_port {
        args.push("-device".into());
        args.push("virtio-serial-pci".into());
        args.push("-chardev".into());
        args.push(format!(
            "socket,id=maint0,host=127.0.0.1,port={maint_port},server=on,wait=off"
        ));
        args.push("-device".into());
        args.push("virtserialport,chardev=maint0,name=org.dictator-liberated.maintenance".into());
    }

    args.push("-qmp".into());
    args.push(format!("tcp:127.0.0.1:{},server=on,wait=off", ports.qmp_port));

    args
}

/// Builds deterministic WHPX-accelerated QEMU command-line arguments on Windows 10/11 x86_64.
#[must_use]
pub fn build_whpx_qemu_args(
    spec: &VmBootSpec,
    ovmf_code_path: Option<&Path>,
    qmp_port: u16,
    whpx_available: bool,
) -> Vec<String> {
    let ports = WindowsQemuBridgePorts {
        qmp_port,
        maint_port: None,
        host_proxy_port: None,
        host_proxy_smbios_file: None,
        maint_smbios_file: None,
        hostfwd_guest_to_host: Vec::new(),
    };
    build_whpx_qemu_args_with_ports(spec, ovmf_code_path, &ports, whpx_available)
}

fn private_windows_qemu_dirs() -> Vec<PathBuf> {
    let mut dirs = Vec::new();
    if let Ok(home) = std::env::var("DICTATOR_LIBERATED_HOME") {
        let trimmed = home.trim();
        if !trimmed.is_empty() {
            dirs.push(PathBuf::from(trimmed).join("runtimes").join("qemu"));
        }
    }
    if let Ok(profile) = std::env::var("USERPROFILE") {
        let trimmed = profile.trim();
        if !trimmed.is_empty() {
            dirs.push(
                PathBuf::from(trimmed)
                    .join(".dictator-liberated")
                    .join("runtimes")
                    .join("qemu"),
            );
        }
    }
    dirs
}

fn find_in_path(binary: &str) -> Option<PathBuf> {
    let path_var = std::env::var_os("PATH")?;
    for dir in std::env::split_paths(&path_var) {
        let candidate = dir.join(binary);
        if candidate.is_file() {
            return Some(candidate);
        }
    }
    None
}

/// Resolves `qemu-system-x86_64.exe` from private `runtimes/qemu` FIRST, then `C:\Program Files\qemu\`, then `PATH`.
#[must_use]
pub fn resolve_windows_qemu_path() -> Option<PathBuf> {
    for dir in private_windows_qemu_dirs() {
        for rel in ["qemu-system-x86_64.exe", "bin\\qemu-system-x86_64.exe"] {
            let candidate = dir.join(rel);
            if candidate.is_file() {
                return Some(candidate);
            }
        }
    }
    let candidates = [
        r"C:\Program Files\qemu\qemu-system-x86_64.exe",
        r"C:\Program Files (x86)\qemu\qemu-system-x86_64.exe",
    ];
    candidates
        .iter()
        .map(PathBuf::from)
        .find(|p| p.is_file())
        .or_else(|| find_in_path("qemu-system-x86_64.exe"))
}

/// Resolves `qemu-img.exe` from private `runtimes/qemu` FIRST, then `C:\Program Files\qemu\`, then `PATH`.
#[must_use]
pub fn resolve_windows_qemu_img_path() -> Option<PathBuf> {
    for dir in private_windows_qemu_dirs() {
        for rel in ["qemu-img.exe", "bin\\qemu-img.exe"] {
            let candidate = dir.join(rel);
            if candidate.is_file() {
                return Some(candidate);
            }
        }
    }
    let candidates = [
        r"C:\Program Files\qemu\qemu-img.exe",
        r"C:\Program Files (x86)\qemu\qemu-img.exe",
    ];
    candidates
        .iter()
        .map(PathBuf::from)
        .find(|p| p.is_file())
        .or_else(|| find_in_path("qemu-img.exe"))
}

/// Resolves OVMF UEFI firmware pair `(code, vars)` from private `runtimes/qemu/share` FIRST,
/// then `C:\Program Files\qemu\share\`.
#[must_use]
pub fn resolve_windows_ovmf_pair() -> (Option<PathBuf>, Option<PathBuf>) {
    let pair_names = [
        ("edk2-x86_64-code.fd", "edk2-i386-vars.fd"),
        ("OVMF_CODE.4m.fd", "OVMF_VARS.4m.fd"),
        ("OVMF_CODE.fd", "OVMF_VARS.fd"),
    ];
    for dir in private_windows_qemu_dirs() {
        let share = dir.join("share");
        for (code_name, vars_name) in pair_names {
            let code = share.join(code_name);
            if code.is_file() {
                let vars = share.join(vars_name);
                return (Some(code), vars.is_file().then_some(vars));
            }
        }
    }
    let sys_shares = [
        PathBuf::from(r"C:\Program Files\qemu\share"),
        PathBuf::from(r"C:\Program Files (x86)\qemu\share"),
    ];
    for share in sys_shares {
        for (code_name, vars_name) in pair_names {
            let code = share.join(code_name);
            if code.is_file() {
                let vars = share.join(vars_name);
                return (Some(code), vars.is_file().then_some(vars));
            }
        }
    }
    (None, None)
}

/// Resolves OVMF UEFI firmware (`edk2-x86_64-code.fd`) from private `runtimes/qemu/share` FIRST,
/// then `C:\Program Files\qemu\share\`.
#[must_use]
pub fn resolve_windows_ovmf_path() -> Option<PathBuf> {
    resolve_windows_ovmf_pair().0
}

/// Returns the elevated PowerShell command to enable Windows Hypervisor Platform (WHPX).
#[must_use]
pub fn whpx_enable_powershell_command() -> &'static str {
    "Enable-WindowsOptionalFeature -Online -FeatureName HypervisorPlatform -All -NoRestart"
}

/// Probes whether Windows Hypervisor Platform (`WinHvPlatform.dll!WHvGetCapability`) is genuinely
/// enabled and usable on this host. Falls back cleanly to `false` (triggering multi-threaded TCG)
/// when WHPX is absent or disabled (e.g. consumer Windows 11 with VBS only).
#[must_use]
pub fn probe_whpx_available() -> bool {
    #[cfg(target_os = "windows")]
    {
        use std::ffi::{c_void, OsStr};
        use std::os::windows::ffi::OsStrExt;

        #[link(name = "kernel32")]
        extern "system" {
            fn LoadLibraryW(lp_lib_file_name: *const u16) -> *mut c_void;
            fn GetProcAddress(h_module: *mut c_void, lp_proc_name: *const u8) -> *const c_void;
            fn FreeLibrary(h_lib_module: *mut c_void) -> i32;
        }

        type WhvGetCapabilityFn = unsafe extern "system" fn(
            capability_code: u32,
            capability_buffer: *mut c_void,
            capability_buffer_size_in_bytes: u32,
            written_size_in_bytes: *mut u32,
        ) -> i32;

        const WHV_CAPABILITY_CODE_HYPERVISOR_PRESENT: u32 = 0x0000_0000;

        let dll_wide: Vec<u16> = OsStr::new("WinHvPlatform.dll")
            .encode_wide()
            .chain(Some(0))
            .collect();
        let hmod = unsafe { LoadLibraryW(dll_wide.as_ptr()) };
        if hmod.is_null() {
            return false;
        }
        let proc_ptr = unsafe { GetProcAddress(hmod, b"WHvGetCapability\0".as_ptr()) };
        let available = if !proc_ptr.is_null() {
            let whv_get_cap: WhvGetCapabilityFn = unsafe { core::mem::transmute(proc_ptr) };
            let mut present: u32 = 0;
            let mut written: u32 = 0;
            let hr = unsafe {
                whv_get_cap(
                    WHV_CAPABILITY_CODE_HYPERVISOR_PRESENT,
                    (&mut present as *mut u32).cast::<c_void>(),
                    core::mem::size_of::<u32>() as u32,
                    &mut written,
                )
            };
            hr == 0 && present != 0
        } else {
            false
        };
        unsafe {
            let _ = FreeLibrary(hmod);
        }
        available
    }

    #[cfg(not(target_os = "windows"))]
    {
        false
    }
}

#[cfg(target_os = "windows")]
mod win {
    use std::collections::HashMap;
    use std::path::{Path, PathBuf};
    use std::process::Stdio;
    use std::sync::Arc;
    use std::time::{Duration, Instant};

    use async_trait::async_trait;
    use dictator_liberated_platform_common::{
        PlatformError, PlatformResult, VmBootSpec, VmDriver, VmExitStatus, VmInstance, VmState,
        VsockConnection, VsockListener, VsockStream,
    };
    use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
    use tokio::net::{TcpListener, TcpStream};
    use tokio::process::{Child, Command};
    use tokio::sync::{mpsc, watch, Mutex, Semaphore};
    use tokio::task::JoinHandle;
    use uuid::Uuid;

    use super::{
        build_whpx_qemu_args_with_ports, encode_smbios_type2_board_serial,
        encode_smbios_type3_chassis_serial, generate_bridge_token_hex, probe_whpx_available,
        read_and_verify_slirp_handshake, resolve_windows_ovmf_pair, resolve_windows_qemu_path,
        WindowsQemuBridgePorts,
    };

    // Hyper-V Socket AF_HYPERV = 34; reserved guest service port mapping 512..=1023.
    #[allow(dead_code)]
    const AF_HYPERV: i32 = 34;
    const PRIVILEGED_GUEST_BRIDGE_PORT: u32 = 512;

    const JOB_OBJECT_EXTENDED_LIMIT_INFORMATION_CLASS: u32 = 9;
    const JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE: u32 = 0x0000_2000;

    #[repr(C)]
    #[derive(Default)]
    struct JobObjectBasicLimitInformation {
        per_process_user_time_limit: i64,
        per_job_user_time_limit: i64,
        limit_flags: u32,
        minimum_working_set_size: usize,
        maximum_working_set_size: usize,
        active_process_limit: u32,
        affinity: usize,
        priority_class: u32,
        scheduling_class: u32,
    }

    #[repr(C)]
    #[derive(Default)]
    struct IoCounters {
        read_operation_count: u64,
        write_operation_count: u64,
        other_operation_count: u64,
        read_transfer_count: u64,
        write_transfer_count: u64,
        other_transfer_count: u64,
    }

    #[repr(C)]
    #[derive(Default)]
    struct JobObjectExtendedLimitInformation {
        basic_limit_information: JobObjectBasicLimitInformation,
        io_info: IoCounters,
        process_memory_limit: usize,
        job_memory_limit: usize,
        peak_process_memory_used: usize,
        peak_job_memory_used: usize,
    }

    /// RAII Win32 Job Object configured with `JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE` so
    /// child QEMU processes are terminated by the OS immediately if the host app crashes
    /// or is force-killed, preventing orphaned `qemu-system-x86_64.exe` instances.
    struct KillOnCloseJobObject {
        handle: *mut std::ffi::c_void,
    }

    // SAFETY: Win32 kernel Job Object handles are safe to transfer and share across threads.
    unsafe impl Send for KillOnCloseJobObject {}
    unsafe impl Sync for KillOnCloseJobObject {}

    impl KillOnCloseJobObject {
        fn attach_process(raw_process_handle: *mut std::ffi::c_void) -> PlatformResult<Self> {
            use std::ffi::c_void;

            #[link(name = "kernel32")]
            extern "system" {
                fn CreateJobObjectW(
                    lp_job_attributes: *mut c_void,
                    lp_name: *const u16,
                ) -> *mut c_void;
                fn SetInformationJobObject(
                    h_job: *mut c_void,
                    job_object_information_class: u32,
                    lp_job_object_information: *const c_void,
                    cb_job_object_information_length: u32,
                ) -> i32;
                fn AssignProcessToJobObject(h_job: *mut c_void, h_process: *mut c_void) -> i32;
                fn CloseHandle(h_object: *mut c_void) -> i32;
                fn GetLastError() -> u32;
            }

            if raw_process_handle.is_null() {
                return Err(PlatformError::Other(
                    "QEMU child process handle is null; cannot attach Job Object".into(),
                ));
            }
            let job = unsafe { CreateJobObjectW(core::ptr::null_mut(), core::ptr::null()) };
            if job.is_null() {
                let err = unsafe { GetLastError() };
                return Err(PlatformError::Other(format!(
                    "CreateJobObjectW failed (win32 error {err})"
                )));
            }
            let mut info = JobObjectExtendedLimitInformation::default();
            info.basic_limit_information.limit_flags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
            let set_ok = unsafe {
                SetInformationJobObject(
                    job,
                    JOB_OBJECT_EXTENDED_LIMIT_INFORMATION_CLASS,
                    (&info as *const JobObjectExtendedLimitInformation).cast::<c_void>(),
                    core::mem::size_of::<JobObjectExtendedLimitInformation>() as u32,
                )
            };
            if set_ok == 0 {
                let err = unsafe { GetLastError() };
                unsafe {
                    let _ = CloseHandle(job);
                }
                return Err(PlatformError::Other(format!(
                    "SetInformationJobObject(KILL_ON_JOB_CLOSE) failed (win32 error {err})"
                )));
            }
            let assign_ok = unsafe { AssignProcessToJobObject(job, raw_process_handle) };
            if assign_ok == 0 {
                let err = unsafe { GetLastError() };
                unsafe {
                    let _ = CloseHandle(job);
                }
                return Err(PlatformError::Other(format!(
                    "AssignProcessToJobObject failed (win32 error {err})"
                )));
            }
            Ok(Self { handle: job })
        }
    }

    impl Drop for KillOnCloseJobObject {
        fn drop(&mut self) {
            use std::ffi::c_void;

            #[link(name = "kernel32")]
            extern "system" {
                fn CloseHandle(h_object: *mut c_void) -> i32;
            }

            if !self.handle.is_null() {
                unsafe {
                    let _ = CloseHandle(self.handle);
                }
                self.handle = core::ptr::null_mut();
            }
        }
    }

    /// Queries the Windows IPv4 TCP connection table (`iphlpapi.dll!GetExtendedTcpTable`)
    /// to identify the owning PID of a loopback connection `(127.0.0.1:client_port -> 127.0.0.1:server_port)`.
    pub(crate) fn lookup_loopback_tcp_owner_pid(client_port: u16, server_port: u16) -> Option<u32> {
        use std::ffi::c_void;

        const AF_INET: u32 = 2;
        const TCP_TABLE_OWNER_PID_CONNECTIONS: u32 = 4;
        const ERROR_INSUFFICIENT_BUFFER: u32 = 122;
        const NO_ERROR: u32 = 0;

        #[link(name = "iphlpapi")]
        extern "system" {
            fn GetExtendedTcpTable(
                p_tcp_table: *mut c_void,
                pdw_size: *mut u32,
                b_order: i32,
                ul_af: u32,
                table_class: u32,
                reserved: u32,
            ) -> u32;
        }

        let mut size_bytes: u32 = 0;
        let first = unsafe {
            GetExtendedTcpTable(
                core::ptr::null_mut(),
                &mut size_bytes,
                0,
                AF_INET,
                TCP_TABLE_OWNER_PID_CONNECTIONS,
                0,
            )
        };
        if first != ERROR_INSUFFICIENT_BUFFER && first != NO_ERROR {
            return None;
        }
        // Allocate aligned u32 buffer with headroom for table growth between calls.
        let mut buf_u32 = vec![0u32; (size_bytes as usize).div_ceil(4) + 64];
        for _ in 0..3 {
            let mut cap_bytes = (buf_u32.len() * 4) as u32;
            let rc = unsafe {
                GetExtendedTcpTable(
                    buf_u32.as_mut_ptr().cast::<c_void>(),
                    &mut cap_bytes,
                    0,
                    AF_INET,
                    TCP_TABLE_OWNER_PID_CONNECTIONS,
                    0,
                )
            };
            if rc == ERROR_INSUFFICIENT_BUFFER {
                buf_u32.resize((cap_bytes as usize).div_ceil(4) + 64, 0);
                continue;
            }
            if rc != NO_ERROR {
                return None;
            }
            if buf_u32.is_empty() {
                return None;
            }
            let count = buf_u32[0] as usize;
            let loopback_addr = u32::from_ne_bytes([127, 0, 0, 1]);
            for idx in 0..count {
                let base = 1 + idx * 6;
                if base + 6 > buf_u32.len() {
                    break;
                }
                let local_addr = buf_u32[base + 1];
                let local_port = u16::from_be(buf_u32[base + 2] as u16);
                let remote_addr = buf_u32[base + 3];
                let remote_port = u16::from_be(buf_u32[base + 4] as u16);
                let owning_pid = buf_u32[base + 5];
                if local_addr == loopback_addr
                    && remote_addr == loopback_addr
                    && local_port == client_port
                    && remote_port == server_port
                {
                    return Some(owning_pid);
                }
            }
            return None;
        }
        None
    }

    fn allocate_ephemeral_loopback_port() -> PlatformResult<u16> {
        let probe = std::net::TcpListener::bind(("127.0.0.1", 0))?;
        let port = probe.local_addr()?.port();
        drop(probe);
        Ok(port)
    }

    #[derive(Debug, Default, Clone)]
    pub struct WindowsHypervVmDriver;

    pub struct WindowsVmInstance {
        id: Uuid,
        cid: u32,
        qmp_port: u16,
        qemu_pid: Option<u32>,
        host_proxy_port: u16,
        host_proxy_token: Arc<str>,
        prebound_proxy_listener: Mutex<Option<TcpListener>>,
        hostfwd_map: HashMap<u32, u16>,
        maint_port_file: PathBuf,
        maint_token_file: PathBuf,
        vnc_port_file: PathBuf,
        host_proxy_smbios_file: PathBuf,
        maint_smbios_file: PathBuf,
        state: Arc<Mutex<VmState>>,
        child: Arc<Mutex<Option<Child>>>,
        shutdown_tx: watch::Sender<bool>,
        _job_object: Option<KillOnCloseJobObject>,
    }

    struct LoopbackVsockBridgeListener {
        port: u32,
        rx: Mutex<mpsc::Receiver<VsockConnection>>,
        accept_task: JoinHandle<()>,
    }

    impl LoopbackVsockBridgeListener {
        fn spawn(
            port: u32,
            cid: u32,
            local_port: u16,
            expected_qemu_pid: Option<u32>,
            bridge_token: Option<Arc<str>>,
            listener: TcpListener,
            mut shutdown_rx: watch::Receiver<bool>,
        ) -> Self {
            let (tx, rx) = mpsc::channel(64);
            let accept_task = tokio::spawn(async move {
                let handshake_sem = Arc::new(Semaphore::new(64));
                loop {
                    let accepted = tokio::select! {
                        _ = shutdown_rx.changed() => break,
                        res = listener.accept() => res,
                    };
                    let Ok((mut stream, peer_addr)) = accepted else {
                        break;
                    };
                    let is_from_qemu = expected_qemu_pid.is_some_and(|qemu_pid| {
                        lookup_loopback_tcp_owner_pid(peer_addr.port(), local_port)
                            == Some(qemu_pid)
                    });
                    if !is_from_qemu {
                        drop(stream);
                        continue;
                    }
                    let Ok(permit) = Arc::clone(&handshake_sem).try_acquire_owned() else {
                        drop(stream);
                        continue;
                    };
                    let tx_clone = tx.clone();
                    let token_clone = bridge_token.clone();
                    tokio::spawn(async move {
                        let _permit = permit;
                        if let Some(expected_tok) = token_clone {
                            let ok = read_and_verify_slirp_handshake(
                                &mut stream,
                                &expected_tok,
                                Duration::from_secs(2),
                            )
                            .await;
                            if !ok {
                                return;
                            }
                        }
                        let _ = tx_clone
                            .send(VsockConnection {
                                peer_cid: cid,
                                peer_port: PRIVILEGED_GUEST_BRIDGE_PORT,
                                stream: Box::new(stream),
                            })
                            .await;
                    });
                }
            });
            Self {
                port,
                rx: Mutex::new(rx),
                accept_task,
            }
        }
    }

    impl Drop for LoopbackVsockBridgeListener {
        fn drop(&mut self) {
            self.accept_task.abort();
        }
    }

    #[async_trait]
    impl VsockListener for LoopbackVsockBridgeListener {
        fn local_port(&self) -> u32 {
            self.port
        }

        async fn accept(&self) -> PlatformResult<VsockConnection> {
            self.rx
                .lock()
                .await
                .recv()
                .await
                .ok_or_else(|| PlatformError::Other("SLIRP bridge listener closed".into()))
        }
    }

    impl Drop for WindowsVmInstance {
        fn drop(&mut self) {
            let _ = self.shutdown_tx.send(true);
            let _ = std::fs::remove_file(&self.maint_port_file);
            let _ = std::fs::remove_file(&self.maint_token_file);
            let _ = std::fs::remove_file(&self.vnc_port_file);
            let _ = std::fs::remove_file(&self.host_proxy_smbios_file);
            let _ = std::fs::remove_file(&self.maint_smbios_file);
        }
    }

    impl WindowsVmInstance {
        async fn cleanup_bridge_files(&self) {
            let _ = self.shutdown_tx.send(true);
            let _ = tokio::fs::remove_file(&self.maint_port_file).await;
            let _ = tokio::fs::remove_file(&self.maint_token_file).await;
            let _ = tokio::fs::remove_file(&self.vnc_port_file).await;
            let _ = tokio::fs::remove_file(&self.host_proxy_smbios_file).await;
            let _ = tokio::fs::remove_file(&self.maint_smbios_file).await;
        }

        async fn send_qmp_command(&self, cmd_json: &str) -> PlatformResult<()> {
            tokio::time::timeout(Duration::from_secs(5), async {
                let stream = TcpStream::connect(("127.0.0.1", self.qmp_port)).await?;
                let (reader, mut writer) = stream.into_split();
                let mut lines = BufReader::new(reader).lines();
                let _ = lines.next_line().await?;
                writer
                    .write_all(b"{\"execute\":\"qmp_capabilities\"}\r\n")
                    .await?;
                let _ = lines.next_line().await?;
                writer.write_all(cmd_json.as_bytes()).await?;
                writer.write_all(b"\r\n").await?;
                let _ = lines.next_line().await?;
                Ok::<(), PlatformError>(())
            })
            .await
            .map_err(|_| PlatformError::Other("QMP command timed out after 5s".into()))?
        }
    }

    #[async_trait]
    impl VmInstance for WindowsVmInstance {
        fn id(&self) -> Uuid {
            self.id
        }

        async fn state(&self) -> VmState {
            let mut guard = self.child.lock().await;
            if let Some(child) = guard.as_mut() {
                if let Ok(Some(status)) = child.try_wait() {
                    *self.state.lock().await = if status.success() {
                        VmState::Stopped
                    } else {
                        VmState::Failed
                    };
                }
            }
            *self.state.lock().await
        }

        async fn graceful_shutdown(&self, timeout: Duration) -> PlatformResult<VmExitStatus> {
            *self.state.lock().await = VmState::Stopping;
            let _ = self
                .send_qmp_command("{\"execute\":\"system_powerdown\"}")
                .await;
            let deadline = Instant::now() + timeout;
            loop {
                let mut guard = self.child.lock().await;
                if let Some(child) = guard.as_mut() {
                    if let Some(status) = child.try_wait()? {
                        self.cleanup_bridge_files().await;
                        *self.state.lock().await = VmState::Stopped;
                        return Ok(VmExitStatus {
                            code: status.code(),
                            clean: status.success(),
                            summary: format!("Windows VM exited with {status}"),
                        });
                    }
                } else {
                    self.cleanup_bridge_files().await;
                    *self.state.lock().await = VmState::Stopped;
                    return Ok(VmExitStatus {
                        code: Some(0),
                        clean: true,
                        summary: "Windows VM already stopped".into(),
                    });
                }
                drop(guard);
                if Instant::now() >= deadline {
                    break;
                }
                tokio::time::sleep(Duration::from_millis(100)).await;
            }
            self.force_kill().await?;
            Ok(VmExitStatus {
                code: None,
                clean: false,
                summary: "Windows VM forced kill after shutdown timeout".into(),
            })
        }

        async fn force_kill(&self) -> PlatformResult<()> {
            let mut guard = self.child.lock().await;
            if let Some(child) = guard.as_mut() {
                let _ = child.kill().await;
                let _ = tokio::time::timeout(Duration::from_secs(5), child.wait()).await;
            }
            *guard = None;
            self.cleanup_bridge_files().await;
            *self.state.lock().await = VmState::Stopped;
            Ok(())
        }

        async fn set_balloon_mb(&self, target_mb: u64) -> PlatformResult<()> {
            let bytes = target_mb.saturating_mul(1024 * 1024);
            let cmd = format!("{{\"execute\":\"balloon\",\"arguments\":{{\"value\":{bytes}}}}}");
            self.send_qmp_command(&cmd).await
        }

        async fn connect_vsock(&self, port: u32) -> PlatformResult<Box<dyn VsockStream>> {
            let port_u16 = if let Some(&mapped) = self.hostfwd_map.get(&port) {
                mapped
            } else {
                u16::try_from(port)
                    .map_err(|_| PlatformError::InvalidInput("vsock port out of range".into()))?
            };
            let stream = TcpStream::connect(("127.0.0.1", port_u16)).await?;
            Ok(Box::new(stream))
        }

        async fn listen_vsock(&self, port: u32) -> PlatformResult<Box<dyn VsockListener>> {
            let (listener, local_port) = if port == 8080 {
                if let Some(prebound) = self.prebound_proxy_listener.lock().await.take() {
                    let lp = prebound.local_addr()?.port();
                    (prebound, lp)
                } else {
                    let l = TcpListener::bind(("127.0.0.1", self.host_proxy_port)).await?;
                    let lp = l.local_addr()?.port();
                    (l, lp)
                }
            } else {
                let port_u16 = u16::try_from(port)
                    .map_err(|_| PlatformError::InvalidInput("vsock port out of range".into()))?;
                let l = TcpListener::bind(("127.0.0.1", port_u16)).await?;
                let lp = l.local_addr()?.port();
                (l, lp)
            };
            Ok(Box::new(LoopbackVsockBridgeListener::spawn(
                port,
                self.cid,
                local_port,
                self.qemu_pid,
                if port == 8080 {
                    Some(Arc::clone(&self.host_proxy_token))
                } else {
                    None
                },
                listener,
                self.shutdown_tx.subscribe(),
            )))
        }
    }

    #[async_trait]
    impl VmDriver for WindowsHypervVmDriver {
        async fn create_vm(&self, spec: VmBootSpec) -> PlatformResult<Box<dyn VmInstance>> {
            let qemu_bin = resolve_windows_qemu_path().ok_or_else(|| {
                PlatformError::NotFound("qemu-system-x86_64.exe not found on Windows host".into())
            })?;
            let vm_dir = spec
                .serial_log_path
                .parent()
                .map(Path::to_path_buf)
                .unwrap_or_else(std::env::temp_dir);
            tokio::fs::create_dir_all(&vm_dir).await?;

            let (ovmf_code, ovmf_vars) = resolve_windows_ovmf_pair();
            if ovmf_code.is_some() {
                let needs_efi_vars = match tokio::fs::metadata(&spec.efi_vars_path).await {
                    Ok(meta) => meta.len() == 0,
                    Err(_) => true,
                };
                if needs_efi_vars {
                    if let Some(parent) = spec.efi_vars_path.parent() {
                        tokio::fs::create_dir_all(parent).await?;
                    }
                    if let Some(vars_template) = &ovmf_vars {
                        tokio::fs::copy(vars_template, &spec.efi_vars_path).await?;
                    } else {
                        return Err(PlatformError::NotFound(
                            "OVMF_VARS template firmware not found for UEFI VM boot".into(),
                        ));
                    }
                }
            }

            let qmp_port = allocate_ephemeral_loopback_port()?;
            let maint_port = allocate_ephemeral_loopback_port()?;
            let prebound_proxy = TcpListener::bind(("127.0.0.1", 0)).await?;
            let host_proxy_port = prebound_proxy.local_addr()?.port();
            let host_proxy_token = generate_bridge_token_hex();
            let maint_token = generate_bridge_token_hex();

            let mut hostfwd_guest_to_host = Vec::with_capacity(4);
            let mut hostfwd_map = HashMap::with_capacity(4);
            for guest_port in [8642_u16, 8643_u16, 8888_u16, 5900_u16] {
                let host_port = allocate_ephemeral_loopback_port()?;
                hostfwd_guest_to_host.push((guest_port, host_port));
                hostfwd_map.insert(u32::from(guest_port), host_port);
            }

            let maint_port_file = vm_dir.join("maint.port");
            let maint_token_file = vm_dir.join("maint.token");
            let vnc_port_file = vm_dir.join("vnc.port");
            let host_proxy_smbios_file = vm_dir.join("proxy-bridge.smbios");
            let maint_smbios_file = vm_dir.join("maint-bridge.smbios");
            tokio::fs::write(&maint_port_file, maint_port.to_string()).await?;
            tokio::fs::write(&maint_token_file, &maint_token).await?;
            if let Some(&vnc_host_port) = hostfwd_map.get(&5900_u32) {
                tokio::fs::write(&vnc_port_file, vnc_host_port.to_string()).await?;
            }
            tokio::fs::write(
                &host_proxy_smbios_file,
                encode_smbios_type2_board_serial(&format!("dictator-tok:{host_proxy_token}")),
            )
            .await?;
            tokio::fs::write(
                &maint_smbios_file,
                encode_smbios_type3_chassis_serial(&format!("dictator-maint:{maint_token}")),
            )
            .await?;

            // Rotate previous VM logs before QEMU truncates/opens them.
            if tokio::fs::metadata(&spec.serial_log_path)
                .await
                .is_ok_and(|m| m.len() > 0)
            {
                let prev_console = vm_dir.join("console.prev.log");
                let _ = tokio::fs::remove_file(&prev_console).await;
                let _ = tokio::fs::rename(&spec.serial_log_path, &prev_console).await;
            }
            let stderr_log_path = vm_dir.join("qemu-stderr.log");
            if tokio::fs::metadata(&stderr_log_path)
                .await
                .is_ok_and(|m| m.len() > 0)
            {
                let prev_stderr = vm_dir.join("qemu-stderr.prev.log");
                let _ = tokio::fs::remove_file(&prev_stderr).await;
                let _ = tokio::fs::rename(&stderr_log_path, &prev_stderr).await;
            }
            let stderr_file = std::fs::OpenOptions::new()
                .create(true)
                .write(true)
                .truncate(true)
                .open(&stderr_log_path)?;

            const CREATE_NO_WINDOW: u32 = 0x0800_0000;
            let whpx_available = probe_whpx_available();
            let bridge_ports = WindowsQemuBridgePorts {
                qmp_port,
                maint_port: Some(maint_port),
                host_proxy_port: Some(host_proxy_port),
                host_proxy_smbios_file: Some(host_proxy_smbios_file.clone()),
                maint_smbios_file: Some(maint_smbios_file.clone()),
                hostfwd_guest_to_host,
            };
            let args = build_whpx_qemu_args_with_ports(
                &spec,
                ovmf_code.as_deref(),
                &bridge_ports,
                whpx_available,
            );

            let mut cmd = Command::new(&qemu_bin);
            cmd.args(&args)
                .creation_flags(CREATE_NO_WINDOW)
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::from(stderr_file))
                .kill_on_drop(true);
            if let Some(qemu_dir) = qemu_bin.parent() {
                cmd.current_dir(qemu_dir);
                let mut paths = vec![qemu_dir.to_path_buf()];
                if let Some(existing) = std::env::var_os("PATH") {
                    paths.extend(std::env::split_paths(&existing));
                }
                if let Ok(joined) = std::env::join_paths(paths) {
                    cmd.env("PATH", joined);
                }
            }

            let mut child = match cmd.spawn() {
                Ok(c) => c,
                Err(e) => {
                    let _ = tokio::fs::remove_file(&maint_port_file).await;
                    let _ = tokio::fs::remove_file(&maint_token_file).await;
                    let _ = tokio::fs::remove_file(&vnc_port_file).await;
                    let _ = tokio::fs::remove_file(&host_proxy_smbios_file).await;
                    let _ = tokio::fs::remove_file(&maint_smbios_file).await;
                    return Err(e.into());
                }
            };
            let qemu_pid = child.id();
            let job_object = match child.raw_handle() {
                Some(raw_handle) => match KillOnCloseJobObject::attach_process(raw_handle) {
                    Ok(job) => Some(job),
                    Err(err) => {
                        tracing::warn!(%err, "Failed to attach QEMU to Win32 KillOnClose Job Object");
                        None
                    }
                },
                None => None,
            };

            // Catch immediate QEMU configuration/DLL/firmware startup failures cleanly.
            tokio::time::sleep(Duration::from_millis(250)).await;
            if let Some(status) = child.try_wait()? {
                let _ = tokio::fs::remove_file(&maint_port_file).await;
                let _ = tokio::fs::remove_file(&maint_token_file).await;
                let _ = tokio::fs::remove_file(&vnc_port_file).await;
                let _ = tokio::fs::remove_file(&host_proxy_smbios_file).await;
                let _ = tokio::fs::remove_file(&maint_smbios_file).await;
                let stderr_text = tokio::fs::read_to_string(&stderr_log_path)
                    .await
                    .unwrap_or_default();
                let detail = stderr_text.trim();
                return Err(PlatformError::Other(if detail.is_empty() {
                    format!("QEMU exited immediately with status {status}")
                } else {
                    format!("QEMU exited immediately ({status}): {detail}")
                }));
            }

            let (shutdown_tx, _shutdown_rx) = watch::channel(false);
            Ok(Box::new(WindowsVmInstance {
                id: spec.machine_id,
                cid: spec.vsock_cid,
                qmp_port,
                qemu_pid,
                host_proxy_port,
                host_proxy_token: host_proxy_token.into(),
                prebound_proxy_listener: Mutex::new(Some(prebound_proxy)),
                hostfwd_map,
                maint_port_file,
                maint_token_file,
                vnc_port_file,
                host_proxy_smbios_file,
                maint_smbios_file,
                state: Arc::new(Mutex::new(VmState::Running)),
                child: Arc::new(Mutex::new(Some(child))),
                shutdown_tx,
                _job_object: job_object,
            }))
        }
    }

    #[cfg(test)]
    mod win_tests {
        use super::*;

        #[tokio::test]
        async fn loopback_tcp_owner_pid_matches_current_process() {
            let listener = TcpListener::bind(("127.0.0.1", 0)).await.unwrap();
            let server_port = listener.local_addr().unwrap().port();
            let client = TcpStream::connect(("127.0.0.1", server_port)).await.unwrap();
            let (_accepted, peer_addr) = listener.accept().await.unwrap();
            let found = lookup_loopback_tcp_owner_pid(peer_addr.port(), server_port);
            assert_eq!(found, Some(std::process::id()));
            drop(client);
        }

        #[tokio::test]
        async fn kill_on_close_job_object_terminates_child_on_drop() {
            #[cfg(target_pointer_width = "64")]
            assert_eq!(
                core::mem::size_of::<JobObjectExtendedLimitInformation>(),
                144
            );

            let mut child = Command::new("cmd.exe")
                .args(["/C", "ping -n 30 127.0.0.1 >NUL"])
                .creation_flags(0x0800_0000)
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .spawn()
                .expect("spawn dummy child");
            let raw = child.raw_handle().expect("child raw handle");
            let job = KillOnCloseJobObject::attach_process(raw).expect("attach job object");
            assert!(child.try_wait().unwrap().is_none(), "child should still be running");
            drop(job);
            let status = tokio::time::timeout(Duration::from_secs(5), child.wait())
                .await
                .expect("child should exit promptly when job object closes")
                .expect("wait on child");
            assert!(!status.success() || status.code().is_some());
        }
    }
}

#[cfg(target_os = "windows")]
pub use win::WindowsHypervVmDriver;

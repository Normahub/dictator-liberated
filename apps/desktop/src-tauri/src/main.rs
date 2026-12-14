#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod commands;
mod commands_hermes_chat;
mod commands_mtproto;
mod events;
mod hermes_bridge;
#[cfg(target_os = "linux")]
mod linux_layer_shell;
mod tray;
mod windows;

use std::collections::BTreeMap;
use std::future::Future;
use std::io::{BufRead, Write};
use std::path::PathBuf;
use std::pin::Pin;
use std::process::ExitCode;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use chrono::Utc;
use dictator_liberated_core::config::StorageRoots;
#[cfg(unix)]
use dictator_liberated_core::ipc_server::validate_unix_socket_path;
use dictator_liberated_core::ipc_server::{
    IpcRequest, IpcResponse, IpcRouteDelegate, LocalIpcServer, PeerAuthSettings, PeerScope,
    IPC_RECV_TIMEOUT_SECS, IPC_SEND_TIMEOUT_SECS,
};
use dictator_liberated_core::plugins::builtin_vm_plugins;
use dictator_liberated_core::strict_json::parse_strict_json_bytes;
use dictator_liberated_platform_common::{MediaWorkerRequest, PeerCredential, PlatformServices};
use dictator_liberated_telegram::TelegramTransport;
use tauri::{AppHandle, Manager, RunEvent, WindowEvent};
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};
use tokio::sync::watch;
use tokio::task::JoinHandle;

use crate::commands::{
    read_graphics_acceleration_mode, AppBackendState, CustomEndpointInput,
    GraphicsAccelerationMode, ModelConfigInput, PresencePrefsInput, TelegramPermissionsUpdate,
};
use crate::events::EventEmitter;
use crate::tray::{setup_tauri_tray, sync_tray_presentation, teardown_tray, TrayClickDebouncer};
use crate::windows::{
    apply_startup_hyprland_overlay_rules, hide_main_window, is_login_launch_arg,
    set_main_window_icon, show_main_window, spawn_linux_hicolor_icon_install, WindowKind,
};

pub const SINGLE_INSTANCE_TIMEOUT_MS: u64 = 8_000;
pub const SHUTDOWN_WATCHDOG_SECS: u64 = 8;
pub const HARD_SHUTDOWN_WATCHDOG_SECS: u64 = 12;

#[cfg(target_os = "linux")]
fn build_platform_services() -> Arc<dyn PlatformServices> {
    Arc::new(dictator_liberated_platform_linux::LinuxPlatformBundle::new())
}

#[cfg(target_os = "windows")]
fn build_platform_services() -> Arc<dyn PlatformServices> {
    Arc::new(dictator_liberated_platform_windows::WindowsPlatformBundle::new())
}

#[cfg(not(any(target_os = "linux", target_os = "windows")))]
fn build_platform_services() -> Arc<dyn PlatformServices> {
    Arc::new(dictator_liberated_platform_common::MockPlatformBundle::new())
}

fn default_storage_roots() -> StorageRoots {
    let base = std::env::var_os("HOME")
        .or_else(|| std::env::var_os("USERPROFILE"))
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("."))
        .join(".dictator-liberated");
    StorageRoots::resolve(&base, None)
}

fn sanitize_inherited_allocator_env() {
    for key in ["MallocNanoZone", "MALLOC_CONF"] {
        if std::env::var_os(key).is_some() {
            std::env::remove_var(key);
        }
    }
}

#[cfg(all(target_os = "linux", target_env = "gnu"))]
mod glibc_malloc {
    pub const M_TRIM_THRESHOLD: libc::c_int = -1;
    pub const M_ARENA_MAX: libc::c_int = -8;

    extern "C" {
        pub fn mallopt(param: libc::c_int, value: libc::c_int) -> libc::c_int;
        pub fn malloc_trim(pad: libc::size_t) -> libc::c_int;
    }

    pub fn configure_arena_limits() {
        // SAFETY: `mallopt` with valid glibc constants (`M_ARENA_MAX = -8`, `M_TRIM_THRESHOLD = -1`)
        // is thread-safe when invoked at process startup before multi-threaded work begins.
        unsafe {
            let _ = mallopt(M_ARENA_MAX, 2);
            let _ = mallopt(M_TRIM_THRESHOLD, 128 * 1024);
        }
    }

    pub fn trim_heap() {
        // SAFETY: `malloc_trim(0)` is safe to invoke on glibc to return freed arena pages to the OS.
        unsafe {
            let _ = malloc_trim(0);
        }
    }
}

#[cfg(target_os = "linux")]
fn configure_linux_process_env() {
    // BUG-08 / P0-10: Cap glibc malloc arenas both in the live host process (mallopt) and
    // for spawned child processes (MALLOC_ARENA_MAX=2) to prevent 64 MiB per-thread arena bloat.
    #[cfg(target_env = "gnu")]
    glibc_malloc::configure_arena_limits();
    if std::env::var_os("MALLOC_ARENA_MAX").is_none() {
        std::env::set_var("MALLOC_ARENA_MAX", "2");
    }

    // BUG-16 / P0-8: Ensure bundled GStreamer plugin (libgsttauriasset.so) is discoverable
    // before GTK/WebKitGTK initializes.
    const GST_DIR_STR: &str = "/usr/lib/Dictator/gstreamer-1.0";
    if std::path::Path::new(GST_DIR_STR).is_dir() {
        for var in ["GST_PLUGIN_PATH", "GST_PLUGIN_PATH_1_0"] {
            match std::env::var(var) {
                Ok(existing) if !existing.trim().is_empty() => {
                    if !existing.split(':').any(|p| p == GST_DIR_STR) {
                        std::env::set_var(var, format!("{existing}:{GST_DIR_STR}"));
                    }
                }
                _ => {
                    std::env::set_var(var, GST_DIR_STR);
                }
            }
        }
        if let Ok(existing) = std::env::var("GST_PLUGIN_SYSTEM_PATH_1_0") {
            if !existing.trim().is_empty() && !existing.split(':').any(|p| p == GST_DIR_STR) {
                std::env::set_var(
                    "GST_PLUGIN_SYSTEM_PATH_1_0",
                    format!("{existing}:{GST_DIR_STR}"),
                );
            }
        }
    }

    // BUG-07 / BUG-32: Set soft RLIMIT_RTPRIO to 0 (preserving rlim_max) so spawned
    // WebKitWebProcess/WebKitNetworkProcess threads cannot acquire SCHED_RR priority above
    // PipeWire or race rtkit-daemon with "Failed to look up client" warnings.
    unsafe {
        let mut rt_rl: libc::rlimit = std::mem::zeroed();
        if libc::getrlimit(libc::RLIMIT_RTPRIO, &mut rt_rl) == 0 && rt_rl.rlim_cur != 0 {
            rt_rl.rlim_cur = 0;
            let _ = libc::setrlimit(libc::RLIMIT_RTPRIO, &rt_rl);
        }
    }

    // P1-6: Softly raise RLIMIT_NOFILE to min(rlim_max, 8192) to avoid fd exhaustion.
    unsafe {
        let mut rl: libc::rlimit = std::mem::zeroed();
        if libc::getrlimit(libc::RLIMIT_NOFILE, &mut rl) == 0 {
            let target = rl.rlim_max.min(8192);
            if rl.rlim_cur < target {
                rl.rlim_cur = target;
                let _ = libc::setrlimit(libc::RLIMIT_NOFILE, &rl);
            }
        }
    }
}

const HOST_LOG_MAX_BYTES: u64 = 10 * 1024 * 1024;

struct HostLogWriter {
    log_path: PathBuf,
    prev_path: PathBuf,
    file: Option<std::fs::File>,
    written_bytes: u64,
}

impl HostLogWriter {
    fn open_rotated(logs_root: &std::path::Path) -> Self {
        let _ = std::fs::create_dir_all(logs_root);
        let log_path = logs_root.join("host.log");
        let prev_path = logs_root.join("host.prev.log");
        if log_path.exists() {
            let _ = std::fs::rename(&log_path, &prev_path);
        }
        let file = std::fs::OpenOptions::new()
            .create(true)
            .write(true)
            .truncate(true)
            .open(&log_path)
            .ok();
        Self {
            log_path,
            prev_path,
            file,
            written_bytes: 0,
        }
    }

    fn write_line(&mut self, line: &str) {
        let bytes = line.as_bytes();
        if self.written_bytes.saturating_add(bytes.len() as u64) > HOST_LOG_MAX_BYTES {
            self.file = None;
            let _ = std::fs::rename(&self.log_path, &self.prev_path);
            self.file = std::fs::OpenOptions::new()
                .create(true)
                .write(true)
                .truncate(true)
                .open(&self.log_path)
                .ok();
            self.written_bytes = 0;
        }
        if let Some(ref mut f) = self.file {
            if f.write_all(bytes).is_ok() {
                let _ = f.flush();
                self.written_bytes = self.written_bytes.saturating_add(bytes.len() as u64);
            }
        }
    }
}

struct TracingFieldRecorder {
    message: Option<String>,
    fields: Vec<String>,
}

impl TracingFieldRecorder {
    fn new() -> Self {
        Self {
            message: None,
            fields: Vec::new(),
        }
    }
}

impl tracing::field::Visit for TracingFieldRecorder {
    fn record_str(&mut self, field: &tracing::field::Field, value: &str) {
        if field.name() == "message" {
            self.message = Some(value.to_string());
        } else {
            self.fields.push(format!("{}={}", field.name(), value));
        }
    }

    fn record_debug(&mut self, field: &tracing::field::Field, value: &dyn std::fmt::Debug) {
        if field.name() == "message" {
            self.message = Some(format!("{value:?}"));
        } else {
            self.fields.push(format!("{}={value:?}", field.name()));
        }
    }
}

struct FileTracingSubscriber {
    writer: Arc<Mutex<HostLogWriter>>,
    max_level: tracing::Level,
    next_span_id: std::sync::atomic::AtomicU64,
}

impl tracing::Subscriber for FileTracingSubscriber {
    fn enabled(&self, metadata: &tracing::Metadata<'_>) -> bool {
        *metadata.level() <= self.max_level
    }

    fn max_level_hint(&self) -> Option<tracing::metadata::LevelFilter> {
        Some(self.max_level.into())
    }

    fn register_callsite(
        &self,
        metadata: &'static tracing::Metadata<'static>,
    ) -> tracing::subscriber::Interest {
        if self.enabled(metadata) {
            tracing::subscriber::Interest::always()
        } else {
            tracing::subscriber::Interest::never()
        }
    }

    fn new_span(&self, _span: &tracing::span::Attributes<'_>) -> tracing::span::Id {
        let id = self
            .next_span_id
            .fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        tracing::span::Id::from_u64(id.max(1))
    }

    fn record(&self, _span: &tracing::span::Id, _values: &tracing::span::Record<'_>) {}

    fn record_follows_from(&self, _span: &tracing::span::Id, _follows: &tracing::span::Id) {}

    fn event(&self, event: &tracing::Event<'_>) {
        let meta = event.metadata();
        if !self.enabled(meta) {
            return;
        }
        let mut recorder = TracingFieldRecorder::new();
        event.record(&mut recorder);
        let ts = Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Millis, true);
        let msg = recorder.message.unwrap_or_default();
        let line = if recorder.fields.is_empty() {
            format!("[{ts}] [{}] [{}] {msg}\n", meta.level(), meta.target())
        } else {
            format!(
                "[{ts}] [{}] [{}] {msg} {}\n",
                meta.level(),
                meta.target(),
                recorder.fields.join(" ")
            )
        };
        let mut guard = self.writer.lock().unwrap_or_else(|e| e.into_inner());
        guard.write_line(&line);
    }

    fn enter(&self, _span: &tracing::span::Id) {}

    fn exit(&self, _span: &tracing::span::Id) {}
}

fn init_host_logging_and_panic_hook(roots: &StorageRoots) {
    let logs_dir = roots.config_control_root.join("logs");
    let writer = Arc::new(Mutex::new(HostLogWriter::open_rotated(&logs_dir)));
    let max_level = match std::env::var("RUST_LOG")
        .unwrap_or_default()
        .to_ascii_lowercase()
        .as_str()
    {
        s if s.contains("trace") => tracing::Level::TRACE,
        s if s.contains("debug") => tracing::Level::DEBUG,
        _ => tracing::Level::INFO,
    };

    let subscriber = FileTracingSubscriber {
        writer: Arc::clone(&writer),
        max_level,
        next_span_id: std::sync::atomic::AtomicU64::new(1),
    };
    let _ = tracing::subscriber::set_global_default(subscriber);

    let panic_writer = Arc::clone(&writer);
    std::panic::set_hook(Box::new(move |info| {
        let ts = Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Millis, true);
        let payload = if let Some(s) = info.payload().downcast_ref::<&str>() {
            (*s).to_string()
        } else if let Some(s) = info.payload().downcast_ref::<String>() {
            s.clone()
        } else {
            "non-string panic payload".to_string()
        };
        let location = info
            .location()
            .map(|l| format!("{}:{}:{}", l.file(), l.line(), l.column()))
            .unwrap_or_else(|| "unknown location".to_string());
        let bt = std::backtrace::Backtrace::force_capture();
        let entry = format!(
            "[{ts}] [PANIC] [{location}] {payload}\nBacktrace:\n{bt}\n"
        );
        eprintln!("{entry}");
        let mut guard = panic_writer.lock().unwrap_or_else(|e| e.into_inner());
        guard.write_line(&entry);
    }));
}

#[allow(clippy::too_many_arguments)]
#[must_use]
fn should_disable_webkit_dmabuf_and_compositing(
    accel_mode: GraphicsAccelerationMode,
    is_wayland: bool,
    is_x11: bool,
    existing_dmabuf_env: Option<&str>,
    existing_compositing_env: Option<&str>,
    dictator_liberated_disable_dmabuf: Option<&str>,
    libgl_always_software: Option<&str>,
    mesa_loader_driver_override: Option<&str>,
    gallium_driver: Option<&str>,
    has_usable_render_node: bool,
    has_software_drm_driver: bool,
    is_intel_gpu: bool,
) -> (bool, bool) {
    let _ = (is_wayland, is_x11, is_intel_gpu);
    let can_set_dmabuf = existing_dmabuf_env.is_none();
    let can_set_compositing = existing_compositing_env.is_none();

    match accel_mode {
        GraphicsAccelerationMode::Hardware => (false, false),
        GraphicsAccelerationMode::Compatibility => (can_set_dmabuf, can_set_compositing),
        GraphicsAccelerationMode::Auto => {
            let opt_in = dictator_liberated_disable_dmabuf.is_some_and(|v| {
                let t = v.trim();
                t == "1" || t.eq_ignore_ascii_case("true")
            });
            let sw_gl = libgl_always_software.is_some_and(|v| {
                let t = v.trim();
                t == "1" || t.eq_ignore_ascii_case("true")
            }) || mesa_loader_driver_override.is_some_and(|v| {
                matches!(
                    v.trim().to_ascii_lowercase().as_str(),
                    "swrast" | "llvmpipe" | "softpipe"
                )
            }) || gallium_driver.is_some_and(|v| {
                matches!(
                    v.trim().to_ascii_lowercase().as_str(),
                    "llvmpipe" | "softpipe"
                )
            });
            let no_drm = !has_usable_render_node || has_software_drm_driver;
            // BUG-04: Preserve hardware DMABUF & compositing on real HW GPUs (Intel/AMD/Mesa);
            // only disable DMABUF on genuine software GL / missing DRM, and never force
            // WEBKIT_DISABLE_COMPOSITING_MODE=1 in Auto mode.
            let disable_dmabuf = can_set_dmabuf && (opt_in || sw_gl || no_drm);
            (disable_dmabuf, false)
        }
    }
}

#[cfg(target_os = "linux")]
fn detect_intel_drm_gpu() -> bool {
    let Ok(entries) = std::fs::read_dir("/sys/class/drm") else {
        return false;
    };
    for entry in entries.flatten() {
        let name = entry.file_name();
        let name_str = name.to_string_lossy();
        if !name_str.starts_with("card") || name_str.contains('-') {
            continue;
        }
        let uevent_path = entry.path().join("device/uevent");
        if let Ok(content) = std::fs::read_to_string(&uevent_path) {
            for line in content.lines() {
                if let Some(driver) = line.strip_prefix("DRIVER=") {
                    if matches!(driver.trim(), "i915" | "xe") {
                        return true;
                    }
                }
                if let Some(pci_id) = line.strip_prefix("PCI_ID=") {
                    if pci_id.trim().to_ascii_uppercase().starts_with("8086:") {
                        return true;
                    }
                }
            }
        }
        let vendor_path = entry.path().join("device/vendor");
        if let Ok(vendor) = std::fs::read_to_string(&vendor_path) {
            if vendor.trim().eq_ignore_ascii_case("0x8086") {
                return true;
            }
        }
    }
    false
}

#[cfg(target_os = "linux")]
fn has_usable_dri_render_node() -> bool {
    let Ok(entries) = std::fs::read_dir("/dev/dri") else {
        return false;
    };
    for entry in entries.flatten() {
        let name = entry.file_name();
        if name.to_string_lossy().starts_with("renderD")
            && std::fs::OpenOptions::new()
                .read(true)
                .open(entry.path())
                .is_ok()
        {
            return true;
        }
    }
    false
}

#[cfg(target_os = "linux")]
fn has_software_drm_kernel_driver() -> bool {
    let Ok(entries) = std::fs::read_dir("/sys/class/drm") else {
        return false;
    };
    for entry in entries.flatten() {
        let name = entry.file_name();
        let name_str = name.to_string_lossy();
        if !name_str.starts_with("card") || name_str.contains('-') {
            continue;
        }
        let uevent_path = entry.path().join("device/uevent");
        if let Ok(content) = std::fs::read_to_string(&uevent_path) {
            for line in content.lines() {
                if let Some(driver) = line.strip_prefix("DRIVER=") {
                    if matches!(
                        driver.trim(),
                        "bochs-drm" | "qxl" | "cirrus" | "vesafb" | "simpledrm"
                    ) {
                        return true;
                    }
                }
            }
        }
    }
    false
}

/// Configures WebKitGTK environment variables before GTK/WebKitGTK initialization.
/// Preserves full HW GPU DMA-BUF acceleration when a usable DRI render node is present,
/// and automatically protects software-GL / no-DRM sessions from blank frames and 256px clipping.
#[cfg(target_os = "linux")]
fn configure_linux_webkit_env(accel_mode: GraphicsAccelerationMode) {
    let wayland_display = std::env::var("WAYLAND_DISPLAY").ok();
    let xdg_session_type = std::env::var("XDG_SESSION_TYPE").ok();
    let gdk_backend = std::env::var("GDK_BACKEND").ok();
    let existing_dmabuf = std::env::var("WEBKIT_DISABLE_DMABUF_RENDERER").ok();
    let existing_compositing = std::env::var("WEBKIT_DISABLE_COMPOSITING_MODE").ok();
    let opt_in = std::env::var("DICTATOR_LIBERATED_DISABLE_DMABUF").ok();
    let libgl_sw = std::env::var("LIBGL_ALWAYS_SOFTWARE").ok();
    let mesa_override = std::env::var("MESA_LOADER_DRIVER_OVERRIDE").ok();
    let gallium_driver = std::env::var("GALLIUM_DRIVER").ok();

    let on_wayland = !gdk_backend
        .as_deref()
        .is_some_and(|v| v.trim().eq_ignore_ascii_case("x11"))
        && (wayland_display
            .as_deref()
            .is_some_and(|v| !v.trim().is_empty())
            || xdg_session_type
                .as_deref()
                .is_some_and(|v| v.trim().eq_ignore_ascii_case("wayland")));
    let on_x11 = !on_wayland
        || gdk_backend
            .as_deref()
            .is_some_and(|v| v.trim().eq_ignore_ascii_case("x11"))
        || xdg_session_type
            .as_deref()
            .is_some_and(|v| v.trim().eq_ignore_ascii_case("x11"));

    let (disable_dmabuf, disable_compositing) = should_disable_webkit_dmabuf_and_compositing(
        accel_mode,
        on_wayland,
        on_x11,
        existing_dmabuf.as_deref(),
        existing_compositing.as_deref(),
        opt_in.as_deref(),
        libgl_sw.as_deref(),
        mesa_override.as_deref(),
        gallium_driver.as_deref(),
        has_usable_dri_render_node(),
        has_software_drm_kernel_driver(),
        detect_intel_drm_gpu(),
    );

    if disable_dmabuf {
        std::env::set_var("WEBKIT_DISABLE_DMABUF_RENDERER", "1");
    }
    if disable_compositing {
        std::env::set_var("WEBKIT_DISABLE_COMPOSITING_MODE", "1");
    }

    if on_wayland && std::env::var_os("__NV_DISABLE_EXPLICIT_SYNC").is_none() {
        let nvidia_present = std::path::Path::new("/sys/module/nvidia").exists()
            || std::env::var("LIBVA_DRIVER_NAME")
                .map(|v| v.eq_ignore_ascii_case("nvidia"))
                .unwrap_or(false)
            || std::env::var("__GLX_VENDOR_LIBRARY_NAME")
                .map(|v| v.eq_ignore_ascii_case("nvidia"))
                .unwrap_or(false);
        if nvidia_present {
            std::env::set_var("__NV_DISABLE_EXPLICIT_SYNC", "1");
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum DictationCliAction {
    Toggle,
    Start,
    Stop,
}

impl DictationCliAction {
    const fn as_str(self) -> &'static str {
        match self {
            Self::Toggle => "toggle",
            Self::Start => "start",
            Self::Stop => "stop",
        }
    }
}

fn detect_dictation_cli_action(args: &[String]) -> Option<DictationCliAction> {
    for arg in args.iter().skip(1) {
        match arg.as_str() {
            "--dictation-toggle" => return Some(DictationCliAction::Toggle),
            "--dictation-start" => return Some(DictationCliAction::Start),
            "--dictation-stop" => return Some(DictationCliAction::Stop),
            _ => {}
        }
    }
    None
}

#[cfg(target_os = "linux")]
fn dictation_socket_path() -> PathBuf {
    if let Some(dir) = std::env::var_os("XDG_RUNTIME_DIR").filter(|v| !v.is_empty()) {
        return PathBuf::from(dir).join("dictator-liberated-dictation.sock");
    }
    std::env::temp_dir().join("dictator-liberated-dictation.sock")
}

fn try_forward_dictation_cli_arg(args: &[String]) -> Option<ExitCode> {
    let action = detect_dictation_cli_action(args)?;
    let action_str = action.as_str();

    #[cfg(target_os = "linux")]
    {
        use std::io::Read;
        use std::os::unix::net::UnixStream;

        let sock = dictation_socket_path();
        if let Ok(mut stream) = UnixStream::connect(&sock) {
            let _ = stream.set_read_timeout(Some(Duration::from_millis(800)));
            let _ = stream.set_write_timeout(Some(Duration::from_millis(800)));
            if stream
                .write_all(format!("{action_str}\n").as_bytes())
                .is_ok()
            {
                let _ = stream.flush();
                let mut buf = [0_u8; 64];
                let _ = stream.read(&mut buf);
                return Some(ExitCode::SUCCESS);
            }
        }

        // Fallback to Local Control IPC Unix socket (`/v1/dictation/{toggle,start,stop}`)
        let roots = default_storage_roots();
        let ipc_sock = roots.ipc_socket_path();
        if let Ok(mut stream) = UnixStream::connect(&ipc_sock) {
            let _ = stream.set_read_timeout(Some(Duration::from_secs(2)));
            let _ = stream.set_write_timeout(Some(Duration::from_secs(2)));
            let req = format!(
                "POST /v1/dictation/{action_str} HTTP/1.1\r\nHost: localhost\r\nContent-Type: application/json\r\nContent-Length: 2\r\nConnection: close\r\n\r\n{{}}"
            );
            if stream.write_all(req.as_bytes()).is_ok() {
                let _ = stream.flush();
                let mut resp = String::new();
                let _ = stream.read_to_string(&mut resp);
                if resp.starts_with("HTTP/1.1 200") {
                    return Some(ExitCode::SUCCESS);
                }
            }
        }
    }

    #[cfg(target_os = "windows")]
    {
        use std::io::Read;
        let pipe_name = r"\\.\pipe\dictator-liberated-control";
        let req = format!(
            "POST /v1/dictation/{action_str} HTTP/1.1\r\nHost: localhost\r\nContent-Type: application/json\r\nContent-Length: 2\r\nConnection: close\r\n\r\n{{}}"
        );
        for _ in 0..8 {
            match std::fs::OpenOptions::new()
                .read(true)
                .write(true)
                .open(pipe_name)
            {
                Ok(mut pipe) => {
                    if pipe.write_all(req.as_bytes()).is_ok() {
                        let _ = pipe.flush();
                        let mut resp = String::new();
                        let _ = pipe.read_to_string(&mut resp);
                        if resp.starts_with("HTTP/1.1 200") {
                            return Some(ExitCode::SUCCESS);
                        }
                    }
                    break;
                }
                Err(e) if e.raw_os_error() == Some(231) => {
                    std::thread::sleep(Duration::from_millis(40));
                }
                Err(_) => break,
            }
        }
    }

    eprintln!("Dictator daemon is not running; cannot execute --dictation-{action_str}");
    Some(ExitCode::from(1))
}

struct DesktopIpcDelegate {
    state: Arc<AppBackendState>,
    app_handle: Arc<Mutex<Option<AppHandle>>>,
}

impl DesktopIpcDelegate {
    fn current_app(&self) -> Option<AppHandle> {
        self.app_handle.lock().ok().and_then(|g| g.clone())
    }

    fn parse_body_or_empty_obj(body: &[u8]) -> Result<serde_json::Value, IpcResponse> {
        if body.is_empty() {
            return Ok(serde_json::json!({}));
        }
        parse_strict_json_bytes(body).map_err(|e| {
            IpcResponse::json(400, &serde_json::json!({ "ok": false, "error": e.to_string() }))
        })
    }
}

impl IpcRouteDelegate for DesktopIpcDelegate {
    fn handle_active_route<'life0, 'life1, 'async_trait>(
        &'life0 self,
        req: &'life1 IpcRequest,
        scope: PeerScope,
    ) -> Pin<Box<dyn Future<Output = Option<IpcResponse>> + Send + 'async_trait>>
    where
        'life0: 'async_trait,
        'life1: 'async_trait,
        Self: 'async_trait,
    {
        Box::pin(async move {
            let app_opt = self.current_app();

            if req.method == "GET" && req.path == "/v1/setup" {
                let snap = self.state.snapshot_inner().await;
                return Some(IpcResponse::json(
                    200,
                    &serde_json::json!({
                        "ok": true,
                        "transport": "BotFatherV1",
                        "paired": snap.bot_status.paired,
                        "provider_configured": snap.provider_configured,
                        "active_provider": snap.active_provider,
                        "active_model": snap.active_model,
                        "vm_phase": snap.vm_phase,
                    }),
                ));
            }

            if req.method == "POST" {
                match req.path.as_str() {
                    "/v1/setup/provision" => {
                        let val = match Self::parse_body_or_empty_obj(&req.body) {
                            Ok(v) => v,
                            Err(resp) => return Some(resp),
                        };
                        let force = val
                            .get("force")
                            .and_then(serde_json::Value::as_bool)
                            .unwrap_or(false);
                        return Some(match self.state.start_provisioning_inner(force).await {
                            Ok(snap) => IpcResponse::json(
                                200,
                                &serde_json::json!({ "ok": true, "vm_phase": snap.vm_phase }),
                            ),
                            Err(e) => IpcResponse::json(
                                500,
                                &serde_json::json!({ "ok": false, "error": e }),
                            ),
                        });
                    }
                    "/v1/setup/provider" => {
                        let val = match Self::parse_body_or_empty_obj(&req.body) {
                            Ok(v) => v,
                            Err(resp) => return Some(resp),
                        };
                        let snap = self.state.snapshot_inner().await;
                        if snap.provider_configured {
                            return Some(IpcResponse::json(
                                409,
                                &serde_json::json!({
                                    "ok": false,
                                    "error": "a model provider is already configured"
                                }),
                            ));
                        }
                        let Some(provider_raw) = val
                            .get("provider")
                            .and_then(serde_json::Value::as_str)
                            .map(str::trim)
                            .filter(|s| !s.is_empty())
                        else {
                            return Some(IpcResponse::json(
                                400,
                                &serde_json::json!({ "ok": false, "error": "missing 'provider'" }),
                            ));
                        };
                        let provider = provider_raw.to_ascii_lowercase();
                        let base_url = val
                            .get("base_url")
                            .and_then(serde_json::Value::as_str)
                            .map(str::trim)
                            .filter(|s| !s.is_empty())
                            .map(str::to_string);
                        let api_key = val
                            .get("api_key")
                            .and_then(serde_json::Value::as_str)
                            .map(str::trim)
                            .filter(|s| !s.is_empty())
                            .map(str::to_string);
                        let model = val
                            .get("model")
                            .and_then(serde_json::Value::as_str)
                            .map(str::trim)
                            .filter(|s| !s.is_empty())
                            .map(str::to_string);

                        let conn_res = match provider.as_str() {
                            "ollama" | "lm-studio" | "lmstudio" => {
                                let default_url = if provider == "ollama" {
                                    "http://127.0.0.1:11434".to_string()
                                } else {
                                    "http://127.0.0.1:1234/v1".to_string()
                                };
                                self.state
                                    .connect_local_provider_inner(
                                        provider.clone(),
                                        base_url.unwrap_or(default_url),
                                    )
                                    .await
                            }
                            "custom" => {
                                let Some(url) = base_url else {
                                    return Some(IpcResponse::json(
                                        400,
                                        &serde_json::json!({
                                            "ok": false,
                                            "error": "custom provider requires 'base_url'"
                                        }),
                                    ));
                                };
                                self.state
                                    .connect_custom_endpoint_inner(CustomEndpointInput {
                                        id: None,
                                        name: None,
                                        base_url: url,
                                        dialect: None,
                                        model: model.clone(),
                                        api_key,
                                    })
                                    .await
                            }
                            _ => {
                                let Some(key) = api_key else {
                                    return Some(IpcResponse::json(
                                        400,
                                        &serde_json::json!({
                                            "ok": false,
                                            "error": "missing 'api_key'"
                                        }),
                                    ));
                                };
                                self.state
                                    .connect_api_key_provider_inner(provider.clone(), key, base_url)
                                    .await
                            }
                        };
                        if let Err(e) = conn_res {
                            return Some(IpcResponse::json(
                                400,
                                &serde_json::json!({ "ok": false, "error": e }),
                            ));
                        }
                        if let Some(m) = model {
                            if let Err(e) = self
                                .state
                                .set_model_config_inner(ModelConfigInput {
                                    primary_model: Some(m),
                                    ..Default::default()
                                })
                                .await
                            {
                                return Some(IpcResponse::json(
                                    400,
                                    &serde_json::json!({ "ok": false, "error": e }),
                                ));
                            }
                        }
                        let updated = self.state.snapshot_inner().await;
                        return Some(IpcResponse::json(
                            200,
                            &serde_json::json!({
                                "ok": true,
                                "provider": updated.active_provider,
                                "model": updated.active_model,
                                "provider_configured": updated.provider_configured,
                            }),
                        ));
                    }
                    "/v1/setup/chatgpt/start" => {
                        return Some(match self.state.start_normahub_oauth_inner().await {
                            Ok(oauth) => IpcResponse::json(
                                200,
                                &serde_json::json!({
                                    "ok": true,
                                    "provider_id": oauth.provider_id,
                                    "auth_url": oauth.auth_url,
                                    "state": oauth.state,
                                    "pending": oauth.pending,
                                }),
                            ),
                            Err(e) => IpcResponse::json(
                                500,
                                &serde_json::json!({ "ok": false, "error": e }),
                            ),
                        });
                    }
                    "/v1/setup/connect" => {
                        let _ = self.state.set_bot_enabled_inner(true).await;
                        return Some(match self.state.start_bot_pairing_inner().await {
                            Ok(sess) => IpcResponse::json(
                                200,
                                &serde_json::json!({
                                    "ok": true,
                                    "code": sess.code,
                                    "expires_in_secs": sess.expires_in_secs,
                                    "deep_link": sess.deep_link,
                                }),
                            ),
                            Err(e) => IpcResponse::json(
                                500,
                                &serde_json::json!({ "ok": false, "error": e }),
                            ),
                        });
                    }
                    "/v1/setup/plugins/install" => {
                        let val = match Self::parse_body_or_empty_obj(&req.body) {
                            Ok(v) => v,
                            Err(resp) => return Some(resp),
                        };
                        let raw_slug = val
                            .get("plugin_id")
                            .or_else(|| val.get("slug"))
                            .and_then(serde_json::Value::as_str)
                            .map(|s| s.trim().to_ascii_lowercase())
                            .unwrap_or_default();
                        let slug = match raw_slug.as_str() {
                            "desktop-xfce" | "xfce" | "vm-desktop" => "desktop".to_string(),
                            _ => raw_slug,
                        };
                        if !builtin_vm_plugins().iter().any(|p| p.slug == slug) {
                            return Some(IpcResponse::json(
                                400,
                                &serde_json::json!({
                                    "ok": false,
                                    "error": format!("unknown built-in VM plugin '{slug}'")
                                }),
                            ));
                        }
                        return Some(match self.state.install_plugin_inner(slug.clone()).await {
                            Ok(_) => IpcResponse::json(
                                200,
                                &serde_json::json!({ "ok": true, "plugin_id": slug }),
                            ),
                            Err(e) => IpcResponse::json(
                                500,
                                &serde_json::json!({ "ok": false, "error": e }),
                            ),
                        });
                    }
                    "/v1/setup/preferences" => {
                        let val = match Self::parse_body_or_empty_obj(&req.body) {
                            Ok(v) => v,
                            Err(resp) => return Some(resp),
                        };
                        let auto_agent = val
                            .get("auto_update_agent")
                            .and_then(serde_json::Value::as_bool);
                        let auto_app = val
                            .get("auto_install_app_updates")
                            .and_then(serde_json::Value::as_bool);
                        let launch_at_login = val
                            .get("launch_at_login")
                            .and_then(serde_json::Value::as_bool);
                        let tray_only = val.get("tray_only").and_then(serde_json::Value::as_bool);
                        let auto_start_vm = val
                            .get("auto_start_vm")
                            .and_then(serde_json::Value::as_bool);
                        if auto_agent.is_some() || auto_app.is_some() {
                            if let Err(e) = self
                                .state
                                .set_update_prefs_inner(auto_agent, auto_app, None)
                                .await
                            {
                                return Some(IpcResponse::json(
                                    400,
                                    &serde_json::json!({ "ok": false, "error": e }),
                                ));
                            }
                        }
                        if launch_at_login.is_some()
                            || tray_only.is_some()
                            || auto_start_vm.is_some()
                        {
                            if let Err(e) = self
                                .state
                                .set_presence_prefs_inner(PresencePrefsInput {
                                    launch_at_login,
                                    tray_only,
                                    auto_start_vm,
                                    ..Default::default()
                                })
                                .await
                            {
                                return Some(IpcResponse::json(
                                    400,
                                    &serde_json::json!({ "ok": false, "error": e }),
                                ));
                            }
                        }
                        return Some(IpcResponse::json(200, &serde_json::json!({ "ok": true })));
                    }
                    "/v1/setup/open" => {
                        let val = match Self::parse_body_or_empty_obj(&req.body) {
                            Ok(v) => v,
                            Err(resp) => return Some(resp),
                        };
                        let target = val
                            .get("target")
                            .and_then(serde_json::Value::as_str)
                            .unwrap_or("overview")
                            .trim()
                            .to_ascii_lowercase();
                        match target.as_str() {
                            "accessibility" | "microphone" | "speech-recognition"
                            | "automation" => {
                                let kind = if target == "speech-recognition" {
                                    "speech_recognition"
                                } else {
                                    target.as_str()
                                };
                                if let Err(e) = self
                                    .state
                                    .open_os_permission_pane_inner(kind.to_string())
                                    .await
                                {
                                    return Some(IpcResponse::json(
                                        500,
                                        &serde_json::json!({ "ok": false, "error": e }),
                                    ));
                                }
                            }
                            _ => {
                                if let Some(app) = app_opt.as_ref() {
                                    show_main_window(app);
                                }
                                let section = match target.as_str() {
                                    "overview" | "home" => "home",
                                    "model" | "models" => "models",
                                    "telegram" | "messaging" => "messaging",
                                    "host-desktop" | "host_desktop" => "host_desktop",
                                    "updates" | "diagnostics" => "screen-updates",
                                    other => other,
                                };
                                if let Err(e) = self
                                    .state
                                    .open_settings_target_inner(section.to_string(), None, None)
                                    .await
                                {
                                    return Some(IpcResponse::json(
                                        500,
                                        &serde_json::json!({ "ok": false, "error": e }),
                                    ));
                                }
                            }
                        }
                        return Some(IpcResponse::json(
                            200,
                            &serde_json::json!({ "ok": true, "target": target }),
                        ));
                    }
                    "/v1/message" => {
                        let val = match Self::parse_body_or_empty_obj(&req.body) {
                            Ok(v) => v,
                            Err(resp) => return Some(resp),
                        };
                        let text = val
                            .get("prompt")
                            .or_else(|| val.get("content"))
                            .or_else(|| val.get("text"))
                            .and_then(serde_json::Value::as_str)
                            .map(str::trim)
                            .filter(|s| !s.is_empty())
                            .map(str::to_string);
                        let Some(msg_text) = text else {
                            return Some(IpcResponse::json(
                                400,
                                &serde_json::json!({ "ok": false, "error": "missing message text" }),
                            ));
                        };
                        if let Some(chat_id) =
                            val.get("chat_id").and_then(serde_json::Value::as_i64)
                        {
                            let req_msg = dictator_liberated_telegram::OutboundMessage {
                                chat_id,
                                text: msg_text,
                                reply_to_message_id: None,
                                parse_mode_markdown: true,
                            };
                            return Some(match self.state.botfather.send_message(req_msg).await {
                                Ok(receipt) => IpcResponse::json(
                                    200,
                                    &serde_json::json!({
                                        "ok": true,
                                        "chat_id": receipt.chat_id,
                                        "message_ids": receipt.message_ids,
                                    }),
                                ),
                                Err(e) => IpcResponse::json(
                                    503,
                                    &serde_json::json!({ "ok": false, "error": e.to_string() }),
                                ),
                            });
                        }
                        let conv_id = val
                            .get("conversation_id")
                            .and_then(serde_json::Value::as_str)
                            .map(str::to_string);
                        return Some(
                            match self
                                .state
                                .hermes_send_message_inner(
                                    app_opt.as_ref(),
                                    conv_id,
                                    msg_text,
                                    Vec::new(),
                                )
                                .await
                            {
                                Ok(detail) => IpcResponse::json(
                                    200,
                                    &serde_json::json!({
                                        "ok": true,
                                        "conversation_id": detail.summary.id,
                                    }),
                                ),
                                Err(e) => IpcResponse::json(
                                    503,
                                    &serde_json::json!({ "ok": false, "error": e }),
                                ),
                            },
                        );
                    }
                    "/v1/telegram-route" => {
                        let val = match Self::parse_body_or_empty_obj(&req.body) {
                            Ok(v) => v,
                            Err(resp) => return Some(resp),
                        };
                        let update: TelegramPermissionsUpdate =
                            match serde_json::from_value(val) {
                                Ok(u) => u,
                                Err(e) => {
                                    return Some(IpcResponse::json(
                                        400,
                                        &serde_json::json!({ "ok": false, "error": e.to_string() }),
                                    ));
                                }
                            };
                        return Some(
                            match self.state.update_telegram_permissions_inner(update).await {
                                Ok(pol) => IpcResponse::json(
                                    200,
                                    &serde_json::json!({ "ok": true, "policy": pol }),
                                ),
                                Err(e) => IpcResponse::json(
                                    400,
                                    &serde_json::json!({ "ok": false, "error": e }),
                                ),
                            },
                        );
                    }
                    "/v1/dictation/toggle" => {
                        return Some(
                            match self
                                .state
                                .toggle_live_dictation_inner(app_opt.as_ref())
                                .await
                            {
                                Ok(()) => IpcResponse::json(
                                    200,
                                    &serde_json::json!({ "ok": true, "action": "toggle" }),
                                ),
                                Err(e) => IpcResponse::json(
                                    500,
                                    &serde_json::json!({ "ok": false, "error": e }),
                                ),
                            },
                        );
                    }
                    "/v1/dictation/start" => {
                        return Some(
                            match self
                                .state
                                .start_live_dictation_inner(app_opt.as_ref(), None, None)
                                .await
                            {
                                Ok(_) => IpcResponse::json(
                                    200,
                                    &serde_json::json!({ "ok": true, "action": "start" }),
                                ),
                                Err(e) => IpcResponse::json(
                                    500,
                                    &serde_json::json!({ "ok": false, "error": e }),
                                ),
                            },
                        );
                    }
                    "/v1/dictation/stop" => {
                        return Some(
                            match self
                                .state
                                .stop_live_dictation_inner(app_opt.as_ref(), None)
                                .await
                            {
                                Ok(res) => IpcResponse::json(200, &serde_json::json!(res)),
                                Err(e) => IpcResponse::json(
                                    500,
                                    &serde_json::json!({ "ok": false, "error": e }),
                                ),
                            },
                        );
                    }
                    _ => {}
                }
            }
            self.state
                .dictation_api
                .handle_active_route(req, scope)
                .await
        })
    }
}

#[cfg(target_os = "linux")]
pub struct DictationSocketHandle {
    shutdown_tx: watch::Sender<bool>,
    task_handle: Option<JoinHandle<()>>,
    socket_path: PathBuf,
}

#[cfg(target_os = "linux")]
impl DictationSocketHandle {
    async fn spawn(
        state: Arc<AppBackendState>,
        app_slot: Arc<Mutex<Option<AppHandle>>>,
    ) -> Option<Self> {
        use std::os::unix::fs::PermissionsExt;

        let sock_path = dictation_socket_path();
        if let Some(parent) = sock_path.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        let _ = std::fs::remove_file(&sock_path);
        let listener = match tokio::net::UnixListener::bind(&sock_path) {
            Ok(l) => l,
            Err(err) => {
                tracing::warn!(
                    "Failed to bind dictation socket {}: {err}",
                    sock_path.display()
                );
                return None;
            }
        };
        let _ = std::fs::set_permissions(&sock_path, std::fs::Permissions::from_mode(0o600));

        let (shutdown_tx, mut shutdown_rx) = watch::channel(false);
        let task_handle = tokio::spawn(async move {
            use tokio::io::AsyncBufReadExt;
            loop {
                tokio::select! {
                    changed = shutdown_rx.changed() => {
                        if changed.is_err() || *shutdown_rx.borrow() {
                            break;
                        }
                    }
                    accept_res = listener.accept() => {
                        if let Ok((stream, _)) = accept_res {
                            let st = Arc::clone(&state);
                            let app_arc = Arc::clone(&app_slot);
                            tokio::spawn(async move {
                                let (reader, mut writer) = stream.into_split();
                                let mut buf = tokio::io::BufReader::new(reader);
                                let mut line = String::new();
                                if tokio::time::timeout(Duration::from_millis(500), buf.read_line(&mut line)).await.is_ok() {
                                    let cmd = line.trim().to_ascii_lowercase();
                                    let app_opt = app_arc.lock().ok().and_then(|g| g.clone());
                                    let res = match cmd.as_str() {
                                        "toggle" => st.toggle_live_dictation_inner(app_opt.as_ref()).await,
                                        "start" => st.start_live_dictation_inner(app_opt.as_ref(), None, None).await.map(|_| ()),
                                        "stop" => st.stop_live_dictation_inner(app_opt.as_ref(), None).await.map(|_| ()),
                                        "cancel" => st.cancel_live_dictation_inner(app_opt.as_ref()).await.map(|_| ()),
                                        _ => Err("unknown command".into()),
                                    };
                                    let reply = match res {
                                        Ok(()) => "ok\n".to_string(),
                                        Err(e) => format!("err:{e}\n"),
                                    };
                                    let _ = writer.write_all(reply.as_bytes()).await;
                                }
                            });
                        }
                    }
                }
            }
        });

        Some(Self {
            shutdown_tx,
            task_handle: Some(task_handle),
            socket_path: sock_path,
        })
    }

    async fn shutdown(mut self) {
        let _ = self.shutdown_tx.send(true);
        if let Some(handle) = self.task_handle.take() {
            let _ = tokio::time::timeout(Duration::from_secs(2), handle).await;
        }
        let _ = std::fs::remove_file(&self.socket_path);
    }
}

/// Runs headless `--worker-media` NDJSON stdin/stdout service BEFORE Tauri bootstrap.
fn run_headless_media_worker() -> ExitCode {
    let stdin = std::io::stdin();
    let stdout = std::io::stdout();
    let mut out = stdout.lock();

    #[cfg(not(target_os = "linux"))]
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .ok();
    #[cfg(not(target_os = "linux"))]
    let platform = build_platform_services();

    for line_res in stdin.lock().lines() {
        let Ok(line) = line_res else {
            break;
        };
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        let Ok(req) = serde_json::from_str::<MediaWorkerRequest>(trimmed) else {
            return ExitCode::from(2);
        };

        #[cfg(target_os = "linux")]
        let resp = dictator_liberated_platform_linux::media_worker::execute_media_request_in_process(req);

        #[cfg(not(target_os = "linux"))]
        let resp = match &runtime {
            Some(rt) => rt.block_on(platform.host_scripts_media().invoke_media_worker(req)),
            None => Err(dictator_liberated_platform_common::PlatformError::Other(
                "tokio runtime unavailable".into(),
            )),
        };

        match resp {
            Ok(val) => {
                if let Ok(json) = serde_json::to_string(&val) {
                    let _ = writeln!(out, "{json}");
                    let _ = out.flush();
                }
            }
            Err(err) => {
                let _ = writeln!(out, "{{\"error\":\"{}\"}}", err);
                let _ = out.flush();
            }
        }
    }
    ExitCode::SUCCESS
}

/// Runs headless `--worker-ui` automation helper mode BEFORE Tauri bootstrap.
fn run_headless_ui_worker() -> ExitCode {
    let stdin = std::io::stdin();
    for line_res in stdin.lock().lines() {
        if line_res.is_err() {
            break;
        }
    }
    ExitCode::SUCCESS
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HeadlessDispatch {
    MediaWorker,
    UiWorker,
    DesktopApp,
}

#[must_use]
pub fn detect_headless_dispatch(args: &[String]) -> HeadlessDispatch {
    if args.iter().any(|a| a == "--worker-media") {
        HeadlessDispatch::MediaWorker
    } else if args.iter().any(|a| a == "--worker-ui") {
        HeadlessDispatch::UiWorker
    } else {
        HeadlessDispatch::DesktopApp
    }
}

/// Handle for the background Local Control IPC listener and its graceful shutdown.
pub struct LocalIpcListenerHandle {
    shutdown_tx: watch::Sender<bool>,
    task_handle: Option<JoinHandle<()>>,
    socket_path: Option<PathBuf>,
}

impl LocalIpcListenerHandle {
    pub async fn spawn(
        ipc_server: Arc<LocalIpcServer>,
        state: Arc<AppBackendState>,
        roots: &StorageRoots,
    ) -> Option<Self> {
        #[cfg(unix)]
        {
            let sock_path = roots.ipc_socket_path();
            if let Err(err) = validate_unix_socket_path(&sock_path) {
                tracing::warn!("Skipping Local Control IPC listener: {err}");
                return None;
            }
            if let Some(parent) = sock_path.parent() {
                let _ = tokio::fs::create_dir_all(parent).await;
            }
            let _ = tokio::fs::remove_file(&sock_path).await;
            let listener = match tokio::net::UnixListener::bind(&sock_path) {
                Ok(l) => l,
                Err(err) => {
                    tracing::warn!(
                        path = %sock_path.display(),
                        "Failed to bind Local Control IPC Unix socket: {err}"
                    );
                    return None;
                }
            };
            {
                use std::os::unix::fs::PermissionsExt;
                let _ =
                    std::fs::set_permissions(&sock_path, std::fs::Permissions::from_mode(0o600));
            }

            let (shutdown_tx, mut shutdown_rx) = watch::channel(false);
            let task_handle = tokio::spawn(async move {
                loop {
                    tokio::select! {
                        changed = shutdown_rx.changed() => {
                            if changed.is_err() || *shutdown_rx.borrow() {
                                break;
                            }
                        }
                        accept_res = listener.accept() => {
                            match accept_res {
                                Ok((stream, _addr)) => {
                                    let ipc = Arc::clone(&ipc_server);
                                    let st = Arc::clone(&state);
                                    #[cfg(target_os = "linux")]
                                    let peer = dictator_liberated_platform_linux::peer_trust::extract_unix_peer_credential(&stream)
                                        .unwrap_or(PeerCredential {
                                            pid: 0,
                                            uid: None,
                                            gid: None,
                                            exe_path: None,
                                            token_bytes: Vec::new(),
                                        });
                                    #[cfg(not(target_os = "linux"))]
                                    let peer = PeerCredential {
                                        pid: 0,
                                        uid: None,
                                        gid: None,
                                        exe_path: None,
                                        token_bytes: Vec::new(),
                                    };
                                    tokio::spawn(async move {
                                        handle_ipc_http_connection(stream, ipc, st, peer).await;
                                    });
                                }
                                Err(err) => {
                                    tracing::warn!("Local Control IPC accept error: {err}");
                                    tokio::time::sleep(Duration::from_millis(50)).await;
                                }
                            }
                        }
                    }
                }
            });

            Some(Self {
                shutdown_tx,
                task_handle: Some(task_handle),
                socket_path: Some(sock_path),
            })
        }

        #[cfg(target_os = "windows")]
        {
            use std::os::windows::io::AsRawHandle;
            use tokio::net::windows::named_pipe::ServerOptions;

            let _ = roots;
            let pipe_name = r"\\.\pipe\dictator-liberated-control".to_string();
            let first_server = match ServerOptions::new()
                .first_pipe_instance(true)
                .create(&pipe_name)
            {
                Ok(s) => s,
                Err(err) => {
                    tracing::warn!("Failed to create Local Control IPC named pipe: {err}");
                    return None;
                }
            };

            let (shutdown_tx, mut shutdown_rx) = watch::channel(false);
            let task_handle = tokio::spawn(async move {
                let mut current = first_server;
                loop {
                    tokio::select! {
                        changed = shutdown_rx.changed() => {
                            if changed.is_err() || *shutdown_rx.borrow() {
                                break;
                            }
                        }
                        conn_res = current.connect() => {
                            match conn_res {
                                Ok(()) => {
                                    let pid = dictator_liberated_platform_windows::peer_trust::query_named_pipe_client_pid(
                                        current.as_raw_handle() as *mut _,
                                    )
                                    .unwrap_or(0);
                                    let peer = PeerCredential {
                                        pid,
                                        uid: None,
                                        gid: None,
                                        exe_path: None,
                                        token_bytes: Vec::new(),
                                    };
                                    let next = match ServerOptions::new().create(&pipe_name) {
                                        Ok(s) => s,
                                        Err(err) => {
                                            tracing::warn!("Failed to rotate named pipe instance: {err}");
                                            break;
                                        }
                                    };
                                    let connected = std::mem::replace(&mut current, next);
                                    let ipc = Arc::clone(&ipc_server);
                                    let st = Arc::clone(&state);
                                    tokio::spawn(async move {
                                        handle_ipc_http_connection(connected, ipc, st, peer).await;
                                    });
                                }
                                Err(err) => {
                                    tracing::warn!("Local Control IPC named pipe connect error: {err}");
                                    tokio::time::sleep(Duration::from_millis(50)).await;
                                }
                            }
                        }
                    }
                }
            });

            Some(Self {
                shutdown_tx,
                task_handle: Some(task_handle),
                socket_path: None,
            })
        }

        #[cfg(not(any(unix, target_os = "windows")))]
        {
            let _ = (ipc_server, state, roots);
            None
        }
    }

    pub async fn shutdown(mut self) {
        let _ = self.shutdown_tx.send(true);
        if let Some(mut handle) = self.task_handle.take() {
            if tokio::time::timeout(Duration::from_secs(5), &mut handle)
                .await
                .is_err()
            {
                handle.abort();
            }
        }
        if let Some(sock_path) = self.socket_path.take() {
            let _ = tokio::fs::remove_file(&sock_path).await;
        }
    }
}

fn http_status_reason(status: u16) -> &'static str {
    match status {
        200 => "OK",
        400 => "Bad Request",
        403 => "Forbidden",
        404 => "Not Found",
        413 => "Payload Too Large",
        429 => "Too Many Requests",
        500 => "Internal Server Error",
        501 => "Not Implemented",
        _ => "OK",
    }
}

fn parse_query_params(raw_query: &str) -> BTreeMap<String, String> {
    let mut map = BTreeMap::new();
    for pair in raw_query.split('&') {
        if pair.is_empty() {
            continue;
        }
        if let Some((k, v)) = pair.split_once('=') {
            map.insert(k.to_string(), v.to_string());
        } else {
            map.insert(pair.to_string(), String::new());
        }
    }
    map
}

async fn read_ipc_http_request<S: AsyncRead + Unpin>(
    stream: &mut S,
    peer: PeerCredential,
) -> Result<IpcRequest, (u16, String)> {
    const MAX_HEADER_BYTES: usize = 64 * 1024;
    const MAX_BODY_BYTES: usize = 16 * 1024 * 1024;

    let mut raw = Vec::new();
    let mut buf = [0_u8; 4096];
    let header_end = loop {
        if let Some(pos) = raw.windows(4).position(|w| w == b"\r\n\r\n") {
            break pos;
        }
        if raw.len() >= MAX_HEADER_BYTES {
            return Err((400, "HTTP headers exceed 64 KiB".into()));
        }
        let n = stream
            .read(&mut buf)
            .await
            .map_err(|e| (400, format!("IPC read error: {e}")))?;
        if n == 0 {
            return Err((400, "unexpected EOF before HTTP headers".into()));
        }
        raw.extend_from_slice(&buf[..n]);
    };

    let header_str = std::str::from_utf8(&raw[..header_end])
        .map_err(|_| (400, "non-UTF-8 HTTP request headers".into()))?;
    let mut lines = header_str.split("\r\n");
    let req_line = lines
        .next()
        .ok_or_else(|| (400, "missing HTTP request line".to_string()))?;
    let mut parts = req_line.split_whitespace();
    let method = parts
        .next()
        .ok_or_else(|| (400, "missing HTTP method".to_string()))?
        .to_ascii_uppercase();
    let target = parts
        .next()
        .ok_or_else(|| (400, "missing HTTP target".to_string()))?;

    let (path, query) = match target.split_once('?') {
        Some((p, q)) => (p.to_string(), parse_query_params(q)),
        None => (target.to_string(), BTreeMap::new()),
    };

    let mut content_length: usize = 0;
    for line in lines {
        if let Some((k, v)) = line.split_once(':') {
            if k.trim().eq_ignore_ascii_case("content-length") {
                content_length = v
                    .trim()
                    .parse::<usize>()
                    .map_err(|_| (400, "invalid Content-Length header".to_string()))?;
            }
        }
    }
    if content_length > MAX_BODY_BYTES {
        return Err((413, "IPC request body exceeds 16 MiB".into()));
    }

    let mut body = raw[header_end + 4..].to_vec();
    while body.len() < content_length {
        let n = stream
            .read(&mut buf)
            .await
            .map_err(|e| (400, format!("IPC body read error: {e}")))?;
        if n == 0 {
            return Err((400, "unexpected EOF reading IPC body".into()));
        }
        body.extend_from_slice(&buf[..n]);
    }
    body.truncate(content_length);

    Ok(IpcRequest {
        method,
        path,
        query,
        body,
        peer,
    })
}

async fn write_ipc_http_response<S: AsyncWrite + Unpin>(
    stream: &mut S,
    resp: &dictator_liberated_core::ipc_server::IpcResponse,
) {
    let reason = http_status_reason(resp.status);
    let mut head = format!(
        "HTTP/1.1 {} {}\r\nContent-Type: {}\r\nContent-Length: {}\r\nConnection: close\r\n",
        resp.status,
        reason,
        resp.content_type,
        resp.body.len(),
    );
    for (k, v) in &resp.headers {
        let safe_k = k.replace(['\r', '\n'], "");
        let safe_v = v.replace(['\r', '\n'], "");
        head.push_str(&format!("{safe_k}: {safe_v}\r\n"));
    }
    head.push_str("\r\n");

    let _ = tokio::time::timeout(Duration::from_secs(IPC_SEND_TIMEOUT_SECS), async {
        stream.write_all(head.as_bytes()).await?;
        stream.write_all(&resp.body).await?;
        stream.flush().await?;
        stream.shutdown().await
    })
    .await;
}

async fn handle_ipc_http_connection<S: AsyncRead + AsyncWrite + Unpin>(
    mut stream: S,
    ipc: Arc<LocalIpcServer>,
    state: Arc<AppBackendState>,
    peer: PeerCredential,
) {
    let req_res = tokio::time::timeout(
        Duration::from_secs(IPC_RECV_TIMEOUT_SECS),
        read_ipc_http_request(&mut stream, peer),
    )
    .await;

    let resp = match req_res {
        Ok(Ok(req)) => {
            let cfg = state.current_config().await;
            ipc.handle_request(&req, &cfg, Utc::now()).await
        }
        Ok(Err((status, msg))) => {
            dictator_liberated_core::ipc_server::IpcResponse::json(status, &serde_json::json!({"error": msg}))
        }
        Err(_) => dictator_liberated_core::ipc_server::IpcResponse::json(
            408,
            &serde_json::json!({"error": "IPC request receive timed out"}),
        ),
    };

    write_ipc_http_response(&mut stream, &resp).await;
}

/// Executes the 45-second forced-exit watchdog alongside graceful VM/BotFather/IPC/dictation teardown.
pub async fn run_shutdown_with_watchdog(
    state: Arc<AppBackendState>,
    ipc_handle: Option<LocalIpcListenerHandle>,
    #[cfg(target_os = "linux")] dictation_handle: Option<DictationSocketHandle>,
    watchdog_secs: u64,
) {
    let watchdog = tokio::spawn(async move {
        tokio::time::sleep(Duration::from_secs(watchdog_secs)).await;
        tracing::error!(
            timeout_secs = watchdog_secs,
            "Dictator graceful shutdown exceeded watchdog; forcing exit"
        );
        std::process::exit(0);
    });

    if let Some(ipc) = ipc_handle {
        ipc.shutdown().await;
    }
    #[cfg(target_os = "linux")]
    if let Some(dh) = dictation_handle {
        dh.shutdown().await;
    }
    state.graceful_shutdown().await;
    watchdog.abort();
}

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().collect();

    // 0. Global dictation hotkey `--dictation-toggle|start|stop` forwarding BEFORE Tauri/GTK bootstrap
    if let Some(code) = try_forward_dictation_cli_arg(&args) {
        return code;
    }

    // 1. Headless `--worker-media` / `--worker-ui` dispatch interception BEFORE Tauri bootstrap
    match detect_headless_dispatch(&args) {
        HeadlessDispatch::MediaWorker => return run_headless_media_worker(),
        HeadlessDispatch::UiWorker => return run_headless_ui_worker(),
        HeadlessDispatch::DesktopApp => {}
    }

    sanitize_inherited_allocator_env();
    #[cfg(target_os = "linux")]
    configure_linux_process_env();
    let roots = default_storage_roots();
    #[cfg(target_os = "linux")]
    {
        let accel_mode = read_graphics_acceleration_mode(&roots);
        configure_linux_webkit_env(accel_mode);
    }

    // BUG-15: Cap Tokio runtime worker pool and share it with Tauri's async runtime
    // instead of spawning 2x num_cpus worker threads.
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(4)
        .max_blocking_threads(8)
        .enable_all()
        .build()
        .expect("failed to initialize Dictator tokio runtime");
    tauri::async_runtime::set(runtime.handle().clone());

    let platform = build_platform_services();

    // 2. Single-instance lock via PlatformServices::presence_tray() (8s timeout)
    // Acquired BEFORE init_host_logging_and_panic_hook so secondary launches never rotate
    // or wipe the running instance's logs/host.log (P0-7).
    let single_instance_guard = runtime.block_on(async {
        let _ = tokio::fs::create_dir_all(&roots.config_control_root).await;
        match platform
            .presence_tray()
            .acquire_single_instance(&roots.app_lock_path(), SINGLE_INSTANCE_TIMEOUT_MS)
            .await
        {
            Ok(guard) => Some(guard),
            Err(_) => {
                let _ = platform.presence_tray().activate_existing_instance().await;
                None
            }
        }
    });

    if single_instance_guard.is_none() {
        return ExitCode::SUCCESS;
    }

    init_host_logging_and_panic_hook(&roots);
    tracing::info!(
        pid = std::process::id(),
        "Dictator desktop host starting (single-instance lock acquired)"
    );

    let emitter = EventEmitter::new();
    let app_handle_slot: Arc<Mutex<Option<AppHandle>>> = Arc::new(Mutex::new(None));
    let app_slot_for_setup = Arc::clone(&app_handle_slot);
    let app_slot_for_dictation = Arc::clone(&app_handle_slot);

    let (backend, mut ipc_handle) = runtime.block_on(async {
        let _ = platform
            .process_power()
            .install_signal_handlers(SHUTDOWN_WATCHDOG_SECS)
            .await;

        let state = Arc::new(
            AppBackendState::initialize_live(Arc::clone(&platform), roots.clone(), emitter.clone())
                .await,
        );

        let delegate: Arc<dyn IpcRouteDelegate> = Arc::new(DesktopIpcDelegate {
            state: Arc::clone(&state),
            app_handle: Arc::clone(&app_handle_slot),
        });
        let ipc_server = Arc::new(
            LocalIpcServer::new(
                platform.peer_trust(),
                Arc::clone(&state.persistence),
                roots.config_control_root.join("setup_open_backoff.json"),
                PeerAuthSettings::default(),
            )
            .with_delegate(delegate),
        );
        let ipc_handle =
            LocalIpcListenerHandle::spawn(Arc::clone(&ipc_server), Arc::clone(&state), &roots)
                .await;

        (state, ipc_handle)
    });

    let (shutdown_tx, shutdown_rx) = watch::channel(false);
    let shutdown_tx_for_signal = shutdown_tx.clone();
    let shutdown_rx_for_setup = shutdown_rx.clone();

    let launched_at_login = is_login_launch_arg(&args);
    let startup_deep_link = args.iter().find(|a| a.starts_with("dictator-liberated://")).cloned();

    let backend_for_setup = Arc::clone(&backend);
    let backend_for_exit = Arc::clone(&backend);
    let rt_handle = runtime.handle().clone();
    let tray_debouncer = Arc::new(Mutex::new(TrayClickDebouncer::new()));

    let app = tauri::Builder::default()
        .manage(Arc::clone(&backend))
        .setup(move |app| {
            let app_handle = app.handle().clone();
            emitter.attach_app_handle(app_handle.clone());
            if let Ok(mut slot) = app_slot_for_setup.lock() {
                *slot = Some(app_handle.clone());
            }

            spawn_linux_hicolor_icon_install();
            apply_startup_hyprland_overlay_rules();
            set_main_window_icon(&app_handle);

            #[cfg(target_os = "linux")]
            if let Some(main_win) = app.get_webview_window(WindowKind::Main.label()) {
                use tauri::Emitter;
                let nav_app = app_handle.clone();
                let focus_win = main_win.clone();
                if let Ok(gtk_win) = main_win.gtk_window() {
                    use gtk::prelude::WidgetExt;
                    gtk_win.connect_focus_in_event(move |_, _| {
                        let _ = focus_win.with_webview(|webview| {
                            if !webview.inner().has_focus() {
                                webview.inner().grab_focus();
                            }
                        });
                        glib::Propagation::Proceed
                    });
                }
                let _ = main_win.with_webview(move |webview| {
                    use gtk::prelude::*;
                    let inner = webview.inner();
                    crate::windows::attach_webkit_crash_recovery(&inner, "main");
                    inner.grab_focus();
                    inner.connect_button_press_event(move |_widget, event: &gdk::EventButton| {
                        match event.button() {
                            8 => {
                                if event.event_type() == gdk::EventType::ButtonPress {
                                    let _ = nav_app.emit("app://mouse-nav", "back");
                                }
                                glib::Propagation::Stop
                            }
                            9 => {
                                if event.event_type() == gdk::EventType::ButtonPress {
                                    let _ = nav_app.emit("app://mouse-nav", "forward");
                                }
                                glib::Propagation::Stop
                            }
                            _ => glib::Propagation::Proceed,
                        }
                    });
                });
            }

            if let Err(err) = setup_tauri_tray(&app_handle, Arc::clone(&tray_debouncer)) {
                tracing::warn!("Failed to setup system tray: {err}");
            }

            let state_setup = Arc::clone(&backend_for_setup);
            let app_setup = app_handle.clone();
            let deep_link = startup_deep_link.clone();
            let mut shutdown_rx_setup = shutdown_rx_for_setup.clone();
            #[cfg(target_os = "linux")]
            let sig_shutdown_tx = shutdown_tx_for_signal.clone();
            #[cfg(target_os = "linux")]
            let sig_app = app_handle.clone();
            #[cfg(not(target_os = "linux"))]
            let _ = &shutdown_tx_for_signal;

            rt_handle.spawn(async move {
                #[cfg(target_os = "linux")]
                {
                    let cb_shutdown_tx = sig_shutdown_tx.clone();
                    let cb_app = sig_app.clone();
                    dictator_liberated_platform_linux::process_power::register_shutdown_callback(move || {
                        let _ = cb_shutdown_tx.send(true);
                        cb_app.exit(0);
                    });
                }

                // Login-launch closed-window policy (13.1.1) — show main window immediately on launch
                let open_main = state_setup
                    .should_open_main_window_on_launch(launched_at_login)
                    .await;

                if let Some(uri) = deep_link {
                    let _ = state_setup.apply_startup_deep_link(&uri).await;
                    show_main_window(&app_setup);
                    let _ = state_setup
                        .set_window_visibility_inner(true, Some(false))
                        .await;
                } else if open_main {
                    show_main_window(&app_setup);
                    let _ = state_setup
                        .set_window_visibility_inner(true, Some(false))
                        .await;
                } else {
                    hide_main_window(&app_setup);
                    let _ = state_setup
                        .set_window_visibility_inner(false, Some(false))
                        .await;
                    let _ = state_setup
                        .journal
                        .append(
                            "lifecycle",
                            "Login-launch policy kept main window closed in system tray",
                        )
                        .await;
                }

                #[cfg(target_os = "linux")]
                {
                    let mut shortcut_rx = state_setup.global_shortcuts.subscribe_events();
                    let st_shortcuts = Arc::clone(&state_setup);
                    let app_shortcuts = app_setup.clone();
                    let mut sc_shutdown_rx = shutdown_rx_setup.clone();
                    tokio::spawn(async move {
                        use dictator_liberated_platform_linux::global_shortcuts::PortalShortcutEvent;
                        loop {
                            tokio::select! {
                                changed = sc_shutdown_rx.changed() => {
                                    if changed.is_err() || *sc_shutdown_rx.borrow() {
                                        break;
                                    }
                                }
                                evt_res = shortcut_rx.recv() => {
                                    match evt_res {
                                        Ok(PortalShortcutEvent::Activated) => {
                                            let st_task = Arc::clone(&st_shortcuts);
                                            let app_task = app_shortcuts.clone();
                                            tokio::spawn(async move {
                                                if st_task.get_dictation_config_inner().await.config.enabled {
                                                    let _ = st_task
                                                        .toggle_live_dictation_inner(Some(&app_task))
                                                        .await;
                                                }
                                            });
                                        }
                                        Ok(PortalShortcutEvent::Deactivated) => {
                                            let st_task = Arc::clone(&st_shortcuts);
                                            let app_task = app_shortcuts.clone();
                                            tokio::spawn(async move {
                                                if st_task.get_dictation_config_inner().await.config.enabled {
                                                    let _ = st_task
                                                        .stop_live_dictation_inner(Some(&app_task), None)
                                                        .await;
                                                }
                                            });
                                        }
                                        Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => continue,
                                        Err(tokio::sync::broadcast::error::RecvError::Closed) => break,
                                    }
                                }
                            }
                        }
                    });
                    if state_setup
                        .get_dictation_config_inner()
                        .await
                        .config
                        .enabled
                    {
                        let _ = state_setup.sync_dictation_shortcut_binding().await;
                    } else {
                        // BUG-31: Ensure no X11 XI2 / portal / Hyprland global hotkey listener
                        // remains active when dictation is disabled.
                        state_setup.global_shortcuts.unbind_all().await;
                    }

                    // Re-apply Hyprland dictation keybind automatically after Hyprland reloads
                    // config (e.g. theme switches, monitor hotplug, or `hyprctl reload`).
                    let st_hypr_reload = Arc::clone(&state_setup);
                    let hypr_shutdown_rx = shutdown_rx_setup.clone();
                    tokio::spawn(async move {
                        let st_cb = Arc::clone(&st_hypr_reload);
                        let on_reload: Arc<dyn Fn() + Send + Sync> = Arc::new(move || {
                            let st_inner = Arc::clone(&st_cb);
                            tokio::spawn(async move {
                                // Give Hyprland a moment to finish reloading before re-registering.
                                tokio::time::sleep(Duration::from_millis(250)).await;
                                apply_startup_hyprland_overlay_rules();
                                if st_inner.get_dictation_config_inner().await.config.enabled {
                                    let _ = st_inner.sync_dictation_shortcut_binding().await;
                                }
                            });
                        });
                        dictator_liberated_platform_linux::global_shortcuts::LinuxGlobalShortcutManager::watch_hyprland_config_reloads(
                            hypr_shutdown_rx,
                            on_reload,
                        )
                        .await;
                    });
                }

                #[cfg(target_os = "windows")]
                {
                    let mut win_rx = state_setup.windows_shortcuts.subscribe_events();
                    let st_win = Arc::clone(&state_setup);
                    let app_win = app_setup.clone();
                    let mut sc_shutdown_rx = shutdown_rx_setup.clone();
                    tokio::spawn(async move {
                        use dictator_liberated_platform_windows::global_shortcuts::WindowsShortcutEvent;
                        loop {
                            tokio::select! {
                                changed = sc_shutdown_rx.changed() => {
                                    if changed.is_err() || *sc_shutdown_rx.borrow() {
                                        break;
                                    }
                                }
                                evt_res = win_rx.recv() => {
                                    match evt_res {
                                        Ok(WindowsShortcutEvent::Triggered) => {
                                            let st_task = Arc::clone(&st_win);
                                            let app_task = app_win.clone();
                                            tokio::spawn(async move {
                                                let _ = st_task
                                                    .toggle_live_dictation_inner(Some(&app_task))
                                                    .await;
                                            });
                                        }
                                        Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => continue,
                                        Err(tokio::sync::broadcast::error::RecvError::Closed) => break,
                                    }
                                }
                            }
                        }
                    });
                    if state_setup
                        .get_dictation_config_inner()
                        .await
                        .config
                        .enabled
                    {
                        let _ = state_setup.sync_dictation_shortcut_binding().await;
                    }
                }

                let initial = state_setup.snapshot_inner().await;
                #[cfg(target_os = "linux")]
                crate::commands::sync_linux_autostart_desktop_file(
                    initial.desktop_settings.launch_at_login,
                );
                sync_tray_presentation(Some(&app_setup), &state_setup.platform, &initial.tray)
                    .await;
                if initial.bot_status.enabled
                    && state_setup.botfather.load_validated_token().await.is_ok()
                {
                    let _ = state_setup.botfather.start().await;
                }
                state_setup.start_telegram_agent_loops().await;
                {
                    let st_autostart_vm = Arc::clone(&state_setup);
                    tokio::spawn(async move {
                        st_autostart_vm.maybe_auto_start_vm_on_launch().await;
                    });
                }

                // Adaptive 1.5s / 10s visibility-gated poller loop (13.1.3 & 13.3.3)
                #[cfg(all(target_os = "linux", target_env = "gnu"))]
                let mut last_heap_trim = std::time::Instant::now();
                loop {
                    let interval_ms = state_setup.current_poll_interval_ms().await;
                    tokio::select! {
                        changed = shutdown_rx_setup.changed() => {
                            if changed.is_err() || *shutdown_rx_setup.borrow() {
                                break;
                            }
                        }
                        _ = tokio::time::sleep(Duration::from_millis(interval_ms)) => {
                            if *shutdown_rx_setup.borrow() {
                                break;
                            }
                            state_setup.run_adaptive_poll_tick(Some(&app_setup)).await;
                            // BUG-08: Periodically release freed glibc arena pages back to the OS.
                            #[cfg(all(target_os = "linux", target_env = "gnu"))]
                            if last_heap_trim.elapsed() >= Duration::from_secs(60) {
                                glibc_malloc::trim_heap();
                                last_heap_trim = std::time::Instant::now();
                            }
                        }
                    }
                }
            });

            Ok(())
        })
        .on_window_event(|window, event| {
            let label = window.label().to_string();
            let app_handle = window.app_handle().clone();
            if let WindowEvent::Focused(focused) = event {
                if label == WindowKind::Main.label() {
                    if *focused {
                        crate::windows::hide_confirm_overlay(&app_handle);
                        crate::windows::hide_reply_toast(&app_handle);
                    }
                    let is_visible = window.is_visible().unwrap_or(false);
                    let _ = tauri::Emitter::emit(
                        &app_handle,
                        "window-visibility",
                        serde_json::json!({ "visible": is_visible, "focused": *focused }),
                    );
                }
            }
            if let WindowEvent::CloseRequested { api, .. } = event {
                if label == WindowKind::Main.label() {
                    let minimize = app_handle
                        .try_state::<Arc<AppBackendState>>()
                        .map(|s| s.should_minimize_to_tray_sync())
                        .unwrap_or(false);
                    if minimize {
                        api.prevent_close();
                        let _ = window.hide();
                        let _ = tauri::Emitter::emit(
                            &app_handle,
                            "window-visibility",
                            serde_json::json!({ "visible": false, "focused": false }),
                        );
                        if let Some(state) = app_handle.try_state::<Arc<AppBackendState>>() {
                            let st = Arc::clone(&state);
                            tauri::async_runtime::spawn(async move {
                                let _ = st.set_window_visibility_inner(false, Some(false)).await;
                            });
                        }
                    } else {
                        app_handle.exit(0);
                    }
                } else if label == WindowKind::VmDetached.label() {
                    api.prevent_close();
                    let _ = window.set_fullscreen(false);
                    let _ = window.hide();
                    if let Some(state) = app_handle.try_state::<Arc<AppBackendState>>() {
                        let st = Arc::clone(&state);
                        let handle_for_task = app_handle.clone();
                        tauri::async_runtime::spawn(async move {
                            let _ = st
                                .close_detached_desktop_inner(Some(&handle_for_task))
                                .await;
                        });
                    }
                }
            }
        })
        .invoke_handler(tauri::generate_handler![
            commands::get_app_snapshot,
            commands::complete_oobe,
            commands::skip_oobe,
            commands::reopen_oobe,
            commands::set_presence_prefs,
            commands::set_desktop_settings,
            commands::quit_app,
            commands::set_window_visibility,
            commands::open_settings_target,
            commands::open_external_url,
            commands::reveal_in_file_manager,
            commands::start_provisioning,
            commands::pause_workspace_setup,
            commands::resume_workspace_setup,
            commands::start_vm,
            commands::stop_vm,
            commands::restart_vm,
            commands::reset_vm_disk,
            commands::remove_vm,
            commands::get_vm_stats,
            commands::exec_vm_console,
            commands::vm_tty_exec,
            commands::vm_tty_reset,
            commands::kill_vm_process,
            commands::install_vm_packages,
            commands::restore_pre_reset_copy,
            commands::delete_pre_reset_copy,
            commands::migrate_vm_storage,
            commands::revert_local_storage,
            commands::set_vm_resources,
            commands::pick_vm_shared_folder,
            commands::add_vm_shared_folder,
            commands::update_vm_shared_folder,
            commands::remove_vm_shared_folder,
            commands::tail_activity_log,
            commands::list_providers,
            commands::connect_api_key_provider,
            commands::connect_local_provider,
            commands::connect_custom_endpoint,
            commands::activate_provider,
            commands::remove_provider,
            commands::start_normahub_oauth,
            commands::cancel_oauth,
            commands::fetch_provider_models,
            commands::list_models,
            commands::set_model_config,
            commands::run_model_probe,
            commands::run_eval_suite,
            commands::get_bot_status,
            commands::save_bot_token,
            commands::remove_bot_token,
            commands::set_bot_enabled,
            commands::start_bot_pairing,
            commands::cancel_bot_pairing,
            commands::disconnect_bot,
            commands::get_telegram_permissions,
            commands::update_telegram_permissions,
            commands::restore_tampered_policy,
            commands::get_telegram_activity_log,
            commands::export_telegram_activity_log,
            commands::clear_telegram_activity_log,
            commands_mtproto::get_mtproto_account_status,
            commands_mtproto::start_mtproto_qr_login,
            commands_mtproto::poll_mtproto_qr_login,
            commands_mtproto::submit_mtproto_phone,
            commands_mtproto::start_mtproto_phone_login,
            commands_mtproto::mtproto_resend_code,
            commands_mtproto::submit_mtproto_code,
            commands_mtproto::submit_mtproto_2fa_password,
            commands_mtproto::submit_mtproto_2fa,
            commands_mtproto::logout_mtproto_account,
            commands_mtproto::logout_mtproto,
            commands_mtproto::save_tg_api_credentials_override,
            commands_mtproto::set_mtproto_api_override,
            commands_mtproto::set_mtproto_ai_tools_enabled,
            commands_mtproto::list_mtproto_contacts,
            commands_mtproto::hydrate_mtproto_contact_avatars,
            commands::get_active_confirmation_prompt,
            commands::resolve_confirmation,
            commands::get_active_reply_toast,
            commands::dismiss_reply_toast,
            commands::open_chat_from_reply_toast,
            commands::take_pending_open_conversation,
            commands::get_host_desktop_permissions,
            commands::update_host_script_rule,
            commands::forget_remembered_answer,
            commands::set_host_desktop_prefs,
            commands::list_secret_names,
            commands::save_secret,
            commands::delete_secret,
            commands::respond_secret_request,
            commands::list_plugins,
            commands::install_plugin,
            commands::remove_plugin,
            commands::install_mcp_server,
            commands::remove_mcp_server,
            commands::test_mcp_server,
            commands::update_mcp_tool_rule,
            commands::get_memory_snapshot,
            commands::add_memory,
            commands::forget_memory,
            commands::query_deep_memory,
            commands::set_memory_prefs,
            commands::clear_all_memories,
            commands::get_agent_profile_files,
            commands::open_agent_profile_file,
            commands::get_dictation_config,
            commands::update_dictation_config,
            commands::start_shortcut_record,
            commands::stop_shortcut_record,
            commands::advance_onboarding,
            commands::open_main_from_tray,
            commands::list_audio_devices,
            commands::start_live_dictation,
            commands::stop_live_dictation,
            commands::cancel_live_dictation,
            commands::play_sound_cue,
            commands::get_dictation_shortcut_status,
            commands::bind_dictation_shortcut,
            commands::preview_dictation_hud,
            commands::start_mic_monitor,
            commands::stop_mic_monitor,
            commands::get_mic_level_snapshot,
            commands::trigger_dictation_test,
            commands::open_os_permission_pane,
            commands::repair_stale_permission,
            commands::check_updates,
            commands::set_update_prefs,
            commands::install_app_update,
            commands::trigger_agent_update,
            commands::export_diagnostics_bundle,
            commands::log_frontend_error,
            commands::get_about_info,
            commands::set_setup_lab_scenario,
            commands::set_desktop_takeover,
            commands::attach_desktop_viewport,
            commands::open_detached_desktop,
            commands::close_detached_desktop,
            commands_hermes_chat::hermes_list_conversations,
            commands_hermes_chat::hermes_get_conversation,
            commands_hermes_chat::hermes_create_conversation,
            commands_hermes_chat::hermes_send_message,
            commands_hermes_chat::hermes_cancel_message,
            commands_hermes_chat::hermes_rename_conversation,
            commands_hermes_chat::hermes_set_conversation_model,
            commands_hermes_chat::hermes_set_conversation_workdir,
            commands_hermes_chat::hermes_delete_conversation,
            commands_hermes_chat::hermes_generate_conversation_title,
            commands_hermes_chat::hermes_list_slash_commands,
            commands_hermes_chat::hermes_execute_slash_command,
            commands_hermes_chat::hermes_read_dropped_attachments,
            commands_hermes_chat::hermes_get_queued_messages,
            commands_hermes_chat::hermes_remove_queued_message,
            commands_hermes_chat::hermes_clear_queued_messages,
            commands_hermes_chat::hermes_drain_queued_messages,
        ])
        .build(tauri::generate_context!())
        .expect("error while building Dictator Tauri application");

    #[cfg(target_os = "linux")]
    let mut dictation_handle = runtime.block_on(async {
        let dictation_enabled = backend.get_dictation_config_inner().await.config.enabled;
        if dictation_enabled {
            DictationSocketHandle::spawn(Arc::clone(&backend), app_slot_for_dictation).await
        } else {
            // BUG-30: Only bind dictator-liberated-dictation.sock when dictation is enabled;
            // unlink any stale socket file left from a previous run.
            let _ = std::fs::remove_file(dictation_socket_path());
            None
        }
    });
    #[cfg(not(target_os = "linux"))]
    let _ = app_slot_for_dictation;

    let app_lock_path = roots.app_lock_path();
    let app_lock_path_for_exit = app_lock_path.clone();
    let mut runtime = Some(runtime);
    let mut single_instance_guard = single_instance_guard;

    app.run(move |app_handle, event| {
        if let RunEvent::Exit = event {
            tracing::info!("Dictator desktop host received RunEvent::Exit; starting shutdown");
            // P0-4: Keep a dedicated OS hard-exit watchdog thread armed all the way through
            // runtime drop and main() exit so blocking pool tasks can never hang exit for 126s.
            let watchdog_lock_path = app_lock_path_for_exit.clone();
            let _ = std::thread::Builder::new()
                .name("dictator-hard-exit-watchdog".into())
                .spawn(move || {
                    std::thread::sleep(Duration::from_secs(HARD_SHUTDOWN_WATCHDOG_SECS));
                    tracing::error!(
                        timeout_secs = HARD_SHUTDOWN_WATCHDOG_SECS,
                        "Dictator hard shutdown watchdog expired; removing app.lock and forcing exit"
                    );
                    let _ = std::fs::remove_file(&watchdog_lock_path);
                    std::process::exit(0);
                });

            let _ = shutdown_tx.send(true);
            teardown_tray(app_handle);
            if let Some(rt) = runtime.take() {
                rt.block_on(run_shutdown_with_watchdog(
                    Arc::clone(&backend_for_exit),
                    ipc_handle.take(),
                    #[cfg(target_os = "linux")]
                    dictation_handle.take(),
                    SHUTDOWN_WATCHDOG_SECS,
                ));
                rt.shutdown_timeout(Duration::from_secs(4));
            }
            drop(single_instance_guard.take());
            let _ = std::fs::remove_file(&app_lock_path_for_exit);
            tracing::info!("Dictator desktop host shutdown complete");
        }
    });

    let _ = std::fs::remove_file(&app_lock_path);
    std::process::exit(0);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn headless_worker_flags_intercept_before_tauri_bootstrap() {
        assert_eq!(
            detect_headless_dispatch(&["dictator-liberated-desktop".into(), "--worker-media".into()]),
            HeadlessDispatch::MediaWorker
        );
        assert_eq!(
            detect_headless_dispatch(&["dictator-liberated-desktop".into(), "--worker-ui".into()]),
            HeadlessDispatch::UiWorker
        );
        assert_eq!(
            detect_headless_dispatch(&["dictator-liberated-desktop".into(), "dictator-liberated://home".into()]),
            HeadlessDispatch::DesktopApp
        );
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn local_ipc_listener_serves_status_and_shuts_down_cleanly() {
        use std::os::unix::fs::PermissionsExt;
        use tokio::io::{AsyncReadExt, AsyncWriteExt};

        let short_id = &uuid::Uuid::new_v4().simple().to_string()[..10];
        let dir = std::env::temp_dir().join(format!("s-ipc-{short_id}"));
        std::fs::create_dir_all(&dir).unwrap();

        let platform: Arc<dyn PlatformServices> =
            Arc::new(dictator_liberated_platform_common::MockPlatformBundle::new());
        let roots = StorageRoots::resolve(&dir, None);
        let state = Arc::new(
            AppBackendState::initialize(
                Arc::clone(&platform),
                roots.clone(),
                EventEmitter::with_recording(),
            )
            .await,
        );
        let delegate: Arc<dyn IpcRouteDelegate> = state.dictation_api.clone();
        let ipc_server = Arc::new(
            LocalIpcServer::new(
                platform.peer_trust(),
                Arc::clone(&state.persistence),
                roots.config_control_root.join("setup_open_backoff.json"),
                PeerAuthSettings::default(),
            )
            .with_delegate(delegate),
        );

        let handle = LocalIpcListenerHandle::spawn(ipc_server, Arc::clone(&state), &roots)
            .await
            .expect("IPC socket listener should bind");
        let sock_path = roots.ipc_socket_path();
        assert!(sock_path.exists());
        let mode = std::fs::metadata(&sock_path).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode, 0o600);

        let mut stream = tokio::net::UnixStream::connect(&sock_path).await.unwrap();
        stream
            .write_all(b"GET /v1/status HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\n\r\n")
            .await
            .unwrap();
        stream.flush().await.unwrap();

        let mut resp_bytes = Vec::new();
        stream.read_to_end(&mut resp_bytes).await.unwrap();
        let resp_str = String::from_utf8_lossy(&resp_bytes);
        assert!(resp_str.starts_with("HTTP/1.1 200 OK\r\n"));
        assert!(resp_str.contains("\"ok\":true"));

        handle.shutdown().await;
        assert!(!sock_path.exists());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn webkit_env_detection_preserves_hw_gpu_and_protects_software_gl() {
        // Real HW GPU + Auto -> untouched
        assert_eq!(
            should_disable_webkit_dmabuf_and_compositing(
                GraphicsAccelerationMode::Auto,
                true,
                false,
                None,
                None,
                None,
                None,
                None,
                None,
                true,
                false,
                false,
            ),
            (false, false)
        );

        // Intel i915/xe GPU on X11 + Auto -> preserves BOTH DMABUF and compositing (BUG-04)
        assert_eq!(
            should_disable_webkit_dmabuf_and_compositing(
                GraphicsAccelerationMode::Auto,
                false,
                true,
                None,
                None,
                None,
                None,
                None,
                None,
                true,
                false,
                true,
            ),
            (false, false)
        );

        // Pre-existing WEBKIT_DISABLE_DMABUF_RENDERER=1 + Auto -> does not force compositing off
        assert_eq!(
            should_disable_webkit_dmabuf_and_compositing(
                GraphicsAccelerationMode::Auto,
                true,
                false,
                Some("1"),
                None,
                None,
                None,
                None,
                None,
                true,
                false,
                false,
            ),
            (false, false)
        );

        // Pre-existing WEBKIT_DISABLE_DMABUF_RENDERER=1 with explicit WEBKIT_DISABLE_COMPOSITING_MODE=0 -> respected
        assert_eq!(
            should_disable_webkit_dmabuf_and_compositing(
                GraphicsAccelerationMode::Auto,
                true,
                false,
                Some("1"),
                Some("0"),
                None,
                None,
                None,
                None,
                true,
                false,
                false,
            ),
            (false, false)
        );

        // Intel i915/xe GPU on Wayland + Auto -> untouched
        assert_eq!(
            should_disable_webkit_dmabuf_and_compositing(
                GraphicsAccelerationMode::Auto,
                true,
                false,
                None,
                None,
                None,
                None,
                None,
                None,
                true,
                false,
                true,
            ),
            (false, false)
        );

        // X11 + LIBGL_ALWAYS_SOFTWARE=1 + Auto -> disables DMABUF only, never forces compositing off
        assert_eq!(
            should_disable_webkit_dmabuf_and_compositing(
                GraphicsAccelerationMode::Auto,
                false,
                true,
                None,
                None,
                None,
                Some("1"),
                None,
                None,
                true,
                false,
                false,
            ),
            (true, false)
        );

        // No usable /dev/dri/renderD* + X11 + Auto -> disables DMABUF only
        assert_eq!(
            should_disable_webkit_dmabuf_and_compositing(
                GraphicsAccelerationMode::Auto,
                false,
                true,
                None,
                None,
                None,
                None,
                None,
                None,
                false,
                false,
                false,
            ),
            (true, false)
        );

        // No usable /dev/dri/renderD* + Wayland + Auto -> disables DMABUF only
        assert_eq!(
            should_disable_webkit_dmabuf_and_compositing(
                GraphicsAccelerationMode::Auto,
                true,
                false,
                None,
                None,
                None,
                None,
                None,
                None,
                false,
                false,
                false,
            ),
            (true, false)
        );

        // Software DRM driver on Wayland + Auto -> disables DMABUF only
        assert_eq!(
            should_disable_webkit_dmabuf_and_compositing(
                GraphicsAccelerationMode::Auto,
                true,
                false,
                None,
                None,
                None,
                None,
                None,
                None,
                true,
                true,
                false,
            ),
            (true, false)
        );

        // Explicit user env vars are never overridden
        assert_eq!(
            should_disable_webkit_dmabuf_and_compositing(
                GraphicsAccelerationMode::Compatibility,
                false,
                true,
                Some("0"),
                Some("0"),
                None,
                Some("1"),
                None,
                None,
                false,
                true,
                true,
            ),
            (false, false)
        );

        // Hardware mode never forces disable
        assert_eq!(
            should_disable_webkit_dmabuf_and_compositing(
                GraphicsAccelerationMode::Hardware,
                false,
                true,
                None,
                None,
                Some("1"),
                Some("1"),
                None,
                None,
                false,
                true,
                true,
            ),
            (false, false)
        );

        // Compatibility mode enables both when unset
        assert_eq!(
            should_disable_webkit_dmabuf_and_compositing(
                GraphicsAccelerationMode::Compatibility,
                true,
                false,
                None,
                None,
                None,
                None,
                None,
                None,
                true,
                false,
                false,
            ),
            (true, true)
        );
    }

    #[test]
    fn detects_dictation_cli_flags() {
        assert_eq!(
            detect_dictation_cli_action(&["dictator-liberated".into(), "--dictation-toggle".into()]),
            Some(DictationCliAction::Toggle)
        );
        assert_eq!(
            detect_dictation_cli_action(&["dictator-liberated".into(), "--dictation-start".into()]),
            Some(DictationCliAction::Start)
        );
        assert_eq!(
            detect_dictation_cli_action(&["dictator-liberated".into(), "--dictation-stop".into()]),
            Some(DictationCliAction::Stop)
        );
        assert_eq!(detect_dictation_cli_action(&["dictator-liberated".into()]), None);
    }

    #[tokio::test]
    async fn desktop_ipc_delegate_routes_setup_message_and_telegram() {
        let dir = std::env::temp_dir().join(format!(
            "dictator-liberated-ipc-delegate-test-{}",
            uuid::Uuid::new_v4()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        let platform: Arc<dyn PlatformServices> =
            Arc::new(dictator_liberated_platform_common::MockPlatformBundle::new());
        let roots = StorageRoots::resolve(&dir, None);
        let state = Arc::new(
            AppBackendState::initialize(
                Arc::clone(&platform),
                roots,
                EventEmitter::with_recording(),
            )
            .await,
        );
        let delegate = DesktopIpcDelegate {
            state: Arc::clone(&state),
            app_handle: Arc::new(Mutex::new(None)),
        };

        let make_req = |method: &str, path: &str, body: Vec<u8>| IpcRequest {
            method: method.to_string(),
            path: path.to_string(),
            query: std::collections::BTreeMap::new(),
            body,
            peer: dictator_liberated_platform_common::PeerCredential {
                pid: std::process::id(),
                uid: None,
                gid: None,
                exe_path: None,
                token_bytes: Vec::new(),
            },
        };

        // 1. GET /v1/setup returns setup readiness summary
        let setup_resp = delegate
            .handle_active_route(&make_req("GET", "/v1/setup", Vec::new()), PeerScope::Full)
            .await
            .expect("GET /v1/setup should be handled");
        assert_eq!(setup_resp.status, 200);
        let setup_json: serde_json::Value = serde_json::from_slice(&setup_resp.body).unwrap();
        assert_eq!(setup_json["ok"], true);
        assert_eq!(setup_json["transport"], "BotFatherV1");
        assert_eq!(setup_json["provider_configured"], false);

        // 2. POST /v1/setup/provider validates missing fields, applies provider, rejects overwrite without force
        let bad_prov = delegate
            .handle_active_route(
                &make_req("POST", "/v1/setup/provider", b"{}".to_vec()),
                PeerScope::Full,
            )
            .await
            .unwrap();
        assert_eq!(bad_prov.status, 400);

        let set_prov = delegate
            .handle_active_route(
                &make_req(
                    "POST",
                    "/v1/setup/provider",
                    br#"{"provider":"openai","api_key":"sk-test-123456","model":"gpt-4o"}"#
                        .to_vec(),
                ),
                PeerScope::Full,
            )
            .await
            .unwrap();
        assert_eq!(set_prov.status, 200);
        let set_prov_json: serde_json::Value = serde_json::from_slice(&set_prov.body).unwrap();
        assert_eq!(set_prov_json["ok"], true);
        assert_eq!(set_prov_json["provider"], "openai");
        assert_eq!(set_prov_json["provider_configured"], true);

        let conflict_prov = delegate
            .handle_active_route(
                &make_req(
                    "POST",
                    "/v1/setup/provider",
                    br#"{"provider":"anthropic","api_key":"sk-ant-123456"}"#.to_vec(),
                ),
                PeerScope::Full,
            )
            .await
            .unwrap();
        assert_eq!(conflict_prov.status, 409);

        // 3. POST /v1/setup/open handles permission pane & section navigation, rejects malformed JSON
        let open_bad_json = delegate
            .handle_active_route(
                &make_req("POST", "/v1/setup/open", b"{bad".to_vec()),
                PeerScope::Full,
            )
            .await
            .unwrap();
        assert_eq!(open_bad_json.status, 400);

        let open_perm = delegate
            .handle_active_route(
                &make_req("POST", "/v1/setup/open", br#"{"target":"accessibility"}"#.to_vec()),
                PeerScope::Full,
            )
            .await
            .unwrap();
        assert_eq!(open_perm.status, 200);

        let open_models = delegate
            .handle_active_route(
                &make_req("POST", "/v1/setup/open", br#"{"target":"models"}"#.to_vec()),
                PeerScope::Full,
            )
            .await
            .unwrap();
        assert_eq!(open_models.status, 200);
        assert_eq!(state.snapshot_inner().await.active_screen.as_deref(), Some("models"));

        // 4. POST /v1/message rejects empty text (400) and offline Hermes bridge (503)
        let empty_msg = delegate
            .handle_active_route(
                &make_req("POST", "/v1/message", br#"{"prompt":"   "}"#.to_vec()),
                PeerScope::Full,
            )
            .await
            .unwrap();
        assert_eq!(empty_msg.status, 400);

        let offline_msg = delegate
            .handle_active_route(
                &make_req("POST", "/v1/message", br#"{"prompt":"hello"}"#.to_vec()),
                PeerScope::Full,
            )
            .await
            .unwrap();
        assert_eq!(offline_msg.status, 503);

        // 5. POST /v1/telegram-route updates policy and preserves immutable 777000 block
        let tg_ok = delegate
            .handle_active_route(
                &make_req(
                    "POST",
                    "/v1/telegram-route",
                    br#"{"enabled":true,"max_messages_per_read":25}"#.to_vec(),
                ),
                PeerScope::Full,
            )
            .await
            .unwrap();
        assert_eq!(tg_ok.status, 200);
        let tg_ok_json: serde_json::Value = serde_json::from_slice(&tg_ok.body).unwrap();
        assert_eq!(tg_ok_json["ok"], true);
        assert_eq!(tg_ok_json["policy"]["policy"]["enabled"], true);
        assert_eq!(tg_ok_json["policy"]["policy"]["max_messages_per_read"], 25);

        let tg_777000 = delegate
            .handle_active_route(
                &make_req(
                    "POST",
                    "/v1/telegram-route",
                    br#"{"remove_blocked_chat":"777000"}"#.to_vec(),
                ),
                PeerScope::Full,
            )
            .await
            .unwrap();
        assert_eq!(tg_777000.status, 400);

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn file_tracing_subscriber_writes_info_warn_error_and_filters_debug() {
        let dir = std::env::temp_dir().join(format!(
            "dictator-host-log-test-{}",
            uuid::Uuid::new_v4()
        ));
        let writer = Arc::new(Mutex::new(HostLogWriter::open_rotated(&dir)));
        let subscriber = FileTracingSubscriber {
            writer: Arc::clone(&writer),
            max_level: tracing::Level::INFO,
            next_span_id: std::sync::atomic::AtomicU64::new(1),
        };
        let dispatch = tracing::Dispatch::new(subscriber);
        tracing::dispatcher::with_default(&dispatch, || {
            tracing::debug!("hidden debug line");
            tracing::info!(phase = "boot", "first info line");
            tracing::warn!(retries = 2u32, "second warn line");
            tracing::error!("third error line");
        });

        let content = std::fs::read_to_string(dir.join("host.log")).expect("host.log written");
        assert!(!content.contains("hidden debug line"));
        assert!(content.contains("[INFO]") && content.contains("first info line") && content.contains("phase=boot"));
        assert!(content.contains("[WARN]") && content.contains("second warn line") && content.contains("retries=2"));
        assert!(content.contains("[ERROR]") && content.contains("third error line"));

        let _ = std::fs::remove_dir_all(&dir);
    }
}

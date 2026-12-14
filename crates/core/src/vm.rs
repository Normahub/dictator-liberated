use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use base64::engine::general_purpose::STANDARD as BASE64_STANDARD;
use base64::Engine as _;
use chrono::{DateTime, Utc};
use dictator_liberated_platform_common::{
    ArchiveAndIsoTooling, DiskAttachment, DiskKind, EphemeralHttpClient, EphemeralHttpRequest,
    FsVolumeInspector, HttpMethod, NetworkAndTelemetry, PowerAssertionHandle,
    ProcessAndPowerManager, SharedDir, VmBootSpec, VmDriver, VmInstance, VmState, VolumeEvent,
    VolumeEventKind, VpnTopology, VsockListener, VsockStream,
};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha512};
use tokio::io::{AsyncReadExt, AsyncSeekExt, AsyncWriteExt};
use tokio::sync::{Mutex, Notify};
use uuid::Uuid;

pub use dictator_liberated_platform_common::vm::detect_disk_format;

use crate::config::{setup_boosted_resources, HarnessConfig, StorageRoots};
use crate::error::{CoreError, CoreResult};
use crate::golden::{GoldenAcquisitionService, GoldenLayerManifest};
use crate::incidents::IncidentTracker;
use crate::journal::ActivityJournal;

use crate::persistence::PersistenceManager;
use crate::plugins::{
    EMBEDDED_INSTALL_DEEP_MEMORY_SH, EMBEDDED_INSTALL_DESKTOP_SH,
    EMBEDDED_INSTALL_DEVELOPER_KIT_SH, EMBEDDED_INSTALL_FILE_SEARCH_SH,
    EMBEDDED_INSTALL_TOOLBOX_SH, EMBEDDED_INSTALL_VOICE_REPLIES_SH,
    EMBEDDED_INSTALL_WEB_BROWSER_SH, EMBEDDED_INSTALL_WHISPER_SH, EMBEDDED_WHISPER_SERVER_PY,
};
use crate::runtime_deps::RuntimeDepsManager;
use crate::sources_manifest::{load_embedded_sources_manifest, EMBEDDED_SOURCES_MANIFEST_JSON};
use crate::storage_migration::StorageMigrationManager;

pub const EMBEDDED_INSTALL_HERMES_SH: &str =
    include_str!("../../../guest/bootstrap/install_hermes.sh");
pub const EMBEDDED_HERMES_YAML_PY: &str =
    include_str!("../../../guest/bootstrap/hermes_yaml.py");
pub const EMBEDDED_HOST_PROXY_VSOCK_PY: &str =
    include_str!("../../../guest/bootstrap/host_proxy_vsock.py");
pub const EMBEDDED_SYNC_HERMES_BOOT_PY: &str =
    include_str!("../../../guest/bootstrap/sync_hermes_boot.py");
pub const EMBEDDED_MCP_STDIO_BRIDGE_PY: &str =
    include_str!("../../../guest/bootstrap/mcp_stdio_bridge.py");
pub const EMBEDDED_TCP_DNS_RELAY_PY: &str =
    include_str!("../../../guest/guardian/tcp_dns_relay.py");
pub const EMBEDDED_GUARDIAN_DAEMON_PY: &str =
    include_str!("../../../guest/guardian/guardian_daemon.py");
pub const EMBEDDED_INTEGRITY_WATCH_PY: &str =
    include_str!("../../../guest/guardian/integrity_watch.py");

pub const DEBIAN_PROVISION_TIMEOUT_SECS: u64 = 60 * 60; // 60m
pub const DEBIAN_WATCHDOG_POLL_SECS: u64 = 30;
pub const DEBIAN_SILENT_ABORT_SECS: u64 = 600;
pub const DEBIAN_APT_BLOCKED_ABORT_SECS: u64 = 180;
pub const READINESS_POLL_INTERVAL_SECS: u64 = 2;
pub const READINESS_TIMEOUT_SECS: u64 = 900;
const WINDOWS_BOOTSTRAP_READINESS_TIMEOUT_SECS: u64 = 30 * 60;
pub const MAX_CONSECUTIVE_BOOT_TIMEOUTS: u32 = 3;
pub const BOOT_BACKOFF_SECS: [u64; 3] = [10, 30, 90];

pub const WATCHDOG_ACTIVE_SECS: u64 = 15;
pub const WATCHDOG_IDLE_SECS: u64 = 60;
pub const WATCHDOG_QUIET_THRESHOLD_SECS: u64 = 600;
pub const WATCHDOG_PROBE_UNRESPONSIVE_FAILS: u32 = 3; // 45s
pub const WATCHDOG_PROBE_RESTART_FAILS: u32 = 8; // 120s

pub const DISK_GUARD_CLEAN_PCT: u8 = 85;
pub const DISK_GUARD_GROW_PCT: u8 = 90;
pub const DISK_GUARD_GROW_STEP_GB: u32 = 8;
pub const DISK_GUARD_AUTO_GROW_CAP_GB: u32 = 128;
pub const DISK_GUARD_MIN_HOST_FREE_FOR_GROW_BYTES: u64 = 44 * 1024 * 1024 * 1024; // 44 GB
pub const MIN_HOST_FREE_FOR_PROVISION_BYTES: u64 = 6 * 1024 * 1024 * 1024; // 6 GiB
pub const MIN_HOST_FREE_FOR_FSCK_BYTES: u64 = 1024 * 1024 * 1024; // 1 GiB
pub const DISK_SPACE_SAFETY_HEADROOM_BYTES: u64 = 2 * 1024 * 1024 * 1024; // 2 GiB
pub const ZOMBIE_IMAGE_MIN_BYTES_LIVE: u64 = 16 * 1024 * 1024; // 16 MiB
pub const BOOTLOADER_FAILURE_GRACE_SECS: u64 = 10;
pub const VSOCK_PROBE_BACKOFF_INITIAL_SECS: u64 = 2;
pub const VSOCK_PROBE_BACKOFF_MAX_SECS: u64 = 15;

pub const BALLOON_CHECK_INTERVAL_SECS: u64 = 60;
pub const BALLOON_MIN_IDLE_SECS: u64 = 600;
pub const BALLOON_MIN_INTERVAL_SECS: u64 = 1800;
pub const BALLOON_HOLD_SECS: u64 = 20;
pub const BALLOON_MIN_GAIN_MB: u64 = 256;
pub const BALLOON_SAFETY_MARGIN_MB: u64 = 512;

pub const INTEGRITY_MAX_OBJECT_BYTES: usize = 512 * 1024; // 512 KB
pub const INTEGRITY_MAX_TOTAL_BYTES: usize = 48 * 1024 * 1024; // 48 MB
pub const INTEGRITY_EXPIRY_SECS: u64 = 3 * 86_400; // 3 days
const OFFLINE_BOOTSTRAP_ERROR: &str =
    "VM internet is disabled. Debian workspace setup requires package and Hermes downloads. Enable VM internet access in Models → Behavior & Quotas before retrying.";

pub const SETUP_PAUSED_ERROR: &str = "Workspace setup paused (progress saved)";

#[must_use]
pub fn is_setup_paused_error(err: &CoreError) -> bool {
    matches!(err, CoreError::Vm(msg) if msg == SETUP_PAUSED_ERROR)
}

pub const PREFLIGHT_HOSTS: [&str; 8] = [
    "https://deb.debian.org",
    "https://security.debian.org",
    "https://github.com",
    "https://raw.githubusercontent.com",
    "https://pypi.org",
    "https://registry.npmjs.org",
    "https://openrouter.ai",
    "https://api.openai.com",
];

/// Seven mutually exclusive VM lifecycle phases (Chapter 5.1).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum VmPhase {
    NotProvisioned,
    Stopped,
    Provisioning,
    InstallingPlugin,
    Starting,
    Ready,
    Failed,
}

/// Nine ordered provisioning steps (Chapter 5.2.5).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum ProvisioningStep {
    Download,
    Unpack,
    Boot,
    Agent,
    Tools,
    Toolbox,
    Memory,
    Warmup,
    Start,
}

impl ProvisioningStep {
    pub const ALL: [Self; 9] = [
        Self::Download,
        Self::Unpack,
        Self::Boot,
        Self::Agent,
        Self::Tools,
        Self::Toolbox,
        Self::Memory,
        Self::Warmup,
        Self::Start,
    ];

    #[must_use]
    pub fn expected_secs(self) -> u64 {
        match self {
            Self::Download => 45,
            Self::Unpack => 20,
            Self::Boot => 25,
            Self::Agent => 90,
            Self::Tools => 60,
            Self::Toolbox => 120,
            Self::Memory => 90,
            Self::Warmup => 30,
            Self::Start => 15,
        }
    }

    #[must_use]
    pub fn is_parallel_group(self) -> bool {
        matches!(
            self,
            Self::Agent | Self::Tools | Self::Toolbox | Self::Memory
        )
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ProvisioningProgress {
    pub step: ProvisioningStep,
    pub fraction: f32, // Clamped <= 0.99 until complete
    pub ema_bytes_per_sec: f64,
    pub golden_mode: bool,
    pub message: String,
}

impl ProvisioningProgress {
    #[must_use]
    pub fn clamped_fraction(raw: f32, complete: bool) -> f32 {
        if complete {
            1.0
        } else {
            raw.clamp(0.0, 0.99)
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum BootMarker {
    #[default]
    Absent,
    Booting {
        attempt: u32,
        kept_working_disk: bool,
    },
    Failed {
        attempt: u32,
        kept_working_disk: bool,
    },
    Ready,
    GatewayBlocked,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PreflightHostResult {
    pub host: String,
    pub ok: bool,
    pub error_kind: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PreflightReport {
    pub vpn_topology: VpnTopology,
    pub results: Vec<PreflightHostResult>,
    pub all_ok: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WatchdogAction {
    Healthy,
    MarkedUnresponsiveStarting,
    TriggerDiskClean,
    AutoGrewDisk { new_disk_gb: u32 },
    RestartForFsck,
    RestartForPanic,
    RestartForUnresponsive,
    StoppedOutOfSpace,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct GuestDiskReport {
    pub usage_pct: u8,
    pub post_clean_usage_pct: Option<u8>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct GuestMemoryStats {
    pub configured_ram_mb: u64,
    pub used_ram_mb: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct IntegrityBaselineEntry {
    pub path: String,
    pub sha256: String,
    pub size_bytes: usize,
    pub is_core_hermes: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct IntegrityBaselineStore {
    pub updated_at_unix: u64,
    pub entries: BTreeMap<String, IntegrityBaselineEntry>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum IntegrityVerdict {
    Clean,
    RevertedNonCore { reverted_paths: Vec<String> },
    GatewayBlocked { tampered_core_paths: Vec<String> },
    OverflowedCap,
}

/// Startup surface & persistence integrity watch (`512 KB`/object, `48 MB` total, 3d expiry).
pub struct StartupSurfaceIntegrityWatch {
    path: PathBuf,
    persistence: Arc<PersistenceManager>,
}

impl StartupSurfaceIntegrityWatch {
    #[must_use]
    pub fn new(path: PathBuf, persistence: Arc<PersistenceManager>) -> Self {
        Self { path, persistence }
    }

    pub async fn record_baseline(
        &self,
        objects: Vec<(String, &[u8], bool)>,
        now_unix: u64,
    ) -> CoreResult<IntegrityVerdict> {
        let mut total = 0_usize;
        let mut entries = BTreeMap::new();
        for (path, bytes, is_core) in objects {
            if bytes.len() > INTEGRITY_MAX_OBJECT_BYTES {
                return Ok(IntegrityVerdict::OverflowedCap);
            }
            total = total.saturating_add(bytes.len());
            if total > INTEGRITY_MAX_TOTAL_BYTES {
                return Ok(IntegrityVerdict::OverflowedCap);
            }
            entries.insert(
                path.clone(),
                IntegrityBaselineEntry {
                    path,
                    sha256: crate::golden::sha256_hex(bytes),
                    size_bytes: bytes.len(),
                    is_core_hermes: is_core,
                },
            );
        }

        let store = IntegrityBaselineStore {
            updated_at_unix: now_unix,
            entries,
        };
        self.persistence
            .save_json_atomic(&self.path, &store)
            .await?;
        Ok(IntegrityVerdict::Clean)
    }

    pub async fn verify_against_baseline(
        &self,
        observed_hashes: &BTreeMap<String, String>,
        now_unix: u64,
    ) -> CoreResult<IntegrityVerdict> {
        let loaded = self
            .persistence
            .load_json_resilient::<Option<IntegrityBaselineStore>>(&self.path, true)
            .await?;
        let Some(store) = loaded.value else {
            return Ok(IntegrityVerdict::Clean);
        };
        if now_unix.saturating_sub(store.updated_at_unix) > INTEGRITY_EXPIRY_SECS {
            return Ok(IntegrityVerdict::Clean);
        }

        let mut tampered_core = Vec::new();
        let mut reverted_non_core = Vec::new();

        for (path, baseline) in &store.entries {
            let matches = observed_hashes
                .get(path)
                .is_some_and(|h| h.eq_ignore_ascii_case(&baseline.sha256));
            if !matches {
                if baseline.is_core_hermes {
                    tampered_core.push(path.clone());
                } else {
                    reverted_non_core.push(path.clone());
                }
            }
        }

        if !tampered_core.is_empty() {
            return Ok(IntegrityVerdict::GatewayBlocked {
                tampered_core_paths: tampered_core,
            });
        }
        if !reverted_non_core.is_empty() {
            return Ok(IntegrityVerdict::RevertedNonCore {
                reverted_paths: reverted_non_core,
            });
        }
        Ok(IntegrityVerdict::Clean)
    }
}

#[derive(Debug, Clone, Default)]
struct RestartCoalesceState {
    reasons: BTreeSet<String>,
    consecutive_idle_polls: u8,
}

#[derive(Debug, Clone)]
pub struct VolumeActionOutcome {
    pub stopped_vm: bool,
    pub should_auto_resume: bool,
}

/// Live VM boot & guest Hermes bootstrap progress update emitted while waiting for readiness.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VmBootProgressEvent {
    pub stage_label: String,
    pub percent: u8,
    pub log_line: Option<String>,
}

/// Strips ANSI CSI/OSC escape sequences and carriage-return progress prefixes for clean UI logs.
#[must_use]
pub fn strip_ansi_escapes(input: &str) -> String {
    let segment = input
        .rsplit('\r')
        .find(|part| !part.trim().is_empty())
        .unwrap_or(input);
    let mut out = String::with_capacity(segment.len());
    let mut chars = segment.chars().peekable();
    while let Some(ch) = chars.next() {
        if ch == '\x1b' {
            match chars.peek().copied() {
                Some('[') => {
                    chars.next();
                    for c in chars.by_ref() {
                        if ('@'..='~').contains(&c) {
                            break;
                        }
                    }
                }
                Some(']') => {
                    chars.next();
                    while let Some(c) = chars.next() {
                        if c == '\x07' {
                            break;
                        }
                        if c == '\x1b' && chars.peek() == Some(&'\\') {
                            chars.next();
                            break;
                        }
                    }
                }
                Some(_) => {
                    chars.next();
                }
                None => {}
            }
            continue;
        }
        if ch == '\t' || !ch.is_control() {
            out.push(ch);
        }
    }
    out.trim_end().to_string()
}

/// Infers a monotonic VM boot milestone `(label, percent)` from a cleaned guest console line.
#[must_use]
pub fn infer_boot_stage_from_line(line: &str, current_pct: u8) -> Option<(&'static str, u8)> {
    let lower = line.to_ascii_lowercase();
    let candidate = if lower.contains("[dictator_liberated_bootstrap_ok]")
        || lower.contains("started dictator-liberated-hermes-gateway.service")
    {
        ("Connecting to Hermes AI gateway…", 94)
    } else if lower.contains("[6/6]")
        || lower.contains("starting dictator-liberated-hermes-agent")
        || lower.contains("enabling and starting hermes")
    {
        ("Starting Hermes AI gateway…", 88)
    } else if lower.contains("[5/6]") || lower.contains("configuring hermes yaml") {
        ("Configuring Hermes AI & host proxy…", 82)
    } else if lower.contains("publishing hermes cli launcher") {
        ("Publishing Hermes CLI & runtime…", 78)
    } else if lower.contains("[4/6]")
        || lower.contains("installing hermes agent headless")
        || lower.contains("syncing hermes python runtime")
        || lower.contains("running nousresearch/hermes-agent")
        || lower.contains("hermes_upstream_install")
        || lower.contains("installing uv")
        || lower.contains("cloning into")
    {
        ("Installing Hermes Agent (headless Python)…", 72)
    } else if lower.contains("[3/6]") || lower.contains("downloading hermes agent installer") {
        ("Downloading Hermes Agent installer…", 62)
    } else if lower.contains("[1/6]")
        || lower.contains("[2/6]")
        || lower.contains("reading package lists")
        || lower.contains("unpacking ")
        || lower.contains("setting up ")
        || lower.contains("get:")
    {
        ("Installing guest packages (git, curl, python3, socat)…", 50)
    } else if lower.contains("cloud-init")
        || lower.contains("network is online")
        || lower.contains("reached target multi-user")
    {
        ("Initializing guest OS & network…", 36)
    } else if lower.contains("linux version")
        || lower.contains("booting linux")
        || lower.contains("systemd[1]")
        || lower.contains("debian gnu/linux")
    {
        ("Booting Debian 13 Linux kernel…", 22)
    } else {
        return None;
    };
    if candidate.1 > current_pct {
        Some(candidate)
    } else {
        None
    }
}

fn is_noisy_console_line(line: &str) -> bool {
    let trimmed = line.trim();
    if trimmed.is_empty() {
        return true;
    }
    let lower = trimmed.to_ascii_lowercase();
    if lower.contains("error: no suitable video mode found")
        || lower.contains("booting in blind mode")
    {
        return true;
    }
    trimmed.starts_with("+---[")
        || trimmed.starts_with("+----[")
        || trimmed.starts_with("|")
        || trimmed.starts_with("-----BEGIN SSH")
        || trimmed.starts_with("-----END SSH")
        || trimmed.starts_with("ecdsa-sha2-")
        || trimmed.starts_with("ssh-ed25519 ")
        || trimmed.starts_with("ssh-rsa ")
}

/// Returns `Some(reason)` if a guest serial console line indicates a fatal bootloader
/// or UEFI firmware failure (e.g., `grub>`, `grub rescue>`, `BdsDxe: failed to load Boot`,
/// `No bootable device`).
#[must_use]
pub fn detect_bootloader_failure_line(line: &str) -> Option<&'static str> {
    let trimmed = line.trim();
    let lower = trimmed.to_ascii_lowercase();
    if lower.starts_with("grub rescue>") || lower.contains("grub rescue>") {
        return Some(
            "guest VM dropped to bootloader prompt (grub rescue>); disk image may be corrupted",
        );
    }
    if trimmed == "grub>"
        || lower.starts_with("grub>")
        || lower.contains("minimal bash-like line editing is supported")
    {
        return Some("guest VM dropped to bootloader prompt (grub>); disk image may be corrupted");
    }
    if lower.contains("bdsdxe: failed to load boot") {
        return Some(
            "guest VM firmware failed to load boot entry (BdsDxe); disk image may be corrupted",
        );
    }
    if lower.contains("no bootable device") {
        return Some("guest VM reported no bootable device; disk image may be corrupted");
    }
    None
}

/// Computes the next exponential backoff duration for VSOCK readiness probes (`2s -> 4s -> 8s -> 15s`).
#[must_use]
pub fn next_vsock_probe_backoff(current: Duration) -> Duration {
    let initial = Duration::from_secs(VSOCK_PROBE_BACKOFF_INITIAL_SECS);
    let max = Duration::from_secs(VSOCK_PROBE_BACKOFF_MAX_SECS);
    if current.is_zero() {
        initial
    } else {
        current.saturating_mul(2).min(max)
    }
}

/// Parses `MemAvailable` in MiB from Linux `/proc/meminfo` text.
#[must_use]
pub fn parse_proc_meminfo_available_mb(meminfo: &str) -> Option<u64> {
    for line in meminfo.lines() {
        if let Some(rest) = line.strip_prefix("MemAvailable:") {
            let kb_str = rest.split_whitespace().next()?;
            let kb = kb_str.parse::<u64>().ok()?;
            return Some(kb / 1024);
        }
    }
    None
}

/// Clamps requested VM RAM (MiB) when host `MemAvailable` is tight (`available_mb < vm_ram_mb + 1024`).
/// Returns `(effective_ram_mb, was_clamped)`.
#[must_use]
pub fn clamp_vm_ram_for_host_available(vm_ram_mb: u64, available_mb: u64) -> (u64, bool) {
    if available_mb < vm_ram_mb.saturating_add(1024) {
        let clamped = 2048_u64.max(available_mb.saturating_sub(1024)).min(vm_ram_mb);
        (clamped, clamped < vm_ram_mb)
    } else {
        (vm_ram_mb, false)
    }
}

/// Complete 7-phase VM lifecycle orchestrator.
pub struct VmLifecycleManager {
    vm_driver: Arc<dyn VmDriver>,
    fs_inspector: Arc<dyn FsVolumeInspector>,
    process_power: Arc<dyn ProcessAndPowerManager>,
    network_telemetry: Arc<dyn NetworkAndTelemetry>,
    http_client: Arc<dyn EphemeralHttpClient>,
    persistence: Arc<PersistenceManager>,
    storage_mgr: Arc<StorageMigrationManager>,
    golden_acq: Arc<GoldenAcquisitionService>,
    incidents: Arc<IncidentTracker>,
    journal: Arc<ActivityJournal>,
    archive_iso: Option<Arc<dyn ArchiveAndIsoTooling>>,
    runtime_deps: Option<Arc<RuntimeDepsManager>>,
    live_debian_downloader: bool,
    readiness_timeout: Duration,
    readiness_poll_interval: Duration,

    lifecycle_lock: Mutex<()>,
    phase: Mutex<VmPhase>,
    instance: Mutex<Option<Box<dyn VmInstance>>>,
    instance_generation: std::sync::atomic::AtomicU64,
    boot_timeout_count: Mutex<u32>,
    consecutive_health_failures: Mutex<u32>,
    last_balloon_reclaim: Mutex<Option<DateTime<Utc>>>,
    pending_restart: Mutex<RestartCoalesceState>,
    external_drive_missing: Mutex<bool>,
    auto_resume_pending: Mutex<bool>,
    integrity_paused: Mutex<bool>,
    setup_paused: Arc<Mutex<bool>>,
    setup_pause_notify: Arc<Notify>,
    latest_progress: Arc<Mutex<Option<ProvisioningProgress>>>,
}

impl VmLifecycleManager {
    #[allow(clippy::too_many_arguments)]
    #[must_use]
    pub fn new(
        vm_driver: Arc<dyn VmDriver>,
        fs_inspector: Arc<dyn FsVolumeInspector>,
        process_power: Arc<dyn ProcessAndPowerManager>,
        network_telemetry: Arc<dyn NetworkAndTelemetry>,
        http_client: Arc<dyn EphemeralHttpClient>,
        persistence: Arc<PersistenceManager>,
        storage_mgr: Arc<StorageMigrationManager>,
        golden_acq: Arc<GoldenAcquisitionService>,
        incidents: Arc<IncidentTracker>,
        journal: Arc<ActivityJournal>,
    ) -> Self {
        Self {
            vm_driver,
            fs_inspector,
            process_power,
            network_telemetry,
            http_client,
            persistence,
            storage_mgr,
            golden_acq,
            incidents,
            journal,
            archive_iso: None,
            runtime_deps: None,
            live_debian_downloader: false,
            readiness_timeout: Duration::from_secs(READINESS_TIMEOUT_SECS),
            readiness_poll_interval: Duration::from_secs(READINESS_POLL_INTERVAL_SECS),
            lifecycle_lock: Mutex::new(()),
            phase: Mutex::new(VmPhase::NotProvisioned),
            instance: Mutex::new(None),
            instance_generation: std::sync::atomic::AtomicU64::new(0),
            boot_timeout_count: Mutex::new(0),
            consecutive_health_failures: Mutex::new(0),
            last_balloon_reclaim: Mutex::new(None),
            pending_restart: Mutex::new(RestartCoalesceState::default()),
            external_drive_missing: Mutex::new(false),
            auto_resume_pending: Mutex::new(false),
            integrity_paused: Mutex::new(false),
            setup_paused: Arc::new(Mutex::new(false)),
            setup_pause_notify: Arc::new(Notify::new()),
            latest_progress: Arc::new(Mutex::new(None)),
        }
    }

    pub async fn set_setup_paused(&self, paused: bool) {
        *self.setup_paused.lock().await = paused;
        self.setup_pause_notify.notify_waiters();
    }

    pub async fn is_setup_paused(&self) -> bool {
        *self.setup_paused.lock().await
    }

    async fn pause_abort_if_requested(&self, roots: &StorageRoots) -> CoreResult<()> {
        if self.is_setup_paused().await {
            let phase_after_pause = if tokio::fs::try_exists(&roots.base_disk_path())
                .await
                .unwrap_or(false)
            {
                VmPhase::Stopped
            } else {
                VmPhase::NotProvisioned
            };
            self.set_phase(phase_after_pause).await;
            return Err(CoreError::Vm(SETUP_PAUSED_ERROR.into()));
        }
        Ok(())
    }

    pub async fn latest_provisioning_progress(&self) -> Option<ProvisioningProgress> {
        self.latest_progress.lock().await.clone()
    }

    fn zombie_image_min_bytes(&self) -> u64 {
        if self.live_debian_downloader {
            ZOMBIE_IMAGE_MIN_BYTES_LIVE
        } else {
            1
        }
    }

    async fn check_free_space_for_vm_disk(
        &self,
        target_path: &Path,
        needed_bytes: u64,
    ) -> CoreResult<()> {
        let probe_path = target_path.parent().unwrap_or(target_path);
        if let Ok(vol) = self.fs_inspector.inspect_volume(probe_path).await {
            let required = needed_bytes.saturating_add(DISK_SPACE_SAFETY_HEADROOM_BYTES);
            if vol.free_bytes > 0 && vol.free_bytes < required {
                let need_gb = required as f64 / (1024.0 * 1024.0 * 1024.0);
                let avail_gb = vol.free_bytes as f64 / (1024.0 * 1024.0 * 1024.0);
                return Err(CoreError::Vm(format!(
                    "Insufficient free disk space on {}: need {need_gb:.1} GiB (including 2.0 GiB safety headroom), available {avail_gb:.1} GiB",
                    probe_path.display()
                )));
            }
        }
        Ok(())
    }

    async fn clone_disk_with_preflight(&self, src: &Path, dst: &Path) -> CoreResult<()> {
        let _disk_lock = acquire_vm_disk_ofd_lock_async(dst).await?;
        let src_len = tokio::fs::metadata(src).await?.len();
        self.check_free_space_for_vm_disk(dst, src_len).await?;
        self.persistence.clone_cow_or_sparse(src, dst).await
    }

    async fn prepare_working_disk_from_base(
        &self,
        roots: &StorageRoots,
        base_path: &Path,
        working_path: &Path,
        disk_gb: u32,
    ) -> CoreResult<()> {
        let _disk_lock = acquire_vm_disk_ofd_lock_async(working_path).await?;
        if detect_disk_format(base_path) == "qcow2" {
            if let Some(qemu_img) = Self::find_qemu_img(roots) {
                return create_qcow2_overlay(&qemu_img, base_path, working_path, disk_gb).await;
            }
        }
        let src_len = tokio::fs::metadata(base_path).await?.len();
        self.check_free_space_for_vm_disk(working_path, src_len)
            .await?;
        if self.live_debian_downloader {
            // Raw-disk fallback: clone into a sibling `.tmp` file and expand BEFORE `rename()`
            // so `working_path` is never visible half-resized.
            let target_bytes = u64::from(disk_gb.max(16)) * 1024 * 1024 * 1024;
            if target_bytes > src_len {
                self.check_free_space_for_vm_disk(
                    working_path,
                    target_bytes.saturating_sub(src_len),
                )
                .await?;
            }
            let tmp_working = working_path.with_extension(format!("img.tmp.{}", std::process::id()));
            let _ = tokio::fs::remove_file(&tmp_working).await;
            if let Err(e) = self
                .persistence
                .clone_cow_or_sparse(base_path, &tmp_working)
                .await
            {
                let _ = tokio::fs::remove_file(&tmp_working).await;
                return Err(e);
            }
            if let Err(e) = ensure_disk_min_size_gb(&tmp_working, disk_gb).await {
                let _ = tokio::fs::remove_file(&tmp_working).await;
                return Err(e);
            }
            if let Err(e) = tokio::fs::rename(&tmp_working, working_path).await {
                let _ = tokio::fs::remove_file(&tmp_working).await;
                return Err(e.into());
            }
            return Ok(());
        }
        self.persistence
            .clone_cow_or_sparse(base_path, working_path)
            .await
    }

    async fn ensure_disk_min_size_gb_checked(
        &self,
        path: &Path,
        disk_gb: u32,
    ) -> CoreResult<bool> {
        let _disk_lock = acquire_vm_disk_ofd_lock_async(path).await?;
        if detect_disk_format(path) == "qcow2" {
            return ensure_disk_min_size_gb(path, disk_gb).await;
        }
        let target_bytes = u64::from(disk_gb.max(16)) * 1024 * 1024 * 1024;
        let cur_len = tokio::fs::metadata(path).await?.len();
        if cur_len >= target_bytes {
            return Ok(false);
        }
        let delta = target_bytes.saturating_sub(cur_len);
        self.check_free_space_for_vm_disk(path, delta).await?;
        ensure_disk_min_size_gb(path, disk_gb).await
    }

    async fn effective_vm_ram_mb(&self, requested_ram_mb: u64) -> u64 {
        #[cfg(target_os = "linux")]
        {
            if let Ok(meminfo) = tokio::fs::read_to_string("/proc/meminfo").await {
                if let Some(available_mb) = parse_proc_meminfo_available_mb(&meminfo) {
                    let (clamped, was_clamped) =
                        clamp_vm_ram_for_host_available(requested_ram_mb, available_mb);
                    if was_clamped {
                        tracing::warn!(
                            requested_mb = requested_ram_mb,
                            available_mb,
                            clamped_mb = clamped,
                            "Host available RAM is tight; clamping VM RAM before launching QEMU"
                        );
                    }
                    return clamped;
                }
            }
        }
        requested_ram_mb
    }

    /// Inspects existing VM & cache artifacts on disk at startup, cleans stale temp/socket files,
    /// repairs interrupted first-boot state locally without re-downloading Debian, and hydrates
    /// `VmPhase` (`Stopped` when valid base disk is present, `NotProvisioned` otherwise).
    pub async fn doctor_workspace(&self, roots: &StorageRoots, target_disk_gb: u32) -> Vec<String> {
        let Ok(_lifecycle_guard) = self.lifecycle_lock.try_lock() else {
            let msg = "[doctor] Skipped workspace doctor: VM provisioning or startup is already in progress".to_string();
            tracing::info!("{msg}");
            return vec![msg];
        };
        if self.is_instance_running().await {
            let msg = "[doctor] Skipped workspace doctor: VM instance is currently running".to_string();
            tracing::info!("{msg}");
            return vec![msg];
        }

        let mut logs = Vec::new();
        let min_valid_bytes: u64 = if self.live_debian_downloader {
            64 * 1024 * 1024
        } else {
            1
        };
        let zombie_threshold_bytes = self.zombie_image_min_bytes();

        // 1. Clean orphaned QCOW2 conversion temp files (`*.conv.part`) and atomic copy temps (`*.tmp.*`),
        // preserving HTTP `.part` downloads for Range resume.
        if let Ok(mut rd) = tokio::fs::read_dir(&roots.cache_dir()).await {
            while let Ok(Some(entry)) = rd.next_entry().await {
                let name = entry.file_name().to_string_lossy().to_string();
                if name.ends_with(".conv.part") || name.contains(".tmp.") {
                    let _ = tokio::fs::remove_file(entry.path()).await;
                    logs.push(format!("[doctor] Removed incomplete temp file {name}"));
                }
            }
        }

        // 1b. Clean leftover atomic copy temp files (`*.tmp.*`) in `vm/`.
        if let Ok(mut rd) = tokio::fs::read_dir(&roots.vm_dir()).await {
            while let Ok(Some(entry)) = rd.next_entry().await {
                let name = entry.file_name().to_string_lossy().to_string();
                if name.contains(".tmp.") || name.ends_with(".tmp") {
                    let _ = tokio::fs::remove_file(entry.path()).await;
                    logs.push(format!("[doctor] Removed leftover VM temp file {name}"));
                }
            }
        }

        // 2. Stop any orphaned QEMU instance via live QMP socket and remove stale sockets.
        #[cfg(unix)]
        if let Ok(mut rd) = tokio::fs::read_dir(&roots.vm_dir()).await {
            while let Ok(Some(entry)) = rd.next_entry().await {
                let name = entry.file_name().to_string_lossy().to_string();
                if name.starts_with("qmp-") && name.ends_with(".sock") {
                    let path = entry.path();
                    match tokio::time::timeout(
                        Duration::from_millis(300),
                        tokio::net::UnixStream::connect(&path),
                    )
                    .await
                    {
                        Ok(Ok(mut stream)) => {
                            let _ = tokio::time::timeout(
                                Duration::from_millis(300),
                                async {
                                    stream
                                        .write_all(
                                            b"{\"execute\":\"qmp_capabilities\"}\r\n{\"execute\":\"quit\"}\r\n",
                                        )
                                        .await?;
                                    stream.flush().await
                                },
                            )
                            .await;
                            tokio::time::sleep(Duration::from_millis(250)).await;
                            let _ = tokio::fs::remove_file(&path).await;
                            logs.push(
                                "[doctor] Stopped orphaned QEMU instance from previous session via QMP"
                                    .into(),
                            );
                        }
                        _ => {
                            let _ = tokio::fs::remove_file(&path).await;
                        }
                    }
                }
            }
        }

        // 2b. On Linux, reap any orphaned qemu-system process still holding working.img open.
        #[cfg(target_os = "linux")]
        {
            let working_needle = roots.working_disk_path().display().to_string();
            let self_pid = std::process::id();
            let victim_pids: Vec<u32> = tokio::task::spawn_blocking(move || {
                let mut found = Vec::new();
                if let Ok(entries) = std::fs::read_dir("/proc") {
                    for entry in entries.flatten() {
                        let fname = entry.file_name();
                        let Some(pid_str) = fname.to_str() else {
                            continue;
                        };
                        let Ok(pid) = pid_str.parse::<u32>() else {
                            continue;
                        };
                        if pid == self_pid || pid <= 1 {
                            continue;
                        }
                        let Ok(raw_cmd) = std::fs::read(entry.path().join("cmdline")) else {
                            continue;
                        };
                        let cmdline = String::from_utf8_lossy(&raw_cmd).replace('\0', " ");
                        if cmdline.contains("qemu-system") && cmdline.contains(&working_needle) {
                            found.push(pid);
                        }
                    }
                }
                found
            })
            .await
            .unwrap_or_default();

            if !victim_pids.is_empty() {
                for &pid in &victim_pids {
                    let _ = tokio::process::Command::new("kill")
                        .args(["-TERM", &pid.to_string()])
                        .status()
                        .await;
                }
                let deadline = Instant::now() + Duration::from_secs(2);
                while Instant::now() < deadline {
                    let any_alive = tokio::task::spawn_blocking({
                        let pids = victim_pids.clone();
                        move || {
                            pids.iter()
                                .any(|pid| Path::new(&format!("/proc/{pid}")).exists())
                        }
                    })
                    .await
                    .unwrap_or(false);
                    if !any_alive {
                        break;
                    }
                    tokio::time::sleep(Duration::from_millis(100)).await;
                }
                for &pid in &victim_pids {
                    let still_alive = tokio::fs::try_exists(format!("/proc/{pid}"))
                        .await
                        .unwrap_or(false);
                    if still_alive {
                        let _ = tokio::process::Command::new("kill")
                            .args(["-KILL", &pid.to_string()])
                            .status()
                            .await;
                    }
                    logs.push(format!(
                        "[doctor] Terminated orphaned QEMU process holding working.img (pid {pid})"
                    ));
                }
                tokio::time::sleep(Duration::from_millis(200)).await;
            }
        }

        // 2c. Clean stale maint.sock left behind by an abruptly terminated QEMU process.
        let maint_sock = roots.vm_dir().join("maint.sock");
        if tokio::fs::try_exists(&maint_sock).await.unwrap_or(false) {
            let _ = tokio::fs::remove_file(&maint_sock).await;
            logs.push("[doctor] Removed stale maint.sock".into());
        }

        let base_path = roots.base_disk_path();
        let working_path = roots.working_disk_path();
        let mut base_size = match tokio::fs::metadata(&base_path).await {
            Ok(meta) => {
                let len = meta.len();
                if len < zombie_threshold_bytes {
                    let _ = tokio::fs::remove_file(&base_path).await;
                    logs.push(format!(
                        "[doctor] Removed corrupted/empty base.img ({len} bytes)"
                    ));
                    0
                } else {
                    len
                }
            }
            Err(_) => 0,
        };
        let mut working_size = match tokio::fs::metadata(&working_path).await {
            Ok(meta) => {
                let len = meta.len();
                if !is_valid_disk_image(&working_path, len, zombie_threshold_bytes) {
                    let _ = tokio::fs::remove_file(&working_path).await;
                    logs.push(format!(
                        "[doctor] Removed corrupted/empty working.img ({len} bytes)"
                    ));
                    0
                } else {
                    len
                }
            }
            Err(_) => 0,
        };
        let _ = (&mut base_size, &mut working_size);

        if base_size >= min_valid_bytes {
            let base_mb = base_size / (1024 * 1024);
            logs.push(format!(
                "[doctor] Verified local base workspace image ({base_mb} MB) — skipping Debian download"
            ));
            let mut working_refreshed = false;
            if !is_valid_disk_image(&working_path, working_size, min_valid_bytes)
                && self
                    .prepare_working_disk_from_base(roots, &base_path, &working_path, target_disk_gb)
                    .await
                    .is_ok()
            {
                working_refreshed = true;
                logs.push(
                    "[doctor] Restored missing/incomplete working.img locally from base.img".into(),
                );
            }

            let marker = self
                .persistence
                .load_json_resilient::<Option<BootMarker>>(&roots.boot_marker_path(), true)
                .await
                .map(|r| r.value)
                .unwrap_or(None);
            let bootstrap_ready_path = roots.vm_dir().join("bootstrap.ready");
            let bootstrap_ready = tokio::fs::try_exists(&bootstrap_ready_path)
                .await
                .unwrap_or(false);
            let console_raw = {
                let cpath = roots.console_log_path();
                tokio::task::spawn_blocking(move || -> String {
                    use std::io::{Read, Seek, SeekFrom};
                    const MAX_BOOT_CHECK_BYTES: u64 = 128 * 1024;
                    let Ok(mut f) = std::fs::File::open(&cpath) else {
                        return String::new();
                    };
                    let Ok(meta) = f.metadata() else {
                        return String::new();
                    };
                    if meta.len() > MAX_BOOT_CHECK_BYTES {
                        let _ = f.seek(SeekFrom::End(-(MAX_BOOT_CHECK_BYTES as i64)));
                    }
                    let mut buf = Vec::new();
                    let _ = f.read_to_end(&mut buf);
                    String::from_utf8_lossy(&buf).into_owned()
                })
                .await
                .unwrap_or_default()
            };
            let console_clean: String = console_raw
                .lines()
                .map(strip_ansi_escapes)
                .collect::<Vec<_>>()
                .join("\n");
            let had_prior_boot_artifacts = tokio::fs::try_exists(roots.console_log_path())
                .await
                .unwrap_or(false)
                || tokio::fs::try_exists(roots.efi_vars_path())
                    .await
                    .unwrap_or(false);
            let target_disk_bytes: u64 = if self.live_debian_downloader {
                u64::from(target_disk_gb.max(16)) * 1024 * 1024 * 1024
            } else {
                1
            };
            let working_is_qcow2 = detect_disk_format(&working_path) == "qcow2";
            let disk_undersized = self.live_debian_downloader
                && !working_is_qcow2
                && working_size > 0
                && working_size < target_disk_bytes.saturating_sub(512 * 1024 * 1024);
            let console_shows_hermes_failed = console_clean.contains("[DICTATOR_LIBERATED_BOOTSTRAP_FAILED]")
                || console_clean.contains("No space left on device")
                || console_clean.contains("pm install failed")
                || console_clean.contains("ConditionPathExists=/opt/dictator-liberated/bin/hermes")
                || console_clean.contains("Failed to start dictator-liberated-hermes-agent")
                || console_clean.contains("Failed to start cloud-final.service");
            let bootstrap_failed_previously = disk_undersized
                || console_shows_hermes_failed
                || (!bootstrap_ready
                    && !matches!(marker, Some(BootMarker::Ready))
                    && (matches!(
                        marker,
                        Some(BootMarker::Booting { .. } | BootMarker::Failed { .. })
                    ) || had_prior_boot_artifacts
                        || !console_clean.trim().is_empty()));

            if bootstrap_failed_previously {
                let _ = tokio::fs::remove_file(&bootstrap_ready_path).await;
                if !working_refreshed {
                    let _ = self
                        .prepare_working_disk_from_base(roots, &base_path, &working_path, target_disk_gb)
                        .await;
                }
                if self.live_debian_downloader {
                    let _ = self
                        .ensure_disk_min_size_gb_checked(&working_path, target_disk_gb)
                        .await;
                }
                let _ = tokio::fs::remove_file(roots.boot_marker_path()).await;
                let _ = tokio::fs::remove_file(roots.console_log_path()).await;
                if let Ok(mid) = self.load_or_create_machine_id(roots).await {
                    let _ = self.ensure_nocloud_seed_iso(roots, mid).await;
                }
                logs.push(format!(
                    "[doctor] Previous first boot did not complete Hermes setup; refreshed working.img from local base.img ({} GB sparse) and rebuilt seed.iso (no re-download needed)",
                    target_disk_gb.max(16)
                ));
            } else {
                if self.live_debian_downloader
                    && self
                        .ensure_disk_min_size_gb_checked(&working_path, target_disk_gb)
                        .await
                        .unwrap_or(false)
                {
                    logs.push(format!(
                        "[doctor] Expanded working.img sparsely to {} GB",
                        target_disk_gb.max(16)
                    ));
                }
                if !tokio::fs::try_exists(&roots.seed_iso_path())
                    .await
                    .unwrap_or(false)
                {
                    if let Ok(mid) = self.load_or_create_machine_id(roots).await {
                        let _ = self.ensure_nocloud_seed_iso(roots, mid).await;
                        logs.push("[doctor] Rebuilt missing cloud-init seed.iso".into());
                    }
                }
            }

            self.set_phase(VmPhase::Stopped).await;
            return logs;
        }

        // Case B: base.img missing, check if verified cached Debian QCOW2 or raw image exists.
        if let Ok(manifest) = load_embedded_sources_manifest() {
            let fallback = &manifest.golden_images.debian_cloud_fallback;
            // Prefer compact QCOW2 cache when `qemu-img` is available (thin overlay working.img, 0 GiB zero-fill).
            if Self::find_qemu_img(roots).is_some() {
                if let Some(qcow_name) = fallback
                    .qcow2_url
                    .trim()
                    .rsplit('/')
                    .next()
                    .filter(|s| !s.is_empty())
                {
                    let cached_qcow = roots.cache_dir().join(qcow_name);
                    let cached_sha = roots.cache_dir().join(format!("{qcow_name}.sha512"));
                    let cached_size = tokio::fs::metadata(&cached_qcow)
                        .await
                        .map(|m| m.len())
                        .unwrap_or(0);
                    if cached_size >= min_valid_bytes
                        && detect_disk_format(&cached_qcow) == "qcow2"
                        && tokio::fs::try_exists(&cached_sha).await.unwrap_or(false)
                    {
                        let mb = cached_size / (1024 * 1024);
                        logs.push(format!(
                            "[doctor] Found cached Debian 13 QCOW2 image ({mb} MB) — restoring thin overlay disks locally without re-downloading"
                        ));
                        if self.persistence.ensure_dir_0700(&roots.vm_dir()).await.is_ok()
                            && self
                                .clone_disk_with_preflight(&cached_qcow, &base_path)
                                .await
                                .is_ok()
                            && self
                                .prepare_working_disk_from_base(
                                    roots,
                                    &base_path,
                                    &working_path,
                                    target_disk_gb,
                                )
                                .await
                                .is_ok()
                        {
                            if let Ok(mid) = self.load_or_create_machine_id(roots).await {
                                let _ = self.ensure_nocloud_seed_iso(roots, mid).await;
                            }
                            self.set_phase(VmPhase::Stopped).await;
                            return logs;
                        }
                    }
                }
            }
            if let Some(raw_name) = fallback
                .image_url
                .rsplit('/')
                .next()
                .filter(|s| !s.is_empty())
            {
                let cached_raw = roots.cache_dir().join(raw_name);
                let cached_sha = roots.cache_dir().join(format!("{raw_name}.sha512"));
                let cached_size = tokio::fs::metadata(&cached_raw)
                    .await
                    .map(|m| m.len())
                    .unwrap_or(0);
                if cached_size >= min_valid_bytes
                    && tokio::fs::try_exists(&cached_sha).await.unwrap_or(false)
                {
                    let mb = cached_size / (1024 * 1024);
                    logs.push(format!(
                        "[doctor] Found cached Debian 13 raw image ({mb} MB) — restoring virtual disks locally without re-downloading"
                    ));
                    if self.persistence.ensure_dir_0700(&roots.vm_dir()).await.is_ok()
                        && self
                            .clone_disk_with_preflight(&cached_raw, &base_path)
                            .await
                            .is_ok()
                        && self
                            .prepare_working_disk_from_base(
                                roots,
                                &base_path,
                                &working_path,
                                target_disk_gb,
                            )
                            .await
                            .is_ok()
                    {
                        if let Ok(mid) = self.load_or_create_machine_id(roots).await {
                            let _ = self.ensure_nocloud_seed_iso(roots, mid).await;
                        }
                        self.set_phase(VmPhase::Stopped).await;
                        return logs;
                    }
                }
            }
        }

        // Case C: partial HTTP download `.part` exists — report resume point.
        if let Ok(mut rd) = tokio::fs::read_dir(&roots.cache_dir()).await {
            while let Ok(Some(entry)) = rd.next_entry().await {
                let name = entry.file_name().to_string_lossy().to_string();
                if name.ends_with(".part") && !name.ends_with(".conv.part") {
                    if let Ok(meta) = entry.metadata().await {
                        if meta.len() > 0 {
                            let mb = meta.len() / (1024 * 1024);
                            logs.push(format!(
                                "[doctor] Found partial workspace download {name} ({mb} MB) — will resume automatically via HTTP Range"
                            ));
                        }
                    }
                }
            }
        }

        logs
    }

    async fn record_progress(
        &self,
        progress: ProvisioningProgress,
        cb: Option<&Arc<dyn Fn(ProvisioningProgress) + Send + Sync>>,
    ) {
        *self.latest_progress.lock().await = Some(progress.clone());
        if let Some(callback) = cb {
            callback(progress);
        }
    }

    #[must_use]
    pub fn with_archive_iso(mut self, archive_iso: Arc<dyn ArchiveAndIsoTooling>) -> Self {
        self.archive_iso = Some(archive_iso);
        self
    }

    #[must_use]
    pub fn with_runtime_deps(mut self, runtime_deps: Arc<RuntimeDepsManager>) -> Self {
        self.runtime_deps = Some(runtime_deps);
        self
    }

    #[must_use]
    pub fn with_live_debian_downloader(mut self, enabled: bool) -> Self {
        self.live_debian_downloader = enabled;
        self
    }

    #[must_use]
    pub fn with_readiness_timeouts(mut self, timeout: Duration, poll_interval: Duration) -> Self {
        self.readiness_timeout = timeout;
        self.readiness_poll_interval = poll_interval;
        self
    }

    pub async fn phase(&self) -> VmPhase {
        *self.phase.lock().await
    }

    pub async fn set_phase(&self, new_phase: VmPhase) {
        *self.phase.lock().await = new_phase;
        if matches!(new_phase, VmPhase::Ready | VmPhase::Provisioning) {
            let _ = self.incidents.auto_resolve_non_lasting().await;
        }
    }

    pub async fn refresh_initial_phase(&self, roots: &StorageRoots) -> VmPhase {
        let base_exists = tokio::fs::try_exists(&roots.base_disk_path())
            .await
            .unwrap_or(false);
        let p = if base_exists {
            VmPhase::Stopped
        } else {
            VmPhase::NotProvisioned
        };
        *self.phase.lock().await = p;
        p
    }

    pub async fn run_network_preflight(&self) -> CoreResult<PreflightReport> {
        let vpn = self.network_telemetry.classify_vpn().await?;
        let mut results = Vec::with_capacity(PREFLIGHT_HOSTS.len());
        let mut all_ok = true;
        for host in PREFLIGHT_HOSTS {
            let mut headers = BTreeMap::new();
            headers.insert("Range".into(), "bytes=0-0".into());
            let req = EphemeralHttpRequest {
                method: HttpMethod::Head,
                url: host.to_string(),
                headers,
                body: Vec::new(),
                timeout_ms: 8_000,
                follow_redirects: false,
                verify_remote_ip_within_ms: Some(3_000),
            };
            match self.http_client.send_request(req).await {
                Ok(resp) if resp.status < 500 => results.push(PreflightHostResult {
                    host: host.to_string(),
                    ok: true,
                    error_kind: None,
                }),
                Ok(resp) => {
                    all_ok = false;
                    results.push(PreflightHostResult {
                        host: host.to_string(),
                        ok: false,
                        error_kind: Some(format!("http_{}", resp.status)),
                    });
                }
                Err(e) => {
                    all_ok = false;
                    results.push(PreflightHostResult {
                        host: host.to_string(),
                        ok: false,
                        error_kind: Some(e.to_string()),
                    });
                }
            }
        }
        Ok(PreflightReport {
            vpn_topology: vpn,
            results,
            all_ok,
        })
    }

    /// Provisioning flow: tries golden fast-path if `golden_manifest` provided,
    /// seamlessly falling back to 9-step Debian 13 `x86_64` setup on failure.
    pub async fn provision(
        &self,
        roots: &StorageRoots,
        config: &mut HarnessConfig,
        golden_manifest: Option<&GoldenLayerManifest>,
        force: bool,
    ) -> CoreResult<Vec<ProvisioningProgress>> {
        self.provision_with_progress(roots, config, golden_manifest, force, None)
            .await
    }

    pub async fn provision_with_progress(
        &self,
        roots: &StorageRoots,
        config: &mut HarnessConfig,
        golden_manifest: Option<&GoldenLayerManifest>,
        force: bool,
        on_progress: Option<Arc<dyn Fn(ProvisioningProgress) + Send + Sync>>,
    ) -> CoreResult<Vec<ProvisioningProgress>> {
        let _lifecycle_guard = self.lifecycle_lock.lock().await;
        self.pause_abort_if_requested(roots).await?;
        if *self.external_drive_missing.lock().await {
            return Err(CoreError::Vm(
                "external VM storage volume is missing; refusing local provisioning".into(),
            ));
        }
        let min_valid_base: u64 = if self.live_debian_downloader {
            64 * 1024 * 1024
        } else {
            1
        };
        let existing_base_size = tokio::fs::metadata(&roots.base_disk_path())
            .await
            .map(|m| m.len())
            .unwrap_or(0);
        if existing_base_size >= min_valid_base && !force {
            let working_size = tokio::fs::metadata(&roots.working_disk_path())
                .await
                .map(|m| m.len())
                .unwrap_or(0);
            if !is_valid_disk_image(&roots.working_disk_path(), working_size, min_valid_base) {
                self.prepare_working_disk_from_base(
                    roots,
                    &roots.base_disk_path(),
                    &roots.working_disk_path(),
                    config.vm_disk_gb,
                )
                .await?;
            }
            if self.live_debian_downloader {
                if let Some(runtime_deps) = &self.runtime_deps {
                    runtime_deps.ensure_vm_runtime(roots).await?;
                }
                let _ = self
                    .ensure_disk_min_size_gb_checked(&roots.working_disk_path(), config.vm_disk_gb)
                    .await?;
            }
            if !tokio::fs::try_exists(&roots.seed_iso_path())
                .await
                .unwrap_or(false)
            {
                let machine_id = self.load_or_create_machine_id(roots).await?;
                self.ensure_nocloud_seed_iso(roots, machine_id).await?;
            }
            self.record_progress(
                ProvisioningProgress {
                    step: ProvisioningStep::Start,
                    fraction: 1.0,
                    ema_bytes_per_sec: 0.0,
                    golden_mode: false,
                    message: "Reusing verified local workspace disk (skipped download)".into(),
                },
                on_progress.as_ref(),
            )
            .await;
            self.pause_abort_if_requested(roots).await?;
            self.set_phase(VmPhase::Stopped).await;
            return Ok(Vec::new());
        }

        if self.live_debian_downloader && !config.vm_internet && golden_manifest.is_none() {
            self.set_phase(VmPhase::Failed).await;
            return Err(CoreError::Vm(OFFLINE_BOOTSTRAP_ERROR.into()));
        }

        struct ProvisionCleanupGuard {
            process_power: Arc<dyn ProcessAndPowerManager>,
            latest_progress: Arc<Mutex<Option<ProvisioningProgress>>>,
            sleep_guard: Option<PowerAssertionHandle>,
        }

        impl ProvisionCleanupGuard {
            async fn cleanup_async(&mut self) {
                *self.latest_progress.lock().await = None;
                if let Some(handle) = self.sleep_guard.take() {
                    let _ = self.process_power.release_assertion(handle).await;
                }
            }
        }

        impl Drop for ProvisionCleanupGuard {
            fn drop(&mut self) {
                if let Some(handle) = self.sleep_guard.take() {
                    let power = Arc::clone(&self.process_power);
                    let progress = Arc::clone(&self.latest_progress);
                    if let Ok(rt) = tokio::runtime::Handle::try_current() {
                        rt.spawn(async move {
                            *progress.lock().await = None;
                            let _ = power.release_assertion(handle).await;
                        });
                    }
                }
            }
        }

        let sleep_guard = self
            .process_power
            .acquire_idle_sleep_inhibit("vm-provisioning")
            .await?;
        let mut cleanup_guard = ProvisionCleanupGuard {
            process_power: Arc::clone(&self.process_power),
            latest_progress: Arc::clone(&self.latest_progress),
            sleep_guard: Some(sleep_guard),
        };

        let result = self
            .run_provision_with_progress_inner(roots, config, golden_manifest, on_progress.as_ref())
            .await;
        cleanup_guard.cleanup_async().await;
        result
    }

    async fn run_provision_with_progress_inner(
        &self,
        roots: &StorageRoots,
        config: &mut HarnessConfig,
        golden_manifest: Option<&GoldenLayerManifest>,
        on_progress: Option<&Arc<dyn Fn(ProvisioningProgress) + Send + Sync>>,
    ) -> CoreResult<Vec<ProvisioningProgress>> {
        self.set_phase(VmPhase::Provisioning).await;
        self.persistence.ensure_dir_0700(&roots.vm_dir()).await?;
        self.persistence.ensure_dir_0700(&roots.cache_dir()).await?;

        // Pre-install host disk space check (>= 6 GiB free on vm_storage_root; skip if mock returns 0).
        if let Ok(vol) = self.fs_inspector.inspect_volume(&roots.vm_storage_root).await {
            if vol.free_bytes > 0 && vol.free_bytes < MIN_HOST_FREE_FOR_PROVISION_BYTES {
                let need_gb =
                    MIN_HOST_FREE_FOR_PROVISION_BYTES as f64 / (1024.0 * 1024.0 * 1024.0);
                let avail_gb = vol.free_bytes as f64 / (1024.0 * 1024.0 * 1024.0);
                return Err(CoreError::Vm(format!(
                    "Insufficient free disk space: need {need_gb:.1} GB, available {avail_gb:.1} GB"
                )));
            }
        }

        if self.live_debian_downloader {
            if let Some(runtime_deps) = &self.runtime_deps {
                self.record_progress(
                    ProvisioningProgress {
                        step: ProvisioningStep::Download,
                        fraction: 0.01,
                        ema_bytes_per_sec: 0.0,
                        golden_mode: false,
                        message: "Ensuring host VM runtime (QEMU + OVMF)…".into(),
                    },
                    on_progress,
                )
                .await;
                let resolved = runtime_deps.ensure_vm_runtime(roots).await?;
                let _ = self
                    .journal
                    .append(
                        "vm.provision",
                        &format!(
                            "Resolved VM runtime {} (accel={}, private={})",
                            resolved.qemu_system.display(),
                            resolved.accel_mode,
                            resolved.from_private_runtime
                        ),
                    )
                    .await;
            }
        }

        let telemetry = self
            .network_telemetry
            .collect_host_telemetry(Some(&roots.vm_storage_root))
            .await?;
        let (boost_cpus, boost_ram) = setup_boosted_resources(
            config.vm_cpus,
            config.vm_ram_mb,
            telemetry.logical_cpus,
            telemetry.physical_ram_bytes,
            0,
        );

        let mut progress_log = Vec::new();
        let mut used_golden = false;

        if let Some(manifest) = golden_manifest {
            let host_ips = self.network_telemetry.list_host_interface_ips().await?;
            match self
                .golden_acq
                .acquire_layer(roots, manifest, &host_ips)
                .await
            {
                Ok(acquired) => {
                    progress_log.push(ProvisioningProgress {
                        step: ProvisioningStep::Download,
                        fraction: ProvisioningProgress::clamped_fraction(0.20, false),
                        ema_bytes_per_sec: 10_000_000.0,
                        golden_mode: true,
                        message: format!(
                            "Acquired golden base via {:?} (tier2_skipped_v1={})",
                            acquired.tier_used, acquired.tier2_skipped_v1
                        ),
                    });
                    // Offline personalization boot (NAT disabled)
                    let machine_id = self.load_or_create_machine_id(roots).await?;
                    self.ensure_nocloud_seed_iso(roots, machine_id).await?;
                    if is_zstd_file(&acquired.archive_path).await {
                        if let Some(tooling) = &self.archive_iso {
                            tooling
                                .decompress_zstd_sparse(
                                    &acquired.archive_path,
                                    &roots.working_disk_path(),
                                    27,
                                    manifest.raw_size_bytes,
                                )
                                .await?;
                        }
                    }
                    if !tokio::fs::try_exists(&roots.working_disk_path())
                        .await
                        .unwrap_or(false)
                    {
                        self.persistence
                            .write_bytes_atomic(&roots.working_disk_path(), b"SEN-GOLDEN-WORKING")
                            .await?;
                    }
                    let effective_boost_ram = self.effective_vm_ram_mb(boost_ram).await;
                    let mut spec = self.build_boot_spec(
                        roots,
                        boost_cpus,
                        effective_boost_ram,
                        false,
                        false,
                        machine_id,
                        Vec::new(),
                    );
                    spec.disks = vec![DiskAttachment {
                        kind: DiskKind::Working,
                        path: roots.working_disk_path(),
                        read_only: false,
                    }];
                    Self::rotate_vm_logs_before_launch(roots).await;
                    let vm = self.vm_driver.create_vm(spec).await?;
                    if let Err(shutdown_err) = vm.graceful_shutdown(Duration::from_secs(120)).await {
                        let _ = self
                            .journal
                            .append(
                                "vm.provision",
                                &format!(
                                    "Golden personalization graceful_shutdown failed ({shutdown_err}); forcing kill"
                                ),
                            )
                            .await;
                        if let Err(kill_err) = vm.force_kill().await {
                            return Err(CoreError::Vm(format!(
                                "failed to stop golden personalization VM before disk clone: {shutdown_err}; force_kill: {kill_err}"
                            )));
                        }
                        if vm.state().await == VmState::Running {
                            return Err(CoreError::Vm(
                                "golden personalization VM remained running after force_kill".into(),
                            ));
                        }
                    }
                    self.clone_disk_with_preflight(
                        &roots.working_disk_path(),
                        &roots.base_disk_path(),
                    )
                    .await?;
                    config.golden_base_fingerprint = Some(acquired.content_fingerprint);
                    config.image_version = 2;
                    used_golden = true;
                }
                Err(err) => {
                    let _ = self
                        .journal
                        .append(
                            "vm.provision",
                            &format!("Golden fast-path failed ({err}); falling back to Debian 13"),
                        )
                        .await;
                }
            }
        }

        if !used_golden {
            if self.live_debian_downloader && !config.vm_internet {
                self.set_phase(VmPhase::Failed).await;
                return Err(CoreError::Vm(OFFLINE_BOOTSTRAP_ERROR.into()));
            }
            // 9-step Debian 13 x86_64 provisioning fallback
            let preflight_prog = ProvisioningProgress {
                step: ProvisioningStep::Download,
                fraction: 0.02,
                ema_bytes_per_sec: 0.0,
                golden_mode: false,
                message: "Checking network mirrors…".into(),
            };
            self.record_progress(preflight_prog, on_progress)
                .await;
            self.pause_abort_if_requested(roots).await?;

            let _preflight = self.run_network_preflight().await?;
            self.pause_abort_if_requested(roots).await?;
            let _ = self
                .storage_mgr
                .rotate_working_to_prereset(roots, None)
                .await?;

            for (idx, step) in ProvisioningStep::ALL.iter().enumerate() {
                let raw_frac = ((idx + 1) as f32) / (ProvisioningStep::ALL.len() as f32);
                let complete = idx + 1 == ProvisioningStep::ALL.len();
                progress_log.push(ProvisioningProgress {
                    step: *step,
                    fraction: ProvisioningProgress::clamped_fraction(raw_frac, complete),
                    ema_bytes_per_sec: 5_000_000.0,
                    golden_mode: false,
                    message: format!("Debian 13 x86_64 step {step:?}"),
                });
            }

            let machine_id = self.load_or_create_machine_id(roots).await?;
            self.ensure_nocloud_seed_iso(roots, machine_id).await?;
            if self.live_debian_downloader {
                let cached_raw = match self
                    .download_and_verify_debian13_image(roots, on_progress)
                    .await
                {
                    Ok(p) => p,
                    Err(err) if is_setup_paused_error(&err) => {
                        let _ = self.pause_abort_if_requested(roots).await;
                        return Err(err);
                    }
                    Err(err) => {
                        return Err(err);
                    }
                };
                self.pause_abort_if_requested(roots).await?;
                self.record_progress(
                    ProvisioningProgress {
                        step: ProvisioningStep::Unpack,
                        fraction: 0.84,
                        ema_bytes_per_sec: 0.0,
                        golden_mode: false,
                        message: "Creating base workspace snapshot…".into(),
                    },
                    on_progress,
                )
                .await;
                // Clone compact cached image (~328 MiB QCOW2 or 3 GiB raw) to base.img, then create
                // a thin QCOW2 overlay working.img (~196 KiB in <100ms, 0 GiB zero-fill) when QCOW2+qemu-img
                // are available, or expand raw working.img atomically before rename.
                self.clone_disk_with_preflight(&cached_raw, &roots.base_disk_path())
                    .await?;
                self.pause_abort_if_requested(roots).await?;
                self.record_progress(
                    ProvisioningProgress {
                        step: ProvisioningStep::Unpack,
                        fraction: 0.94,
                        ema_bytes_per_sec: 0.0,
                        golden_mode: false,
                        message: "Preparing virtual disk…".into(),
                    },
                    on_progress,
                )
                .await;
                self.prepare_working_disk_from_base(
                    roots,
                    &roots.base_disk_path(),
                    &roots.working_disk_path(),
                    config.vm_disk_gb,
                )
                .await?;
                let _ = self
                    .ensure_disk_min_size_gb_checked(&roots.working_disk_path(), config.vm_disk_gb)
                    .await?;
                self.pause_abort_if_requested(roots).await?;
            } else {
                self.persistence
                    .write_bytes_atomic(&roots.working_disk_path(), b"SEN-DEBIAN13-WORKING")
                    .await?;
                self.record_progress(
                    ProvisioningProgress {
                        step: ProvisioningStep::Unpack,
                        fraction: 0.94,
                        ema_bytes_per_sec: 0.0,
                        golden_mode: false,
                        message: "Creating base workspace snapshot…".into(),
                    },
                    on_progress,
                )
                .await;
                self.clone_disk_with_preflight(&roots.working_disk_path(), &roots.base_disk_path())
                    .await?;
            }
            config.golden_base_fingerprint = None;
            config.image_version = 2;
        }

        self.pause_abort_if_requested(roots).await?;

        // Merge only provisioning-owned fields into any existing config.json on disk so concurrent
        // OOBE / model / Telegram updates are never overwritten by a stale pre-provisioning clone.
        if tokio::fs::try_exists(&roots.config_path())
            .await
            .unwrap_or(false)
        {
            let mut merged = self
                .persistence
                .load_json_resilient::<HarnessConfig>(&roots.config_path(), true)
                .await
                .map(|r| r.value)
                .unwrap_or_else(|_| config.clone());
            merged.golden_base_fingerprint = config.golden_base_fingerprint.clone();
            merged.image_version = config.image_version;
            self.persistence
                .save_json_atomic(&roots.config_path(), &merged)
                .await?;
        } else {
            self.persistence
                .save_json_atomic(&roots.config_path(), config)
                .await?;
        }
        self.record_progress(
            ProvisioningProgress {
                step: ProvisioningStep::Start,
                fraction: 1.0,
                ema_bytes_per_sec: 0.0,
                golden_mode: used_golden,
                message: "Workspace image ready".into(),
            },
            on_progress,
        )
        .await;
        self.set_phase(VmPhase::Stopped).await;
        Ok(progress_log)
    }

    /// Starts the VM with boot crash-loop recovery (`Booting { attempt >= 2 }` rotates working disk).
    pub async fn start_vm(
        &self,
        roots: &StorageRoots,
        config: &mut HarnessConfig,
        fresh: bool,
    ) -> CoreResult<()> {
        self.start_vm_with_progress(roots, config, fresh, None)
            .await
    }

    /// Starts the VM while streaming live serial console lines and boot stage progress updates.
    pub async fn start_vm_with_progress(
        &self,
        roots: &StorageRoots,
        config: &mut HarnessConfig,
        fresh: bool,
        on_boot_progress: Option<Arc<dyn Fn(VmBootProgressEvent) + Send + Sync>>,
    ) -> CoreResult<()> {
        let _lifecycle_guard = self.lifecycle_lock.lock().await;
        self.pause_abort_if_requested(roots).await?;
        if !fresh
            && !config.gateway_blocked
            && self.is_instance_running().await
            && *self.phase.lock().await == VmPhase::Ready
        {
            return Ok(());
        }
        if *self.external_drive_missing.lock().await {
            self.set_phase(VmPhase::Failed).await;
            return Err(CoreError::Vm(
                "cannot start VM while external storage volume is missing".into(),
            ));
        }

        let base_disk_size = tokio::fs::metadata(&roots.base_disk_path())
            .await
            .map(|m| m.len())
            .unwrap_or(0);
        if base_disk_size < self.zombie_image_min_bytes() {
            self.set_phase(VmPhase::NotProvisioned).await;
            return Err(CoreError::Vm("base VM snapshot not provisioned".into()));
        }

        if self.live_debian_downloader {
            if let Some(runtime_deps) = &self.runtime_deps {
                runtime_deps.ensure_vm_runtime(roots).await?;
            }
        }

        // Check interrupted agent update marker
        if tokio::fs::try_exists(&roots.update_in_progress_marker_path())
            .await
            .unwrap_or(false)
            && tokio::fs::try_exists(&roots.preupdate_disk_path())
                .await
                .unwrap_or(false)
        {
            self.clone_disk_with_preflight(
                &roots.preupdate_disk_path(),
                &roots.working_disk_path(),
            )
            .await?;
            let _ = tokio::fs::remove_file(&roots.update_in_progress_marker_path()).await;
            let _ = self
                .incidents
                .record(
                    "Interrupted agent update restored",
                    "Detected interrupted update marker at startup and restored pre-update disk",
                    false,
                )
                .await;
        }

        let _ = self
            .storage_mgr
            .prune_expired_copies(roots, SystemTime::now())
            .await;

        let working = roots.working_disk_path();
        let mut prev_marker = self
            .persistence
            .load_json_resilient::<BootMarker>(&roots.boot_marker_path(), true)
            .await?
            .value;

        let max_boot_attempts: u32 = if self.live_debian_downloader { 2 } else { 1 };
        let mut fresh_this_attempt = fresh;

        for boot_round in 0..max_boot_attempts {
            if self.live_debian_downloader
                && !config.vm_internet
                && config.golden_base_fingerprint.is_none()
            {
                let will_rotate = matches!(
                    prev_marker,
                    BootMarker::Booting { attempt: 2.., kept_working_disk: true }
                    | BootMarker::Failed { attempt: 2.., kept_working_disk: true }
                );
                let bootstrap_ready = matches!(prev_marker, BootMarker::Ready | BootMarker::GatewayBlocked)
                    || tokio::fs::try_exists(roots.vm_dir().join("bootstrap.ready")).await?;
                let working_is_valid = tokio::fs::metadata(&working).await.is_ok_and(|meta| {
                    is_valid_disk_image(&working, meta.len(), self.zombie_image_min_bytes())
                });
                if fresh_this_attempt || will_rotate || !bootstrap_ready || !working_is_valid {
                    self.set_phase(VmPhase::Failed).await;
                    return Err(CoreError::Vm(OFFLINE_BOOTSTRAP_ERROR.into()));
                }
            }

            let mut next_marker = BootMarker::Booting {
                attempt: 1,
                kept_working_disk: true,
            };

            if fresh_this_attempt {
                let _ = self
                    .storage_mgr
                    .rotate_working_to_prereset(roots, None)
                    .await;
                let _ = tokio::fs::remove_file(&roots.session_map_path()).await;
                self.prepare_working_disk_from_base(
                    roots,
                    &roots.base_disk_path(),
                    &working,
                    config.vm_disk_gb,
                )
                .await?;
                next_marker = BootMarker::Booting {
                    attempt: 1,
                    kept_working_disk: false,
                };
            } else {
                let working_len = tokio::fs::metadata(&working)
                    .await
                    .map(|m| m.len())
                    .unwrap_or(0);
                let working_valid =
                    is_valid_disk_image(&working, working_len, self.zombie_image_min_bytes());
                match &prev_marker {
                    BootMarker::Absent => {
                        if !working_valid {
                            self.prepare_working_disk_from_base(
                                roots,
                                &roots.base_disk_path(),
                                &working,
                                config.vm_disk_gb,
                            )
                            .await?;
                            next_marker = BootMarker::Booting {
                                attempt: 1,
                                kept_working_disk: false,
                            };
                        }
                    }
                    BootMarker::Ready | BootMarker::GatewayBlocked => {
                        if !working_valid {
                            self.prepare_working_disk_from_base(
                                roots,
                                &roots.base_disk_path(),
                                &working,
                                config.vm_disk_gb,
                            )
                            .await?;
                        }
                        next_marker = BootMarker::Booting {
                            attempt: 1,
                            kept_working_disk: true,
                        };
                    }
                    BootMarker::Booting {
                        attempt,
                        kept_working_disk,
                    }
                    | BootMarker::Failed {
                        attempt,
                        kept_working_disk,
                    } => {
                        if *attempt >= 2 && *kept_working_disk {
                            // Boot crash-loop recovery: rotate working disk into 7d pre-reset copy, wipe session map, clone from base
                            let _ = self
                                .storage_mgr
                                .rotate_working_to_prereset(roots, None)
                                .await?;
                            let _ = tokio::fs::remove_file(&working).await;
                            let _ = tokio::fs::remove_file(&roots.session_map_path()).await;
                            self.prepare_working_disk_from_base(
                                roots,
                                &roots.base_disk_path(),
                                &working,
                                config.vm_disk_gb,
                            )
                            .await?;
                            let _ = self
                                .incidents
                                .record(
                                    "Boot crash-loop recovery",
                                    "Rotated failing working disk to pre-reset copy and cloned fresh from base",
                                    false,
                                )
                                .await;
                            next_marker = BootMarker::Booting {
                                attempt: 1,
                                kept_working_disk: false,
                            };
                        } else {
                            if !working_valid {
                                self.prepare_working_disk_from_base(
                                    roots,
                                    &roots.base_disk_path(),
                                    &working,
                                    config.vm_disk_gb,
                                )
                                .await?;
                            }
                            next_marker = BootMarker::Booting {
                                attempt: attempt.saturating_add(1),
                                kept_working_disk: *kept_working_disk,
                            };
                        }
                    }
                }
            }

            tracing::info!(
                prev_marker = ?prev_marker,
                next_marker = ?next_marker,
                boot_round = boot_round + 1,
                "Transitioning boot.marker before QEMU launch"
            );
            self.set_phase(VmPhase::Starting).await;
            self.persistence
                .save_json_atomic(&roots.boot_marker_path(), &next_marker)
                .await?;

            // Clean up any lingering VM instance before launching a replacement.
            if let Some(prev_vm) = self.instance.lock().await.take() {
                if prev_vm
                    .graceful_shutdown(Duration::from_secs(5))
                    .await
                    .is_err()
                {
                    let _ = prev_vm.force_kill().await;
                }
            }

            if fresh_this_attempt {
                let _ = tokio::fs::remove_file(roots.vm_dir().join("bootstrap.ready")).await;
            }
            let machine_id = self.load_or_create_machine_id(roots).await?;
            if fresh_this_attempt
                || !matches!(prev_marker, BootMarker::Ready)
                || !tokio::fs::try_exists(&roots.seed_iso_path())
                    .await
                    .unwrap_or(false)
            {
                self.ensure_nocloud_seed_iso(roots, machine_id).await?;
            }
            if self.live_debian_downloader {
                let _ = self
                    .ensure_disk_min_size_gb_checked(&roots.working_disk_path(), config.vm_disk_gb)
                    .await?;
            }
            let shared_dirs: Vec<SharedDir> = config
                .vm_shared_dirs
                .iter()
                .filter(|f| f.host_path.is_dir())
                .map(|f| SharedDir {
                    tag: format!("sen_sh_{}", f.name),
                    host_path: f.host_path.clone(),
                    read_only: f.read_only,
                })
                .collect();
            let effective_ram_mb = self.effective_vm_ram_mb(config.vm_ram_mb).await;
            let spec = self.build_boot_spec(
                roots,
                config.vm_cpus,
                effective_ram_mb,
                config.vm_internet,
                false,
                machine_id,
                shared_dirs,
            );

            Self::rotate_vm_logs_before_launch(roots).await;
            tracing::info!(
                machine_id = %machine_id,
                cpus = config.vm_cpus,
                ram_mb = effective_ram_mb,
                marker = ?next_marker,
                "Launching QEMU VM via VmDriver::create_vm"
            );
            match self.vm_driver.create_vm(spec).await {
                Ok(vm) => {
                    // Store instance immediately so host VSOCK listeners (e.g. :8080 proxy) can bind
                    // while the guest is booting and fetching bootstrap/config payloads.
                    self.instance_generation
                        .fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                    *self.instance.lock().await = Some(vm);
                    if config.gateway_blocked {
                        tracing::warn!(
                            "boot.marker transition -> GatewayBlocked (core binary integrity mismatch)"
                        );
                        self.persistence
                            .save_json_atomic(
                                &roots.boot_marker_path(),
                                &BootMarker::GatewayBlocked,
                            )
                            .await?;
                        self.set_phase(VmPhase::Failed).await;
                        return Err(CoreError::Security(
                            "agent gateway blocked due to core binary integrity mismatch; VM kept alive for reinstall".into(),
                        ));
                    }
                    // A first boot under Windows software emulation can spend over 15 minutes
                    // installing the guest dependencies before the gateway can answer.
                    let readiness_timeout = if cfg!(target_os = "windows")
                        && self.live_debian_downloader
                        && self.readiness_timeout == Duration::from_secs(READINESS_TIMEOUT_SECS)
                        && !tokio::fs::try_exists(roots.vm_dir().join("bootstrap.ready"))
                            .await
                            .unwrap_or(false)
                    {
                        Duration::from_secs(WINDOWS_BOOTSTRAP_READINESS_TIMEOUT_SECS)
                    } else {
                        self.readiness_timeout
                    };
                    if let Err(err) = self
                        .wait_for_guest_readiness(
                            roots,
                            readiness_timeout,
                            self.readiness_poll_interval,
                            on_boot_progress.as_ref(),
                        )
                        .await
                    {
                        tracing::error!(
                            error = %err,
                            marker = ?next_marker,
                            "Guest readiness / bootstrap failed; terminating QEMU instance"
                        );
                        let shutdown_status = if let Some(failed_vm) = self.instance.lock().await.take() {
                            match failed_vm.force_kill().await {
                                Ok(()) => "VM process stopped".to_owned(),
                                Err(error) => {
                                    tracing::warn!(%error, "Failed to stop VM after startup failure");
                                    format!("VM process stop failed: {error}")
                                }
                            }
                        } else {
                            "VM process already absent".to_owned()
                        };
                        let _ = tokio::fs::remove_file(roots.vm_dir().join("maint.sock")).await;
                        if is_setup_paused_error(&err) {
                            tracing::info!("VM startup paused by user; restoring previous boot.marker");
                            let _ = self
                                .persistence
                                .save_json_atomic(&roots.boot_marker_path(), &prev_marker)
                                .await;
                            self.set_phase(VmPhase::Stopped).await;
                            return Err(err);
                        }
                        let _ = self
                            .journal
                            .append(
                                "vm.boot",
                                &format!(
                                    "VM boot attempt {} failed: {err}. {shutdown_status}",
                                    boot_round + 1,
                                ),
                            )
                            .await;
                        // Transition boot.marker from `Booting` to `Failed` while preserving `attempt`
                        // and `kept_working_disk` so crash-loop recovery progresses on subsequent boots
                        // without leaving a stale `Booting` marker on disk.
                        let failed_marker = match next_marker {
                            BootMarker::Booting {
                                attempt,
                                kept_working_disk,
                            }
                            | BootMarker::Failed {
                                attempt,
                                kept_working_disk,
                            } => BootMarker::Failed {
                                attempt,
                                kept_working_disk,
                            },
                            _ => BootMarker::Failed {
                                attempt: 1,
                                kept_working_disk: true,
                            },
                        };
                        tracing::warn!(
                            from = ?next_marker,
                            to = ?failed_marker,
                            "boot.marker transition Booting -> Failed"
                        );
                        let _ = self
                            .persistence
                            .save_json_atomic(&roots.boot_marker_path(), &failed_marker)
                            .await;
                        let _ = self.record_boot_timeout().await;

                        // Bounded automatic attempt=2 recovery when attempt=1 failed (and not user-cancelled).
                        if boot_round + 1 < max_boot_attempts
                            && matches!(failed_marker, BootMarker::Failed { attempt: 1, .. })
                            && !self.is_setup_paused().await
                        {
                            tracing::warn!(
                                error = %err,
                                "VM boot attempt=1 failed; starting bounded automatic recovery attempt=2"
                            );
                            prev_marker = failed_marker;
                            fresh_this_attempt = false;
                            continue;
                        }
                        return Err(err);
                    }
                    *self.boot_timeout_count.lock().await = 0;
                    *self.consecutive_health_failures.lock().await = 0;
                    tracing::info!(
                        from = ?next_marker,
                        "boot.marker transition -> Ready"
                    );
                    self.persistence
                        .save_json_atomic(&roots.boot_marker_path(), &BootMarker::Ready)
                        .await?;
                    let _ = self
                        .persistence
                        .write_bytes_atomic(&roots.vm_dir().join("bootstrap.ready"), b"ready\n")
                        .await;
                    self.set_phase(VmPhase::Ready).await;
                    return Ok(());
                }
                Err(e) => {
                    tracing::error!(
                        error = %e,
                        marker = ?next_marker,
                        "QEMU launch failed synchronously"
                    );
                    let _ = tokio::fs::remove_file(roots.vm_dir().join("maint.sock")).await;
                    // Restore previous marker if hypervisor start failed synchronously
                    let _ = self
                        .persistence
                        .save_json_atomic(&roots.boot_marker_path(), &prev_marker)
                        .await;
                    self.set_phase(VmPhase::Failed).await;
                    return Err(e.into());
                }
            }
        }
        Err(CoreError::Vm("VM boot attempts exhausted".into()))
    }

    async fn rotate_vm_logs_before_launch(roots: &StorageRoots) {
        let console_log = roots.console_log_path();
        if tokio::fs::metadata(&console_log)
            .await
            .is_ok_and(|m| m.len() > 0)
        {
            let prev = roots.prev_console_log_path();
            let _ = tokio::fs::remove_file(&prev).await;
            let _ = tokio::fs::rename(&console_log, &prev).await;
        }
        let stderr_log = roots.vm_dir().join("qemu-stderr.log");
        if tokio::fs::metadata(&stderr_log)
            .await
            .is_ok_and(|m| m.len() > 0)
        {
            let prev = roots.vm_dir().join("qemu-stderr.prev.log");
            let _ = tokio::fs::remove_file(&prev).await;
            let _ = tokio::fs::rename(&stderr_log, &prev).await;
        }
    }

    async fn stop_vm_unlocked(&self, roots: &StorageRoots, timeout: Duration) -> CoreResult<()> {
        let vm_opt = self.instance.lock().await.take();
        if let Some(vm) = vm_opt {
            let effective_timeout = timeout.min(Duration::from_secs(12));
            let shutdown_res = tokio::time::timeout(Duration::from_secs(12), async {
                if vm.graceful_shutdown(effective_timeout).await.is_err() {
                    let _ = tokio::time::timeout(Duration::from_secs(5), vm.force_kill()).await;
                }
            })
            .await;
            if shutdown_res.is_err() {
                let _ = tokio::time::timeout(Duration::from_secs(2), vm.force_kill()).await;
            }
        }
        let _ = tokio::fs::remove_file(roots.vm_dir().join("maint.sock")).await;
        let _ = tokio::fs::remove_file(&roots.boot_marker_path()).await;
        if *self.phase.lock().await != VmPhase::NotProvisioned {
            self.set_phase(VmPhase::Stopped).await;
        }
        Ok(())
    }

    pub async fn stop_vm(&self, roots: &StorageRoots, timeout: Duration) -> CoreResult<()> {
        // Stop/kill any active VM instance first so an in-flight `wait_for_guest_readiness`
        // (holding `lifecycle_lock`) wakes up immediately instead of deadlocking.
        let vm_opt = self.instance.lock().await.take();
        if let Some(vm) = vm_opt {
            let effective_timeout = timeout.min(Duration::from_secs(12));
            let shutdown_res = tokio::time::timeout(Duration::from_secs(12), async {
                if vm.graceful_shutdown(effective_timeout).await.is_err() {
                    let _ = tokio::time::timeout(Duration::from_secs(5), vm.force_kill()).await;
                }
            })
            .await;
            if shutdown_res.is_err() {
                let _ = tokio::time::timeout(Duration::from_secs(2), vm.force_kill()).await;
            }
        }
        let _lifecycle_guard =
            tokio::time::timeout(Duration::from_secs(2), self.lifecycle_lock.lock())
                .await
                .ok();
        let _ = tokio::fs::remove_file(roots.vm_dir().join("maint.sock")).await;
        let _ = tokio::fs::remove_file(&roots.boot_marker_path()).await;
        if *self.phase.lock().await != VmPhase::NotProvisioned {
            self.set_phase(VmPhase::Stopped).await;
        }
        Ok(())
    }

    pub async fn reset_vm_disk(&self, roots: &StorageRoots) -> CoreResult<()> {
        let _lifecycle_guard = self.lifecycle_lock.lock().await;
        let phase = *self.phase.lock().await;
        if matches!(
            phase,
            VmPhase::Ready
                | VmPhase::Starting
                | VmPhase::Provisioning
                | VmPhase::InstallingPlugin
        ) {
            return Err(CoreError::Vm(
                "stop VM before resetting working disk".into(),
            ));
        }
        let _ = self
            .storage_mgr
            .rotate_working_to_prereset(roots, None)
            .await?;
        let _ = tokio::fs::remove_file(&roots.working_disk_path()).await;
        let _ = tokio::fs::remove_file(&roots.session_map_path()).await;
        let _ = tokio::fs::remove_file(&roots.boot_marker_path()).await;
        let _ = tokio::fs::remove_file(roots.vm_dir().join("maint.sock")).await;
        let _ = tokio::fs::remove_file(roots.vm_dir().join("bootstrap.ready")).await;
        Ok(())
    }

    pub async fn remove_vm(&self, roots: &StorageRoots) -> CoreResult<()> {
        let _lifecycle_guard = self.lifecycle_lock.lock().await;
        if *self.external_drive_missing.lock().await {
            return Err(CoreError::Vm(
                "cannot remove VM while external drive is disconnected".into(),
            ));
        }
        self.stop_vm_unlocked(roots, Duration::from_secs(10)).await?;
        let _ = tokio::fs::remove_dir_all(&roots.vm_dir()).await;
        let _ = tokio::fs::remove_dir_all(&roots.cache_dir()).await;
        let _ = tokio::fs::remove_file(&roots.session_map_path()).await;
        self.set_phase(VmPhase::NotProvisioned).await;
        Ok(())
    }

    /// Records a boot readiness timeout (tracks up to 3 consecutive boot timeouts, transitioning
    /// the phase cleanly to `VmPhase::Failed` because the failed VM instance has been killed).
    pub async fn record_boot_timeout(&self) -> VmPhase {
        let mut cnt = self.boot_timeout_count.lock().await;
        *cnt = cnt.saturating_add(1);
        if *cnt > MAX_CONSECUTIVE_BOOT_TIMEOUTS {
            *cnt = 0;
        }
        self.set_phase(VmPhase::Failed).await;
        VmPhase::Failed
    }

    #[must_use]
    pub fn unexpected_stop_backoff_secs(attempt: usize) -> u64 {
        BOOT_BACKOFF_SECS[attempt.min(BOOT_BACKOFF_SECS.len() - 1)]
    }

    #[must_use]
    pub fn watchdog_interval_secs(quiet_secs: u64, failures: u32, pending_requests: usize) -> u64 {
        if quiet_secs >= WATCHDOG_QUIET_THRESHOLD_SECS && failures == 0 && pending_requests == 0 {
            WATCHDOG_IDLE_SECS
        } else {
            WATCHDOG_ACTIVE_SECS
        }
    }

    /// Evaluates one runtime watchdog tick: console EXT4/panic detection, health probe failure
    /// escalation (3 -> Starting, 8 -> restart), and disk-guard (>= 85% clean, >= 90% auto-grow +8 GB up to 128 GB if >= 44 GB host free).
    pub async fn evaluate_watchdog_tick(
        &self,
        roots: &StorageRoots,
        config: &mut HarnessConfig,
        console_tail: &str,
        health_ok: bool,
        disk_report: Option<GuestDiskReport>,
    ) -> CoreResult<WatchdogAction> {
        let caps = self
            .fs_inspector
            .inspect_volume(&roots.vm_storage_root)
            .await?;

        // 1. Console error monitoring (EXT4 RO / kernel panic)
        let lower = console_tail.to_ascii_lowercase();
        if lower.contains("remounting filesystem read-only")
            || lower.contains("ext4-fs error")
            || lower.contains("journal commit i/o error")
        {
            if caps.free_bytes < MIN_HOST_FREE_FOR_FSCK_BYTES {
                self.incidents
                    .record(
                        "Host out of disk space",
                        "Guest filesystem remounted read-only with < 1 GiB host free space; VM stopped",
                        true,
                    )
                    .await?;
                self.stop_vm(roots, Duration::from_secs(5)).await?;
                self.set_phase(VmPhase::Failed).await;
                return Ok(WatchdogAction::StoppedOutOfSpace);
            }
            self.incidents
                .record(
                    "Guest filesystem error",
                    "Detected EXT4 read-only remount or journal error; restarting VM for fsck",
                    false,
                )
                .await?;
            return Ok(WatchdogAction::RestartForFsck);
        }

        if lower.contains("kernel panic") {
            self.incidents
                .record(
                    "Guest kernel panic",
                    "Detected kernel panic on serial console; restarting VM",
                    false,
                )
                .await?;
            return Ok(WatchdogAction::RestartForPanic);
        }

        // 2. Health probe tracking
        if !health_ok {
            let mut fails = self.consecutive_health_failures.lock().await;
            *fails = fails.saturating_add(1);
            if *fails >= WATCHDOG_PROBE_RESTART_FAILS {
                *fails = 0;
                self.incidents
                    .record(
                        "Guest agent unresponsive",
                        "Health probe failed 8 consecutive checks (120s); restarting VM",
                        false,
                    )
                    .await?;
                return Ok(WatchdogAction::RestartForUnresponsive);
            }
            if *fails >= WATCHDOG_PROBE_UNRESPONSIVE_FAILS {
                self.set_phase(VmPhase::Starting).await;
                return Ok(WatchdogAction::MarkedUnresponsiveStarting);
            }
        } else {
            let mut fails = self.consecutive_health_failures.lock().await;
            if *fails > 0 {
                *fails = 0;
                self.set_phase(VmPhase::Ready).await;
            }
        }

        // 3. Guest disk-guard thresholds
        if let Some(report) = disk_report {
            if let Some(post_clean) = report.post_clean_usage_pct {
                if post_clean >= DISK_GUARD_GROW_PCT {
                    self.incidents
                        .record(
                            "Guest disk critically full",
                            &format!("Guest disk remained at {post_clean}% after cleanup"),
                            true,
                        )
                        .await?;
                    if config.vm_disk_gb < DISK_GUARD_AUTO_GROW_CAP_GB
                        && caps.free_bytes >= DISK_GUARD_MIN_HOST_FREE_FOR_GROW_BYTES
                    {
                        let new_gb = (config.vm_disk_gb + DISK_GUARD_GROW_STEP_GB)
                            .min(DISK_GUARD_AUTO_GROW_CAP_GB);
                        config.vm_disk_gb = new_gb;
                        self.persistence
                            .save_json_atomic(&roots.config_path(), config)
                            .await?;
                        return Ok(WatchdogAction::AutoGrewDisk {
                            new_disk_gb: new_gb,
                        });
                    }
                }
            } else if report.usage_pct >= DISK_GUARD_CLEAN_PCT {
                return Ok(WatchdogAction::TriggerDiskClean);
            }
        }

        Ok(WatchdogAction::Healthy)
    }

    /// Idle memory ballooning (`> 600s` idle, `>= 1800s` interval, `20s` hold).
    pub async fn run_idle_balloon_if_eligible(
        &self,
        stats: GuestMemoryStats,
        idle_secs: u64,
        active_chats: usize,
        active_tasks: usize,
        hold_duration: Duration,
        now: DateTime<Utc>,
    ) -> CoreResult<Option<u64>> {
        if *self.phase.lock().await != VmPhase::Ready
            || active_chats > 0
            || active_tasks > 0
            || !self.pending_restart.lock().await.reasons.is_empty()
            || idle_secs <= BALLOON_MIN_IDLE_SECS
        {
            return Ok(None);
        }

        {
            let last = self.last_balloon_reclaim.lock().await;
            if let Some(prev) = *last {
                if (now - prev).num_seconds() < BALLOON_MIN_INTERVAL_SECS as i64 {
                    return Ok(None);
                }
            }
        }

        let floor = 1024_u64.max(stats.configured_ram_mb / 4);
        let reclaimable = stats
            .configured_ram_mb
            .saturating_sub(stats.used_ram_mb.saturating_add(BALLOON_SAFETY_MARGIN_MB));
        let target = floor.max(stats.configured_ram_mb.saturating_sub(reclaimable));
        if stats.configured_ram_mb.saturating_sub(target) < BALLOON_MIN_GAIN_MB {
            return Ok(None);
        }

        {
            let guard = self.instance.lock().await;
            let Some(vm) = guard.as_ref() else {
                return Ok(None);
            };
            vm.set_balloon_mb(target).await?;
        }

        if !hold_duration.is_zero() {
            tokio::time::sleep(hold_duration).await;
        }

        {
            let guard = self.instance.lock().await;
            if let Some(vm) = guard.as_ref() {
                vm.set_balloon_mb(stats.configured_ram_mb).await?;
            }
        }

        *self.last_balloon_reclaim.lock().await = Some(now);
        Ok(Some(target))
    }

    /// Queues a deferred idle restart reason (coalescing multiple changes).
    pub async fn queue_idle_restart(&self, reason: &str) {
        let mut state = self.pending_restart.lock().await;
        state.reasons.insert(reason.to_string());
        state.consecutive_idle_polls = 0;
    }

    /// Polls deferred idle restart coalescing: returns `Some(reasons)` ONLY after 2 consecutive
    /// idle polls with `active_chats == 0 && active_tasks == 0`, clearing the pending marker.
    pub async fn poll_idle_restart_coalesce(
        &self,
        active_chats: usize,
        active_tasks: usize,
    ) -> Option<Vec<String>> {
        let mut state = self.pending_restart.lock().await;
        if state.reasons.is_empty() {
            return None;
        }
        if active_chats > 0 || active_tasks > 0 {
            state.consecutive_idle_polls = 0;
            return None;
        }
        state.consecutive_idle_polls = state.consecutive_idle_polls.saturating_add(1);
        if state.consecutive_idle_polls >= 2 {
            let reasons: Vec<String> = state.reasons.iter().cloned().collect();
            state.reasons.clear();
            state.consecutive_idle_polls = 0;
            Some(reasons)
        } else {
            None
        }
    }

    /// Handles external storage volume unmount/remount events (Section 5.6.2).
    pub async fn handle_volume_event(
        &self,
        roots: &StorageRoots,
        config: &HarnessConfig,
        event: &VolumeEvent,
    ) -> CoreResult<VolumeActionOutcome> {
        let Some(ext_root) = &config.external_storage_path else {
            return Ok(VolumeActionOutcome {
                stopped_vm: false,
                should_auto_resume: false,
            });
        };
        if !ext_root.starts_with(&event.mount_point) {
            return Ok(VolumeActionOutcome {
                stopped_vm: false,
                should_auto_resume: false,
            });
        }

        match event.kind {
            VolumeEventKind::PreUnmount | VolumeEventKind::Unmounted => {
                let was_running = self.instance.lock().await.is_some();
                if was_running {
                    *self.auto_resume_pending.lock().await = true;
                    let _ = self.stop_vm(roots, Duration::from_secs(10)).await;
                }
                *self.external_drive_missing.lock().await = true;
                self.set_phase(VmPhase::Failed).await;
                let _ = self
                    .incidents
                    .record(
                        "External VM drive disconnected",
                        &format!(
                            "External storage {} unmounted; VM halted to prevent duplicate local disk",
                            event.mount_point.display()
                        ),
                        true,
                    )
                    .await;
                Ok(VolumeActionOutcome {
                    stopped_vm: was_running,
                    should_auto_resume: false,
                })
            }
            VolumeEventKind::Mounted => {
                *self.external_drive_missing.lock().await = false;
                if *self.phase.lock().await == VmPhase::Failed {
                    self.set_phase(VmPhase::Stopped).await;
                }
                let mut resume_flag = self.auto_resume_pending.lock().await;
                let should_resume = *resume_flag || config.provider_configured;
                *resume_flag = false;
                Ok(VolumeActionOutcome {
                    stopped_vm: false,
                    should_auto_resume: should_resume,
                })
            }
        }
    }

    /// Evaluates guest integrity watch against baseline; blocks gateway if core binaries tampered.
    pub async fn evaluate_startup_integrity(
        &self,
        roots: &StorageRoots,
        config: &mut HarnessConfig,
        observed_hashes: &BTreeMap<String, String>,
    ) -> CoreResult<IntegrityVerdict> {
        if *self.integrity_paused.lock().await {
            return Ok(IntegrityVerdict::Clean);
        }
        let watch = StartupSurfaceIntegrityWatch::new(
            roots.integrity_baseline_path(),
            self.persistence.clone(),
        );
        let now_unix = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_secs();
        let verdict = watch
            .verify_against_baseline(observed_hashes, now_unix)
            .await?;
        match &verdict {
            IntegrityVerdict::GatewayBlocked {
                tampered_core_paths,
            } => {
                config.gateway_blocked = true;
                self.persistence
                    .save_json_atomic(&roots.config_path(), config)
                    .await?;
                self.persistence
                    .save_json_atomic(&roots.boot_marker_path(), &BootMarker::GatewayBlocked)
                    .await?;
                self.set_phase(VmPhase::Failed).await;
                let _ = self
                    .incidents
                    .record(
                        "Agent gateway blocked (integrity)",
                        &format!(
                            "Core agent binaries tampered ({}); VM kept alive for clean reinstall",
                            tampered_core_paths.join(", ")
                        ),
                        true,
                    )
                    .await;
            }
            IntegrityVerdict::RevertedNonCore { reverted_paths } => {
                let _ = self
                    .journal
                    .append(
                        "security.integrity",
                        &format!(
                            "Reverted unauthorized startup surface mutations: {}",
                            reverted_paths.join(", ")
                        ),
                    )
                    .await;
            }
            IntegrityVerdict::Clean | IntegrityVerdict::OverflowedCap => {}
        }
        Ok(verdict)
    }

    pub async fn set_integrity_paused(&self, paused: bool) {
        *self.integrity_paused.lock().await = paused;
    }

    pub async fn is_instance_running(&self) -> bool {
        if let Some(vm) = self.instance.lock().await.as_ref() {
            return vm.state().await == VmState::Running;
        }
        false
    }

    pub async fn active_instance_id(&self) -> Option<(Uuid, u64)> {
        let gen = self
            .instance_generation
            .load(std::sync::atomic::Ordering::SeqCst);
        self.instance
            .lock()
            .await
            .as_ref()
            .map(|vm| (vm.id(), gen))
    }

    pub async fn connect_vsock(&self, port: u32) -> CoreResult<Box<dyn VsockStream>> {
        let guard = self.instance.lock().await;
        let vm = guard
            .as_ref()
            .ok_or_else(|| CoreError::Vm("VM is not running".into()))?;
        Ok(vm.connect_vsock(port).await?)
    }

    pub async fn listen_vsock(&self, port: u32) -> CoreResult<Box<dyn VsockListener>> {
        let guard = self.instance.lock().await;
        let vm = guard
            .as_ref()
            .ok_or_else(|| CoreError::Vm("VM is not running".into()))?;
        Ok(vm.listen_vsock(port).await?)
    }

    fn find_qemu_img(roots: &StorageRoots) -> Option<PathBuf> {
        let priv_qemu = roots.runtimes_dir().join("qemu");
        for rel in ["qemu-img.exe", "qemu-img", "bin/qemu-img", "bin/qemu-img.exe"] {
            let candidate = priv_qemu.join(rel);
            if candidate.is_file() {
                return Some(candidate);
            }
        }
        #[cfg(target_os = "windows")]
        {
            for sys in [
                r"C:\Program Files\qemu\qemu-img.exe",
                r"C:\Program Files (x86)\qemu\qemu-img.exe",
            ] {
                let p = PathBuf::from(sys);
                if p.is_file() {
                    return Some(p);
                }
            }
        }
        let path_var = std::env::var_os("PATH")?;
        for dir in std::env::split_paths(&path_var) {
            let candidate = dir.join("qemu-img");
            if candidate.is_file() {
                return Some(candidate);
            }
            #[cfg(target_os = "windows")]
            {
                let exe = dir.join("qemu-img.exe");
                if exe.is_file() {
                    return Some(exe);
                }
            }
        }
        None
    }

    async fn download_and_verify_debian13_image(
        &self,
        roots: &StorageRoots,
        on_progress: Option<&Arc<dyn Fn(ProvisioningProgress) + Send + Sync>>,
    ) -> CoreResult<PathBuf> {
        let manifest = load_embedded_sources_manifest()?;
        let source = &manifest.golden_images.debian_cloud_fallback;
        let raw_filename = source
            .image_url
            .rsplit('/')
            .next()
            .filter(|s| !s.is_empty())
            .ok_or_else(|| {
                CoreError::InvalidInput("debian_cloud_fallback.image_url missing filename".into())
            })?;

        self.persistence.ensure_dir_0700(&roots.cache_dir()).await?;
        let target_path = roots.cache_dir().join(raw_filename);
        let sha_path = roots.cache_dir().join(format!("{raw_filename}.sha512"));

        let client = reqwest::Client::builder()
            .user_agent(concat!("dictator-liberated/", env!("CARGO_PKG_VERSION")))
            .connect_timeout(Duration::from_secs(30))
            .build()
            .map_err(|err| CoreError::Vm(format!("failed to build HTTP client: {err}")))?;

        let sums_body = match client.get(&source.checksums_url).send().await {
            Ok(sums_resp) if sums_resp.status().is_success() => sums_resp.text().await.map_err(|err| {
                CoreError::Vm(format!("failed to read Debian SHA512SUMS body: {err}"))
            })?,
            Ok(sums_resp) => {
                if let Ok(local_sums) = tokio::fs::read_to_string(&sha_path).await {
                    if let Ok(local_sha) = parse_sha512sums_entry(&local_sums, raw_filename) {
                        if tokio::fs::try_exists(&target_path).await.unwrap_or(false)
                            && verify_file_sha512(&target_path, &local_sha).await?
                        {
                            return Ok(target_path);
                        }
                    }
                }
                return Err(CoreError::Vm(format!(
                    "Debian SHA512SUMS HTTP {}",
                    sums_resp.status()
                )));
            }
            Err(err) => {
                if let Ok(local_sums) = tokio::fs::read_to_string(&sha_path).await {
                    if let Ok(local_sha) = parse_sha512sums_entry(&local_sums, raw_filename) {
                        if tokio::fs::try_exists(&target_path).await.unwrap_or(false)
                            && verify_file_sha512(&target_path, &local_sha).await?
                        {
                            return Ok(target_path);
                        }
                    }
                }
                return Err(CoreError::Vm(format!(
                    "failed to fetch Debian SHA512SUMS ({}): {err}",
                    source.checksums_url
                )));
            }
        };
        let expected_raw_sha512 = parse_sha512sums_entry(&sums_body, raw_filename)?;

        if tokio::fs::try_exists(&target_path).await.unwrap_or(false)
            && verify_file_sha512(&target_path, &expected_raw_sha512).await?
        {
            self.record_progress(
                ProvisioningProgress {
                    step: ProvisioningStep::Download,
                    fraction: 0.74,
                    ema_bytes_per_sec: 0.0,
                    golden_mode: false,
                    message: "Reusing verified cached Debian 13 image".into(),
                },
                on_progress,
            )
            .await;
            let _ = self
                .journal
                .append(
                    "vm.provision",
                    &format!("Reusing SHA-512 verified cached image {raw_filename}"),
                )
                .await;
            return Ok(target_path);
        }

        // Prefer compact QCOW2 (~328 MB vs 3.2 GB raw) when `qemu-img` is installed and QCOW2 is in SHA512SUMS.
        // Keep QCOW2 directly (no 3 GiB raw conversion!) so `base.img` stays compact and `working.img` is a thin overlay.
        let qemu_img_path = Self::find_qemu_img(roots);
        let qcow2_choice = qemu_img_path.as_ref().and_then(|_| {
            let qcow_url = source.qcow2_url.trim();
            if qcow_url.is_empty() {
                return None;
            }
            let qcow_name = qcow_url.rsplit('/').next().filter(|s| !s.is_empty())?;
            let qcow_sha = parse_sha512sums_entry(&sums_body, qcow_name).ok()?;
            Some((qcow_url.to_string(), qcow_name.to_string(), qcow_sha))
        });

        if let Some((_, ref qname, ref qsha)) = qcow2_choice {
            let qcow_target = roots.cache_dir().join(qname);
            let qcow_sha_path = roots.cache_dir().join(format!("{qname}.sha512"));
            if tokio::fs::try_exists(&qcow_target).await.unwrap_or(false)
                && tokio::fs::try_exists(&qcow_sha_path).await.unwrap_or(false)
                && verify_file_sha512(&qcow_target, qsha).await?
            {
                self.record_progress(
                    ProvisioningProgress {
                        step: ProvisioningStep::Download,
                        fraction: 0.74,
                        ema_bytes_per_sec: 0.0,
                        golden_mode: false,
                        message: "Reusing verified cached Debian 13 QCOW2 image".into(),
                    },
                    on_progress,
                )
                .await;
                let _ = self
                    .journal
                    .append(
                        "vm.provision",
                        &format!("Reusing SHA-512 verified cached QCOW2 image {qname}"),
                    )
                    .await;
                return Ok(qcow_target);
            }
        }

        let (download_url, download_filename, expected_download_sha512, keep_as_qcow2) =
            if let Some((qurl, qname, qsha)) = qcow2_choice {
                (qurl, qname, qsha, true)
            } else {
                (
                    source.image_url.clone(),
                    raw_filename.to_string(),
                    expected_raw_sha512.clone(),
                    false,
                )
            };

        let part_path = roots.cache_dir().join(format!("{download_filename}.part"));
        let existing_len = tokio::fs::metadata(&part_path)
            .await
            .map(|m| m.len())
            .unwrap_or(0);

        let already_complete = existing_len > 0
            && verify_file_sha512(&part_path, &expected_download_sha512)
                .await
                .unwrap_or(false);

        if already_complete {
            self.record_progress(
                ProvisioningProgress {
                    step: ProvisioningStep::Download,
                    fraction: 0.74,
                    ema_bytes_per_sec: 0.0,
                    golden_mode: false,
                    message: "Resumed completed download (SHA-512 verified)".into(),
                },
                on_progress,
            )
            .await;
        } else {
            self.record_progress(
                ProvisioningProgress {
                    step: ProvisioningStep::Download,
                    fraction: 0.04,
                    ema_bytes_per_sec: 0.0,
                    golden_mode: false,
                    message: if existing_len > 0 {
                        format!(
                            "Resuming Debian 13 download from {} MB…",
                            existing_len / (1024 * 1024)
                        )
                    } else {
                        "Connecting to Debian mirror…".into()
                    },
                },
                on_progress,
            )
            .await;

            let mut req = client.get(&download_url);
            if existing_len > 0 {
                req = req.header(reqwest::header::RANGE, format!("bytes={existing_len}-"));
            }
            let mut resp = req.send().await.map_err(|err| {
                CoreError::Vm(format!(
                    "failed to download Debian image ({download_url}): {err}"
                ))
            })?;

            // If server rejected our Range offset (e.g. upstream updated), restart cleanly from byte 0.
            let mut resumed_offset: u64 = 0;
            if resp.status() == reqwest::StatusCode::RANGE_NOT_SATISFIABLE {
                let _ = tokio::fs::remove_file(&part_path).await;
                resp = client.get(&download_url).send().await.map_err(|err| {
                    CoreError::Vm(format!(
                        "failed to restart Debian image download ({download_url}): {err}"
                    ))
                })?;
            } else if resp.status() == reqwest::StatusCode::PARTIAL_CONTENT && existing_len > 0 {
                resumed_offset = existing_len;
            }

            if !resp.status().is_success() {
                return Err(CoreError::Vm(format!(
                    "Debian image HTTP {}",
                    resp.status()
                )));
            }

            let total_bytes = if resumed_offset > 0 {
                resp.headers()
                    .get(reqwest::header::CONTENT_RANGE)
                    .and_then(|v| v.to_str().ok())
                    .and_then(|s| s.rsplit('/').next())
                    .and_then(|n| n.parse::<u64>().ok())
                    .unwrap_or_else(|| resumed_offset.saturating_add(resp.content_length().unwrap_or(0)))
            } else {
                resp.content_length().unwrap_or(0)
            };
            let mut downloaded_bytes: u64 = resumed_offset;
            let mut session_bytes: u64 = 0;
            let started_at = Instant::now();
            let mut last_emit = Instant::now() - Duration::from_millis(300);

            let mut file = if resumed_offset > 0 {
                tokio::fs::OpenOptions::new()
                    .append(true)
                    .open(&part_path)
                    .await?
            } else {
                tokio::fs::File::create(&part_path).await?
            };
            loop {
                let pause_notified = self.setup_pause_notify.notified();
                tokio::pin!(pause_notified);
                pause_notified.as_mut().enable();
                if self.is_setup_paused().await {
                    file.flush().await?;
                    file.sync_all().await?;
                    drop(file);
                    let dl_frac = if total_bytes > 0 {
                        ((downloaded_bytes as f64) / (total_bytes as f64)).clamp(0.0, 1.0) as f32
                    } else {
                        0.18
                    };
                    self.record_progress(
                        ProvisioningProgress {
                            step: ProvisioningStep::Download,
                            fraction: 0.04 + dl_frac * 0.68,
                            ema_bytes_per_sec: 0.0,
                            golden_mode: false,
                            message: SETUP_PAUSED_ERROR.into(),
                        },
                        on_progress,
                    )
                    .await;
                    return Err(CoreError::Vm(SETUP_PAUSED_ERROR.into()));
                }

                let next_chunk = tokio::select! {
                    biased;
                    _ = &mut pause_notified => {
                        None
                    }
                    res = resp.chunk() => {
                        Some(res.map_err(|err| CoreError::Vm(format!("error streaming Debian image chunk: {err}")))?)
                    }
                };
                let Some(chunk_opt) = next_chunk else {
                    continue;
                };
                let Some(chunk) = chunk_opt else {
                    break;
                };

                file.write_all(&chunk).await?;
                let chunk_len = chunk.len() as u64;
                downloaded_bytes = downloaded_bytes.saturating_add(chunk_len);
                session_bytes = session_bytes.saturating_add(chunk_len);

                if last_emit.elapsed() >= Duration::from_millis(250) {
                    let elapsed = started_at.elapsed().as_secs_f64().max(0.05);
                    let speed = (session_bytes as f64) / elapsed;
                    let dl_mb = (downloaded_bytes as f64) / (1024.0 * 1024.0);
                    let (fraction, message) = if total_bytes > 0 {
                        let dl_frac = ((downloaded_bytes as f64) / (total_bytes as f64)).clamp(0.0, 1.0)
                            as f32;
                        let total_mb = (total_bytes as f64) / (1024.0 * 1024.0);
                        let pct = (dl_frac * 100.0).round() as u32;
                        (
                            0.04 + dl_frac * 0.68,
                            format!("Downloading Debian 13 ({dl_mb:.0} / {total_mb:.0} MB · {pct}%)"),
                        )
                    } else {
                        (0.18, format!("Downloading Debian 13 ({dl_mb:.0} MB)"))
                    };
                    self.record_progress(
                        ProvisioningProgress {
                            step: ProvisioningStep::Download,
                            fraction,
                            ema_bytes_per_sec: speed,
                            golden_mode: false,
                            message,
                        },
                        on_progress,
                    )
                    .await;
                    last_emit = Instant::now();
                }
            }
            file.flush().await?;
            file.sync_all().await?;
            drop(file);

            self.record_progress(
                ProvisioningProgress {
                    step: ProvisioningStep::Download,
                    fraction: 0.74,
                    ema_bytes_per_sec: 0.0,
                    golden_mode: false,
                    message: "Verifying image checksum…".into(),
                },
                on_progress,
            )
            .await;

            if !verify_file_sha512(&part_path, &expected_download_sha512).await? {
                let _ = tokio::fs::remove_file(&part_path).await;
                return Err(CoreError::Security(format!(
                    "SHA-512 mismatch for {download_filename}: expected {expected_download_sha512}"
                )));
            }
        }

        let (final_target_path, final_sha_path, final_sha_line) = if keep_as_qcow2 {
            // Keep compact QCOW2 directly in cache (avoiding 3 GiB raw write amplification).
            let qcow_target = roots.cache_dir().join(&download_filename);
            let qcow_sha_path = roots.cache_dir().join(format!("{download_filename}.sha512"));
            tokio::fs::rename(&part_path, &qcow_target).await?;
            (
                qcow_target,
                qcow_sha_path,
                format!("{expected_download_sha512}  {download_filename}\n"),
            )
        } else {
            tokio::fs::rename(&part_path, &target_path).await?;
            (
                target_path,
                sha_path,
                format!("{expected_raw_sha512}  {raw_filename}\n"),
            )
        };

        self.persistence
            .write_bytes_atomic(&final_sha_path, final_sha_line.as_bytes())
            .await?;

        let _ = self
            .journal
            .append(
                "vm.provision",
                &format!("Downloaded and verified {download_filename} via SHA-512"),
            )
            .await;
        Ok(final_target_path)
    }

    async fn ensure_nocloud_seed_iso(
        &self,
        roots: &StorageRoots,
        machine_id: Uuid,
    ) -> CoreResult<()> {
        let Some(tooling) = &self.archive_iso else {
            return Ok(());
        };
        let user_data = build_nocloud_user_data(machine_id);
        let meta_data = format!("instance-id: {machine_id}\nlocal-hostname: dictator-liberated-vm\n");
        if !validate_nocloud_seed(&user_data, &meta_data) {
            return Err(CoreError::Vm("invalid NoCloud seed metadata".into()));
        }
        self.persistence.ensure_dir_0700(&roots.vm_dir()).await?;
        tooling
            .build_nocloud_iso(
                &roots.seed_iso_path(),
                user_data.as_bytes(),
                meta_data.as_bytes(),
            )
            .await?;
        Ok(())
    }

    async fn wait_for_guest_readiness(
        &self,
        roots: &StorageRoots,
        timeout: Duration,
        poll_interval: Duration,
        on_boot_progress: Option<&Arc<dyn Fn(VmBootProgressEvent) + Send + Sync>>,
    ) -> CoreResult<()> {
        let boot_started_at = Instant::now();
        let deadline = boot_started_at + timeout;
        let console_path = roots.console_log_path();
        let qemu_stderr_path = roots.vm_dir().join("qemu-stderr.log");
        let mut console_offset: u64 = 0;
        let mut stderr_offset: u64 = 0;
        let mut stage_label = "Starting QEMU virtual machine…".to_string();
        let mut stage_pct: u8 = 10;
        let mut last_error_line: Option<String> = None;
        let mut bootstrap_failure = None;
        let mut apt_error = None;
        let mut last_log_at = Instant::now();
        let mut saw_cloud_final_failed = false;
        let mut saw_hermes_agent_failed = false;
        let mut hermes_agent_fail_count: u32 = 0;
        let mut fatal_bootstrap_detected = false;
        let mut fatal_flush_ticks: u8 = 0;
        let mut bootloader_failure: Option<(Instant, &'static str)> = None;
        let mut next_vsock_probe_at = boot_started_at;
        let mut vsock_probe_backoff = Duration::ZERO;

        if let Some(cb) = on_boot_progress {
            cb(VmBootProgressEvent {
                stage_label: stage_label.clone(),
                percent: stage_pct,
                log_line: Some("[boot] Launched QEMU VM — waiting for guest serial console…".into()),
            });
        }

        async fn read_new_chunk(path: &Path, offset: &mut u64) -> Vec<String> {
            const MAX_CHUNK_BYTES: u64 = 64 * 1024;
            let Ok(mut f) = tokio::fs::File::open(path).await else {
                return Vec::new();
            };
            let Ok(meta) = f.metadata().await else {
                return Vec::new();
            };
            let file_len = meta.len();
            if file_len < *offset {
                *offset = 0;
            }
            if file_len == *offset {
                return Vec::new();
            }
            if file_len.saturating_sub(*offset) > MAX_CHUNK_BYTES {
                *offset = file_len.saturating_sub(MAX_CHUNK_BYTES);
            }
            if f.seek(std::io::SeekFrom::Start(*offset)).await.is_err() {
                return Vec::new();
            }
            let mut buf = Vec::new();
            if (&mut f).take(MAX_CHUNK_BYTES).read_to_end(&mut buf).await.is_err() {
                return Vec::new();
            }
            *offset = offset.saturating_add(buf.len() as u64);
            let text = String::from_utf8_lossy(&buf);
            text.lines()
                .map(strip_ansi_escapes)
                .filter(|l| !is_noisy_console_line(l))
                .collect()
        }

        const MAX_LINES_PER_TICK: usize = 12;

        loop {
            if self.is_setup_paused().await {
                return Err(CoreError::Vm(SETUP_PAUSED_ERROR.into()));
            }
            let stderr_lines = read_new_chunk(&qemu_stderr_path, &mut stderr_offset).await;
            if !stderr_lines.is_empty() {
                last_log_at = Instant::now();
                let start = stderr_lines.len().saturating_sub(MAX_LINES_PER_TICK);
                if let Some(cb) = on_boot_progress {
                    for line in &stderr_lines[start..] {
                        cb(VmBootProgressEvent {
                            stage_label: stage_label.clone(),
                            percent: stage_pct,
                            log_line: Some(format!("[qemu] {line}")),
                        });
                    }
                }
            }

            let console_lines = read_new_chunk(&console_path, &mut console_offset).await;
            if !console_lines.is_empty() {
                last_log_at = Instant::now();
                let prev_stage = (stage_label.clone(), stage_pct);
                for line in &console_lines {
                    if let Some((next_label, next_pct)) =
                        infer_boot_stage_from_line(line, stage_pct)
                    {
                        stage_label = next_label.to_string();
                        stage_pct = next_pct;
                        if next_pct >= 22 {
                            if let Some((_, reason)) = bootloader_failure.take() {
                                if last_error_line.as_deref() == Some(reason) {
                                    last_error_line = None;
                                }
                            }
                        }
                    }
                    if let Some(reason) = detect_bootloader_failure_line(line) {
                        bootloader_failure.get_or_insert((Instant::now(), reason));
                        last_error_line = Some(reason.to_string());
                    }
                    let lower = line.to_ascii_lowercase();
                    if let Some((_, message)) = line.split_once("E: ") {
                        if lower.contains("cloud-init[") {
                            apt_error = Some(message.to_owned());
                        }
                    }
                    if let Some((_, marker)) = line.split_once("[DICTATOR_LIBERATED_BOOTSTRAP_FAILED]") {
                        bootstrap_failure = Some(match apt_error.take() {
                            Some(error) if marker.contains("step=packages") => {
                                format!("{} ({error})", marker.trim())
                            }
                            _ => marker.trim().to_owned(),
                        });
                    }
                    if !lower.contains("no suitable video mode found")
                        && (lower.contains("curl: (")
                            || lower.contains("error:")
                            || lower.contains("modulenotfounderror:")
                            || lower.contains("[dictator_liberated_bootstrap_failed]")
                            || lower.contains("no space left on device")
                            || lower.contains("pm install failed")
                            || lower.contains("failed to start dictator-liberated-hermes-")
                            || lower.contains("failed to start dictator-liberated-hermes-boo")
                            || lower.contains("failed to start cloud-final.service")
                            || lower.contains("sync_hermes_boot:")
                            || lower.contains("kernel panic"))
                    {
                        last_error_line = Some(line.clone());
                    }
                    if lower.contains("failed to start cloud-final.service") {
                        saw_cloud_final_failed = true;
                    }
                    if lower.contains("failed to start dictator-liberated-hermes-agent") {
                        saw_hermes_agent_failed = true;
                        hermes_agent_fail_count = hermes_agent_fail_count.saturating_add(1);
                    }
                    if lower.contains("[dictator_liberated_bootstrap_failed]")
                        || lower.contains("no space left on device")
                        || lower.contains("pm install failed")
                        || lower.contains("failed to start dictator-liberated-hermes-boo")
                        || lower.contains("kernel panic")
                        || hermes_agent_fail_count >= 3
                        || (saw_cloud_final_failed && saw_hermes_agent_failed)
                    {
                        fatal_bootstrap_detected = true;
                    }
                }
                if let Some(cb) = on_boot_progress {
                    let start = console_lines.len().saturating_sub(MAX_LINES_PER_TICK);
                    let tail = &console_lines[start..];
                    if tail.is_empty() && (stage_label != prev_stage.0 || stage_pct != prev_stage.1)
                    {
                        cb(VmBootProgressEvent {
                            stage_label: stage_label.clone(),
                            percent: stage_pct,
                            log_line: None,
                        });
                    } else {
                        for line in tail {
                            cb(VmBootProgressEvent {
                                stage_label: stage_label.clone(),
                                percent: stage_pct,
                                log_line: Some(line.clone()),
                            });
                        }
                    }
                }
            }

            if last_log_at.elapsed() >= Duration::from_secs(20) {
                last_log_at = Instant::now();
                let elapsed = boot_started_at.elapsed().as_secs();
                let mins = elapsed / 60;
                let secs = elapsed % 60;
                if let Some(cb) = on_boot_progress {
                    cb(VmBootProgressEvent {
                        stage_label: stage_label.clone(),
                        percent: stage_pct,
                        log_line: Some(format!(
                            "[boot] Still waiting: {stage_label} ({mins:02}:{secs:02} elapsed)…"
                        )),
                    });
                }
            }

            let vm_state = {
                let guard = self.instance.lock().await;
                match guard.as_ref() {
                    Some(vm) => vm.state().await,
                    None => VmState::Stopped,
                }
            };
            if vm_state != VmState::Running {
                let detail = last_error_line
                    .map(|e| format!(": {e}"))
                    .unwrap_or_default();
                return Err(CoreError::Vm(format!(
                    "VM exited before guest gateway became ready{detail}"
                )));
            }
            if let Some((detected_at, reason)) = bootloader_failure {
                if detected_at.elapsed() >= Duration::from_secs(BOOTLOADER_FAILURE_GRACE_SECS) {
                    return Err(CoreError::Vm(reason.to_string()));
                }
            }
            let should_probe_vsock = Instant::now() >= next_vsock_probe_at;
            let vsock_stream_opt = if should_probe_vsock {
                let guard = self.instance.lock().await;
                match guard.as_ref() {
                    Some(vm) => vm
                        .connect_vsock(crate::proxy::VSOCK_PORT_HERMES_GATEWAY)
                        .await
                        .ok(),
                    None => None,
                }
            } else {
                None
            };
            let vsock_ready = if let Some(mut stream) = vsock_stream_opt {
                if !self.live_debian_downloader {
                    true
                } else {
                    let probe_req = b"GET /v1/models HTTP/1.1\r\nHost: 127.0.0.1\r\nConnection: close\r\n\r\n";
                    if stream.write_all(probe_req).await.is_ok() && stream.flush().await.is_ok() {
                        let mut probe_buf = [0u8; 64];
                        matches!(
                            tokio::time::timeout(
                                Duration::from_secs(2),
                                stream.read(&mut probe_buf),
                            )
                            .await,
                            Ok(Ok(n)) if n > 0 && probe_buf[..n].starts_with(b"HTTP/1.")
                        )
                    } else {
                        false
                    }
                }
            } else {
                false
            };
            if should_probe_vsock && !vsock_ready {
                if self.live_debian_downloader {
                    vsock_probe_backoff = next_vsock_probe_backoff(vsock_probe_backoff);
                    next_vsock_probe_at = Instant::now() + vsock_probe_backoff;
                } else {
                    next_vsock_probe_at = Instant::now() + poll_interval;
                }
            }
            if vsock_ready {
                if let Some(cb) = on_boot_progress {
                    cb(VmBootProgressEvent {
                        stage_label: "Hermes AI gateway ready".into(),
                        percent: 100,
                        log_line: Some("[boot] Connected to Hermes AI gateway on VSOCK 8642".into()),
                    });
                }
                return Ok(());
            }
            if fatal_bootstrap_detected {
                fatal_flush_ticks = fatal_flush_ticks.saturating_add(1);
                if fatal_flush_ticks >= 2 {
                    let detail = bootstrap_failure.or(last_error_line).unwrap_or_else(|| {
                        "inspect guest console logs for startup errors".into()
                    });
                    return Err(CoreError::Vm(format!(
                        "Guest Hermes bootstrap failed: {detail}"
                    )));
                }
            }
            let now = Instant::now();
            if now >= deadline {
                let detail = last_error_line
                    .map(|e| format!(" (last error: {e})"))
                    .unwrap_or_default();
                return Err(CoreError::Timeout(format!(
                    "timed out waiting for guest VM readiness{detail}"
                )));
            }
            let wait = poll_interval.min(deadline - now);
            if !wait.is_zero() {
                tokio::time::sleep(wait).await;
            }
        }
    }

    async fn load_or_create_machine_id(&self, roots: &StorageRoots) -> CoreResult<Uuid> {
        let path = roots.machine_id_path();
        if let Ok(raw) = tokio::fs::read_to_string(&path).await {
            if let Ok(id) = Uuid::parse_str(raw.trim()) {
                return Ok(id);
            }
        }
        let id = Uuid::new_v4();
        self.persistence
            .write_bytes_atomic(&path, id.to_string().as_bytes())
            .await?;
        Ok(id)
    }

    fn build_boot_spec(
        &self,
        roots: &StorageRoots,
        cpus: u32,
        ram_mb: u64,
        nat_enabled: bool,
        display_enabled: bool,
        machine_id: Uuid,
        shared_dirs: Vec<SharedDir>,
    ) -> VmBootSpec {
        VmBootSpec {
            cpus,
            ram_mb,
            machine_id,
            efi_vars_path: roots.efi_vars_path(),
            disks: vec![
                DiskAttachment {
                    kind: DiskKind::Working,
                    path: roots.working_disk_path(),
                    read_only: false,
                },
                DiskAttachment {
                    kind: DiskKind::SeedIso,
                    path: roots.seed_iso_path(),
                    read_only: true,
                },
            ],
            nat_enabled,
            display_enabled,
            vsock_cid: 3,
            serial_log_path: roots.console_log_path(),
            maint_serial_port: roots.vm_dir().join("maint.sock"),
            shared_dirs,
        }
    }
}

#[must_use]
pub fn validate_nocloud_seed(user_data: &str, meta_data: &str) -> bool {
    user_data.starts_with("#cloud-config") && meta_data.contains("instance-id:")
}

/// Parses a standard GNU `SHA512SUMS` file and extracts the 128-hex lowercase SHA-512 digest
/// for the requested filename (accepting optional leading `*` or `./` prefixes).
pub fn parse_sha512sums_entry(sums_body: &str, filename: &str) -> CoreResult<String> {
    let target = filename.trim_start_matches("./");
    for raw_line in sums_body.lines() {
        let line = raw_line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let mut parts = line.split_whitespace();
        let Some(digest) = parts.next() else {
            continue;
        };
        let Some(entry_name) = parts.next() else {
            continue;
        };
        let normalized = entry_name.trim_start_matches('*').trim_start_matches("./");
        if normalized == target {
            if digest.len() == 128 && digest.bytes().all(|b| b.is_ascii_hexdigit()) {
                return Ok(digest.to_ascii_lowercase());
            }
            return Err(CoreError::Security(format!(
                "malformed SHA-512 digest for {filename}"
            )));
        }
    }
    Err(CoreError::Security(format!(
        "filename '{filename}' not found in SHA512SUMS"
    )))
}

async fn verify_file_sha512(path: &Path, expected_hex: &str) -> CoreResult<bool> {
    let path = path.to_path_buf();
    let expected = expected_hex.to_string();
    tokio::task::spawn_blocking(move || -> CoreResult<bool> {
        use std::io::Read;
        let mut file = std::fs::File::open(&path)?;
        let mut hasher = Sha512::new();
        let mut buf = vec![0_u8; 1024 * 1024];
        loop {
            let n = file.read(&mut buf)?;
            if n == 0 {
                break;
            }
            hasher.update(&buf[..n]);
        }
        Ok(hex::encode(hasher.finalize()).eq_ignore_ascii_case(&expected))
    })
    .await
    .map_err(|e| CoreError::Vm(format!("blocking sha512 verification failed: {e}")))?
}

/// Builds the production Debian 13 `#cloud-config` NoCloud `user-data` document,
/// staging `/opt/dictator-liberated/sources.manifest.json`, Whisper installer, and core
/// runtime systemd units.
#[must_use]
pub fn build_nocloud_user_data(machine_id: Uuid) -> String {
    let manifest_b64 = BASE64_STANDARD.encode(EMBEDDED_SOURCES_MANIFEST_JSON.as_bytes());
    let hermes_install_b64 = BASE64_STANDARD.encode(EMBEDDED_INSTALL_HERMES_SH.as_bytes());
    let hermes_yaml_b64 = BASE64_STANDARD.encode(EMBEDDED_HERMES_YAML_PY.as_bytes());
    let mcp_bridge_b64 = BASE64_STANDARD.encode(EMBEDDED_MCP_STDIO_BRIDGE_PY.as_bytes());
    let whisper_install_b64 = BASE64_STANDARD.encode(EMBEDDED_INSTALL_WHISPER_SH.as_bytes());
    let whisper_server_b64 = BASE64_STANDARD.encode(EMBEDDED_WHISPER_SERVER_PY.as_bytes());
    let toolbox_install_b64 = BASE64_STANDARD.encode(EMBEDDED_INSTALL_TOOLBOX_SH.as_bytes());
    let deep_memory_install_b64 =
        BASE64_STANDARD.encode(EMBEDDED_INSTALL_DEEP_MEMORY_SH.as_bytes());
    let voice_replies_install_b64 =
        BASE64_STANDARD.encode(EMBEDDED_INSTALL_VOICE_REPLIES_SH.as_bytes());
    let developer_kit_install_b64 =
        BASE64_STANDARD.encode(EMBEDDED_INSTALL_DEVELOPER_KIT_SH.as_bytes());
    let web_browser_install_b64 =
        BASE64_STANDARD.encode(EMBEDDED_INSTALL_WEB_BROWSER_SH.as_bytes());
    let file_search_install_b64 =
        BASE64_STANDARD.encode(EMBEDDED_INSTALL_FILE_SEARCH_SH.as_bytes());
    let desktop_install_b64 = BASE64_STANDARD.encode(EMBEDDED_INSTALL_DESKTOP_SH.as_bytes());

    let maint_console_py = r#"#!/usr/bin/env python3
# DICTATOR_MAINT_V2_PERSIST_BG
"""Dictator guest maintenance console daemon on /dev/virtio-ports/org.dictator-liberated.maintenance."""

from __future__ import annotations

import errno
import hmac
import json
import os
import shlex
import signal
import subprocess
import sys
import time

PORT_PATH = "/dev/virtio-ports/org.dictator-liberated.maintenance"
BG_JOBS_DIR = "/var/lib/dictator-liberated/bg_jobs"
STATE_DIR = "/run/dictator-liberated-maint"
PLUGINS_DIR = "/opt/dictator-liberated/plugins"
MAX_OUTPUT_CHARS = 262_144
FINISHED_JOB_TTL_SECS = 600.0
_BG_JOBS: dict[str, dict] = {}
_REQUIRED_AUTH_TOKEN: str | None = None


def _discover_maint_auth_token() -> str | None:
    env_tok = os.environ.get("DICTATOR_LIBERATED_MAINT_TOKEN", "").strip()
    if len(env_tok) == 64 and all(c in "0123456789abcdefABCDEF" for c in env_tok):
        return env_tok.lower()
    try:
        with open("/sys/class/dmi/id/chassis_serial", "r", encoding="utf-8") as fh:
            raw = fh.read().strip()
        if raw.startswith("dictator-maint:"):
            tok = raw.split(":", 1)[1].strip()
            if len(tok) == 64 and all(c in "0123456789abcdefABCDEF" for c in tok):
                return tok.lower()
    except OSError:
        pass
    return None


def _ensure_state_dir() -> None:
    os.makedirs(BG_JOBS_DIR, mode=0o700, exist_ok=True)
    try:
        os.makedirs(STATE_DIR, mode=0o700, exist_ok=True)
    except OSError:
        pass


def _meta_path(job_id: str) -> str:
    return os.path.join(BG_JOBS_DIR, f"{job_id}.json")


def _legacy_meta_path(job_id: str) -> str:
    return os.path.join(STATE_DIR, f"{job_id}.json")


def _rc_path(job_id: str) -> str:
    return os.path.join(BG_JOBS_DIR, f"{job_id}.rc")


def _extract_plugin_slug(job_id: str, command: str = "") -> str | None:
    for token in (command or "").split():
        if token.startswith("dictator-liberated-install-plugin") or token.endswith("/dictator-liberated-install-plugin"):
            parts = (command or "").split()
            idx = parts.index(token)
            if idx + 1 < len(parts):
                cand = parts[idx + 1].strip("'\"")
                if cand and all(c.isalnum() or c in ("-", "_") for c in cand):
                    return cand
    for prefix in ("plugin-", "install-", "plugin_"):
        if job_id.startswith(prefix):
            rest = job_id[len(prefix):]
            if rest:
                return rest.split("_")[0]
    return None


def _plugin_installed_stamp_exists(slug: str | None) -> bool:
    if not slug:
        return False
    return os.path.isfile(os.path.join(PLUGINS_DIR, f"{slug}.installed"))


def _save_job_meta(job_id: str, job: dict) -> None:
    try:
        _ensure_state_dir()
        meta = {
            "job_id": job_id,
            "pid": int(job.get("pid") or 0),
            "log_path": str(job.get("log_path") or ""),
            "rc_path": str(job.get("rc_path") or _rc_path(job_id)),
            "plugin_slug": job.get("plugin_slug"),
            "started_at": float(job.get("started_at") or time.time()),
            "finished_at": job.get("finished_at"),
            "exit_code": job.get("exit_code"),
        }
        dst = _meta_path(job_id)
        tmp = f"{dst}.tmp.{os.getpid()}"
        with open(tmp, "w", encoding="utf-8") as fh:
            json.dump(meta, fh)
            fh.flush()
            os.fsync(fh.fileno())
        os.replace(tmp, dst)
    except OSError:
        pass


def _load_job_meta_from_path(job_id: str, path: str) -> dict | None:
    try:
        with open(path, "r", encoding="utf-8") as fh:
            data = json.load(fh)
        if not isinstance(data, dict):
            return None
        return {
            "proc": None,
            "pid": int(data.get("pid") or 0),
            "log_path": str(data.get("log_path") or ""),
            "rc_path": str(data.get("rc_path") or _rc_path(job_id)),
            "plugin_slug": data.get("plugin_slug") or _extract_plugin_slug(job_id),
            "started_at": float(data.get("started_at") or 0.0),
            "finished_at": data.get("finished_at"),
            "exit_code": data.get("exit_code"),
        }
    except (OSError, ValueError, TypeError):
        return None


def _load_job_meta(job_id: str) -> dict | None:
    loaded = _load_job_meta_from_path(job_id, _meta_path(job_id))
    if loaded is not None:
        return loaded
    return _load_job_meta_from_path(job_id, _legacy_meta_path(job_id))


def _load_all_persisted_jobs() -> None:
    for directory in (BG_JOBS_DIR, STATE_DIR):
        try:
            if not os.path.isdir(directory):
                continue
            for fname in os.listdir(directory):
                if not fname.endswith(".json"):
                    continue
                jid = fname[:-5]
                if jid in _BG_JOBS:
                    continue
                loaded = _load_job_meta_from_path(jid, os.path.join(directory, fname))
                if loaded:
                    _BG_JOBS[jid] = loaded
        except OSError:
            pass


def _read_rc_file(rc_path: str) -> int | None:
    try:
        with open(rc_path, "r", encoding="utf-8") as fh:
            raw = fh.read().strip()
        return int(raw) if raw else None
    except (OSError, ValueError):
        return None


def _pid_is_alive(pid: int) -> bool:
    if pid <= 1:
        return False
    try:
        os.kill(pid, 0)
    except ProcessLookupError:
        return False
    except PermissionError:
        pass
    except OSError:
        return False
    status_path = f"/proc/{pid}/status"
    if not os.path.exists(f"/proc/{pid}"):
        return False
    try:
        with open(status_path, "r", encoding="utf-8", errors="replace") as fh:
            for line in fh:
                if line.startswith("State:"):
                    return "\tZ" not in line and " Z " not in line
    except OSError:
        return False
    return True


def _maint_env() -> dict[str, str]:
    return {
        **os.environ,
        "DEBIAN_FRONTEND": "noninteractive",
        "PATH": "/opt/dictator-liberated/bin:/home/dictator-liberated/.local/bin:/usr/local/sbin:/usr/local/bin:/usr/sbin:/usr/bin:/sbin:/bin",
    }


def _read_log_tail(log_path: str) -> str:
    try:
        with open(log_path, "rb") as fh:
            fh.seek(0, os.SEEK_END)
            size = fh.tell()
            start = max(0, size - MAX_OUTPUT_CHARS * 4)
            fh.seek(start)
            data = fh.read()
        return data.decode("utf-8", errors="replace")[-MAX_OUTPUT_CHARS:]
    except OSError:
        return ""


def _cleanup_job_files(job_id: str, job: dict | None) -> None:
    paths = [_meta_path(job_id), _legacy_meta_path(job_id), _rc_path(job_id)]
    if job:
        if job.get("log_path"):
            paths.append(str(job["log_path"]))
        if job.get("rc_path"):
            paths.append(str(job["rc_path"]))
    for p in set(paths):
        try:
            if p and os.path.exists(p):
                os.remove(p)
        except OSError:
            pass


def _prune_expired_bg_jobs() -> None:
    now = time.time()
    expired_mem = []
    for jid, job in list(_BG_JOBS.items()):
        proc = job.get("proc")
        if proc is not None and job.get("finished_at") is None:
            ret = proc.poll()
            if ret is not None:
                job["exit_code"] = int(ret)
                job["finished_at"] = now
                _save_job_meta(jid, job)
        fin = job.get("finished_at")
        if fin is not None and (now - float(fin)) > FINISHED_JOB_TTL_SECS:
            expired_mem.append(jid)
    for jid in expired_mem:
        job = _BG_JOBS.pop(jid, None)
        _cleanup_job_files(jid, job)

    for directory in (BG_JOBS_DIR, STATE_DIR):
        try:
            if os.path.isdir(directory):
                for fname in os.listdir(directory):
                    if not fname.endswith(".json"):
                        continue
                    jid = fname[:-5]
                    if jid in _BG_JOBS:
                        continue
                    meta = _load_job_meta(jid)
                    if not meta:
                        continue
                    fin = meta.get("finished_at")
                    if fin is None:
                        rc_val = _read_rc_file(meta["rc_path"])
                        if rc_val is not None:
                            meta["exit_code"] = rc_val
                            meta["finished_at"] = now
                            _save_job_meta(jid, meta)
                        elif not _pid_is_alive(meta["pid"]):
                            if _plugin_installed_stamp_exists(meta.get("plugin_slug")):
                                meta["exit_code"] = 0
                            else:
                                meta["exit_code"] = 1 if meta.get("exit_code") is None else int(meta["exit_code"])
                            meta["finished_at"] = now
                            _save_job_meta(jid, meta)
                    elif (now - float(fin)) > FINISHED_JOB_TTL_SECS:
                        _cleanup_job_files(jid, meta)
        except OSError:
            pass


def _write_all(port, data: bytes) -> None:
    view = memoryview(data)
    total = len(data)
    sent = 0
    while sent < total:
        try:
            n = port.write(view[sent:])
            if n is None or n == 0:
                time.sleep(0.01)
                continue
            sent += n
        except BlockingIOError:
            time.sleep(0.01)
        except OSError as exc:
            if exc.errno in (errno.EAGAIN, errno.EWOULDBLOCK, errno.EINTR):
                time.sleep(0.01)
                continue
            raise


def _handle_request(req: dict) -> dict:
    if _REQUIRED_AUTH_TOKEN is not None:
        provided = str(req.get("auth_token") or "").strip().lower()
        if not hmac.compare_digest(provided, _REQUIRED_AUTH_TOKEN):
            return {"ok": False, "error": "unauthorized"}
    op = str(req.get("op") or "").strip().lower()
    if op == "ping":
        return {"ok": True, "pong": True}
    if op == "kill":
        pid = int(req.get("pid") or 0)
        if pid <= 1:
            return {"ok": False, "error": "invalid pid"}
        try:
            os.kill(pid, signal.SIGTERM)
            return {"ok": True}
        except OSError as exc:
            return {"ok": False, "error": str(exc)}
    if op == "start_bg":
        cmd = str(req.get("command") or "").strip()
        if not cmd:
            return {"ok": False, "error": "empty command"}
        _prune_expired_bg_jobs()
        _ensure_state_dir()
        raw_id = str(req.get("job_id") or "").strip()
        safe_id = "".join(ch for ch in raw_id if ch.isalnum() or ch in ("-", "_"))[:48]
        if not safe_id:
            safe_id = f"bg-{int(time.time() * 1000)}-{os.getpid()}-{len(_BG_JOBS)}"
        log_path = f"/tmp/dictator_liberated_maint_{safe_id}.log"
        rc_path = _rc_path(safe_id)
        rc_tmp = f"{rc_path}.tmp"
        try:
            if os.path.exists(rc_path):
                os.remove(rc_path)
        except OSError:
            pass
        wrapped_cmd = (
            f"set +e; ( {cmd} ); __rc=$?; "
            f"printf '%s\\n' \"$__rc\" > {shlex.quote(rc_tmp)} && mv -f {shlex.quote(rc_tmp)} {shlex.quote(rc_path)}; "
            f"exit \"$__rc\""
        )
        try:
            log_f = open(log_path, "wb")
            proc = subprocess.Popen(
                ["/bin/bash", "-lc", wrapped_cmd],
                stdout=log_f,
                stderr=subprocess.STDOUT,
                stdin=subprocess.DEVNULL,
                start_new_session=True,
                env=_maint_env(),
            )
            log_f.close()
            job = {
                "proc": proc,
                "pid": int(proc.pid),
                "log_path": log_path,
                "rc_path": rc_path,
                "plugin_slug": _extract_plugin_slug(safe_id, cmd),
                "started_at": time.time(),
                "finished_at": None,
                "exit_code": None,
            }
            _BG_JOBS[safe_id] = job
            _save_job_meta(safe_id, job)
            return {"ok": True, "job_id": safe_id, "pid": int(proc.pid)}
        except Exception as exc:  # noqa: BLE001
            return {"ok": False, "error": str(exc)}
    if op in ("poll_bg", "bg_status"):
        _prune_expired_bg_jobs()
        job_id = str(req.get("job_id") or "").strip()
        job = _BG_JOBS.get(job_id)
        if not job:
            loaded = _load_job_meta(job_id)
            if loaded:
                _BG_JOBS[job_id] = loaded
                job = loaded
        if not job:
            inferred_slug = _extract_plugin_slug(job_id)
            if _plugin_installed_stamp_exists(inferred_slug):
                return {
                    "ok": True,
                    "running": False,
                    "exit_code": 0,
                    "stdout": f"Plugin {inferred_slug} already installed (verified via installed stamp).",
                    "stderr": "",
                }
            return {"ok": False, "error": f"unknown job_id: {job_id}"}

        ret = job.get("exit_code")
        proc = job.get("proc")
        if ret is None:
            if proc is not None:
                polled = proc.poll()
                if polled is not None:
                    ret = int(polled)
            else:
                rc_val = _read_rc_file(job["rc_path"])
                if rc_val is not None:
                    ret = rc_val
                elif not _pid_is_alive(int(job.get("pid") or 0)):
                    rc_retry = _read_rc_file(job["rc_path"])
                    if rc_retry is not None:
                        ret = rc_retry
                    elif _plugin_installed_stamp_exists(job.get("plugin_slug")):
                        ret = 0
                    else:
                        ret = 1

            if ret is not None:
                job["exit_code"] = int(ret)
                if job.get("finished_at") is None:
                    job["finished_at"] = time.time()
                _save_job_meta(job_id, job)

        output = _read_log_tail(job["log_path"])
        if ret is not None:
            return {
                "ok": True,
                "running": False,
                "exit_code": int(ret),
                "stdout": output,
                "stderr": "",
            }
        return {
            "ok": True,
            "running": True,
            "exit_code": None,
            "stdout": output,
            "stderr": "",
        }
    if op == "kill_bg":
        job_id = str(req.get("job_id") or "").strip()
        job = _BG_JOBS.get(job_id) or _load_job_meta(job_id)
        if not job:
            return {"ok": True}
        proc = job.get("proc")
        pid = int(job.get("pid") or (proc.pid if proc is not None else 0))
        if pid > 1:
            try:
                os.killpg(pid, signal.SIGTERM)
            except OSError:
                try:
                    os.kill(pid, signal.SIGTERM)
                except OSError:
                    pass
        if proc is not None:
            try:
                proc.wait(timeout=2.0)
            except subprocess.TimeoutExpired:
                try:
                    os.killpg(pid, signal.SIGKILL)
                except OSError:
                    try:
                        proc.kill()
                    except OSError:
                        pass
                try:
                    proc.wait(timeout=2.0)
                except Exception:
                    pass
        elif pid > 1 and _pid_is_alive(pid):
            time.sleep(0.5)
            if _pid_is_alive(pid):
                try:
                    os.killpg(pid, signal.SIGKILL)
                except OSError:
                    try:
                        os.kill(pid, signal.SIGKILL)
                    except OSError:
                        pass
        _BG_JOBS.pop(job_id, None)
        _cleanup_job_files(job_id, job)
        return {"ok": True}
    if op == "exec":
        cmd = str(req.get("command") or "").strip()
        if not cmd:
            return {"ok": False, "stdout": "", "stderr": "empty command", "exit_code": 2}
        try:
            proc = subprocess.run(
                ["/bin/bash", "-lc", cmd],
                capture_output=True,
                text=True,
                timeout=580,
                env=_maint_env(),
            )
            return {
                "ok": proc.returncode == 0,
                "stdout": (proc.stdout or "")[-MAX_OUTPUT_CHARS:],
                "stderr": (proc.stderr or "")[-MAX_OUTPUT_CHARS:],
                "exit_code": int(proc.returncode),
            }
        except subprocess.TimeoutExpired as exc:
            return {
                "ok": False,
                "stdout": str(exc.stdout or "")[-MAX_OUTPUT_CHARS:],
                "stderr": f"command timed out: {exc}",
                "exit_code": 124,
            }
        except Exception as exc:  # noqa: BLE001
            return {"ok": False, "stdout": "", "stderr": str(exc), "exit_code": 1}
    return {"ok": False, "error": f"unsupported op: {op}"}


def main() -> int:
    global _REQUIRED_AUTH_TOKEN
    _REQUIRED_AUTH_TOKEN = _discover_maint_auth_token()
    _ensure_state_dir()
    _load_all_persisted_jobs()
    while True:
        if not os.path.exists(PORT_PATH):
            time.sleep(1.0)
            continue
        try:
            with open(PORT_PATH, "r+b", buffering=0) as port:
                buf = b""
                while True:
                    chunk = port.read(4096)
                    if not chunk:
                        time.sleep(0.1)
                        continue
                    buf += chunk
                    while b"\n" in buf:
                        raw_line, buf = buf.split(b"\n", 1)
                        line = raw_line.decode("utf-8", errors="replace").strip()
                        if not line:
                            continue
                        req_id = None
                        try:
                            req = json.loads(line)
                            if isinstance(req, dict):
                                req_id = req.get("req_id")
                                reply = _handle_request(req)
                            else:
                                reply = _handle_request({})
                        except Exception as exc:  # noqa: BLE001
                            reply = {"ok": False, "error": f"bad json: {exc}"}
                        if req_id is not None and isinstance(reply, dict):
                            reply["req_id"] = req_id
                        encoded = (json.dumps(reply, ensure_ascii=False) + "\n").encode("utf-8")
                        _write_all(port, encoded)
        except OSError as exc:
            sys.stderr.write(f"[dictator-liberated-maint-console] reopen after error: {exc}\n")
            sys.stderr.flush()
            time.sleep(1.0)


if __name__ == "__main__":
    raise SystemExit(main())
"#;

    let maint_console_unit = "[Unit]\nDescription=Dictator Guest Maintenance Console Daemon (virtio-serial)\nAfter=local-fs.target\n\n[Service]\nType=simple\nUser=root\nKillMode=process\nExecStart=/usr/bin/python3 /opt/dictator-liberated/bootstrap/maint_console_daemon.py\nRestart=always\nRestartSec=2\n\n[Install]\nWantedBy=multi-user.target\n";
    let firewall_unit = "[Unit]\nDescription=Dictator Guest Egress Firewall\nBefore=dictator-liberated-egress-relay.service dictator-liberated-hermes-agent.service\n\n[Service]\nType=oneshot\nExecStart=/opt/dictator-liberated/guardian/egress_firewall.sh\nRemainAfterExit=yes\n\n[Install]\nWantedBy=multi-user.target\n";
    let egress_unit = "[Unit]\nDescription=Dictator Guest Egress Relay\nAfter=network.target dictator-liberated-egress-firewall.service dictator-liberated-host-proxy-vsock.service\nWants=dictator-liberated-host-proxy-vsock.service\nRequires=dictator-liberated-egress-firewall.service\nConditionPathExists=/opt/dictator-liberated/guardian/tcp_dns_relay.py\n\n[Service]\nType=simple\nUser=dictator-egress\nNoNewPrivileges=yes\nAmbientCapabilities=CAP_NET_BIND_SERVICE\nCapabilityBoundingSet=CAP_NET_BIND_SERVICE\nExecStart=/usr/bin/python3 /opt/dictator-liberated/guardian/tcp_dns_relay.py\nRestart=on-failure\nRestartSec=2\n\n[Install]\nWantedBy=multi-user.target\n";
    let guardian_unit = "[Unit]\nDescription=Dictator Guest Guardian Daemon\nAfter=network.target dictator-liberated-egress-relay.service\nConditionPathExists=/opt/dictator-liberated/guardian/guardian_daemon.py\n\n[Service]\nType=simple\nUser=dictator-liberated\nExecStart=/usr/bin/python3 /opt/dictator-liberated/guardian/guardian_daemon.py\nRestart=on-failure\nRestartSec=2\n\n[Install]\nWantedBy=multi-user.target\n";
    let host_proxy_unit = "[Unit]\nDescription=Dictator Host LLM Proxy VSOCK Forwarder (127.0.0.1:8080 -> VSOCK 2:8080)\nAfter=network.target\n\n[Service]\nType=simple\nUser=dictator-egress\nStandardOutput=journal+console\nStandardError=journal+console\nAmbientCapabilities=CAP_NET_BIND_SERVICE\nCapabilityBoundingSet=CAP_NET_BIND_SERVICE\nNoNewPrivileges=true\nPrivateTmp=true\nExecStartPre=+/bin/sh -c 'rm -f /run/dictator-liberated-host-proxy.token; if [ -r /sys/class/dmi/id/board_serial ]; then umask 0377; cat /sys/class/dmi/id/board_serial > /run/dictator-liberated-host-proxy.token && chown dictator-egress: /run/dictator-liberated-host-proxy.token; fi'\nExecStart=/usr/bin/python3 /opt/dictator-liberated/bootstrap/host_proxy_vsock.py\nRestart=always\nRestartSec=2\n\n[Install]\nWantedBy=multi-user.target\n";
    let hermes_bootstrap_unit = "[Unit]\nDescription=Dictator Hermes Agent First-Boot Installer\nAfter=network.target dictator-liberated-host-proxy-vsock.service\nWants=dictator-liberated-host-proxy-vsock.service\nConditionPathExists=!/opt/dictator-liberated/bin/hermes\nConditionPathExists=!/var/lib/dictator-liberated/bootstrap.failed\n\n[Service]\nType=oneshot\nUser=root\nStandardOutput=journal+console\nStandardError=journal+console\nExecStart=/opt/dictator-liberated/bootstrap/install_hermes.sh\nRemainAfterExit=yes\n\n[Install]\nWantedBy=multi-user.target\n";
    let hermes_agent_unit = "[Unit]\nDescription=Dictator Hermes Agent HTTP/SSE Gateway (127.0.0.1:8642)\nAfter=network.target dictator-liberated-egress-relay.service dictator-liberated-host-proxy-vsock.service dictator-liberated-hermes-bootstrap.service dictator-liberated-agent-profile-mount.service\nWants=dictator-liberated-host-proxy-vsock.service dictator-liberated-hermes-bootstrap.service dictator-liberated-agent-profile-mount.service\nRequires=dictator-liberated-host-proxy-vsock.service dictator-liberated-egress-relay.service\nConditionPathExists=/opt/dictator-liberated/bin/hermes\n\n[Service]\nType=simple\nUser=dictator-liberated\nGroup=dictator-liberated\nWorkingDirectory=/home/dictator-liberated\nStandardOutput=journal+console\nStandardError=journal+console\nEnvironment=HOME=/home/dictator-liberated\nEnvironment=PATH=/home/dictator-liberated/.local/bin:/opt/dictator-liberated/bin:/usr/local/bin:/usr/bin:/bin\nEnvironmentFile=-/home/dictator-liberated/.hermes/gateway.env\nExecStartPre=/usr/bin/python3 /opt/dictator-liberated/bootstrap/sync_hermes_boot.py\nExecStart=/usr/bin/env bash -c 'set -a; [ -f /home/dictator-liberated/.hermes/gateway.env ] && . /home/dictator-liberated/.hermes/gateway.env; set +a; if /opt/dictator-liberated/bin/hermes gateway --help 2>&1 | grep -qE \"(^|[[:space:]])run([[:space:]]|$)\"; then exec /opt/dictator-liberated/bin/hermes gateway run; else exec /opt/dictator-liberated/bin/hermes gateway; fi'\nRestart=on-failure\nRestartSec=3\nNoNewPrivileges=yes\nCapabilityBoundingSet=\nRestrictAddressFamilies=AF_UNIX AF_INET AF_INET6 AF_NETLINK\nPrivateTmp=true\n\n[Install]\nWantedBy=multi-user.target\n";
    let port_bridge_sh = r#"#!/bin/sh
set -eu
PORT="${1:?port}"
TARGET_HOST="${2:-127.0.0.1}"
TARGET_PORT="${3:-$PORT}"
use_vsock=0
if [ -e /dev/vsock ]; then
  product_ver=""
  if [ -r /sys/class/dmi/id/product_version ]; then
    product_ver=$(cat /sys/class/dmi/id/product_version 2>/dev/null || true)
  fi
  case "$product_ver" in
    dictator-proxy:*)
      use_vsock=0
      ;;
    *)
      if grep -q '^0x0013$' /sys/bus/virtio/devices/*/device 2>/dev/null; then
        use_vsock=1
      fi
      ;;
  esac
fi
if [ "$use_vsock" -eq 1 ]; then
  exec /usr/bin/socat "VSOCK-LISTEN:${PORT},reuseaddr,fork" "TCP:${TARGET_HOST}:${TARGET_PORT}"
fi
GIP=""
for _ in 1 2 3 4 5 6 7 8 9 10; do
  GIP=$(ip -4 -o addr show scope global 2>/dev/null | awk '{print $4}' | cut -d/ -f1 | head -n1 || true)
  [ -n "$GIP" ] && break
  sleep 1
done
[ -n "$GIP" ] || GIP="10.0.2.15"
exec /usr/bin/socat "TCP-LISTEN:${PORT},bind=${GIP},range=10.0.2.2/32,reuseaddr,fork" "TCP:${TARGET_HOST}:${TARGET_PORT}"
"#;
    let gateway_unit = "[Unit]\nDescription=Dictator Guest Hermes Gateway (VSOCK/SLIRP 8642)\nAfter=dictator-liberated-hermes-agent.service network.target\nRequires=dictator-liberated-hermes-agent.service\nConditionPathExists=/opt/dictator-liberated/bin/hermes\n\n[Service]\nType=simple\nUser=dictator-liberated\nGroup=dictator-liberated\nStandardOutput=journal+console\nStandardError=journal+console\nNoNewPrivileges=true\nPrivateTmp=true\nExecStartPre=/usr/bin/env bash -c 'for i in $(seq 1 30); do if [ -s /home/dictator-liberated/.hermes/gateway.env ] && (exec 3<>/dev/tcp/127.0.0.1/8642) 2>/dev/null; then exec 3>&-; exit 0; fi; sleep 0.5; done; exit 0'\nExecStart=/usr/local/bin/dictator-liberated-port-bridge 8642 127.0.0.1 8642\nRestart=always\nRestartSec=2\n\n[Install]\nWantedBy=multi-user.target\n";
    let journald_conf = "[Journal]\nStorage=persistent\nSyncIntervalSec=5s\nSystemMaxUse=64M\n";

    let install_plugin_sh = r#"#!/usr/bin/env bash
set -euo pipefail

slug="${1:-}"
if [ -z "$slug" ]; then
  echo "usage: dictator-liberated-install-plugin <slug>" >&2
  exit 2
fi

case "$slug" in
  whisper)
    exec bash /opt/dictator-liberated/plugins/install_whisper.sh
    ;;
  desktop)
    exec bash /opt/dictator-liberated/plugins/install_desktop.sh
    ;;
  toolbox)
    exec bash /opt/dictator-liberated/plugins/install_toolbox.sh
    ;;
  deep-memory)
    exec bash /opt/dictator-liberated/plugins/install_deep_memory.sh
    ;;
  voice-replies)
    exec bash /opt/dictator-liberated/plugins/install_voice_replies.sh
    ;;
  developer-kit)
    exec bash /opt/dictator-liberated/plugins/install_developer_kit.sh
    ;;
  web-browser)
    exec bash /opt/dictator-liberated/plugins/install_web_browser.sh
    ;;
  file-search)
    exec bash /opt/dictator-liberated/plugins/install_file_search.sh
    ;;
  *)
    echo "unsupported plugin slug: $slug" >&2
    exit 2
    ;;
esac
"#;

    let maint_console_py_b64 = BASE64_STANDARD.encode(maint_console_py.as_bytes());
    let port_bridge_sh_b64 = BASE64_STANDARD.encode(port_bridge_sh.as_bytes());
    let install_plugin_sh_b64 = BASE64_STANDARD.encode(install_plugin_sh.as_bytes());
    let maint_console_unit_b64 = BASE64_STANDARD.encode(maint_console_unit.as_bytes());
    let host_proxy_vsock_b64 = BASE64_STANDARD.encode(EMBEDDED_HOST_PROXY_VSOCK_PY.as_bytes());
    let sync_hermes_boot_b64 = BASE64_STANDARD.encode(EMBEDDED_SYNC_HERMES_BOOT_PY.as_bytes());
    let egress_b64 = BASE64_STANDARD.encode(egress_unit.as_bytes());
    let guardian_b64 = BASE64_STANDARD.encode(guardian_unit.as_bytes());
    let host_proxy_b64 = BASE64_STANDARD.encode(host_proxy_unit.as_bytes());
    let hermes_bootstrap_b64 = BASE64_STANDARD.encode(hermes_bootstrap_unit.as_bytes());
    let hermes_agent_b64 = BASE64_STANDARD.encode(hermes_agent_unit.as_bytes());
    let gateway_b64 = BASE64_STANDARD.encode(gateway_unit.as_bytes());
    let tcp_dns_relay_b64 = BASE64_STANDARD.encode(EMBEDDED_TCP_DNS_RELAY_PY.as_bytes());
    let firewall_b64 = BASE64_STANDARD.encode(firewall_unit.as_bytes());
    let firewall_script_b64 = BASE64_STANDARD.encode(
        include_str!("../../../guest/guardian/egress_firewall.sh").as_bytes(),
    );
    let guardian_daemon_b64 = BASE64_STANDARD.encode(EMBEDDED_GUARDIAN_DAEMON_PY.as_bytes());
    let integrity_watch_b64 = BASE64_STANDARD.encode(EMBEDDED_INTEGRITY_WATCH_PY.as_bytes());
    let journald_conf_b64 = BASE64_STANDARD.encode(journald_conf.as_bytes());

    format!(
        r#"#cloud-config
hostname: dictator-liberated-vm
manage_etc_hosts: true
bootcmd:
  - [ sh, -c, 'systemctl mask systemd-networkd-wait-online.service >/dev/null 2>&1 || true' ]
  - [ sh, -c, 'sgdisk -e /dev/vda >/dev/null 2>&1 || parted -s /dev/vda print >/dev/null 2>&1 || true' ]
growpart:
  mode: auto
  devices: ['/']
  ignore_growroot_disabled: false
resize_rootfs: true
# machine-id: {machine_id}
users:
  - name: dictator-egress
    system: true
    no_create_home: true
    shell: /usr/sbin/nologin
    lock_passwd: true
    sudo: false
  - name: dictator-liberated
    gecos: Dictator Guest Runtime
    shell: /bin/bash
    lock_passwd: true
    sudo: false
write_files:
  - path: /etc/systemd/journald.conf.d/dictator.conf
    encoding: b64
    permissions: '0644'
    content: {journald_conf_b64}
  - path: /opt/dictator-liberated/sources.manifest.json
    encoding: b64
    permissions: '0644'
    content: {manifest_b64}
  - path: /opt/dictator-liberated/bootstrap/install_hermes.sh
    encoding: b64
    permissions: '0755'
    content: {hermes_install_b64}
  - path: /opt/dictator-liberated/bootstrap/hermes_yaml.py
    encoding: b64
    permissions: '0755'
    content: {hermes_yaml_b64}
  - path: /opt/dictator-liberated/bootstrap/mcp_stdio_bridge.py
    encoding: b64
    permissions: '0755'
    content: {mcp_bridge_b64}
  - path: /opt/dictator-liberated/bootstrap/host_proxy_vsock.py
    encoding: b64
    permissions: '0755'
    content: {host_proxy_vsock_b64}
  - path: /opt/dictator-liberated/bootstrap/sync_hermes_boot.py
    encoding: b64
    permissions: '0755'
    content: {sync_hermes_boot_b64}
  - path: /opt/dictator-liberated/bootstrap/maint_console_daemon.py
    encoding: b64
    permissions: '0755'
    content: {maint_console_py_b64}
  - path: /opt/dictator-liberated/guardian/egress_firewall.sh
    encoding: b64
    permissions: '0755'
    content: {firewall_script_b64}
  - path: /opt/dictator-liberated/guardian/tcp_dns_relay.py
    encoding: b64
    permissions: '0755'
    content: {tcp_dns_relay_b64}
  - path: /opt/dictator-liberated/guardian/guardian_daemon.py
    encoding: b64
    permissions: '0755'
    content: {guardian_daemon_b64}
  - path: /opt/dictator-liberated/guardian/integrity_watch.py
    encoding: b64
    permissions: '0755'
    content: {integrity_watch_b64}
  - path: /opt/dictator-liberated/plugins/install_whisper.sh
    encoding: b64
    permissions: '0755'
    content: {whisper_install_b64}
  - path: /opt/dictator-liberated/plugins/whisper_server.py
    encoding: b64
    permissions: '0644'
    content: {whisper_server_b64}
  - path: /opt/dictator-liberated/plugins/install_toolbox.sh
    encoding: b64
    permissions: '0755'
    content: {toolbox_install_b64}
  - path: /opt/dictator-liberated/plugins/install_deep_memory.sh
    encoding: b64
    permissions: '0755'
    content: {deep_memory_install_b64}
  - path: /opt/dictator-liberated/plugins/install_voice_replies.sh
    encoding: b64
    permissions: '0755'
    content: {voice_replies_install_b64}
  - path: /opt/dictator-liberated/plugins/install_developer_kit.sh
    encoding: b64
    permissions: '0755'
    content: {developer_kit_install_b64}
  - path: /opt/dictator-liberated/plugins/install_web_browser.sh
    encoding: b64
    permissions: '0755'
    content: {web_browser_install_b64}
  - path: /opt/dictator-liberated/plugins/install_file_search.sh
    encoding: b64
    permissions: '0755'
    content: {file_search_install_b64}
  - path: /opt/dictator-liberated/plugins/install_desktop.sh
    encoding: b64
    permissions: '0755'
    content: {desktop_install_b64}
  - path: /usr/local/bin/dictator-liberated-port-bridge
    encoding: b64
    permissions: '0755'
    content: {port_bridge_sh_b64}
  - path: /usr/local/bin/dictator-liberated-install-plugin
    encoding: b64
    permissions: '0755'
    content: {install_plugin_sh_b64}
  - path: /etc/systemd/system/dictator-liberated-maint-console.service
    encoding: b64
    permissions: '0644'
    content: {maint_console_unit_b64}
  - path: /etc/systemd/system/dictator-liberated-egress-firewall.service
    encoding: b64
    permissions: '0644'
    content: {firewall_b64}
  - path: /etc/systemd/system/dictator-liberated-egress-relay.service
    encoding: b64
    permissions: '0644'
    content: {egress_b64}
  - path: /etc/systemd/system/dictator-liberated-guardian.service
    encoding: b64
    permissions: '0644'
    content: {guardian_b64}
  - path: /etc/systemd/system/dictator-liberated-host-proxy-vsock.service
    encoding: b64
    permissions: '0644'
    content: {host_proxy_b64}
  - path: /etc/systemd/system/dictator-liberated-hermes-bootstrap.service
    encoding: b64
    permissions: '0644'
    content: {hermes_bootstrap_b64}
  - path: /etc/systemd/system/dictator-liberated-hermes-agent.service
    encoding: b64
    permissions: '0644'
    content: {hermes_agent_b64}
  - path: /etc/systemd/system/dictator-liberated-hermes-gateway.service
    encoding: b64
    permissions: '0644'
    content: {gateway_b64}
runcmd:
  - [ sh, -c, 'systemctl mask systemd-networkd-wait-online.service >/dev/null 2>&1 || true' ]
  - [ sh, -c, 'sgdisk -e /dev/vda >/dev/null 2>&1 || parted -s /dev/vda print >/dev/null 2>&1 || true' ]
  - [ sh, -c, 'if [ -f /etc/default/grub ]; then sed -i "/^GRUB_TERMINAL=/d;/^GRUB_GFXPAYLOAD_LINUX=/d" /etc/default/grub; printf "GRUB_TERMINAL=console\nGRUB_GFXPAYLOAD_LINUX=text\n" >> /etc/default/grub; update-grub >/dev/null 2>&1 || true; fi' ]
  - [ sh, -c, 'mkdir -p /var/log/journal && systemctl restart systemd-journald >/dev/null 2>&1 || true' ]
  - [ mkdir, -p, /opt/dictator-liberated/bootstrap, /opt/dictator-liberated/plugins, /opt/dictator-liberated/guardian, /opt/dictator-liberated/bin, /var/lib/dictator-liberated, /var/lib/dictator-liberated/bg_jobs, /var/lib/dictator-liberated/hermes, /home/dictator-liberated/.hermes ]
  - [ chown, -R, 'dictator-liberated:dictator-liberated', /var/lib/dictator-liberated, /home/dictator-liberated ]
  - [ chmod, '0700', /var/lib/dictator-liberated/hermes ]
  - [ systemctl, daemon-reload ]
  - [ systemctl, enable, --now, dictator-liberated-maint-console.service, dictator-liberated-host-proxy-vsock.service ]
  - [ sh, -c, 'if [ ! -x /opt/dictator-liberated/bin/hermes ]; then if ! /opt/dictator-liberated/bootstrap/install_hermes.sh; then test -f /var/lib/dictator-liberated/bootstrap.failed || touch /var/lib/dictator-liberated/bootstrap.failed; fi; fi' ]
  - [ systemctl, daemon-reload ]
  - [ sh, -c, 'if [ ! -f /var/lib/dictator-liberated/bootstrap.failed ]; then systemctl enable dictator-liberated-hermes-bootstrap.service; fi' ]
  - [ systemctl, enable, --now, dictator-liberated-host-proxy-vsock.service, dictator-liberated-hermes-agent.service, dictator-liberated-hermes-gateway.service ]
"#
    )
}

/// Returns `true` if a disk image at `path` of physical size `len` is valid.
/// Thin QCOW2 overlays are ~196 KiB (well below 16 MiB raw zombie threshold), so QCOW2 images
/// only need >= 4 KiB to be considered valid.
fn is_valid_disk_image(path: &Path, len: u64, min_raw_bytes: u64) -> bool {
    if len == 0 {
        return false;
    }
    if detect_disk_format(path) == "qcow2" {
        len >= 4096
    } else {
        len >= min_raw_bytes
    }
}

/// Acquires an OS-level exclusive open file description lock (`F_OFD_SETLKW`) on a sibling
/// `.vm-disk.lock` file in `target_path`'s parent directory, falling back to `flock(LOCK_EX)`
/// on older kernels. The lock is held for the lifetime of the returned `std::fs::File`.
fn acquire_vm_disk_ofd_lock(target_path: &Path) -> CoreResult<std::fs::File> {
    let lock_dir = target_path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    std::fs::create_dir_all(lock_dir)?;
    let lock_path = lock_dir.join(".vm-disk.lock");

    #[cfg(unix)]
    let file = {
        use std::os::unix::fs::OpenOptionsExt;
        std::fs::OpenOptions::new()
            .create(true)
            .read(true)
            .write(true)
            .mode(0o600)
            .open(&lock_path)?
    };
    #[cfg(not(unix))]
    let file = std::fs::OpenOptions::new()
        .create(true)
        .read(true)
        .write(true)
        .open(&lock_path)?;

    #[cfg(target_os = "linux")]
    {
        use std::os::fd::AsRawFd;

        #[repr(C)]
        struct LinuxFlock {
            l_type: i16,
            l_whence: i16,
            l_start: i64,
            l_len: i64,
            l_pid: i32,
        }

        const F_OFD_SETLKW: i32 = 38;
        const F_WRLCK: i16 = 1;
        const SEEK_SET: i16 = 0;
        const LOCK_EX: i32 = 2;
        const EINTR: i32 = 4;
        const EINVAL: i32 = 22;

        extern "C" {
            fn fcntl(fd: i32, cmd: i32, ...) -> i32;
            fn flock(fd: i32, operation: i32) -> i32;
        }

        let fl = LinuxFlock {
            l_type: F_WRLCK,
            l_whence: SEEK_SET,
            l_start: 0,
            l_len: 0,
            l_pid: 0,
        };
        let fd = file.as_raw_fd();
        loop {
            // SAFETY: `fcntl(F_OFD_SETLKW)` on a valid open fd with properly laid-out `struct flock`.
            let rc = unsafe { fcntl(fd, F_OFD_SETLKW, &raw const fl) };
            if rc == 0 {
                break;
            }
            let err = std::io::Error::last_os_error();
            if err.raw_os_error() == Some(EINTR) {
                continue;
            }
            if err.raw_os_error() == Some(EINVAL) {
                loop {
                    // SAFETY: Fallback `flock(LOCK_EX)` on valid open fd for older kernels.
                    let frc = unsafe { flock(fd, LOCK_EX) };
                    if frc == 0 {
                        break;
                    }
                    let ferr = std::io::Error::last_os_error();
                    if ferr.raw_os_error() == Some(EINTR) {
                        continue;
                    }
                    return Err(ferr.into());
                }
                break;
            }
            return Err(err.into());
        }
    }

    Ok(file)
}

async fn acquire_vm_disk_ofd_lock_async(target_path: &Path) -> CoreResult<std::fs::File> {
    let path = target_path.to_path_buf();
    tokio::task::spawn_blocking(move || acquire_vm_disk_ofd_lock(&path))
        .await
        .map_err(|e| CoreError::Vm(format!("blocking OFD lock acquire failed: {e}")))?
}

/// Runs `qemu-img convert -m 4 -t none -T none -f qcow2 -O raw <src> <dst>`, automatically
/// retrying without `-t none -T none` (keeping `-m 4`) if `O_DIRECT` is rejected (e.g. eCryptfs/tmpfs).
#[allow(dead_code)]
async fn run_qemu_img_convert(qemu_img: &Path, src: &Path, dst: &Path) -> CoreResult<()> {
    let run_once = |direct_io: bool| {
        let mut cmd = tokio::process::Command::new(qemu_img);
        cmd.arg("convert").args(["-m", "4"]);
        if direct_io {
            cmd.args(["-t", "none", "-T", "none"]);
        }
        cmd.args(["-f", "qcow2", "-O", "raw"])
            .arg(src)
            .arg(dst)
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::piped());
        #[cfg(windows)]
        {
            const CREATE_NO_WINDOW: u32 = 0x0800_0000;
            cmd.creation_flags(CREATE_NO_WINDOW);
            if let Some(dir) = qemu_img.parent() {
                cmd.current_dir(dir);
            }
        }
        cmd
    };

    let out = run_once(true)
        .output()
        .await
        .map_err(|e| CoreError::Vm(format!("failed to invoke qemu-img convert: {e}")))?;
    if out.status.success() {
        return Ok(());
    }
    let first_stderr = String::from_utf8_lossy(&out.stderr);
    tracing::warn!(
        status = %out.status,
        stderr = %first_stderr.trim(),
        "qemu-img convert with O_DIRECT (-t none -T none) failed; retrying with buffered I/O (-m 4)"
    );
    let _ = tokio::fs::remove_file(dst).await;

    let retry = run_once(false)
        .output()
        .await
        .map_err(|e| CoreError::Vm(format!("failed to invoke qemu-img convert retry: {e}")))?;
    if retry.status.success() {
        return Ok(());
    }
    let _ = tokio::fs::remove_file(dst).await;
    let stderr = String::from_utf8_lossy(&retry.stderr);
    Err(CoreError::Vm(format!(
        "qemu-img convert failed ({}): {}",
        retry.status,
        stderr.trim()
    )))
}

/// Creates a thin QCOW2 overlay `working_path` backed by `base_path` with virtual size `disk_gb` GiB,
/// writing into a sibling temporary file and atomically renaming into place.
async fn create_qcow2_overlay(
    qemu_img: &Path,
    base_path: &Path,
    working_path: &Path,
    disk_gb: u32,
) -> CoreResult<()> {
    let abs_base = tokio::fs::canonicalize(base_path)
        .await
        .unwrap_or_else(|_| base_path.to_path_buf());
    let size_arg = format!("{}G", disk_gb.max(16));
    let tmp_working = working_path.with_extension(format!("qcow2.tmp.{}", std::process::id()));
    let _ = tokio::fs::remove_file(&tmp_working).await;

    let mut cmd = tokio::process::Command::new(qemu_img);
    cmd.args(["create", "-f", "qcow2", "-F", "qcow2", "-b"])
        .arg(&abs_base)
        .arg(&tmp_working)
        .arg(&size_arg)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::piped());
    let out = cmd
        .output()
        .await
        .map_err(|e| CoreError::Vm(format!("failed to invoke qemu-img create: {e}")))?;
    if !out.status.success() {
        let _ = tokio::fs::remove_file(&tmp_working).await;
        let stderr = String::from_utf8_lossy(&out.stderr);
        return Err(CoreError::Vm(format!(
            "qemu-img create overlay failed ({}): {}",
            out.status,
            stderr.trim()
        )));
    }
    tokio::fs::rename(&tmp_working, working_path).await?;
    tracing::info!(
        base = %abs_base.display(),
        working = %working_path.display(),
        virtual_size = %size_arg,
        "Created thin QCOW2 overlay working disk"
    );
    Ok(())
}

async fn qemu_img_virtual_size_bytes(qemu_img: &Path, path: &Path) -> Option<u64> {
    let out = tokio::process::Command::new(qemu_img)
        .args(["info", "--output=json"])
        .arg(path)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::null())
        .output()
        .await
        .ok()?;
    if !out.status.success() {
        return None;
    }
    let json: serde_json::Value = serde_json::from_slice(&out.stdout).ok()?;
    json.get("virtual-size").and_then(|v| v.as_u64())
}

fn find_qemu_img_in_path() -> Option<PathBuf> {
    let path_var = std::env::var_os("PATH")?;
    for dir in std::env::split_paths(&path_var) {
        let candidate = dir.join("qemu-img");
        if candidate.is_file() {
            return Some(candidate);
        }
    }
    None
}

async fn ensure_disk_min_size_gb(path: &Path, disk_gb: u32) -> CoreResult<bool> {
    let target_gb = disk_gb.max(16);
    let target_bytes = u64::from(target_gb) * 1024 * 1024 * 1024;
    if detect_disk_format(path) == "qcow2" {
        // NEVER call `File::set_len` on a QCOW2 image (would corrupt it or trigger 16 GiB eCryptfs zero-fill).
        let Some(qemu_img) = find_qemu_img_in_path() else {
            return Ok(false);
        };
        if let Some(vsize) = qemu_img_virtual_size_bytes(&qemu_img, path).await {
            if vsize >= target_bytes {
                return Ok(false);
            }
        } else {
            return Ok(false);
        }
        let size_arg = format!("{target_gb}G");
        let out = tokio::process::Command::new(&qemu_img)
            .args(["resize", "-f", "qcow2"])
            .arg(path)
            .arg(&size_arg)
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::piped())
            .output()
            .await
            .map_err(|e| CoreError::Vm(format!("failed to invoke qemu-img resize: {e}")))?;
        if !out.status.success() {
            let stderr = String::from_utf8_lossy(&out.stderr);
            return Err(CoreError::Vm(format!(
                "qemu-img resize failed ({}): {}",
                out.status,
                stderr.trim()
            )));
        }
        return Ok(true);
    }

    let path = path.to_path_buf();
    tokio::task::spawn_blocking(move || -> CoreResult<bool> {
        let meta = std::fs::metadata(&path)?;
        if meta.len() >= target_bytes {
            return Ok(false);
        }
        let file = std::fs::OpenOptions::new().write(true).open(&path)?;
        file.set_len(target_bytes)?;
        Ok(true)
    })
    .await
    .map_err(|e| CoreError::Vm(format!("blocking disk resize failed: {e}")))?
}

async fn is_zstd_file(path: &Path) -> bool {
    let Ok(mut file) = tokio::fs::File::open(path).await else {
        return false;
    };
    let mut magic = [0_u8; 4];
    file.read_exact(&mut magic).await.is_ok() && magic == [0x28, 0xB5, 0x2F, 0xFD]
}

#[cfg(test)]
mod tests {
    use super::*;
    use async_trait::async_trait;
    use dictator_liberated_platform_common::{
        MockPlatformBundle, PlatformError, PlatformResult, PlatformServices, VmExitStatus,
        VsockListener, VsockStream,
    };
    use dictator_liberated_telegram::{BotFatherConfig, BotFatherTransport, TelegramTransport};
    use std::sync::atomic::{AtomicUsize, Ordering};
    use tempfile::TempDir;

    struct ScriptedReadinessVmDriver {
        fail_connects: AtomicUsize,
    }

    struct ScriptedVmInstance {
        fail_connect: bool,
    }

    #[async_trait]
    impl VmInstance for ScriptedVmInstance {
        fn id(&self) -> Uuid {
            Uuid::new_v4()
        }
        async fn state(&self) -> VmState {
            VmState::Running
        }
        async fn graceful_shutdown(&self, _timeout: Duration) -> PlatformResult<VmExitStatus> {
            Ok(VmExitStatus {
                code: Some(0),
                clean: true,
                summary: "stopped".into(),
            })
        }
        async fn force_kill(&self) -> PlatformResult<()> {
            Ok(())
        }
        async fn set_balloon_mb(&self, _target_mb: u64) -> PlatformResult<()> {
            Ok(())
        }
        async fn connect_vsock(&self, _port: u32) -> PlatformResult<Box<dyn VsockStream>> {
            if self.fail_connect {
                return Err(PlatformError::Other("guest gateway not ready yet".into()));
            }
            let (client, _server) = tokio::io::duplex(64);
            Ok(Box::new(client))
        }
        async fn listen_vsock(&self, _port: u32) -> PlatformResult<Box<dyn VsockListener>> {
            Err(PlatformError::Other("unused".into()))
        }
    }

    #[async_trait]
    impl VmDriver for ScriptedReadinessVmDriver {
        async fn create_vm(&self, _spec: VmBootSpec) -> PlatformResult<Box<dyn VmInstance>> {
            let remaining = self.fail_connects.load(Ordering::SeqCst);
            let fail = if remaining > 0 {
                self.fail_connects.fetch_sub(1, Ordering::SeqCst);
                true
            } else {
                false
            };
            Ok(Box::new(ScriptedVmInstance { fail_connect: fail }))
        }
    }

    #[tokio::test]
    async fn readiness_timeout_preserves_booting_marker_and_triggers_crash_loop_recovery() {
        let dir = TempDir::new().unwrap();
        let roots = StorageRoots::resolve_with_env(dir.path(), None, |_| None);
        let bundle = Arc::new(MockPlatformBundle::new());
        let persistence = Arc::new(PersistenceManager::new(bundle.atomic_fs()));
        let storage_mgr = Arc::new(StorageMigrationManager::new(
            persistence.clone(),
            bundle.fs_inspector(),
        ));
        let telegram: Arc<dyn TelegramTransport> = Arc::new(BotFatherTransport::new(
            BotFatherConfig::default(),
            bundle.secret_vault(),
            Some(bundle.http_client()),
        ));
        let golden_acq = Arc::new(GoldenAcquisitionService::new(
            persistence.clone(),
            bundle.http_client(),
            telegram,
        ));
        let incidents = Arc::new(IncidentTracker::new(
            roots.incidents_path(),
            persistence.clone(),
        ));
        let journal = Arc::new(ActivityJournal::new(
            roots.activity_log_path(),
            roots.activity_log_backup_path(),
        ));
        let driver = Arc::new(ScriptedReadinessVmDriver {
            fail_connects: AtomicUsize::new(2),
        });
        let vm_mgr = VmLifecycleManager::new(
            driver,
            bundle.fs_inspector(),
            bundle.process_power(),
            bundle.network_telemetry(),
            bundle.http_client(),
            persistence.clone(),
            storage_mgr.clone(),
            golden_acq,
            incidents.clone(),
            journal,
        )
        .with_archive_iso(bundle.archive_iso())
        .with_readiness_timeouts(Duration::from_millis(15), Duration::from_millis(5));

        let mut cfg = HarnessConfig::default();
        vm_mgr
            .provision(&roots, &mut cfg, None, false)
            .await
            .unwrap();
        persistence
            .write_bytes_atomic(&roots.working_disk_path(), b"BROKEN-DISK")
            .await
            .unwrap();
        persistence
            .save_json_atomic(&roots.session_map_path(), &serde_json::json!({"c1": "s1"}))
            .await
            .unwrap();

        // Attempt 1 times out on guest readiness -> BootMarker::Failed { attempt: 1, kept_working_disk: true } written (never left Booting)
        assert!(vm_mgr.start_vm(&roots, &mut cfg, false).await.is_err());
        assert_eq!(vm_mgr.phase().await, VmPhase::Failed);
        let m1: BootMarker = persistence
            .load_json_resilient(&roots.boot_marker_path(), false)
            .await
            .unwrap()
            .value;
        assert_eq!(
            m1,
            BootMarker::Failed {
                attempt: 1,
                kept_working_disk: true,
            }
        );

        // Attempt 2 times out on guest readiness -> BootMarker::Failed { attempt: 2, kept_working_disk: true } written
        assert!(vm_mgr.start_vm(&roots, &mut cfg, false).await.is_err());
        assert_eq!(vm_mgr.phase().await, VmPhase::Failed);
        let m2: BootMarker = persistence
            .load_json_resilient(&roots.boot_marker_path(), false)
            .await
            .unwrap()
            .value;
        assert_eq!(
            m2,
            BootMarker::Failed {
                attempt: 2,
                kept_working_disk: true,
            }
        );

        // Attempt 3 observes attempt >= 2 -> rotates working disk, wipes session_map, and boots Ready
        vm_mgr.start_vm(&roots, &mut cfg, false).await.unwrap();
        assert_eq!(vm_mgr.phase().await, VmPhase::Ready);
        assert!(!roots.session_map_path().exists());
        assert_eq!(
            storage_mgr
                .list_prereset_copies(&roots)
                .await
                .unwrap()
                .len(),
            1
        );
        assert!(incidents
            .list()
            .await
            .unwrap()
            .iter()
            .any(|i| i.title == "Boot crash-loop recovery"));
    }

    #[test]
    fn parse_sha512sums_entry_handles_standard_and_rejects_malformed() {
        let valid_hash = "a".repeat(128);
        let body = format!(
            "# Debian 13 cloud image sums\n\
             {valid_hash}  debian-13-genericcloud-amd64.raw\n\
             shortdigest  bad.raw\n"
        );
        let parsed = parse_sha512sums_entry(&body, "debian-13-genericcloud-amd64.raw").unwrap();
        assert_eq!(parsed, valid_hash);
        assert!(parse_sha512sums_entry(&body, "bad.raw").is_err());
        assert!(parse_sha512sums_entry(&body, "missing.raw").is_err());
    }

    #[tokio::test]
    async fn verify_file_sha512_detects_matching_and_tampered_images() {
        let dir = tempfile::tempdir().unwrap();
        let img = dir.path().join("test.raw");
        let payload = b"debian-13-verified-raw-disk-content";
        tokio::fs::write(&img, payload).await.unwrap();
        let expected = hex::encode(Sha512::digest(payload));

        assert!(verify_file_sha512(&img, &expected).await.unwrap());
        assert!(!verify_file_sha512(&img, &"0".repeat(128)).await.unwrap());
    }

    #[test]
    fn build_nocloud_user_data_embeds_manifest_plugins_and_units() {
        let id = Uuid::new_v4();
        let user_data = build_nocloud_user_data(id);
        let meta_data = format!("instance-id: {id}\nlocal-hostname: dictator-liberated-vm\n");
        assert!(validate_nocloud_seed(&user_data, &meta_data));
        assert!(user_data.contains("name: dictator-liberated"));
        assert!(!user_data.contains("package_update:"));
        assert!(!user_data.contains("\npackages:"));
        assert!(user_data.contains("/opt/dictator-liberated/sources.manifest.json"));
        assert!(user_data.contains("/opt/dictator-liberated/bootstrap/install_hermes.sh"));
        assert!(user_data.contains("/opt/dictator-liberated/bootstrap/hermes_yaml.py"));
        assert!(user_data.contains("/opt/dictator-liberated/bootstrap/mcp_stdio_bridge.py"));
        assert!(user_data.contains("/opt/dictator-liberated/bootstrap/host_proxy_vsock.py"));
        assert!(user_data.contains("/opt/dictator-liberated/bootstrap/sync_hermes_boot.py"));
        assert!(user_data.contains("/opt/dictator-liberated/bootstrap/maint_console_daemon.py"));
        assert!(user_data.contains("dictator-liberated-maint-console.service"));
        assert!(user_data.contains("if [ ! -x /opt/dictator-liberated/bin/hermes ]; then if ! /opt/dictator-liberated/bootstrap/install_hermes.sh; then test -f /var/lib/dictator-liberated/bootstrap.failed || touch /var/lib/dictator-liberated/bootstrap.failed; fi; fi"));
        assert!(user_data.contains("/opt/dictator-liberated/guardian/tcp_dns_relay.py"));
        assert!(user_data.contains("/opt/dictator-liberated/guardian/guardian_daemon.py"));
        assert!(user_data.contains("/opt/dictator-liberated/guardian/integrity_watch.py"));
        assert!(user_data.contains("/etc/systemd/journald.conf.d/dictator.conf"));
        assert!(user_data.contains("systemctl mask systemd-networkd-wait-online.service"));
        assert!(user_data.contains("sgdisk -e /dev/vda"));
        assert!(user_data.contains("GRUB_TERMINAL=console"));
        assert!(user_data.contains("/opt/dictator-liberated/plugins/install_whisper.sh"));
        assert!(user_data.contains("/opt/dictator-liberated/plugins/whisper_server.py"));
        assert!(user_data.contains("/usr/local/bin/dictator-liberated-install-plugin"));
        let install_plugin_script = {
            let after = user_data.split("/usr/local/bin/dictator-liberated-install-plugin").nth(1).unwrap();
            let b64_line = after
                .lines()
                .find(|l| l.trim_start().starts_with("content:"))
                .unwrap();
            let raw = b64_line.split("content:").nth(1).unwrap().trim();
            String::from_utf8(BASE64_STANDARD.decode(raw).unwrap()).unwrap()
        };
        for slug in [
            "toolbox",
            "deep-memory",
            "voice-replies",
            "developer-kit",
            "web-browser",
            "file-search",
        ] {
            assert!(
                install_plugin_script.contains(&format!("{slug})")),
                "missing plugin slug handler for {slug}"
            );
        }
        assert!(user_data.contains("dictator-liberated-egress-relay.service"));
        assert!(user_data.contains("dictator-liberated-guardian.service"));
        assert!(user_data.contains("dictator-liberated-host-proxy-vsock.service"));
        assert!(user_data.contains("dictator-liberated-hermes-agent.service"));
        assert!(user_data.contains("dictator-liberated-hermes-gateway.service"));

        let extract_b64 = |path_marker: &str| -> String {
            let after = user_data.split(path_marker).nth(1).unwrap();
            let b64_line = after
                .lines()
                .find(|l| l.trim_start().starts_with("content:"))
                .unwrap();
            let raw = b64_line.split("content:").nth(1).unwrap().trim();
            String::from_utf8(BASE64_STANDARD.decode(raw).unwrap()).unwrap()
        };
        let proxy_unit = extract_b64("/etc/systemd/system/dictator-liberated-host-proxy-vsock.service");
        assert!(proxy_unit.contains("AmbientCapabilities=CAP_NET_BIND_SERVICE"));
        assert!(proxy_unit.contains("CapabilityBoundingSet=CAP_NET_BIND_SERVICE"));
        assert!(proxy_unit.contains("ExecStartPre=+/bin/sh -c "));
        assert!(proxy_unit.contains("/sys/class/dmi/id/board_serial"));
        assert!(proxy_unit.contains("/opt/dictator-liberated/bootstrap/host_proxy_vsock.py"));

        let hermes_unit = extract_b64("/etc/systemd/system/dictator-liberated-hermes-agent.service");
        assert!(hermes_unit.contains("NoNewPrivileges=yes"));
        assert!(hermes_unit.contains("CapabilityBoundingSet=\n"));
        assert!(hermes_unit.contains("Requires=dictator-liberated-host-proxy-vsock.service dictator-liberated-egress-relay.service"));
        let firewall = extract_b64("/opt/dictator-liberated/guardian/egress_firewall.sh");
        assert!(firewall.contains("ip6 daddr ::1 return"));
        assert!(firewall.contains("type filter hook output priority 0; policy drop;"));
        assert!(firewall.contains("ct status dnat ip daddr 127.0.0.1 tcp dport ${tcp_port} accept"));
        assert!(firewall.contains("ct status dnat ip daddr 127.0.0.1 udp dport ${dns_port} accept"));

        assert!(hermes_unit.contains("ExecStartPre=/usr/bin/python3 /opt/dictator-liberated/bootstrap/sync_hermes_boot.py"));
        assert!(hermes_unit.contains(". /home/dictator-liberated/.hermes/gateway.env"));
        assert!(hermes_unit.contains("hermes gateway run"));
        let unit_section = hermes_unit.split("[Service]").next().unwrap();
        assert!(
            unit_section.contains("ConditionPathExists=/opt/dictator-liberated/bin/hermes"),
            "ConditionPathExists must live in [Unit], not [Service]"
        );

        let installer = extract_b64("/opt/dictator-liberated/bootstrap/install_hermes.sh");
        assert!(installer.contains("for package in socat curl git ca-certificates libatomic1 nftables xz-utils unzip python3 sqlite3 zstd e2fsprogs"));
        assert!(installer.contains("APT::Update::Error-Mode=any"));
        let bootstrap_unit = extract_b64("/etc/systemd/system/dictator-liberated-hermes-bootstrap.service");
        assert!(bootstrap_unit.contains("ConditionPathExists=!/opt/dictator-liberated/bin/hermes"));
        assert!(bootstrap_unit.contains("ConditionPathExists=!/var/lib/dictator-liberated/bootstrap.failed"));
        assert!(bootstrap_unit.contains("/opt/dictator-liberated/bootstrap/install_hermes.sh"));
        assert!(bootstrap_unit.contains("After=network.target"));
        assert!(!bootstrap_unit.contains("network-online.target"));

        for unit_path in [
            "/etc/systemd/system/dictator-liberated-egress-relay.service",
            "/etc/systemd/system/dictator-liberated-guardian.service",
            "/etc/systemd/system/dictator-liberated-host-proxy-vsock.service",
            "/etc/systemd/system/dictator-liberated-hermes-bootstrap.service",
            "/etc/systemd/system/dictator-liberated-hermes-agent.service",
            "/etc/systemd/system/dictator-liberated-hermes-gateway.service",
        ] {
            let unit_text = extract_b64(unit_path);
            assert!(
                !unit_text.contains("network-online.target"),
                "{unit_path} must not depend on network-online.target"
            );
            assert!(
                unit_text.contains("network.target"),
                "{unit_path} must order after network.target"
            );
        }

        let gw_unit = extract_b64("/etc/systemd/system/dictator-liberated-hermes-gateway.service");
        assert!(gw_unit.contains("ExecStartPre="));
        assert!(gw_unit.contains("/dev/tcp/127.0.0.1/8642"));
        assert!(gw_unit.contains("gateway.env"));

        let journald_text = extract_b64("/etc/systemd/journald.conf.d/dictator.conf");
        assert!(journald_text.contains("Storage=persistent"));
        assert!(journald_text.contains("SyncIntervalSec=5s"));
        assert!(journald_text.contains("SystemMaxUse=64M"));

        let relay_py = extract_b64("/opt/dictator-liberated/guardian/tcp_dns_relay.py");
        assert!(!relay_py.trim().is_empty());
        let guardian_py = extract_b64("/opt/dictator-liberated/guardian/guardian_daemon.py");
        assert!(!guardian_py.trim().is_empty());
        let integrity_py = extract_b64("/opt/dictator-liberated/guardian/integrity_watch.py");
        assert!(!integrity_py.trim().is_empty());

        let sync_script = extract_b64("/opt/dictator-liberated/bootstrap/sync_hermes_boot.py");
        assert!(sync_script.contains("/harness/boot/hermes-config"));
        assert!(sync_script.contains("/var/lib/dictator-liberated/hermes"));
        assert!(user_data.contains("/var/lib/dictator-liberated/hermes"));
        assert!(user_data.contains("[ chmod, '0700', /var/lib/dictator-liberated/hermes ]"));
        assert!(installer.contains("HERMES_STATE_DIR=\"${DICTATOR_LIBERATED_HERMES_STATE_DIR:-/var/lib/dictator-liberated/hermes}\""));
        assert!(!installer.contains("chown dictator-liberated:dictator-liberated \"${SYNC_HERMES_BOOT_PY}.tmp\""));
        assert!(installer.contains("chown root:root \"${SYNC_HERMES_BOOT_PY}.tmp\""));
        let embedded_marker = "cat > \"${SYNC_HERMES_BOOT_PY}.tmp\" <<'PY'\n";
        let after_sync_heredoc = installer
            .split(embedded_marker)
            .nth(1)
            .expect("install_hermes.sh must embed sync_hermes_boot.py");
        let inline_sync_script = after_sync_heredoc
            .split("\nPY\n")
            .next()
            .expect("sync_hermes_boot.py heredoc must terminate with PY");
        assert_eq!(
            format!("{inline_sync_script}\n"),
            EMBEDDED_SYNC_HERMES_BOOT_PY,
            "install_hermes.sh inline sync_hermes_boot.py must match guest/bootstrap/sync_hermes_boot.py"
        );
        let host_proxy_script = extract_b64("/opt/dictator-liberated/bootstrap/host_proxy_vsock.py");
        assert!(host_proxy_script.contains("DICTATOR-SLIRP-AUTH "));
        let host_proxy_marker = "cat > \"${HOST_PROXY_VSOCK_PY}.tmp\" <<'PY'\n";
        let after_proxy_heredoc = installer
            .split(host_proxy_marker)
            .nth(1)
            .expect("install_hermes.sh must embed host_proxy_vsock.py");
        let inline_proxy_script = after_proxy_heredoc
            .split("\nPY\n")
            .next()
            .expect("host_proxy_vsock.py heredoc must terminate with PY");
        assert_eq!(
            format!("{inline_proxy_script}\n"),
            EMBEDDED_HOST_PROXY_VSOCK_PY,
            "install_hermes.sh inline host_proxy_vsock.py must match guest/bootstrap/host_proxy_vsock.py"
        );
        for plugin_script in [
            "/opt/dictator-liberated/plugins/install_toolbox.sh",
            "/opt/dictator-liberated/plugins/install_deep_memory.sh",
            "/opt/dictator-liberated/plugins/install_voice_replies.sh",
            "/opt/dictator-liberated/plugins/install_developer_kit.sh",
            "/opt/dictator-liberated/plugins/install_web_browser.sh",
            "/opt/dictator-liberated/plugins/install_file_search.sh",
            "/opt/dictator-liberated/plugins/install_desktop.sh",
        ] {
            assert!(
                user_data.contains(plugin_script),
                "missing embedded plugin script {plugin_script}"
            );
        }

        let maint_daemon = extract_b64("/opt/dictator-liberated/bootstrap/maint_console_daemon.py");
        assert!(maint_daemon.contains("# DICTATOR_MAINT_V2_PERSIST_BG"));
        assert!(maint_daemon.contains("/sys/class/dmi/id/chassis_serial"));
        assert!(maint_daemon.contains("hmac.compare_digest"));
        assert!(maint_daemon.contains("auth_token"));
        assert!(maint_daemon.contains("/var/lib/dictator-liberated/bg_jobs"));
        assert!(maint_daemon.contains("/run/dictator-liberated-maint"));
        assert!(maint_daemon.contains("_load_all_persisted_jobs"));
        assert!(maint_daemon.contains("bg_status"));
        assert!(maint_daemon.contains("os.kill(pid, 0)"));
        assert!(maint_daemon.contains("FINISHED_JOB_TTL_SECS"));
        assert!(maint_daemon.contains("_write_all"));
        assert!(maint_daemon.contains("req_id"));
        assert!(maint_daemon.contains("start_bg"));
        assert!(maint_daemon.contains("poll_bg"));
        assert!(maint_daemon.contains("kill_bg"));

        let maint_unit = extract_b64("/etc/systemd/system/dictator-liberated-maint-console.service");
        assert!(maint_unit.contains("KillMode=process"));

        let port_bridge = extract_b64("/usr/local/bin/dictator-liberated-port-bridge");
        assert!(port_bridge.contains("dictator-proxy:*"));
        assert!(port_bridge.contains("0x0013"));
        assert!(port_bridge.contains("TCP-LISTEN:${PORT},bind=${GIP},range=10.0.2.2/32"));
    }

    #[test]
    fn detect_disk_format_and_valid_disk_image_handle_qcow2_and_raw() {
        let dir = TempDir::new().unwrap();
        let missing = dir.path().join("missing.img");
        assert_eq!(detect_disk_format(&missing), "raw");

        let qcow = dir.path().join("overlay.img");
        let mut qcow_bytes = vec![0u8; 8192];
        qcow_bytes[..4].copy_from_slice(b"QFI\xfb");
        std::fs::write(&qcow, &qcow_bytes).unwrap();
        assert_eq!(detect_disk_format(&qcow), "qcow2");
        assert!(is_valid_disk_image(&qcow, 8192, 16 * 1024 * 1024));

        let raw = dir.path().join("raw.img");
        std::fs::write(&raw, b"\xeb\x63\x90\x00RAW").unwrap();
        assert_eq!(detect_disk_format(&raw), "raw");
        assert!(!is_valid_disk_image(&raw, 8192, 16 * 1024 * 1024));
        assert!(is_valid_disk_image(&raw, 32 * 1024 * 1024, 16 * 1024 * 1024));
    }

    #[test]
    fn strip_ansi_and_boot_stage_inference_clean_guest_console() {
        let cleaned = strip_ansi_escapes("[ \x1b[0;32m  OK  \x1b[0m] Started \x1b[0;1;39mdictator-liberated-hermes-agent.service\x1b[0m.\r");
        assert!(cleaned.contains("Started dictator-liberated-hermes-agent.service"));
        assert!(!cleaned.contains('\x1b'));

        let cr = strip_ansi_escapes("(Reading database ... 5%\r(Reading database ... 100%");
        assert_eq!(cr, "(Reading database ... 100%");

        let (lbl1, pct1) = infer_boot_stage_from_line("Linux version 6.12.0", 10).unwrap();
        assert_eq!(pct1, 22);
        assert!(lbl1.contains("Debian"));
        let (_, pct2) =
            infer_boot_stage_from_line("[dictator-liberated-boot] [3/6] Downloading Hermes Agent installer", pct1)
                .unwrap();
        assert_eq!(pct2, 62);
        // Never regresses backward
        assert!(infer_boot_stage_from_line("Linux version 6.12.0", pct2).is_none());
    }

    #[tokio::test]
    async fn doctor_workspace_hydrates_existing_disks_repairs_failed_first_boot_and_detects_part() {
        let dir = TempDir::new().unwrap();
        let roots = StorageRoots::resolve_with_env(dir.path(), None, |_| None);
        let bundle = Arc::new(MockPlatformBundle::new());
        let persistence = Arc::new(PersistenceManager::new(bundle.atomic_fs()));
        let storage_mgr = Arc::new(StorageMigrationManager::new(
            persistence.clone(),
            bundle.fs_inspector(),
        ));
        let telegram: Arc<dyn TelegramTransport> = Arc::new(BotFatherTransport::new(
            BotFatherConfig::default(),
            bundle.secret_vault(),
            Some(bundle.http_client()),
        ));
        let golden_acq = Arc::new(GoldenAcquisitionService::new(
            persistence.clone(),
            bundle.http_client(),
            telegram,
        ));
        let incidents = Arc::new(IncidentTracker::new(
            roots.incidents_path(),
            persistence.clone(),
        ));
        let journal = Arc::new(ActivityJournal::new(
            roots.activity_log_path(),
            roots.activity_log_backup_path(),
        ));
        let driver = Arc::new(ScriptedReadinessVmDriver {
            fail_connects: AtomicUsize::new(0),
        });
        let vm_mgr = VmLifecycleManager::new(
            driver,
            bundle.fs_inspector(),
            bundle.process_power(),
            bundle.network_telemetry(),
            bundle.http_client(),
            persistence.clone(),
            storage_mgr,
            golden_acq,
            incidents,
            journal,
        )
        .with_archive_iso(bundle.archive_iso());

        // 1. Partial download detected while NotProvisioned
        persistence.ensure_dir_0700(&roots.cache_dir()).await.unwrap();
        tokio::fs::write(
            roots.cache_dir().join("debian-13-genericcloud-amd64.qcow2.part"),
            vec![0u8; 2 * 1024 * 1024],
        )
        .await
        .unwrap();
        let part_logs = vm_mgr.doctor_workspace(&roots, 16).await;
        assert_eq!(vm_mgr.phase().await, VmPhase::NotProvisioned);
        assert!(part_logs.iter().any(|l| l.contains("partial workspace download")));

        // 2. Existing base.img + ANSI-colored failed first boot (no bootstrap.ready) -> repairs working.img & sets Stopped
        persistence.ensure_dir_0700(&roots.vm_dir()).await.unwrap();
        tokio::fs::write(roots.base_disk_path(), b"BASE-DISK-DATA").await.unwrap();
        tokio::fs::write(roots.working_disk_path(), b"STALE-WORKING").await.unwrap();
        tokio::fs::write(
            roots.console_log_path(),
            "[ \x1b[0;1;31mFAILED\x1b[0m] Failed to start \x1b[0;1;39mcloud-final.service\x1b[0m - Cloud-init: Final Stage.\n",
        )
        .await
        .unwrap();
        let repair_logs = vm_mgr.doctor_workspace(&roots, 16).await;
        assert_eq!(vm_mgr.phase().await, VmPhase::Stopped);
        assert!(repair_logs.iter().any(|l| l.contains("no re-download needed")));
        let restored = tokio::fs::read(roots.working_disk_path()).await.unwrap();
        assert_eq!(restored, b"BASE-DISK-DATA");
        assert!(!roots.console_log_path().exists());

        // 3. Once bootstrap.ready exists, clean stop + console.log does NOT wipe working.img
        tokio::fs::write(roots.vm_dir().join("bootstrap.ready"), b"ready\n")
            .await
            .unwrap();
        tokio::fs::write(roots.working_disk_path(), b"USER-WORKSPACE-DATA")
            .await
            .unwrap();
        tokio::fs::write(roots.console_log_path(), "Clean previous boot log\n")
            .await
            .unwrap();
        let clean_logs = vm_mgr.doctor_workspace(&roots, 16).await;
        assert_eq!(vm_mgr.phase().await, VmPhase::Stopped);
        assert!(!clean_logs.iter().any(|l| l.contains("refreshed working.img")));
        assert_eq!(
            tokio::fs::read(roots.working_disk_path()).await.unwrap(),
            b"USER-WORKSPACE-DATA"
        );
    }

    #[tokio::test]
    async fn vm_lifecycle_connect_and_listen_vsock_require_running_instance() {
        let dir = TempDir::new().unwrap();
        let roots = StorageRoots::resolve_with_env(dir.path(), None, |_| None);
        let bundle = Arc::new(MockPlatformBundle::new());
        let persistence = Arc::new(PersistenceManager::new(bundle.atomic_fs()));
        let storage_mgr = Arc::new(StorageMigrationManager::new(
            persistence.clone(),
            bundle.fs_inspector(),
        ));
        let telegram: Arc<dyn TelegramTransport> = Arc::new(BotFatherTransport::new(
            BotFatherConfig::default(),
            bundle.secret_vault(),
            Some(bundle.http_client()),
        ));
        let golden_acq = Arc::new(GoldenAcquisitionService::new(
            persistence.clone(),
            bundle.http_client(),
            telegram,
        ));
        let incidents = Arc::new(IncidentTracker::new(
            roots.incidents_path(),
            persistence.clone(),
        ));
        let journal = Arc::new(ActivityJournal::new(
            roots.activity_log_path(),
            roots.activity_log_backup_path(),
        ));
        let driver = Arc::new(ScriptedReadinessVmDriver {
            fail_connects: AtomicUsize::new(0),
        });
        let vm_mgr = VmLifecycleManager::new(
            driver,
            bundle.fs_inspector(),
            bundle.process_power(),
            bundle.network_telemetry(),
            bundle.http_client(),
            persistence,
            storage_mgr,
            golden_acq,
            incidents,
            journal,
        )
        .with_archive_iso(bundle.archive_iso())
        .with_readiness_timeouts(Duration::from_millis(15), Duration::from_millis(5));

        assert!(matches!(
            vm_mgr.connect_vsock(8642).await,
            Err(CoreError::Vm(ref msg)) if msg.contains("not running")
        ));
        assert!(matches!(
            vm_mgr.listen_vsock(8080).await,
            Err(CoreError::Vm(ref msg)) if msg.contains("not running")
        ));

        let mut cfg = HarnessConfig::default();
        vm_mgr
            .provision(&roots, &mut cfg, None, false)
            .await
            .unwrap();
        vm_mgr.start_vm(&roots, &mut cfg, false).await.unwrap();
        assert!(vm_mgr.connect_vsock(8642).await.is_ok());
    }

    #[tokio::test]
    async fn setup_pause_and_resume_preserves_clean_phase_and_completes() {
        let dir = tempfile::TempDir::new().unwrap();
        let roots = StorageRoots::resolve(dir.path(), None);
        let bundle = Arc::new(MockPlatformBundle::new());
        let persistence = Arc::new(PersistenceManager::new(bundle.atomic_fs()));
        let storage_mgr = Arc::new(StorageMigrationManager::new(
            persistence.clone(),
            bundle.fs_inspector(),
        ));
        let telegram: Arc<dyn TelegramTransport> = Arc::new(BotFatherTransport::new(
            BotFatherConfig::default(),
            bundle.secret_vault(),
            Some(bundle.http_client()),
        ));
        let golden_acq = Arc::new(GoldenAcquisitionService::new(
            persistence.clone(),
            bundle.http_client(),
            telegram,
        ));
        let incidents = Arc::new(IncidentTracker::new(
            roots.incidents_path(),
            persistence.clone(),
        ));
        let journal = Arc::new(ActivityJournal::new(
            roots.activity_log_path(),
            roots.activity_log_backup_path(),
        ));
        let driver = Arc::new(ScriptedReadinessVmDriver {
            fail_connects: AtomicUsize::new(0),
        });
        let vm_mgr = VmLifecycleManager::new(
            driver,
            bundle.fs_inspector(),
            bundle.process_power(),
            bundle.network_telemetry(),
            bundle.http_client(),
            persistence,
            storage_mgr,
            golden_acq,
            incidents,
            journal,
        )
        .with_archive_iso(bundle.archive_iso());

        let mut cfg = HarnessConfig::default();
        vm_mgr.set_setup_paused(true).await;
        assert!(vm_mgr.is_setup_paused().await);
        let paused_err = vm_mgr
            .provision(&roots, &mut cfg, None, false)
            .await
            .expect_err("paused provisioning must abort cleanly");
        assert!(is_setup_paused_error(&paused_err));
        assert_eq!(vm_mgr.phase().await, VmPhase::NotProvisioned);

        vm_mgr.set_setup_paused(false).await;
        assert!(!vm_mgr.is_setup_paused().await);
        vm_mgr
            .provision(&roots, &mut cfg, None, false)
            .await
            .expect("resumed provisioning must succeed");
        assert_eq!(vm_mgr.phase().await, VmPhase::Stopped);

        let vm_mgr = vm_mgr.with_live_debian_downloader(true);
        cfg.vm_internet = false;
        let offline_err = vm_mgr
            .provision(&roots, &mut cfg, None, true)
            .await
            .expect_err("Debian fallback requires network before downloading the image");
        assert_eq!(offline_err.to_string(), CoreError::Vm(OFFLINE_BOOTSTRAP_ERROR.into()).to_string());
        assert_eq!(vm_mgr.phase().await, VmPhase::Failed);
        assert!(!cfg.vm_internet);
    }

    #[tokio::test]
    async fn repeated_pause_during_boot_restores_prev_marker_without_crash_loop_wipe() {
        let dir = tempfile::TempDir::new().unwrap();
        let roots = StorageRoots::resolve(dir.path(), None);
        let bundle = Arc::new(MockPlatformBundle::new());
        let persistence = Arc::new(PersistenceManager::new(bundle.atomic_fs()));
        let storage_mgr = Arc::new(StorageMigrationManager::new(
            persistence.clone(),
            bundle.fs_inspector(),
        ));
        let telegram: Arc<dyn TelegramTransport> = Arc::new(BotFatherTransport::new(
            BotFatherConfig::default(),
            bundle.secret_vault(),
            Some(bundle.http_client()),
        ));
        let golden_acq = Arc::new(GoldenAcquisitionService::new(
            persistence.clone(),
            bundle.http_client(),
            telegram,
        ));
        let incidents = Arc::new(IncidentTracker::new(
            roots.incidents_path(),
            persistence.clone(),
        ));
        let journal = Arc::new(ActivityJournal::new(
            roots.activity_log_path(),
            roots.activity_log_backup_path(),
        ));
        let driver = Arc::new(ScriptedReadinessVmDriver {
            fail_connects: AtomicUsize::new(3),
        });
        let vm_mgr = Arc::new(
            VmLifecycleManager::new(
                Arc::clone(&driver) as Arc<dyn VmDriver>,
                bundle.fs_inspector(),
                bundle.process_power(),
                bundle.network_telemetry(),
                bundle.http_client(),
                persistence.clone(),
                storage_mgr.clone(),
                golden_acq,
                incidents.clone(),
                journal,
            )
            .with_archive_iso(bundle.archive_iso())
            .with_readiness_timeouts(Duration::from_millis(500), Duration::from_millis(10)),
        );

        let mut cfg = HarnessConfig::default();
        vm_mgr.provision(&roots, &mut cfg, None, false).await.unwrap();
        persistence
            .write_bytes_atomic(&roots.working_disk_path(), b"CUSTOM-USER-DISK")
            .await
            .unwrap();
        persistence
            .save_json_atomic(&roots.boot_marker_path(), &BootMarker::Ready)
            .await
            .unwrap();

        // Simulate 4 Pause/Resume cycles during boot readiness wait.
        for _ in 0..4 {
            driver.fail_connects.store(3, std::sync::atomic::Ordering::SeqCst);
            let mgr_pause = Arc::clone(&vm_mgr);
            let on_boot: Arc<dyn Fn(VmBootProgressEvent) + Send + Sync> = Arc::new(move |_| {
                let mgr = Arc::clone(&mgr_pause);
                tokio::spawn(async move {
                    mgr.set_setup_paused(true).await;
                });
            });
            let err = vm_mgr
                .start_vm_with_progress(&roots, &mut cfg, false, Some(on_boot))
                .await
                .expect_err("pause during boot must return SetupPaused");
            assert!(is_setup_paused_error(&err));
            assert_eq!(vm_mgr.phase().await, VmPhase::Stopped);
            let marker_after_pause: BootMarker = persistence
                .load_json_resilient(&roots.boot_marker_path(), true)
                .await
                .unwrap()
                .value;
            assert_eq!(marker_after_pause, BootMarker::Ready);
            vm_mgr.set_setup_paused(false).await;
        }

        // Resuming cleanly must NOT trigger crash-loop recovery or wipe working_disk.
        driver.fail_connects.store(0, std::sync::atomic::Ordering::SeqCst);
        vm_mgr.start_vm(&roots, &mut cfg, false).await.unwrap();
        assert_eq!(vm_mgr.phase().await, VmPhase::Ready);
        assert_eq!(
            tokio::fs::read(roots.working_disk_path()).await.unwrap(),
            b"CUSTOM-USER-DISK"
        );
        assert!(storage_mgr.list_prereset_copies(&roots).await.unwrap().is_empty());
        assert!(!incidents
            .list()
            .await
            .unwrap()
            .iter()
            .any(|i| i.title == "Boot crash-loop recovery"));
    }

    #[tokio::test]
    async fn reset_vm_disk_rejects_active_phases_and_rotates_working_to_prereset() {
        let dir = tempfile::TempDir::new().unwrap();
        let roots = StorageRoots::resolve(dir.path(), None);
        let bundle = Arc::new(MockPlatformBundle::new());
        let persistence = Arc::new(PersistenceManager::new(bundle.atomic_fs()));
        let storage_mgr = Arc::new(StorageMigrationManager::new(
            persistence.clone(),
            bundle.fs_inspector(),
        ));
        let telegram: Arc<dyn TelegramTransport> = Arc::new(BotFatherTransport::new(
            BotFatherConfig::default(),
            bundle.secret_vault(),
            Some(bundle.http_client()),
        ));
        let golden_acq = Arc::new(GoldenAcquisitionService::new(
            persistence.clone(),
            bundle.http_client(),
            telegram,
        ));
        let incidents = Arc::new(IncidentTracker::new(
            roots.incidents_path(),
            persistence.clone(),
        ));
        let journal = Arc::new(ActivityJournal::new(
            roots.activity_log_path(),
            roots.activity_log_backup_path(),
        ));
        let driver = Arc::new(ScriptedReadinessVmDriver {
            fail_connects: AtomicUsize::new(0),
        });
        let vm_mgr = VmLifecycleManager::new(
            driver,
            bundle.fs_inspector(),
            bundle.process_power(),
            bundle.network_telemetry(),
            bundle.http_client(),
            persistence.clone(),
            storage_mgr.clone(),
            golden_acq,
            incidents,
            journal,
        )
        .with_archive_iso(bundle.archive_iso());

        persistence.ensure_dir_0700(&roots.vm_dir()).await.unwrap();
        let payload = b"WORKING-DISK-BEFORE-RESET";
        persistence
            .write_bytes_atomic(&roots.working_disk_path(), payload)
            .await
            .unwrap();

        for active_phase in [
            VmPhase::Ready,
            VmPhase::Starting,
            VmPhase::Provisioning,
            VmPhase::InstallingPlugin,
        ] {
            vm_mgr.set_phase(active_phase).await;
            let err = vm_mgr
                .reset_vm_disk(&roots)
                .await
                .expect_err("active VM phase must reject reset_vm_disk");
            assert!(err
                .to_string()
                .contains("stop VM before resetting working disk"));
        }

        vm_mgr.set_phase(VmPhase::Stopped).await;
        vm_mgr.reset_vm_disk(&roots).await.unwrap();

        assert!(
            !tokio::fs::try_exists(roots.working_disk_path())
                .await
                .unwrap(),
            "working.img must be removed after rotation"
        );
        let preresets = storage_mgr.list_prereset_copies(&roots).await.unwrap();
        assert_eq!(preresets.len(), 1);
        assert!(preresets[0].file_name.starts_with("prereset_"));
        assert!(preresets[0].file_name.ends_with(".img"));
        assert_eq!(tokio::fs::read(&preresets[0].path).await.unwrap(), payload);
    }

    #[test]
    fn bootloader_fail_fast_vsock_backoff_and_ram_preflight_helpers() {
        // Bootloader / UEFI failure signatures
        let grub_err = detect_bootloader_failure_line("grub>").expect("must detect grub>");
        assert!(grub_err.contains("grub>"));
        assert!(detect_bootloader_failure_line("   grub>  ").is_some());
        assert!(detect_bootloader_failure_line(
            "   Minimal BASH-like line editing is supported."
        )
        .is_some());
        let rescue_err =
            detect_bootloader_failure_line("grub rescue>").expect("must detect grub rescue>");
        assert!(rescue_err.contains("grub rescue>"));
        assert!(detect_bootloader_failure_line(
            "BdsDxe: failed to load Boot0002 \"UEFI Misc Device\""
        )
        .is_some());
        assert!(detect_bootloader_failure_line("Boot failed: No bootable device.").is_some());
        // Normal boot lines must NOT trigger false positives
        assert!(detect_bootloader_failure_line("Linux version 6.12.0-amd64").is_none());
        assert!(detect_bootloader_failure_line("BdsDxe: loading Boot0002").is_none());

        // VSOCK exponential backoff: 2s -> 4s -> 8s -> 15s (cap)
        let b1 = next_vsock_probe_backoff(Duration::ZERO);
        let b2 = next_vsock_probe_backoff(b1);
        let b3 = next_vsock_probe_backoff(b2);
        let b4 = next_vsock_probe_backoff(b3);
        let b5 = next_vsock_probe_backoff(b4);
        assert_eq!(b1, Duration::from_secs(2));
        assert_eq!(b2, Duration::from_secs(4));
        assert_eq!(b3, Duration::from_secs(8));
        assert_eq!(b4, Duration::from_secs(15));
        assert_eq!(b5, Duration::from_secs(15));

        // /proc/meminfo parsing & RAM clamping
        let sample_meminfo = "MemTotal:       16384000 kB\nMemFree:         1024000 kB\nMemAvailable:    3584000 kB\n";
        assert_eq!(parse_proc_meminfo_available_mb(sample_meminfo), Some(3500));
        // 3500 < 4096 + 1024 -> clamp to max(2048, 3500 - 1024) = 2476
        assert_eq!(clamp_vm_ram_for_host_available(4096, 3500), (2476, true));
        // Very tight host RAM (2500 MiB) -> floor at 2048 MiB
        assert_eq!(clamp_vm_ram_for_host_available(4096, 2500), (2048, true));
        // Plenty of host RAM (8192 >= 4096 + 1024) -> untouched
        assert_eq!(clamp_vm_ram_for_host_available(4096, 8192), (4096, false));
    }

    #[tokio::test]
    async fn doctor_workspace_removes_zombie_zero_byte_images_and_skips_when_lifecycle_busy() {
        let dir = TempDir::new().unwrap();
        let roots = StorageRoots::resolve_with_env(dir.path(), None, |_| None);
        let bundle = Arc::new(MockPlatformBundle::new());
        let persistence = Arc::new(PersistenceManager::new(bundle.atomic_fs()));
        let storage_mgr = Arc::new(StorageMigrationManager::new(
            persistence.clone(),
            bundle.fs_inspector(),
        ));
        let telegram: Arc<dyn TelegramTransport> = Arc::new(BotFatherTransport::new(
            BotFatherConfig::default(),
            bundle.secret_vault(),
            Some(bundle.http_client()),
        ));
        let golden_acq = Arc::new(GoldenAcquisitionService::new(
            persistence.clone(),
            bundle.http_client(),
            telegram,
        ));
        let incidents = Arc::new(IncidentTracker::new(
            roots.incidents_path(),
            persistence.clone(),
        ));
        let journal = Arc::new(ActivityJournal::new(
            roots.activity_log_path(),
            roots.activity_log_backup_path(),
        ));
        let driver = Arc::new(ScriptedReadinessVmDriver {
            fail_connects: AtomicUsize::new(0),
        });
        let vm_mgr = VmLifecycleManager::new(
            driver,
            bundle.fs_inspector(),
            bundle.process_power(),
            bundle.network_telemetry(),
            bundle.http_client(),
            persistence.clone(),
            storage_mgr,
            golden_acq,
            incidents,
            journal,
        )
        .with_archive_iso(bundle.archive_iso());

        persistence.ensure_dir_0700(&roots.vm_dir()).await.unwrap();
        // Create zombie 0 B base.img, 0 B working.img, leftover .tmp.1234.0, and stale maint.sock
        tokio::fs::write(roots.base_disk_path(), b"").await.unwrap();
        tokio::fs::write(roots.working_disk_path(), b"").await.unwrap();
        let tmp_leftover = roots.vm_dir().join("working.img.tmp.9999.0");
        tokio::fs::write(&tmp_leftover, b"partial").await.unwrap();
        let maint_sock = roots.vm_dir().join("maint.sock");
        tokio::fs::write(&maint_sock, b"").await.unwrap();

        // 1. While lifecycle_lock is held (e.g. provisioning/start_vm in flight), doctor_workspace skips immediately.
        {
            let _held = vm_mgr.lifecycle_lock.lock().await;
            let skipped = vm_mgr.doctor_workspace(&roots, 16).await;
            assert!(skipped
                .iter()
                .any(|l| l.contains("Skipped workspace doctor")));
            assert!(roots.base_disk_path().exists(), "must not mutate while locked");
        }

        // 2. Once unlocked, doctor_workspace cleans zombie 0 B images, tmp leftovers, and stale maint.sock.
        let logs = vm_mgr.doctor_workspace(&roots, 16).await;
        assert!(!roots.base_disk_path().exists(), "zombie 0 B base.img must be removed");
        assert!(
            !roots.working_disk_path().exists(),
            "zombie 0 B working.img must be removed"
        );
        assert!(!tmp_leftover.exists(), "leftover .tmp.* must be removed");
        assert!(!maint_sock.exists(), "stale maint.sock must be removed");
        assert!(logs
            .iter()
            .any(|l| l.contains("Removed corrupted/empty base.img")));
        assert!(logs
            .iter()
            .any(|l| l.contains("Removed corrupted/empty working.img")));
    }
}

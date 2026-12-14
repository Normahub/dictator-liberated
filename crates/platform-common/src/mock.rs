use std::collections::{BTreeMap, HashMap, VecDeque};
use std::net::{IpAddr, Ipv4Addr};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use async_trait::async_trait;
use tokio::io::duplex;
use tokio::sync::{broadcast, mpsc};
use uuid::Uuid;
use zeroize::Zeroizing;

use crate::archive::{validate_archive_member_path, ArchiveAndIsoTooling, ArchiveEntrySpec};
use crate::audio::{
    AudioCaptureAndMute, AudioCaptureStream, AudioInputDevice, AudioTransportKind,
    ChannelAudioCaptureStream, LidState, SilencedOutputToken,
};
use crate::bundle::PlatformServices;
use crate::clipboard::{ClipboardFlavor, ClipboardGuard, ClipboardSnapshot};
use crate::error::{PlatformError, PlatformResult};
use crate::fs::{AtomicFs, FileStamp, FsVolumeInspector, VolumeCapabilities};
use crate::input::{
    FocusSnapshot, InputAndAccessibility, InputEvent, RectF, UiAutomationCommand,
    UiAutomationResult,
};
use crate::network::{
    EphemeralHttpClient, EphemeralHttpRequest, EphemeralHttpResponse, HostTelemetry,
    HttpPoolPolicy, LoopbackOAuthListener, LoopbackOAuthServer, NetworkAndTelemetry,
    OAuthCallbackResult, VpnTopology,
};
use crate::overlay::{MonitorFrame, OverlayAndRasterizer, OverlayPanelSpec, RasterizeTextSpec};
use crate::permissions_viewport::{
    OsPermissionKind, PermissionGrantState, PermissionsSessionAndViewport, SessionLockEvent,
    ViewportKeyEvent, ViewportPointerEvent, VmViewportSession, VncViewportConfig,
};
use crate::presence::{
    AppPresenceAndTray, AppearanceSnapshot, AutostartOutcome, FileDialogSpec, HapticPattern,
    ModalAlertOutcome, ModalAlertSpec, SingleInstanceGuard, TrayVisualState,
};
use crate::process::{
    PowerAssertionHandle, PowerAssertionKind, PrivateRuntimePaths, ProcessAndPowerManager,
    SanitizedCommandOutput, SanitizedCommandSpec,
};
use crate::relocation::{RelocationAndUpdater, RelocationState};
use crate::scripts_media::{
    HostIdeBridge, HostScriptOutput, HostScriptRequest, HostScriptsAndLocalMedia,
    MediaWorkerRequest, MediaWorkerResponse, NotesAdapter, RemindersAdapter, VisualCompanionShm,
};
use crate::trust::{
    PackageVerifier, PeerCredential, PeerTrustVerifier, PeerVerdict, VerifiedPackageMetadata,
};
use crate::vault::{SecretVault, SlotKind, SlotRead, SlotWrite};
use crate::vm::{
    VmBootSpec, VmDriver, VmExitStatus, VmInstance, VmState, VsockConnection, VsockListener,
    VsockStream,
};
use crate::volumes_apps::{
    AppDiscovery, CompanionClientInfo, DiscoveredApp, StagedAssetStatus, VolumeEvent, VolumeWatcher,
};

/// Minimal valid 1x1 transparent PNG bytes for deterministic mock rasterization tests.
const MOCK_1X1_PNG: &[u8] = &[
    0x89, 0x50, 0x4E, 0x47, 0x0D, 0x0A, 0x1A, 0x0A, 0x00, 0x00, 0x00, 0x0D, 0x49, 0x48, 0x44, 0x52,
    0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x01, 0x08, 0x06, 0x00, 0x00, 0x00, 0x1F, 0x15, 0xC4,
    0x89, 0x00, 0x00, 0x00, 0x0A, 0x49, 0x44, 0x41, 0x54, 0x78, 0x9C, 0x63, 0x00, 0x01, 0x00, 0x00,
    0x05, 0x00, 0x01, 0x0D, 0x0A, 0x2D, 0xB4, 0x00, 0x00, 0x00, 0x00, 0x49, 0x45, 0x4E, 0x44, 0xAE,
    0x42, 0x60, 0x82,
];

/// Deterministic in-memory/in-process platform implementation for automated tests.
pub struct MockPlatformBundle {
    pub vm_driver: Arc<InProcessVmDriver>,
    pub vault: Arc<InMemorySecretVault>,
    pub peer_trust: Arc<MockPeerTrustVerifier>,
    pub package_verifier: Arc<MockPackageVerifier>,
    pub relocation: Arc<MockRelocationAndUpdater>,
    pub fs: Arc<MockFsAndVolume>,
    pub archive_iso: Arc<MockArchiveAndIsoTooling>,
    pub process_power: Arc<MockProcessAndPowerManager>,
    pub network_http: Arc<MockNetworkAndHttp>,
    pub volumes_apps: Arc<MockVolumeAndApps>,
    pub presence_tray: Arc<MockPresenceAndTray>,
    pub input_accessibility: Arc<MockInputAndAccessibility>,
    pub audio: Arc<MockAudioCaptureAndMute>,
    pub clipboard: Arc<MockClipboardGuard>,
    pub overlay_rasterizer: Arc<MockOverlayAndRasterizer>,
    pub permissions_viewport: Arc<MockPermissionsAndViewport>,
    pub host_scripts_media: Arc<MockHostScriptsAndMedia>,
    pub notes_adapter: Mutex<Option<Arc<dyn NotesAdapter>>>,
    pub reminders_adapter: Mutex<Option<Arc<dyn RemindersAdapter>>>,
    pub host_ide_bridge: Mutex<Option<Arc<dyn HostIdeBridge>>>,
    pub visual_companion_shm: Mutex<Option<Arc<dyn VisualCompanionShm>>>,
}

impl Default for MockPlatformBundle {
    fn default() -> Self {
        Self::new()
    }
}

impl MockPlatformBundle {
    #[must_use]
    pub fn new() -> Self {
        Self {
            vm_driver: Arc::new(InProcessVmDriver::default()),
            vault: Arc::new(InMemorySecretVault::default()),
            peer_trust: Arc::new(MockPeerTrustVerifier::default()),
            package_verifier: Arc::new(MockPackageVerifier::default()),
            relocation: Arc::new(MockRelocationAndUpdater::default()),
            fs: Arc::new(MockFsAndVolume::default()),
            archive_iso: Arc::new(MockArchiveAndIsoTooling::default()),
            process_power: Arc::new(MockProcessAndPowerManager::default()),
            network_http: Arc::new(MockNetworkAndHttp::default()),
            volumes_apps: Arc::new(MockVolumeAndApps::default()),
            presence_tray: Arc::new(MockPresenceAndTray::default()),
            input_accessibility: Arc::new(MockInputAndAccessibility::default()),
            audio: Arc::new(MockAudioCaptureAndMute::default()),
            clipboard: Arc::new(MockClipboardGuard::default()),
            overlay_rasterizer: Arc::new(MockOverlayAndRasterizer::default()),
            permissions_viewport: Arc::new(MockPermissionsAndViewport::default()),
            host_scripts_media: Arc::new(MockHostScriptsAndMedia::default()),
            notes_adapter: Mutex::new(None),
            reminders_adapter: Mutex::new(None),
            host_ide_bridge: Mutex::new(None),
            visual_companion_shm: Mutex::new(None),
        }
    }
}

impl PlatformServices for MockPlatformBundle {
    fn platform_name(&self) -> &'static str {
        "mock"
    }

    fn vm_driver(&self) -> Arc<dyn VmDriver> {
        self.vm_driver.clone()
    }
    fn secret_vault(&self) -> Arc<dyn SecretVault> {
        self.vault.clone()
    }
    fn peer_trust(&self) -> Arc<dyn PeerTrustVerifier> {
        self.peer_trust.clone()
    }
    fn package_verifier(&self) -> Arc<dyn PackageVerifier> {
        self.package_verifier.clone()
    }
    fn relocation(&self) -> Arc<dyn RelocationAndUpdater> {
        self.relocation.clone()
    }
    fn fs_inspector(&self) -> Arc<dyn FsVolumeInspector> {
        self.fs.clone()
    }
    fn atomic_fs(&self) -> Arc<dyn AtomicFs> {
        self.fs.clone()
    }
    fn archive_iso(&self) -> Arc<dyn ArchiveAndIsoTooling> {
        self.archive_iso.clone()
    }
    fn process_power(&self) -> Arc<dyn ProcessAndPowerManager> {
        self.process_power.clone()
    }
    fn network_telemetry(&self) -> Arc<dyn NetworkAndTelemetry> {
        self.network_http.clone()
    }
    fn http_client(&self) -> Arc<dyn EphemeralHttpClient> {
        self.network_http.clone()
    }
    fn loopback_oauth(&self) -> Arc<dyn LoopbackOAuthServer> {
        self.network_http.clone()
    }
    fn volume_watcher(&self) -> Arc<dyn VolumeWatcher> {
        self.volumes_apps.clone()
    }
    fn app_discovery(&self) -> Arc<dyn AppDiscovery> {
        self.volumes_apps.clone()
    }
    fn presence_tray(&self) -> Arc<dyn AppPresenceAndTray> {
        self.presence_tray.clone()
    }
    fn input_accessibility(&self) -> Arc<dyn InputAndAccessibility> {
        self.input_accessibility.clone()
    }
    fn audio(&self) -> Arc<dyn AudioCaptureAndMute> {
        self.audio.clone()
    }
    fn clipboard(&self) -> Arc<dyn ClipboardGuard> {
        self.clipboard.clone()
    }
    fn overlay_rasterizer(&self) -> Arc<dyn OverlayAndRasterizer> {
        self.overlay_rasterizer.clone()
    }
    fn permissions_viewport(&self) -> Arc<dyn PermissionsSessionAndViewport> {
        self.permissions_viewport.clone()
    }
    fn host_scripts_media(&self) -> Arc<dyn HostScriptsAndLocalMedia> {
        self.host_scripts_media.clone()
    }

    fn notes_adapter(&self) -> Option<Arc<dyn NotesAdapter>> {
        self.notes_adapter
            .lock()
            .ok()
            .and_then(|guard| guard.clone())
    }
    fn reminders_adapter(&self) -> Option<Arc<dyn RemindersAdapter>> {
        self.reminders_adapter
            .lock()
            .ok()
            .and_then(|guard| guard.clone())
    }
    fn host_ide_bridge(&self) -> Option<Arc<dyn HostIdeBridge>> {
        self.host_ide_bridge
            .lock()
            .ok()
            .and_then(|guard| guard.clone())
    }
    fn visual_companion_shm(&self) -> Option<Arc<dyn VisualCompanionShm>> {
        self.visual_companion_shm
            .lock()
            .ok()
            .and_then(|guard| guard.clone())
    }
}

// ---------------------------------------------------------------------------
// 2.1 InProcessVmDriver
// ---------------------------------------------------------------------------

#[derive(Default)]
pub struct InProcessVmDriver {
    pub created_specs: Mutex<Vec<VmBootSpec>>,
    pub fail_next_boot: AtomicBool,
}

pub struct InProcessVmInstance {
    id: Uuid,
    cid: u32,
    state: Mutex<VmState>,
    balloon_mb: AtomicU64,
}

struct MockVsockListener {
    port: u32,
    cid: u32,
    queue: Mutex<VecDeque<VsockConnection>>,
}

#[async_trait]
impl VsockListener for MockVsockListener {
    fn local_port(&self) -> u32 {
        self.port
    }

    async fn accept(&self) -> PlatformResult<VsockConnection> {
        if let Some(conn) = self
            .queue
            .lock()
            .map_err(|_| PlatformError::Other("mutex poisoned".into()))?
            .pop_front()
        {
            return Ok(conn);
        }
        let (host_stream, _guest_stream) = duplex(4096);
        Ok(VsockConnection {
            peer_cid: self.cid,
            peer_port: 800,
            stream: Box::new(host_stream),
        })
    }
}

#[async_trait]
impl VmInstance for InProcessVmInstance {
    fn id(&self) -> Uuid {
        self.id
    }

    async fn state(&self) -> VmState {
        self.state.lock().map(|g| *g).unwrap_or(VmState::Failed)
    }

    async fn graceful_shutdown(&self, _timeout: Duration) -> PlatformResult<VmExitStatus> {
        if let Ok(mut guard) = self.state.lock() {
            *guard = VmState::Stopped;
        }
        Ok(VmExitStatus {
            code: Some(0),
            clean: true,
            summary: "in-process vm stopped cleanly".into(),
        })
    }

    async fn force_kill(&self) -> PlatformResult<()> {
        if let Ok(mut guard) = self.state.lock() {
            *guard = VmState::Stopped;
        }
        Ok(())
    }

    async fn set_balloon_mb(&self, target_mb: u64) -> PlatformResult<()> {
        self.balloon_mb.store(target_mb, Ordering::SeqCst);
        Ok(())
    }

    async fn connect_vsock(&self, _port: u32) -> PlatformResult<Box<dyn VsockStream>> {
        let (host_stream, _guest_stream) = duplex(8192);
        Ok(Box::new(host_stream))
    }

    async fn listen_vsock(&self, port: u32) -> PlatformResult<Box<dyn VsockListener>> {
        Ok(Box::new(MockVsockListener {
            port,
            cid: self.cid,
            queue: Mutex::new(VecDeque::new()),
        }))
    }
}

#[async_trait]
impl VmDriver for InProcessVmDriver {
    async fn create_vm(&self, spec: VmBootSpec) -> PlatformResult<Box<dyn VmInstance>> {
        if self.fail_next_boot.swap(false, Ordering::SeqCst) {
            return Err(PlatformError::Other("injected mock vm boot failure".into()));
        }
        let cid = spec.vsock_cid;
        let ram_mb = spec.ram_mb;
        self.created_specs
            .lock()
            .map_err(|_| PlatformError::Other("mutex poisoned".into()))?
            .push(spec);
        Ok(Box::new(InProcessVmInstance {
            id: Uuid::new_v4(),
            cid,
            state: Mutex::new(VmState::Running),
            balloon_mb: AtomicU64::new(ram_mb),
        }))
    }
}

// ---------------------------------------------------------------------------
// 2.2 InMemorySecretVault (with lock simulation + 8-slot foreign failover)
// ---------------------------------------------------------------------------

#[derive(Debug, Clone)]
struct VaultEntry {
    value: String,
    owned_by_caller: bool,
}

#[derive(Default)]
pub struct InMemorySecretVault {
    pub locked: AtomicBool,
    entries: Mutex<HashMap<(String, String), VaultEntry>>,
}

impl InMemorySecretVault {
    pub fn insert_foreign_slot(&self, service: &str, account: &str, value: &str) {
        if let Ok(mut guard) = self.entries.lock() {
            guard.insert(
                (service.to_string(), account.to_string()),
                VaultEntry {
                    value: value.to_string(),
                    owned_by_caller: false,
                },
            );
        }
    }

    fn slot_account(base_key: &str, slot: SlotKind) -> String {
        match slot {
            SlotKind::Numbered(idx) => format!("{base_key}.slot.{idx}"),
            SlotKind::Spare => format!("{base_key}.slot.spare"),
        }
    }
}

#[async_trait]
impl SecretVault for InMemorySecretVault {
    async fn probe_unlocked_non_interactive(&self) -> PlatformResult<()> {
        if self.locked.load(Ordering::SeqCst) {
            return Err(PlatformError::VaultLocked);
        }
        Ok(())
    }

    async fn get(&self, service: &str, account: &str) -> PlatformResult<Option<Zeroizing<String>>> {
        self.probe_unlocked_non_interactive().await?;
        let guard = self
            .entries
            .lock()
            .map_err(|_| PlatformError::Other("mutex poisoned".into()))?;
        Ok(guard
            .get(&(service.to_string(), account.to_string()))
            .map(|e| Zeroizing::new(e.value.clone())))
    }

    async fn set(&self, service: &str, account: &str, value: &str) -> PlatformResult<()> {
        self.probe_unlocked_non_interactive().await?;
        let mut guard = self
            .entries
            .lock()
            .map_err(|_| PlatformError::Other("mutex poisoned".into()))?;
        guard.insert(
            (service.to_string(), account.to_string()),
            VaultEntry {
                value: value.to_string(),
                owned_by_caller: true,
            },
        );
        Ok(())
    }

    async fn delete(&self, service: &str, account: &str) -> PlatformResult<()> {
        self.probe_unlocked_non_interactive().await?;
        let mut guard = self
            .entries
            .lock()
            .map_err(|_| PlatformError::Other("mutex poisoned".into()))?;
        guard.remove(&(service.to_string(), account.to_string()));
        Ok(())
    }

    async fn read_owned_slot(
        &self,
        service: &str,
        base_key: &str,
        max_slots: u8,
    ) -> PlatformResult<SlotRead> {
        self.probe_unlocked_non_interactive().await?;
        let guard = self
            .entries
            .lock()
            .map_err(|_| PlatformError::Other("mutex poisoned".into()))?;

        let mut foreign_skipped = 0u8;
        let capped = max_slots.min(8);

        for idx in (0..capped).rev() {
            let slot = SlotKind::Numbered(idx);
            let account = Self::slot_account(base_key, slot);
            if let Some(entry) = guard.get(&(service.to_string(), account)) {
                if entry.owned_by_caller {
                    return Ok(SlotRead {
                        slot: Some(slot),
                        value: Some(Zeroizing::new(entry.value.clone())),
                        foreign_slots_skipped: foreign_skipped,
                    });
                }
                foreign_skipped = foreign_skipped.saturating_add(1);
            }
        }

        let spare_account = Self::slot_account(base_key, SlotKind::Spare);
        if let Some(entry) = guard.get(&(service.to_string(), spare_account)) {
            if entry.owned_by_caller {
                return Ok(SlotRead {
                    slot: Some(SlotKind::Spare),
                    value: Some(Zeroizing::new(entry.value.clone())),
                    foreign_slots_skipped: foreign_skipped,
                });
            }
            foreign_skipped = foreign_skipped.saturating_add(1);
        }

        Ok(SlotRead {
            slot: None,
            value: None,
            foreign_slots_skipped: foreign_skipped,
        })
    }

    async fn write_owned_slot(
        &self,
        service: &str,
        base_key: &str,
        max_slots: u8,
        value: &str,
    ) -> PlatformResult<SlotWrite> {
        self.probe_unlocked_non_interactive().await?;
        let mut guard = self
            .entries
            .lock()
            .map_err(|_| PlatformError::Other("mutex poisoned".into()))?;

        let capped = max_slots.min(8);
        for idx in 0..capped {
            let slot = SlotKind::Numbered(idx);
            let account = Self::slot_account(base_key, slot);
            let can_use = match guard.get(&(service.to_string(), account.clone())) {
                Some(existing) => existing.owned_by_caller,
                None => true,
            };
            if can_use {
                guard.insert(
                    (service.to_string(), account.clone()),
                    VaultEntry {
                        value: value.to_string(),
                        owned_by_caller: true,
                    },
                );
                return Ok(SlotWrite {
                    slot,
                    account_name: account,
                });
            }
        }

        let spare = SlotKind::Spare;
        let spare_account = Self::slot_account(base_key, spare);
        if let Some(existing) = guard.get(&(service.to_string(), spare_account.clone())) {
            if !existing.owned_by_caller {
                return Err(PlatformError::Conflict(
                    "all numbered and spare vault slots are foreign-owned".into(),
                ));
            }
        }
        guard.insert(
            (service.to_string(), spare_account.clone()),
            VaultEntry {
                value: value.to_string(),
                owned_by_caller: true,
            },
        );
        Ok(SlotWrite {
            slot: spare,
            account_name: spare_account,
        })
    }
}

// ---------------------------------------------------------------------------
// 2.3 MockPeerTrustVerifier (bounded <=64 cache) & MockPackageVerifier
// ---------------------------------------------------------------------------

pub struct MockPeerTrustVerifier {
    cache: Mutex<VecDeque<(PeerCredential, PeerVerdict)>>,
    pub rules: Mutex<HashMap<u32, PeerVerdict>>,
}

impl Default for MockPeerTrustVerifier {
    fn default() -> Self {
        Self {
            cache: Mutex::new(VecDeque::with_capacity(64)),
            rules: Mutex::new(HashMap::new()),
        }
    }
}

impl MockPeerTrustVerifier {
    pub fn cached_len(&self) -> usize {
        self.cache.lock().map(|c| c.len()).unwrap_or(0)
    }
}

#[async_trait]
impl PeerTrustVerifier for MockPeerTrustVerifier {
    async fn verify_ipc_peer(&self, cred: &PeerCredential) -> PlatformResult<PeerVerdict> {
        {
            let cache = self
                .cache
                .lock()
                .map_err(|_| PlatformError::Other("mutex poisoned".into()))?;
            if let Some((_, verdict)) = cache.iter().find(|(c, _)| c == cred) {
                return Ok(*verdict);
            }
        }

        let verdict = {
            let rules = self
                .rules
                .lock()
                .map_err(|_| PlatformError::Other("mutex poisoned".into()))?;
            if let Some(v) = rules.get(&cred.pid) {
                *v
            } else if cred.pid == std::process::id() {
                PeerVerdict::Trusted
            } else {
                PeerVerdict::Stranger
            }
        };

        let mut cache = self
            .cache
            .lock()
            .map_err(|_| PlatformError::Other("mutex poisoned".into()))?;
        if cache.len() >= 64 {
            cache.pop_front();
        }
        cache.push_back((cred.clone(), verdict));
        Ok(verdict)
    }
}

#[derive(Default)]
pub struct MockPackageVerifier {
    pub fail_verify: AtomicBool,
}

#[async_trait]
impl PackageVerifier for MockPackageVerifier {
    async fn verify_archive_signatures(
        &self,
        _archive_path: &Path,
        dsa_pub: &[u8],
        ed25519_pub: &[u8],
    ) -> PlatformResult<VerifiedPackageMetadata> {
        if self.fail_verify.load(Ordering::SeqCst) || dsa_pub.is_empty() || ed25519_pub.is_empty() {
            return Err(PlatformError::VerifyFailed(
                "mock archive signature verification failed".into(),
            ));
        }
        Ok(VerifiedPackageMetadata {
            app_id: "app.dictator-liberated.desktop".into(),
            build_number: 100,
            version: "0.1.0".into(),
        })
    }

    async fn inspect_unpacked_package(
        &self,
        _unpacked_dir: &Path,
    ) -> PlatformResult<VerifiedPackageMetadata> {
        Ok(VerifiedPackageMetadata {
            app_id: "app.dictator-liberated.desktop".into(),
            build_number: 100,
            version: "0.1.0".into(),
        })
    }
}

// ---------------------------------------------------------------------------
// 2.4 MockRelocationAndUpdater
// ---------------------------------------------------------------------------

#[derive(Default)]
pub struct MockRelocationAndUpdater {
    pub quarantined: AtomicBool,
    pub swap_invocations: Mutex<Vec<(u32, PathBuf, PathBuf)>>,
}

#[async_trait]
impl RelocationAndUpdater for MockRelocationAndUpdater {
    async fn detect_quarantine_or_readonly(&self) -> PlatformResult<RelocationState> {
        if self.quarantined.load(Ordering::SeqCst) {
            Ok(RelocationState::QuarantinedOrReadOnly {
                mount_path: PathBuf::from("/tmp/quarantine-ro"),
                original_install_dir: Some(PathBuf::from("/opt/dictator-liberated")),
            })
        } else {
            Ok(RelocationState::InPlace)
        }
    }

    async fn verify_install_writable(&self, _install_dir: &Path) -> PlatformResult<()> {
        Ok(())
    }

    async fn clear_quarantine_markers(&self, _staged_dir: &Path) -> PlatformResult<()> {
        Ok(())
    }

    async fn spawn_detached_swapper(
        &self,
        pid: u32,
        current_dir: &Path,
        staged_dir: &Path,
    ) -> PlatformResult<()> {
        self.swap_invocations
            .lock()
            .map_err(|_| PlatformError::Other("mutex poisoned".into()))?
            .push((pid, current_dir.to_path_buf(), staged_dir.to_path_buf()));
        Ok(())
    }
}

// ---------------------------------------------------------------------------
// 2.5 MockFsAndVolume
// ---------------------------------------------------------------------------

#[derive(Default)]
pub struct MockFsAndVolume {
    files: Mutex<HashMap<PathBuf, Vec<u8>>>,
    pub free_bytes: AtomicU64,
}

#[async_trait]
impl FsVolumeInspector for MockFsAndVolume {
    async fn inspect_volume(&self, _path: &Path) -> PlatformResult<VolumeCapabilities> {
        let free = self.free_bytes.load(Ordering::SeqCst);
        let effective_free = if free == 0 {
            100 * 1024 * 1024 * 1024
        } else {
            free
        };
        Ok(VolumeCapabilities {
            fs_type: "mockfs".into(),
            supports_sparse: true,
            case_sensitive: true,
            max_file_size: u64::MAX,
            writable: true,
            free_bytes: effective_free,
            reclaimable_bytes: 0,
        })
    }
}

#[async_trait]
impl AtomicFs for MockFsAndVolume {
    async fn clone_cow_or_sparse(&self, src: &Path, dst: &Path) -> PlatformResult<()> {
        let mut files = self
            .files
            .lock()
            .map_err(|_| PlatformError::Other("mutex poisoned".into()))?;
        let data = files
            .get(src)
            .cloned()
            .ok_or_else(|| PlatformError::NotFound(src.display().to_string()))?;
        files.insert(dst.to_path_buf(), data);
        Ok(())
    }

    async fn atomic_replace(&self, tmp: &Path, dst: &Path) -> PlatformResult<()> {
        let mut files = self
            .files
            .lock()
            .map_err(|_| PlatformError::Other("mutex poisoned".into()))?;
        let data = files
            .remove(tmp)
            .ok_or_else(|| PlatformError::NotFound(tmp.display().to_string()))?;
        files.insert(dst.to_path_buf(), data);
        Ok(())
    }

    async fn atomic_swap(&self, a: &Path, b: &Path) -> PlatformResult<()> {
        let mut files = self
            .files
            .lock()
            .map_err(|_| PlatformError::Other("mutex poisoned".into()))?;
        let va = files
            .remove(a)
            .ok_or_else(|| PlatformError::NotFound(a.display().to_string()))?;
        let vb = files
            .remove(b)
            .ok_or_else(|| PlatformError::NotFound(b.display().to_string()))?;
        files.insert(a.to_path_buf(), vb);
        files.insert(b.to_path_buf(), va);
        Ok(())
    }

    async fn append_exclusive(&self, path: &Path, data: &[u8]) -> PlatformResult<()> {
        let mut files = self
            .files
            .lock()
            .map_err(|_| PlatformError::Other("mutex poisoned".into()))?;
        files
            .entry(path.to_path_buf())
            .or_default()
            .extend_from_slice(data);
        Ok(())
    }

    async fn set_owner_only_acl(&self, _path: &Path, _is_dir: bool) -> PlatformResult<()> {
        Ok(())
    }

    async fn read_jsonl_reverse_64kb(
        &self,
        path: &Path,
        max_bytes: usize,
    ) -> PlatformResult<Vec<String>> {
        let files = self
            .files
            .lock()
            .map_err(|_| PlatformError::Other("mutex poisoned".into()))?;
        let Some(bytes) = files.get(path) else {
            return Ok(Vec::new());
        };
        let cap = max_bytes.min(64 * 1024);
        let slice = if bytes.len() > cap {
            &bytes[bytes.len() - cap..]
        } else {
            bytes.as_slice()
        };
        let text = String::from_utf8_lossy(slice);
        Ok(text
            .lines()
            .rev()
            .filter(|l| !l.is_empty())
            .map(ToString::to_string)
            .collect())
    }

    async fn file_stamp(&self, path: &Path) -> PlatformResult<FileStamp> {
        let files = self
            .files
            .lock()
            .map_err(|_| PlatformError::Other("mutex poisoned".into()))?;
        let data = files
            .get(path)
            .ok_or_else(|| PlatformError::NotFound(path.display().to_string()))?;
        Ok(FileStamp {
            file_id: 1,
            modified_unix_ns: 1_700_000_000_000_000_000,
            size_bytes: data.len() as u64,
        })
    }
}

// ---------------------------------------------------------------------------
// 2.6 MockArchiveAndIsoTooling
// ---------------------------------------------------------------------------

#[derive(Default)]
pub struct MockArchiveAndIsoTooling {
    pub built_isos: Mutex<Vec<PathBuf>>,
}

#[async_trait]
impl ArchiveAndIsoTooling for MockArchiveAndIsoTooling {
    async fn build_nocloud_iso(
        &self,
        out_iso: &Path,
        _user_data: &[u8],
        _meta_data: &[u8],
    ) -> PlatformResult<()> {
        self.built_isos
            .lock()
            .map_err(|_| PlatformError::Other("mutex poisoned".into()))?
            .push(out_iso.to_path_buf());
        Ok(())
    }

    async fn decompress_zstd_sparse(
        &self,
        _src: &Path,
        _dst: &Path,
        _window_log: u32,
        max_bytes: u64,
    ) -> PlatformResult<u64> {
        Ok(max_bytes.min(1024))
    }

    async fn create_zip_0600(
        &self,
        entries: &[ArchiveEntrySpec],
        _out_zip: &Path,
    ) -> PlatformResult<()> {
        for entry in entries {
            validate_archive_member_path(&entry.archive_path)?;
        }
        Ok(())
    }

    async fn extract_archive_safe(
        &self,
        _src: &Path,
        _dst: &Path,
        _timeout_secs: u64,
    ) -> PlatformResult<Vec<PathBuf>> {
        Ok(Vec::new())
    }
}

// ---------------------------------------------------------------------------
// 2.7 MockProcessAndPowerManager
// ---------------------------------------------------------------------------

#[derive(Default)]
pub struct MockProcessAndPowerManager {
    next_id: AtomicU64,
    active_assertions: Mutex<HashMap<u64, PowerAssertionKind>>,
}

#[async_trait]
impl ProcessAndPowerManager for MockProcessAndPowerManager {
    async fn install_signal_handlers(&self, _watchdog_secs: u64) -> PlatformResult<()> {
        Ok(())
    }

    async fn acquire_idle_sleep_inhibit(
        &self,
        reason: &str,
    ) -> PlatformResult<PowerAssertionHandle> {
        let id = self.next_id.fetch_add(1, Ordering::SeqCst) + 1;
        self.active_assertions
            .lock()
            .map_err(|_| PlatformError::Other("mutex poisoned".into()))?
            .insert(id, PowerAssertionKind::IdleSleepInhibit);
        Ok(PowerAssertionHandle {
            id,
            kind: PowerAssertionKind::IdleSleepInhibit,
            reason: reason.to_string(),
        })
    }

    async fn acquire_dictation_latency_assertion(
        &self,
        reason: &str,
    ) -> PlatformResult<PowerAssertionHandle> {
        let id = self.next_id.fetch_add(1, Ordering::SeqCst) + 1;
        self.active_assertions
            .lock()
            .map_err(|_| PlatformError::Other("mutex poisoned".into()))?
            .insert(id, PowerAssertionKind::DictationLatency);
        Ok(PowerAssertionHandle {
            id,
            kind: PowerAssertionKind::DictationLatency,
            reason: reason.to_string(),
        })
    }

    async fn check_assertion_alive(&self, handle: &PowerAssertionHandle) -> PlatformResult<bool> {
        Ok(self
            .active_assertions
            .lock()
            .map_err(|_| PlatformError::Other("mutex poisoned".into()))?
            .contains_key(&handle.id))
    }

    async fn release_assertion(&self, handle: PowerAssertionHandle) -> PlatformResult<()> {
        self.active_assertions
            .lock()
            .map_err(|_| PlatformError::Other("mutex poisoned".into()))?
            .remove(&handle.id);
        Ok(())
    }

    async fn spawn_sanitized(
        &self,
        _spec: SanitizedCommandSpec,
    ) -> PlatformResult<SanitizedCommandOutput> {
        Ok(SanitizedCommandOutput {
            exit_code: Some(0),
            stdout: Vec::new(),
            stderr: Vec::new(),
            timed_out: false,
        })
    }

    async fn ensure_private_runtimes(
        &self,
        storage_dir: &Path,
        _node_major: u32,
        need_uv: bool,
    ) -> PlatformResult<PrivateRuntimePaths> {
        Ok(PrivateRuntimePaths {
            node_bin: Some(storage_dir.join("node")),
            uv_bin: need_uv.then(|| storage_dir.join("uv")),
        })
    }
}

// ---------------------------------------------------------------------------
// 2.8 & 2.9 MockNetworkAndHttp
// ---------------------------------------------------------------------------

#[derive(Default)]
pub struct MockNetworkAndHttp {
    pub vpn_topology: Mutex<Option<VpnTopology>>,
    pub canned_responses: Mutex<VecDeque<EphemeralHttpResponse>>,
    pub recorded_requests: Mutex<Vec<EphemeralHttpRequest>>,
    pub opened_urls: Mutex<Vec<String>>,
}

struct MockOAuthListener {
    port: u16,
    cancelled: AtomicBool,
}

#[async_trait]
impl LoopbackOAuthListener for MockOAuthListener {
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
        let mut query_params = BTreeMap::new();
        query_params.insert("code".into(), "mock-oauth-code".into());
        query_params.insert("state".into(), expected_state.into());
        Ok(OAuthCallbackResult {
            raw_path: format!("/callback?code=mock-oauth-code&state={expected_state}"),
            query_params,
        })
    }

    async fn cancel(&self) -> PlatformResult<()> {
        self.cancelled.store(true, Ordering::SeqCst);
        Ok(())
    }
}

#[async_trait]
impl NetworkAndTelemetry for MockNetworkAndHttp {
    async fn classify_vpn(&self) -> PlatformResult<VpnTopology> {
        Ok(self
            .vpn_topology
            .lock()
            .ok()
            .and_then(|g| *g)
            .unwrap_or(VpnTopology::None))
    }

    async fn list_host_interface_ips(&self) -> PlatformResult<Vec<IpAddr>> {
        Ok(vec![
            IpAddr::V4(Ipv4Addr::LOCALHOST),
            IpAddr::V4(Ipv4Addr::new(192, 168, 1, 50)),
        ])
    }

    async fn collect_host_telemetry(
        &self,
        _storage_path: Option<&Path>,
    ) -> PlatformResult<HostTelemetry> {
        Ok(HostTelemetry {
            os_version: "MockOS 1.0".into(),
            hardware_model: "MockWorkstation".into(),
            processor_brand: "Mock x86_64".into(),
            physical_ram_bytes: 16 * 1024 * 1024 * 1024,
            logical_cpus: 8,
            locale: "en-US".into(),
            timezone: "UTC".into(),
            free_disk_bytes: 120 * 1024 * 1024 * 1024,
        })
    }
}

#[async_trait]
impl EphemeralHttpClient for MockNetworkAndHttp {
    fn pool_policy(&self) -> HttpPoolPolicy {
        HttpPoolPolicy::default()
    }

    async fn send_request(
        &self,
        req: EphemeralHttpRequest,
    ) -> PlatformResult<EphemeralHttpResponse> {
        self.recorded_requests
            .lock()
            .map_err(|_| PlatformError::Other("mutex poisoned".into()))?
            .push(req);
        if let Some(resp) = self
            .canned_responses
            .lock()
            .map_err(|_| PlatformError::Other("mutex poisoned".into()))?
            .pop_front()
        {
            return Ok(resp);
        }
        Ok(EphemeralHttpResponse {
            status: 200,
            headers: BTreeMap::new(),
            body: br#"{"ok":true}"#.to_vec(),
            resolved_remote_ip: Some(IpAddr::V4(Ipv4Addr::new(93, 184, 216, 34))),
        })
    }

    async fn open_external_https(&self, url: &str) -> PlatformResult<()> {
        if !url.starts_with("https://") {
            return Err(PlatformError::InvalidInput(
                "external URL must use https://".into(),
            ));
        }
        self.opened_urls
            .lock()
            .map_err(|_| PlatformError::Other("mutex poisoned".into()))?
            .push(url.to_string());
        Ok(())
    }
}

#[async_trait]
impl LoopbackOAuthServer for MockNetworkAndHttp {
    async fn bind_ipv4_loopback_oauth(
        &self,
        preferred_port: Option<u16>,
        _timeout_secs: u64,
        _completion_html: &str,
    ) -> PlatformResult<Box<dyn LoopbackOAuthListener>> {
        Ok(Box::new(MockOAuthListener {
            port: preferred_port.unwrap_or(43123),
            cancelled: AtomicBool::new(false),
        }))
    }
}

// ---------------------------------------------------------------------------
// 2.10 MockVolumeAndApps
// ---------------------------------------------------------------------------

pub struct MockVolumeAndApps {
    tx: broadcast::Sender<VolumeEvent>,
}

impl Default for MockVolumeAndApps {
    fn default() -> Self {
        let (tx, _) = broadcast::channel(16);
        Self { tx }
    }
}

#[async_trait]
impl VolumeWatcher for MockVolumeAndApps {
    async fn subscribe_volume_events(&self) -> PlatformResult<broadcast::Receiver<VolumeEvent>> {
        Ok(self.tx.subscribe())
    }
}

#[async_trait]
impl AppDiscovery for MockVolumeAndApps {
    async fn scan_installed_apps(&self) -> PlatformResult<Vec<DiscoveredApp>> {
        Ok(Vec::new())
    }

    async fn discover_companion_client(&self) -> PlatformResult<Option<CompanionClientInfo>> {
        Ok(None)
    }

    async fn inspect_staged_asset(&self, path: &Path) -> PlatformResult<StagedAssetStatus> {
        Ok(StagedAssetStatus {
            path: path.to_path_buf(),
            byte_size: 0,
            growing: false,
            stalled: false,
        })
    }
}

// ---------------------------------------------------------------------------
// 2.11 MockPresenceAndTray
// ---------------------------------------------------------------------------

pub struct MockPresenceAndTray {
    appearance_tx: broadcast::Sender<AppearanceSnapshot>,
    appearance: Mutex<AppearanceSnapshot>,
    pub tray_state: Mutex<TrayVisualState>,
}

impl Default for MockPresenceAndTray {
    fn default() -> Self {
        let (appearance_tx, _) = broadcast::channel(16);
        Self {
            appearance_tx,
            appearance: Mutex::new(AppearanceSnapshot {
                dark_mode: false,
                reduce_motion: false,
                dpi_scale: 1.0,
                window_occluded: false,
                locale: "en".into(),
            }),
            tray_state: Mutex::new(TrayVisualState::Active),
        }
    }
}

#[async_trait]
impl AppPresenceAndTray for MockPresenceAndTray {
    async fn acquire_single_instance(
        &self,
        lock_path: &Path,
        _timeout_ms: u64,
    ) -> PlatformResult<SingleInstanceGuard> {
        Ok(SingleInstanceGuard {
            lock_path: lock_path.to_path_buf(),
            pid: std::process::id(),
        })
    }

    async fn activate_existing_instance(&self) -> PlatformResult<()> {
        Ok(())
    }

    async fn set_tray_mode(&self, _tray_only: bool) -> PlatformResult<()> {
        Ok(())
    }

    async fn set_autostart(&self, enabled: bool) -> PlatformResult<AutostartOutcome> {
        Ok(if enabled {
            AutostartOutcome::Configured
        } else {
            AutostartOutcome::Removed
        })
    }

    async fn set_tray_icon(
        &self,
        state: TrayVisualState,
        _tooltip: &str,
        _a11y_label: &str,
    ) -> PlatformResult<()> {
        *self
            .tray_state
            .lock()
            .map_err(|_| PlatformError::Other("mutex poisoned".into()))? = state;
        Ok(())
    }

    async fn current_appearance(&self) -> PlatformResult<AppearanceSnapshot> {
        self.appearance
            .lock()
            .map(|g| g.clone())
            .map_err(|_| PlatformError::Other("mutex poisoned".into()))
    }

    async fn window_occlusion_and_theme_stream(
        &self,
    ) -> PlatformResult<broadcast::Receiver<AppearanceSnapshot>> {
        Ok(self.appearance_tx.subscribe())
    }

    async fn show_modal_alert(&self, _spec: ModalAlertSpec) -> PlatformResult<ModalAlertOutcome> {
        Ok(ModalAlertOutcome {
            primary_clicked: false,
            suppressed: false,
        })
    }

    async fn open_file_dialog(&self, _spec: FileDialogSpec) -> PlatformResult<Option<PathBuf>> {
        Ok(None)
    }

    async fn open_terminal_command(&self, _command: &str) -> PlatformResult<()> {
        Ok(())
    }

    async fn reveal_in_file_manager(&self, _path: &Path) -> PlatformResult<()> {
        Ok(())
    }

    async fn trigger_haptic(&self, _pattern: HapticPattern) -> PlatformResult<()> {
        Ok(())
    }
}

// ---------------------------------------------------------------------------
// 2.12 MockInputAndAccessibility
// ---------------------------------------------------------------------------

pub struct MockInputAndAccessibility {
    input_tx: broadcast::Sender<InputEvent>,
    revision: AtomicU64,
    pub secure_keyboard_locked: AtomicBool,
    pub injected_text: Mutex<Vec<String>>,
}

impl Default for MockInputAndAccessibility {
    fn default() -> Self {
        let (input_tx, _) = broadcast::channel(64);
        Self {
            input_tx,
            revision: AtomicU64::new(0),
            secure_keyboard_locked: AtomicBool::new(false),
            injected_text: Mutex::new(Vec::new()),
        }
    }
}

#[async_trait]
impl InputAndAccessibility for MockInputAndAccessibility {
    async fn subscribe_input_events(&self) -> PlatformResult<broadcast::Receiver<InputEvent>> {
        Ok(self.input_tx.subscribe())
    }

    async fn set_swallow_keys(&self, _keys: Vec<u32>) -> PlatformResult<()> {
        Ok(())
    }

    fn user_input_revision(&self) -> u64 {
        self.revision.load(Ordering::SeqCst)
    }

    async fn is_secure_keyboard_locked(&self) -> PlatformResult<bool> {
        Ok(self.secure_keyboard_locked.load(Ordering::SeqCst))
    }

    async fn check_tap_health(&self) -> PlatformResult<bool> {
        Ok(true)
    }

    async fn send_unicode_chunks(
        &self,
        text: &str,
        max_utf16_per_chunk: usize,
    ) -> PlatformResult<()> {
        if max_utf16_per_chunk == 0 || max_utf16_per_chunk > 20 {
            return Err(PlatformError::InvalidInput(
                "max_utf16_per_chunk must be in 1..=20".into(),
            ));
        }
        self.injected_text
            .lock()
            .map_err(|_| PlatformError::Other("mutex poisoned".into()))?
            .push(text.to_string());
        Ok(())
    }

    async fn send_shift_return(&self) -> PlatformResult<()> {
        Ok(())
    }

    async fn send_paste_shortcut(&self) -> PlatformResult<()> {
        Ok(())
    }

    async fn send_chord_breaker(&self) -> PlatformResult<()> {
        Ok(())
    }

    async fn query_focus_snapshot(&self, _timeout_ms: u64) -> PlatformResult<FocusSnapshot> {
        Ok(FocusSnapshot {
            app_pid: std::process::id(),
            app_id: "app.dictator-liberated.mock-editor".into(),
            app_name: "Mock Editor".into(),
            exe_path: None,
            element_role: Some("TextArea".into()),
            is_password_or_secure: false,
            is_web_document: false,
            caret_rect: Some(RectF {
                x: 100.0,
                y: 200.0,
                width: 2.0,
                height: 18.0,
            }),
            field_rect: Some(RectF {
                x: 80.0,
                y: 180.0,
                width: 400.0,
                height: 120.0,
            }),
            preceding_3_chars: Some("hi ".into()),
            off_focus: false,
        })
    }

    async fn mutate_focused_text(
        &self,
        _new_value: &str,
        _selection: Option<(usize, usize)>,
    ) -> PlatformResult<()> {
        Ok(())
    }

    async fn reactivate_app(&self, _pid: u32, _timeout_ms: u64) -> PlatformResult<()> {
        Ok(())
    }

    async fn run_ui_automation(
        &self,
        _cmd: UiAutomationCommand,
    ) -> PlatformResult<UiAutomationResult> {
        Ok(UiAutomationResult {
            ok: true,
            payload: serde_json::json!({}),
        })
    }
}

// ---------------------------------------------------------------------------
// 2.13 MockAudioCaptureAndMute
// ---------------------------------------------------------------------------

#[derive(Default)]
pub struct MockAudioCaptureAndMute {
    pub output_silenced: AtomicBool,
    pub played_wavs: Mutex<Vec<Vec<u8>>>,
}

impl MockAudioCaptureAndMute {
    #[must_use]
    pub fn played_wav_count(&self) -> usize {
        self.played_wavs.lock().map(|g| g.len()).unwrap_or(0)
    }

    #[must_use]
    pub fn played_wavs(&self) -> Vec<Vec<u8>> {
        self.played_wavs
            .lock()
            .map(|g| g.clone())
            .unwrap_or_default()
    }

    #[must_use]
    pub fn take_played_wavs(&self) -> Vec<Vec<u8>> {
        self.played_wavs
            .lock()
            .map(|mut g| std::mem::take(&mut *g))
            .unwrap_or_default()
    }
}

#[async_trait]
impl AudioCaptureAndMute for MockAudioCaptureAndMute {
    async fn list_input_devices(&self) -> PlatformResult<Vec<AudioInputDevice>> {
        Ok(vec![AudioInputDevice {
            uid: "mock-builtin-mic".into(),
            name: "Mock Built-In Microphone".into(),
            transport: AudioTransportKind::BuiltIn,
            is_default: true,
        }])
    }

    async fn default_input_device(&self) -> PlatformResult<Option<AudioInputDevice>> {
        Ok(Some(AudioInputDevice {
            uid: "mock-builtin-mic".into(),
            name: "Mock Built-In Microphone".into(),
            transport: AudioTransportKind::BuiltIn,
            is_default: true,
        }))
    }

    async fn lid_state(&self) -> PlatformResult<LidState> {
        Ok(LidState::Open)
    }

    async fn start_capture_16khz_mono(
        &self,
        _device_uid: Option<&str>,
    ) -> PlatformResult<Box<dyn AudioCaptureStream>> {
        let (tx, rx) = mpsc::channel(8);
        let _ = tx.try_send(vec![0.0_f32; 1600]);
        Ok(Box::new(ChannelAudioCaptureStream::new(rx)))
    }

    async fn mute_default_output_verified(&self) -> PlatformResult<SilencedOutputToken> {
        self.output_silenced.store(true, Ordering::SeqCst);
        Ok(SilencedOutputToken {
            device_uid: "mock-default-sink".into(),
            previous_muted: false,
            previous_volume_scalar: Some(0.5),
            used_hardware_mute: true,
        })
    }

    async fn restore_output_if_still_silenced(
        &self,
        _token: &SilencedOutputToken,
    ) -> PlatformResult<bool> {
        Ok(self.output_silenced.swap(false, Ordering::SeqCst))
    }

    async fn play_wav_bytes(&self, wav_bytes: Vec<u8>) -> PlatformResult<()> {
        if !wav_bytes.is_empty() {
            self.played_wavs
                .lock()
                .map_err(|_| PlatformError::Other("mutex poisoned".into()))?
                .push(wav_bytes);
        }
        Ok(())
    }
}

// ---------------------------------------------------------------------------
// 2.14 MockClipboardGuard
// ---------------------------------------------------------------------------

pub struct MockClipboardGuard {
    change_count: AtomicU64,
    state: Mutex<(Vec<ClipboardFlavor>, Option<String>)>,
}

impl Default for MockClipboardGuard {
    fn default() -> Self {
        Self {
            change_count: AtomicU64::new(1),
            state: Mutex::new((
                vec![ClipboardFlavor {
                    mime_or_format: "text/plain;charset=utf-8".into(),
                    bytes: b"initial clipboard".to_vec(),
                    synthesized_fallback: false,
                }],
                None,
            )),
        }
    }
}

impl MockClipboardGuard {
    pub fn set_concealed_marker(&self, marker: Option<String>) {
        if let Ok(mut guard) = self.state.lock() {
            guard.1 = marker;
            self.change_count.fetch_add(1, Ordering::SeqCst);
        }
    }
}

#[async_trait]
impl ClipboardGuard for MockClipboardGuard {
    async fn capture_snapshot(&self) -> PlatformResult<ClipboardSnapshot> {
        let count = self.change_count.load(Ordering::SeqCst);
        let guard = self
            .state
            .lock()
            .map_err(|_| PlatformError::Other("mutex poisoned".into()))?;
        Ok(ClipboardSnapshot {
            change_count: count,
            is_restorable: guard.1.is_none(),
            concealed_reason: guard.1.clone(),
            flavors: guard.0.clone(),
        })
    }

    async fn write_transient_text(&self, text: &str) -> PlatformResult<u64> {
        let mut guard = self
            .state
            .lock()
            .map_err(|_| PlatformError::Other("mutex poisoned".into()))?;
        guard.0 = vec![ClipboardFlavor {
            mime_or_format: "text/plain;charset=utf-8".into(),
            bytes: text.as_bytes().to_vec(),
            synthesized_fallback: false,
        }];
        guard.1 = None;
        Ok(self.change_count.fetch_add(1, Ordering::SeqCst) + 1)
    }

    async fn change_count(&self) -> PlatformResult<u64> {
        Ok(self.change_count.load(Ordering::SeqCst))
    }

    async fn restore_if_unchanged(&self, snapshot: &ClipboardSnapshot) -> PlatformResult<bool> {
        if !snapshot.is_restorable {
            return Ok(false);
        }
        let current = self.change_count.load(Ordering::SeqCst);
        // Only restore if clipboard has not been modified externally since snapshot+transient write
        // or exact snapshot match. Here we check strict equality with expected transient count.
        let mut guard = self
            .state
            .lock()
            .map_err(|_| PlatformError::Other("mutex poisoned".into()))?;
        if current > snapshot.change_count + 1 {
            return Ok(false);
        }
        guard.0 = snapshot.flavors.clone();
        guard.1 = snapshot.concealed_reason.clone();
        self.change_count.fetch_add(1, Ordering::SeqCst);
        Ok(true)
    }
}

// ---------------------------------------------------------------------------
// 2.15 MockOverlayAndRasterizer
// ---------------------------------------------------------------------------

#[derive(Default)]
pub struct MockOverlayAndRasterizer {
    pub announcements: Mutex<Vec<(String, bool)>>,
}

#[async_trait]
impl OverlayAndRasterizer for MockOverlayAndRasterizer {
    async fn list_monitors(&self) -> PlatformResult<Vec<MonitorFrame>> {
        Ok(vec![MonitorFrame {
            index: 0,
            name: "MockPrimary".into(),
            bounds: RectF {
                x: 0.0,
                y: 0.0,
                width: 1920.0,
                height: 1080.0,
            },
            work_area: RectF {
                x: 0.0,
                y: 32.0,
                width: 1920.0,
                height: 1048.0,
            },
            scale_factor: 1.0,
            is_primary: true,
        }])
    }

    async fn pointer_screen_index(&self) -> PlatformResult<usize> {
        Ok(0)
    }

    async fn configure_overlay_panel(&self, _spec: OverlayPanelSpec) -> PlatformResult<()> {
        Ok(())
    }

    async fn rasterize_text_to_png(&self, _spec: RasterizeTextSpec) -> PlatformResult<Vec<u8>> {
        Ok(MOCK_1X1_PNG.to_vec())
    }

    async fn announce_screen_reader(&self, message: &str, assertive: bool) -> PlatformResult<()> {
        self.announcements
            .lock()
            .map_err(|_| PlatformError::Other("mutex poisoned".into()))?
            .push((message.to_string(), assertive));
        Ok(())
    }
}

// ---------------------------------------------------------------------------
// 2.16 MockPermissionsAndViewport
// ---------------------------------------------------------------------------

pub struct MockPermissionsAndViewport {
    session_tx: broadcast::Sender<SessionLockEvent>,
    pub grants: Mutex<HashMap<OsPermissionKind, PermissionGrantState>>,
}

impl Default for MockPermissionsAndViewport {
    fn default() -> Self {
        let (session_tx, _) = broadcast::channel(16);
        let mut grants = HashMap::new();
        grants.insert(OsPermissionKind::Microphone, PermissionGrantState::Granted);
        grants.insert(
            OsPermissionKind::Accessibility,
            PermissionGrantState::Granted,
        );
        grants.insert(
            OsPermissionKind::SpeechRecognition,
            PermissionGrantState::Granted,
        );
        grants.insert(OsPermissionKind::Automation, PermissionGrantState::Granted);
        Self {
            session_tx,
            grants: Mutex::new(grants),
        }
    }
}

struct MockVmViewportSession {
    ws_url: Option<String>,
    takeover: AtomicBool,
}

#[async_trait]
impl VmViewportSession for MockVmViewportSession {
    fn ws_bridge_url(&self) -> Option<String> {
        self.ws_url.clone()
    }

    async fn set_takeover(&self, active: bool) -> PlatformResult<()> {
        self.takeover.store(active, Ordering::SeqCst);
        Ok(())
    }

    async fn is_takeover_active(&self) -> bool {
        self.takeover.load(Ordering::SeqCst)
    }

    async fn send_pointer(&self, _ev: ViewportPointerEvent) -> PlatformResult<()> {
        Ok(())
    }

    async fn send_key(&self, ev: ViewportKeyEvent) -> PlatformResult<()> {
        if ev.is_takeover_release_chord() {
            self.takeover.store(false, Ordering::SeqCst);
        }
        Ok(())
    }

    async fn close(self: Box<Self>) -> PlatformResult<()> {
        Ok(())
    }
}

#[async_trait]
impl PermissionsSessionAndViewport for MockPermissionsAndViewport {
    async fn check_permission(
        &self,
        kind: OsPermissionKind,
    ) -> PlatformResult<PermissionGrantState> {
        Ok(self
            .grants
            .lock()
            .map_err(|_| PlatformError::Other("mutex poisoned".into()))?
            .get(&kind)
            .copied()
            .unwrap_or(PermissionGrantState::NotDetermined))
    }

    async fn request_permission(
        &self,
        kind: OsPermissionKind,
    ) -> PlatformResult<PermissionGrantState> {
        self.check_permission(kind).await
    }

    async fn open_permission_settings(&self, _kind: OsPermissionKind) -> PlatformResult<()> {
        Ok(())
    }

    async fn repair_stale_permission(&self, kind: OsPermissionKind) -> PlatformResult<()> {
        self.grants
            .lock()
            .map_err(|_| PlatformError::Other("mutex poisoned".into()))?
            .insert(kind, PermissionGrantState::Granted);
        Ok(())
    }

    async fn subscribe_session_events(
        &self,
    ) -> PlatformResult<broadcast::Receiver<SessionLockEvent>> {
        Ok(self.session_tx.subscribe())
    }

    async fn attach_vm_viewport(
        &self,
        config: VncViewportConfig,
    ) -> PlatformResult<Box<dyn VmViewportSession>> {
        let ws_url = config
            .loopback_ws_port
            .map(|p| format!("ws://127.0.0.1:{p}/vnc"));
        Ok(Box::new(MockVmViewportSession {
            ws_url,
            takeover: AtomicBool::new(!config.passive_view_only),
        }))
    }
}

// ---------------------------------------------------------------------------
// 2.17 MockHostScriptsAndMedia
// ---------------------------------------------------------------------------

#[derive(Default)]
pub struct MockHostScriptsAndMedia {
    pub executed_scripts: Mutex<Vec<HostScriptRequest>>,
}

#[async_trait]
impl HostScriptsAndLocalMedia for MockHostScriptsAndMedia {
    async fn execute_host_script(
        &self,
        req: HostScriptRequest,
        _timeout_secs: u64,
    ) -> PlatformResult<HostScriptOutput> {
        self.executed_scripts
            .lock()
            .map_err(|_| PlatformError::Other("mutex poisoned".into()))?
            .push(req);
        Ok(HostScriptOutput {
            exit_code: 0,
            stdout: "ok".into(),
            stderr: String::new(),
            result: serde_json::json!({"ok": true}),
        })
    }

    async fn invoke_media_worker(
        &self,
        req: MediaWorkerRequest,
    ) -> PlatformResult<MediaWorkerResponse> {
        Ok(match req {
            MediaWorkerRequest::InspectImage { .. } => MediaWorkerResponse::ImageBrief {
                width: 640,
                height: 480,
                caption_or_summary: "mock image".into(),
            },
            MediaWorkerRequest::ExtractVideoFrames { .. } => MediaWorkerResponse::VideoBrief {
                duration_ms: 1000,
                frame_count: 1,
                summary: "mock video".into(),
            },
            MediaWorkerRequest::OcrImage { .. } => MediaWorkerResponse::OcrResult {
                text: "mock ocr".into(),
            },
            MediaWorkerRequest::DetectBarcodes { .. } => {
                MediaWorkerResponse::BarcodeResult { payloads: vec![] }
            }
            MediaWorkerRequest::DominantColors { .. } => MediaWorkerResponse::DominantColors {
                hex_colors: vec!["#2563EB".into()],
            },
            MediaWorkerRequest::DetectLanguage { .. } => MediaWorkerResponse::LanguageDetect {
                language: Some("en".into()),
                confidence: 0.99,
            },
        })
    }
}

use std::sync::Arc;

use crate::archive::ArchiveAndIsoTooling;
use crate::audio::AudioCaptureAndMute;
use crate::clipboard::ClipboardGuard;
use crate::fs::{AtomicFs, FsVolumeInspector};
use crate::input::InputAndAccessibility;
use crate::network::{EphemeralHttpClient, LoopbackOAuthServer, NetworkAndTelemetry};
use crate::overlay::OverlayAndRasterizer;
use crate::permissions_viewport::PermissionsSessionAndViewport;
use crate::presence::AppPresenceAndTray;
use crate::process::ProcessAndPowerManager;
use crate::relocation::RelocationAndUpdater;
use crate::scripts_media::{
    HostIdeBridge, HostScriptsAndLocalMedia, NotesAdapter, RemindersAdapter, VisualCompanionShm,
};
use crate::trust::{PackageVerifier, PeerTrustVerifier};
use crate::vault::SecretVault;
use crate::vm::VmDriver;
use crate::volumes_apps::{AppDiscovery, VolumeWatcher};

/// Unified bundle exposing all 17 abstract OS capability contracts and optional adapters.
pub trait PlatformServices: Send + Sync {
    fn platform_name(&self) -> &'static str;

    fn vm_driver(&self) -> Arc<dyn VmDriver>;
    fn secret_vault(&self) -> Arc<dyn SecretVault>;
    fn peer_trust(&self) -> Arc<dyn PeerTrustVerifier>;
    fn package_verifier(&self) -> Arc<dyn PackageVerifier>;
    fn relocation(&self) -> Arc<dyn RelocationAndUpdater>;
    fn fs_inspector(&self) -> Arc<dyn FsVolumeInspector>;
    fn atomic_fs(&self) -> Arc<dyn AtomicFs>;
    fn archive_iso(&self) -> Arc<dyn ArchiveAndIsoTooling>;
    fn process_power(&self) -> Arc<dyn ProcessAndPowerManager>;
    fn network_telemetry(&self) -> Arc<dyn NetworkAndTelemetry>;
    fn http_client(&self) -> Arc<dyn EphemeralHttpClient>;
    fn loopback_oauth(&self) -> Arc<dyn LoopbackOAuthServer>;
    fn volume_watcher(&self) -> Arc<dyn VolumeWatcher>;
    fn app_discovery(&self) -> Arc<dyn AppDiscovery>;
    fn presence_tray(&self) -> Arc<dyn AppPresenceAndTray>;
    fn input_accessibility(&self) -> Arc<dyn InputAndAccessibility>;
    fn audio(&self) -> Arc<dyn AudioCaptureAndMute>;
    fn clipboard(&self) -> Arc<dyn ClipboardGuard>;
    fn overlay_rasterizer(&self) -> Arc<dyn OverlayAndRasterizer>;
    fn permissions_viewport(&self) -> Arc<dyn PermissionsSessionAndViewport>;
    fn host_scripts_media(&self) -> Arc<dyn HostScriptsAndLocalMedia>;

    // Optional adapters (absent => None, callers return UnsupportedOnPlatform)
    fn notes_adapter(&self) -> Option<Arc<dyn NotesAdapter>> {
        None
    }
    fn reminders_adapter(&self) -> Option<Arc<dyn RemindersAdapter>> {
        None
    }
    fn host_ide_bridge(&self) -> Option<Arc<dyn HostIdeBridge>> {
        None
    }
    fn visual_companion_shm(&self) -> Option<Arc<dyn VisualCompanionShm>> {
        None
    }
}

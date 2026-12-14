pub mod archive;
pub mod audio;
pub mod bundle;
pub mod clipboard;
pub mod error;
pub mod fs;
pub mod input;
pub mod iso9660;
pub mod mock;
pub mod network;
pub mod overlay;
pub mod permissions_viewport;
pub mod presence;
pub mod process;
pub mod relocation;
pub mod scripts_media;
pub mod trust;
pub mod vault;
pub mod vm;
pub mod volumes_apps;
pub mod ws_bridge;

pub use archive::{validate_archive_member_path, ArchiveAndIsoTooling, ArchiveEntrySpec};
pub use audio::{
    AudioCaptureAndMute, AudioCaptureStream, AudioInputDevice, AudioTransportKind,
    ChannelAudioCaptureStream, LidState, SilencedOutputToken,
};
pub use bundle::PlatformServices;
pub use clipboard::{ClipboardFlavor, ClipboardGuard, ClipboardSnapshot};
pub use error::{PlatformError, PlatformResult};
pub use fs::{AtomicFs, FileStamp, FsVolumeInspector, VolumeCapabilities};
pub use input::{
    FocusSnapshot, InputAndAccessibility, InputChannelKind, InputEvent, KeyAction, RectF,
    UiAutomationCommand, UiAutomationResult,
};
pub use iso9660::{build_nocloud_seed_iso_bytes, write_nocloud_seed_iso};
pub use mock::MockPlatformBundle;
pub use network::{
    EphemeralHttpClient, EphemeralHttpRequest, EphemeralHttpResponse, EphemeralHttpStreamResponse,
    HostTelemetry, HttpMethod, HttpPoolPolicy, LoopbackOAuthListener, LoopbackOAuthServer,
    NetworkAndTelemetry, OAuthCallbackResult, VpnTopology,
};
pub use overlay::{
    MonitorFrame, OverlayAndRasterizer, OverlayPanelSpec, OverlayWindowLevel, RasterizeTextSpec,
};
pub use permissions_viewport::{
    OsPermissionKind, PermissionGrantState, PermissionsSessionAndViewport, SessionLockEvent,
    ViewportKeyEvent, ViewportPointerEvent, VmViewportSession, VncViewportConfig,
};
pub use presence::{
    AppPresenceAndTray, AppearanceSnapshot, AutostartOutcome, FileDialogSpec, HapticPattern,
    ModalAlertOutcome, ModalAlertSpec, SingleInstanceGuard, TrayVisualState,
};
pub use process::{
    PowerAssertionHandle, PowerAssertionKind, PrivateRuntimePaths, ProcessAndPowerManager,
    SanitizedCommandOutput, SanitizedCommandSpec,
};
pub use relocation::{RelocationAndUpdater, RelocationState};
pub use scripts_media::{
    HostIdeBridge, HostScriptKind, HostScriptOutput, HostScriptRequest, HostScriptsAndLocalMedia,
    MediaWorkerRequest, MediaWorkerResponse, NotesAdapter, RemindersAdapter, VisualCompanionShm,
};
pub use trust::{
    PackageVerifier, PeerCredential, PeerTrustVerifier, PeerVerdict, VerifiedPackageMetadata,
};
pub use vault::{SecretVault, SlotKind, SlotRead, SlotWrite};
pub use vm::{
    DiskAttachment, DiskKind, SharedDir, VmBootSpec, VmDriver, VmExitStatus, VmInstance, VmState,
    VsockConnection, VsockListener, VsockStream,
};
pub use volumes_apps::{
    AppCapabilityProfile, AppDiscovery, CompanionClientInfo, DiscoveredApp, StagedAssetStatus,
    VolumeEvent, VolumeEventKind, VolumeWatcher,
};
pub use ws_bridge::{compute_websocket_accept, VncWsBridgeHandle, MAX_VIEWPORT_EVENT_QUEUE};

#[cfg(test)]
mod tests {
    use std::path::PathBuf;
    use std::sync::atomic::Ordering;

    use super::*;

    #[tokio::test]
    async fn mock_bundle_exposes_all_contracts_and_optional_adapters_absent() {
        let bundle = MockPlatformBundle::new();
        assert_eq!(bundle.platform_name(), "mock");
        assert!(bundle.notes_adapter().is_none());
        assert!(bundle.reminders_adapter().is_none());
        assert!(bundle.host_ide_bridge().is_none());
        assert!(bundle.visual_companion_shm().is_none());

        let policy = bundle.http_client().pool_policy();
        assert!(policy.zero_cookies);
        assert!(policy.zero_url_cache);
        assert!(policy.zero_os_credentials);
        assert_eq!(policy.max_conns_per_host, 4);
    }

    #[tokio::test]
    async fn secret_vault_non_interactive_lock_and_8_slot_rotation() {
        let bundle = MockPlatformBundle::new();
        let vault = &bundle.vault;

        vault.locked.store(true, Ordering::SeqCst);
        let err = vault
            .probe_unlocked_non_interactive()
            .await
            .expect_err("locked vault must return VaultLocked");
        assert!(matches!(err, PlatformError::VaultLocked));

        vault.locked.store(false, Ordering::SeqCst);
        vault.probe_unlocked_non_interactive().await.unwrap();

        // Fill slots 0..8 with foreign-owned items so writer falls back to spare slot
        for idx in 0..8 {
            vault.insert_foreign_slot("svc", &format!("seal.slot.{idx}"), "foreign");
        }
        let written = vault
            .write_owned_slot("svc", "seal", 8, "caller-secret")
            .await
            .unwrap();
        assert_eq!(written.slot, SlotKind::Spare);

        let read = vault.read_owned_slot("svc", "seal", 8).await.unwrap();
        assert_eq!(read.slot, Some(SlotKind::Spare));
        assert_eq!(read.foreign_slots_skipped, 8);
        assert_eq!(read.value.unwrap().as_str(), "caller-secret");
    }

    #[tokio::test]
    async fn peer_trust_cache_is_bounded_to_64_entries() {
        let bundle = MockPlatformBundle::new();
        let self_pid = std::process::id();
        for offset in 1..=100_u32 {
            let pid = self_pid.wrapping_add(offset);
            let cred = PeerCredential {
                pid,
                uid: Some(1000),
                gid: Some(1000),
                exe_path: Some(PathBuf::from("/usr/bin/test")),
                token_bytes: vec![],
            };
            let verdict = bundle.peer_trust().verify_ipc_peer(&cred).await.unwrap();
            assert_eq!(verdict, PeerVerdict::Stranger);
        }
        assert_eq!(bundle.peer_trust.cached_len(), 64);
    }

    #[tokio::test]
    async fn clipboard_guard_skips_concealed_snapshots_and_restores_clean_ones() {
        let bundle = MockPlatformBundle::new();
        bundle
            .clipboard
            .set_concealed_marker(Some("org.nspasteboard.ConcealedType".into()));
        let concealed = bundle.clipboard().capture_snapshot().await.unwrap();
        assert!(!concealed.is_restorable);
        assert!(!bundle
            .clipboard()
            .restore_if_unchanged(&concealed)
            .await
            .unwrap());

        bundle.clipboard.set_concealed_marker(None);
        let clean = bundle.clipboard().capture_snapshot().await.unwrap();
        assert!(clean.is_restorable);
        bundle
            .clipboard()
            .write_transient_text("dictated phrase")
            .await
            .unwrap();
        assert!(bundle
            .clipboard()
            .restore_if_unchanged(&clean)
            .await
            .unwrap());
    }

    #[test]
    fn archive_member_path_validation_rejects_traversal_and_oversized() {
        assert!(validate_archive_member_path("valid/path.txt").is_ok());
        assert!(validate_archive_member_path("").is_err());
        assert!(validate_archive_member_path("/etc/passwd").is_err());
        assert!(validate_archive_member_path("../escape").is_err());
        assert!(validate_archive_member_path("a/../b").is_err());
        assert!(validate_archive_member_path(&"a".repeat(201)).is_err());
    }

    #[tokio::test]
    async fn vsock_privileged_port_and_viewport_release_chord() {
        let (s, _) = tokio::io::duplex(64);
        let priv_conn = VsockConnection {
            peer_cid: 3,
            peer_port: 512,
            stream: Box::new(s),
        };
        assert!(priv_conn.peer_is_privileged_port());

        let (s2, _) = tokio::io::duplex(64);
        let unpriv_conn = VsockConnection {
            peer_cid: 3,
            peer_port: 1024,
            stream: Box::new(s2),
        };
        assert!(!unpriv_conn.peer_is_privileged_port());

        let chord = ViewportKeyEvent {
            keysym_or_vk: 0,
            pressed: true,
            ctrl: true,
            alt: true,
            shift: false,
            super_key: false,
        };
        assert!(chord.is_takeover_release_chord());

        let shifted = ViewportKeyEvent {
            shift: true,
            ..chord
        };
        assert!(!shifted.is_takeover_release_chord());
    }
}

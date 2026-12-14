//! Linux x86_64 (X11/Wayland) implementation of all 17 abstract OS capability contracts.

#[cfg(target_os = "linux")]
pub mod app_discovery;
#[cfg(target_os = "linux")]
pub mod archive_iso;
#[cfg(target_os = "linux")]
pub mod audio_pipewire;
#[cfg(target_os = "linux")]
pub mod clipboard_x11_wayland;
#[cfg(target_os = "linux")]
pub mod fs_atomic;
#[cfg(target_os = "linux")]
pub mod global_shortcuts;
#[cfg(target_os = "linux")]
pub mod host_scripts;
#[cfg(target_os = "linux")]
pub mod http_client;
#[cfg(target_os = "linux")]
pub mod input_x11_wayland;
#[cfg(target_os = "linux")]
pub mod media_worker;
#[cfg(target_os = "linux")]
pub mod network_telemetry;
#[cfg(target_os = "linux")]
pub mod overlay_raster;
#[cfg(target_os = "linux")]
pub mod peer_trust;
#[cfg(target_os = "linux")]
pub mod permissions_session;
#[cfg(target_os = "linux")]
pub mod presence_tray;
#[cfg(target_os = "linux")]
pub mod process_power;
#[cfg(target_os = "linux")]
pub mod relocation;
#[cfg(target_os = "linux")]
pub mod vault_secret_service;
#[cfg(target_os = "linux")]
pub mod vm_qemu;
#[cfg(target_os = "linux")]
pub mod volume_watcher;

pub mod metadata {
    pub const TARGET_OS: &str = "linux";
    pub const TARGET_ARCH: &str = std::env::consts::ARCH;
}

#[cfg(target_os = "linux")]
mod imp {
    use std::sync::Arc;

    use dictator_liberated_platform_common::{
        AppDiscovery, AppPresenceAndTray, ArchiveAndIsoTooling, AtomicFs, AudioCaptureAndMute,
        ClipboardGuard, EphemeralHttpClient, FsVolumeInspector, HostIdeBridge,
        HostScriptsAndLocalMedia, InputAndAccessibility, LoopbackOAuthServer, NetworkAndTelemetry,
        NotesAdapter, OverlayAndRasterizer, PackageVerifier, PeerTrustVerifier,
        PermissionsSessionAndViewport, PlatformServices, ProcessAndPowerManager,
        RelocationAndUpdater, RemindersAdapter, SecretVault, VisualCompanionShm, VmDriver,
        VolumeWatcher,
    };

    use crate::app_discovery::LinuxAppDiscovery;
    use crate::archive_iso::LinuxArchiveAndIsoTooling;
    use crate::audio_pipewire::LinuxAudioCaptureAndMute;
    use crate::clipboard_x11_wayland::LinuxClipboardGuard;
    use crate::fs_atomic::LinuxFsAndVolume;
    use crate::http_client::{LinuxEphemeralHttpClient, LinuxLoopbackOAuthServer};
    use crate::input_x11_wayland::LinuxInputAndAccessibility;
    use crate::media_worker::LinuxHostScriptsAndMedia;
    use crate::network_telemetry::LinuxNetworkAndTelemetry;
    use crate::overlay_raster::LinuxOverlayAndRasterizer;
    use crate::peer_trust::{LinuxPackageVerifier, LinuxPeerTrustVerifier};
    use crate::permissions_session::LinuxPermissionsSessionAndViewport;
    use crate::presence_tray::LinuxPresenceAndTray;
    use crate::process_power::LinuxProcessAndPowerManager;
    use crate::relocation::LinuxRelocationAndUpdater;
    use crate::vault_secret_service::SecretServiceVault;
    use crate::vm_qemu::QemuVmDriver;
    use crate::volume_watcher::LinuxVolumeWatcher;

    /// Linux platform service bundle.
    pub struct LinuxPlatformBundle {
        vm_driver: Arc<QemuVmDriver>,
        secret_vault: Arc<SecretServiceVault>,
        peer_trust: Arc<LinuxPeerTrustVerifier>,
        package_verifier: Arc<LinuxPackageVerifier>,
        relocation: Arc<LinuxRelocationAndUpdater>,
        fs: Arc<LinuxFsAndVolume>,
        archive_iso: Arc<LinuxArchiveAndIsoTooling>,
        process_power: Arc<LinuxProcessAndPowerManager>,
        network_telemetry: Arc<LinuxNetworkAndTelemetry>,
        http_client: Arc<LinuxEphemeralHttpClient>,
        loopback_oauth: Arc<LinuxLoopbackOAuthServer>,
        volume_watcher: Arc<LinuxVolumeWatcher>,
        app_discovery: Arc<LinuxAppDiscovery>,
        presence_tray: Arc<LinuxPresenceAndTray>,
        input_accessibility: Arc<LinuxInputAndAccessibility>,
        audio: Arc<LinuxAudioCaptureAndMute>,
        clipboard: Arc<LinuxClipboardGuard>,
        overlay_rasterizer: Arc<LinuxOverlayAndRasterizer>,
        permissions_viewport: Arc<LinuxPermissionsSessionAndViewport>,
        host_scripts_media: Arc<LinuxHostScriptsAndMedia>,
    }

    impl Default for LinuxPlatformBundle {
        fn default() -> Self {
            Self::new()
        }
    }

    impl LinuxPlatformBundle {
        #[must_use]
        pub fn new() -> Self {
            Self {
                vm_driver: Arc::new(QemuVmDriver),
                secret_vault: Arc::new(SecretServiceVault::default()),
                peer_trust: Arc::new(LinuxPeerTrustVerifier::new()),
                package_verifier: Arc::new(LinuxPackageVerifier),
                relocation: Arc::new(LinuxRelocationAndUpdater),
                fs: Arc::new(LinuxFsAndVolume),
                archive_iso: Arc::new(LinuxArchiveAndIsoTooling),
                process_power: Arc::new(LinuxProcessAndPowerManager::new()),
                network_telemetry: Arc::new(LinuxNetworkAndTelemetry),
                http_client: Arc::new(LinuxEphemeralHttpClient),
                loopback_oauth: Arc::new(LinuxLoopbackOAuthServer),
                volume_watcher: Arc::new(LinuxVolumeWatcher::new()),
                app_discovery: Arc::new(LinuxAppDiscovery::default()),
                presence_tray: Arc::new(LinuxPresenceAndTray::new()),
                input_accessibility: Arc::new(LinuxInputAndAccessibility::new()),
                audio: Arc::new(LinuxAudioCaptureAndMute),
                clipboard: Arc::new(LinuxClipboardGuard::new()),
                overlay_rasterizer: Arc::new(LinuxOverlayAndRasterizer::new()),
                permissions_viewport: Arc::new(LinuxPermissionsSessionAndViewport::new()),
                host_scripts_media: Arc::new(LinuxHostScriptsAndMedia::new()),
            }
        }
    }

    impl PlatformServices for LinuxPlatformBundle {
        fn platform_name(&self) -> &'static str {
            "linux"
        }

        fn vm_driver(&self) -> Arc<dyn VmDriver> {
            self.vm_driver.clone()
        }
        fn secret_vault(&self) -> Arc<dyn SecretVault> {
            self.secret_vault.clone()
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
            self.network_telemetry.clone()
        }
        fn http_client(&self) -> Arc<dyn EphemeralHttpClient> {
            self.http_client.clone()
        }
        fn loopback_oauth(&self) -> Arc<dyn LoopbackOAuthServer> {
            self.loopback_oauth.clone()
        }
        fn volume_watcher(&self) -> Arc<dyn VolumeWatcher> {
            self.volume_watcher.clone()
        }
        fn app_discovery(&self) -> Arc<dyn AppDiscovery> {
            self.app_discovery.clone()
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
}

#[cfg(target_os = "linux")]
pub use imp::LinuxPlatformBundle;

#[cfg(all(test, target_os = "linux"))]
mod tests {
    use std::collections::{BTreeMap, HashSet};
    use std::io::Write;
    use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};
    use std::os::unix::fs::PermissionsExt;
    use std::path::{Path, PathBuf};

    use ed25519_dalek::{Signer, SigningKey};
    use dictator_liberated_platform_common::{
        AppCapabilityProfile, AppPresenceAndTray, ArchiveEntrySpec, ClipboardGuard, DiskAttachment,
        DiskKind, EphemeralHttpRequest, HttpMethod, PeerCredential, PeerTrustVerifier, PeerVerdict,
        PlatformError, PlatformServices, RelocationState, SanitizedCommandSpec, SharedDir,
        VmBootSpec, VpnTopology,
    };
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpStream;
    use uuid::Uuid;

    use super::*;
    use crate::archive_iso::write_nocloud_iso_pure;
    use crate::http_client::{
        is_ssrf_blocked_ip, nfkc_normalize_url_input, parse_and_validate_ssrf_url,
        validate_post_response_remote_ip,
    };
    use crate::network_telemetry::classify_vpn_from_routes;
    use crate::peer_trust::LinuxPeerTrustVerifier;
    use crate::presence_tray::LinuxPresenceAndTray;
    use crate::relocation::LinuxRelocationAndUpdater;
    use crate::vm_qemu::{build_qemu_args, QemuHostCapabilities};
    use crate::volume_watcher::LinuxAppDiscovery;

    struct TempDirGuard(PathBuf);
    impl TempDirGuard {
        fn new(prefix: &str) -> Self {
            let dir = std::env::temp_dir().join(format!(
                "dictator-liberated-linux-test-{prefix}-{}-{}",
                std::process::id(),
                Uuid::new_v4()
            ));
            std::fs::create_dir_all(&dir).unwrap();
            Self(dir)
        }
        fn path(&self) -> &Path {
            &self.0
        }
    }
    impl Drop for TempDirGuard {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn bundle_signature_and_metadata_preserved() {
        let bundle = LinuxPlatformBundle::new();
        assert_eq!(bundle.platform_name(), "linux");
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
    async fn fs_atomic_operations_cow_swap_acl_and_reverse_jsonl() {
        let tmp = TempDirGuard::new("fs");
        let bundle = LinuxPlatformBundle::new();
        let fs = bundle.atomic_fs();
        let inspector = bundle.fs_inspector();

        let caps = inspector.inspect_volume(tmp.path()).await.unwrap();
        assert!(caps.writable);
        assert!(caps.free_bytes > 0);
        assert!(!caps.fs_type.is_empty());

        let dir_secret = tmp.path().join("restricted_dir");
        std::fs::create_dir_all(&dir_secret).unwrap();
        fs.set_owner_only_acl(&dir_secret, true).await.unwrap();
        let dmode = std::fs::metadata(&dir_secret).unwrap().permissions().mode() & 0o777;
        assert_eq!(dmode, 0o700);

        let src = tmp.path().join("sparse_src.img");
        {
            let mut f = std::fs::File::create(&src).unwrap();
            f.write_all(b"HEADER").unwrap();
            f.set_len(128 * 1024).unwrap();
        }
        let dst = tmp.path().join("sparse_dst.img");
        fs.clone_cow_or_sparse(&src, &dst).await.unwrap();
        assert_eq!(std::fs::metadata(&dst).unwrap().len(), 128 * 1024);

        let tmp_file = tmp.path().join("config.tmp");
        let cfg_file = tmp.path().join("config.json");
        std::fs::write(&tmp_file, br#"{"v":1}"#).unwrap();
        fs.atomic_replace(&tmp_file, &cfg_file).await.unwrap();
        assert!(!tmp_file.exists());
        assert_eq!(std::fs::read_to_string(&cfg_file).unwrap(), r#"{"v":1}"#);

        let a = tmp.path().join("a.txt");
        let b = tmp.path().join("b.txt");
        std::fs::write(&a, b"alpha").unwrap();
        std::fs::write(&b, b"beta").unwrap();
        fs.atomic_swap(&a, &b).await.unwrap();
        assert_eq!(std::fs::read_to_string(&a).unwrap(), "beta");
        assert_eq!(std::fs::read_to_string(&b).unwrap(), "alpha");

        fs.set_owner_only_acl(&a, false).await.unwrap();
        let fmode = std::fs::metadata(&a).unwrap().permissions().mode() & 0o777;
        assert_eq!(fmode, 0o600);

        let log = tmp.path().join("audit.jsonl");
        fs.append_exclusive(&log, b"{\"seq\":1}\n").await.unwrap();
        fs.append_exclusive(&log, b"{\"seq\":2}\n").await.unwrap();
        fs.append_exclusive(&log, b"{\"seq\":3}\n").await.unwrap();
        let lines = fs.read_jsonl_reverse_64kb(&log, 64 * 1024).await.unwrap();
        assert_eq!(lines, vec![r#"{"seq":3}"#, r#"{"seq":2}"#, r#"{"seq":1}"#]);

        let stamp = fs.file_stamp(&log).await.unwrap();
        assert!(stamp.file_id > 0);
        assert!(stamp.size_bytes > 0);
    }

    #[tokio::test]
    async fn archive_iso_nocloud_zip_and_path_traversal_guards() {
        let tmp = TempDirGuard::new("archive");
        let bundle = LinuxPlatformBundle::new();
        let tooling = bundle.archive_iso();

        // Pure NoCloud ISO writer verification
        let pure_iso = tmp.path().join("pure-seed.iso");
        let user_data = b"#cloud-config\nhostname: dictator-liberated-guest\n";
        let meta_data = b"instance-id: iid-123\nlocal-hostname: dictator-liberated-guest\n";
        write_nocloud_iso_pure(&pure_iso, user_data, meta_data).unwrap();
        let iso_bytes = std::fs::read(&pure_iso).unwrap();
        assert_eq!(&iso_bytes[16 * 2048 + 1..16 * 2048 + 6], b"CD001");
        assert_eq!(&iso_bytes[16 * 2048 + 40..16 * 2048 + 46], b"cidata");
        assert!(iso_bytes.windows(user_data.len()).any(|w| w == user_data));
        assert!(iso_bytes.windows(meta_data.len()).any(|w| w == meta_data));

        // Trait build_nocloud_iso
        let trait_iso = tmp.path().join("trait-seed.iso");
        tooling
            .build_nocloud_iso(&trait_iso, user_data, meta_data)
            .await
            .unwrap();
        assert!(trait_iso.exists());

        // create_zip_0600 & extract_archive_safe round-trip
        let f1 = tmp.path().join("hello.txt");
        std::fs::write(&f1, b"hello dictator-liberated").unwrap();
        let zip_path = tmp.path().join("bundle.zip");
        tooling
            .create_zip_0600(
                &[ArchiveEntrySpec {
                    archive_path: "sub/hello.txt".into(),
                    source_path: f1.clone(),
                }],
                &zip_path,
            )
            .await
            .unwrap();
        let zip_mode = std::fs::metadata(&zip_path).unwrap().permissions().mode() & 0o777;
        assert_eq!(zip_mode, 0o600);

        let extract_dir = tmp.path().join("out");
        let extracted = tooling
            .extract_archive_safe(&zip_path, &extract_dir, 60)
            .await
            .unwrap();
        assert_eq!(extracted.len(), 1);
        assert_eq!(
            std::fs::read_to_string(extract_dir.join("sub/hello.txt")).unwrap(),
            "hello dictator-liberated"
        );

        // Reject traversal in create_zip_0600
        let bad_zip = tmp.path().join("bad.zip");
        assert!(matches!(
            tooling
                .create_zip_0600(
                    &[ArchiveEntrySpec {
                        archive_path: "../escape.txt".into(),
                        source_path: f1.clone(),
                    }],
                    &bad_zip,
                )
                .await,
            Err(PlatformError::InvalidInput(_))
        ));

        // Reject traversal & oversized paths inside a malicious TAR archive
        let evil_tar = tmp.path().join("evil.tar");
        {
            let mut hdr = [0u8; 512];
            let evil_name = b"../../etc/passwd";
            hdr[..evil_name.len()].copy_from_slice(evil_name);
            hdr[124..135].copy_from_slice(b"00000000000");
            hdr[156] = b'0';
            let mut tar_data = Vec::new();
            tar_data.extend_from_slice(&hdr);
            tar_data.extend_from_slice(&[0u8; 1024]);
            std::fs::write(&evil_tar, tar_data).unwrap();
        }
        assert!(matches!(
            tooling
                .extract_archive_safe(&evil_tar, &tmp.path().join("evil_out"), 60)
                .await,
            Err(PlatformError::InvalidInput(_))
        ));

        // Reject symlink entries inside TAR archives
        let symlink_tar = tmp.path().join("symlink.tar");
        {
            let mut hdr = [0u8; 512];
            let name = b"escape_link";
            hdr[..name.len()].copy_from_slice(name);
            hdr[124..135].copy_from_slice(b"00000000000");
            hdr[156] = b'2'; // SYMTYPE
            let target = b"/etc/passwd";
            hdr[157..157 + target.len()].copy_from_slice(target);
            let mut tar_data = Vec::new();
            tar_data.extend_from_slice(&hdr);
            tar_data.extend_from_slice(&[0u8; 1024]);
            std::fs::write(&symlink_tar, tar_data).unwrap();
        }
        assert!(matches!(
            tooling
                .extract_archive_safe(&symlink_tar, &tmp.path().join("sym_out"), 60)
                .await,
            Err(PlatformError::InvalidInput(_))
        ));
    }

    #[tokio::test]
    async fn peer_trust_64_entry_lru_self_pid_and_ed25519_verify() {
        let verifier = LinuxPeerTrustVerifier::new();
        let self_uid = unsafe { libc::geteuid() };
        let self_cred = PeerCredential {
            pid: std::process::id(),
            uid: Some(self_uid),
            gid: Some(unsafe { libc::getegid() }),
            exe_path: std::env::current_exe().ok(),
            token_bytes: Vec::new(),
        };
        assert_eq!(
            verifier.verify_ipc_peer(&self_cred).await.unwrap(),
            PeerVerdict::Trusted
        );

        let foreign_cred = PeerCredential {
            pid: std::process::id(),
            uid: Some(self_uid.saturating_add(1)),
            gid: Some(1000),
            exe_path: Some(PathBuf::from("/usr/bin/other")),
            token_bytes: Vec::new(),
        };
        assert_eq!(
            verifier.verify_ipc_peer(&foreign_cred).await.unwrap(),
            PeerVerdict::Stranger
        );

        for offset in 1..=90_u32 {
            let cred = PeerCredential {
                pid: std::process::id().wrapping_add(offset),
                uid: Some(self_uid.saturating_add(2)),
                gid: Some(1000),
                exe_path: Some(PathBuf::from("/usr/bin/stranger")),
                token_bytes: Vec::new(),
            };
            let _ = verifier.verify_ipc_peer(&cred).await.unwrap();
        }
        assert_eq!(verifier.cached_len(), 64);

        let stranger_tmp_cred = PeerCredential {
            pid: u32::MAX - 1,
            uid: Some(self_uid),
            gid: Some(unsafe { libc::getegid() }),
            exe_path: Some(PathBuf::from("/tmp/dictator-liberated-setup-helper")),
            token_bytes: Vec::new(),
        };
        assert_eq!(
            verifier.verify_ipc_peer(&stranger_tmp_cred).await.unwrap(),
            PeerVerdict::Stranger
        );

        // Ed25519 + mandatory DSA-SHA1 package signature verification
        let tmp = TempDirGuard::new("pkg");
        let pkg_path = tmp.path().join("dictator-liberated-update.tar.zst");
        let payload = b"clean-room-update-archive-bytes";
        std::fs::write(&pkg_path, payload).unwrap();

        let signing_key = SigningKey::from_bytes(&[7u8; 32]);
        let sig = signing_key.sign(payload);
        let sig_path = PathBuf::from(format!("{}.ed25519.sig", pkg_path.display()));
        std::fs::write(&sig_path, sig.to_bytes()).unwrap();

        let meta_path = PathBuf::from(format!("{}.manifest.json", pkg_path.display()));
        std::fs::write(
            &meta_path,
            br#"{"app_id":"app.dictator-liberated.desktop","build_number":42,"version":"1.2.3"}"#,
        )
        .unwrap();

        let bundle = LinuxPlatformBundle::new();
        // Missing .dsa.sig MUST fail closed (not be treated as optional)
        assert!(matches!(
            bundle
                .package_verifier()
                .verify_archive_signatures(
                    &pkg_path,
                    b"dsa-key-placeholder",
                    signing_key.verifying_key().as_bytes(),
                )
                .await,
            Err(PlatformError::VerifyFailed(_))
        ));

        // Generate a real temporary DSA keypair and .dsa.sig via openssl
        let dsa_params = tmp.path().join("dsaparam.pem");
        let dsa_priv = tmp.path().join("dsa_priv.pem");
        let dsa_pub = tmp.path().join("dsa_pub.pem");
        let dsa_sig_path = PathBuf::from(format!("{}.dsa.sig", pkg_path.display()));
        assert!(std::process::Command::new("openssl")
            .args(["dsaparam", "-out"])
            .arg(&dsa_params)
            .arg("2048")
            .status()
            .expect("openssl dsaparam")
            .success());
        assert!(std::process::Command::new("openssl")
            .args(["gendsa", "-out"])
            .arg(&dsa_priv)
            .arg(&dsa_params)
            .status()
            .expect("openssl gendsa")
            .success());
        assert!(std::process::Command::new("openssl")
            .args(["dsa", "-in"])
            .arg(&dsa_priv)
            .args(["-pubout", "-out"])
            .arg(&dsa_pub)
            .status()
            .expect("openssl dsa -pubout")
            .success());
        assert!(std::process::Command::new("openssl")
            .args(["dgst", "-sha1", "-sign"])
            .arg(&dsa_priv)
            .arg("-out")
            .arg(&dsa_sig_path)
            .arg(&pkg_path)
            .status()
            .expect("openssl dgst -sha1 -sign")
            .success());
        let dsa_pub_bytes = std::fs::read(&dsa_pub).unwrap();

        let meta = bundle
            .package_verifier()
            .verify_archive_signatures(
                &pkg_path,
                &dsa_pub_bytes,
                signing_key.verifying_key().as_bytes(),
            )
            .await
            .unwrap();
        assert_eq!(meta.app_id, "app.dictator-liberated.desktop");
        assert_eq!(meta.build_number, 42);
        assert_eq!(meta.version, "1.2.3");
    }

    #[tokio::test]
    async fn network_telemetry_vpn_classification_and_host_stats() {
        let header =
            "Iface\tDestination\tGateway\tFlags\tRefCnt\tUse\tMetric\tMask\tMTU\tWindow\tIRTT\n";
        let none_routes =
            format!("{header}eth0\t00000000\t0101A8C0\t0003\t0\t0\t100\t00000000\t0\t0\t0\n");
        assert_eq!(
            classify_vpn_from_routes(&none_routes, &HashSet::new()),
            VpnTopology::None
        );

        let full_routes =
            format!("{header}wg0\t00000000\t00000000\t0001\t0\t0\t50\t00000000\t0\t0\t0\n");
        let mut vpn_ifaces = HashSet::new();
        vpn_ifaces.insert("wg0".into());
        assert_eq!(
            classify_vpn_from_routes(&full_routes, &vpn_ifaces),
            VpnTopology::FullTunnel
        );

        let split_routes = format!(
            "{header}eth0\t00000000\t0101A8C0\t0003\t0\t0\t100\t00000000\t0\t0\t0\n\
             tun0\t0000080A\t00000000\t0001\t0\t0\t50\t0000FFFF\t0\t0\t0\n"
        );
        let mut split_ifaces = HashSet::new();
        split_ifaces.insert("tun0".into());
        assert_eq!(
            classify_vpn_from_routes(&split_routes, &split_ifaces),
            VpnTopology::SplitTunnel
        );

        let bundle = LinuxPlatformBundle::new();
        let ips = bundle
            .network_telemetry()
            .list_host_interface_ips()
            .await
            .unwrap();
        assert!(!ips.is_empty());

        let telemetry = bundle
            .network_telemetry()
            .collect_host_telemetry(None)
            .await
            .unwrap();
        assert!(telemetry.logical_cpus >= 1);
        assert!(telemetry.physical_ram_bytes > 0);
        assert!(!telemetry.os_version.is_empty());
    }

    #[tokio::test]
    async fn http_ssrf_guard_and_loopback_oauth_server() {
        let host_ips = vec![IpAddr::V4(Ipv4Addr::new(203, 0, 113, 55))];
        assert!(is_ssrf_blocked_ip(
            IpAddr::V4(Ipv4Addr::LOCALHOST),
            &host_ips
        ));
        assert!(is_ssrf_blocked_ip(
            IpAddr::V4(Ipv4Addr::new(10, 0, 0, 1)),
            &host_ips
        ));
        assert!(is_ssrf_blocked_ip(
            IpAddr::V4(Ipv4Addr::new(169, 254, 169, 254)),
            &host_ips
        ));
        assert!(is_ssrf_blocked_ip(
            IpAddr::V4(Ipv4Addr::new(100, 64, 0, 1)),
            &host_ips
        ));
        assert!(is_ssrf_blocked_ip(
            IpAddr::V6(Ipv6Addr::LOCALHOST),
            &host_ips
        ));
        assert!(is_ssrf_blocked_ip(
            IpAddr::V4(Ipv4Addr::new(203, 0, 113, 55)),
            &host_ips
        ));
        // F-2B: 0.0.0.0/8, IPv4/IPv6 documentation, and NAT64 64:ff9b::/96
        assert!(is_ssrf_blocked_ip(
            IpAddr::V4(Ipv4Addr::new(0, 1, 2, 3)),
            &[]
        ));
        assert!(is_ssrf_blocked_ip(
            IpAddr::V4(Ipv4Addr::new(192, 0, 2, 1)),
            &[]
        ));
        assert!(is_ssrf_blocked_ip(
            IpAddr::V4(Ipv4Addr::new(198, 51, 100, 1)),
            &[]
        ));
        assert!(is_ssrf_blocked_ip(
            IpAddr::V4(Ipv4Addr::new(203, 0, 113, 1)),
            &[]
        ));
        assert!(is_ssrf_blocked_ip(
            "2001:db8::1".parse::<IpAddr>().unwrap(),
            &[]
        ));
        assert!(is_ssrf_blocked_ip(
            "64:ff9b::1".parse::<IpAddr>().unwrap(),
            &[]
        ));
        assert!(is_ssrf_blocked_ip(
            "::127.0.0.1".parse::<IpAddr>().unwrap(),
            &[]
        ));
        assert!(is_ssrf_blocked_ip(
            "::ffff:0:127.0.0.1".parse::<IpAddr>().unwrap(),
            &[]
        ));
        assert!(!is_ssrf_blocked_ip(
            IpAddr::V4(Ipv4Addr::new(93, 184, 216, 34)),
            &host_ips
        ));

        // F-2B: NFKC normalization & trailing-dot host stripping
        assert_eq!(
            nfkc_normalize_url_input("ｈｔｔｐ：／／127\u{3002}0\u{3002}0\u{3002}1/"),
            "http://127.0.0.1/"
        );
        for blocked_url in [
            "http://localhost./secret",
            "http://127.0.0.1./secret",
            "http://metadata.google.internal./computeMetadata/v1/",
            "ｈｔｔｐ：／／ｌｏｃａｌｈｏｓｔ／",
            "http://127\u{3002}0\u{3002}0\u{3002}1/",
            "https://user:pass@example.com/ok",
        ] {
            assert!(
                matches!(
                    parse_and_validate_ssrf_url(blocked_url, &host_ips),
                    Err(PlatformError::PermissionDenied(_))
                ),
                "expected SSRF block for {blocked_url}"
            );
        }
        assert!(parse_and_validate_ssrf_url("https://example.com/ok", &host_ips).is_ok());

        // F-2B: <= 3,000ms post-response remote IP SLA enforcement
        assert!(validate_post_response_remote_ip(
            Some(IpAddr::V4(Ipv4Addr::new(93, 184, 216, 34))),
            2_500,
            3_000,
            &host_ips
        )
        .is_ok());
        assert!(matches!(
            validate_post_response_remote_ip(
                Some(IpAddr::V4(Ipv4Addr::new(93, 184, 216, 34))),
                3_001,
                3_000,
                &host_ips
            ),
            Err(PlatformError::PermissionDenied(_))
        ));

        let bundle = LinuxPlatformBundle::new();
        let client = bundle.http_client();
        let ssrf_err = client
            .send_request(EphemeralHttpRequest {
                method: HttpMethod::Get,
                url: "http://127.0.0.1:8080/secret".into(),
                headers: BTreeMap::new(),
                body: Vec::new(),
                timeout_ms: 2000,
                follow_redirects: false,
                verify_remote_ip_within_ms: Some(3000),
            })
            .await
            .unwrap_err();
        assert!(matches!(ssrf_err, PlatformError::PermissionDenied(_)));

        assert!(matches!(
            client.open_external_https("http://example.com").await,
            Err(PlatformError::InvalidInput(_))
        ));

        // Real LoopbackOAuthServer test
        let oauth = bundle.loopback_oauth();
        let listener = oauth
            .bind_ipv4_loopback_oauth(None, 10, "<html><body>OK</body></html>")
            .await
            .unwrap();
        let port = listener.bound_port();
        assert!(listener
            .redirect_uri()
            .starts_with(&format!("http://127.0.0.1:{port}/")));

        let client_task = tokio::spawn(async move {
            let mut wrong_state = TcpStream::connect(("127.0.0.1", port)).await.unwrap();
            wrong_state
                .write_all(b"GET /callback?code=wrong&state=other HTTP/1.1\r\nHost: 127.0.0.1\r\n\r\n")
                .await
                .unwrap();
            let mut rejected = String::new();
            wrong_state.read_to_string(&mut rejected).await.unwrap();
            assert!(rejected.starts_with("HTTP/1.1 400"));

            let mut stream = TcpStream::connect(("127.0.0.1", port)).await.unwrap();
            stream
                .write_all(
                    b"GET /callback?code=abc123&state=xyz HTTP/1.1\r\nHost: 127.0.0.1\r\n\r\n",
                )
                .await
                .unwrap();
            let mut resp = String::new();
            let _ = stream.read_to_string(&mut resp).await;
            resp
        });

        let callback = listener.wait_for_callback("xyz").await.unwrap();
        assert_eq!(
            callback.query_params.get("code").map(String::as_str),
            Some("abc123")
        );
        assert_eq!(
            callback.query_params.get("state").map(String::as_str),
            Some("xyz")
        );
        let http_resp = client_task.await.unwrap();
        assert!(http_resp.contains("200 OK"));
        assert!(http_resp.contains("OK"));
    }

    #[tokio::test]
    async fn relocation_and_writable_checks() {
        let tmp = TempDirGuard::new("reloc");
        let ro_mounts = "/dev/sda1 /opt/dictator-liberated-ro squashfs ro,relatime 0 0\n";
        let state = LinuxRelocationAndUpdater::classify_exe_and_mounts(
            Path::new("/opt/dictator-liberated-ro/bin/dictator-liberated"),
            ro_mounts,
            None,
        );
        assert!(matches!(
            state,
            RelocationState::QuarantinedOrReadOnly { .. }
        ));

        let rw_mounts = "/dev/sda1 /opt/dictator-liberated ext4 rw,relatime 0 0\n";
        let state_rw = LinuxRelocationAndUpdater::classify_exe_and_mounts(
            Path::new("/opt/dictator-liberated/bin/dictator-liberated"),
            rw_mounts,
            None,
        );
        assert_eq!(state_rw, RelocationState::InPlace);

        let bundle = LinuxPlatformBundle::new();
        bundle
            .relocation()
            .verify_install_writable(tmp.path())
            .await
            .unwrap();
    }

    #[test]
    fn app_discovery_classifies_all_9_profiles() {
        let samples = [
            (
                "code.desktop",
                "Visual Studio Code",
                "code %F",
                "Development;IDE;",
                AppCapabilityProfile::CodeEditorIde,
            ),
            (
                "alacritty.desktop",
                "Alacritty",
                "alacritty",
                "System;TerminalEmulator;",
                AppCapabilityProfile::TerminalShell,
            ),
            (
                "firefox.desktop",
                "Firefox",
                "firefox %u",
                "Network;WebBrowser;",
                AppCapabilityProfile::Browser,
            ),
            (
                "blender.desktop",
                "Blender",
                "blender %f",
                "Graphics;3DGraphics;",
                AppCapabilityProfile::DesignCreative,
            ),
            (
                "libreoffice-calc.desktop",
                "LibreOffice Calc",
                "libreoffice --calc",
                "Office;Spreadsheet;",
                AppCapabilityProfile::OfficeProductivity,
            ),
            (
                "obsidian.desktop",
                "Obsidian",
                "obsidian %u",
                "Utility;Notes;",
                AppCapabilityProfile::NotesKnowledge,
            ),
            (
                "slack.desktop",
                "Slack",
                "slack %U",
                "Network;InstantMessaging;",
                AppCapabilityProfile::Communication,
            ),
            (
                "vlc.desktop",
                "VLC media player",
                "vlc %U",
                "AudioVideo;Player;",
                AppCapabilityProfile::MediaAudioVideo,
            ),
            (
                "dbeaver.desktop",
                "DBeaver",
                "dbeaver",
                "Development;Database;",
                AppCapabilityProfile::DatabaseDevTools,
            ),
        ];

        for (file, name, exec, cats, expected) in samples {
            let content = format!(
                "[Desktop Entry]\nType=Application\nName={name}\nExec={exec}\nCategories={cats}\n"
            );
            let parsed = LinuxAppDiscovery::parse_desktop_entry(Path::new(file), &content).unwrap();
            assert!(
                parsed.profile_matches.contains(&expected),
                "expected {expected:?} for {name}, got {:?}",
                parsed.profile_matches
            );
        }
    }

    #[test]
    fn qemu_args_builder_maps_boot_spec_accurately() {
        let spec = VmBootSpec {
            cpus: 4,
            ram_mb: 4096,
            machine_id: Uuid::nil(),
            efi_vars_path: PathBuf::from("/var/lib/dictator-liberated/efivars.fd"),
            disks: vec![
                DiskAttachment {
                    kind: DiskKind::Working,
                    path: PathBuf::from("/var/lib/dictator-liberated/working.img"),
                    read_only: false,
                },
                DiskAttachment {
                    kind: DiskKind::SeedIso,
                    path: PathBuf::from("/var/lib/dictator-liberated/seed.iso"),
                    read_only: true,
                },
            ],
            nat_enabled: false,
            display_enabled: true,
            vsock_cid: 3,
            serial_log_path: PathBuf::from("/var/lib/dictator-liberated/console.log"),
            maint_serial_port: PathBuf::from("/var/lib/dictator-liberated/maint.sock"),
            shared_dirs: vec![SharedDir {
                tag: "release".into(),
                host_path: PathBuf::from("/tmp/rel"),
                read_only: true,
            }],
        };
        let caps = QemuHostCapabilities {
            qemu_binary: Some(PathBuf::from("/usr/bin/qemu-system-x86_64")),
            ovmf_code_path: Some(PathBuf::from("/usr/share/OVMF/OVMF_CODE.fd")),
            ovmf_vars_path: Some(PathBuf::from("/usr/share/OVMF/OVMF_VARS.fd")),
            kvm_available: true,
            vhost_vsock_available: true,
        };
        let args = build_qemu_args(&spec, &caps, Path::new("/var/lib/dictator-liberated/qmp.sock"));
        let joined = args.join(" ");
        assert!(joined.contains("q35,accel=kvm"));
        assert!(joined.contains("-smp 4"));
        assert!(joined.contains("-m 4096"));
        assert!(joined.contains("vhost-vsock-pci,guest-cid=3"));
        assert!(joined.contains("-nic none"));
        assert!(joined.contains("virtio-vga"));
        assert!(joined.contains("virtio-balloon-pci"));

        let tcg_caps = QemuHostCapabilities {
            kvm_available: false,
            ..caps
        };
        let tcg_args = build_qemu_args(&spec, &tcg_caps, Path::new("/var/lib/dictator-liberated/qmp.sock"));
        let tcg_joined = tcg_args.join(" ");
        assert!(tcg_joined.contains("-machine q35"));
        assert!(!tcg_joined.contains("accel=tcg"));
        assert!(tcg_joined.contains("-accel tcg,thread=multi"));
        assert!(tcg_joined.contains("-cpu max"));
        assert!(tcg_joined.contains("-qmp unix:/var/lib/dictator-liberated/qmp.sock,server=on,wait=off"));
        assert!(!tcg_joined.contains("-mon "));
    }

    #[tokio::test]
    async fn process_power_sanitized_env_strips_ld_preload() {
        let bundle = LinuxPlatformBundle::new();
        let mgr = bundle.process_power();
        let handle = mgr.acquire_idle_sleep_inhibit("unit test").await.unwrap();
        assert!(mgr.check_assertion_alive(&handle).await.unwrap());
        mgr.release_assertion(handle).await.unwrap();

        let mut extra_env = BTreeMap::new();
        extra_env.insert("LD_PRELOAD".into(), "/tmp/evil.so".into());
        extra_env.insert("DICTATOR_LIBERATED_TEST_OK".into(), "1".into());
        let out = mgr
            .spawn_sanitized(SanitizedCommandSpec {
                program: PathBuf::from("/bin/sh"),
                args: vec![
                    "-c".into(),
                    "printf '%s|%s' \"$DICTATOR_LIBERATED_TEST_OK\" \"$LD_PRELOAD\"".into(),
                ],
                working_dir: None,
                extra_env,
                timeout_secs: 5,
                grace_kill_secs: 1,
            })
            .await
            .unwrap();
        assert_eq!(out.exit_code, Some(0));
        assert!(!out.timed_out);
        assert_eq!(String::from_utf8_lossy(&out.stdout), "1|");
    }

    #[tokio::test]
    async fn host_scripts_validation_clamping_https_only_and_note_creation() {
        use dictator_liberated_platform_common::{HostScriptKind, HostScriptRequest};

        use crate::host_scripts::{clamp_volume_percent, validate_https_link_url};

        assert_eq!(clamp_volume_percent(-10), 0);
        assert_eq!(clamp_volume_percent(42), 42);
        assert_eq!(clamp_volume_percent(250), 100);

        assert!(validate_https_link_url("https://example.com/docs").is_ok());
        assert!(matches!(
            validate_https_link_url("http://example.com/insecure"),
            Err(PlatformError::InvalidInput(_))
        ));
        assert!(matches!(
            validate_https_link_url("file:///etc/passwd"),
            Err(PlatformError::InvalidInput(_))
        ));
        assert!(matches!(
            validate_https_link_url("javascript:alert(1)"),
            Err(PlatformError::InvalidInput(_))
        ));

        let bundle = LinuxPlatformBundle::new();
        let runner = bundle.host_scripts_media();

        let bad_link = runner
            .execute_host_script(
                HostScriptRequest {
                    kind: HostScriptKind::OpenHttpsLink,
                    params: serde_json::json!({ "url": "http://example.com" }),
                },
                60,
            )
            .await
            .unwrap_err();
        assert!(matches!(bad_link, PlatformError::InvalidInput(_)));

        let notif = runner
            .execute_host_script(
                HostScriptRequest {
                    kind: HostScriptKind::ShowNotification,
                    params: serde_json::json!({ "title": "Dictator", "body": "Ready" }),
                },
                60,
            )
            .await
            .unwrap();
        assert_eq!(notif.result["title"], "Dictator");

        let events = runner
            .execute_host_script(
                HostScriptRequest {
                    kind: HostScriptKind::TodaysEvents,
                    params: serde_json::json!({}),
                },
                60,
            )
            .await
            .unwrap();
        assert_eq!(events.exit_code, 0);
        assert!(events.result["events"].is_array());
    }

    #[tokio::test]
    async fn media_worker_bounds_dominant_colors_qr_language_and_ndjson_roundtrip() {
        use dictator_liberated_platform_common::{MediaWorkerRequest, MediaWorkerResponse};

        use crate::media_worker::{
            detect_language_heuristic, invoke_media_worker_ndjson, validate_image_bounds,
        };

        let tmp = TempDirGuard::new("media");
        let bundle = LinuxPlatformBundle::new();
        let media = bundle.host_scripts_media();

        // Generate a 40x40 PNG with solid crimson (#DC2626)
        let img_path = tmp.path().join("crimson.png");
        let img = image::RgbaImage::from_pixel(40, 40, image::Rgba([0xDC, 0x26, 0x26, 0xFF]));
        img.save(&img_path).unwrap();

        let brief = media
            .invoke_media_worker(MediaWorkerRequest::InspectImage {
                path: img_path.clone(),
                max_megapixels: 40,
            })
            .await
            .unwrap();
        match brief {
            MediaWorkerResponse::ImageBrief {
                width,
                height,
                caption_or_summary,
            } => {
                assert_eq!((width, height), (40, 40));
                assert!(caption_or_summary.contains("40x40"));
            }
            other => panic!("unexpected ImageBrief response: {other:?}"),
        }

        let colors = media
            .invoke_media_worker(MediaWorkerRequest::DominantColors {
                path: img_path.clone(),
                count: 3,
            })
            .await
            .unwrap();
        match colors {
            MediaWorkerResponse::DominantColors { hex_colors } => {
                assert!(!hex_colors.is_empty());
                assert_eq!(hex_colors[0], "#DC2626");
            }
            other => panic!("unexpected DominantColors response: {other:?}"),
        }

        // Barcode/QR detection runs cleanly on non-QR PNG (returns empty payloads)
        let qr = media
            .invoke_media_worker(MediaWorkerRequest::DetectBarcodes {
                path: img_path.clone(),
            })
            .await
            .unwrap();
        assert_eq!(qr, MediaWorkerResponse::BarcodeResult { payloads: vec![] });

        // 16,384 px / 40 MP bounds check on a minimal crafted PNG header (16385 x 1)
        let oversized_png = tmp.path().join("oversized.png");
        {
            let mut png_bytes = Vec::new();
            png_bytes.extend_from_slice(&[0x89, 0x50, 0x4E, 0x47, 0x0D, 0x0A, 0x1A, 0x0A]);
            png_bytes.extend_from_slice(&13u32.to_be_bytes());
            let mut ihdr = Vec::new();
            ihdr.extend_from_slice(b"IHDR");
            ihdr.extend_from_slice(&16_385u32.to_be_bytes());
            ihdr.extend_from_slice(&1u32.to_be_bytes());
            ihdr.extend_from_slice(&[8, 2, 0, 0, 0]);
            png_bytes.extend_from_slice(&ihdr);
            let crc = crc32fast::hash(&ihdr);
            png_bytes.extend_from_slice(&crc.to_be_bytes());
            std::fs::write(&oversized_png, png_bytes).unwrap();
        }
        assert!(matches!(
            validate_image_bounds(&oversized_png, 40),
            Err(PlatformError::ResourceLimit(_))
        ));

        // 40 MP limit check (7000 x 7000 = 49 MP > 40 MP)
        let too_many_mp = tmp.path().join("49mp.png");
        {
            let mut png_bytes = Vec::new();
            png_bytes.extend_from_slice(&[0x89, 0x50, 0x4E, 0x47, 0x0D, 0x0A, 0x1A, 0x0A]);
            png_bytes.extend_from_slice(&13u32.to_be_bytes());
            let mut ihdr = Vec::new();
            ihdr.extend_from_slice(b"IHDR");
            ihdr.extend_from_slice(&7_000u32.to_be_bytes());
            ihdr.extend_from_slice(&7_000u32.to_be_bytes());
            ihdr.extend_from_slice(&[8, 2, 0, 0, 0]);
            png_bytes.extend_from_slice(&ihdr);
            let crc = crc32fast::hash(&ihdr);
            png_bytes.extend_from_slice(&crc.to_be_bytes());
            std::fs::write(&too_many_mp, png_bytes).unwrap();
        }
        assert!(matches!(
            validate_image_bounds(&too_many_mp, 40),
            Err(PlatformError::ResourceLimit(_))
        ));

        // Language heuristic >= 0.5 confidence floor
        let (lang_en, conf_en) =
            detect_language_heuristic("Hello, the system is ready for testing.");
        assert_eq!(lang_en.as_deref(), Some("en"));
        assert!(conf_en >= 0.5);
        let (lang_fa, conf_fa) = detect_language_heuristic("سلام دنیا برای آزمایش");
        assert_eq!(lang_fa.as_deref(), Some("fa"));
        assert!(conf_fa >= 0.5);
        let (lang_uk, conf_uk) = detect_language_heuristic("Привіт світ, це український тест");
        assert_eq!(lang_uk.as_deref(), Some("uk"));
        assert!(conf_uk >= 0.5);
        let (lang_none, conf_none) = detect_language_heuristic("ok");
        assert_eq!(lang_none, None);
        assert!(conf_none < 0.5);

        // NDJSON --worker-media subprocess protocol round-trip
        let worker_script = tmp.path().join("mock-worker.sh");
        let resp_json = serde_json::to_string(&MediaWorkerResponse::LanguageDetect {
            language: Some("ru".into()),
            confidence: 0.91,
        })
        .unwrap();
        std::fs::write(
            &worker_script,
            format!("#!/bin/sh\nread -r _line\nprintf '%s\\n' '{resp_json}'\n"),
        )
        .unwrap();
        std::fs::set_permissions(&worker_script, std::fs::Permissions::from_mode(0o700)).unwrap();

        let ndjson_resp = invoke_media_worker_ndjson(
            &worker_script,
            &MediaWorkerRequest::DetectLanguage {
                text: "Привет мир".into(),
            },
        )
        .await
        .unwrap();
        assert_eq!(
            ndjson_resp,
            MediaWorkerResponse::LanguageDetect {
                language: Some("ru".into()),
                confidence: 0.91,
            }
        );
    }

    #[tokio::test]
    async fn app_discovery_scans_directories_and_excludes_trash_and_hidden() {
        let tmp = TempDirGuard::new("apps");
        let apps_dir = tmp.path().join("applications");
        let trash_dir = tmp.path().join("Trash/applications");
        std::fs::create_dir_all(&apps_dir).unwrap();
        std::fs::create_dir_all(&trash_dir).unwrap();

        std::fs::write(
            apps_dir.join("code.desktop"),
            "[Desktop Entry]\nType=Application\nName=VS Code\nExec=code\nCategories=Development;IDE;\n",
        )
        .unwrap();
        std::fs::write(
            apps_dir.join("hidden.desktop"),
            "[Desktop Entry]\nType=Application\nName=Firefox\nExec=firefox\nNoDisplay=true\n",
        )
        .unwrap();
        std::fs::write(
            trash_dir.join("firefox.desktop"),
            "[Desktop Entry]\nType=Application\nName=Firefox\nExec=firefox\nCategories=Network;WebBrowser;\n",
        )
        .unwrap();

        let found = LinuxAppDiscovery::scan_directories(&[apps_dir, trash_dir]).await;
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].id, "code");
        assert!(found[0]
            .profile_matches
            .contains(&AppCapabilityProfile::CodeEditorIde));
    }

    #[tokio::test]
    async fn presence_single_instance_flock_blocks_concurrent_acquisition() {
        let tmp = TempDirGuard::new("flock");
        let lock_path = tmp.path().join("app.lock");
        let p1 = LinuxPresenceAndTray::new();
        let p2 = LinuxPresenceAndTray::new();

        let guard = p1.acquire_single_instance(&lock_path, 500).await.unwrap();
        assert_eq!(guard.pid, std::process::id());

        let err = p2
            .acquire_single_instance(&lock_path, 100)
            .await
            .unwrap_err();
        assert!(matches!(err, PlatformError::Conflict(_)));
    }

    #[tokio::test]
    async fn input_atspi_focus_classification_and_utf16_chunking() {
        use crate::input_x11_wayland::{chunk_utf16_safe, classify_atspi_role};

        let chunks = chunk_utf16_safe("Hello 👋🌍 Dictator dictation text!", 20);
        assert!(chunks.len() >= 2);
        for chunk in &chunks {
            assert!(chunk.encode_utf16().count() <= 20);
        }
        assert_eq!(chunks.concat(), "Hello 👋🌍 Dictator dictation text!");

        assert_eq!(classify_atspi_role("password text", &[]), (true, false));
        assert_eq!(
            classify_atspi_role("text", &["protected".into()]),
            (true, false)
        );
        assert_eq!(classify_atspi_role("document web", &[]), (false, true));
        assert_eq!(
            classify_atspi_role("text", &["editable".into()]),
            (false, false)
        );

        let bundle = LinuxPlatformBundle::new();
        assert!(bundle
            .input_accessibility()
            .check_tap_health()
            .await
            .unwrap());
    }

    #[test]
    fn audio_transport_classification_lid_state_and_rubato_resample() {
        use dictator_liberated_platform_common::{AudioTransportKind, LidState};

        use crate::audio_pipewire::{
            classify_audio_transport, parse_lid_state_text, resample_to_16khz_mono,
        };

        assert_eq!(
            classify_audio_transport("bluez_input.AA_BB", "Headset", ""),
            AudioTransportKind::Bluetooth
        );
        assert_eq!(
            classify_audio_transport("alsa_input.usb-001", "USB Mic", ""),
            AudioTransportKind::Usb
        );
        assert_eq!(
            classify_audio_transport("alsa_output.pci-000.monitor", "Monitor", ""),
            AudioTransportKind::Virtual
        );
        assert_eq!(
            classify_audio_transport("alsa_input.pci-0000_00_1f.3.analog-stereo", "Built-in", ""),
            AudioTransportKind::BuiltIn
        );
        assert_eq!(parse_lid_state_text("state:      open\n"), LidState::Open);
        assert_eq!(
            parse_lid_state_text("state:      closed\n"),
            LidState::Closed
        );

        // 48 kHz stereo (0.1s = 4800 frames * 2 channels = 9600 f32) -> ~1600 mono 16 kHz frames
        let mut stereo_48k = Vec::with_capacity(4800 * 2);
        for i in 0..4800 {
            let s = ((i as f32) * 0.05).sin() * 0.5;
            stereo_48k.push(s);
            stereo_48k.push(s);
        }
        let mono_16k = resample_to_16khz_mono(&stereo_48k, 48_000, 2).unwrap();
        assert!((1500..=1700).contains(&mono_16k.len()));
    }

    #[tokio::test]
    async fn clipboard_concealed_protection_and_clean_restore() {
        use dictator_liberated_platform_common::ClipboardFlavor;

        use crate::clipboard_x11_wayland::{
            build_snapshot_from_flavors, detect_concealed_clipboard_mime, LinuxClipboardGuard,
        };

        assert!(detect_concealed_clipboard_mime(&[
            "text/plain".into(),
            "x-kde-passwordManagerHint".into(),
        ])
        .is_some());

        let concealed_snap = build_snapshot_from_flavors(
            1,
            vec![
                ClipboardFlavor {
                    mime_or_format: "text/plain".into(),
                    bytes: b"hunter2".to_vec(),
                    synthesized_fallback: false,
                },
                ClipboardFlavor {
                    mime_or_format: "x-kde-passwordManagerHint".into(),
                    bytes: b"secret".to_vec(),
                    synthesized_fallback: false,
                },
            ],
        );
        assert!(!concealed_snap.is_restorable);

        let guard = LinuxClipboardGuard::new();
        assert!(!guard.restore_if_unchanged(&concealed_snap).await.unwrap());

        guard.set_fallback_flavors(vec![ClipboardFlavor {
            mime_or_format: "text/plain;charset=utf-8".into(),
            bytes: b"prior text".to_vec(),
            synthesized_fallback: false,
        }]);
        let clean = build_snapshot_from_flavors(
            guard.change_count().await.unwrap(),
            vec![ClipboardFlavor {
                mime_or_format: "text/plain;charset=utf-8".into(),
                bytes: b"prior text".to_vec(),
                synthesized_fallback: false,
            }],
        );
        assert!(clean.is_restorable);
        guard.write_transient_text("dictated text").await.unwrap();
        assert!(guard.restore_if_unchanged(&clean).await.unwrap());
    }

    #[tokio::test]
    async fn overlay_tiny_skia_rasterizer_and_vnc_ctrl_alt_chord() {
        use dictator_liberated_platform_common::{
            OverlayWindowLevel, RasterizeTextSpec, ViewportKeyEvent, VncViewportConfig,
        };

        use crate::overlay_raster::{map_overlay_layer, non_activating_keyboard_mode};

        let _layer = map_overlay_layer(OverlayWindowLevel::AboveMenuBar);
        let _kb = non_activating_keyboard_mode();

        let bundle = LinuxPlatformBundle::new();
        let png = bundle
            .overlay_rasterizer()
            .rasterize_text_to_png(RasterizeTextSpec {
                text: "Listening...".into(),
                width: 240,
                height: 48,
                font_size_px: 16.0,
                dark_mode: true,
                rtl: false,
            })
            .await
            .unwrap();
        assert!(png.starts_with(b"\x89PNG\r\n\x1a\n"));
        assert!(png.len() > 100);

        let session = bundle
            .permissions_viewport()
            .attach_vm_viewport(VncViewportConfig {
                vsock_port: 5900,
                loopback_ws_port: Some(5901),
                passive_view_only: false,
            })
            .await
            .unwrap();
        assert_eq!(
            session.ws_bridge_url().as_deref(),
            Some("ws://127.0.0.1:5901/vnc?vsock=5900")
        );
        assert!(session.is_takeover_active().await);

        // Shifted Ctrl+Alt+Shift must NOT release takeover
        session
            .send_key(ViewportKeyEvent {
                keysym_or_vk: 0,
                pressed: true,
                ctrl: true,
                alt: true,
                shift: true,
                super_key: false,
            })
            .await
            .unwrap();
        assert!(session.is_takeover_active().await);

        // Pure Ctrl+Alt (without Shift/Super) releases takeover
        session
            .send_key(ViewportKeyEvent {
                keysym_or_vk: 0,
                pressed: true,
                ctrl: true,
                alt: true,
                shift: false,
                super_key: false,
            })
            .await
            .unwrap();
        assert!(!session.is_takeover_active().await);
    }
}

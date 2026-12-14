//! Windows 10/11 x86_64 implementation of the 17 abstract OS capability contracts.
//!
//! All Windows-specific OS calls are strictly gated behind `#[cfg(target_os = "windows")]`
//! so the workspace compiles cleanly on Linux build hosts.

pub mod app_discovery;
pub mod archive_iso;
pub mod audio_wasapi;
pub mod clipboard_win32;
pub mod fs_atomic;
pub mod global_shortcuts;
pub mod host_scripts;
pub mod http_client;
pub mod input_win32;
pub mod media_worker;
pub mod network_telemetry;
pub mod overlay_d2d;
pub mod peer_trust;
pub mod permissions_session;
pub mod presence_tray;
pub mod process_power;
pub mod relocation;
pub mod vault_dpapi;
pub mod vm_hyperv;
pub mod volume_watcher;

/// Metadata describing the Windows platform adapter target.
pub const WINDOWS_ADAPTER_TARGET: &str = "windows-x86_64";

#[cfg(target_os = "windows")]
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

    use crate::app_discovery::WindowsAppDiscovery;
    use crate::archive_iso::WindowsArchiveAndIsoTooling;
    use crate::audio_wasapi::WindowsAudioCaptureAndMute;
    use crate::clipboard_win32::WindowsClipboardGuard;
    use crate::fs_atomic::WindowsFsAndVolume;
    use crate::http_client::{WindowsEphemeralHttpClient, WindowsLoopbackOAuthServer};
    use crate::input_win32::WindowsInputAndAccessibility;
    use crate::media_worker::WindowsHostScriptsAndMedia;
    use crate::network_telemetry::WindowsNetworkAndTelemetry;
    use crate::overlay_d2d::WindowsOverlayAndRasterizer;
    use crate::peer_trust::{WindowsPackageVerifier, WindowsPeerTrustVerifier};
    use crate::permissions_session::WindowsPermissionsSessionAndViewport;
    use crate::presence_tray::WindowsPresenceAndTray;
    use crate::process_power::WindowsProcessAndPowerManager;
    use crate::relocation::WindowsRelocationAndUpdater;
    use crate::vault_dpapi::WindowsDpapiVault;
    use crate::vm_hyperv::WindowsHypervVmDriver;
    use crate::volume_watcher::WindowsVolumeWatcher;

    pub struct WindowsPlatformBundle {
        vm_driver: Arc<WindowsHypervVmDriver>,
        secret_vault: Arc<WindowsDpapiVault>,
        peer_trust: Arc<WindowsPeerTrustVerifier>,
        package_verifier: Arc<WindowsPackageVerifier>,
        relocation: Arc<WindowsRelocationAndUpdater>,
        fs: Arc<WindowsFsAndVolume>,
        archive_iso: Arc<WindowsArchiveAndIsoTooling>,
        process_power: Arc<WindowsProcessAndPowerManager>,
        network_telemetry: Arc<WindowsNetworkAndTelemetry>,
        http_client: Arc<WindowsEphemeralHttpClient>,
        loopback_oauth: Arc<WindowsLoopbackOAuthServer>,
        volume_watcher: Arc<WindowsVolumeWatcher>,
        app_discovery: Arc<WindowsAppDiscovery>,
        presence_tray: Arc<WindowsPresenceAndTray>,
        input_accessibility: Arc<WindowsInputAndAccessibility>,
        audio: Arc<WindowsAudioCaptureAndMute>,
        clipboard: Arc<WindowsClipboardGuard>,
        overlay_rasterizer: Arc<WindowsOverlayAndRasterizer>,
        permissions_viewport: Arc<WindowsPermissionsSessionAndViewport>,
        host_scripts_media: Arc<WindowsHostScriptsAndMedia>,
    }

    impl Default for WindowsPlatformBundle {
        fn default() -> Self {
            Self::new()
        }
    }

    impl WindowsPlatformBundle {
        #[must_use]
        pub fn new() -> Self {
            Self {
                vm_driver: Arc::new(WindowsHypervVmDriver),
                secret_vault: Arc::new(WindowsDpapiVault),
                peer_trust: Arc::new(WindowsPeerTrustVerifier::new()),
                package_verifier: Arc::new(WindowsPackageVerifier),
                relocation: Arc::new(WindowsRelocationAndUpdater),
                fs: Arc::new(WindowsFsAndVolume),
                archive_iso: Arc::new(WindowsArchiveAndIsoTooling),
                process_power: Arc::new(WindowsProcessAndPowerManager::default()),
                network_telemetry: Arc::new(WindowsNetworkAndTelemetry),
                http_client: Arc::new(WindowsEphemeralHttpClient),
                loopback_oauth: Arc::new(WindowsLoopbackOAuthServer),
                volume_watcher: Arc::new(WindowsVolumeWatcher::new()),
                app_discovery: Arc::new(WindowsAppDiscovery),
                presence_tray: Arc::new(WindowsPresenceAndTray::new()),
                input_accessibility: Arc::new(WindowsInputAndAccessibility::new()),
                audio: Arc::new(WindowsAudioCaptureAndMute),
                clipboard: Arc::new(WindowsClipboardGuard::default()),
                overlay_rasterizer: Arc::new(WindowsOverlayAndRasterizer::default()),
                permissions_viewport: Arc::new(WindowsPermissionsSessionAndViewport::new()),
                host_scripts_media: Arc::new(WindowsHostScriptsAndMedia),
            }
        }
    }

    impl PlatformServices for WindowsPlatformBundle {
        fn platform_name(&self) -> &'static str {
            "windows"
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

#[cfg(target_os = "windows")]
pub use imp::WindowsPlatformBundle;

/// Non-Windows compile-safe stub indicating whether Windows adapter implementation is active.
#[cfg(not(target_os = "windows"))]
#[must_use]
pub const fn is_windows_host_active() -> bool {
    false
}

#[cfg(test)]
mod tests {
    use std::net::{IpAddr, Ipv4Addr};
    use std::path::{Path, PathBuf};

    use dictator_liberated_platform_common::{AppCapabilityProfile, DiskAttachment, DiskKind, VmBootSpec};
    use uuid::Uuid;

    use super::*;
    use crate::archive_iso::write_nocloud_iso_pure;
    use crate::http_client::{
        is_ssrf_blocked_ip, nfkc_normalize_url_input, parse_and_validate_ssrf_url,
        validate_post_response_remote_ip,
    };
    use crate::vm_hyperv::{
        build_whpx_qemu_args, build_whpx_qemu_args_with_ports, encode_smbios_type2_board_serial,
        encode_smbios_type3_chassis_serial, generate_bridge_token_hex,
        read_and_verify_slirp_handshake, validate_slirp_bridge_handshake, WindowsQemuBridgePorts,
    };
    use crate::volume_watcher::classify_windows_app_entry;

    #[test]
    fn windows_metadata_and_cross_platform_helpers_work() {
        assert_eq!(WINDOWS_ADAPTER_TARGET, "windows-x86_64");
        #[cfg(not(target_os = "windows"))]
        assert!(!is_windows_host_active());

        let spec = VmBootSpec {
            cpus: 2,
            ram_mb: 2048,
            machine_id: Uuid::nil(),
            efi_vars_path: PathBuf::from(r"C:\Dictator\efivars.fd"),
            disks: vec![DiskAttachment {
                kind: DiskKind::Working,
                path: PathBuf::from(r"C:\Dictator\working.img"),
                read_only: false,
            }],
            nat_enabled: true,
            display_enabled: false,
            vsock_cid: 3,
            serial_log_path: PathBuf::from(r"C:\Dictator\console.log"),
            maint_serial_port: PathBuf::from(r"\\.\pipe\dictator-liberated-maint"),
            shared_dirs: Vec::new(),
        };
        let args = build_whpx_qemu_args(&spec, None, 4444, true);
        let joined = args.join(" ");
        assert!(joined.contains("accel=whpx"));
        assert!(!joined.contains("if=pflash"));

        let bridged = build_whpx_qemu_args_with_ports(
            &spec,
            Some(Path::new(r"C:\QEMU\share\edk2-x86_64-code.fd")),
            &WindowsQemuBridgePorts {
                qmp_port: 4444,
                maint_port: Some(4445),
                host_proxy_port: Some(18080),
                host_proxy_smbios_file: Some(PathBuf::from(r"C:\Dictator\proxy-bridge.smbios")),
                maint_smbios_file: Some(PathBuf::from(r"C:\Dictator\maint-bridge.smbios")),
                hostfwd_guest_to_host: vec![(8642, 18642), (8643, 18643), (5900, 15900)],
            },
            false,
        )
        .join(" ");
        assert!(bridged.contains("tcg,thread=multi"));
        assert!(bridged.contains("if=pflash,format=raw,readonly=on"));
        assert!(bridged.contains("if=pflash,format=raw,file=C:\\Dictator\\efivars.fd"));
        assert!(bridged.contains("hostfwd=tcp:127.0.0.1:18642-:8642"));
        assert!(bridged.contains("type=1,version=dictator-proxy:18080"));
        assert!(bridged.contains("-smbios file=C:\\Dictator\\proxy-bridge.smbios"));
        assert!(bridged.contains("-smbios file=C:\\Dictator\\maint-bridge.smbios"));
        assert!(!bridged.contains("dictator-tok:"));
        assert!(!bridged.contains("dictator-maint:"));
        assert!(bridged.contains("socket,id=maint0,host=127.0.0.1,port=4445,server=on,wait=off"));
        assert!(bridged.contains("name=org.dictator-liberated.maintenance"));

        let disks = std::env::temp_dir().join(format!("dictator-win-disk-formats-{}", Uuid::new_v4()));
        std::fs::create_dir(&disks).unwrap();
        let working = disks.join("working.img");
        let maintenance = disks.join("maint.img");
        std::fs::write(&working, b"QFI\xfb").unwrap();
        std::fs::write(&maintenance, [0; 512]).unwrap();

        let mut spec = spec;
        spec.disks = vec![
            DiskAttachment {
                kind: DiskKind::Working,
                path: working,
                read_only: false,
            },
            DiskAttachment {
                kind: DiskKind::Maintenance,
                path: maintenance,
                read_only: true,
            },
            DiskAttachment {
                kind: DiskKind::SeedIso,
                path: disks.join("seed.iso"),
                read_only: true,
            },
        ];
        let args = build_whpx_qemu_args(&spec, None, 4444, false);
        std::fs::remove_dir_all(&disks).unwrap();
        assert!(args.iter().any(|arg| arg.starts_with("id=disk0,if=none,format=qcow2,file=")));
        assert!(args.iter().any(|arg| arg.starts_with("id=disk1,if=none,format=raw,readonly=on,file=")));
        assert!(args.iter().any(|arg| arg.starts_with("id=disk2,if=none,media=cdrom,readonly=on,file=")));

        assert!(is_ssrf_blocked_ip(
            IpAddr::V4(Ipv4Addr::new(192, 168, 1, 1)),
            &[]
        ));
        assert!(is_ssrf_blocked_ip(
            IpAddr::V4(Ipv4Addr::new(0, 1, 2, 3)),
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
            IpAddr::V4(Ipv4Addr::new(1, 1, 1, 1)),
            &[]
        ));
        assert_eq!(
            nfkc_normalize_url_input("ｈｔｔｐ：／／127\u{3002}0\u{3002}0\u{3002}1/"),
            "http://127.0.0.1/"
        );
        for blocked_url in [
            "http://localhost./secret",
            "http://127.0.0.1./secret",
            "https://user:pass@example.com/ok",
            "ｈｔｔｐ：／／ｌｏｃａｌｈｏｓｔ／",
        ] {
            assert!(parse_and_validate_ssrf_url(blocked_url, &[]).is_err());
        }
        assert!(parse_and_validate_ssrf_url("https://example.com/ok", &[]).is_ok());
        assert!(validate_post_response_remote_ip(
            Some(IpAddr::V4(Ipv4Addr::new(93, 184, 216, 34))),
            2_500,
            3_000,
            &[],
        )
        .is_ok());
        assert!(validate_post_response_remote_ip(
            Some(IpAddr::V4(Ipv4Addr::new(93, 184, 216, 34))),
            3_001,
            3_000,
            &[],
        )
        .is_err());

        let matches = classify_windows_app_entry("Visual Studio Code", r"C:\Program Files\VSCode");
        assert!(matches.contains(&AppCapabilityProfile::CodeEditorIde));

        let iso_path = std::env::temp_dir().join(format!("dictator-liberated-win-iso-{}.iso", Uuid::new_v4()));
        write_nocloud_iso_pure(&iso_path, b"#cloud-config\n", b"instance-id: win\n").unwrap();
        let iso = std::fs::read(&iso_path).unwrap();
        assert_eq!(&iso[16 * 2048 + 40..16 * 2048 + 46], b"cidata");
        let _ = std::fs::remove_file(&iso_path);
    }

    #[test]
    fn windows_host_scripts_and_media_helpers_work() {
        use dictator_liberated_platform_common::{MediaWorkerRequest, MediaWorkerResponse};

        use crate::host_scripts::{clamp_volume_percent, validate_https_link_url};
        use crate::media_worker::execute_media_request_in_process;

        assert_eq!(clamp_volume_percent(-5), 0);
        assert_eq!(clamp_volume_percent(150), 100);
        assert!(validate_https_link_url("https://example.com").is_ok());
        assert!(validate_https_link_url("http://example.com").is_err());

        let lang = execute_media_request_in_process(MediaWorkerRequest::DetectLanguage {
            text: "Hello world".into(),
        })
        .unwrap();
        assert!(matches!(
            lang,
            MediaWorkerResponse::LanguageDetect {
                language: Some(_),
                confidence
            } if confidence >= 0.5
        ));
    }

    #[test]
    fn windows_phase5_helpers_work() {
        use dictator_liberated_platform_common::RasterizeTextSpec;

        use crate::clipboard_win32::is_concealed_windows_format;
        use crate::input_win32::chunk_utf16_safe;
        use crate::overlay_d2d::rasterize_text_to_png_windows_pure;

        let chunks = chunk_utf16_safe("Hello 👋🌍 dictation", 20);
        assert!(chunks.iter().all(|c| c.encode_utf16().count() <= 20));
        assert!(is_concealed_windows_format(
            "ExcludeClipboardContentFromMonitorProcessing"
        ));
        assert!(!is_concealed_windows_format("CF_UNICODETEXT"));

        let png = rasterize_text_to_png_windows_pure(&RasterizeTextSpec {
            text: "Ready".into(),
            width: 120,
            height: 36,
            font_size_px: 14.0,
            dark_mode: false,
            rtl: false,
        })
        .unwrap();
        assert!(png.starts_with(b"\x89PNG\r\n\x1a\n"));
    }

    #[tokio::test]
    async fn slirp_bridge_handshake_and_smbios_token_tables_are_strict() {
        use std::time::Duration;
        use tokio::io::{AsyncReadExt, AsyncWriteExt};

        let tok1 = generate_bridge_token_hex();
        let tok2 = generate_bridge_token_hex();
        assert_eq!(tok1.len(), 64);
        assert!(tok1.bytes().all(|b| b.is_ascii_hexdigit()));
        assert_ne!(tok1, tok2);

        let t2 = encode_smbios_type2_board_serial(&format!("dictator-tok:{tok1}"));
        assert_eq!(t2[0], 2);
        assert_eq!(t2[1], 15);
        assert_eq!(t2[7], 1);
        assert!(t2.ends_with(&[0, 0]));
        assert!(t2.windows(tok1.len()).any(|w| w == tok1.as_bytes()));

        let t3 = encode_smbios_type3_chassis_serial(&format!("dictator-maint:{tok2}"));
        assert_eq!(t3[0], 3);
        assert_eq!(t3[1], 13);
        assert_eq!(t3[7], 1);
        assert!(t3.ends_with(&[0, 0]));
        assert!(t3.windows(tok2.len()).any(|w| w == tok2.as_bytes()));

        let valid_preamble = format!("DICTATOR-SLIRP-AUTH {tok1}\n");
        assert!(validate_slirp_bridge_handshake(
            valid_preamble.as_bytes(),
            &tok1
        ));
        assert!(!validate_slirp_bridge_handshake(
            valid_preamble.as_bytes(),
            &tok2
        ));
        assert!(!validate_slirp_bridge_handshake(
            b"GET /harness/secrets.env HTTP/1.1\r\n",
            &tok1
        ));

        // Valid handshake consumes exactly 85 bytes and leaves HTTP payload intact.
        let (mut client, mut server) = tokio::io::duplex(256);
        let http_req = b"GET /harness/ping HTTP/1.1\r\nHost: 127.0.0.1\r\n\r\n";
        client.write_all(valid_preamble.as_bytes()).await.unwrap();
        client.write_all(http_req).await.unwrap();
        client.shutdown().await.unwrap();

        assert!(
            read_and_verify_slirp_handshake(&mut server, &tok1, Duration::from_secs(1)).await
        );
        let mut remaining = Vec::new();
        server.read_to_end(&mut remaining).await.unwrap();
        assert_eq!(remaining, http_req);

        // Wrong token is rejected.
        let (mut bad_client, mut bad_server) = tokio::io::duplex(256);
        bad_client
            .write_all(format!("DICTATOR-SLIRP-AUTH {tok2}\n").as_bytes())
            .await
            .unwrap();
        bad_client.shutdown().await.unwrap();
        assert!(
            !read_and_verify_slirp_handshake(&mut bad_server, &tok1, Duration::from_secs(1)).await
        );

        // Silent client times out and is rejected.
        let (_silent_client, mut silent_server) = tokio::io::duplex(256);
        assert!(
            !read_and_verify_slirp_handshake(&mut silent_server, &tok1, Duration::from_millis(50))
                .await
        );
    }
}

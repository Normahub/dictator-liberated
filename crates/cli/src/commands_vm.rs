use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use dictator_liberated_core::config::{HarnessConfig, StorageRoots};
use dictator_liberated_core::golden::{run_golden_release_step, GoldenAcquisitionService, GoldenReleaseStep};
use dictator_liberated_core::incidents::IncidentTracker;
use dictator_liberated_core::journal::ActivityJournal;
use dictator_liberated_core::persistence::PersistenceManager;
use dictator_liberated_core::storage_migration::StorageMigrationManager;
use dictator_liberated_core::vm::VmLifecycleManager;
use dictator_liberated_core::{CoreError, CoreResult};
use dictator_liberated_platform_common::PlatformServices;
use dictator_liberated_telegram::TelegramTransport;

pub const CLI_INSTANCE_LOCK_TIMEOUT_MS: u64 = 5_000;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum VmSubcommand {
    Provision { force: bool },
    Start { fresh: bool, connect: bool },
    Stop,
    Reset,
    Remove,
    Status,
}

pub fn parse_vm_subcommand(args: &[String]) -> CoreResult<VmSubcommand> {
    let Some(sub) = args.first().map(String::as_str) else {
        return Ok(VmSubcommand::Status);
    };
    let rest = &args[1..];
    match sub {
        "provision" => {
            let force = rest.iter().any(|a| a == "--force");
            Ok(VmSubcommand::Provision { force })
        }
        "start" | "run" => {
            let fresh = rest.iter().any(|a| a == "--fresh");
            let connect = rest.iter().any(|a| a == "--connect");
            Ok(VmSubcommand::Start { fresh, connect })
        }
        "stop" => Ok(VmSubcommand::Stop),
        "reset" => Ok(VmSubcommand::Reset),
        "remove" => Ok(VmSubcommand::Remove),
        "status" => Ok(VmSubcommand::Status),
        other => Err(CoreError::InvalidInput(format!(
            "unknown vm subcommand '{other}'"
        ))),
    }
}

pub fn build_vm_manager(
    platform: Arc<dyn PlatformServices>,
    telegram: Arc<dyn TelegramTransport>,
    roots: &StorageRoots,
) -> VmLifecycleManager {
    let persistence = Arc::new(PersistenceManager::new(platform.atomic_fs()));
    let storage_mgr = Arc::new(StorageMigrationManager::new(
        persistence.clone(),
        platform.fs_inspector(),
    ));
    let golden_acq = Arc::new(GoldenAcquisitionService::new(
        persistence.clone(),
        platform.http_client(),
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
    VmLifecycleManager::new(
        platform.vm_driver(),
        platform.fs_inspector(),
        platform.process_power(),
        platform.network_telemetry(),
        platform.http_client(),
        persistence,
        storage_mgr,
        golden_acq,
        incidents,
        journal,
    )
    .with_archive_iso(platform.archive_iso())
    .with_live_debian_downloader(!cfg!(test))
}

pub async fn run_vm_subcommand(
    platform: Arc<dyn PlatformServices>,
    telegram: Arc<dyn TelegramTransport>,
    roots: &StorageRoots,
    sub: VmSubcommand,
) -> CoreResult<String> {
    let persistence = PersistenceManager::new(platform.atomic_fs());
    let mut cfg = persistence
        .load_json_resilient::<HarnessConfig>(&roots.config_path(), true)
        .await?
        .value;
    let vm_mgr = build_vm_manager(platform.clone(), telegram, roots);
    let _ = vm_mgr.refresh_initial_phase(roots).await;

    match sub {
        VmSubcommand::Provision { force } => {
            let _lock = platform
                .presence_tray()
                .acquire_single_instance(&roots.app_lock_path(), CLI_INSTANCE_LOCK_TIMEOUT_MS)
                .await?;
            let steps = vm_mgr.provision(roots, &mut cfg, None, force).await?;
            Ok(format!(
                "vm provisioned ({} steps completed; phase={:?})",
                steps.len(),
                vm_mgr.phase().await
            ))
        }
        VmSubcommand::Start { fresh, connect } => {
            let _lock = platform
                .presence_tray()
                .acquire_single_instance(&roots.app_lock_path(), CLI_INSTANCE_LOCK_TIMEOUT_MS)
                .await?;
            if connect {
                // Record pairing-requested intent in config
                persistence
                    .save_json_atomic(&roots.config_path(), &cfg)
                    .await?;
            }
            vm_mgr.start_vm(roots, &mut cfg, fresh).await?;
            Ok(format!(
                "vm started (phase={:?}, fresh={fresh})",
                vm_mgr.phase().await
            ))
        }
        VmSubcommand::Stop => {
            vm_mgr.stop_vm(roots, Duration::from_secs(15)).await?;
            Ok(format!("vm stopped (phase={:?})", vm_mgr.phase().await))
        }
        VmSubcommand::Reset => {
            vm_mgr.reset_vm_disk(roots).await?;
            Ok("vm working disk and session maps reset".to_string())
        }
        VmSubcommand::Remove => {
            vm_mgr.remove_vm(roots).await?;
            Ok(format!("vm removed (phase={:?})", vm_mgr.phase().await))
        }
        VmSubcommand::Status => {
            let phase = vm_mgr.phase().await;
            Ok(format!(
                "vm_phase={phase:?}\nhome={}\nbase_exists={}\nworking_exists={}",
                roots.config_control_root.display(),
                roots.base_disk_path().exists(),
                roots.working_disk_path().exists()
            ))
        }
    }
}

pub async fn run_golden_release_command(
    platform: Arc<dyn PlatformServices>,
    args: &[String],
) -> CoreResult<String> {
    if args.len() != 2 {
        return Err(CoreError::InvalidInput(
            "usage: dictator-liberated-cli golden-release <recipes|provision|seal|pack> <out_dir>".into(),
        ));
    }
    let step = GoldenReleaseStep::parse(&args[0])?;
    let out_dir = PathBuf::from(&args[1]);
    let persistence = PersistenceManager::new(platform.atomic_fs());
    let artifact = run_golden_release_step(&persistence, step, &out_dir).await?;
    Ok(artifact.display().to_string())
}

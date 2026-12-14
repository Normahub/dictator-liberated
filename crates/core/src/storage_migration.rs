use std::path::{Component, Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use dictator_liberated_platform_common::{FsVolumeInspector, VolumeCapabilities};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::config::{HarnessConfig, StorageRoots};
use crate::error::{CoreError, CoreResult};
use crate::persistence::PersistenceManager;

pub const MAX_PRERESET_COPIES: usize = 3;
pub const PRERESET_TTL_SECS: u64 = 7 * 86_400; // 7 days
pub const PREUPDATE_TTL_SECS: u64 = 86_400; // 24 hours
pub const MIGRATION_RESERVE_BYTES: u64 = 1024 * 1024 * 1024; // 1 GiB

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PreResetCopyInfo {
    pub path: PathBuf,
    pub file_name: String,
    pub size_bytes: u64,
    pub created_unix_secs: u64,
    pub expires_unix_secs: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MigrationReport {
    pub new_root: PathBuf,
    pub files_copied: usize,
    pub bytes_copied: u64,
    pub non_sparse_warning: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DestinationValidation {
    pub capabilities: VolumeCapabilities,
    pub required_bytes: u64,
    pub non_sparse_warning: bool,
}

/// Manages atomic two-root external storage migration, revert, pre-reset copies (3 x 7d),
/// and pre-update restore point (24h).
pub struct StorageMigrationManager {
    persistence: Arc<PersistenceManager>,
    fs_inspector: Arc<dyn FsVolumeInspector>,
}

impl StorageMigrationManager {
    #[must_use]
    pub fn new(
        persistence: Arc<PersistenceManager>,
        fs_inspector: Arc<dyn FsVolumeInspector>,
    ) -> Self {
        Self {
            persistence,
            fs_inspector,
        }
    }

    pub async fn validate_destination(
        &self,
        roots: &StorageRoots,
        dst_root: &Path,
        configured_disk_gb: u32,
        allowing_config_root: bool,
    ) -> CoreResult<DestinationValidation> {
        let norm_src = normalize_and_canonicalize_path(&roots.vm_storage_root);
        let norm_dst = normalize_and_canonicalize_path(dst_root);
        let norm_cfg = normalize_and_canonicalize_path(&roots.config_control_root);

        if norm_src == norm_dst {
            return Err(CoreError::Migration(
                "destination is identical to current VM storage root".into(),
            ));
        }

        if !allowing_config_root && norm_dst.starts_with(&norm_cfg) {
            return Err(CoreError::Migration(
                "external storage destination cannot be inside ConfigControlRoot".into(),
            ));
        }

        if norm_dst.starts_with(&norm_src) || norm_src.starts_with(&norm_dst) {
            return Err(CoreError::Migration(
                "destination cannot be nested inside or contain the current VM storage root".into(),
            ));
        }

        let caps = self.fs_inspector.inspect_volume(dst_root).await?;
        if !caps.writable {
            return Err(CoreError::Migration(
                "destination volume is read-only or not writable".into(),
            ));
        }

        if !caps.case_sensitive {
            if let Ok(mut rd) = tokio::fs::read_dir(dst_root).await {
                let mut seen = std::collections::HashSet::new();
                while let Ok(Some(entry)) = rd.next_entry().await {
                    let lower = entry.file_name().to_string_lossy().to_ascii_lowercase();
                    if !seen.insert(lower) {
                        return Err(CoreError::Migration(
                            "destination contains case-insensitive path collisions".into(),
                        ));
                    }
                }
            }
        }

        let (total_bytes, largest_file) =
            compute_dir_bytes(&[roots.vm_dir(), roots.cache_dir()]).await;
        let configured_bytes = u64::from(configured_disk_gb) * 1024 * 1024 * 1024;
        let min_max_file = configured_bytes.max(largest_file);
        if caps.max_file_size < min_max_file {
            return Err(CoreError::Migration(format!(
                "destination max file size {} < required {}",
                caps.max_file_size, min_max_file
            )));
        }

        let effective_free = caps.free_bytes.max(caps.reclaimable_bytes);
        let required_bytes = total_bytes.saturating_add(MIGRATION_RESERVE_BYTES);
        if effective_free < required_bytes {
            return Err(CoreError::Migration(format!(
                "insufficient destination space: free={} < required={}",
                effective_free, required_bytes
            )));
        }

        Ok(DestinationValidation {
            non_sparse_warning: !caps.supports_sparse,
            capabilities: caps,
            required_bytes,
        })
    }

    /// Atomically migrates `vm/` and `cache/` from `roots.vm_storage_root` to `dst_root`.
    /// On ANY error, deletes partial target directories and restores any backed-up pre-existing target state untouched.
    pub async fn migrate_storage(
        &self,
        roots: &mut StorageRoots,
        config: &mut HarnessConfig,
        dst_root: &Path,
        vm_stopped: bool,
        busy_operation: bool,
        allowing_config_root: bool,
    ) -> CoreResult<MigrationReport> {
        if !vm_stopped {
            return Err(CoreError::Migration(
                "VM must be stopped before migrating storage".into(),
            ));
        }
        if busy_operation {
            return Err(CoreError::Migration(
                "cannot migrate storage while update, provisioning, or plugin install is active"
                    .into(),
            ));
        }

        let validation = self
            .validate_destination(roots, dst_root, config.vm_disk_gb, allowing_config_root)
            .await?;

        self.persistence.ensure_dir_0700(dst_root).await?;

        let dst_vm = dst_root.join("vm");
        let dst_cache = dst_root.join("cache");
        let backup_root = dst_root.join(format!(".migration-backup-{}", Uuid::new_v4().simple()));
        let backup_vm = backup_root.join("vm");
        let backup_cache = backup_root.join("cache");

        let mut had_backup = false;
        if tokio::fs::try_exists(&dst_vm).await.unwrap_or(false)
            || tokio::fs::try_exists(&dst_cache).await.unwrap_or(false)
        {
            self.persistence.ensure_dir_0700(&backup_root).await?;
            if tokio::fs::try_exists(&dst_vm).await.unwrap_or(false) {
                tokio::fs::rename(&dst_vm, &backup_vm).await?;
            }
            if tokio::fs::try_exists(&dst_cache).await.unwrap_or(false) {
                tokio::fs::rename(&dst_cache, &backup_cache).await?;
            }
            had_backup = true;
        }

        let copy_res = self.copy_vm_and_cache(roots, &dst_vm, &dst_cache).await;

        let (files_copied, bytes_copied) = match copy_res {
            Ok(stats) => stats,
            Err(err) => {
                // Rollback: remove partial targets & restore backed-up directories untouched
                let _ = tokio::fs::remove_dir_all(&dst_vm).await;
                let _ = tokio::fs::remove_dir_all(&dst_cache).await;
                if had_backup {
                    if tokio::fs::try_exists(&backup_vm).await.unwrap_or(false) {
                        let _ = tokio::fs::rename(&backup_vm, &dst_vm).await;
                    }
                    if tokio::fs::try_exists(&backup_cache).await.unwrap_or(false) {
                        let _ = tokio::fs::rename(&backup_cache, &dst_cache).await;
                    }
                    let _ = tokio::fs::remove_dir_all(&backup_root).await;
                }
                return Err(err);
            }
        };

        // Atomically commit new root into config
        let old_vm = roots.vm_dir();
        let old_cache = roots.cache_dir();
        let prev_ext = config.external_storage_path.clone();
        config.external_storage_path = if dst_root == roots.config_control_root {
            None
        } else {
            Some(dst_root.to_path_buf())
        };

        if let Err(err) = self
            .persistence
            .save_json_atomic(&roots.config_path(), config)
            .await
        {
            config.external_storage_path = prev_ext;
            let _ = tokio::fs::remove_dir_all(&dst_vm).await;
            let _ = tokio::fs::remove_dir_all(&dst_cache).await;
            if had_backup {
                if tokio::fs::try_exists(&backup_vm).await.unwrap_or(false) {
                    let _ = tokio::fs::rename(&backup_vm, &dst_vm).await;
                }
                if tokio::fs::try_exists(&backup_cache).await.unwrap_or(false) {
                    let _ = tokio::fs::rename(&backup_cache, &dst_cache).await;
                }
                let _ = tokio::fs::remove_dir_all(&backup_root).await;
            }
            return Err(err);
        }

        roots.vm_storage_root = dst_root.to_path_buf();

        // Remove backup & old source directories only after atomic commit
        if had_backup {
            let _ = tokio::fs::remove_dir_all(&backup_root).await;
        }
        let _ = tokio::fs::remove_dir_all(&old_vm).await;
        let _ = tokio::fs::remove_dir_all(&old_cache).await;

        Ok(MigrationReport {
            new_root: dst_root.to_path_buf(),
            files_copied,
            bytes_copied,
            non_sparse_warning: validation.non_sparse_warning,
        })
    }

    pub async fn revert_to_local_storage(
        &self,
        roots: &mut StorageRoots,
        config: &mut HarnessConfig,
        vm_stopped: bool,
        busy_operation: bool,
    ) -> CoreResult<MigrationReport> {
        let local_root = roots.config_control_root.clone();
        self.migrate_storage(roots, config, &local_root, vm_stopped, busy_operation, true)
            .await
    }

    async fn copy_vm_and_cache(
        &self,
        roots: &StorageRoots,
        dst_vm: &Path,
        dst_cache: &Path,
    ) -> CoreResult<(usize, u64)> {
        let mut files = 0_usize;
        let mut bytes = 0_u64;
        for (src_dir, dst_dir) in [(roots.vm_dir(), dst_vm), (roots.cache_dir(), dst_cache)] {
            self.persistence.ensure_dir_0700(dst_dir).await?;
            if !tokio::fs::try_exists(&src_dir).await.unwrap_or(false) {
                continue;
            }
            let (f, b) = self.copy_tree_verified(&src_dir, dst_dir).await?;
            files += f;
            bytes += b;
        }
        Ok((files, bytes))
    }

    async fn copy_tree_verified(&self, src_dir: &Path, dst_dir: &Path) -> CoreResult<(usize, u64)> {
        let mut stack = vec![(src_dir.to_path_buf(), dst_dir.to_path_buf())];
        let mut count = 0_usize;
        let mut total_bytes = 0_u64;

        while let Some((src, dst)) = stack.pop() {
            self.persistence.ensure_dir_0700(&dst).await?;
            let mut rd = tokio::fs::read_dir(&src).await?;
            while let Ok(Some(entry)) = rd.next_entry().await {
                let s_path = entry.path();
                let d_path = dst.join(entry.file_name());
                let meta = tokio::fs::symlink_metadata(&s_path).await?;
                if meta.is_dir() {
                    stack.push((s_path, d_path));
                } else if meta.is_file() {
                    let expected_len = meta.len();
                    self.persistence
                        .clone_cow_or_sparse(&s_path, &d_path)
                        .await?;
                    let actual_len = tokio::fs::metadata(&d_path).await?.len();
                    if actual_len != expected_len {
                        return Err(CoreError::Migration(format!(
                            "size verification failed for {}: expected {expected_len}, got {actual_len}",
                            d_path.display()
                        )));
                    }
                    count += 1;
                    total_bytes += actual_len;
                }
            }
        }
        Ok((count, total_bytes))
    }

    // -----------------------------------------------------------------------
    // Pre-Reset Copies (max 3 slots, 7d TTL, replacing newest when full)
    // -----------------------------------------------------------------------

    pub async fn list_prereset_copies(
        &self,
        roots: &StorageRoots,
    ) -> CoreResult<Vec<PreResetCopyInfo>> {
        let mut items = Vec::new();
        let Ok(mut rd) = tokio::fs::read_dir(roots.vm_dir()).await else {
            return Ok(items);
        };
        while let Ok(Some(entry)) = rd.next_entry().await {
            let name = entry.file_name().to_string_lossy().to_string();
            if name.starts_with("prereset_") && name.ends_with(".img") {
                if let Ok(meta) = entry.metadata().await {
                    let created = parse_prereset_ts(&name).unwrap_or_else(|| {
                        meta.modified()
                            .ok()
                            .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
                            .map_or(0, |d| d.as_secs())
                    });
                    items.push(PreResetCopyInfo {
                        path: entry.path(),
                        file_name: name,
                        size_bytes: meta.len(),
                        created_unix_secs: created,
                        expires_unix_secs: created.saturating_add(PRERESET_TTL_SECS),
                    });
                }
            }
        }
        items.sort_by_key(|i| i.created_unix_secs);
        Ok(items)
    }

    /// Rotates `working.img` into a `prereset_*.img` copy (max 3; if full, replaces NEWEST slot).
    pub async fn rotate_working_to_prereset(
        &self,
        roots: &StorageRoots,
        now_secs: Option<u64>,
    ) -> CoreResult<Option<PreResetCopyInfo>> {
        let working = roots.working_disk_path();
        if !tokio::fs::try_exists(&working).await.unwrap_or(false) {
            return Ok(None);
        }
        let ts = now_secs.unwrap_or_else(current_unix_secs);
        let mut existing = self.list_prereset_copies(roots).await?;
        while existing.len() >= MAX_PRERESET_COPIES {
            // Replace newest slot so older recovery disks are preserved (Section 5.6.2)
            if let Some(newest) = existing.pop() {
                let _ = tokio::fs::remove_file(&newest.path).await;
            }
        }
        let file_name = format!(
            "prereset_{ts}_{}.img",
            &Uuid::new_v4().simple().to_string()[..6]
        );
        let dst = roots.vm_dir().join(&file_name);
        self.persistence.clone_cow_or_sparse(&working, &dst).await?;
        let size_bytes = tokio::fs::metadata(&dst)
            .await
            .map(|m| m.len())
            .unwrap_or(0);
        Ok(Some(PreResetCopyInfo {
            path: dst,
            file_name,
            size_bytes,
            created_unix_secs: ts,
            expires_unix_secs: ts.saturating_add(PRERESET_TTL_SECS),
        }))
    }

    pub async fn restore_prereset_copy(
        &self,
        roots: &StorageRoots,
        prereset_path: &Path,
        vm_stopped: bool,
    ) -> CoreResult<()> {
        if !vm_stopped {
            return Err(CoreError::Migration(
                "VM must be stopped before restoring a pre-reset disk copy".into(),
            ));
        }
        let working = roots.working_disk_path();
        if tokio::fs::try_exists(&working).await.unwrap_or(false) {
            self.persistence
                .atomic_swap(prereset_path, &working)
                .await?;
        } else {
            tokio::fs::rename(prereset_path, &working).await?;
        }
        Ok(())
    }

    pub async fn delete_prereset_copy(&self, prereset_path: &Path) -> CoreResult<()> {
        if tokio::fs::try_exists(prereset_path).await.unwrap_or(false) {
            tokio::fs::remove_file(prereset_path).await?;
        }
        Ok(())
    }

    /// Prunes expired `prereset_*.img` (>= 7 days) and `preupdate.img` (>= 24 hours).
    pub async fn prune_expired_copies(
        &self,
        roots: &StorageRoots,
        now: SystemTime,
    ) -> CoreResult<usize> {
        let mut pruned = 0;
        let now_secs = now.duration_since(UNIX_EPOCH).unwrap_or_default().as_secs();

        for item in self.list_prereset_copies(roots).await? {
            if now_secs >= item.expires_unix_secs {
                let _ = tokio::fs::remove_file(&item.path).await;
                pruned += 1;
            }
        }

        let preupdate = roots.preupdate_disk_path();
        if let Ok(meta) = tokio::fs::metadata(&preupdate).await {
            if let Ok(mtime) = meta.modified() {
                if now.duration_since(mtime).unwrap_or_default()
                    >= Duration::from_secs(PREUPDATE_TTL_SECS)
                {
                    let _ = tokio::fs::remove_file(&preupdate).await;
                    pruned += 1;
                }
            }
        }
        Ok(pruned)
    }
}

async fn compute_dir_bytes(dirs: &[PathBuf]) -> (u64, u64) {
    let mut total = 0_u64;
    let mut largest = 0_u64;
    let mut stack: Vec<PathBuf> = dirs.to_vec();
    while let Some(dir) = stack.pop() {
        let Ok(mut rd) = tokio::fs::read_dir(&dir).await else {
            continue;
        };
        while let Ok(Some(entry)) = rd.next_entry().await {
            if let Ok(meta) = entry.metadata().await {
                if meta.is_dir() {
                    stack.push(entry.path());
                } else if meta.is_file() {
                    let len = meta.len();
                    total = total.saturating_add(len);
                    largest = largest.max(len);
                }
            }
        }
    }
    (total, largest)
}

fn parse_prereset_ts(name: &str) -> Option<u64> {
    let rest = name.strip_prefix("prereset_")?;
    let ts_part = rest.split('_').next()?;
    ts_part.parse::<u64>().ok()
}

fn current_unix_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
}

fn lexically_normalize(path: &Path) -> PathBuf {
    let abs = if path.is_absolute() {
        path.to_path_buf()
    } else if let Ok(cwd) = std::env::current_dir() {
        cwd.join(path)
    } else {
        path.to_path_buf()
    };
    let mut out = PathBuf::new();
    for comp in abs.components() {
        match comp {
            Component::Prefix(p) => out.push(p.as_os_str()),
            Component::RootDir => out.push(comp.as_os_str()),
            Component::CurDir => {}
            Component::ParentDir => {
                if !out.pop() {
                    out.push(comp.as_os_str());
                }
            }
            Component::Normal(s) => out.push(s),
        }
    }
    out
}

fn normalize_and_canonicalize_path(path: &Path) -> PathBuf {
    if let Ok(canon) = std::fs::canonicalize(path) {
        return canon;
    }
    let normalized = lexically_normalize(path);
    if let Ok(canon) = std::fs::canonicalize(&normalized) {
        return canon;
    }
    let mut ancestor = normalized.as_path();
    let mut suffix: Vec<std::ffi::OsString> = Vec::new();
    while !ancestor.exists() {
        if let Some(name) = ancestor.file_name() {
            suffix.push(name.to_os_string());
        } else {
            break;
        }
        if let Some(parent) = ancestor.parent() {
            ancestor = parent;
        } else {
            break;
        }
    }
    let mut resolved = std::fs::canonicalize(ancestor).unwrap_or_else(|_| ancestor.to_path_buf());
    for part in suffix.into_iter().rev() {
        resolved.push(part);
    }
    resolved
}

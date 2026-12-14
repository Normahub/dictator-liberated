use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, RwLock};
use std::time::{SystemTime, UNIX_EPOCH};

use dictator_liberated_platform_common::{AtomicFs, FileStamp, PlatformError};
use serde::de::DeserializeOwned;
use serde::Serialize;
use uuid::Uuid;

use crate::config::canonical_sorted_pretty_json;
use crate::error::CoreResult;

#[derive(Debug, Clone)]
struct CachedJsonEntry {
    stamp: FileStamp,
    raw_json: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LoadedSource {
    DefaultMissing,
    CacheHit,
    Disk,
    QuarantinedCorrupt,
}

#[derive(Debug, Clone)]
pub struct ResilientLoad<T> {
    pub value: T,
    pub source: LoadedSource,
    pub quarantined_path: Option<PathBuf>,
    pub quarantine_error: Option<String>,
}

/// Atomic file persistence + `FileStamp` caching + corrupt JSON `.unreadable.<ts>` quarantine.
pub struct PersistenceManager {
    atomic_fs: Arc<dyn AtomicFs>,
    cache: RwLock<HashMap<PathBuf, CachedJsonEntry>>,
}

impl PersistenceManager {
    #[must_use]
    pub fn new(atomic_fs: Arc<dyn AtomicFs>) -> Self {
        Self {
            atomic_fs,
            cache: RwLock::new(HashMap::new()),
        }
    }

    pub async fn ensure_dir_0700(&self, dir: &Path) -> CoreResult<()> {
        tokio::fs::create_dir_all(dir).await?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let _ = tokio::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o700)).await;
        }
        let _ = self.atomic_fs.set_owner_only_acl(dir, true).await;
        Ok(())
    }

    /// Saves `value` atomically using canonical sorted pretty JSON (`tmp` + `fsync` + `atomic_replace`).
    pub async fn save_json_atomic<T: Serialize>(&self, path: &Path, value: &T) -> CoreResult<()> {
        let json = canonical_sorted_pretty_json(value)?;
        self.write_bytes_atomic(path, json.as_bytes()).await?;
        if let Ok(stamp) = self.effective_file_stamp(path).await {
            if let Ok(mut guard) = self.cache.write() {
                guard.insert(
                    path.to_path_buf(),
                    CachedJsonEntry {
                        stamp,
                        raw_json: json,
                    },
                );
            }
        }
        Ok(())
    }

    pub async fn write_bytes_atomic(&self, path: &Path, bytes: &[u8]) -> CoreResult<()> {
        // BUG-30: Avoid redundant .tmp + rename cycles on eCryptfs (18.3x-112.7x WAF)
        // when the on-disk file already contains the exact same bytes.
        if let Ok(existing) = tokio::fs::read(path).await {
            if existing.as_slice() == bytes {
                return Ok(());
            }
        }
        if let Some(parent) = path.parent() {
            self.ensure_dir_0700(parent).await?;
        }
        let tmp_name = format!(
            ".{}.tmp.{}",
            path.file_name().and_then(|n| n.to_str()).unwrap_or("state"),
            Uuid::new_v4().simple()
        );
        let tmp_path = path.with_file_name(tmp_name);

        {
            use tokio::io::AsyncWriteExt;
            let mut file = tokio::fs::OpenOptions::new()
                .create_new(true)
                .write(true)
                .open(&tmp_path)
                .await?;
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                let _ = file
                    .set_permissions(std::fs::Permissions::from_mode(0o600))
                    .await;
            }
            file.write_all(bytes).await?;
            file.sync_all().await?;
        }

        match self.atomic_fs.atomic_replace(&tmp_path, path).await {
            Ok(()) => {}
            Err(PlatformError::NotFound(_)) if tmp_path.exists() => {
                // Fallback when running against in-memory mock AtomicFs while files live on real TempDir.
                tokio::fs::rename(&tmp_path, path).await?;
            }
            Err(e) => {
                let _ = tokio::fs::remove_file(&tmp_path).await;
                return Err(e.into());
            }
        }

        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let _ = tokio::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600)).await;
        }
        let _ = self.atomic_fs.set_owner_only_acl(path, false).await;
        Ok(())
    }

    /// Loads JSON with `FileStamp` cache hit detection and `.unreadable.<ts>` quarantine on corruption.
    pub async fn load_json_resilient<T: DeserializeOwned + Default>(
        &self,
        path: &Path,
        quarantine_on_corrupt: bool,
    ) -> CoreResult<ResilientLoad<T>> {
        if !tokio::fs::try_exists(path).await.unwrap_or(false) {
            if let Ok(mut guard) = self.cache.write() {
                guard.remove(path);
            }
            return Ok(ResilientLoad {
                value: T::default(),
                source: LoadedSource::DefaultMissing,
                quarantined_path: None,
                quarantine_error: None,
            });
        }

        let stamp = self.effective_file_stamp(path).await.ok();
        if let Some(current_stamp) = stamp {
            if let Ok(guard) = self.cache.read() {
                if let Some(entry) = guard.get(path) {
                    if entry.stamp == current_stamp {
                        if let Ok(decoded) = serde_json::from_str::<T>(&entry.raw_json) {
                            return Ok(ResilientLoad {
                                value: decoded,
                                source: LoadedSource::CacheHit,
                                quarantined_path: None,
                                quarantine_error: None,
                            });
                        }
                    }
                }
            }
        }

        let raw_bytes = tokio::fs::read(path).await?;
        match std::str::from_utf8(&raw_bytes)
            .map_err(|e| e.to_string())
            .and_then(|s| serde_json::from_str::<T>(s).map_err(|e| e.to_string()))
        {
            Ok(decoded) => {
                if let (Some(st), Ok(raw_str)) = (stamp, String::from_utf8(raw_bytes)) {
                    if let Ok(mut guard) = self.cache.write() {
                        guard.insert(
                            path.to_path_buf(),
                            CachedJsonEntry {
                                stamp: st,
                                raw_json: raw_str,
                            },
                        );
                    }
                }
                Ok(ResilientLoad {
                    value: decoded,
                    source: LoadedSource::Disk,
                    quarantined_path: None,
                    quarantine_error: None,
                })
            }
            Err(err_msg) => {
                if let Ok(mut guard) = self.cache.write() {
                    guard.remove(path);
                }
                let quarantined_path = if quarantine_on_corrupt {
                    Some(self.quarantine_file(path, "unreadable").await?)
                } else {
                    None
                };
                Ok(ResilientLoad {
                    value: T::default(),
                    source: LoadedSource::QuarantinedCorrupt,
                    quarantined_path,
                    quarantine_error: Some(err_msg),
                })
            }
        }
    }

    pub async fn quarantine_file(&self, path: &Path, reason_suffix: &str) -> CoreResult<PathBuf> {
        let ts = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_secs();
        let file_name = path
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("state.json");
        let mut candidate = path.with_file_name(format!("{file_name}.{reason_suffix}.{ts}"));
        if tokio::fs::try_exists(&candidate).await.unwrap_or(false) {
            candidate = path.with_file_name(format!(
                "{file_name}.{reason_suffix}.{ts}.{}",
                &Uuid::new_v4().simple().to_string()[..6]
            ));
        }
        tokio::fs::rename(path, &candidate).await?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let _ = tokio::fs::set_permissions(&candidate, std::fs::Permissions::from_mode(0o600))
                .await;
        }
        Ok(candidate)
    }

    pub async fn clone_cow_or_sparse(&self, src: &Path, dst: &Path) -> CoreResult<()> {
        if let Some(parent) = dst.parent() {
            self.ensure_dir_0700(parent).await?;
        }
        match self.atomic_fs.clone_cow_or_sparse(src, dst).await {
            Ok(()) => Ok(()),
            Err(PlatformError::NotFound(_)) if src.exists() => {
                tokio::fs::copy(src, dst).await?;
                Ok(())
            }
            Err(e) => Err(e.into()),
        }
    }

    pub async fn atomic_swap(&self, a: &Path, b: &Path) -> CoreResult<()> {
        match self.atomic_fs.atomic_swap(a, b).await {
            Ok(()) => Ok(()),
            Err(PlatformError::NotFound(_)) if a.exists() && b.exists() => {
                let tmp = a.with_file_name(format!(".swap.{}", Uuid::new_v4().simple()));
                tokio::fs::rename(a, &tmp).await?;
                tokio::fs::rename(b, a).await?;
                tokio::fs::rename(&tmp, b).await?;
                Ok(())
            }
            Err(e) => Err(e.into()),
        }
    }

    pub async fn effective_file_stamp(&self, path: &Path) -> CoreResult<FileStamp> {
        match self.atomic_fs.file_stamp(path).await {
            Ok(stamp) => Ok(stamp),
            Err(PlatformError::NotFound(_)) if path.exists() => {
                let meta = tokio::fs::metadata(path).await?;
                let modified_unix_ns = meta
                    .modified()
                    .ok()
                    .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
                    .map_or(0, |d| d.as_nanos());
                #[cfg(unix)]
                let file_id = {
                    use std::os::unix::fs::MetadataExt;
                    meta.ino()
                };
                #[cfg(not(unix))]
                let file_id = 0_u64;
                Ok(FileStamp {
                    file_id,
                    modified_unix_ns,
                    size_bytes: meta.len(),
                })
            }
            Err(e) => Err(e.into()),
        }
    }

    pub fn invalidate_cache(&self, path: &Path) {
        if let Ok(mut guard) = self.cache.write() {
            guard.remove(path);
        }
    }
}

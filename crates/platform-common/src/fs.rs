use std::path::Path;

use async_trait::async_trait;
use serde::{Deserialize, Serialize};

use crate::error::PlatformResult;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct VolumeCapabilities {
    pub fs_type: String,
    pub supports_sparse: bool,
    pub case_sensitive: bool,
    pub max_file_size: u64,
    pub writable: bool,
    pub free_bytes: u64,
    pub reclaimable_bytes: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct FileStamp {
    pub file_id: u64,
    pub modified_unix_ns: u128,
    pub size_bytes: u64,
}

/// Contract 2.5a: Filesystem & Volume Inspection.
#[async_trait]
pub trait FsVolumeInspector: Send + Sync {
    async fn inspect_volume(&self, path: &Path) -> PlatformResult<VolumeCapabilities>;
}

/// Contract 2.5b: Atomic Persistence, CoW/Sparse Cloning & Owner-Only ACLs.
#[async_trait]
pub trait AtomicFs: Send + Sync {
    async fn clone_cow_or_sparse(&self, src: &Path, dst: &Path) -> PlatformResult<()>;
    async fn atomic_replace(&self, tmp: &Path, dst: &Path) -> PlatformResult<()>;
    async fn atomic_swap(&self, a: &Path, b: &Path) -> PlatformResult<()>;
    async fn append_exclusive(&self, path: &Path, data: &[u8]) -> PlatformResult<()>;
    async fn set_owner_only_acl(&self, path: &Path, is_dir: bool) -> PlatformResult<()>;
    async fn read_jsonl_reverse_64kb(
        &self,
        path: &Path,
        max_bytes: usize,
    ) -> PlatformResult<Vec<String>>;
    async fn file_stamp(&self, path: &Path) -> PlatformResult<FileStamp>;
}

use std::path::{Path, PathBuf};

use async_trait::async_trait;
use serde::{Deserialize, Serialize};

use crate::error::{PlatformError, PlatformResult};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ArchiveEntrySpec {
    pub archive_path: String,
    pub source_path: PathBuf,
}

/// Validates an archive member path per Contract 2.6:
/// rejects empty paths, paths > 200 bytes, leading `/`, `..` components, NUL/control chars, or backslashes.
pub fn validate_archive_member_path(path: &str) -> PlatformResult<()> {
    if path.is_empty() {
        return Err(PlatformError::InvalidInput(
            "archive member path cannot be empty".into(),
        ));
    }
    if path.len() > 200 {
        return Err(PlatformError::InvalidInput(format!(
            "archive member path exceeds 200 bytes: {}",
            path.len()
        )));
    }
    if path.starts_with('/') || path.starts_with('\\') {
        return Err(PlatformError::InvalidInput(
            "archive member path cannot start with a slash".into(),
        ));
    }
    if path
        .chars()
        .any(|c| c == '\0' || c.is_control() || c == '\\')
    {
        return Err(PlatformError::InvalidInput(
            "archive member path contains unsafe control or backslash character".into(),
        ));
    }
    for segment in path.split('/') {
        if segment == ".." {
            return Err(PlatformError::InvalidInput(
                "archive member path cannot contain '..' traversal".into(),
            ));
        }
    }
    Ok(())
}

/// Contract 2.6: Archive, Compression & Seed ISO Tooling.
#[async_trait]
pub trait ArchiveAndIsoTooling: Send + Sync {
    async fn build_nocloud_iso(
        &self,
        out_iso: &Path,
        user_data: &[u8],
        meta_data: &[u8],
    ) -> PlatformResult<()>;

    async fn decompress_zstd_sparse(
        &self,
        src: &Path,
        dst: &Path,
        window_log: u32,
        max_bytes: u64,
    ) -> PlatformResult<u64>;

    async fn create_zip_0600(
        &self,
        entries: &[ArchiveEntrySpec],
        out_zip: &Path,
    ) -> PlatformResult<()>;

    async fn extract_archive_safe(
        &self,
        src: &Path,
        dst: &Path,
        timeout_secs: u64,
    ) -> PlatformResult<Vec<PathBuf>>;
}

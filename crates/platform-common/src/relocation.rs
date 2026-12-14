use std::path::{Path, PathBuf};

use async_trait::async_trait;
use serde::{Deserialize, Serialize};

use crate::error::PlatformResult;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum RelocationState {
    InPlace,
    QuarantinedOrReadOnly {
        mount_path: PathBuf,
        original_install_dir: Option<PathBuf>,
    },
}

/// Contract 2.4: App Relocation, Quarantine & Atomic Self-Update Handoff.
#[async_trait]
pub trait RelocationAndUpdater: Send + Sync {
    async fn detect_quarantine_or_readonly(&self) -> PlatformResult<RelocationState>;
    async fn verify_install_writable(&self, install_dir: &Path) -> PlatformResult<()>;
    async fn clear_quarantine_markers(&self, staged_dir: &Path) -> PlatformResult<()>;
    async fn spawn_detached_swapper(
        &self,
        pid: u32,
        current_dir: &Path,
        staged_dir: &Path,
    ) -> PlatformResult<()>;
}

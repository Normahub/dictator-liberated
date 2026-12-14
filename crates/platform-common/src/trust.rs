use std::path::{Path, PathBuf};

use async_trait::async_trait;
use serde::{Deserialize, Serialize};

use crate::error::PlatformResult;

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct PeerCredential {
    pub pid: u32,
    pub uid: Option<u32>,
    pub gid: Option<u32>,
    pub exe_path: Option<PathBuf>,
    pub token_bytes: Vec<u8>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum PeerVerdict {
    Trusted,
    Setup,
    Outdated,
    Unhardened,
    Stranger,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct VerifiedPackageMetadata {
    pub app_id: String,
    pub build_number: u64,
    pub version: String,
}

/// Contract 2.3a: Peer-Trust Verification (expected to maintain a bounded <=64-entry verdict cache).
#[async_trait]
pub trait PeerTrustVerifier: Send + Sync {
    async fn verify_ipc_peer(&self, cred: &PeerCredential) -> PlatformResult<PeerVerdict>;
}

/// Contract 2.3b: Binary-Integrity & Update Archive Signature Verification.
#[async_trait]
pub trait PackageVerifier: Send + Sync {
    async fn verify_archive_signatures(
        &self,
        archive_path: &Path,
        dsa_pub: &[u8],
        ed25519_pub: &[u8],
    ) -> PlatformResult<VerifiedPackageMetadata>;

    async fn inspect_unpacked_package(
        &self,
        unpacked_dir: &Path,
    ) -> PlatformResult<VerifiedPackageMetadata>;
}

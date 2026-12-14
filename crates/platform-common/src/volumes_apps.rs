use std::path::{Path, PathBuf};

use async_trait::async_trait;
use serde::{Deserialize, Serialize};
use tokio::sync::broadcast;

use crate::error::PlatformResult;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum VolumeEventKind {
    PreUnmount,
    Unmounted,
    Mounted,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct VolumeEvent {
    pub kind: VolumeEventKind,
    pub mount_point: PathBuf,
    pub volume_id: String,
    pub label: Option<String>,
}

/// The 9 curated software capability profiles from Contract 2.10 / TZ.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum AppCapabilityProfile {
    CodeEditorIde,
    TerminalShell,
    Browser,
    DesignCreative,
    OfficeProductivity,
    NotesKnowledge,
    Communication,
    MediaAudioVideo,
    DatabaseDevTools,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DiscoveredApp {
    pub id: String,
    pub name: String,
    pub path: PathBuf,
    pub version: Option<String>,
    pub profile_matches: Vec<AppCapabilityProfile>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CompanionClientInfo {
    pub app_id: String,
    pub path: PathBuf,
    pub version: String,
    pub build_number: u64,
    pub harness_resources_present: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StagedAssetStatus {
    pub path: PathBuf,
    pub byte_size: u64,
    pub growing: bool,
    pub stalled: bool,
}

/// Contract 2.10a: Removable Volume Lifecycle.
#[async_trait]
pub trait VolumeWatcher: Send + Sync {
    async fn subscribe_volume_events(&self) -> PlatformResult<broadcast::Receiver<VolumeEvent>>;
}

/// Contract 2.10b: Application Discovery.
#[async_trait]
pub trait AppDiscovery: Send + Sync {
    async fn scan_installed_apps(&self) -> PlatformResult<Vec<DiscoveredApp>>;
    async fn discover_companion_client(&self) -> PlatformResult<Option<CompanionClientInfo>>;
    async fn inspect_staged_asset(&self, path: &Path) -> PlatformResult<StagedAssetStatus>;
}

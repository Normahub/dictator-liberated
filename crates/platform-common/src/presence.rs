use std::path::{Path, PathBuf};

use async_trait::async_trait;
use serde::{Deserialize, Serialize};
use tokio::sync::broadcast;

use crate::error::PlatformResult;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SingleInstanceGuard {
    pub lock_path: PathBuf,
    pub pid: u32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum AutostartOutcome {
    Configured,
    ManualApprovalRequired,
    Removed,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum TrayVisualState {
    Recording,
    Active,
    Dimmed,
    Attention,
    Hop,
    Hidden,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AppearanceSnapshot {
    pub dark_mode: bool,
    pub reduce_motion: bool,
    pub dpi_scale: f32,
    pub window_occluded: bool,
    pub locale: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum HapticPattern {
    Alignment,
    Generic,
    LevelChange,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ModalAlertSpec {
    pub title: String,
    pub message: String,
    pub primary_label: String,
    pub secondary_label: Option<String>,
    pub suppression_checkbox_label: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ModalAlertOutcome {
    pub primary_clicked: bool,
    pub suppressed: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FileDialogSpec {
    pub title: String,
    pub default_name: Option<String>,
    pub directory_only: bool,
    pub save_mode: bool,
}

/// Contract 2.11: Single-Instance Lock, Presence, Tray, Windows, Dialogs & Haptics.
#[async_trait]
pub trait AppPresenceAndTray: Send + Sync {
    async fn acquire_single_instance(
        &self,
        lock_path: &Path,
        timeout_ms: u64,
    ) -> PlatformResult<SingleInstanceGuard>;

    async fn activate_existing_instance(&self) -> PlatformResult<()>;
    async fn set_tray_mode(&self, tray_only: bool) -> PlatformResult<()>;
    async fn set_autostart(&self, enabled: bool) -> PlatformResult<AutostartOutcome>;
    async fn set_tray_icon(
        &self,
        state: TrayVisualState,
        tooltip: &str,
        a11y_label: &str,
    ) -> PlatformResult<()>;

    async fn current_appearance(&self) -> PlatformResult<AppearanceSnapshot>;
    async fn window_occlusion_and_theme_stream(
        &self,
    ) -> PlatformResult<broadcast::Receiver<AppearanceSnapshot>>;

    async fn show_modal_alert(&self, spec: ModalAlertSpec) -> PlatformResult<ModalAlertOutcome>;
    async fn open_file_dialog(&self, spec: FileDialogSpec) -> PlatformResult<Option<PathBuf>>;
    async fn open_terminal_command(&self, command: &str) -> PlatformResult<()>;
    async fn reveal_in_file_manager(&self, path: &Path) -> PlatformResult<()>;
    async fn trigger_haptic(&self, pattern: HapticPattern) -> PlatformResult<()>;
}

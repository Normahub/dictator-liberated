use std::path::PathBuf;

use async_trait::async_trait;
use serde::{Deserialize, Serialize};
use tokio::sync::broadcast;

use crate::error::PlatformResult;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum InputChannelKind {
    Intercepted,
    Passive,
    RawHardware,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum KeyAction {
    Down,
    Up,
    ModifierChanged,
    MouseDown,
    MouseUp,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct InputEvent {
    pub channel: InputChannelKind,
    pub action: KeyAction,
    pub key_code: u32,
    pub modifiers: u32,
    pub timestamp_us: u64,
    pub is_synthetic: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct RectF {
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub height: f64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct FocusSnapshot {
    pub app_pid: u32,
    pub app_id: String,
    pub app_name: String,
    pub exe_path: Option<PathBuf>,
    pub element_role: Option<String>,
    pub is_password_or_secure: bool,
    pub is_web_document: bool,
    pub caret_rect: Option<RectF>,
    pub field_rect: Option<RectF>,
    pub preceding_3_chars: Option<String>,
    pub off_focus: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct UiAutomationCommand {
    pub action: String,
    pub target_pid: Option<u32>,
    pub selector: Option<String>,
    pub value: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct UiAutomationResult {
    pub ok: bool,
    pub payload: serde_json::Value,
}

/// Contract 2.12: Global Input Interception, Synthesis & Accessibility UI Tree.
#[async_trait]
pub trait InputAndAccessibility: Send + Sync {
    async fn subscribe_input_events(&self) -> PlatformResult<broadcast::Receiver<InputEvent>>;
    async fn set_swallow_keys(&self, keys: Vec<u32>) -> PlatformResult<()>;
    fn user_input_revision(&self) -> u64;
    async fn is_secure_keyboard_locked(&self) -> PlatformResult<bool>;
    async fn check_tap_health(&self) -> PlatformResult<bool>;

    async fn send_unicode_chunks(
        &self,
        text: &str,
        max_utf16_per_chunk: usize,
    ) -> PlatformResult<()>;
    async fn send_shift_return(&self) -> PlatformResult<()>;
    async fn send_paste_shortcut(&self) -> PlatformResult<()>;
    async fn send_chord_breaker(&self) -> PlatformResult<()>;

    async fn query_focus_snapshot(&self, timeout_ms: u64) -> PlatformResult<FocusSnapshot>;
    async fn mutate_focused_text(
        &self,
        new_value: &str,
        selection: Option<(usize, usize)>,
    ) -> PlatformResult<()>;
    async fn reactivate_app(&self, pid: u32, timeout_ms: u64) -> PlatformResult<()>;
    async fn run_ui_automation(
        &self,
        cmd: UiAutomationCommand,
    ) -> PlatformResult<UiAutomationResult>;
}

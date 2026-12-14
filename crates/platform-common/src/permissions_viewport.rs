use async_trait::async_trait;
use serde::{Deserialize, Serialize};
use tokio::sync::broadcast;

use crate::error::PlatformResult;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum OsPermissionKind {
    Microphone,
    Accessibility,
    SpeechRecognition,
    Automation,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum PermissionGrantState {
    Granted,
    Denied,
    NotDetermined,
    Restricted,
    Stale,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum SessionLockEvent {
    Locked,
    Unlocked,
    ActiveChanged(bool),
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct VncViewportConfig {
    pub vsock_port: u32,
    pub loopback_ws_port: Option<u16>,
    pub passive_view_only: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct ViewportPointerEvent {
    pub x: f64,
    pub y: f64,
    pub buttons: u8,
    pub scroll_delta_y: f64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct ViewportKeyEvent {
    pub keysym_or_vk: u32,
    pub pressed: bool,
    pub ctrl: bool,
    pub alt: bool,
    pub shift: bool,
    pub super_key: bool,
}

impl ViewportKeyEvent {
    /// Returns true if the `Ctrl+Alt` (without `Shift` or `Super`) takeover release chord is pressed.
    #[must_use]
    pub fn is_takeover_release_chord(&self) -> bool {
        self.pressed && self.ctrl && self.alt && !self.shift && !self.super_key
    }
}

#[async_trait]
pub trait VmViewportSession: Send + Sync {
    fn ws_bridge_url(&self) -> Option<String>;
    async fn set_takeover(&self, active: bool) -> PlatformResult<()>;
    async fn is_takeover_active(&self) -> bool;
    async fn send_pointer(&self, ev: ViewportPointerEvent) -> PlatformResult<()>;
    async fn send_key(&self, ev: ViewportKeyEvent) -> PlatformResult<()>;
    async fn close(self: Box<Self>) -> PlatformResult<()>;
}

/// Contract 2.16: Permissions, Settings Deep-Links, Session Lifecycle & Interactive VM Display.
#[async_trait]
pub trait PermissionsSessionAndViewport: Send + Sync {
    async fn check_permission(
        &self,
        kind: OsPermissionKind,
    ) -> PlatformResult<PermissionGrantState>;
    async fn request_permission(
        &self,
        kind: OsPermissionKind,
    ) -> PlatformResult<PermissionGrantState>;
    async fn open_permission_settings(&self, kind: OsPermissionKind) -> PlatformResult<()>;
    async fn repair_stale_permission(&self, kind: OsPermissionKind) -> PlatformResult<()>;
    async fn subscribe_session_events(
        &self,
    ) -> PlatformResult<broadcast::Receiver<SessionLockEvent>>;
    async fn attach_vm_viewport(
        &self,
        config: VncViewportConfig,
    ) -> PlatformResult<Box<dyn VmViewportSession>>;
}

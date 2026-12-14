use async_trait::async_trait;
use serde::{Deserialize, Serialize};

use crate::error::PlatformResult;
use crate::input::RectF;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MonitorFrame {
    pub index: usize,
    pub name: String,
    pub bounds: RectF,
    pub work_area: RectF,
    pub scale_factor: f32,
    pub is_primary: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum OverlayWindowLevel {
    Floating,
    StatusBar,
    AboveMenuBar,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct OverlayPanelSpec {
    pub panel_id: String,
    pub visible: bool,
    pub click_through: bool,
    pub level: OverlayWindowLevel,
    pub frame: RectF,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RasterizeTextSpec {
    pub text: String,
    pub width: u32,
    pub height: u32,
    pub font_size_px: f32,
    pub dark_mode: bool,
    pub rtl: bool,
}

/// Contract 2.15: Non-Activating Overlays, Offscreen Rasterization & Accessibility Announcements.
#[async_trait]
pub trait OverlayAndRasterizer: Send + Sync {
    async fn list_monitors(&self) -> PlatformResult<Vec<MonitorFrame>>;
    async fn pointer_screen_index(&self) -> PlatformResult<usize>;
    async fn configure_overlay_panel(&self, spec: OverlayPanelSpec) -> PlatformResult<()>;
    async fn rasterize_text_to_png(&self, spec: RasterizeTextSpec) -> PlatformResult<Vec<u8>>;
    async fn announce_screen_reader(&self, message: &str, assertive: bool) -> PlatformResult<()>;
}

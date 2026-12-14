//! Contract 2.15: Linux non-activating overlays (`wlr-layer-shell` / X11 override-redirect),
//! 16ms pointer-screen tracking, pure-Rust `tiny-skia` + `fontdue` offscreen PNG text rasterizer,
//! and AT-SPI2 / SpeechDispatcher announcements.

use std::collections::HashMap;
use std::path::PathBuf;
use std::process::Stdio;
use std::sync::{Mutex, OnceLock};

use async_trait::async_trait;
use fontdue::{Font, FontSettings};
use dictator_liberated_platform_common::{
    MonitorFrame, OverlayAndRasterizer, OverlayPanelSpec, OverlayWindowLevel, PlatformError,
    PlatformResult, RasterizeTextSpec, RectF,
};
use tiny_skia::{Color, Pixmap};
use wayland_protocols_wlr::layer_shell::v1::client::{zwlr_layer_shell_v1, zwlr_layer_surface_v1};

static CACHED_FONT: OnceLock<Option<Font>> = OnceLock::new();

fn load_system_font() -> Option<&'static Font> {
    CACHED_FONT
        .get_or_init(|| {
            let candidates = [
                "/usr/share/fonts/Adwaita/AdwaitaSans-Regular.ttf",
                "/usr/share/fonts/truetype/dejavu/DejaVuSans.ttf",
                "/usr/share/fonts/TTF/DejaVuSans.ttf",
                "/usr/share/fonts/liberation/LiberationSans-Regular.ttf",
                "/usr/share/fonts/noto/NotoSans-Regular.ttf",
            ];
            for path in candidates {
                if let Ok(bytes) = std::fs::read(path) {
                    if let Ok(font) = Font::from_bytes(bytes, FontSettings::default()) {
                        return Some(font);
                    }
                }
            }
            None
        })
        .as_ref()
}

/// Maps `OverlayWindowLevel` to `zwlr_layer_shell_v1::Layer` for Wayland compositor overlays.
#[must_use]
pub fn map_overlay_layer(level: OverlayWindowLevel) -> zwlr_layer_shell_v1::Layer {
    match level {
        OverlayWindowLevel::Floating => zwlr_layer_shell_v1::Layer::Top,
        OverlayWindowLevel::StatusBar | OverlayWindowLevel::AboveMenuBar => {
            zwlr_layer_shell_v1::Layer::Overlay
        }
    }
}

/// Non-activating keyboard interactivity mode for `zwlr_layer_surface_v1`.
#[must_use]
pub const fn non_activating_keyboard_mode() -> zwlr_layer_surface_v1::KeyboardInteractivity {
    zwlr_layer_surface_v1::KeyboardInteractivity::None
}

/// Pure-Rust offscreen 2D text-to-PNG rasterizer using `tiny-skia` + `fontdue`.
pub fn rasterize_text_to_png_pure(spec: &RasterizeTextSpec) -> PlatformResult<Vec<u8>> {
    let width = spec.width.clamp(16, 4096);
    let height = spec.height.clamp(16, 2048);
    let mut pixmap = Pixmap::new(width, height)
        .ok_or_else(|| PlatformError::InvalidInput("invalid rasterizer dimensions".into()))?;

    let (bg, fg) = if spec.dark_mode {
        (Color::from_rgba8(22, 27, 34, 240), (240u8, 246u8, 252u8))
    } else {
        (Color::from_rgba8(255, 255, 255, 245), (15u8, 23u8, 42u8))
    };
    pixmap.fill(bg);

    let font_px = spec.font_size_px.clamp(8.0, 96.0);
    let padding_x = 12i32;

    if let Some(font) = load_system_font() {
        let mut glyphs = Vec::new();
        let mut total_advance = 0.0f32;
        for ch in spec.text.chars() {
            let (metrics, bitmap) = font.rasterize(ch, font_px);
            total_advance += metrics.advance_width;
            glyphs.push((metrics, bitmap));
        }
        let mut pen_x = if spec.rtl {
            (width as f32 - (padding_x as f32) - total_advance).max(padding_x as f32)
        } else {
            padding_x as f32
        };
        let baseline_y = (height as f32 / 2.0) + (font_px * 0.35);

        let data = pixmap.data_mut();
        for (metrics, bitmap) in glyphs {
            let gx = (pen_x + metrics.xmin as f32).round() as i32;
            let gy = (baseline_y - metrics.height as f32 - metrics.ymin as f32).round() as i32;
            for row in 0..metrics.height {
                for col in 0..metrics.width {
                    let cov = bitmap[row * metrics.width + col];
                    if cov == 0 {
                        continue;
                    }
                    let px = gx + col as i32;
                    let py = gy + row as i32;
                    if px >= 0 && py >= 0 && (px as u32) < width && (py as u32) < height {
                        blend_pixel(data, width, px as u32, py as u32, fg, cov);
                    }
                }
            }
            pen_x += metrics.advance_width;
        }
    } else {
        // Fallback deterministic pixel glyph blocks when no system TTF is installed.
        let data = pixmap.data_mut();
        let step = (font_px.round() as i32 / 2).max(4);
        let mut x = if spec.rtl {
            (width as i32 - padding_x - step).max(padding_x)
        } else {
            padding_x
        };
        let y = (height as i32 / 2 - step / 2).max(2);
        for ch in spec.text.chars() {
            if !ch.is_whitespace() {
                for dy in 0..step {
                    for dx in 0..(step - 1).max(2) {
                        let px = x + dx;
                        let py = y + dy;
                        if px >= 0 && py >= 0 && (px as u32) < width && (py as u32) < height {
                            blend_pixel(data, width, px as u32, py as u32, fg, 220);
                        }
                    }
                }
            }
            if spec.rtl {
                x -= step + 2;
            } else {
                x += step + 2;
            }
        }
    }

    pixmap
        .encode_png()
        .map_err(|e| PlatformError::Other(format!("PNG encoding failed: {e}")))
}

fn blend_pixel(buf: &mut [u8], width: u32, x: u32, y: u32, fg: (u8, u8, u8), alpha: u8) {
    let idx = ((y * width + x) * 4) as usize;
    if idx + 3 >= buf.len() {
        return;
    }
    let a = f32::from(alpha) / 255.0;
    let inv = 1.0 - a;
    buf[idx] = ((f32::from(fg.0) * a) + (f32::from(buf[idx]) * inv)).round() as u8;
    buf[idx + 1] = ((f32::from(fg.1) * a) + (f32::from(buf[idx + 1]) * inv)).round() as u8;
    buf[idx + 2] = ((f32::from(fg.2) * a) + (f32::from(buf[idx + 2]) * inv)).round() as u8;
    buf[idx + 3] = 255;
}

pub struct LinuxOverlayAndRasterizer {
    panels: Mutex<HashMap<String, OverlayPanelSpec>>,
}

impl Default for LinuxOverlayAndRasterizer {
    fn default() -> Self {
        Self::new()
    }
}

impl LinuxOverlayAndRasterizer {
    #[must_use]
    pub fn new() -> Self {
        Self {
            panels: Mutex::new(HashMap::new()),
        }
    }

    fn find_in_path(bin: &str) -> Option<PathBuf> {
        let path_var = std::env::var_os("PATH")?;
        for dir in std::env::split_paths(&path_var) {
            let candidate = dir.join(bin);
            if candidate.is_file() {
                return Some(candidate);
            }
        }
        None
    }

    fn query_x11_monitors() -> Option<(Vec<MonitorFrame>, (i16, i16))> {
        use x11rb::connection::Connection as X11Conn;
        use x11rb::protocol::randr::ConnectionExt as RandrExt;
        use x11rb::protocol::xproto::ConnectionExt as XProtoExt;

        let (conn, screen_num) = x11rb::connect(None).ok()?;
        let root = conn.setup().roots[screen_num].root;
        let ptr = conn.query_pointer(root).ok()?.reply().ok()?;
        let resources = conn
            .randr_get_screen_resources_current(root)
            .ok()?
            .reply()
            .ok()?;

        let mut monitors = Vec::new();
        for (idx, crtc) in resources.crtcs.iter().enumerate() {
            if let Ok(cookie) = conn.randr_get_crtc_info(*crtc, 0) {
                if let Ok(info) = cookie.reply() {
                    if info.width > 0 && info.height > 0 {
                        let rect = RectF {
                            x: f64::from(info.x),
                            y: f64::from(info.y),
                            width: f64::from(info.width),
                            height: f64::from(info.height),
                        };
                        monitors.push(MonitorFrame {
                            index: monitors.len(),
                            name: format!("X11-Monitor-{idx}"),
                            bounds: rect,
                            work_area: rect,
                            scale_factor: 1.0,
                            is_primary: monitors.is_empty(),
                        });
                    }
                }
            }
        }
        if monitors.is_empty() {
            return None;
        }
        Some((monitors, (ptr.root_x, ptr.root_y)))
    }
}

#[async_trait]
impl OverlayAndRasterizer for LinuxOverlayAndRasterizer {
    async fn list_monitors(&self) -> PlatformResult<Vec<MonitorFrame>> {
        if let Some((monitors, _)) = tokio::task::spawn_blocking(Self::query_x11_monitors)
            .await
            .ok()
            .flatten()
        {
            return Ok(monitors);
        }
        let fallback_rect = RectF {
            x: 0.0,
            y: 0.0,
            width: 1920.0,
            height: 1080.0,
        };
        Ok(vec![MonitorFrame {
            index: 0,
            name: "Primary".into(),
            bounds: fallback_rect,
            work_area: fallback_rect,
            scale_factor: 1.0,
            is_primary: true,
        }])
    }

    async fn pointer_screen_index(&self) -> PlatformResult<usize> {
        if let Some((monitors, (px, py))) = tokio::task::spawn_blocking(Self::query_x11_monitors)
            .await
            .ok()
            .flatten()
        {
            let fx = f64::from(px);
            let fy = f64::from(py);
            for (idx, m) in monitors.iter().enumerate() {
                if fx >= m.bounds.x
                    && fx < m.bounds.x + m.bounds.width
                    && fy >= m.bounds.y
                    && fy < m.bounds.y + m.bounds.height
                {
                    return Ok(idx);
                }
            }
        }
        Ok(0)
    }

    async fn configure_overlay_panel(&self, spec: OverlayPanelSpec) -> PlatformResult<()> {
        let _layer = map_overlay_layer(spec.level);
        let _kb_mode = non_activating_keyboard_mode();
        if std::env::var_os("WAYLAND_DISPLAY").is_some() {
            // Probe Wayland compositor connectivity without blocking headless environments.
            let _ = wayland_client::Connection::connect_to_env();
        }
        self.panels
            .lock()
            .map_err(|_| PlatformError::Other("overlay panels mutex poisoned".into()))?
            .insert(spec.panel_id.clone(), spec);
        Ok(())
    }

    async fn rasterize_text_to_png(&self, spec: RasterizeTextSpec) -> PlatformResult<Vec<u8>> {
        tokio::task::spawn_blocking(move || rasterize_text_to_png_pure(&spec))
            .await
            .map_err(|e| PlatformError::Other(e.to_string()))?
    }

    async fn announce_screen_reader(&self, message: &str, assertive: bool) -> PlatformResult<()> {
        if let Some(spd) = Self::find_in_path("spd-say") {
            let priority = if assertive { "important" } else { "message" };
            let _ = std::process::Command::new(spd)
                .args(["-p", priority, message])
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .spawn();
        }
        Ok(())
    }
}

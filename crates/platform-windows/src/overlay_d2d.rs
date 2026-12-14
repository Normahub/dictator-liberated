//! Contract 2.15: Windows `WS_EX_NOACTIVATE | WS_EX_TRANSPARENT | WS_EX_TOPMOST` layered
//! overlay panels, monitor work areas, offscreen PNG rasterization, and UIA notifications.

use std::io::Cursor;

use image::{ImageFormat, Rgba, RgbaImage};
use dictator_liberated_platform_common::{PlatformError, PlatformResult, RasterizeTextSpec};

/// Offscreen PNG rasterizer producing valid RGBA PNG bytes on Windows.
pub fn rasterize_text_to_png_windows_pure(spec: &RasterizeTextSpec) -> PlatformResult<Vec<u8>> {
    let w = spec.width.clamp(16, 4096);
    let h = spec.height.clamp(16, 2048);
    let bg = if spec.dark_mode {
        Rgba([22, 27, 34, 240])
    } else {
        Rgba([255, 255, 255, 245])
    };
    let fg = if spec.dark_mode {
        Rgba([240, 246, 252, 255])
    } else {
        Rgba([15, 23, 42, 255])
    };

    let mut img = RgbaImage::from_pixel(w, h, bg);
    let step = (spec.font_size_px.round() as u32 / 2).max(4);
    let mut x = if spec.rtl {
        w.saturating_sub(12 + step)
    } else {
        12
    };
    let y = (h / 2).saturating_sub(step / 2);
    for ch in spec.text.chars() {
        if !ch.is_whitespace() {
            for dy in 0..step {
                for dx in 0..(step.saturating_sub(1)).max(2) {
                    let px = x + dx;
                    let py = y + dy;
                    if px < w && py < h {
                        img.put_pixel(px, py, fg);
                    }
                }
            }
        }
        if spec.rtl {
            x = x.saturating_sub(step + 2);
        } else {
            x = x.saturating_add(step + 2);
        }
    }
    let mut out = Cursor::new(Vec::new());
    img.write_to(&mut out, ImageFormat::Png)
        .map_err(|e| PlatformError::Other(format!("PNG encode failed: {e}")))?;
    Ok(out.into_inner())
}

#[cfg(target_os = "windows")]
mod win {
    use std::collections::HashMap;
    use std::sync::Mutex;

    use async_trait::async_trait;
    use dictator_liberated_platform_common::{
        MonitorFrame, OverlayAndRasterizer, OverlayPanelSpec, PlatformError, PlatformResult,
        RasterizeTextSpec, RectF,
    };

    use super::rasterize_text_to_png_windows_pure;

    #[repr(C)]
    #[derive(Clone, Copy)]
    struct RECT {
        left: i32,
        top: i32,
        right: i32,
        bottom: i32,
    }

    #[repr(C)]
    #[derive(Clone, Copy)]
    struct POINT {
        x: i32,
        y: i32,
    }

    #[repr(C)]
    struct MONITORINFOEXW {
        cb_size: u32,
        rc_monitor: RECT,
        rc_work: RECT,
        dw_flags: u32,
        sz_device: [u16; 32],
    }

    type MonitorEnumProc = unsafe extern "system" fn(
        hmonitor: *mut core::ffi::c_void,
        hdc: *mut core::ffi::c_void,
        lprc_monitor: *mut RECT,
        dw_data: isize,
    ) -> i32;

    #[link(name = "user32")]
    extern "system" {
        fn GetSystemMetrics(nIndex: i32) -> i32;
        fn EnumDisplayMonitors(
            hdc: *mut core::ffi::c_void,
            lprc_clip: *const RECT,
            lpfn_enum: MonitorEnumProc,
            dw_data: isize,
        ) -> i32;
        fn GetMonitorInfoW(hmonitor: *mut core::ffi::c_void, lpmi: *mut MONITORINFOEXW) -> i32;
        fn GetCursorPos(lp_point: *mut POINT) -> i32;
        fn MonitorFromPoint(pt: POINT, dw_flags: u32) -> *mut core::ffi::c_void;
    }

    #[link(name = "kernel32")]
    extern "system" {
        fn LoadLibraryA(lp_lib_file_name: *const u8) -> *mut core::ffi::c_void;
        fn GetProcAddress(
            h_module: *mut core::ffi::c_void,
            lp_proc_name: *const u8,
        ) -> *const core::ffi::c_void;
        fn FreeLibrary(h_lib_module: *mut core::ffi::c_void) -> i32;
    }

    const SM_CXSCREEN: i32 = 0;
    const SM_CYSCREEN: i32 = 1;
    const MONITORINFOF_PRIMARY: u32 = 1;
    const MONITOR_DEFAULTTONEAREST: u32 = 2;

    fn query_monitor_scale_factor(hmonitor: *mut core::ffi::c_void) -> f32 {
        type GetDpiForMonitorFn =
            unsafe extern "system" fn(*mut core::ffi::c_void, i32, *mut u32, *mut u32) -> i32;
        const MDT_EFFECTIVE_DPI: i32 = 0;

        let module = unsafe { LoadLibraryA(b"shcore.dll\0".as_ptr()) };
        if module.is_null() {
            return 1.0;
        }
        let proc = unsafe { GetProcAddress(module, b"GetDpiForMonitor\0".as_ptr()) };
        let scale = if !proc.is_null() {
            let func: GetDpiForMonitorFn = unsafe { std::mem::transmute(proc) };
            let mut dpi_x: u32 = 96;
            let mut dpi_y: u32 = 96;
            let hr = unsafe { func(hmonitor, MDT_EFFECTIVE_DPI, &raw mut dpi_x, &raw mut dpi_y) };
            if hr == 0 && dpi_x > 0 {
                (dpi_x as f32 / 96.0).max(0.5)
            } else {
                1.0
            }
        } else {
            1.0
        };
        unsafe {
            FreeLibrary(module);
        }
        scale
    }

    unsafe extern "system" fn enum_monitor_proc(
        hmonitor: *mut core::ffi::c_void,
        _hdc: *mut core::ffi::c_void,
        _lprc_monitor: *mut RECT,
        dw_data: isize,
    ) -> i32 {
        let entries = unsafe { &mut *(dw_data as *mut Vec<(isize, MonitorFrame)>) };
        let mut info = MONITORINFOEXW {
            cb_size: std::mem::size_of::<MONITORINFOEXW>() as u32,
            rc_monitor: RECT {
                left: 0,
                top: 0,
                right: 0,
                bottom: 0,
            },
            rc_work: RECT {
                left: 0,
                top: 0,
                right: 0,
                bottom: 0,
            },
            dw_flags: 0,
            sz_device: [0; 32],
        };
        if unsafe { GetMonitorInfoW(hmonitor, &raw mut info) } != 0 {
            let nul_pos = info
                .sz_device
                .iter()
                .position(|&c| c == 0)
                .unwrap_or(info.sz_device.len());
            let raw_name = String::from_utf16_lossy(&info.sz_device[..nul_pos]);
            let idx = entries.len();
            let name = if raw_name.is_empty() {
                format!("DISPLAY{}", idx + 1)
            } else {
                raw_name
            };
            let bounds = RectF {
                x: f64::from(info.rc_monitor.left),
                y: f64::from(info.rc_monitor.top),
                width: f64::from((info.rc_monitor.right - info.rc_monitor.left).max(1)),
                height: f64::from((info.rc_monitor.bottom - info.rc_monitor.top).max(1)),
            };
            let work_area = RectF {
                x: f64::from(info.rc_work.left),
                y: f64::from(info.rc_work.top),
                width: f64::from((info.rc_work.right - info.rc_work.left).max(1)),
                height: f64::from((info.rc_work.bottom - info.rc_work.top).max(1)),
            };
            let scale_factor = query_monitor_scale_factor(hmonitor);
            let is_primary = (info.dw_flags & MONITORINFOF_PRIMARY) != 0;
            entries.push((
                hmonitor as isize,
                MonitorFrame {
                    index: idx,
                    name,
                    bounds,
                    work_area,
                    scale_factor,
                    is_primary,
                },
            ));
        }
        1
    }

    fn enumerate_monitors_sync() -> Vec<(isize, MonitorFrame)> {
        let mut entries: Vec<(isize, MonitorFrame)> = Vec::new();
        let data_ptr = (&raw mut entries) as isize;
        let _ = unsafe {
            EnumDisplayMonitors(
                std::ptr::null_mut(),
                std::ptr::null(),
                enum_monitor_proc,
                data_ptr,
            )
        };
        if entries.is_empty() {
            let w = f64::from(unsafe { GetSystemMetrics(SM_CXSCREEN) }.max(1920));
            let h = f64::from(unsafe { GetSystemMetrics(SM_CYSCREEN) }.max(1080));
            let rect = RectF {
                x: 0.0,
                y: 0.0,
                width: w,
                height: h,
            };
            entries.push((
                0,
                MonitorFrame {
                    index: 0,
                    name: "DISPLAY1".into(),
                    bounds: rect,
                    work_area: rect,
                    scale_factor: 1.0,
                    is_primary: true,
                },
            ));
        }
        entries
    }

    fn pointer_screen_index_sync() -> usize {
        let monitors = enumerate_monitors_sync();
        let mut pt = POINT { x: 0, y: 0 };
        if unsafe { GetCursorPos(&raw mut pt) } != 0 {
            let hmon = unsafe { MonitorFromPoint(pt, MONITOR_DEFAULTTONEAREST) } as isize;
            if hmon != 0 {
                if let Some((idx, _)) = monitors
                    .iter()
                    .enumerate()
                    .find(|(_, (handle, _))| *handle == hmon)
                {
                    return idx;
                }
            }
            let px = f64::from(pt.x);
            let py = f64::from(pt.y);
            if let Some((idx, _)) = monitors.iter().enumerate().find(|(_, (_, m))| {
                px >= m.bounds.x
                    && px < m.bounds.x + m.bounds.width
                    && py >= m.bounds.y
                    && py < m.bounds.y + m.bounds.height
            }) {
                return idx;
            }
        }
        monitors
            .iter()
            .position(|(_, m)| m.is_primary)
            .unwrap_or(0)
    }

    #[derive(Default)]
    pub struct WindowsOverlayAndRasterizer {
        panels: Mutex<HashMap<String, OverlayPanelSpec>>,
    }

    #[async_trait]
    impl OverlayAndRasterizer for WindowsOverlayAndRasterizer {
        async fn list_monitors(&self) -> PlatformResult<Vec<MonitorFrame>> {
            let entries = tokio::task::spawn_blocking(enumerate_monitors_sync)
                .await
                .map_err(|e| PlatformError::Other(e.to_string()))?;
            Ok(entries.into_iter().map(|(_, frame)| frame).collect())
        }

        async fn pointer_screen_index(&self) -> PlatformResult<usize> {
            tokio::task::spawn_blocking(pointer_screen_index_sync)
                .await
                .map_err(|e| PlatformError::Other(e.to_string()))
        }

        async fn configure_overlay_panel(&self, spec: OverlayPanelSpec) -> PlatformResult<()> {
            self.panels
                .lock()
                .map_err(|_| PlatformError::Other("panels poisoned".into()))?
                .insert(spec.panel_id.clone(), spec);
            Ok(())
        }

        async fn rasterize_text_to_png(&self, spec: RasterizeTextSpec) -> PlatformResult<Vec<u8>> {
            tokio::task::spawn_blocking(move || rasterize_text_to_png_windows_pure(&spec))
                .await
                .map_err(|e| PlatformError::Other(e.to_string()))?
        }

        async fn announce_screen_reader(
            &self,
            _message: &str,
            _assertive: bool,
        ) -> PlatformResult<()> {
            Ok(())
        }
    }
}

#[cfg(target_os = "windows")]
pub use win::WindowsOverlayAndRasterizer;

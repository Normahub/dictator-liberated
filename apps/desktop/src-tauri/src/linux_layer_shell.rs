use std::ffi::{c_char, c_int, c_void, CStr};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::OnceLock;

use glib::translate::ToGlibPtr;
use gtk::prelude::WidgetExt;
use libloading::{Library, Symbol};
use dictator_liberated_core::dictation::config::HudSnapPosition;

pub const LAYER_SHELL_NAMESPACE: &CStr = c"dictator-liberated-overlay";
pub const LAYER_SHELL_HUD_MARGIN_PX: i32 = 28;
pub const LAYER_SHELL_GUIDE_MARGIN_PX: i32 = 16;

#[repr(i32)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[allow(dead_code)]
pub enum LayerShellLayer {
    Background = 0,
    Bottom = 1,
    Top = 2,
    Overlay = 3,
}

#[repr(i32)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LayerShellEdge {
    Left = 0,
    Right = 1,
    Top = 2,
    Bottom = 3,
}

#[repr(i32)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[allow(dead_code)]
pub enum LayerShellKeyboardMode {
    None = 0,
    Exclusive = 1,
    OnDemand = 2,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LayerShellAnchors {
    pub top: bool,
    pub bottom: bool,
    pub left: bool,
    pub right: bool,
    pub margin_top: i32,
    pub margin_bottom: i32,
    pub margin_left: i32,
    pub margin_right: i32,
}

#[must_use]
pub const fn layer_shell_anchors_for_snap(snap: HudSnapPosition) -> LayerShellAnchors {
    let m = LAYER_SHELL_HUD_MARGIN_PX;
    match snap {
        HudSnapPosition::TopLeft => LayerShellAnchors {
            top: true,
            bottom: false,
            left: true,
            right: false,
            margin_top: m,
            margin_bottom: 0,
            margin_left: m,
            margin_right: 0,
        },
        HudSnapPosition::TopCenter => LayerShellAnchors {
            top: true,
            bottom: false,
            left: false,
            right: false,
            margin_top: m,
            margin_bottom: 0,
            margin_left: 0,
            margin_right: 0,
        },
        HudSnapPosition::TopRight => LayerShellAnchors {
            top: true,
            bottom: false,
            left: false,
            right: true,
            margin_top: m,
            margin_bottom: 0,
            margin_left: 0,
            margin_right: m,
        },
        HudSnapPosition::CenterLeft => LayerShellAnchors {
            top: false,
            bottom: false,
            left: true,
            right: false,
            margin_top: 0,
            margin_bottom: 0,
            margin_left: m,
            margin_right: 0,
        },
        HudSnapPosition::Center => LayerShellAnchors {
            top: false,
            bottom: false,
            left: false,
            right: false,
            margin_top: 0,
            margin_bottom: 0,
            margin_left: 0,
            margin_right: 0,
        },
        HudSnapPosition::CenterRight => LayerShellAnchors {
            top: false,
            bottom: false,
            left: false,
            right: true,
            margin_top: 0,
            margin_bottom: 0,
            margin_left: 0,
            margin_right: m,
        },
        HudSnapPosition::BottomLeft => LayerShellAnchors {
            top: false,
            bottom: true,
            left: true,
            right: false,
            margin_top: 0,
            margin_bottom: m,
            margin_left: m,
            margin_right: 0,
        },
        HudSnapPosition::BottomCenter => LayerShellAnchors {
            top: false,
            bottom: true,
            left: false,
            right: false,
            margin_top: 0,
            margin_bottom: m,
            margin_left: 0,
            margin_right: 0,
        },
        HudSnapPosition::BottomRight => LayerShellAnchors {
            top: false,
            bottom: true,
            left: false,
            right: true,
            margin_top: 0,
            margin_bottom: m,
            margin_left: 0,
            margin_right: m,
        },
    }
}

struct GtkLayerShellApi {
    _lib: Library,
    is_supported: unsafe extern "C" fn() -> c_int,
    init_for_window: unsafe extern "C" fn(*mut c_void),
    is_layer_window: unsafe extern "C" fn(*mut c_void) -> c_int,
    set_layer: unsafe extern "C" fn(*mut c_void, c_int),
    set_anchor: unsafe extern "C" fn(*mut c_void, c_int, c_int),
    set_margin: unsafe extern "C" fn(*mut c_void, c_int, c_int),
    set_exclusive_zone: unsafe extern "C" fn(*mut c_void, c_int),
    set_keyboard_mode: unsafe extern "C" fn(*mut c_void, c_int),
    set_namespace: unsafe extern "C" fn(*mut c_void, *const c_char),
    set_monitor: unsafe extern "C" fn(*mut c_void, *mut c_void),
}

// SAFETY: Resolved function pointers inside a leaked/static `OnceLock` shared library
// are process-wide C symbols in `libgtk-layer-shell.so.0` and only invoked on the GTK main thread.
unsafe impl Send for GtkLayerShellApi {}
unsafe impl Sync for GtkLayerShellApi {}

fn load_layer_shell_api() -> Option<&'static GtkLayerShellApi> {
    static API: OnceLock<Option<GtkLayerShellApi>> = OnceLock::new();
    API.get_or_init(|| {
        // SAFETY: Loading standard system shared library `libgtk-layer-shell.so.0` if present.
        let lib = unsafe { Library::new("libgtk-layer-shell.so.0") }.ok()?;
        unsafe {
            let is_supported: Symbol<'_, unsafe extern "C" fn() -> c_int> =
                lib.get(b"gtk_layer_is_supported\0").ok()?;
            let init_for_window: Symbol<'_, unsafe extern "C" fn(*mut c_void)> =
                lib.get(b"gtk_layer_init_for_window\0").ok()?;
            let is_layer_window: Symbol<'_, unsafe extern "C" fn(*mut c_void) -> c_int> =
                lib.get(b"gtk_layer_is_layer_window\0").ok()?;
            let set_layer: Symbol<'_, unsafe extern "C" fn(*mut c_void, c_int)> =
                lib.get(b"gtk_layer_set_layer\0").ok()?;
            let set_anchor: Symbol<'_, unsafe extern "C" fn(*mut c_void, c_int, c_int)> =
                lib.get(b"gtk_layer_set_anchor\0").ok()?;
            let set_margin: Symbol<'_, unsafe extern "C" fn(*mut c_void, c_int, c_int)> =
                lib.get(b"gtk_layer_set_margin\0").ok()?;
            let set_exclusive_zone: Symbol<'_, unsafe extern "C" fn(*mut c_void, c_int)> =
                lib.get(b"gtk_layer_set_exclusive_zone\0").ok()?;
            let set_keyboard_mode: Symbol<'_, unsafe extern "C" fn(*mut c_void, c_int)> =
                lib.get(b"gtk_layer_set_keyboard_mode\0").ok()?;
            let set_namespace: Symbol<'_, unsafe extern "C" fn(*mut c_void, *const c_char)> =
                lib.get(b"gtk_layer_set_namespace\0").ok()?;
            let set_monitor: Symbol<'_, unsafe extern "C" fn(*mut c_void, *mut c_void)> =
                lib.get(b"gtk_layer_set_monitor\0").ok()?;

            Some(GtkLayerShellApi {
                is_supported: *is_supported,
                init_for_window: *init_for_window,
                is_layer_window: *is_layer_window,
                set_layer: *set_layer,
                set_anchor: *set_anchor,
                set_margin: *set_margin,
                set_exclusive_zone: *set_exclusive_zone,
                set_keyboard_mode: *set_keyboard_mode,
                set_namespace: *set_namespace,
                set_monitor: *set_monitor,
                _lib: lib,
            })
        }
    })
    .as_ref()
}

#[must_use]
pub fn is_wayland_gtk_session() -> bool {
    let gdk_backend = std::env::var("GDK_BACKEND").ok();
    if gdk_backend
        .as_deref()
        .is_some_and(|v| v.trim().eq_ignore_ascii_case("x11"))
    {
        return false;
    }
    let has_wayland_display = std::env::var_os("WAYLAND_DISPLAY").is_some_and(|v| !v.is_empty());
    let is_wayland_type = std::env::var("XDG_SESSION_TYPE")
        .ok()
        .is_some_and(|v| v.trim().eq_ignore_ascii_case("wayland"));
    has_wayland_display || is_wayland_type
}

/// Returns `true` when running on a Wayland session with `libgtk-layer-shell.so.0`
/// available and `gtk_layer_is_supported()` returning non-zero.
/// Gracefully returns `false` on X11, GNOME Mutter, or systems without `libgtk-layer-shell`.
pub fn is_layer_shell_supported() -> bool {
    if !is_wayland_gtk_session() {
        return false;
    }
    let Some(api) = load_layer_shell_api() else {
        static LOGGED_MISSING: AtomicBool = AtomicBool::new(false);
        if !LOGGED_MISSING.swap(true, Ordering::Relaxed) {
            tracing::info!(
                "libgtk-layer-shell.so.0 unavailable; falling back to standard desktop overlay positioning"
            );
        }
        return false;
    };
    // SAFETY: `gtk_layer_is_supported` takes no pointers and queries active GDK display.
    let supported = unsafe { (api.is_supported)() } != 0;
    if !supported {
        static LOGGED_UNSUPPORTED: AtomicBool = AtomicBool::new(false);
        if !LOGGED_UNSUPPORTED.swap(true, Ordering::Relaxed) {
            tracing::info!(
                "wlr-layer-shell protocol unsupported by active Wayland compositor; using xdg_toplevel fallback"
            );
        }
    }
    supported
}

pub fn init_layer_shell_for_window(
    gtk_win: &gtk::Window,
    layer: LayerShellLayer,
    keyboard_mode: LayerShellKeyboardMode,
    namespace: &CStr,
) -> bool {
    if !is_layer_shell_supported() {
        return false;
    }
    let Some(api) = load_layer_shell_api() else {
        return false;
    };
    let ptr: *mut c_void =
        ToGlibPtr::<*mut gtk::ffi::GtkWindow>::to_glib_none(gtk_win).0 as *mut c_void;
    if ptr.is_null() {
        return false;
    }
    // SAFETY: `ptr` is a valid `GtkWindow*` on the GTK main thread.
    unsafe {
        if (api.is_layer_window)(ptr) == 0 {
            if gtk_win.is_realized() {
                gtk_win.unrealize();
            }
            (api.init_for_window)(ptr);
        }
        (api.set_namespace)(ptr, namespace.as_ptr());
        (api.set_exclusive_zone)(ptr, -1);
        (api.set_layer)(ptr, layer as c_int);
        (api.set_keyboard_mode)(ptr, keyboard_mode as c_int);
    }
    true
}

pub fn set_layer_shell_layer(gtk_win: &gtk::Window, layer: LayerShellLayer) -> bool {
    let Some(api) = load_layer_shell_api() else {
        return false;
    };
    let ptr: *mut c_void =
        ToGlibPtr::<*mut gtk::ffi::GtkWindow>::to_glib_none(gtk_win).0 as *mut c_void;
    if ptr.is_null() {
        return false;
    }
    // SAFETY: `ptr` is a valid `GtkWindow*` on the GTK main thread.
    unsafe {
        if (api.is_layer_window)(ptr) == 0 {
            return false;
        }
        (api.set_layer)(ptr, layer as c_int);
    }
    true
}

pub fn apply_layer_shell_anchors(gtk_win: &gtk::Window, anchors: &LayerShellAnchors) -> bool {
    let Some(api) = load_layer_shell_api() else {
        return false;
    };
    let ptr: *mut c_void =
        ToGlibPtr::<*mut gtk::ffi::GtkWindow>::to_glib_none(gtk_win).0 as *mut c_void;
    if ptr.is_null() {
        return false;
    }
    // SAFETY: `ptr` is a valid `GtkWindow*` on the GTK main thread.
    unsafe {
        if (api.is_layer_window)(ptr) == 0 {
            return false;
        }
        (api.set_anchor)(ptr, LayerShellEdge::Top as c_int, c_int::from(anchors.top));
        (api.set_anchor)(
            ptr,
            LayerShellEdge::Bottom as c_int,
            c_int::from(anchors.bottom),
        );
        (api.set_anchor)(ptr, LayerShellEdge::Left as c_int, c_int::from(anchors.left));
        (api.set_anchor)(
            ptr,
            LayerShellEdge::Right as c_int,
            c_int::from(anchors.right),
        );
        (api.set_margin)(ptr, LayerShellEdge::Top as c_int, anchors.margin_top);
        (api.set_margin)(ptr, LayerShellEdge::Bottom as c_int, anchors.margin_bottom);
        (api.set_margin)(ptr, LayerShellEdge::Left as c_int, anchors.margin_left);
        (api.set_margin)(ptr, LayerShellEdge::Right as c_int, anchors.margin_right);
    }
    true
}

pub fn set_layer_shell_monitor(gtk_win: &gtk::Window, gdk_monitor: &gdk::Monitor) -> bool {
    let Some(api) = load_layer_shell_api() else {
        return false;
    };
    let ptr: *mut c_void =
        ToGlibPtr::<*mut gtk::ffi::GtkWindow>::to_glib_none(gtk_win).0 as *mut c_void;
    let mon_ptr: *mut c_void =
        ToGlibPtr::<*mut gdk::ffi::GdkMonitor>::to_glib_none(gdk_monitor).0 as *mut c_void;
    if ptr.is_null() || mon_ptr.is_null() {
        return false;
    }
    // SAFETY: `ptr` is a valid `GtkWindow*` and `mon_ptr` is a valid `GdkMonitor*` on GTK main thread.
    unsafe {
        if (api.is_layer_window)(ptr) == 0 {
            return false;
        }
        (api.set_monitor)(ptr, mon_ptr);
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn layer_shell_anchors_cover_all_nine_snap_presets() {
        let m = LAYER_SHELL_HUD_MARGIN_PX;

        assert_eq!(
            layer_shell_anchors_for_snap(HudSnapPosition::TopLeft),
            LayerShellAnchors {
                top: true,
                bottom: false,
                left: true,
                right: false,
                margin_top: m,
                margin_bottom: 0,
                margin_left: m,
                margin_right: 0,
            }
        );
        assert_eq!(
            layer_shell_anchors_for_snap(HudSnapPosition::TopCenter),
            LayerShellAnchors {
                top: true,
                bottom: false,
                left: false,
                right: false,
                margin_top: m,
                margin_bottom: 0,
                margin_left: 0,
                margin_right: 0,
            }
        );
        assert_eq!(
            layer_shell_anchors_for_snap(HudSnapPosition::TopRight),
            LayerShellAnchors {
                top: true,
                bottom: false,
                left: false,
                right: true,
                margin_top: m,
                margin_bottom: 0,
                margin_left: 0,
                margin_right: m,
            }
        );
        assert_eq!(
            layer_shell_anchors_for_snap(HudSnapPosition::CenterLeft),
            LayerShellAnchors {
                top: false,
                bottom: false,
                left: true,
                right: false,
                margin_top: 0,
                margin_bottom: 0,
                margin_left: m,
                margin_right: 0,
            }
        );
        assert_eq!(
            layer_shell_anchors_for_snap(HudSnapPosition::Center),
            LayerShellAnchors {
                top: false,
                bottom: false,
                left: false,
                right: false,
                margin_top: 0,
                margin_bottom: 0,
                margin_left: 0,
                margin_right: 0,
            }
        );
        assert_eq!(
            layer_shell_anchors_for_snap(HudSnapPosition::CenterRight),
            LayerShellAnchors {
                top: false,
                bottom: false,
                left: false,
                right: true,
                margin_top: 0,
                margin_bottom: 0,
                margin_left: 0,
                margin_right: m,
            }
        );
        assert_eq!(
            layer_shell_anchors_for_snap(HudSnapPosition::BottomLeft),
            LayerShellAnchors {
                top: false,
                bottom: true,
                left: true,
                right: false,
                margin_top: 0,
                margin_bottom: m,
                margin_left: m,
                margin_right: 0,
            }
        );
        assert_eq!(
            layer_shell_anchors_for_snap(HudSnapPosition::BottomCenter),
            LayerShellAnchors {
                top: false,
                bottom: true,
                left: false,
                right: false,
                margin_top: 0,
                margin_bottom: m,
                margin_left: 0,
                margin_right: 0,
            }
        );
        assert_eq!(
            layer_shell_anchors_for_snap(HudSnapPosition::BottomRight),
            LayerShellAnchors {
                top: false,
                bottom: true,
                left: false,
                right: true,
                margin_top: 0,
                margin_bottom: m,
                margin_left: 0,
                margin_right: m,
            }
        );
    }
}

use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Duration;
#[cfg(target_os = "linux")]
use std::time::Instant;

use dictator_liberated_core::dictation::config::{HudPlacement, HudPosition, HudSnapPosition};
use dictator_liberated_core::vm::VmPhase;
use dictator_liberated_platform_common::{OverlayPanelSpec, OverlayWindowLevel, PlatformServices, RectF};
use serde::{Deserialize, Serialize};
use tauri::{
    AppHandle, Emitter, LogicalPosition, LogicalSize, Manager, PhysicalPosition, WebviewUrl,
    WebviewWindow, WebviewWindowBuilder,
};

use crate::commands::{DesktopSettingsSnapshot, OverlayTransparencyMode};

static HUD_VISIBILITY_GEN: AtomicU64 = AtomicU64::new(0);
static TRAY_POPOVER_GEN: AtomicU64 = AtomicU64::new(0);
static PERMISSION_GUIDE_GEN: AtomicU64 = AtomicU64::new(0);
static MAIN_WINDOW_CLAMPED_ONCE: AtomicBool = AtomicBool::new(false);
static LAST_HUD_SNAP: Mutex<HudSnapPosition> = Mutex::new(HudSnapPosition::BottomCenter);
static LIVE_DESKTOP_SETTINGS: OnceLock<Mutex<DesktopSettingsSnapshot>> = OnceLock::new();

#[cfg(target_os = "linux")]
static CACHED_HYPR_MONITOR_RECT: OnceLock<Mutex<Option<(Instant, WindowRect)>>> = OnceLock::new();
#[cfg(target_os = "linux")]
static CACHED_COMPOSITOR_MAIN_VISIBLE: OnceLock<Mutex<(Instant, bool)>> = OnceLock::new();
#[cfg(target_os = "linux")]
static LAST_COMPOSITOR_REFRESH_SPAWN: OnceLock<Mutex<Instant>> = OnceLock::new();

const EMBEDDED_APP_ICON_RGBA_128: &[u8] = include_bytes!("../icons/icon-128.rgba");
#[cfg_attr(not(test), allow(dead_code))]
const EMBEDDED_APP_ICON_PNG: &[u8] = include_bytes!("../icons/icon.png");
#[cfg(target_os = "linux")]
const EMBEDDED_HICOLOR_32_PNG: &[u8] = include_bytes!("../icons/32x32.png");
#[cfg(target_os = "linux")]
const EMBEDDED_HICOLOR_128_PNG: &[u8] = include_bytes!("../icons/128x128.png");
#[cfg(target_os = "linux")]
const EMBEDDED_HICOLOR_256_PNG: &[u8] = include_bytes!("../icons/128x128@2x.png");

pub const MAX_NAVIGATION_HISTORY: usize = 20;
pub const ADAPTIVE_FAST_POLL_MS: u64 = 1_500;
pub const ADAPTIVE_SLOW_POLL_MS: u64 = 10_000;
#[allow(dead_code)]
pub const SETUP_TICKER_INTERVAL_MS: u64 = 1_000;
#[allow(dead_code)]
pub const COMPUTER_STATS_POLL_MS: u64 = 5_000;
#[allow(dead_code)]
pub const ACTIVITY_TAIL_POLL_MS: u64 = 1_500;
pub const BOT_SCAN_VISIBLE_MS: u64 = 5_000;
pub const BOT_SCAN_HIDDEN_MS: u64 = 30_000;
#[allow(dead_code)]
pub const PERMISSION_GUIDE_TIMEOUT_SECS: u64 = 12;
const CONFIRM_OVERLAY_WIDTH: f64 = 456.0;
const CONFIRM_OVERLAY_HEIGHT: f64 = 380.0;
const REPLY_TOAST_WIDTH: f64 = 408.0;
const REPLY_TOAST_HEIGHT: f64 = 152.0;
const PERMISSION_GUIDE_WIDTH: f64 = 360.0;
const PERMISSION_GUIDE_HEIGHT: f64 = 340.0;

#[must_use]
pub fn current_desktop_settings() -> DesktopSettingsSnapshot {
    LIVE_DESKTOP_SETTINGS
        .get_or_init(|| Mutex::new(DesktopSettingsSnapshot::default()))
        .lock()
        .map(|g| g.clone())
        .unwrap_or_default()
}

pub fn sync_live_desktop_settings(settings: &DesktopSettingsSnapshot) {
    if let Ok(mut guard) = LIVE_DESKTOP_SETTINGS
        .get_or_init(|| Mutex::new(DesktopSettingsSnapshot::default()))
        .lock()
    {
        *guard = settings.clone();
    }
}

#[cfg(target_os = "linux")]
fn run_on_gtk_main<F: FnOnce() + Send + 'static>(app: &AppHandle, f: F) {
    if glib::MainContext::default().is_owner() {
        f();
    } else {
        let _ = app.run_on_main_thread(f);
    }
}

pub fn apply_live_desktop_settings_to_overlays(
    app: &AppHandle,
    settings: &DesktopSettingsSnapshot,
) {
    sync_live_desktop_settings(settings);
    if !settings.hud_overlay_enabled {
        hide_dictation_hud(app);
    }
    if !settings.confirm_overlay_enabled {
        hide_confirm_overlay(app);
    }
    if !settings.reply_toast_enabled {
        hide_reply_toast(app);
    }
    if !settings.tray_popover_enabled {
        hide_tray_popover(app);
    }
    for kind in [
        WindowKind::TrayPopover,
        WindowKind::DictationHud,
        WindowKind::PermissionGuide,
        WindowKind::ConfirmOverlay,
        WindowKind::ReplyToast,
    ] {
        if let Some(win) = app.get_webview_window(kind.label()) {
            let _ = win.set_always_on_top(settings.overlays_always_on_top);
            #[cfg(target_os = "linux")]
            {
                let win_clone = win.clone();
                let transparency = settings.overlay_transparency;
                let always_on_top = settings.overlays_always_on_top;
                let _ = app.run_on_main_thread(move || {
                    configure_linux_overlay_gtk_window(&win_clone, kind, transparency);
                    apply_linux_layer_shell_level(&win_clone, kind, always_on_top);
                });
            }
        }
    }
}

static REPLY_TOAST_GEN: AtomicU64 = AtomicU64::new(0);
static ACTIVE_REPLY_TOAST: Mutex<Option<ReplyToastPayload>> = Mutex::new(None);

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ReplyToastPayload {
    pub conversation_id: String,
    pub title: String,
    pub preview: String,
    pub model: Option<String>,
    pub timestamp_ms: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WindowKind {
    Main,
    TrayPopover,
    DictationHud,
    PermissionGuide,
    ConfirmOverlay,
    ReplyToast,
    VmDetached,
}

impl WindowKind {
    #[allow(dead_code)]
    pub const ALL: [Self; 7] = [
        Self::Main,
        Self::TrayPopover,
        Self::DictationHud,
        Self::PermissionGuide,
        Self::ConfirmOverlay,
        Self::ReplyToast,
        Self::VmDetached,
    ];

    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::Main => "main",
            Self::TrayPopover => "tray_popover",
            Self::DictationHud => "dictation_hud",
            Self::PermissionGuide => "permission_guide",
            Self::ConfirmOverlay => "confirm_overlay",
            Self::ReplyToast => "reply_toast",
            Self::VmDetached => "vm_detached",
        }
    }

    #[allow(dead_code)]
    #[must_use]
    pub const fn is_non_activating(self) -> bool {
        matches!(
            self,
            Self::TrayPopover
                | Self::DictationHud
                | Self::PermissionGuide
                | Self::ConfirmOverlay
                | Self::ReplyToast
        )
    }

    #[allow(dead_code)]
    #[must_use]
    pub const fn is_always_on_top(self) -> bool {
        matches!(
            self,
            Self::TrayPopover
                | Self::DictationHud
                | Self::PermissionGuide
                | Self::ConfirmOverlay
                | Self::ReplyToast
        )
    }

    #[allow(dead_code)]
    #[must_use]
    pub const fn is_click_through_default(self) -> bool {
        matches!(self, Self::DictationHud)
    }

    #[allow(dead_code)]
    #[must_use]
    pub const fn overlay_level(self) -> OverlayWindowLevel {
        match self {
            Self::DictationHud | Self::ConfirmOverlay | Self::ReplyToast => {
                OverlayWindowLevel::AboveMenuBar
            }
            Self::TrayPopover | Self::PermissionGuide => OverlayWindowLevel::StatusBar,
            Self::Main | Self::VmDetached => OverlayWindowLevel::Floating,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct WindowRect {
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub height: f64,
}

impl WindowRect {
    #[allow(dead_code)]
    #[must_use]
    pub fn to_rect_f(self) -> RectF {
        RectF {
            x: self.x,
            y: self.y,
            width: self.width,
            height: self.height,
        }
    }
}

/// Clamps the tray popover inside the monitor's visible work area, anchored below the tray icon.
#[must_use]
pub fn compute_tray_popover_frame(
    anchor_x: f64,
    anchor_y: f64,
    popover_width: f64,
    popover_height: f64,
    work_area: WindowRect,
) -> WindowRect {
    let margin = 8.0;
    let desired_x = anchor_x - (popover_width / 2.0);
    let max_x = (work_area.x + work_area.width - popover_width - margin).max(work_area.x + margin);
    let x = desired_x.clamp(work_area.x + margin, max_x);

    let below_y = anchor_y + 8.0;
    let max_y =
        (work_area.y + work_area.height - popover_height - margin).max(work_area.y + margin);
    let y = if below_y + popover_height + margin <= work_area.y + work_area.height {
        below_y.max(work_area.y + margin)
    } else {
        (anchor_y - popover_height - 8.0).clamp(work_area.y + margin, max_y)
    };

    WindowRect {
        x,
        y,
        width: popover_width,
        height: popover_height,
    }
}

/// Computes the Floating Dictation HUD position for Top/Bottom + BelowTopBar/InsideTopBar.
#[allow(dead_code)]
#[must_use]
pub fn compute_hud_frame(
    position: HudPosition,
    placement: HudPlacement,
    hud_width: f64,
    hud_height: f64,
    monitor_bounds: WindowRect,
    work_area: WindowRect,
) -> WindowRect {
    let x = monitor_bounds.x + ((monitor_bounds.width - hud_width) / 2.0).max(0.0);
    let y = match position {
        HudPosition::Top => match placement {
            HudPlacement::InsideTopBar => monitor_bounds.y + 4.0,
            HudPlacement::BelowTopBar => work_area.y + 12.0,
        },
        HudPosition::Bottom | HudPosition::Hidden => {
            (work_area.y + work_area.height - hud_height - 16.0).max(work_area.y + 8.0)
        }
    };

    WindowRect {
        x,
        y,
        width: hud_width,
        height: hud_height,
    }
}

/// Computes the Permission Assistant floating overlay frame docked at bottom-right inside OS settings.
#[allow(dead_code)]
#[must_use]
pub fn compute_permission_guide_frame(
    os_settings_bounds: Option<WindowRect>,
    guide_width: f64,
    guide_height: f64,
    work_area: WindowRect,
) -> WindowRect {
    let margin = 16.0;
    let anchor = os_settings_bounds.unwrap_or(work_area);
    let raw_x = anchor.x + anchor.width - guide_width - margin;
    let raw_y = anchor.y + anchor.height - guide_height - margin;

    let max_x = (work_area.x + work_area.width - guide_width - margin).max(work_area.x + margin);
    let max_y = (work_area.y + work_area.height - guide_height - margin).max(work_area.y + margin);

    WindowRect {
        x: raw_x.clamp(work_area.x + margin, max_x),
        y: raw_y.clamp(work_area.y + margin, max_y),
        width: guide_width,
        height: guide_height,
    }
}

/// Detects login-launch flags (`--autostart` / `--login-launch`).
#[must_use]
pub fn is_login_launch_arg(args: &[String]) -> bool {
    args.iter()
        .any(|a| a == "--autostart" || a == "--login-launch")
}

/// Login-Launch Closed-Window Policy (Section 13.1.1):
/// Stay closed in tray if setup is complete AND (`tray_only` OR launched at login).
#[must_use]
pub fn should_open_main_window_on_launch(
    setup_complete: bool,
    tray_only: bool,
    launched_at_login: bool,
) -> bool {
    !(setup_complete && (tray_only || launched_at_login))
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DeepLinkTarget {
    Home,
    Dictation,
    Models,
    Messaging,
    Computer {
        tab: Option<String>,
    },
    Connect,
    Start,
    OpenSection {
        section: String,
        subtab: Option<String>,
    },
    PreviewSection {
        section: String,
        subtab: Option<String>,
    },
    InstallAddon {
        addon_id: String,
    },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DeepLinkRouteAction {
    pub target: DeepLinkTarget,
    pub section: String,
    pub subtab: Option<String>,
    pub side_effect_free: bool,
    pub start_pairing: bool,
    pub start_vm: bool,
    pub install_addon: Option<String>,
}

fn normalize_section_alias(raw: &str) -> (&'static str, Option<String>) {
    match raw.trim().to_ascii_lowercase().as_str() {
        "" | "home" | "overview" => ("home", None),
        "dictation" | "voice" => ("dictation", None),
        "model" | "models" | "providers" => ("models", None),
        "messaging" | "telegram" | "bot" => ("messaging", None),
        "computer" | "vm" => ("computer", None),
        "desktop" | "desktop-view" | "vm_desktop" => ("computer", Some("desktop".to_string())),
        "activity" | "logs" => ("computer", Some("activity".to_string())),
        "plugins" | "integrations" => ("plugins", None),
        "memory" => ("memory", None),
        "host-desktop" | "host_desktop" | "host" => ("host_desktop", None),
        "secrets" | "vault" => ("secrets", None),
        "updates" | "about" => ("updates", None),
        _ => ("home", None),
    }
}

/// Parses `dictator-liberated://` deep-link URIs covering the 5 primary UI routes
/// (`dictator-liberated://home`, `dictator-liberated://dictation`, `dictator-liberated://models`, `dictator-liberated://messaging`, `dictator-liberated://computer`)
/// plus the 5 command targets (`connect`, `start`, `open/<section>`, `preview/<section>`, `install/<addon>`).
pub fn parse_deep_link(raw_uri: &str) -> Result<DeepLinkTarget, String> {
    let trimmed = raw_uri.trim();
    let without_scheme = trimmed
        .strip_prefix("dictator-liberated://")
        .ok_or_else(|| format!("unsupported deep-link URI scheme: '{trimmed}'"))?;

    let path_only = without_scheme
        .split(['?', '#'])
        .next()
        .unwrap_or("")
        .trim_matches('/');

    let segments: Vec<&str> = path_only.split('/').filter(|s| !s.is_empty()).collect();

    let Some(&head) = segments.first() else {
        return Ok(DeepLinkTarget::Home);
    };

    let head_lower = head.to_ascii_lowercase();
    match head_lower.as_str() {
        "home" => Ok(DeepLinkTarget::Home),
        "dictation" => Ok(DeepLinkTarget::Dictation),
        "models" | "model" => Ok(DeepLinkTarget::Models),
        "messaging" | "telegram" => Ok(DeepLinkTarget::Messaging),
        "computer" | "vm" => {
            let tab = segments.get(1).map(|t| t.to_ascii_lowercase());
            Ok(DeepLinkTarget::Computer { tab })
        }
        "connect" => Ok(DeepLinkTarget::Connect),
        "start" => Ok(DeepLinkTarget::Start),
        "open" => {
            let sec_raw = segments.get(1).copied().unwrap_or("home");
            let (section, alias_tab) = normalize_section_alias(sec_raw);
            let subtab = segments
                .get(2)
                .map(|s| s.to_ascii_lowercase())
                .or(alias_tab);
            Ok(DeepLinkTarget::OpenSection {
                section: section.to_string(),
                subtab,
            })
        }
        "preview" => {
            let sec_raw = segments.get(1).copied().unwrap_or("home");
            let (section, alias_tab) = normalize_section_alias(sec_raw);
            let subtab = segments
                .get(2)
                .map(|s| s.to_ascii_lowercase())
                .or(alias_tab);
            Ok(DeepLinkTarget::PreviewSection {
                section: section.to_string(),
                subtab,
            })
        }
        "install" => {
            let addon = segments
                .get(1)
                .map(|s| s.trim().to_ascii_lowercase())
                .filter(|s| !s.is_empty())
                .ok_or_else(|| "install deep link missing add-on identifier".to_string())?;
            Ok(DeepLinkTarget::InstallAddon { addon_id: addon })
        }
        other => Err(format!("unknown deep-link target '{other}'")),
    }
}

#[must_use]
pub fn route_for_deep_link(target: DeepLinkTarget) -> DeepLinkRouteAction {
    match &target {
        DeepLinkTarget::Home => DeepLinkRouteAction {
            target,
            section: "home".into(),
            subtab: None,
            side_effect_free: true,
            start_pairing: false,
            start_vm: false,
            install_addon: None,
        },
        DeepLinkTarget::Dictation => DeepLinkRouteAction {
            target,
            section: "dictation".into(),
            subtab: None,
            side_effect_free: true,
            start_pairing: false,
            start_vm: false,
            install_addon: None,
        },
        DeepLinkTarget::Models => DeepLinkRouteAction {
            target,
            section: "models".into(),
            subtab: None,
            side_effect_free: true,
            start_pairing: false,
            start_vm: false,
            install_addon: None,
        },
        DeepLinkTarget::Messaging => DeepLinkRouteAction {
            target,
            section: "messaging".into(),
            subtab: None,
            side_effect_free: true,
            start_pairing: false,
            start_vm: false,
            install_addon: None,
        },
        DeepLinkTarget::Computer { tab } => DeepLinkRouteAction {
            section: "computer".into(),
            subtab: tab.clone(),
            target,
            side_effect_free: true,
            start_pairing: false,
            start_vm: false,
            install_addon: None,
        },
        DeepLinkTarget::Connect => DeepLinkRouteAction {
            target,
            section: "messaging".into(),
            subtab: Some("permissions".into()),
            side_effect_free: false,
            start_pairing: true,
            start_vm: false,
            install_addon: None,
        },
        DeepLinkTarget::Start => DeepLinkRouteAction {
            target,
            section: "home".into(),
            subtab: None,
            side_effect_free: false,
            start_pairing: false,
            start_vm: true,
            install_addon: None,
        },
        DeepLinkTarget::OpenSection { section, subtab } => DeepLinkRouteAction {
            section: section.clone(),
            subtab: subtab.clone(),
            target,
            side_effect_free: false,
            start_pairing: false,
            start_vm: false,
            install_addon: None,
        },
        DeepLinkTarget::PreviewSection { section, subtab } => DeepLinkRouteAction {
            section: section.clone(),
            subtab: subtab.clone(),
            target,
            side_effect_free: true,
            start_pairing: false,
            start_vm: false,
            install_addon: None,
        },
        DeepLinkTarget::InstallAddon { addon_id } => DeepLinkRouteAction {
            section: "plugins".into(),
            subtab: Some("vm-add-ons".into()),
            install_addon: Some(addon_id.clone()),
            target,
            side_effect_free: false,
            start_pairing: false,
            start_vm: false,
        },
    }
}

/// 20-entry navigation back-history stack (Section 13.3.2).
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct NavigationHistory {
    entries: VecDeque<NavigationEntry>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct NavigationEntry {
    pub section: String,
    pub subtab: Option<String>,
    pub anchor: Option<String>,
}

impl NavigationHistory {
    #[must_use]
    pub fn new(initial_section: &str) -> Self {
        let mut entries = VecDeque::with_capacity(MAX_NAVIGATION_HISTORY);
        entries.push_back(NavigationEntry {
            section: initial_section.to_string(),
            subtab: None,
            anchor: None,
        });
        Self { entries }
    }

    pub fn push(&mut self, section: String, subtab: Option<String>, anchor: Option<String>) {
        let entry = NavigationEntry {
            section,
            subtab,
            anchor,
        };
        if self.entries.back() == Some(&entry) {
            return;
        }
        if self.entries.len() >= MAX_NAVIGATION_HISTORY {
            self.entries.pop_front();
        }
        self.entries.push_back(entry);
    }

    #[allow(dead_code)]
    pub fn go_back(&mut self) -> Option<NavigationEntry> {
        if self.entries.len() <= 1 {
            return None;
        }
        self.entries.pop_back();
        self.entries.back().cloned()
    }

    #[must_use]
    #[allow(dead_code)]
    pub fn current(&self) -> Option<&NavigationEntry> {
        self.entries.back()
    }

    #[must_use]
    pub fn entries(&self) -> &VecDeque<NavigationEntry> {
        &self.entries
    }

    #[must_use]
    pub fn can_go_back(&self) -> bool {
        self.entries.len() > 1
    }
}

/// Visibility-gated poller & adaptive refresh state (Sections 13.1.3 & 13.3.3).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct VisibilityPollerState {
    pub main_visible: bool,
    pub main_occluded: bool,
    pub tray_popover_open: bool,
    pub active_section: String,
    pub active_subtab: Option<String>,
    pub vm_phase: VmPhase,
    pub setup_progress_active: bool,
    pub plugin_install_active: bool,
    pub speech_install_active: bool,
    pub has_update_check_timestamp: bool,
    pub checking_network: bool,
    pub bot_paired: bool,
}

impl Default for VisibilityPollerState {
    fn default() -> Self {
        Self {
            main_visible: false,
            main_occluded: false,
            tray_popover_open: false,
            active_section: "home".to_string(),
            active_subtab: None,
            vm_phase: VmPhase::NotProvisioned,
            setup_progress_active: false,
            plugin_install_active: false,
            speech_install_active: false,
            has_update_check_timestamp: false,
            checking_network: false,
            bot_paired: false,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ActiveTimerSchedule {
    pub window_effectively_visible: bool,
    pub adaptive_refresh_ms: u64,
    pub setup_ticker_1s_active: bool,
    pub computer_stats_5s_active: bool,
    pub activity_tailer_1500ms_active: bool,
    pub tray_popover_1500ms_active: bool,
    pub bot_scan_interval_ms: Option<u64>,
}

impl VisibilityPollerState {
    #[must_use]
    pub fn is_window_effectively_visible(&self) -> bool {
        self.main_visible && !self.main_occluded
    }

    #[must_use]
    pub fn evaluate_timers(&self) -> ActiveTimerSchedule {
        let visible = self.is_window_effectively_visible();
        let vm_busy = matches!(
            self.vm_phase,
            VmPhase::Provisioning | VmPhase::InstallingPlugin | VmPhase::Starting
        );

        let normalized_section = self
            .active_section
            .trim()
            .trim_start_matches("screen-")
            .to_ascii_lowercase();
        let section = match normalized_section.as_str() {
            "model" => "models",
            "diagnostics" => "updates",
            other => other,
        };
        let normalized_subtab = self
            .active_subtab
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_ascii_lowercase);
        let subtab = normalized_subtab.as_deref();

        let adaptive_refresh_ms =
            if visible || self.tray_popover_open || vm_busy || self.checking_network {
                ADAPTIVE_FAST_POLL_MS
            } else {
                ADAPTIVE_SLOW_POLL_MS
            };

        let setup_ticker_1s_active = visible
            && ((section == "home" && self.setup_progress_active)
                || (section == "plugins" && self.plugin_install_active)
                || (section == "dictation" && self.speech_install_active)
                || (section == "updates" && self.has_update_check_timestamp));

        let computer_stats_5s_active = visible
            && section == "computer"
            && matches!(subtab, None | Some("overview") | Some("running-stats"));

        let activity_tailer_1500ms_active = visible
            && ((section == "computer"
                && matches!(
                    subtab,
                    Some("activity" | "activity-log" | "activity_log")
                ))
                || (section == "messaging"
                    && matches!(
                        subtab,
                        Some("activity" | "activity-log" | "activity_log")
                    )));

        let bot_scan_interval_ms = if self.bot_paired {
            None
        } else if visible {
            Some(BOT_SCAN_VISIBLE_MS)
        } else {
            Some(BOT_SCAN_HIDDEN_MS)
        };

        ActiveTimerSchedule {
            window_effectively_visible: visible,
            adaptive_refresh_ms,
            setup_ticker_1s_active,
            computer_stats_5s_active,
            activity_tailer_1500ms_active,
            tray_popover_1500ms_active: self.tray_popover_open,
            bot_scan_interval_ms,
        }
    }
}

/// Returns whether `set_ignore_cursor_events` can be safely applied right now.
/// On Linux GTK3/Wayland, `tao` panics inside `WindowRequest::CursorIgnoreEvents(true)`
/// if invoked on an unrealized/hidden window (`gtk_window.window()` is `None`).
#[allow(dead_code)]
#[must_use]
pub const fn should_apply_click_through_now(
    kind: WindowKind,
    click_through: bool,
    is_visible: bool,
) -> bool {
    matches!(kind, WindowKind::DictationHud) && (!click_through || is_visible)
}

/// On Linux GTK3/Wayland, mutating `WebviewWindow::set_theme` at runtime from async
/// IPC handlers or on unrealized windows risks `tao`/GTK3 main-thread/realization panics.
/// Runtime theme switches MUST be propagated via `system://appearance-changed` & CSS tokens.
#[allow(dead_code)]
#[must_use]
pub const fn should_invoke_native_window_set_theme() -> bool {
    false
}

/// Applies non-activating / always-on-top / click-through behavior on a live Tauri window
/// and notifies the OS overlay adapter when applicable.
#[allow(dead_code)]
pub async fn configure_window_behavior(
    window: &WebviewWindow,
    kind: WindowKind,
    platform: &Arc<dyn PlatformServices>,
    click_through: bool,
    rect: Option<WindowRect>,
) {
    let _suppress_native_theme = !should_invoke_native_window_set_theme();
    let is_visible = window.is_visible().unwrap_or(false);
    let ds = current_desktop_settings();
    let _ = window.set_always_on_top(ds.overlays_always_on_top && kind.is_always_on_top());
    if kind.is_non_activating() {
        // Approval invariant: ConfirmOverlay MUST remain focusable so Escape declines without prior click.
        if kind != WindowKind::ConfirmOverlay {
            let _ = window.set_focusable(false);
        }
        let _ = window.set_skip_taskbar(true);
    }
    if should_apply_click_through_now(kind, click_through, is_visible) {
        let _ = window.set_ignore_cursor_events(click_through);
    }
    if let Some(r) = rect {
        let _ = window.set_position(LogicalPosition::new(r.x, r.y));
        let _ = window.set_size(LogicalSize::new(r.width, r.height));
        let _ = platform
            .overlay_rasterizer()
            .configure_overlay_panel(OverlayPanelSpec {
                panel_id: kind.label().to_string(),
                visible: is_visible,
                click_through,
                level: kind.overlay_level(),
                frame: r.to_rect_f(),
            })
            .await;
    }
}

pub fn set_window_icon(window: &WebviewWindow) {
    let icon = tauri::image::Image::new(EMBEDDED_APP_ICON_RGBA_128, 128, 128);
    let _ = window.set_icon(icon);
}

pub fn set_main_window_icon(app: &AppHandle) {
    if let Some(win) = app.get_webview_window(WindowKind::Main.label()) {
        set_window_icon(&win);
    }
}

/// Installs the baked `AiParticles` PNG icons into the user's hicolor theme
/// directory on Linux (`$XDG_DATA_HOME/icons/hicolor/.../apps/`) so launchers,
/// taskbars, panels, and `.desktop` entries across GNOME/KDE/XFCE/Sway/Hyprland/i3
/// resolve the icon without waiting for packaging scripts.
///
/// Idempotent and non-fatal on read-only filesystems.
pub fn spawn_linux_hicolor_icon_install() {
    #[cfg(target_os = "linux")]
    {
        let _ = std::thread::Builder::new()
            .name("dictator-liberated-hicolor-icons".into())
            .spawn(|| {
                let data_dir = std::env::var_os("XDG_DATA_HOME")
                    .filter(|v| !v.is_empty())
                    .map(std::path::PathBuf::from)
                    .or_else(|| {
                        std::env::var_os("HOME")
                            .filter(|v| !v.is_empty())
                            .map(|h| std::path::PathBuf::from(h).join(".local/share"))
                    });
                let Some(data_dir) = data_dir else {
                    return;
                };
                install_linux_hicolor_icons_to(&data_dir);
            });
    }
}

#[cfg(target_os = "linux")]
pub fn install_linux_hicolor_icons_to(data_dir: &std::path::Path) {
    let entries: [(&str, &[u8]); 3] = [
        ("32x32", EMBEDDED_HICOLOR_32_PNG),
        ("128x128", EMBEDDED_HICOLOR_128_PNG),
        ("256x256", EMBEDDED_HICOLOR_256_PNG),
    ];
    for (size_dir, bytes) in entries {
        let apps_dir = data_dir.join("icons/hicolor").join(size_dir).join("apps");
        if std::fs::create_dir_all(&apps_dir).is_err() {
            continue;
        }
        for name in ["dictator-liberated-desktop.png", "app.dictator-liberated.desktop.png"] {
            let dest = apps_dir.join(name);
            let unchanged = std::fs::metadata(&dest)
                .map(|m| m.len() as usize == bytes.len())
                .unwrap_or(false);
            if !unchanged {
                let _ = std::fs::write(&dest, bytes);
            }
        }
    }
}

/// Lazily creates (or returns existing) secondary/main Tauri windows on demand,
/// serialized with an internal mutex so rapid double-clicks cannot race window labels.
pub fn ensure_window(app: &AppHandle, kind: WindowKind) -> Result<WebviewWindow, String> {
    static CREATE_GUARD: OnceLock<Mutex<()>> = OnceLock::new();
    let _guard = CREATE_GUARD
        .get_or_init(|| Mutex::new(()))
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());

    if let Some(existing) = app.get_webview_window(kind.label()) {
        return Ok(existing);
    }

    let built = match kind {
        WindowKind::Main => {
            WebviewWindowBuilder::new(app, kind.label(), WebviewUrl::App("index.html".into()))
                .title("Dictator")
                .inner_size(1200.0, 820.0)
                .min_inner_size(940.0, 660.0)
                .resizable(true)
                .visible(false)
                .build()
        }
        WindowKind::TrayPopover => WebviewWindowBuilder::new(
            app,
            kind.label(),
            WebviewUrl::App("index.html?window=tray_popover".into()),
        )
        .title("Dictator Status")
        .inner_size(360.0, 460.0)
        .resizable(false)
        .decorations(false)
        .transparent(true)
        .always_on_top(true)
        .skip_taskbar(true)
        .focused(false)
        .visible(false)
        .build(),
        WindowKind::DictationHud => WebviewWindowBuilder::new(
            app,
            kind.label(),
            WebviewUrl::App("index.html?window=dictation_hud".into()),
        )
        .title("Dictator Dictation HUD")
        .inner_size(580.0, 224.0)
        .resizable(false)
        .decorations(false)
        .transparent(true)
        .always_on_top(true)
        .skip_taskbar(true)
        .focused(false)
        .visible(false)
        .build(),
        WindowKind::PermissionGuide => WebviewWindowBuilder::new(
            app,
            kind.label(),
            WebviewUrl::App("index.html?window=permission_guide".into()),
        )
        .title("Dictator Permission Assistant")
        .inner_size(PERMISSION_GUIDE_WIDTH, PERMISSION_GUIDE_HEIGHT)
        .resizable(false)
        .decorations(false)
        .transparent(true)
        .always_on_top(true)
        .skip_taskbar(true)
        .focused(false)
        .visible(false)
        .build(),
        WindowKind::ConfirmOverlay => WebviewWindowBuilder::new(
            app,
            kind.label(),
            WebviewUrl::App("index.html?window=confirm_overlay".into()),
        )
        .title("Dictator Action Approval")
        .inner_size(CONFIRM_OVERLAY_WIDTH, CONFIRM_OVERLAY_HEIGHT)
        .resizable(false)
        .decorations(false)
        .transparent(true)
        .always_on_top(true)
        .skip_taskbar(true)
        .focused(false)
        .visible(false)
        .build(),
        WindowKind::ReplyToast => WebviewWindowBuilder::new(
            app,
            kind.label(),
            WebviewUrl::App("index.html?window=reply_toast".into()),
        )
        .title("Dictator Reply")
        .inner_size(REPLY_TOAST_WIDTH, REPLY_TOAST_HEIGHT)
        .resizable(false)
        .decorations(false)
        .transparent(true)
        .always_on_top(true)
        .skip_taskbar(true)
        .focused(false)
        .visible(false)
        .build(),
        WindowKind::VmDetached => WebviewWindowBuilder::new(
            app,
            kind.label(),
            WebviewUrl::App("index.html?window=vm_detached".into()),
        )
        .title("Dictator Virtual Desktop")
        .inner_size(1280.0, 800.0)
        .min_inner_size(800.0, 500.0)
        .resizable(true)
        .visible(false)
        .build(),
    };

    let win = match built {
        Ok(win) => win,
        Err(tauri::Error::WindowLabelAlreadyExists(_)) => app
            .get_webview_window(kind.label())
            .ok_or_else(|| format!("window `{}` disappeared after creation race", kind.label()))?,
        Err(err) => return Err(format!("failed to create window `{}`: {err}", kind.label())),
    };

    if matches!(kind, WindowKind::Main | WindowKind::VmDetached) {
        set_window_icon(&win);
    } else {
        let ds = current_desktop_settings();
        let _ = win.set_decorations(false);
        let _ = win.set_shadow(false);
        let _ = win.set_always_on_top(ds.overlays_always_on_top);
        let _ = win.set_skip_taskbar(true);
        #[cfg(target_os = "linux")]
        {
            let win_gtk = win.clone();
            let transparency = ds.overlay_transparency;
            let always_on_top = ds.overlays_always_on_top;
            run_on_gtk_main(app, move || {
                configure_linux_overlay_gtk_window(&win_gtk, kind, transparency);
                init_linux_layer_shell_for_overlay(&win_gtk, kind, always_on_top);
                if kind == WindowKind::DictationHud {
                    attach_linux_hud_map_click_through(&win_gtk);
                }
            });
        }
    }

    Ok(win)
}

/// Computes a main window inner size `(width, height)` in logical pixels that fits comfortably
/// inside `work_area` (leaving room for the OS titlebar & frame so the bottom never hides behind
/// the Windows taskbar on 1280×800 / 1366×768 displays).
#[must_use]
pub fn compute_clamped_main_window_size(work_area: WindowRect) -> (f64, f64) {
    let w = 1120.0_f64.min((work_area.width - 24.0).max(880.0));
    let h = 760.0_f64.min((work_area.height - 52.0).max(620.0));
    (w, h)
}

fn clamp_main_window_to_work_area(app: &AppHandle, win: &WebviewWindow) {
    if MAIN_WINDOW_CLAMPED_ONCE.swap(true, Ordering::SeqCst) {
        return;
    }
    let (work_area, scale) = resolve_target_monitor_work_area(app, win);
    if work_area.width <= 0.0 || work_area.height <= 0.0 {
        return;
    }
    let (target_w, target_h) = compute_clamped_main_window_size(work_area);
    let _ = win.set_size(LogicalSize::new(target_w, target_h));
    let centered_x = (work_area.x + (work_area.width - target_w) / 2.0).max(work_area.x + 8.0);
    // Account for ~36px OS titlebar height when centering vertically inside work_area.
    let total_outer_h = target_h + 36.0;
    let centered_y = (work_area.y + (work_area.height - total_outer_h) / 2.0).max(work_area.y + 4.0);
    let _ = win.set_position(PhysicalPosition::new(
        (centered_x * scale).round() as i32,
        (centered_y * scale).round() as i32,
    ));
}

/// Guards `WebviewWindow::set_focus()` so hidden or already-focused windows do not
/// trigger spurious X11 `_NET_ACTIVE_WINDOW timestamp=0` warnings in `.xsession-errors`.
pub(crate) fn focus_window_if_visible_and_unfocused(window: &WebviewWindow) {
    if !window.is_visible().unwrap_or(false) || window.is_focused().unwrap_or(false) {
        return;
    }
    let _ = window.set_focus();
}

pub fn show_main_window(app: &AppHandle) {
    hide_reply_toast(app);
    if let Ok(win) = ensure_window(app, WindowKind::Main) {
        set_window_icon(&win);
        clamp_main_window_to_work_area(app, &win);
        let _ = win.unminimize();
        let _ = win.show();
        focus_window_if_visible_and_unfocused(&win);
        let is_focused = win.is_focused().unwrap_or(true);
        let _ = app.emit(
            "window-visibility",
            serde_json::json!({ "visible": true, "focused": is_focused }),
        );
        #[cfg(target_os = "linux")]
        {
            let win_focus = win.clone();
            run_on_gtk_main(app, move || {
                let _ = win_focus.with_webview(|webview| {
                    use gtk::prelude::WidgetExt;
                    webview.inner().grab_focus();
                });
            });
        }
    }
}

pub fn hide_main_window(app: &AppHandle) {
    if let Some(win) = app.get_webview_window(WindowKind::Main.label()) {
        let _ = win.hide();
        let _ = app.emit(
            "window-visibility",
            serde_json::json!({ "visible": false, "focused": false }),
        );
    }
}

#[cfg(target_os = "linux")]
fn linux_overlay_pixel_size(kind: WindowKind) -> (i32, i32) {
    match kind {
        WindowKind::DictationHud => (580, 224),
        WindowKind::TrayPopover => (360, 460),
        WindowKind::PermissionGuide => (360, 340),
        WindowKind::ConfirmOverlay => (456, 380),
        WindowKind::ReplyToast => (REPLY_TOAST_WIDTH as i32, REPLY_TOAST_HEIGHT as i32),
        WindowKind::Main | WindowKind::VmDetached => (1200, 820),
    }
}

#[cfg(target_os = "linux")]
fn show_linux_layer_shell_overlay(win: &WebviewWindow, grab_webview_focus: bool) {
    use gtk::prelude::WidgetExt;
    if let Ok(gtk_win) = win.gtk_window() {
        gtk_win.show_all();
        gtk_win.queue_draw();
    } else {
        let _ = win.show();
    }
    if grab_webview_focus {
        let _ = win.with_webview(|webview| {
            webview.inner().grab_focus();
        });
    }
}

#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
#[must_use]
const fn should_shape_linux_overlay(
    composited: bool,
    transparency: OverlayTransparencyMode,
) -> bool {
    !composited || matches!(transparency, OverlayTransparencyMode::Solid)
}

#[cfg(target_os = "linux")]
static OVERLAY_SHAPE_ACTIVE: [std::sync::atomic::AtomicBool; 7] = [
    std::sync::atomic::AtomicBool::new(false),
    std::sync::atomic::AtomicBool::new(false),
    std::sync::atomic::AtomicBool::new(false),
    std::sync::atomic::AtomicBool::new(false),
    std::sync::atomic::AtomicBool::new(false),
    std::sync::atomic::AtomicBool::new(false),
    std::sync::atomic::AtomicBool::new(false),
];

#[cfg(target_os = "linux")]
fn set_overlay_shape_active(kind: WindowKind, active: bool) {
    OVERLAY_SHAPE_ACTIVE[kind as usize].store(active, Ordering::Release);
}

#[cfg(target_os = "linux")]
fn overlay_shape_active(kind: WindowKind) -> bool {
    OVERLAY_SHAPE_ACTIVE[kind as usize].load(Ordering::Acquire)
}

#[cfg(target_os = "linux")]
fn linux_non_composited_shape_rect(kind: WindowKind) -> cairo::RectangleInt {
    match kind {
        WindowKind::DictationHud => cairo::RectangleInt::new(90, 82, 400, 60),
        WindowKind::TrayPopover => cairo::RectangleInt::new(0, 0, 360, 460),
        WindowKind::PermissionGuide => cairo::RectangleInt::new(0, 0, 360, 340),
        WindowKind::ConfirmOverlay => cairo::RectangleInt::new(0, 0, 456, 380),
        WindowKind::ReplyToast => {
            cairo::RectangleInt::new(0, 0, REPLY_TOAST_WIDTH as i32, REPLY_TOAST_HEIGHT as i32)
        }
        WindowKind::Main | WindowKind::VmDetached => cairo::RectangleInt::new(0, 0, 1200, 820),
    }
}

#[cfg(target_os = "linux")]
fn sync_linux_overlay_shape_if_realized(gtk_win: &gtk::ApplicationWindow, kind: WindowKind) {
    use gtk::prelude::WidgetExt;
    if gtk_win.is_realized() {
        if let Some(gdk_win) = WidgetExt::window(gtk_win) {
            if overlay_shape_active(kind) {
                let rect = linux_non_composited_shape_rect(kind);
                let region = cairo::Region::create_rectangle(&rect);
                gdk_win.shape_combine_region(Some(&region), 0, 0);
            } else {
                gdk_win.shape_combine_region(None, 0, 0);
            }
        }
    }
}

#[cfg(target_os = "linux")]
fn apply_linux_hud_click_through_if_mapped(gtk_win: &gtk::ApplicationWindow) {
    use gtk::prelude::WidgetExt;
    if gtk_win.is_realized() && gtk_win.is_mapped() {
        if let Some(gdk_win) = WidgetExt::window(gtk_win) {
            let empty = cairo::Region::create();
            gdk_win.input_shape_combine_region(&empty, 0, 0);
        }
    }
}

#[cfg(target_os = "linux")]
fn attach_linux_hud_map_click_through(win: &WebviewWindow) {
    use gtk::prelude::{WidgetExt, WidgetExtManual};
    if let Ok(gtk_win) = win.gtk_window() {
        let before_paint_hooked = std::rc::Rc::new(std::cell::Cell::new(false));
        let is_wayland = crate::linux_layer_shell::is_wayland_gtk_session()
            || crate::linux_layer_shell::is_layer_shell_supported();
        gtk_win.connect_map_event(move |w, _| {
            apply_linux_hud_click_through_if_mapped(w);
            if is_wayland && !before_paint_hooked.get() {
                if let Some(gdk_win) = WidgetExt::window(w) {
                    if let Some(clock) = gdk_win.frame_clock() {
                        let win_weak = gtk::glib::object::ObjectExt::downgrade(w);
                        clock.connect_before_paint(move |_| {
                            if let Some(w_strong) = win_weak.upgrade() {
                                if w_strong.is_mapped() {
                                    if let Some(gw) = WidgetExt::window(&w_strong) {
                                        gw.invalidate_rect(None, true);
                                    }
                                }
                            }
                        });
                        before_paint_hooked.set(true);
                    }
                }
            }
            glib::Propagation::Proceed
        });
    }
}

#[cfg(target_os = "linux")]
pub fn configure_linux_overlay_gtk_window(
    win: &WebviewWindow,
    kind: WindowKind,
    transparency: OverlayTransparencyMode,
) -> bool {
    use gtk::glib::object::ObjectExt;
    use gtk::prelude::{GtkWindowExt, WidgetExt, WidgetExtManual};

    let mut use_solid_runtime = transparency == OverlayTransparencyMode::Solid;
    if let Ok(gtk_win) = win.gtk_window() {
        gtk_win.set_decorated(false);
        gtk_win.set_app_paintable(true);
        gtk_win.set_gravity(gdk::Gravity::NorthWest);
        if !matches!(kind, WindowKind::Main | WindowKind::VmDetached) {
            let (req_w, req_h) = linux_overlay_pixel_size(kind);
            gtk_win.set_size_request(req_w, req_h);
        }

        let hint = match kind {
            WindowKind::DictationHud | WindowKind::ReplyToast => gdk::WindowTypeHint::Notification,
            WindowKind::TrayPopover => gdk::WindowTypeHint::PopupMenu,
            WindowKind::ConfirmOverlay | WindowKind::PermissionGuide => gdk::WindowTypeHint::Dialog,
            WindowKind::Main | WindowKind::VmDetached => gdk::WindowTypeHint::Normal,
        };
        gtk_win.set_type_hint(hint);

        if let Some(screen) = WidgetExt::screen(&gtk_win) {
            let composited = screen.is_composited();
            if !composited && transparency == OverlayTransparencyMode::Auto {
                use_solid_runtime = true;
            }
            let shape_active = should_shape_linux_overlay(composited, transparency);
            set_overlay_shape_active(kind, shape_active);

            if !shape_active && !gtk_win.is_realized() {
                if let Some(rgba) = screen.rgba_visual() {
                    WidgetExt::set_visual(&gtk_win, Some(&rgba));
                }
            }
            sync_linux_overlay_shape_if_realized(&gtk_win, kind);

            // Connect `map-event` at most once per `GtkApplicationWindow` instance;
            // the handler dynamically checks `overlay_shape_active(kind)` so Solid <-> Auto/Transparent
            // transitions never accumulate duplicate handlers or leave stale shapes.
            // SAFETY: Accessed strictly on GTK main thread; `()` has no drop glue.
            let already_hooked = unsafe { gtk_win.data::<()>("dictator-liberated-shape-map-hooked").is_some() };
            if !already_hooked {
                unsafe { gtk_win.set_data("dictator-liberated-shape-map-hooked", ()) };
                let kind_copy = kind;
                gtk_win.connect_map_event(move |w, _| {
                    sync_linux_overlay_shape_if_realized(w, kind_copy);
                    glib::Propagation::Proceed
                });
            }
        }
        let _ = win.eval(if use_solid_runtime {
            "document.documentElement.dataset.overlaySolidRuntime = 'true';"
        } else {
            "delete document.documentElement.dataset.overlaySolidRuntime;"
        });
    }

    let solid = use_solid_runtime;
    let label = kind.label();
    let _ = win.with_webview(move |webview| {
        use webkit2gtk::WebViewExt;
        let bg = if solid {
            gdk::RGBA::new(0.08, 0.09, 0.11, 1.0)
        } else {
            gdk::RGBA::new(0.0, 0.0, 0.0, 0.0)
        };
        let inner = webview.inner();
        inner.set_background_color(&bg);
        attach_webkit_crash_recovery(&inner, label);
    });
    use_solid_runtime
}

/// Connects `web-process-terminated` at most once per WebKitGTK WebView to log the crash
/// and perform a rate-limited reload (max 3 reloads per 60 seconds) so a crashed WebProcess
/// never leaves a permanently grey window.
#[cfg(target_os = "linux")]
pub(crate) fn attach_webkit_crash_recovery(webview: &webkit2gtk::WebView, label: &'static str) {
    use glib::object::ObjectExt;
    use webkit2gtk::WebViewExt;

    // SAFETY: Accessed strictly on GTK main thread; `()` has no drop glue.
    let already_hooked = unsafe {
        webview
            .data::<()>("dictator-liberated-webkit-crash-hooked")
            .is_some()
    };
    if already_hooked {
        return;
    }
    unsafe { webview.set_data("dictator-liberated-webkit-crash-hooked", ()) };

    let recent_reloads: Arc<Mutex<VecDeque<Instant>>> = Arc::new(Mutex::new(VecDeque::new()));
    webview.connect_web_process_terminated(move |wv, reason| {
        let now = Instant::now();
        let should_reload = if let Ok(mut guard) = recent_reloads.lock() {
            while let Some(front) = guard.front() {
                if now.duration_since(*front) > Duration::from_secs(60) {
                    guard.pop_front();
                } else {
                    break;
                }
            }
            if guard.len() < 3 {
                guard.push_back(now);
                true
            } else {
                false
            }
        } else {
            false
        };

        if should_reload {
            tracing::error!(
                window = label,
                reason = ?reason,
                "WebKitGTK web process terminated; reloading webview"
            );
            wv.reload();
        } else {
            tracing::error!(
                window = label,
                reason = ?reason,
                "WebKitGTK web process terminated repeatedly (>= 3 in 60s); skipping automatic reload"
            );
        }
    });
}

#[cfg(target_os = "linux")]
fn emit_solid_runtime_hint(app: &AppHandle, win: &WebviewWindow, solid_runtime: bool) {
    let payload = serde_json::json!({ "solid": solid_runtime });
    let _ = app.emit_to(win.label(), "dictator-liberated://overlay-solid-runtime", &payload);
    if solid_runtime {
        let win_delayed = win.clone();
        let app_delayed = app.clone();
        let label = win.label().to_string();
        tauri::async_runtime::spawn(async move {
            tokio::time::sleep(Duration::from_millis(220)).await;
            let _ = win_delayed.eval(
                "document.documentElement.dataset.overlaySolidRuntime = 'true';",
            );
            let _ = app_delayed.emit_to(
                &label,
                "dictator-liberated://overlay-solid-runtime",
                serde_json::json!({ "solid": true }),
            );
        });
    }
}

#[cfg(target_os = "linux")]
fn init_linux_layer_shell_for_overlay(win: &WebviewWindow, kind: WindowKind, always_on_top: bool) {
    use gtk::prelude::Cast;
    if !crate::linux_layer_shell::is_layer_shell_supported() {
        return;
    }
    let Ok(gtk_win) = win.gtk_window() else {
        return;
    };
    let layer = match kind {
        WindowKind::DictationHud | WindowKind::ConfirmOverlay | WindowKind::ReplyToast => {
            if always_on_top {
                crate::linux_layer_shell::LayerShellLayer::Overlay
            } else {
                crate::linux_layer_shell::LayerShellLayer::Top
            }
        }
        WindowKind::TrayPopover | WindowKind::PermissionGuide => {
            crate::linux_layer_shell::LayerShellLayer::Top
        }
        WindowKind::Main | WindowKind::VmDetached => return,
    };
    let kb_mode = match kind {
        WindowKind::ConfirmOverlay | WindowKind::TrayPopover | WindowKind::PermissionGuide => {
            crate::linux_layer_shell::LayerShellKeyboardMode::OnDemand
        }
        WindowKind::DictationHud | WindowKind::ReplyToast => {
            crate::linux_layer_shell::LayerShellKeyboardMode::None
        }
        WindowKind::Main | WindowKind::VmDetached => return,
    };
    crate::linux_layer_shell::init_layer_shell_for_window(
        gtk_win.upcast_ref::<gtk::Window>(),
        layer,
        kb_mode,
        crate::linux_layer_shell::LAYER_SHELL_NAMESPACE,
    );
}

#[cfg(target_os = "linux")]
fn apply_linux_layer_shell_level(win: &WebviewWindow, kind: WindowKind, always_on_top: bool) {
    use gtk::prelude::Cast;
    if !crate::linux_layer_shell::is_layer_shell_supported() {
        return;
    }
    if let Ok(gtk_win) = win.gtk_window() {
        let layer = match kind {
            WindowKind::DictationHud | WindowKind::ConfirmOverlay | WindowKind::ReplyToast => {
                if always_on_top {
                    crate::linux_layer_shell::LayerShellLayer::Overlay
                } else {
                    crate::linux_layer_shell::LayerShellLayer::Top
                }
            }
            WindowKind::TrayPopover | WindowKind::PermissionGuide => {
                crate::linux_layer_shell::LayerShellLayer::Top
            }
            WindowKind::Main | WindowKind::VmDetached => return,
        };
        crate::linux_layer_shell::set_layer_shell_layer(gtk_win.upcast_ref::<gtk::Window>(), layer);
    }
}

#[cfg(target_os = "linux")]
fn apply_linux_layer_shell_placement(
    win: &WebviewWindow,
    anchors: &crate::linux_layer_shell::LayerShellAnchors,
    monitor_point: Option<(i32, i32)>,
) -> bool {
    use gtk::prelude::Cast;
    if !crate::linux_layer_shell::is_layer_shell_supported() {
        return false;
    }
    let Ok(gtk_win) = win.gtk_window() else {
        return false;
    };
    let gwin = gtk_win.upcast_ref::<gtk::Window>();
    if let Some((px, py)) = monitor_point {
        if let Some(display) = gdk::Display::default() {
            if let Some(gdk_mon) = display.monitor_at_point(px, py) {
                crate::linux_layer_shell::set_layer_shell_monitor(gwin, &gdk_mon);
            }
        }
    }
    crate::linux_layer_shell::apply_layer_shell_anchors(gwin, anchors)
}

fn monitor_work_area_rect(mon: &tauri::Monitor) -> (WindowRect, f64) {
    let scale = mon.scale_factor().max(0.5);
    let wa = mon.work_area();
    let rect = WindowRect {
        x: f64::from(wa.position.x) / scale,
        y: f64::from(wa.position.y) / scale,
        width: f64::from(wa.size.width) / scale,
        height: f64::from(wa.size.height) / scale,
    };
    (rect, scale)
}

fn resolve_target_monitor_raw(app: &AppHandle, win: &WebviewWindow) -> Option<tauri::Monitor> {
    if let Ok(cursor) = app.cursor_position() {
        if let Ok(monitors) = win.available_monitors() {
            for mon in monitors {
                let pos = mon.position();
                let size = mon.size();
                let x0 = f64::from(pos.x);
                let y0 = f64::from(pos.y);
                let x1 = x0 + f64::from(size.width);
                let y1 = y0 + f64::from(size.height);
                if cursor.x >= x0 && cursor.x < x1 && cursor.y >= y0 && cursor.y < y1 {
                    return Some(mon);
                }
            }
        }
    }
    if let Some(main_win) = app.get_webview_window(WindowKind::Main.label()) {
        if main_win.is_visible().unwrap_or(false) {
            if let Ok(Some(mon)) = main_win.current_monitor() {
                return Some(mon);
            }
        }
    }
    win.current_monitor()
        .ok()
        .flatten()
        .or_else(|| win.primary_monitor().ok().flatten())
}

#[must_use]
pub fn resolve_target_monitor_work_area(app: &AppHandle, win: &WebviewWindow) -> (WindowRect, f64) {
    #[cfg(target_os = "linux")]
    if std::env::var_os("HYPRLAND_INSTANCE_SIGNATURE").is_some_and(|v| !v.is_empty()) {
        if let Some(cached) = cached_hyprland_monitor_rect() {
            return (cached, 1.0);
        }
    }
    if let Some(mon) = resolve_target_monitor_raw(app, win) {
        return monitor_work_area_rect(&mon);
    }
    #[cfg(target_os = "linux")]
    if let Some(cached) = cached_hyprland_monitor_rect() {
        return (cached, 1.0);
    }
    (
        WindowRect {
            x: 0.0,
            y: 0.0,
            width: 1920.0,
            height: 1080.0,
        },
        1.0,
    )
}

fn apply_platform_window_position(win: &WebviewWindow, x: f64, y: f64, scale: f64) {
    #[cfg(target_os = "windows")]
    {
        let _ = win.set_position(PhysicalPosition::new(
            (x * scale).round() as i32,
            (y * scale).round() as i32,
        ));
    }
    #[cfg(not(target_os = "windows"))]
    {
        let _ = scale;
        let _ = win.set_position(LogicalPosition::new(x, y));
    }
}

#[cfg(target_os = "linux")]
fn apply_x11_pre_and_post_show_position(
    app: &AppHandle,
    win: &WebviewWindow,
    x: f64,
    y: f64,
    scale: f64,
    sway_title: Option<&'static str>,
) {
    use gtk::prelude::{GtkWindowExt, WidgetExt};

    if let Ok(gtk_win) = win.gtk_window() {
        gtk_win.set_gravity(gdk::Gravity::NorthWest);
        gtk_win.move_(x.round() as i32, y.round() as i32);
    }
    apply_platform_window_position(win, x, y, scale);
    let _ = win.show();

    let win_main = win.clone();
    let ix = x.round() as i32;
    let iy = y.round() as i32;
    let _ = app.run_on_main_thread(move || {
        if let Ok(gtk_win) = win_main.gtk_window() {
            gtk_win.set_gravity(gdk::Gravity::NorthWest);
            gtk_win.move_(ix, iy);
            gtk_win.queue_draw();
        }
        apply_platform_window_position(&win_main, x, y, scale);
    });

    let app_post = app.clone();
    let win_post = win.clone();
    tauri::async_runtime::spawn(async move {
        tokio::time::sleep(Duration::from_millis(50)).await;
        let win_inner = win_post.clone();
        let _ = app_post.run_on_main_thread(move || {
            if let Ok(gtk_win) = win_inner.gtk_window() {
                gtk_win.set_gravity(gdk::Gravity::NorthWest);
                gtk_win.move_(ix, iy);
                gtk_win.queue_draw();
            }
            apply_platform_window_position(&win_inner, x, y, scale);
        });
        if let Some(title) = sway_title {
            if std::env::var_os("SWAYSOCK").is_some_and(|v| !v.is_empty())
                && !crate::linux_layer_shell::is_wayland_gtk_session()
            {
                let criteria = format!("[title=\"^{title}$\"] floating enable, move position {ix} px {iy} px");
                let _ = tokio::time::timeout(
                    Duration::from_millis(350),
                    tokio::process::Command::new("swaymsg")
                        .arg(criteria)
                        .stdin(std::process::Stdio::null())
                        .stdout(std::process::Stdio::null())
                        .stderr(std::process::Stdio::null())
                        .status(),
                )
                .await;
            }
        }
    });
}

pub fn show_tray_popover_at(app: &AppHandle, anchor: Option<PhysicalPosition<i32>>) {
    let ds = current_desktop_settings();
    if !ds.tray_popover_enabled {
        show_main_window(app);
        return;
    }
    #[cfg(target_os = "linux")]
    if std::env::var_os("HYPRLAND_INSTANCE_SIGNATURE").is_some_and(|v| !v.is_empty()) {
        apply_startup_hyprland_overlay_rules();
    }
    let Ok(win) = ensure_window(app, WindowKind::TrayPopover) else {
        return;
    };
    let gen = TRAY_POPOVER_GEN.fetch_add(1, Ordering::SeqCst) + 1;
    let _ = win.set_decorations(false);
    let _ = win.set_shadow(false);
    let _ = win.set_always_on_top(ds.overlays_always_on_top);
    let _ = win.set_skip_taskbar(true);
    let _ = win.set_size(LogicalSize::new(360.0, 460.0));

    let (work_area, scale) = resolve_target_monitor_work_area(app, &win);
    let (ax, ay) = match anchor {
        Some(p) => (f64::from(p.x) / scale, f64::from(p.y) / scale),
        None => (work_area.x + work_area.width - 200.0, work_area.y + 32.0),
    };
    let frame = compute_tray_popover_frame(ax, ay, 360.0, 460.0, work_area);

    #[cfg(target_os = "linux")]
    {
        let app_gtk = app.clone();
        let win_gtk = win.clone();
        let transparency = ds.overlay_transparency;
        let always_on_top = ds.overlays_always_on_top;
        run_on_gtk_main(app, move || {
            let solid_runtime =
                configure_linux_overlay_gtk_window(&win_gtk, WindowKind::TrayPopover, transparency);
            init_linux_layer_shell_for_overlay(&win_gtk, WindowKind::TrayPopover, always_on_top);
            let layer_anchors = crate::linux_layer_shell::LayerShellAnchors {
                top: true,
                bottom: false,
                left: false,
                right: true,
                margin_top: 8,
                margin_bottom: 0,
                margin_left: 0,
                margin_right: 8,
            };
            let mon_pt = Some((
                (work_area.x + work_area.width / 2.0).round() as i32,
                (work_area.y + work_area.height / 2.0).round() as i32,
            ));
            if apply_linux_layer_shell_placement(&win_gtk, &layer_anchors, mon_pt) {
                show_linux_layer_shell_overlay(&win_gtk, true);
            } else {
                apply_x11_pre_and_post_show_position(
                    &app_gtk,
                    &win_gtk,
                    frame.x,
                    frame.y,
                    scale,
                    Some("Dictator Status"),
                );
            }
            emit_solid_runtime_hint(&app_gtk, &win_gtk, solid_runtime);
        });
    }

    #[cfg(not(target_os = "linux"))]
    {
        apply_platform_window_position(&win, frame.x, frame.y, scale);
        let _ = win.show();
    }

    let payload = serde_json::json!({ "visible": true });
    let _ = app.emit_to(
        WindowKind::TrayPopover.label(),
        "dictator-liberated://tray-visibility",
        &payload,
    );
    let app_reemit = app.clone();
    tauri::async_runtime::spawn(async move {
        tokio::time::sleep(Duration::from_millis(250)).await;
        if TRAY_POPOVER_GEN.load(Ordering::SeqCst) == gen {
            let _ = app_reemit.emit_to(
                WindowKind::TrayPopover.label(),
                "dictator-liberated://tray-visibility",
                &payload,
            );
        }
    });
}

pub fn hide_tray_popover(app: &AppHandle) {
    let gen = TRAY_POPOVER_GEN.fetch_add(1, Ordering::SeqCst) + 1;
    let _ = app.emit_to(
        WindowKind::TrayPopover.label(),
        "dictator-liberated://tray-visibility",
        serde_json::json!({ "visible": false }),
    );
    let app_clone = app.clone();
    tauri::async_runtime::spawn(async move {
        tokio::time::sleep(Duration::from_millis(160)).await;
        if TRAY_POPOVER_GEN.load(Ordering::SeqCst) == gen {
            if let Some(win) = app_clone.get_webview_window(WindowKind::TrayPopover.label()) {
                let _ = win.hide();
            }
        }
    });
}

#[must_use]
pub fn compute_hud_snap_frame(
    snap: HudSnapPosition,
    hud_width: f64,
    hud_height: f64,
    work_area: WindowRect,
) -> WindowRect {
    const EDGE_MARGIN: f64 = 28.0;
    let min_x = work_area.x + EDGE_MARGIN;
    let max_x = (work_area.x + work_area.width - hud_width - EDGE_MARGIN).max(min_x);
    let center_x = (work_area.x + (work_area.width - hud_width) / 2.0).clamp(min_x, max_x);

    let min_y = work_area.y + EDGE_MARGIN;
    let max_y = (work_area.y + work_area.height - hud_height - EDGE_MARGIN).max(min_y);
    let center_y = (work_area.y + (work_area.height - hud_height) / 2.0).clamp(min_y, max_y);

    let x = match snap {
        HudSnapPosition::TopLeft | HudSnapPosition::CenterLeft | HudSnapPosition::BottomLeft => {
            min_x
        }
        HudSnapPosition::TopCenter | HudSnapPosition::Center | HudSnapPosition::BottomCenter => {
            center_x
        }
        HudSnapPosition::TopRight | HudSnapPosition::CenterRight | HudSnapPosition::BottomRight => {
            max_x
        }
    };
    let y = match snap {
        HudSnapPosition::TopLeft | HudSnapPosition::TopCenter | HudSnapPosition::TopRight => min_y,
        HudSnapPosition::CenterLeft | HudSnapPosition::Center | HudSnapPosition::CenterRight => {
            center_y
        }
        HudSnapPosition::BottomLeft
        | HudSnapPosition::BottomCenter
        | HudSnapPosition::BottomRight => max_y,
    };

    WindowRect {
        x,
        y,
        width: hud_width,
        height: hud_height,
    }
}

#[cfg(target_os = "linux")]
fn cached_hyprland_monitor_rect() -> Option<WindowRect> {
    let cache = CACHED_HYPR_MONITOR_RECT.get_or_init(|| Mutex::new(None));
    let guard = cache.lock().ok()?;
    guard
        .as_ref()
        .filter(|(ts, _)| ts.elapsed() < Duration::from_secs(5))
        .map(|(_, r)| *r)
}

#[cfg(target_os = "linux")]
fn spawn_refresh_compositor_state() {
    let last_spawn = LAST_COMPOSITOR_REFRESH_SPAWN
        .get_or_init(|| Mutex::new(Instant::now() - Duration::from_secs(10)));
    if let Ok(mut guard) = last_spawn.lock() {
        if guard.elapsed() < Duration::from_millis(400) {
            return;
        }
        *guard = Instant::now();
    } else {
        return;
    }

    let has_hypr = std::env::var_os("HYPRLAND_INSTANCE_SIGNATURE").is_some_and(|v| !v.is_empty());
    let has_sway = std::env::var_os("SWAYSOCK").is_some_and(|v| !v.is_empty());
    if !has_hypr && !has_sway {
        return;
    }

    tauri::async_runtime::spawn(async move {
        if has_hypr {
            if let Ok(Ok(out)) = tokio::time::timeout(
                Duration::from_millis(350),
                tokio::process::Command::new("hyprctl")
                    .args(["monitors", "-j"])
                    .stdin(std::process::Stdio::null())
                    .stderr(std::process::Stdio::null())
                    .output(),
            )
            .await
            {
                if out.status.success() {
                    if let Ok(val) = serde_json::from_slice::<serde_json::Value>(&out.stdout) {
                        if let Some(arr) = val.as_array() {
                            if let Some(mon) = arr
                                .iter()
                                .find(|m| m.get("focused").and_then(|v| v.as_bool()).unwrap_or(false))
                                .or_else(|| arr.first())
                            {
                                let x = mon.get("x").and_then(|v| v.as_f64()).unwrap_or(0.0);
                                let y = mon.get("y").and_then(|v| v.as_f64()).unwrap_or(0.0);
                                let raw_w = mon.get("width").and_then(|v| v.as_f64()).unwrap_or(1920.0);
                                let raw_h = mon.get("height").and_then(|v| v.as_f64()).unwrap_or(1080.0);
                                let scale = mon
                                    .get("scale")
                                    .and_then(|v| v.as_f64())
                                    .filter(|s| *s > 0.1)
                                    .unwrap_or(1.0);
                                let rect = WindowRect {
                                    x,
                                    y,
                                    width: raw_w / scale,
                                    height: raw_h / scale,
                                };
                                if let Ok(mut g) = CACHED_HYPR_MONITOR_RECT
                                    .get_or_init(|| Mutex::new(None))
                                    .lock()
                                {
                                    *g = Some((Instant::now(), rect));
                                }
                            }
                        }
                    }
                }
            }

            let vis = query_hyprland_main_visible_async().await;
            if let Ok(mut g) = CACHED_COMPOSITOR_MAIN_VISIBLE
                .get_or_init(|| Mutex::new((Instant::now(), false)))
                .lock()
            {
                *g = (Instant::now(), vis);
            }
        } else if has_sway {
            let vis = query_sway_main_visible_async().await;
            if let Ok(mut g) = CACHED_COMPOSITOR_MAIN_VISIBLE
                .get_or_init(|| Mutex::new((Instant::now(), false)))
                .lock()
            {
                *g = (Instant::now(), vis);
            }
        }
    });
}

#[cfg(target_os = "linux")]
async fn query_hyprland_main_visible_async() -> bool {
    let active_ws = match tokio::time::timeout(
        Duration::from_millis(300),
        tokio::process::Command::new("hyprctl")
            .args(["activeworkspace", "-j"])
            .stdin(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .output(),
    )
    .await
    {
        Ok(Ok(o)) if o.status.success() => {
            serde_json::from_slice::<serde_json::Value>(&o.stdout)
                .ok()
                .and_then(|v| v.get("id").and_then(serde_json::Value::as_i64))
        }
        _ => None,
    };
    let Some(active_ws) = active_ws else {
        return false;
    };
    let my_pid = std::process::id() as i64;
    let clients = match tokio::time::timeout(
        Duration::from_millis(300),
        tokio::process::Command::new("hyprctl")
            .args(["clients", "-j"])
            .stdin(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .output(),
    )
    .await
    {
        Ok(Ok(o)) if o.status.success() => {
            serde_json::from_slice::<serde_json::Value>(&o.stdout).ok()
        }
        _ => None,
    };
    let Some(arr) = clients.and_then(|v| v.as_array().cloned()) else {
        return false;
    };
    let other_fullscreen = arr.iter().any(|client| {
        let pid_match = client
            .get("pid")
            .and_then(serde_json::Value::as_i64)
            .is_some_and(|p| p == my_pid);
        let ws_match = client
            .pointer("/workspace/id")
            .and_then(serde_json::Value::as_i64)
            .is_some_and(|ws| ws == active_ws);
        let fs = client
            .get("fullscreen")
            .and_then(serde_json::Value::as_i64)
            .unwrap_or(0);
        !pid_match && ws_match && fs > 0
    });
    if other_fullscreen {
        return false;
    }
    arr.iter().any(|client| {
        let pid_match = client
            .get("pid")
            .and_then(serde_json::Value::as_i64)
            .is_some_and(|p| p == my_pid);
        let ws_match = client
            .pointer("/workspace/id")
            .and_then(serde_json::Value::as_i64)
            .is_some_and(|ws| ws == active_ws);
        let is_hidden = client
            .get("hidden")
            .and_then(serde_json::Value::as_bool)
            .unwrap_or(false);
        let title = client
            .get("title")
            .and_then(serde_json::Value::as_str)
            .unwrap_or("");
        let is_overlay = title.contains("Confirm")
            || title.contains("Dictation")
            || title.contains("Tray")
            || title.contains("Reply");
        pid_match && ws_match && !is_hidden && !is_overlay
    })
}

#[cfg(target_os = "linux")]
fn sway_tree_has_visible_main(node: &serde_json::Value, my_pid: i64) -> bool {
    let pid_match = node
        .get("pid")
        .and_then(serde_json::Value::as_i64)
        .is_some_and(|p| p == my_pid);
    let visible = node
        .get("visible")
        .and_then(serde_json::Value::as_bool)
        .unwrap_or(false);
    let title = node
        .get("name")
        .and_then(serde_json::Value::as_str)
        .unwrap_or("");
    let is_overlay = title.contains("Action Approval")
        || title.contains("Dictation")
        || title.contains("Status")
        || title.contains("Reply")
        || title.contains("Permission Assistant");
    if pid_match && visible && !is_overlay {
        return true;
    }
    for key in ["nodes", "floating_nodes"] {
        if let Some(arr) = node.get(key).and_then(serde_json::Value::as_array) {
            if arr.iter().any(|c| sway_tree_has_visible_main(c, my_pid)) {
                return true;
            }
        }
    }
    false
}

#[cfg(target_os = "linux")]
async fn query_sway_main_visible_async() -> bool {
    let Ok(Ok(out)) = tokio::time::timeout(
        Duration::from_millis(300),
        tokio::process::Command::new("swaymsg")
            .args(["-t", "get_tree"])
            .stdin(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .output(),
    )
    .await
    else {
        return false;
    };
    if !out.status.success() {
        return false;
    }
    let Ok(tree) = serde_json::from_slice::<serde_json::Value>(&out.stdout) else {
        return false;
    };
    sway_tree_has_visible_main(&tree, std::process::id() as i64)
}

#[cfg(target_os = "linux")]
async fn run_hyprctl_eval_ok_async(lua_code: &str) -> bool {
    let Ok(Ok(out)) = tokio::time::timeout(
        Duration::from_millis(350),
        tokio::process::Command::new("hyprctl")
            .args(["eval", lua_code])
            .stdin(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .output(),
    )
    .await
    else {
        return false;
    };
    if !out.status.success() {
        return false;
    }
    let stdout = String::from_utf8_lossy(&out.stdout);
    let trimmed = stdout.trim();
    trimmed == "ok" || trimmed.lines().any(|l| l.trim() == "ok")
}

#[cfg(target_os = "linux")]
async fn run_hyprctl_batch_ok_async(batch: &str) -> bool {
    let Ok(Ok(out)) = tokio::time::timeout(
        Duration::from_millis(350),
        tokio::process::Command::new("hyprctl")
            .args(["--batch", batch])
            .stdin(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .output(),
    )
    .await
    else {
        return false;
    };
    if !out.status.success() {
        return false;
    }
    let stdout = String::from_utf8_lossy(&out.stdout);
    stdout.lines().any(|l| l.trim() == "ok")
}

#[cfg(target_os = "linux")]
pub fn apply_startup_hyprland_overlay_rules() {
    if !std::env::var_os("HYPRLAND_INSTANCE_SIGNATURE").is_some_and(|v| !v.is_empty()) {
        return;
    }
    spawn_refresh_compositor_state();
    if crate::linux_layer_shell::is_layer_shell_supported() {
        return;
    }

    tauri::async_runtime::spawn(async move {
        let lua = r#"
if _G.__dictator_liberated_startup_overlay_rules then
  for _, r in ipairs(_G.__dictator_liberated_startup_overlay_rules) do r:set_enabled(false) end
end
_G.__dictator_liberated_startup_overlay_rules = {
  hl.window_rule({
    name = "dictator-liberated-hud-base",
    match = { title = "^(Dictator Dictation HUD)$" },
    float = true,
    pin = true,
    no_initial_focus = true,
    no_focus = true,
    border_size = 0,
    no_shadow = true,
    no_blur = true,
    no_anim = true,
    ["hyprbars:no_bar"] = true,
    size = "580 224"
  }),
  hl.window_rule({
    name = "dictator-liberated-tray-popover",
    match = { title = "^(Dictator Status)$" },
    float = true,
    border_size = 0,
    no_shadow = true,
    no_blur = true,
    ["hyprbars:no_bar"] = true
  }),
  hl.window_rule({
    name = "dictator-liberated-permission-guide",
    match = { title = "^(Dictator Permission Assistant)$" },
    float = true,
    border_size = 0,
    no_shadow = true,
    no_blur = true,
    ["hyprbars:no_bar"] = true
  }),
  hl.window_rule({
    name = "dictator-liberated-confirm-overlay-base",
    match = { title = "^(Dictator Action Approval)$" },
    float = true,
    pin = true,
    no_initial_focus = true,
    border_size = 0,
    no_shadow = true,
    no_blur = true,
    no_anim = true,
    ["hyprbars:no_bar"] = true,
    size = "456 380"
  }),
  hl.window_rule({
    name = "dictator-liberated-reply-toast-base",
    match = { title = "^(Dictator Reply)$" },
    float = true,
    pin = true,
    no_initial_focus = true,
    border_size = 0,
    no_shadow = true,
    no_blur = true,
    no_anim = true,
    ["hyprbars:no_bar"] = true,
    size = "408 152"
  })
}
return "ok"
"#;
        if run_hyprctl_eval_ok_async(lua).await {
            return;
        }

        let batch_v053 = "\
            keyword windowrule float on, match:title ^(Dictator Dictation HUD)$;\
            keyword windowrule pin on, match:title ^(Dictator Dictation HUD)$;\
            keyword windowrule no_initial_focus on, match:title ^(Dictator Dictation HUD)$;\
            keyword windowrule no_focus on, match:title ^(Dictator Dictation HUD)$;\
            keyword windowrule border_size 0, match:title ^(Dictator Dictation HUD)$;\
            keyword windowrule no_shadow on, match:title ^(Dictator Dictation HUD)$;\
            keyword windowrule no_blur on, match:title ^(Dictator Dictation HUD)$;\
            keyword windowrule no_anim on, match:title ^(Dictator Dictation HUD)$;\
            keyword windowrule hyprbars:no_bar on, match:title ^(Dictator Dictation HUD)$;\
            keyword windowrule size 580 224, match:title ^(Dictator Dictation HUD)$;\
            keyword windowrule float on, match:title ^(Dictator Status)$;\
            keyword windowrule border_size 0, match:title ^(Dictator Status)$;\
            keyword windowrule no_shadow on, match:title ^(Dictator Status)$;\
            keyword windowrule no_blur on, match:title ^(Dictator Status)$;\
            keyword windowrule hyprbars:no_bar on, match:title ^(Dictator Status)$;\
            keyword windowrule float on, match:title ^(Dictator Permission Assistant)$;\
            keyword windowrule border_size 0, match:title ^(Dictator Permission Assistant)$;\
            keyword windowrule no_shadow on, match:title ^(Dictator Permission Assistant)$;\
            keyword windowrule no_blur on, match:title ^(Dictator Permission Assistant)$;\
            keyword windowrule hyprbars:no_bar on, match:title ^(Dictator Permission Assistant)$;\
            keyword windowrule float on, match:title ^(Dictator Action Approval)$;\
            keyword windowrule pin on, match:title ^(Dictator Action Approval)$;\
            keyword windowrule no_initial_focus on, match:title ^(Dictator Action Approval)$;\
            keyword windowrule border_size 0, match:title ^(Dictator Action Approval)$;\
            keyword windowrule no_shadow on, match:title ^(Dictator Action Approval)$;\
            keyword windowrule no_blur on, match:title ^(Dictator Action Approval)$;\
            keyword windowrule no_anim on, match:title ^(Dictator Action Approval)$;\
            keyword windowrule hyprbars:no_bar on, match:title ^(Dictator Action Approval)$;\
            keyword windowrule size 456 380, match:title ^(Dictator Action Approval)$;\
            keyword windowrule float on, match:title ^(Dictator Reply)$;\
            keyword windowrule pin on, match:title ^(Dictator Reply)$;\
            keyword windowrule no_initial_focus on, match:title ^(Dictator Reply)$;\
            keyword windowrule border_size 0, match:title ^(Dictator Reply)$;\
            keyword windowrule no_shadow on, match:title ^(Dictator Reply)$;\
            keyword windowrule no_blur on, match:title ^(Dictator Reply)$;\
            keyword windowrule no_anim on, match:title ^(Dictator Reply)$;\
            keyword windowrule hyprbars:no_bar on, match:title ^(Dictator Reply)$;\
            keyword windowrule size 408 152, match:title ^(Dictator Reply)$";
        let _ = run_hyprctl_batch_ok_async(batch_v053).await;
    });
}

#[cfg(not(target_os = "linux"))]
pub fn apply_startup_hyprland_overlay_rules() {}

#[cfg(target_os = "linux")]
fn spawn_hyprland_hud_move(tx: i32, ty: i32, rel_x: i32, rel_y: i32, apply_rules: bool) {
    tauri::async_runtime::spawn(async move {
        if apply_rules {
            let lua_rule = format!(
                "if _G.__dictator_liberated_hud_rule then _G.__dictator_liberated_hud_rule:set_enabled(false) end; \
                 _G.__dictator_liberated_hud_rule = hl.window_rule({{ \
                   name = \"dictator-liberated-hud-pos\", \
                   match = {{ title = \"^(Dictator Dictation HUD)$\" }}, \
                   float = true, pin = true, no_initial_focus = true, no_focus = true, \
                   border_size = 0, no_shadow = true, no_blur = true, no_anim = true, \
                   [\"hyprbars:no_bar\"] = true, size = \"580 224\", move = \"{rel_x} {rel_y}\" \
                 }}); return \"ok\""
            );
            let _ = run_hyprctl_eval_ok_async(&lua_rule).await;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
        let lua_move = format!(
            "for _, w in ipairs(hl.get_windows()) do \
               if w.title == \"Dictator Dictation HUD\" then \
                 hl.dispatch(hl.dsp.window.move({{ x = {tx}, y = {ty}, relative = false, window = w }})); \
               end \
             end; return \"ok\""
        );
        if !run_hyprctl_eval_ok_async(&lua_move).await {
            let _ = tokio::time::timeout(
                Duration::from_millis(300),
                tokio::process::Command::new("hyprctl")
                    .args([
                        "dispatch",
                        "movewindowpixel",
                        &format!("exact {tx} {ty},title:^Dictator Dictation HUD$"),
                    ])
                    .stdin(std::process::Stdio::null())
                    .stdout(std::process::Stdio::null())
                    .stderr(std::process::Stdio::null())
                    .status(),
            )
            .await;
        }
    });
}

pub fn show_dictation_hud(app: &AppHandle, snap: HudSnapPosition) {
    let ds = current_desktop_settings();
    if !ds.hud_overlay_enabled {
        hide_dictation_hud(app);
        return;
    }
    let gen = HUD_VISIBILITY_GEN.fetch_add(1, Ordering::SeqCst) + 1;
    if let Ok(mut g) = LAST_HUD_SNAP.lock() {
        *g = snap;
    }

    let Ok(win) = ensure_window(app, WindowKind::DictationHud) else {
        return;
    };
    let _ = win.set_decorations(false);
    let _ = win.set_always_on_top(ds.overlays_always_on_top);
    let _ = win.set_skip_taskbar(true);
    let _ = win.set_focusable(false);
    let _ = win.set_shadow(false);
    let _ = win.set_size(LogicalSize::new(580.0, 224.0));

    let (work_area, scale) = resolve_target_monitor_work_area(app, &win);
    let frame = compute_hud_snap_frame(snap, 580.0, 224.0, work_area);

    #[cfg(target_os = "linux")]
    {
        let app_gtk = app.clone();
        let win_gtk = win.clone();
        let transparency = ds.overlay_transparency;
        let always_on_top = ds.overlays_always_on_top;
        let rel_x = (frame.x - work_area.x).max(0.0).round() as i32;
        let rel_y = (frame.y - work_area.y).max(0.0).round() as i32;
        run_on_gtk_main(app, move || {
            let solid_runtime =
                configure_linux_overlay_gtk_window(&win_gtk, WindowKind::DictationHud, transparency);
            init_linux_layer_shell_for_overlay(&win_gtk, WindowKind::DictationHud, always_on_top);
            let layer_anchors = crate::linux_layer_shell::layer_shell_anchors_for_snap(snap);
            let mon_pt = Some((
                (work_area.x + work_area.width / 2.0).round() as i32,
                (work_area.y + work_area.height / 2.0).round() as i32,
            ));
            if apply_linux_layer_shell_placement(&win_gtk, &layer_anchors, mon_pt) {
                show_linux_layer_shell_overlay(&win_gtk, false);
                if let Ok(gtk_win) = win_gtk.gtk_window() {
                    apply_linux_hud_click_through_if_mapped(&gtk_win);
                }
            } else {
                if std::env::var_os("HYPRLAND_INSTANCE_SIGNATURE").is_some_and(|v| !v.is_empty()) {
                    spawn_refresh_compositor_state();
                    spawn_hyprland_hud_move(
                        frame.x.round() as i32,
                        frame.y.round() as i32,
                        rel_x,
                        rel_y,
                        true,
                    );
                }
                apply_x11_pre_and_post_show_position(
                    &app_gtk,
                    &win_gtk,
                    frame.x,
                    frame.y,
                    scale,
                    Some("Dictator Dictation HUD"),
                );
                if let Ok(gtk_win) = win_gtk.gtk_window() {
                    apply_linux_hud_click_through_if_mapped(&gtk_win);
                    sync_linux_overlay_shape_if_realized(&gtk_win, WindowKind::DictationHud);
                }
            }
            let vis_payload =
                serde_json::json!({ "visible": true, "position": snap, "solid": solid_runtime });
            let _ = app_gtk.emit_to(
                WindowKind::DictationHud.label(),
                "dictator-liberated://hud-visibility",
                &vis_payload,
            );
            let win_delayed = win_gtk.clone();
            let app_delayed = app_gtk.clone();
            tauri::async_runtime::spawn(async move {
                for (idx, delay_ms) in [180_u64, 270, 450].into_iter().enumerate() {
                    tokio::time::sleep(Duration::from_millis(delay_ms)).await;
                    if HUD_VISIBILITY_GEN.load(Ordering::SeqCst) != gen {
                        break;
                    }
                    if idx == 0 && solid_runtime {
                        let _ = win_delayed.eval(
                            "document.documentElement.dataset.overlaySolidRuntime = 'true';",
                        );
                    }
                    let _ = app_delayed.emit_to(
                        WindowKind::DictationHud.label(),
                        "dictator-liberated://hud-visibility",
                        &vis_payload,
                    );
                }
            });
        });
        return;
    }

    #[cfg(not(target_os = "linux"))]
    {
        apply_platform_window_position(&win, frame.x, frame.y, scale);
        let _ = win.show();
        let _ = win.set_ignore_cursor_events(true);
        let vis_payload = serde_json::json!({ "visible": true, "position": snap });
        let _ = app.emit_to(
            WindowKind::DictationHud.label(),
            "dictator-liberated://hud-visibility",
            &vis_payload,
        );
        let app_delayed = app.clone();
        tauri::async_runtime::spawn(async move {
            tokio::time::sleep(Duration::from_millis(250)).await;
            if HUD_VISIBILITY_GEN.load(Ordering::SeqCst) == gen {
                let _ = app_delayed.emit_to(
                    WindowKind::DictationHud.label(),
                    "dictator-liberated://hud-visibility",
                    &vis_payload,
                );
            }
        });
    }
}

pub fn hide_dictation_hud(app: &AppHandle) {
    let gen = HUD_VISIBILITY_GEN.fetch_add(1, Ordering::SeqCst) + 1;
    let snap = LAST_HUD_SNAP
        .lock()
        .map(|g| *g)
        .unwrap_or(HudSnapPosition::BottomCenter);
    let _ = app.emit_to(
        WindowKind::DictationHud.label(),
        "dictator-liberated://hud-visibility",
        serde_json::json!({ "visible": false, "position": snap }),
    );
    let app_clone = app.clone();
    tauri::async_runtime::spawn(async move {
        tokio::time::sleep(std::time::Duration::from_millis(170)).await;
        if HUD_VISIBILITY_GEN.load(Ordering::SeqCst) == gen {
            if let Some(win) = app_clone.get_webview_window(WindowKind::DictationHud.label()) {
                let _ = win.hide();
            }
        }
    });
}

#[allow(dead_code)]
pub fn prewarm_dictation_hud(app: &AppHandle) {
    if !current_desktop_settings().hud_overlay_enabled {
        return;
    }
    let _ = ensure_window(app, WindowKind::DictationHud);
}

static CONFIRM_VISIBILITY_GEN: AtomicU64 = AtomicU64::new(0);
static LAST_CONFIRM_SNAP: Mutex<HudSnapPosition> = Mutex::new(HudSnapPosition::BottomCenter);

#[cfg(target_os = "linux")]
fn spawn_hyprland_confirm_move(tx: i32, ty: i32) {
    tauri::async_runtime::spawn(async move {
        let lua_rule = format!(
            "if _G.__dictator_liberated_confirm_rule then _G.__dictator_liberated_confirm_rule:set_enabled(false) end; \
             _G.__dictator_liberated_confirm_rule = hl.window_rule({{ \
               name = \"dictator-liberated-confirm-pos\", \
               match = {{ title = \"^(Dictator Action Approval)$\" }}, \
               float = true, pin = true, no_initial_focus = true, \
               border_size = 0, no_shadow = true, no_blur = true, no_anim = true, \
               [\"hyprbars:no_bar\"] = true, size = \"456 380\", move = \"{tx} {ty}\" \
             }}); return \"ok\""
        );
        let _ = run_hyprctl_eval_ok_async(&lua_rule).await;
        tokio::time::sleep(Duration::from_millis(50)).await;
        let lua_move = format!(
            "for _, w in ipairs(hl.get_windows()) do \
               if w.title == \"Dictator Action Approval\" then \
                 hl.dispatch(hl.dsp.window.move({{ x = {tx}, y = {ty}, relative = false, window = w }})); \
               end \
             end; return \"ok\""
        );
        let _ = run_hyprctl_eval_ok_async(&lua_move).await;
    });
}

pub fn sync_confirm_overlay_snap(app: Option<&AppHandle>, snap: HudSnapPosition) {
    if let Ok(mut g) = LAST_CONFIRM_SNAP.lock() {
        *g = snap;
    }
    if let Some(app_handle) = app {
        if let Some(win) = app_handle.get_webview_window(WindowKind::ConfirmOverlay.label()) {
            if win.is_visible().unwrap_or(false) {
                show_confirm_overlay(app_handle, snap);
            }
        }
    }
}

/// Returns true when the main Dictator window is currently visible on the user's monitor,
/// so approval prompts should be rendered inside the app (or inline above chat input)
/// instead of spawning a separate system-wide floating overlay.
/// Strictly non-blocking on the GTK/UI thread (`S-H3`).
pub fn is_main_window_visible_on_screen(app: &AppHandle) -> bool {
    let Some(win) = app.get_webview_window(WindowKind::Main.label()) else {
        return false;
    };
    if !win.is_visible().unwrap_or(false) || win.is_minimized().unwrap_or(false) {
        return false;
    }
    if win.is_focused().unwrap_or(false) {
        return true;
    }
    #[cfg(target_os = "linux")]
    {
        if std::env::var_os("HYPRLAND_INSTANCE_SIGNATURE").is_some_and(|v| !v.is_empty())
            || std::env::var_os("SWAYSOCK").is_some_and(|v| !v.is_empty())
        {
            spawn_refresh_compositor_state();
            if let Ok(g) = CACHED_COMPOSITOR_MAIN_VISIBLE
                .get_or_init(|| Mutex::new((Instant::now() - Duration::from_secs(10), false)))
                .lock()
            {
                if g.0.elapsed() < Duration::from_secs(4) {
                    return g.1;
                }
            }
        }
    }
    false
}

/// Returns `true` only when the main Dictator window exists, is visible,
/// is not minimized, and currently holds focus.
pub fn is_main_window_focused(app: &AppHandle) -> bool {
    let Some(win) = app.get_webview_window(WindowKind::Main.label()) else {
        return false;
    };
    win.is_visible().unwrap_or(false)
        && !win.is_minimized().unwrap_or(false)
        && win.is_focused().unwrap_or(false)
}

pub fn show_confirm_overlay(app: &AppHandle, snap: HudSnapPosition) {
    let ds = current_desktop_settings();
    if !ds.confirm_overlay_enabled || is_main_window_visible_on_screen(app) {
        hide_confirm_overlay(app);
        return;
    }
    let gen = CONFIRM_VISIBILITY_GEN.fetch_add(1, Ordering::SeqCst) + 1;
    if let Ok(mut g) = LAST_CONFIRM_SNAP.lock() {
        *g = snap;
    }

    let Ok(win) = ensure_window(app, WindowKind::ConfirmOverlay) else {
        return;
    };
    let _ = win.set_decorations(false);
    let _ = win.set_shadow(false);
    let _ = win.set_always_on_top(ds.overlays_always_on_top);
    let _ = win.set_skip_taskbar(true);
    let _ = win.set_size(LogicalSize::new(
        CONFIRM_OVERLAY_WIDTH,
        CONFIRM_OVERLAY_HEIGHT,
    ));

    let (work_area, scale) = resolve_target_monitor_work_area(app, &win);
    let frame = compute_hud_snap_frame(
        snap,
        CONFIRM_OVERLAY_WIDTH,
        CONFIRM_OVERLAY_HEIGHT,
        work_area,
    );

    #[cfg(target_os = "linux")]
    {
        let app_gtk = app.clone();
        let win_gtk = win.clone();
        let transparency = ds.overlay_transparency;
        let always_on_top = ds.overlays_always_on_top;
        run_on_gtk_main(app, move || {
            configure_linux_overlay_gtk_window(&win_gtk, WindowKind::ConfirmOverlay, transparency);
            init_linux_layer_shell_for_overlay(&win_gtk, WindowKind::ConfirmOverlay, always_on_top);
            let layer_anchors = crate::linux_layer_shell::layer_shell_anchors_for_snap(snap);
            let mon_pt = Some((
                (work_area.x + work_area.width / 2.0).round() as i32,
                (work_area.y + work_area.height / 2.0).round() as i32,
            ));
            if apply_linux_layer_shell_placement(&win_gtk, &layer_anchors, mon_pt) {
                show_linux_layer_shell_overlay(&win_gtk, true);
            } else {
                if std::env::var_os("HYPRLAND_INSTANCE_SIGNATURE").is_some_and(|v| !v.is_empty()) {
                    spawn_refresh_compositor_state();
                    spawn_hyprland_confirm_move(frame.x.round() as i32, frame.y.round() as i32);
                }
                apply_x11_pre_and_post_show_position(
                    &app_gtk,
                    &win_gtk,
                    frame.x,
                    frame.y,
                    scale,
                    Some("Dictator Action Approval"),
                );
                // Approval invariant: keep ConfirmOverlay focusable on X11 so Escape declines without requiring a click first.
                focus_window_if_visible_and_unfocused(&win_gtk);
                let _ = win_gtk.with_webview(|webview| {
                    gtk::prelude::WidgetExt::grab_focus(&webview.inner());
                });
            }
        });
    }

    #[cfg(not(target_os = "linux"))]
    {
        apply_platform_window_position(&win, frame.x, frame.y, scale);
        let _ = win.show();
        focus_window_if_visible_and_unfocused(&win);
    }

    let payload = serde_json::json!({ "visible": true, "position": snap });
    let _ = app.emit_to(
        WindowKind::ConfirmOverlay.label(),
        "dictator-liberated://confirm-visibility",
        &payload,
    );
    let app_reemit = app.clone();
    tauri::async_runtime::spawn(async move {
        tokio::time::sleep(Duration::from_millis(250)).await;
        if CONFIRM_VISIBILITY_GEN.load(Ordering::SeqCst) == gen {
            let _ = app_reemit.emit_to(
                WindowKind::ConfirmOverlay.label(),
                "dictator-liberated://confirm-visibility",
                &payload,
            );
        }
    });
}

pub fn hide_confirm_overlay(app: &AppHandle) {
    let gen = CONFIRM_VISIBILITY_GEN.fetch_add(1, Ordering::SeqCst) + 1;
    let snap = LAST_CONFIRM_SNAP
        .lock()
        .map(|g| *g)
        .unwrap_or(HudSnapPosition::BottomCenter);
    let _ = app.emit_to(
        WindowKind::ConfirmOverlay.label(),
        "dictator-liberated://confirm-visibility",
        serde_json::json!({ "visible": false, "position": snap }),
    );
    let app_clone = app.clone();
    tauri::async_runtime::spawn(async move {
        tokio::time::sleep(Duration::from_millis(180)).await;
        if CONFIRM_VISIBILITY_GEN.load(Ordering::SeqCst) == gen {
            if let Some(win) = app_clone.get_webview_window(WindowKind::ConfirmOverlay.label()) {
                let _ = win.hide();
            }
        }
    });
}

#[must_use]
pub fn active_reply_toast() -> Option<ReplyToastPayload> {
    ACTIVE_REPLY_TOAST.lock().ok().and_then(|g| g.clone())
}

#[cfg(target_os = "linux")]
fn spawn_hyprland_reply_toast_move(tx: i32, ty: i32) {
    tauri::async_runtime::spawn(async move {
        let lua = format!(
            "if _G.__dictator_liberated_reply_toast_rule then _G.__dictator_liberated_reply_toast_rule:set_enabled(false) end; \
             _G.__dictator_liberated_reply_toast_rule = hl.window_rule({{ \
               name = \"dictator-liberated-reply-toast-pos\", \
               match = {{ title = \"^(Dictator Reply)$\" }}, \
               float = true, pin = true, no_initial_focus = true, \
               border_size = 0, no_shadow = true, no_blur = true, no_anim = true, \
               [\"hyprbars:no_bar\"] = true, size = \"408 152\", move = \"{tx} {ty}\" \
             }}); return \"ok\""
        );
        let _ = run_hyprctl_eval_ok_async(&lua).await;
        tokio::time::sleep(Duration::from_millis(50)).await;
        let batch = format!(
            "dispatch resizewindowpixel exact 408 152,title:^(Dictator Reply)$;\
             dispatch movewindowpixel exact {tx} {ty},title:^(Dictator Reply)$"
        );
        let _ = run_hyprctl_batch_ok_async(&batch).await;
    });
}

pub fn show_reply_toast(app: &AppHandle, payload: ReplyToastPayload) {
    let ds = current_desktop_settings();
    if !ds.reply_toast_enabled || is_main_window_visible_on_screen(app) {
        return;
    }
    let gen = REPLY_TOAST_GEN.fetch_add(1, Ordering::SeqCst) + 1;
    if let Ok(mut g) = ACTIVE_REPLY_TOAST.lock() {
        *g = Some(payload.clone());
    }

    let event_payload = serde_json::json!({
        "visible": true,
        "payload": payload,
    });

    let Ok(win) = ensure_window(app, WindowKind::ReplyToast) else {
        return;
    };
    let _ = win.set_decorations(false);
    let _ = win.set_shadow(false);
    let _ = win.set_always_on_top(ds.overlays_always_on_top);
    let _ = win.set_skip_taskbar(true);
    let _ = win.set_size(LogicalSize::new(REPLY_TOAST_WIDTH, REPLY_TOAST_HEIGHT));

    let (work_area, scale) = resolve_target_monitor_work_area(app, &win);
    let frame = compute_hud_snap_frame(
        HudSnapPosition::TopRight,
        REPLY_TOAST_WIDTH,
        REPLY_TOAST_HEIGHT,
        work_area,
    );

    #[cfg(target_os = "linux")]
    {
        let app_gtk = app.clone();
        let win_gtk = win.clone();
        let transparency = ds.overlay_transparency;
        let always_on_top = ds.overlays_always_on_top;
        run_on_gtk_main(app, move || {
            configure_linux_overlay_gtk_window(&win_gtk, WindowKind::ReplyToast, transparency);
            init_linux_layer_shell_for_overlay(&win_gtk, WindowKind::ReplyToast, always_on_top);
            let layer_anchors =
                crate::linux_layer_shell::layer_shell_anchors_for_snap(HudSnapPosition::TopRight);
            let mon_pt = Some((
                (work_area.x + work_area.width / 2.0).round() as i32,
                (work_area.y + work_area.height / 2.0).round() as i32,
            ));
            if apply_linux_layer_shell_placement(&win_gtk, &layer_anchors, mon_pt) {
                show_linux_layer_shell_overlay(&win_gtk, false);
            } else {
                if std::env::var_os("HYPRLAND_INSTANCE_SIGNATURE").is_some_and(|v| !v.is_empty()) {
                    spawn_refresh_compositor_state();
                    spawn_hyprland_reply_toast_move(frame.x.round() as i32, frame.y.round() as i32);
                }
                apply_x11_pre_and_post_show_position(
                    &app_gtk,
                    &win_gtk,
                    frame.x,
                    frame.y,
                    scale,
                    Some("Dictator Reply"),
                );
            }
        });
    }

    #[cfg(not(target_os = "linux"))]
    {
        apply_platform_window_position(&win, frame.x, frame.y, scale);
        let _ = win.show();
    }

    let _ = app.emit_to(
        WindowKind::ReplyToast.label(),
        "dictator-liberated://reply-toast",
        &event_payload,
    );
    let app_bg = app.clone();
    tauri::async_runtime::spawn(async move {
        tokio::time::sleep(Duration::from_millis(250)).await;
        if REPLY_TOAST_GEN.load(Ordering::SeqCst) != gen {
            return;
        }
        let _ = app_bg.emit_to(
            WindowKind::ReplyToast.label(),
            "dictator-liberated://reply-toast",
            &event_payload,
        );
        tokio::time::sleep(Duration::from_secs(10)).await;
        if REPLY_TOAST_GEN.load(Ordering::SeqCst) == gen {
            hide_reply_toast(&app_bg);
        }
    });
}

pub fn hide_reply_toast(app: &AppHandle) {
    let gen = REPLY_TOAST_GEN.fetch_add(1, Ordering::SeqCst) + 1;
    if let Ok(mut g) = ACTIVE_REPLY_TOAST.lock() {
        *g = None;
    }
    let _ = app.emit_to(
        WindowKind::ReplyToast.label(),
        "dictator-liberated://reply-toast",
        serde_json::json!({ "visible": false }),
    );
    let app_clone = app.clone();
    tauri::async_runtime::spawn(async move {
        tokio::time::sleep(Duration::from_millis(220)).await;
        if REPLY_TOAST_GEN.load(Ordering::SeqCst) == gen {
            if let Some(win) = app_clone.get_webview_window(WindowKind::ReplyToast.label()) {
                let _ = win.hide();
            }
        }
    });
}

pub fn show_permission_guide(app: &AppHandle) {
    let ds = current_desktop_settings();
    let Ok(win) = ensure_window(app, WindowKind::PermissionGuide) else {
        return;
    };
    let gen = PERMISSION_GUIDE_GEN.fetch_add(1, Ordering::SeqCst) + 1;
    let _ = win.set_decorations(false);
    let _ = win.set_shadow(false);
    let _ = win.set_always_on_top(ds.overlays_always_on_top);
    let _ = win.set_skip_taskbar(true);
    let _ = win.set_focusable(false);
    let _ = win.set_size(LogicalSize::new(
        PERMISSION_GUIDE_WIDTH,
        PERMISSION_GUIDE_HEIGHT,
    ));

    let (work_area, scale) = resolve_target_monitor_work_area(app, &win);
    let frame = compute_permission_guide_frame(
        None,
        PERMISSION_GUIDE_WIDTH,
        PERMISSION_GUIDE_HEIGHT,
        work_area,
    );

    #[cfg(target_os = "linux")]
    {
        let app_gtk = app.clone();
        let win_gtk = win.clone();
        let transparency = ds.overlay_transparency;
        let always_on_top = ds.overlays_always_on_top;
        run_on_gtk_main(app, move || {
            configure_linux_overlay_gtk_window(&win_gtk, WindowKind::PermissionGuide, transparency);
            init_linux_layer_shell_for_overlay(
                &win_gtk,
                WindowKind::PermissionGuide,
                always_on_top,
            );
            let anchors = crate::linux_layer_shell::LayerShellAnchors {
                top: false,
                bottom: true,
                left: false,
                right: true,
                margin_top: 0,
                margin_bottom: crate::linux_layer_shell::LAYER_SHELL_GUIDE_MARGIN_PX,
                margin_left: 0,
                margin_right: crate::linux_layer_shell::LAYER_SHELL_GUIDE_MARGIN_PX,
            };
            let mon_pt = Some((
                (work_area.x + work_area.width / 2.0).round() as i32,
                (work_area.y + work_area.height / 2.0).round() as i32,
            ));
            if apply_linux_layer_shell_placement(&win_gtk, &anchors, mon_pt) {
                show_linux_layer_shell_overlay(&win_gtk, false);
            } else {
                apply_x11_pre_and_post_show_position(
                    &app_gtk,
                    &win_gtk,
                    frame.x,
                    frame.y,
                    scale,
                    Some("Dictator Permission Assistant"),
                );
            }
        });
    }

    #[cfg(not(target_os = "linux"))]
    {
        apply_platform_window_position(&win, frame.x, frame.y, scale);
        let _ = win.show();
    }

    let payload = serde_json::json!({ "visible": true });
    let _ = app.emit_to(
        WindowKind::PermissionGuide.label(),
        "dictator-liberated://permission-guide-visibility",
        &payload,
    );
    let app_reemit = app.clone();
    tauri::async_runtime::spawn(async move {
        tokio::time::sleep(Duration::from_millis(250)).await;
        if PERMISSION_GUIDE_GEN.load(Ordering::SeqCst) == gen {
            let _ = app_reemit.emit_to(
                WindowKind::PermissionGuide.label(),
                "dictator-liberated://permission-guide-visibility",
                &payload,
            );
        }
    });
}

#[allow(dead_code)]
pub fn hide_permission_guide(app: &AppHandle) {
    let gen = PERMISSION_GUIDE_GEN.fetch_add(1, Ordering::SeqCst) + 1;
    let _ = app.emit_to(
        WindowKind::PermissionGuide.label(),
        "dictator-liberated://permission-guide-visibility",
        serde_json::json!({ "visible": false }),
    );
    let app_clone = app.clone();
    tauri::async_runtime::spawn(async move {
        tokio::time::sleep(Duration::from_millis(160)).await;
        if PERMISSION_GUIDE_GEN.load(Ordering::SeqCst) == gen {
            if let Some(win) = app_clone.get_webview_window(WindowKind::PermissionGuide.label()) {
                let _ = win.hide();
            }
        }
    });
}

pub fn open_detached_vm_window(app: &AppHandle) -> Result<(), String> {
    let win = ensure_window(app, WindowKind::VmDetached)?;
    set_window_icon(&win);
    let _ = win.show();
    focus_window_if_visible_and_unfocused(&win);
    Ok(())
}

pub fn close_detached_vm_window(app: &AppHandle) -> Result<(), String> {
    if let Some(win) = app.get_webview_window(WindowKind::VmDetached.label()) {
        let _ = win.set_fullscreen(false);
        let _ = win.hide();
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_all_five_primary_deep_link_targets_and_command_targets() {
        assert_eq!(parse_deep_link("dictator-liberated://home"), Ok(DeepLinkTarget::Home));
        assert_eq!(
            parse_deep_link("dictator-liberated://dictation"),
            Ok(DeepLinkTarget::Dictation)
        );
        assert_eq!(
            parse_deep_link("dictator-liberated://models"),
            Ok(DeepLinkTarget::Models)
        );
        assert_eq!(
            parse_deep_link("dictator-liberated://messaging"),
            Ok(DeepLinkTarget::Messaging)
        );
        assert_eq!(
            parse_deep_link("dictator-liberated://computer"),
            Ok(DeepLinkTarget::Computer { tab: None })
        );
        assert_eq!(
            parse_deep_link("dictator-liberated://computer/desktop"),
            Ok(DeepLinkTarget::Computer {
                tab: Some("desktop".to_string())
            })
        );

        assert_eq!(
            parse_deep_link("dictator-liberated://connect"),
            Ok(DeepLinkTarget::Connect)
        );
        assert_eq!(
            parse_deep_link("dictator-liberated://start"),
            Ok(DeepLinkTarget::Start)
        );
        assert_eq!(
            parse_deep_link("dictator-liberated://open/desktop"),
            Ok(DeepLinkTarget::OpenSection {
                section: "computer".into(),
                subtab: Some("desktop".into()),
            })
        );
        let preview = route_for_deep_link(parse_deep_link("dictator-liberated://preview/models").unwrap());
        assert_eq!(preview.section, "models");
        assert!(preview.side_effect_free);
        assert!(!preview.start_pairing);
        assert!(!preview.start_vm);

        assert_eq!(
            parse_deep_link("dictator-liberated://install/whisper"),
            Ok(DeepLinkTarget::InstallAddon {
                addon_id: "whisper".into()
            })
        );
        assert!(parse_deep_link("https://example.com").is_err());
    }

    #[test]
    fn enforces_login_launch_closed_window_policy() {
        // Incomplete setup -> always open main window even on autostart/tray_only
        assert!(should_open_main_window_on_launch(false, true, true));
        assert!(should_open_main_window_on_launch(false, false, false));

        // Complete setup + normal launch -> open main window
        assert!(should_open_main_window_on_launch(true, false, false));

        // Complete setup + tray_only OR login launch -> keep main window closed in tray
        assert!(!should_open_main_window_on_launch(true, true, false));
        assert!(!should_open_main_window_on_launch(true, false, true));
        assert!(!should_open_main_window_on_launch(true, true, true));

        assert!(is_login_launch_arg(&[
            "dictator-liberated-desktop".into(),
            "--autostart".into()
        ]));
        assert!(is_login_launch_arg(&[
            "dictator-liberated-desktop".into(),
            "--login-launch".into()
        ]));
        assert!(!is_login_launch_arg(&["dictator-liberated-desktop".into()]));
    }

    #[test]
    fn visibility_gated_timers_pause_when_hidden_or_occluded() {
        let mut state = VisibilityPollerState {
            main_visible: true,
            main_occluded: false,
            active_section: "computer".into(),
            active_subtab: Some("overview".into()),
            setup_progress_active: true,
            ..Default::default()
        };

        let visible_timers = state.evaluate_timers();
        assert!(visible_timers.window_effectively_visible);
        assert_eq!(visible_timers.adaptive_refresh_ms, ADAPTIVE_FAST_POLL_MS);
        assert!(visible_timers.computer_stats_5s_active);
        assert_eq!(
            visible_timers.bot_scan_interval_ms,
            Some(BOT_SCAN_VISIBLE_MS)
        );

        // Occluding window pauses 1s/5s/1.5s timers and slows adaptive refresh to 10s when idle
        state.main_occluded = true;
        let occluded_timers = state.evaluate_timers();
        assert!(!occluded_timers.window_effectively_visible);
        assert_eq!(occluded_timers.adaptive_refresh_ms, ADAPTIVE_SLOW_POLL_MS);
        assert!(!occluded_timers.computer_stats_5s_active);
        assert!(!occluded_timers.setup_ticker_1s_active);
        assert!(!occluded_timers.activity_tailer_1500ms_active);
        assert_eq!(
            occluded_timers.bot_scan_interval_ms,
            Some(BOT_SCAN_HIDDEN_MS)
        );

        // Hiding window also pauses 1.5s log tailers
        state.main_occluded = false;
        state.main_visible = false;
        state.active_section = "messaging".into();
        state.active_subtab = Some("activity-log".into());
        let hidden_timers = state.evaluate_timers();
        assert!(!hidden_timers.activity_tailer_1500ms_active);

        state.main_visible = true;
        let visible_log_timers = state.evaluate_timers();
        assert!(visible_log_timers.activity_tailer_1500ms_active);
    }

    #[test]
    fn navigation_history_caps_at_20_entries_and_pops_cleanly() {
        let mut hist = NavigationHistory::new("home");
        for i in 1..=25 {
            hist.push(format!("sec-{i}"), None, None);
        }
        assert_eq!(hist.entries().len(), MAX_NAVIGATION_HISTORY);
        assert_eq!(hist.current().map(|e| e.section.as_str()), Some("sec-25"));
        let prev = hist.go_back().unwrap();
        assert_eq!(prev.section, "sec-24");
    }

    #[test]
    fn tray_popover_and_hud_frames_clamp_within_work_area() {
        let work = WindowRect {
            x: 0.0,
            y: 28.0,
            width: 1920.0,
            height: 1052.0,
        };
        let pop = compute_tray_popover_frame(1915.0, 20.0, 360.0, 460.0, work);
        assert!(pop.x + pop.width <= work.x + work.width);
        assert!(pop.y >= work.y);

        let hud = compute_hud_frame(
            HudPosition::Top,
            HudPlacement::BelowTopBar,
            440.0,
            120.0,
            WindowRect {
                x: 0.0,
                y: 0.0,
                width: 1920.0,
                height: 1080.0,
            },
            work,
        );
        assert_eq!(hud.x, (1920.0 - 440.0) / 2.0);
        assert_eq!(hud.y, 40.0);
    }

    #[test]
    fn hidden_dictation_hud_defers_click_through_until_visible() {
        assert!(!should_apply_click_through_now(
            WindowKind::DictationHud,
            true,
            false
        ));
        assert!(should_apply_click_through_now(
            WindowKind::DictationHud,
            true,
            true
        ));
        assert!(should_apply_click_through_now(
            WindowKind::DictationHud,
            false,
            false
        ));
        assert!(!should_apply_click_through_now(
            WindowKind::Main,
            true,
            true
        ));
        assert!(!should_invoke_native_window_set_theme());
    }

    #[test]
    fn embedded_app_icon_decodes_cleanly() {
        assert_eq!(&EMBEDDED_APP_ICON_PNG[..8], b"\x89PNG\r\n\x1a\n");
        let img = tauri::image::Image::new(EMBEDDED_APP_ICON_RGBA_128, 128, 128);
        assert_eq!(img.width(), 128);
        assert_eq!(img.height(), 128);
        assert_eq!(EMBEDDED_APP_ICON_RGBA_128.len(), 128 * 128 * 4);
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn linux_hicolor_icon_installer_writes_all_sizes_idempotently() {
        let unique = format!(
            "dictator-liberated-hicolor-test-{}",
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap_or_default()
                .as_nanos()
        );
        let dir = std::env::temp_dir().join(unique);
        install_linux_hicolor_icons_to(&dir);
        for size in ["32x32", "128x128", "256x256"] {
            for name in ["dictator-liberated-desktop.png", "app.dictator-liberated.desktop.png"] {
                let path = dir.join("icons/hicolor").join(size).join("apps").join(name);
                assert!(path.is_file(), "missing {}", path.display());
            }
        }
        install_linux_hicolor_icons_to(&dir);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn hud_snap_frame_positions_all_nine_grid_anchors_accurately() {
        let work = WindowRect {
            x: 100.0,
            y: 50.0,
            width: 1920.0,
            height: 1080.0,
        };
        let w = 580.0;
        let h = 224.0;

        let tl = compute_hud_snap_frame(HudSnapPosition::TopLeft, w, h, work);
        assert_eq!((tl.x, tl.y), (128.0, 78.0));

        let tc = compute_hud_snap_frame(HudSnapPosition::TopCenter, w, h, work);
        assert_eq!((tc.x, tc.y), (100.0 + (1920.0 - w) / 2.0, 78.0));

        let tr = compute_hud_snap_frame(HudSnapPosition::TopRight, w, h, work);
        assert_eq!((tr.x, tr.y), (100.0 + 1920.0 - w - 28.0, 78.0));

        let cl = compute_hud_snap_frame(HudSnapPosition::CenterLeft, w, h, work);
        assert_eq!((cl.x, cl.y), (128.0, 50.0 + (1080.0 - h) / 2.0));

        let c = compute_hud_snap_frame(HudSnapPosition::Center, w, h, work);
        assert_eq!(
            (c.x, c.y),
            (100.0 + (1920.0 - w) / 2.0, 50.0 + (1080.0 - h) / 2.0)
        );

        let cr = compute_hud_snap_frame(HudSnapPosition::CenterRight, w, h, work);
        assert_eq!(
            (cr.x, cr.y),
            (100.0 + 1920.0 - w - 28.0, 50.0 + (1080.0 - h) / 2.0)
        );

        let bl = compute_hud_snap_frame(HudSnapPosition::BottomLeft, w, h, work);
        assert_eq!((bl.x, bl.y), (128.0, 50.0 + 1080.0 - h - 28.0));

        let bc = compute_hud_snap_frame(HudSnapPosition::BottomCenter, w, h, work);
        assert_eq!(
            (bc.x, bc.y),
            (100.0 + (1920.0 - w) / 2.0, 50.0 + 1080.0 - h - 28.0)
        );

        let br = compute_hud_snap_frame(HudSnapPosition::BottomRight, w, h, work);
        assert_eq!(
            (br.x, br.y),
            (100.0 + 1920.0 - w - 28.0, 50.0 + 1080.0 - h - 28.0)
        );
    }

    #[test]
    fn confirm_overlay_is_interactive_always_on_top_and_clamped() {
        assert_eq!(WindowKind::ConfirmOverlay.label(), "confirm_overlay");
        assert!(WindowKind::ConfirmOverlay.is_always_on_top());
        assert!(!WindowKind::ConfirmOverlay.is_click_through_default());
        let work = WindowRect {
            x: 0.0,
            y: 0.0,
            width: 1920.0,
            height: 1080.0,
        };
        let frame = compute_hud_snap_frame(HudSnapPosition::BottomCenter, 480.0, 416.0, work);
        assert_eq!(frame.x, (1920.0 - 480.0) / 2.0);
        assert_eq!(frame.y, 1080.0 - 416.0 - 28.0);
    }

    #[test]
    fn capabilities_include_all_window_kinds() {
        let raw = include_str!("../capabilities/default.json");
        let parsed: serde_json::Value = serde_json::from_str(raw).expect("valid default.json");
        let windows = parsed["windows"].as_array().expect("windows array");
        let labels: Vec<&str> = windows.iter().filter_map(|v| v.as_str()).collect();
        for kind in WindowKind::ALL {
            assert!(
                labels.contains(&kind.label()),
                "capabilities/default.json missing window '{}'",
                kind.label()
            );
        }
    }

    #[test]
    fn visibility_poller_normalizes_screen_prefixed_slugs_and_subtabs() {
        let state_comp = VisibilityPollerState {
            main_visible: true,
            main_occluded: false,
            active_section: "screen-computer".into(),
            active_subtab: Some("running-stats".into()),
            ..Default::default()
        };
        let t_comp = state_comp.evaluate_timers();
        assert!(t_comp.computer_stats_5s_active);
        assert!(!t_comp.activity_tailer_1500ms_active);

        let state_msg = VisibilityPollerState {
            main_visible: true,
            main_occluded: false,
            active_section: "screen-messaging".into(),
            active_subtab: Some("activity-log".into()),
            ..Default::default()
        };
        let t_msg = state_msg.evaluate_timers();
        assert!(t_msg.activity_tailer_1500ms_active);

        let state_upd = VisibilityPollerState {
            main_visible: true,
            main_occluded: false,
            active_section: "screen-updates".into(),
            has_update_check_timestamp: true,
            ..Default::default()
        };
        assert!(state_upd.evaluate_timers().setup_ticker_1s_active);

        let state_diag = VisibilityPollerState {
            main_visible: true,
            main_occluded: false,
            active_section: "diagnostics".into(),
            has_update_check_timestamp: true,
            ..Default::default()
        };
        assert!(state_diag.evaluate_timers().setup_ticker_1s_active);
    }

    #[test]
    fn permission_guide_frame_and_work_area_offset_clamp_accurately() {
        let work = WindowRect {
            x: 0.0,
            y: 40.0,
            width: 1920.0,
            height: 992.0,
        };
        let guide = compute_permission_guide_frame(None, 360.0, 340.0, work);
        assert_eq!(guide.x, 1920.0 - 360.0 - 16.0);
        assert_eq!(guide.y, 40.0 + 992.0 - 340.0 - 16.0);
    }

    #[test]
    fn linux_overlay_shape_mode_transitions_cleanly_between_solid_and_transparent() {
        assert!(!should_shape_linux_overlay(true, OverlayTransparencyMode::Auto));
        assert!(!should_shape_linux_overlay(
            true,
            OverlayTransparencyMode::Transparent
        ));
        assert!(should_shape_linux_overlay(
            true,
            OverlayTransparencyMode::Solid
        ));
        assert!(should_shape_linux_overlay(
            false,
            OverlayTransparencyMode::Auto
        ));
        assert!(should_shape_linux_overlay(
            false,
            OverlayTransparencyMode::Transparent
        ));
        assert!(should_shape_linux_overlay(
            false,
            OverlayTransparencyMode::Solid
        ));
    }

    #[test]
    fn main_window_size_clamps_within_1280x752_work_area() {
        let win11_vm_work_area = WindowRect {
            x: 0.0,
            y: 0.0,
            width: 1280.0,
            height: 752.0,
        };
        let (w, h) = compute_clamped_main_window_size(win11_vm_work_area);
        assert_eq!(w, 1120.0);
        assert_eq!(h, 700.0);
        assert!(h + 36.0 <= win11_vm_work_area.height);

        let large_monitor = WindowRect {
            x: 0.0,
            y: 0.0,
            width: 1920.0,
            height: 1032.0,
        };
        assert_eq!(
            compute_clamped_main_window_size(large_monitor),
            (1120.0, 760.0)
        );
    }
}

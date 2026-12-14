use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use dictator_liberated_core::dictation::hud_state::HudPhase;
use dictator_liberated_core::vm::VmPhase;
use dictator_liberated_platform_common::{PlatformServices, TrayVisualState};
use serde::{Deserialize, Serialize};
use tauri::{AppHandle, Manager};

use crate::commands::AppBackendState;
use crate::windows::{hide_tray_popover, show_main_window, show_tray_popover_at, WindowKind};

const TRAY_ICON_ACTIVE_RGBA: &[u8] = include_bytes!("../icons/tray-active.rgba");
const TRAY_ICON_DIMMED_RGBA: &[u8] = include_bytes!("../icons/tray-dimmed.rgba");
const TRAY_ICON_RECORDING_RGBA: &[u8] = include_bytes!("../icons/tray-recording.rgba");
const TRAY_ICON_ATTENTION_RGBA: &[u8] = include_bytes!("../icons/tray-attention.rgba");
const TRAY_ICON_UPDATE_RGBA: &[u8] = include_bytes!("../icons/tray-update.rgba");

#[cfg(not(target_os = "linux"))]
struct TrayMenuHandles {
    status_header: tauri::menu::MenuItem<tauri::Wry>,
    toggle_agent: tauri::menu::MenuItem<tauri::Wry>,
}

fn tray_icon_bytes_for_visual_state(state: TrayVisualState) -> &'static [u8] {
    match state {
        TrayVisualState::Active => TRAY_ICON_ACTIVE_RGBA,
        TrayVisualState::Dimmed | TrayVisualState::Hidden => TRAY_ICON_DIMMED_RGBA,
        TrayVisualState::Recording => TRAY_ICON_RECORDING_RGBA,
        TrayVisualState::Attention => TRAY_ICON_ATTENTION_RGBA,
        TrayVisualState::Hop => TRAY_ICON_UPDATE_RGBA,
    }
}

#[cfg(any(not(target_os = "linux"), test))]
fn tray_icon_for_visual_state(state: TrayVisualState) -> Option<tauri::image::Image<'static>> {
    Some(tauri::image::Image::new(
        tray_icon_bytes_for_visual_state(state),
        64,
        64,
    ))
}

fn status_label_for_agent_state(state: TrayAgentState) -> &'static str {
    match state {
        TrayAgentState::Stopped => "Dictator — Stopped",
        TrayAgentState::Booting => "Dictator — Starting Agent…",
        TrayAgentState::Running => "Dictator — Running",
        TrayAgentState::Attention => "Dictator — Needs Attention",
        TrayAgentState::UpdateReady => "Dictator — Update Available",
        TrayAgentState::Error => "Dictator — Error",
        TrayAgentState::DictationRecording => "Dictator — Dictating",
        TrayAgentState::DictationActive => "Dictator — Processing Voice",
    }
}

fn agent_action_label_for_state(state: TrayAgentState) -> &'static str {
    match state {
        TrayAgentState::Running
        | TrayAgentState::Booting
        | TrayAgentState::UpdateReady
        | TrayAgentState::DictationRecording
        | TrayAgentState::DictationActive => "Stop Agent",
        TrayAgentState::Stopped | TrayAgentState::Attention | TrayAgentState::Error => "Start Agent",
    }
}

#[cfg_attr(target_os = "linux", allow(dead_code))]
pub const TRAY_ID: &str = "dictator-liberated-tray";
pub const TRAY_REOPEN_GUARD_MS: u64 = 300;
#[allow(dead_code)]
pub const TRAY_SESSION_FALLBACK_MS: u64 = 200;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum TrayAgentState {
    Stopped,
    Booting,
    Running,
    Attention,
    UpdateReady,
    Error,
    DictationRecording,
    DictationActive,
}

impl TrayAgentState {
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Stopped => "stopped",
            Self::Booting => "booting",
            Self::Running => "running",
            Self::Attention => "attention",
            Self::UpdateReady => "update-ready",
            Self::Error => "error",
            Self::DictationRecording => "dictation-recording",
            Self::DictationActive => "dictation-active",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub enum TrayAttentionLevel {
    PendingSecretRequest = 1,
    BotFatherTransportHealth = 2,
    ProviderPlanEnded = 3,
    VmFailedOrIncident = 4,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TrayAttentionItem {
    pub level: TrayAttentionLevel,
    pub priority: u8,
    pub target_section: String,
    pub target_anchor: Option<String>,
    pub summary: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TrayAttentionInput {
    pub pending_secret_requests: usize,
    pub bot_enabled: bool,
    pub bot_token_present: bool,
    pub bot_paired: bool,
    pub bot_polling_phase: dictator_liberated_telegram::PollingPhase,
    pub bot_conflict_409_count_3h: u32,
    pub bot_last_error: Option<String>,
    pub provider_configured: bool,
    pub vm_phase: VmPhase,
    pub unresolved_incidents: usize,
}

/// Evaluates the 4-level tray attention priority (Section 13.2.1):
/// 1. Pending secret requests awaiting user entry -> Secrets (`requests`)
/// 2. `BotFatherTransport` health in v1 (missing token, failed polling, or 409 conflicts) -> Home / Messaging
/// 3. Missing/ended AI provider credential -> Models
/// 4. VM Failed or unresolved incidents -> Home
#[must_use]
pub fn evaluate_attention_priority(input: &TrayAttentionInput) -> Option<TrayAttentionItem> {
    if input.pending_secret_requests > 0 {
        return Some(TrayAttentionItem {
            level: TrayAttentionLevel::PendingSecretRequest,
            priority: 1,
            target_section: "secrets".into(),
            target_anchor: Some("requests".into()),
            summary: format!(
                "{} secret request(s) awaiting user entry",
                input.pending_secret_requests
            ),
        });
    }

    if input.bot_enabled {
        let bot_unhealthy = !input.bot_token_present
            || input.bot_polling_phase == dictator_liberated_telegram::PollingPhase::Failed
            || input.bot_conflict_409_count_3h > 0
            || input.bot_last_error.is_some();
        if bot_unhealthy {
            let reason = if !input.bot_token_present {
                "BotFather token not configured".to_string()
            } else if input.bot_polling_phase == dictator_liberated_telegram::PollingPhase::Failed {
                input
                    .bot_last_error
                    .clone()
                    .unwrap_or_else(|| "BotFather polling failed".to_string())
            } else if input.bot_conflict_409_count_3h > 0 {
                format!(
                    "BotFather polling conflict ({} HTTP 409 in last 3h)",
                    input.bot_conflict_409_count_3h
                )
            } else {
                input
                    .bot_last_error
                    .clone()
                    .unwrap_or_else(|| "BotFather transport requires attention".to_string())
            };
            return Some(TrayAttentionItem {
                level: TrayAttentionLevel::BotFatherTransportHealth,
                priority: 2,
                target_section: "messaging".into(),
                target_anchor: Some("botfather-health".into()),
                summary: reason,
            });
        }
    }

    if !input.provider_configured {
        return Some(TrayAttentionItem {
            level: TrayAttentionLevel::ProviderPlanEnded,
            priority: 3,
            target_section: "models".into(),
            target_anchor: Some("accounts".into()),
            summary: "No active AI provider credential configured".into(),
        });
    }

    if input.vm_phase == VmPhase::Failed || input.unresolved_incidents > 0 {
        let summary = if input.vm_phase == VmPhase::Failed {
            "Agent VM failed and requires attention".into()
        } else {
            format!("{} unresolved incident(s)", input.unresolved_incidents)
        };
        return Some(TrayAttentionItem {
            level: TrayAttentionLevel::VmFailedOrIncident,
            priority: 4,
            target_section: "home".into(),
            target_anchor: Some("incidents".into()),
            summary,
        });
    }

    None
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TrayPresentation {
    pub agent_state: TrayAgentState,
    pub visual_state: TrayVisualState,
    pub tooltip: String,
    pub a11y_label: String,
    pub animate_motion: bool,
    pub attention: Option<TrayAttentionItem>,
}

/// Computes the tray icon state, tooltip, accessibility label, and Reduce Motion flag.
#[must_use]
pub fn resolve_tray_presentation(
    hud_phase: HudPhase,
    vm_phase: VmPhase,
    app_update_ready: bool,
    reduce_motion: bool,
    attention_input: &TrayAttentionInput,
) -> TrayPresentation {
    let attention = evaluate_attention_priority(attention_input);

    if matches!(
        hud_phase,
        HudPhase::Armed | HudPhase::Listening | HudPhase::Transcribing
    ) {
        return TrayPresentation {
            agent_state: TrayAgentState::DictationRecording,
            visual_state: TrayVisualState::Recording,
            tooltip: "Dictator — Dictation recording".into(),
            a11y_label: "Dictator Dictation recording".into(),
            animate_motion: !reduce_motion,
            attention,
        };
    }

    if matches!(hud_phase, HudPhase::Cleanup | HudPhase::Insertion) {
        return TrayPresentation {
            agent_state: TrayAgentState::DictationActive,
            visual_state: TrayVisualState::Active,
            tooltip: "Dictator — Processing dictation".into(),
            a11y_label: "Dictator Processing dictation".into(),
            animate_motion: !reduce_motion,
            attention,
        };
    }

    if app_update_ready {
        return TrayPresentation {
            agent_state: TrayAgentState::UpdateReady,
            visual_state: TrayVisualState::Hop,
            tooltip: "Dictator — App update ready to install".into(),
            a11y_label: "Dictator App update ready".into(),
            animate_motion: !reduce_motion,
            attention,
        };
    }

    if vm_phase == VmPhase::Failed {
        return TrayPresentation {
            agent_state: TrayAgentState::Error,
            visual_state: TrayVisualState::Attention,
            tooltip: "Dictator — VM error".into(),
            a11y_label: "Dictator VM error".into(),
            animate_motion: false,
            attention,
        };
    }

    if matches!(
        vm_phase,
        VmPhase::Provisioning | VmPhase::InstallingPlugin | VmPhase::Starting
    ) {
        let phase_label = match vm_phase {
            VmPhase::Provisioning => "Provisioning VM",
            VmPhase::InstallingPlugin => "Installing plugin",
            VmPhase::Starting => "Starting VM",
            _ => "Busy",
        };
        return TrayPresentation {
            agent_state: TrayAgentState::Booting,
            visual_state: TrayVisualState::Active,
            tooltip: format!("Dictator — {phase_label}"),
            a11y_label: format!("Dictator {phase_label}"),
            animate_motion: !reduce_motion,
            attention,
        };
    }

    if let Some(att) = &attention {
        return TrayPresentation {
            agent_state: TrayAgentState::Attention,
            visual_state: TrayVisualState::Attention,
            tooltip: format!("Dictator — {}", att.summary),
            a11y_label: format!("Dictator attention: {}", att.summary),
            animate_motion: false,
            attention,
        };
    }

    match vm_phase {
        VmPhase::Ready => TrayPresentation {
            agent_state: TrayAgentState::Running,
            visual_state: TrayVisualState::Active,
            tooltip: "Dictator — Ready".into(),
            a11y_label: "Dictator Ready".into(),
            animate_motion: false,
            attention: None,
        },
        VmPhase::Stopped | VmPhase::NotProvisioned => TrayPresentation {
            agent_state: TrayAgentState::Stopped,
            visual_state: TrayVisualState::Dimmed,
            tooltip: if vm_phase == VmPhase::NotProvisioned {
                "Dictator — Setup incomplete".into()
            } else {
                "Dictator — Stopped".into()
            },
            a11y_label: "Dictator Stopped".into(),
            animate_motion: false,
            attention: None,
        },
        _ => TrayPresentation {
            agent_state: TrayAgentState::Stopped,
            visual_state: TrayVisualState::Dimmed,
            tooltip: "Dictator".into(),
            a11y_label: "Dictator".into(),
            animate_motion: false,
            attention: None,
        },
    }
}

/// Guards tray popover reopen within 300ms of dismissal (Section 13.2.1).
#[derive(Debug, Default)]
pub struct TrayClickDebouncer {
    last_dismissed_at: Option<Instant>,
}

impl TrayClickDebouncer {
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    pub fn mark_dismissed(&mut self, now: Instant) {
        self.last_dismissed_at = Some(now);
    }

    #[must_use]
    pub fn can_open(&self, now: Instant) -> bool {
        match self.last_dismissed_at {
            None => true,
            Some(prev) => now.duration_since(prev) >= Duration::from_millis(TRAY_REOPEN_GUARD_MS),
        }
    }
}

fn dispatch_tray_menu_action(app: &AppHandle, action_id: &str) {
    match action_id {
        "open_main" => show_main_window(app),
        "toggle_popover" => toggle_popover_internal(app, None),
        "toggle_agent" => {
            let handle = app.clone();
            tauri::async_runtime::spawn(async move {
                let state = handle.state::<Arc<AppBackendState>>().inner().clone();
                let _ = state.toggle_agent_from_tray(&handle).await;
            });
        }
        "check_updates" => {
            show_main_window(app);
            let handle = app.clone();
            tauri::async_runtime::spawn(async move {
                let state = handle.state::<Arc<AppBackendState>>().inner().clone();
                let _ = state
                    .open_settings_target_inner("screen-updates".to_string(), None, None)
                    .await;
                state.emit_snapshot(Some(&handle)).await;
                let _ = state.check_updates_inner().await;
                state.emit_snapshot(Some(&handle)).await;
            });
        }
        "quit_app" => app.exit(0),
        _ => {}
    }
}

fn handle_tray_left_click(
    app: &AppHandle,
    debouncer: &Arc<Mutex<TrayClickDebouncer>>,
    anchor: Option<tauri::PhysicalPosition<i32>>,
) {
    let is_visible = app
        .get_webview_window(WindowKind::TrayPopover.label())
        .and_then(|w| w.is_visible().ok())
        .unwrap_or(false);

    if is_visible {
        hide_tray_popover(app);
        if let Ok(mut guard) = debouncer.lock() {
            guard.mark_dismissed(Instant::now());
        }
    } else {
        let allow = debouncer
            .lock()
            .map(|g| g.can_open(Instant::now()))
            .unwrap_or(true);
        if allow {
            show_tray_popover_at(app, anchor);
        }
    }
}

fn toggle_popover_internal(app: &AppHandle, pos: Option<tauri::PhysicalPosition<i32>>) {
    let is_visible = app
        .get_webview_window(WindowKind::TrayPopover.label())
        .and_then(|w| w.is_visible().ok())
        .unwrap_or(false);
    if is_visible {
        hide_tray_popover(app);
    } else {
        show_tray_popover_at(app, pos);
    }
}

#[cfg(target_os = "linux")]
mod linux_tray {
    use super::*;
    use std::collections::HashMap;
    use std::ffi::{c_char, c_int, c_void, CString};
    use std::sync::OnceLock;

    use glib::translate::ToGlibPtr;
    use gtk::prelude::{GtkMenuItemExt, MenuShellExt, WidgetExt};
    use libloading::{Library, Symbol};
    use zbus::object_server::SignalEmitter;
    use zbus::zvariant::{OwnedObjectPath, OwnedValue, Value};
    use zbus::{Connection, Proxy};

    pub type SniPixmap = (i32, i32, Vec<u8>);
    pub type SniToolTip = (String, Vec<SniPixmap>, String, String);
    pub type DbusMenuLayoutItem = (i32, HashMap<String, OwnedValue>, Vec<OwnedValue>);

    #[derive(Clone)]
    struct SharedTrayVisual {
        visual_state: TrayVisualState,
        agent_state: TrayAgentState,
        tooltip: String,
        revision: u32,
    }

    pub fn rgba_to_argb_pixmap(rgba: &[u8]) -> SniPixmap {
        let mut argb = Vec::with_capacity(rgba.len());
        for px in rgba.chunks_exact(4) {
            argb.push(px[3]);
            argb.push(px[0]);
            argb.push(px[1]);
            argb.push(px[2]);
        }
        (64, 64, argb)
    }

    struct StatusNotifierItemService {
        app: AppHandle,
        debouncer: Arc<Mutex<TrayClickDebouncer>>,
        shared: Arc<Mutex<SharedTrayVisual>>,
    }

    #[zbus::interface(name = "org.kde.StatusNotifierItem")]
    impl StatusNotifierItemService {
        #[zbus(property)]
        async fn category(&self) -> &str {
            "ApplicationStatus"
        }

        #[zbus(property)]
        async fn id(&self) -> &str {
            "dictator-liberated-desktop"
        }

        #[zbus(property)]
        async fn title(&self) -> &str {
            "Dictator"
        }

        #[zbus(property)]
        async fn status(&self) -> &str {
            "Active"
        }

        #[zbus(property)]
        async fn icon_name(&self) -> &str {
            ""
        }

        #[zbus(property)]
        async fn icon_pixmap(&self) -> Vec<SniPixmap> {
            let st = self
                .shared
                .lock()
                .map(|g| g.visual_state)
                .unwrap_or(TrayVisualState::Dimmed);
            vec![rgba_to_argb_pixmap(tray_icon_bytes_for_visual_state(st))]
        }

        #[zbus(property)]
        async fn attention_icon_name(&self) -> &str {
            ""
        }

        #[zbus(property)]
        async fn overlay_icon_name(&self) -> &str {
            ""
        }

        #[zbus(property)]
        async fn tool_tip(&self) -> SniToolTip {
            let tip = self
                .shared
                .lock()
                .map(|g| g.tooltip.clone())
                .unwrap_or_else(|_| "Dictator".to_string());
            (String::new(), Vec::new(), tip, String::new())
        }

        #[zbus(property)]
        async fn item_is_menu(&self) -> bool {
            false
        }

        #[zbus(property)]
        async fn menu(&self) -> OwnedObjectPath {
            OwnedObjectPath::try_from("/MenuBar").expect("valid /MenuBar object path")
        }

        async fn activate(&self, x: i32, y: i32) {
            let anchor = (x > 0 || y > 0).then(|| tauri::PhysicalPosition::new(x, y));
            handle_tray_left_click(&self.app, &self.debouncer, anchor);
        }

        async fn secondary_activate(&self, x: i32, y: i32) {
            let anchor = (x > 0 || y > 0).then(|| tauri::PhysicalPosition::new(x, y));
            handle_tray_left_click(&self.app, &self.debouncer, anchor);
        }

        async fn context_menu(&self, _x: i32, _y: i32) {}

        async fn scroll(&self, _delta: i32, _orientation: &str) {}

        #[zbus(signal)]
        async fn new_title(emitter: &SignalEmitter<'_>) -> zbus::Result<()>;

        #[zbus(signal)]
        async fn new_icon(emitter: &SignalEmitter<'_>) -> zbus::Result<()>;

        #[zbus(signal)]
        async fn new_tool_tip(emitter: &SignalEmitter<'_>) -> zbus::Result<()>;

        #[zbus(signal)]
        async fn new_status(emitter: &SignalEmitter<'_>, status: &str) -> zbus::Result<()>;
    }

    struct DbusMenuService {
        app: AppHandle,
        shared: Arc<Mutex<SharedTrayVisual>>,
    }

    impl DbusMenuService {
        fn ov_str(s: &str) -> OwnedValue {
            OwnedValue::try_from(Value::from(s)).expect("valid string OwnedValue")
        }

        fn build_item_props(&self, id: i32) -> HashMap<String, OwnedValue> {
            let agent_state = self
                .shared
                .lock()
                .map(|g| g.agent_state)
                .unwrap_or(TrayAgentState::Stopped);
            let mut props = HashMap::new();
            match id {
                0 => {
                    props.insert("children-display".into(), Self::ov_str("submenu"));
                }
                1 => {
                    props.insert(
                        "label".into(),
                        Self::ov_str(status_label_for_agent_state(agent_state)),
                    );
                    props.insert("enabled".into(), OwnedValue::from(false));
                    props.insert("visible".into(), OwnedValue::from(true));
                }
                2 | 7 => {
                    props.insert("type".into(), Self::ov_str("separator"));
                    props.insert("visible".into(), OwnedValue::from(true));
                }
                3 => {
                    props.insert(
                        "label".into(),
                        Self::ov_str(agent_action_label_for_state(agent_state)),
                    );
                    props.insert("enabled".into(), OwnedValue::from(true));
                    props.insert("visible".into(), OwnedValue::from(true));
                }
                4 => {
                    props.insert("label".into(), Self::ov_str("Quick Status Popover"));
                    props.insert("enabled".into(), OwnedValue::from(true));
                    props.insert("visible".into(), OwnedValue::from(true));
                }
                5 => {
                    props.insert("label".into(), Self::ov_str("Open Dictator"));
                    props.insert("enabled".into(), OwnedValue::from(true));
                    props.insert("visible".into(), OwnedValue::from(true));
                }
                6 => {
                    props.insert("label".into(), Self::ov_str("Check for Updates"));
                    props.insert("enabled".into(), OwnedValue::from(true));
                    props.insert("visible".into(), OwnedValue::from(true));
                }
                8 => {
                    props.insert("label".into(), Self::ov_str("Quit Dictator"));
                    props.insert("enabled".into(), OwnedValue::from(true));
                    props.insert("visible".into(), OwnedValue::from(true));
                }
                _ => {}
            }
            props
        }

        fn child_ids_for(id: i32) -> &'static [i32] {
            if id == 0 {
                &[1, 2, 3, 4, 5, 6, 7, 8]
            } else {
                &[]
            }
        }

        fn build_layout_node(&self, id: i32, depth: i32) -> DbusMenuLayoutItem {
            let props = self.build_item_props(id);
            let mut children = Vec::new();
            if depth != 0 {
                let next_depth = if depth > 0 { depth - 1 } else { -1 };
                for &cid in Self::child_ids_for(id) {
                    let child_node = self.build_layout_node(cid, next_depth);
                    if let Ok(val) = OwnedValue::try_from(Value::from(child_node)) {
                        children.push(val);
                    }
                }
            }
            (id, props, children)
        }

        fn trigger_item(&self, id: i32) {
            let action = match id {
                3 => "toggle_agent",
                4 => "toggle_popover",
                5 => "open_main",
                6 => "check_updates",
                8 => "quit_app",
                _ => return,
            };
            dispatch_tray_menu_action(&self.app, action);
        }
    }

    #[zbus::interface(name = "com.canonical.dbusmenu")]
    impl DbusMenuService {
        #[zbus(property)]
        async fn version(&self) -> u32 {
            3
        }

        #[zbus(property)]
        async fn text_direction(&self) -> &str {
            "ltr"
        }

        #[zbus(property)]
        async fn status(&self) -> &str {
            "normal"
        }

        #[zbus(property)]
        async fn icon_theme_path(&self) -> Vec<String> {
            Vec::new()
        }

        async fn get_layout(
            &self,
            parent_id: i32,
            recursion_depth: i32,
            _property_names: Vec<String>,
        ) -> (u32, DbusMenuLayoutItem) {
            let rev = self.shared.lock().map(|g| g.revision).unwrap_or(1);
            let layout = self.build_layout_node(parent_id, recursion_depth);
            (rev, layout)
        }

        async fn get_group_properties(
            &self,
            ids: Vec<i32>,
            _property_names: Vec<String>,
        ) -> Vec<(i32, HashMap<String, OwnedValue>)> {
            let target_ids = if ids.is_empty() {
                vec![0, 1, 2, 3, 4, 5, 6, 7, 8]
            } else {
                ids
            };
            target_ids
                .into_iter()
                .map(|id| (id, self.build_item_props(id)))
                .collect()
        }

        async fn get_property(&self, id: i32, name: String) -> zbus::fdo::Result<OwnedValue> {
            self.build_item_props(id)
                .remove(&name)
                .ok_or_else(|| zbus::fdo::Error::InvalidArgs(format!("missing property {name}")))
        }

        async fn event(&self, id: i32, event_id: String, _data: OwnedValue, _timestamp: u32) {
            if event_id == "clicked" {
                self.trigger_item(id);
            }
        }

        async fn event_group(&self, events: Vec<(i32, String, OwnedValue, u32)>) -> Vec<i32> {
            for (id, event_id, _, _) in events {
                if event_id == "clicked" {
                    self.trigger_item(id);
                }
            }
            Vec::new()
        }

        async fn about_to_show(&self, _id: i32) -> bool {
            false
        }

        async fn about_to_show_group(&self, _ids: Vec<i32>) -> (Vec<i32>, Vec<i32>) {
            (Vec::new(), Vec::new())
        }

        #[zbus(signal)]
        async fn layout_updated(
            emitter: &SignalEmitter<'_>,
            revision: u32,
            parent: i32,
        ) -> zbus::Result<()>;
    }

    struct GtkStatusIconApi {
        _lib: Library,
        new_from_pixbuf: unsafe extern "C" fn(*mut c_void) -> *mut c_void,
        set_from_pixbuf: unsafe extern "C" fn(*mut c_void, *mut c_void),
        set_tooltip_text: unsafe extern "C" fn(*mut c_void, *const c_char),
        set_visible: unsafe extern "C" fn(*mut c_void, c_int),
        menu_popup_at_pointer: unsafe extern "C" fn(*mut c_void, *const c_void),
    }

    unsafe impl Send for GtkStatusIconApi {}
    unsafe impl Sync for GtkStatusIconApi {}

    fn load_gtk_status_icon_api() -> Option<&'static GtkStatusIconApi> {
        static API: OnceLock<Option<GtkStatusIconApi>> = OnceLock::new();
        API.get_or_init(|| {
            let lib = unsafe { Library::new("libgtk-3.so.0") }.ok()?;
            unsafe {
                let new_from_pixbuf: Symbol<'_, unsafe extern "C" fn(*mut c_void) -> *mut c_void> =
                    lib.get(b"gtk_status_icon_new_from_pixbuf\0").ok()?;
                let set_from_pixbuf: Symbol<'_, unsafe extern "C" fn(*mut c_void, *mut c_void)> =
                    lib.get(b"gtk_status_icon_set_from_pixbuf\0").ok()?;
                let set_tooltip_text: Symbol<
                    '_,
                    unsafe extern "C" fn(*mut c_void, *const c_char),
                > = lib.get(b"gtk_status_icon_set_tooltip_text\0").ok()?;
                let set_visible: Symbol<'_, unsafe extern "C" fn(*mut c_void, c_int)> =
                    lib.get(b"gtk_status_icon_set_visible\0").ok()?;
                let menu_popup_at_pointer: Symbol<
                    '_,
                    unsafe extern "C" fn(*mut c_void, *const c_void),
                > = lib.get(b"gtk_menu_popup_at_pointer\0").ok()?;

                Some(GtkStatusIconApi {
                    new_from_pixbuf: *new_from_pixbuf,
                    set_from_pixbuf: *set_from_pixbuf,
                    set_tooltip_text: *set_tooltip_text,
                    set_visible: *set_visible,
                    menu_popup_at_pointer: *menu_popup_at_pointer,
                    _lib: lib,
                })
            }
        })
        .as_ref()
    }

    pub(super) unsafe extern "C" fn drop_arc_closure_data<T>(
        data: *mut c_void,
        _closure: *mut glib::gobject_ffi::GClosure,
    ) {
        if !data.is_null() {
            unsafe {
                drop(Arc::from_raw(data as *const T));
            }
        }
    }

    fn run_on_gtk_main<F: FnOnce() + Send + 'static>(app: &AppHandle, f: F) {
        if glib::MainContext::default().is_owner() {
            f();
        } else {
            let _ = app.run_on_main_thread(f);
        }
    }

    thread_local! {
        static ACTIVE_GTK_TRAY_MENU: std::cell::RefCell<Option<gtk::Menu>> =
            const { std::cell::RefCell::new(None) };
    }

    struct X11StatusIconCallbackCtx {
        app: AppHandle,
        debouncer: Arc<Mutex<TrayClickDebouncer>>,
        shared: Arc<Mutex<SharedTrayVisual>>,
    }

    unsafe extern "C" fn on_gtk_status_icon_activate(
        _status_icon: *mut c_void,
        user_data: *mut c_void,
    ) {
        if user_data.is_null() {
            return;
        }
        let ctx = &*(user_data as *const X11StatusIconCallbackCtx);
        handle_tray_left_click(&ctx.app, &ctx.debouncer, None);
    }

    unsafe extern "C" fn on_gtk_status_icon_popup_menu(
        _status_icon: *mut c_void,
        _button: u32,
        _activate_time: u32,
        user_data: *mut c_void,
    ) {
        if user_data.is_null() {
            return;
        }
        let ctx = &*(user_data as *const X11StatusIconCallbackCtx);
        let Some(api) = load_gtk_status_icon_api() else {
            return;
        };
        let agent_state = ctx
            .shared
            .lock()
            .map(|g| g.agent_state)
            .unwrap_or(TrayAgentState::Stopped);

        let menu = gtk::Menu::new();
        let header = gtk::MenuItem::with_label(status_label_for_agent_state(agent_state));
        header.set_sensitive(false);
        menu.append(&header);
        menu.append(&gtk::SeparatorMenuItem::new());

        let toggle_agent = gtk::MenuItem::with_label(agent_action_label_for_state(agent_state));
        let app_ta = ctx.app.clone();
        toggle_agent.connect_activate(move |_| dispatch_tray_menu_action(&app_ta, "toggle_agent"));
        menu.append(&toggle_agent);

        let popover_item = gtk::MenuItem::with_label("Quick Status Popover");
        let app_pop = ctx.app.clone();
        popover_item
            .connect_activate(move |_| dispatch_tray_menu_action(&app_pop, "toggle_popover"));
        menu.append(&popover_item);

        let open_item = gtk::MenuItem::with_label("Open Dictator");
        let app_open = ctx.app.clone();
        open_item.connect_activate(move |_| dispatch_tray_menu_action(&app_open, "open_main"));
        menu.append(&open_item);

        let updates_item = gtk::MenuItem::with_label("Check for Updates");
        let app_upd = ctx.app.clone();
        updates_item
            .connect_activate(move |_| dispatch_tray_menu_action(&app_upd, "check_updates"));
        menu.append(&updates_item);

        menu.append(&gtk::SeparatorMenuItem::new());

        let quit_item = gtk::MenuItem::with_label("Quit Dictator");
        let app_quit = ctx.app.clone();
        quit_item.connect_activate(move |_| dispatch_tray_menu_action(&app_quit, "quit_app"));
        menu.append(&quit_item);

        menu.show_all();
        let menu_ptr: *mut c_void =
            ToGlibPtr::<*mut gtk::ffi::GtkMenu>::to_glib_none(&menu).0 as *mut c_void;
        ACTIVE_GTK_TRAY_MENU.with(|cell| {
            *cell.borrow_mut() = Some(menu);
        });
        (api.menu_popup_at_pointer)(menu_ptr, std::ptr::null());
    }

    fn rgba_to_pixbuf(rgba: &'static [u8]) -> Option<gdk_pixbuf::Pixbuf> {
        let bytes = glib::Bytes::from_static(rgba);
        Some(gdk_pixbuf::Pixbuf::from_bytes(
            &bytes,
            gdk_pixbuf::Colorspace::Rgb,
            true,
            8,
            64,
            64,
            64 * 4,
        ))
    }

    fn x11_system_tray_owner_exists() -> bool {
        if std::env::var_os("DISPLAY").is_none_or(|v| v.is_empty()) {
            return false;
        }
        let Ok((conn, screen_num)) = x11rb::connect(None) else {
            return false;
        };
        use x11rb::protocol::xproto::ConnectionExt;
        let atom_name = format!("_NET_SYSTEM_TRAY_S{screen_num}");
        let Ok(atom_cookie) = conn.intern_atom(false, atom_name.as_bytes()) else {
            return false;
        };
        let Ok(atom_reply) = atom_cookie.reply() else {
            return false;
        };
        let Ok(owner_cookie) = conn.get_selection_owner(atom_reply.atom) else {
            return false;
        };
        owner_cookie
            .reply()
            .map(|r| r.owner != x11rb::NONE)
            .unwrap_or(false)
    }

    struct X11GtkTrayHandle {
        icon_ptr: usize,
        activate_handler_id: std::ffi::c_ulong,
        popup_handler_id: std::ffi::c_ulong,
        ctx: Arc<X11StatusIconCallbackCtx>,
    }

    enum LinuxTrayBackend {
        Sni { conn: Connection },
        X11StatusIcon { handle: Arc<Mutex<Option<X11GtkTrayHandle>>> },
        None,
    }

    struct LinuxTrayController {
        backend: Mutex<LinuxTrayBackend>,
        shared: Arc<Mutex<SharedTrayVisual>>,
    }

    static LINUX_TRAY_CONTROLLER: OnceLock<Arc<LinuxTrayController>> = OnceLock::new();

    async fn try_start_sni(
        app: &AppHandle,
        debouncer: &Arc<Mutex<TrayClickDebouncer>>,
        shared: &Arc<Mutex<SharedTrayVisual>>,
    ) -> Option<Connection> {
        let conn = Connection::session().await.ok()?;
        let dbus_proxy = Proxy::new(
            &conn,
            "org.freedesktop.DBus",
            "/org/freedesktop/DBus",
            "org.freedesktop.DBus",
        )
        .await
        .ok()?;
        let has_watcher: bool = dbus_proxy
            .call("NameHasOwner", &("org.kde.StatusNotifierWatcher",))
            .await
            .unwrap_or(false);
        if !has_watcher {
            return None;
        }

        let service_name = format!("org.kde.StatusNotifierItem-{}-1", std::process::id());
        let sni_iface = StatusNotifierItemService {
            app: app.clone(),
            debouncer: Arc::clone(debouncer),
            shared: Arc::clone(shared),
        };
        let menu_iface = DbusMenuService {
            app: app.clone(),
            shared: Arc::clone(shared),
        };

        conn.object_server()
            .at("/StatusNotifierItem", sni_iface)
            .await
            .ok()?;
        conn.object_server()
            .at("/MenuBar", menu_iface)
            .await
            .ok()?;
        conn.request_name(service_name.as_str()).await.ok()?;

        let watcher = Proxy::new(
            &conn,
            "org.kde.StatusNotifierWatcher",
            "/StatusNotifierWatcher",
            "org.kde.StatusNotifierWatcher",
        )
        .await
        .ok()?;
        if watcher
            .call::<_, _, ()>("RegisterStatusNotifierItem", &(service_name.as_str(),))
            .await
            .is_err()
        {
            let _ = watcher
                .call::<_, _, ()>("RegisterStatusNotifierItem", &("/StatusNotifierItem",))
                .await;
        }
        Some(conn)
    }

    fn start_x11_gtk_status_icon(
        app: &AppHandle,
        debouncer: &Arc<Mutex<TrayClickDebouncer>>,
        shared: &Arc<Mutex<SharedTrayVisual>>,
    ) -> Arc<Mutex<Option<X11GtkTrayHandle>>> {
        let slot: Arc<Mutex<Option<X11GtkTrayHandle>>> = Arc::new(Mutex::new(None));
        let slot_bg = Arc::clone(&slot);
        let app_bg = app.clone();
        let debouncer_bg = Arc::clone(debouncer);
        let shared_bg = Arc::clone(shared);

        let _ = app.run_on_main_thread(move || {
            let Some(api) = load_gtk_status_icon_api() else {
                return;
            };
            let Some(pixbuf) = rgba_to_pixbuf(tray_icon_bytes_for_visual_state(TrayVisualState::Dimmed))
            else {
                return;
            };
            let pixbuf_ptr: *mut c_void =
                ToGlibPtr::<*mut gdk_pixbuf::ffi::GdkPixbuf>::to_glib_none(&pixbuf).0
                    as *mut c_void;
            // SAFETY: Invoked on GTK main thread with valid pixbuf.
            let icon_ptr = unsafe { (api.new_from_pixbuf)(pixbuf_ptr) };
            if icon_ptr.is_null() {
                return;
            }
            if let Ok(tip_c) = CString::new("Dictator") {
                unsafe { (api.set_tooltip_text)(icon_ptr, tip_c.as_ptr()) };
            }
            unsafe { (api.set_visible)(icon_ptr, 1) };

            let ctx = Arc::new(X11StatusIconCallbackCtx {
                app: app_bg,
                debouncer: debouncer_bg,
                shared: shared_bg,
            });
            let activate_data = Arc::into_raw(Arc::clone(&ctx)) as *mut c_void;
            let popup_data = Arc::into_raw(Arc::clone(&ctx)) as *mut c_void;

            let (activate_handler_id, popup_handler_id) = unsafe {
                let sig_act = c"activate";
                let act_id = glib::gobject_ffi::g_signal_connect_data(
                    icon_ptr as *mut glib::gobject_ffi::GObject,
                    sig_act.as_ptr(),
                    Some(std::mem::transmute::<*const (), unsafe extern "C" fn()>(
                        on_gtk_status_icon_activate as *const (),
                    )),
                    activate_data,
                    Some(drop_arc_closure_data::<X11StatusIconCallbackCtx>),
                    0,
                );
                let sig_pop = c"popup-menu";
                let pop_id = glib::gobject_ffi::g_signal_connect_data(
                    icon_ptr as *mut glib::gobject_ffi::GObject,
                    sig_pop.as_ptr(),
                    Some(std::mem::transmute::<*const (), unsafe extern "C" fn()>(
                        on_gtk_status_icon_popup_menu as *const (),
                    )),
                    popup_data,
                    Some(drop_arc_closure_data::<X11StatusIconCallbackCtx>),
                    0,
                );
                (act_id, pop_id)
            };

            if let Ok(mut guard) = slot_bg.lock() {
                *guard = Some(X11GtkTrayHandle {
                    icon_ptr: icon_ptr as usize,
                    activate_handler_id,
                    popup_handler_id,
                    ctx,
                });
            }
        });

        slot
    }

    pub fn setup_linux_tray(
        app: &AppHandle,
        debouncer: Arc<Mutex<TrayClickDebouncer>>,
    ) -> Result<(), String> {
        let shared = Arc::new(Mutex::new(SharedTrayVisual {
            visual_state: TrayVisualState::Dimmed,
            agent_state: TrayAgentState::Stopped,
            tooltip: "Dictator".to_string(),
            revision: 1,
        }));
        let ctrl = Arc::new(LinuxTrayController {
            backend: Mutex::new(LinuxTrayBackend::None),
            shared: Arc::clone(&shared),
        });
        let _ = LINUX_TRAY_CONTROLLER.set(Arc::clone(&ctrl));

        let app_clone = app.clone();
        tauri::async_runtime::spawn(async move {
            let mut host_available = false;
            if let Some(conn) = try_start_sni(&app_clone, &debouncer, &shared).await {
                host_available = true;
                if let Ok(mut guard) = ctrl.backend.lock() {
                    *guard = LinuxTrayBackend::Sni { conn };
                }
            } else if x11_system_tray_owner_exists() {
                host_available = true;
                let handle = start_x11_gtk_status_icon(&app_clone, &debouncer, &shared);
                if let Ok(mut guard) = ctrl.backend.lock() {
                    *guard = LinuxTrayBackend::X11StatusIcon { handle };
                }
            }

            if let Some(state) = app_clone.try_state::<Arc<AppBackendState>>() {
                state.set_tray_host_available(host_available);
            }
            if !host_available {
                tracing::info!(
                    "No SNI StatusNotifierWatcher or X11 system tray host detected; close will exit cleanly"
                );
            }
        });

        Ok(())
    }

    pub fn sync_linux_tray(app: &AppHandle, presentation: &TrayPresentation) {
        let Some(ctrl) = LINUX_TRAY_CONTROLLER.get() else {
            return;
        };
        let rev = {
            let Ok(mut guard) = ctrl.shared.lock() else {
                return;
            };
            let changed = guard.visual_state != presentation.visual_state
                || guard.agent_state != presentation.agent_state
                || guard.tooltip != presentation.tooltip;
            if !changed {
                return;
            }
            guard.visual_state = presentation.visual_state;
            guard.agent_state = presentation.agent_state;
            guard.tooltip = presentation.tooltip.clone();
            guard.revision = guard.revision.saturating_add(1);
            guard.revision
        };

        let backend_kind = match ctrl.backend.lock() {
            Ok(g) => match &*g {
                LinuxTrayBackend::Sni { conn } => Some((Some(conn.clone()), None)),
                LinuxTrayBackend::X11StatusIcon { handle } => Some((None, Some(Arc::clone(handle)))),
                LinuxTrayBackend::None => None,
            },
            Err(_) => None,
        };

        let Some((sni_conn, x11_handle)) = backend_kind else {
            return;
        };

        if let Some(conn) = sni_conn {
            tauri::async_runtime::spawn(async move {
                if let Ok(iface) = conn
                    .object_server()
                    .interface::<_, StatusNotifierItemService>("/StatusNotifierItem")
                    .await
                {
                    let emitter = iface.signal_emitter();
                    let _ = StatusNotifierItemService::new_icon(emitter).await;
                    let _ = StatusNotifierItemService::new_tool_tip(emitter).await;
                }
                if let Ok(menu_iface) = conn
                    .object_server()
                    .interface::<_, DbusMenuService>("/MenuBar")
                    .await
                {
                    let _ = DbusMenuService::layout_updated(menu_iface.signal_emitter(), rev, 0)
                        .await;
                }
            });
        }

        if let Some(handle_arc) = x11_handle {
            let visual = presentation.visual_state;
            let tip = presentation.tooltip.clone();
            let _ = app.run_on_main_thread(move || {
                let Some(api) = load_gtk_status_icon_api() else {
                    return;
                };
                let Ok(guard) = handle_arc.lock() else {
                    return;
                };
                let Some(handle) = guard.as_ref() else {
                    return;
                };
                let icon_ptr = handle.icon_ptr as *mut c_void;
                if let Some(pixbuf) = rgba_to_pixbuf(tray_icon_bytes_for_visual_state(visual)) {
                    let pixbuf_ptr: *mut c_void =
                ToGlibPtr::<*mut gdk_pixbuf::ffi::GdkPixbuf>::to_glib_none(&pixbuf).0
                    as *mut c_void;
                    unsafe { (api.set_from_pixbuf)(icon_ptr, pixbuf_ptr) };
                }
                if let Ok(tip_c) = CString::new(tip) {
                    unsafe { (api.set_tooltip_text)(icon_ptr, tip_c.as_ptr()) };
                }
            });
        }
    }

    pub fn teardown_linux_tray(app: &AppHandle) {
        let Some(ctrl) = LINUX_TRAY_CONTROLLER.get() else {
            return;
        };
        let old = match ctrl.backend.lock() {
            Ok(mut guard) => std::mem::replace(&mut *guard, LinuxTrayBackend::None),
            Err(_) => return,
        };
        match old {
            LinuxTrayBackend::Sni { conn } => {
                drop(conn);
            }
            LinuxTrayBackend::X11StatusIcon { handle } => {
                run_on_gtk_main(app, move || {
                    if let Ok(mut guard) = handle.lock() {
                        if let Some(h) = guard.take() {
                            ACTIVE_GTK_TRAY_MENU.with(|cell| {
                                *cell.borrow_mut() = None;
                            });
                            let _ = &h.ctx;
                            let icon_ptr = h.icon_ptr as *mut c_void;
                            let icon_obj = icon_ptr as *mut glib::gobject_ffi::GObject;
                            if !icon_ptr.is_null() {
                                unsafe {
                                    if h.activate_handler_id != 0 {
                                        glib::gobject_ffi::g_signal_handler_disconnect(
                                            icon_obj,
                                            h.activate_handler_id,
                                        );
                                    }
                                    if h.popup_handler_id != 0 {
                                        glib::gobject_ffi::g_signal_handler_disconnect(
                                            icon_obj,
                                            h.popup_handler_id,
                                        );
                                    }
                                }
                                if let Some(api) = load_gtk_status_icon_api() {
                                    unsafe {
                                        (api.set_visible)(icon_ptr, 0);
                                        glib::gobject_ffi::g_object_unref(icon_obj);
                                    }
                                } else {
                                    unsafe {
                                        glib::gobject_ffi::g_object_unref(icon_obj);
                                    }
                                }
                            }
                        }
                    }
                });
            }
            LinuxTrayBackend::None => {}
        }
    }
}

pub fn setup_tauri_tray(
    app: &AppHandle,
    debouncer: Arc<Mutex<TrayClickDebouncer>>,
) -> Result<(), String> {
    #[cfg(target_os = "linux")]
    {
        return linux_tray::setup_linux_tray(app, debouncer);
    }

    #[cfg(not(target_os = "linux"))]
    {
        use tauri::menu::{Menu, MenuItem, PredefinedMenuItem};
        use tauri::tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};

        let status_header = MenuItem::with_id(
            app,
            "status_header",
            "Dictator — Stopped",
            false,
            None::<&str>,
        )
        .map_err(|e| e.to_string())?;
        let sep_top = PredefinedMenuItem::separator(app).map_err(|e| e.to_string())?;
        let toggle_agent = MenuItem::with_id(app, "toggle_agent", "Start Agent", true, None::<&str>)
            .map_err(|e| e.to_string())?;
        let status_item = MenuItem::with_id(
            app,
            "toggle_popover",
            "Quick Status Popover",
            true,
            None::<&str>,
        )
        .map_err(|e| e.to_string())?;
        let open_item = MenuItem::with_id(app, "open_main", "Open Dictator", true, None::<&str>)
            .map_err(|e| e.to_string())?;
        let check_updates_item = MenuItem::with_id(
            app,
            "check_updates",
            "Check for Updates",
            true,
            None::<&str>,
        )
        .map_err(|e| e.to_string())?;
        let sep_bottom = PredefinedMenuItem::separator(app).map_err(|e| e.to_string())?;
        let quit_item = MenuItem::with_id(app, "quit_app", "Quit Dictator", true, None::<&str>)
            .map_err(|e| e.to_string())?;

        let menu = Menu::with_items(
            app,
            &[
                &status_header,
                &sep_top,
                &toggle_agent,
                &status_item,
                &open_item,
                &check_updates_item,
                &sep_bottom,
                &quit_item,
            ],
        )
        .map_err(|e| e.to_string())?;

        app.manage(TrayMenuHandles {
            status_header,
            toggle_agent,
        });

        let mut builder = TrayIconBuilder::with_id(TRAY_ID)
            .menu(&menu)
            .show_menu_on_left_click(false)
            .tooltip("Dictator");

        if let Some(icon) = tray_icon_for_visual_state(TrayVisualState::Dimmed)
            .or_else(|| app.default_window_icon().cloned())
        {
            builder = builder.icon(icon);
        }

        let debouncer_clone = Arc::clone(&debouncer);
        builder
            .on_menu_event(|app, event| {
                dispatch_tray_menu_action(app, event.id.as_ref());
            })
            .on_tray_icon_event(move |tray, event| {
                if let TrayIconEvent::Click {
                    button: MouseButton::Left,
                    button_state: MouseButtonState::Up,
                    position,
                    ..
                } = event
                {
                    handle_tray_left_click(
                        tray.app_handle(),
                        &debouncer_clone,
                        Some(tauri::PhysicalPosition::new(
                            position.x as i32,
                            position.y as i32,
                        )),
                    );
                }
            })
            .build(app)
            .map_err(|e| e.to_string())?;

        if let Some(state) = app.try_state::<Arc<AppBackendState>>() {
            state.set_tray_host_available(true);
        }

        Ok(())
    }
}

pub fn teardown_tray(app: &AppHandle) {
    #[cfg(target_os = "linux")]
    linux_tray::teardown_linux_tray(app);

    #[cfg(not(target_os = "linux"))]
    if let Some(tray) = app.remove_tray_by_id(TRAY_ID) {
        let _ = tray.set_visible(false);
        drop(tray);
    }
}

pub async fn sync_tray_presentation(
    app: Option<&AppHandle>,
    platform: &Arc<dyn PlatformServices>,
    presentation: &TrayPresentation,
) {
    let _ = platform
        .presence_tray()
        .set_tray_icon(
            presentation.visual_state,
            &presentation.tooltip,
            &presentation.a11y_label,
        )
        .await;

    if let Some(handle) = app {
        #[cfg(target_os = "linux")]
        linux_tray::sync_linux_tray(handle, presentation);

        #[cfg(not(target_os = "linux"))]
        {
            if let Some(tray) = handle.tray_by_id(TRAY_ID) {
                if let Some(icon) = tray_icon_for_visual_state(presentation.visual_state) {
                    let _ = tray.set_icon(Some(icon));
                }
                let _ = tray.set_tooltip(Some(&presentation.tooltip));
            }
            if let Some(handles) = handle.try_state::<TrayMenuHandles>() {
                let _ = handles
                    .status_header
                    .set_text(status_label_for_agent_state(presentation.agent_state));
                let _ = handles
                    .toggle_agent
                    .set_text(agent_action_label_for_state(presentation.agent_state));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use dictator_liberated_telegram::PollingPhase;

    fn healthy_input() -> TrayAttentionInput {
        TrayAttentionInput {
            pending_secret_requests: 0,
            bot_enabled: true,
            bot_token_present: true,
            bot_paired: true,
            bot_polling_phase: PollingPhase::Polling,
            bot_conflict_409_count_3h: 0,
            bot_last_error: None,
            provider_configured: true,
            vm_phase: VmPhase::Ready,
            unresolved_incidents: 0,
        }
    }

    #[test]
    fn four_level_attention_priority_orders_secret_botfather_provider_vm() {
        // Level 1 beats everything
        let mut inp = healthy_input();
        inp.pending_secret_requests = 2;
        inp.bot_polling_phase = PollingPhase::Failed;
        inp.provider_configured = false;
        inp.vm_phase = VmPhase::Failed;
        let att = evaluate_attention_priority(&inp).unwrap();
        assert_eq!(att.level, TrayAttentionLevel::PendingSecretRequest);
        assert_eq!(att.priority, 1);
        assert_eq!(att.target_section, "secrets");

        // Level 2 checks BotFatherTransport health in v1
        inp.pending_secret_requests = 0;
        let att = evaluate_attention_priority(&inp).unwrap();
        assert_eq!(att.level, TrayAttentionLevel::BotFatherTransportHealth);
        assert_eq!(att.priority, 2);
        assert_eq!(att.target_section, "messaging");

        // Level 2 also triggers on HTTP 409 conflicts
        inp.bot_polling_phase = PollingPhase::Polling;
        inp.bot_conflict_409_count_3h = 3;
        let att = evaluate_attention_priority(&inp).unwrap();
        assert_eq!(att.level, TrayAttentionLevel::BotFatherTransportHealth);
        assert!(att.summary.contains("409"));

        // Level 3 checks provider credential
        inp.bot_conflict_409_count_3h = 0;
        let att = evaluate_attention_priority(&inp).unwrap();
        assert_eq!(att.level, TrayAttentionLevel::ProviderPlanEnded);
        assert_eq!(att.priority, 3);
        assert_eq!(att.target_section, "models");

        // Level 4 checks VM failed / incidents
        inp.provider_configured = true;
        let att = evaluate_attention_priority(&inp).unwrap();
        assert_eq!(att.level, TrayAttentionLevel::VmFailedOrIncident);
        assert_eq!(att.priority, 4);
        assert_eq!(att.target_section, "home");

        // Healthy returns None
        inp.vm_phase = VmPhase::Ready;
        assert!(evaluate_attention_priority(&inp).is_none());
    }

    #[test]
    fn tray_presentation_maps_all_states_and_respects_reduce_motion() {
        let inp = healthy_input();

        let rec =
            resolve_tray_presentation(HudPhase::Listening, VmPhase::Ready, false, false, &inp);
        assert_eq!(rec.agent_state, TrayAgentState::DictationRecording);
        assert_eq!(rec.visual_state, TrayVisualState::Recording);
        assert!(rec.animate_motion);

        let rec_rm =
            resolve_tray_presentation(HudPhase::Listening, VmPhase::Ready, false, true, &inp);
        assert!(!rec_rm.animate_motion);

        let boot =
            resolve_tray_presentation(HudPhase::Hidden, VmPhase::Provisioning, false, false, &inp);
        assert_eq!(boot.agent_state, TrayAgentState::Booting);
        assert!(boot.animate_motion);

        let boot_rm =
            resolve_tray_presentation(HudPhase::Hidden, VmPhase::Provisioning, false, true, &inp);
        assert!(!boot_rm.animate_motion);

        let upd = resolve_tray_presentation(HudPhase::Hidden, VmPhase::Ready, true, false, &inp);
        assert_eq!(upd.agent_state, TrayAgentState::UpdateReady);
        assert_eq!(upd.visual_state, TrayVisualState::Hop);

        let run = resolve_tray_presentation(HudPhase::Hidden, VmPhase::Ready, false, false, &inp);
        assert_eq!(run.agent_state, TrayAgentState::Running);

        let stop =
            resolve_tray_presentation(HudPhase::Hidden, VmPhase::Stopped, false, false, &inp);
        assert_eq!(stop.agent_state, TrayAgentState::Stopped);
        assert_eq!(stop.visual_state, TrayVisualState::Dimmed);

        let err = resolve_tray_presentation(HudPhase::Hidden, VmPhase::Failed, false, false, &inp);
        assert_eq!(err.agent_state, TrayAgentState::Error);
        assert_eq!(err.visual_state, TrayVisualState::Attention);
    }

    #[test]
    fn click_debouncer_enforces_300ms_reopen_guard() {
        let mut debouncer = TrayClickDebouncer::new();
        let t0 = Instant::now();
        assert!(debouncer.can_open(t0));
        debouncer.mark_dismissed(t0);
        assert!(!debouncer.can_open(t0 + Duration::from_millis(150)));
        assert!(debouncer.can_open(t0 + Duration::from_millis(300)));
    }

    #[test]
    fn embedded_tray_icons_all_decode_cleanly() {
        for state in [
            TrayVisualState::Active,
            TrayVisualState::Dimmed,
            TrayVisualState::Recording,
            TrayVisualState::Attention,
            TrayVisualState::Hop,
            TrayVisualState::Hidden,
        ] {
            let img = tray_icon_for_visual_state(state)
                .unwrap_or_else(|| panic!("tray icon missing for {state:?}"));
            assert_eq!(img.width(), 64);
            assert_eq!(img.height(), 64);
        }
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn sni_pixmap_converts_rgba_to_argb_network_order() {
        let rgba = [0x11_u8, 0x22, 0x33, 0xFF];
        let mut full = Vec::with_capacity(64 * 64 * 4);
        for _ in 0..(64 * 64) {
            full.extend_from_slice(&rgba);
        }
        let (w, h, argb) = linux_tray::rgba_to_argb_pixmap(&full);
        assert_eq!((w, h), (64, 64));
        assert_eq!(&argb[..4], &[0xFF, 0x11, 0x22, 0x33]);
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn x11_tray_closure_notify_releases_arc_without_dangling() {
        struct DropTracker(Arc<std::sync::atomic::AtomicUsize>);
        impl Drop for DropTracker {
            fn drop(&mut self) {
                self.0.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            }
        }

        let drops = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let ctx = Arc::new(DropTracker(Arc::clone(&drops)));
        let raw_a = Arc::into_raw(Arc::clone(&ctx)) as *mut std::ffi::c_void;
        let raw_b = Arc::into_raw(Arc::clone(&ctx)) as *mut std::ffi::c_void;
        assert_eq!(Arc::strong_count(&ctx), 3);

        // Simulate teardown dropping the handle reference before GTK runs GClosureNotify.
        drop(ctx);
        assert_eq!(drops.load(std::sync::atomic::Ordering::SeqCst), 0);

        unsafe {
            linux_tray::drop_arc_closure_data::<DropTracker>(raw_a, std::ptr::null_mut());
            assert_eq!(drops.load(std::sync::atomic::Ordering::SeqCst), 0);
            linux_tray::drop_arc_closure_data::<DropTracker>(raw_b, std::ptr::null_mut());
        }
        assert_eq!(drops.load(std::sync::atomic::Ordering::SeqCst), 1);
    }
}

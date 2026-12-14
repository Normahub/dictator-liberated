use std::sync::{Arc, Mutex};

use dictator_liberated_core::dictation::config::{HudPlacement, HudPosition, ProcessingStyle};
use dictator_liberated_core::dictation::hud_state::{HudPhase, HudSnapshot};
use dictator_liberated_core::permissions_v2::{ApprovalKeyPolicy, ConfirmChannel, ConfirmOutcome};
use dictator_liberated_core::plugins::InstallStage;
use dictator_liberated_core::vm::{ProvisioningStep, VmPhase};
use serde::{Deserialize, Serialize};
use tauri::{AppHandle, Emitter};

pub const EVENT_SNAPSHOT_UPDATED: &str = "app://snapshot-updated";
pub const EVENT_VM_PROVISIONING_PROGRESS: &str = "vm://provisioning-progress";
pub const EVENT_VM_BOOT_PROGRESS: &str = "vm://boot-progress";
pub const EVENT_VM_STATS_UPDATED: &str = "vm://stats-updated";
pub const EVENT_VM_CONSOLE_LINE: &str = "vm://console-line";
pub const EVENT_VM_MIGRATION_PROGRESS: &str = "vm://migration-progress";
pub const EVENT_DICTATION_HUD_STATE: &str = "dictation://hud-state";
pub const EVENT_CONFIRM_PROMPT_OPENED: &str = "confirm://prompt-opened";
pub const EVENT_CONFIRM_PROMPT_RESOLVED: &str = "confirm://prompt-resolved";
pub const EVENT_PLUGIN_INSTALL_PROGRESS: &str = "plugin://install-progress";
pub const EVENT_LOG_ACTIVITY_APPENDED: &str = "log://activity-appended";
pub const EVENT_SYSTEM_APPEARANCE_CHANGED: &str = "system://appearance-changed";

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct VmProvisioningProgressPayload {
    pub phase: VmPhase,
    pub step: ProvisioningStep,
    pub fraction: f32,
    pub eta_secs: Option<u64>,
    pub ema_bytes_per_sec: f64,
    pub golden_mode: bool,
    pub message: String,
    #[serde(default)]
    pub paused: bool,
    #[serde(default)]
    pub paused_stage: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct VmProcessSummary {
    pub pid: u32,
    pub name: String,
    pub cpu_pct_x10: u32,
    pub rss_mb: u64,
    pub is_service: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct VmStatsPayload {
    pub phase: VmPhase,
    pub cpu_load_pct: f32,
    pub cpu_cores: u32,
    pub ram_used_mb: u64,
    pub ram_total_mb: u64,
    pub swap_used_mb: u64,
    pub swap_total_mb: u64,
    pub disk_used_gb: f32,
    pub disk_total_gb: u32,
    pub disk_usage_pct: u8,
    pub uptime_secs: u64,
    pub processes: Vec<VmProcessSummary>,
    pub system_services_count: usize,
    pub error: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct VmBootProgressPayload {
    pub label: String,
    pub percent: u8,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct VmConsoleLinePayload {
    pub stream: String,
    pub line: String,
    pub timestamp_iso: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct VmMigrationProgressPayload {
    pub stage: String,
    pub fraction: f32,
    pub bytes_copied: u64,
    pub total_bytes: u64,
    pub destination: String,
    pub completed: bool,
    pub error: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DictationHudEventPayload {
    pub phase: HudPhase,
    pub rms_level: f32,
    pub peak_level: f32,
    pub bars: [f32; 5],
    pub committed_text: String,
    pub volatile_text: String,
    pub rtl: bool,
    pub transient_notice: Option<String>,
    pub anim_style: ProcessingStyle,
    pub position: HudPosition,
    pub placement: HudPlacement,
    pub reduce_motion: bool,
    pub dark_mode: bool,
}

impl DictationHudEventPayload {
    #[must_use]
    pub fn from_snapshot(snap: &HudSnapshot) -> Self {
        Self {
            phase: snap.phase,
            rms_level: snap.meter.normalized_level,
            peak_level: snap.meter.bars.iter().copied().fold(0.0_f32, f32::max),
            bars: snap.meter.bars,
            committed_text: snap.committed_text.clone(),
            volatile_text: snap.volatile_text.clone(),
            rtl: snap.rtl,
            transient_notice: snap.transient_notice.clone(),
            anim_style: snap.processing_style,
            position: snap.position,
            placement: snap.placement,
            reduce_motion: snap.reduce_motion,
            dark_mode: snap.dark_mode,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TelegramActionPreview {
    pub action_label: String,
    pub chat_id: i64,
    pub recipient_name: String,
    pub recipient_username: Option<String>,
    pub recipient_avatar_data_url: Option<String>,
    pub message_text: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ConfirmPromptOpenedPayload {
    pub token_hex: String,
    pub title: String,
    pub action: String,
    pub detail_payload: String,
    pub scrollable: bool,
    pub remember_supported: bool,
    pub allow_remote_channel: bool,
    pub approval_key_policy: ApprovalKeyPolicy,
    pub created_at_iso: String,
    pub expires_at_iso: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub telegram_preview: Option<TelegramActionPreview>,
}

impl ConfirmPromptOpenedPayload {
    #[must_use]
    pub fn requires_scrollable_box(detail: &str) -> bool {
        detail.len() > 500 || detail.lines().count() > 6
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ConfirmPromptResolvedPayload {
    pub token_hex: String,
    pub channel: ConfirmChannel,
    pub outcome: ConfirmOutcome,
    pub resolved_at_iso: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PluginInstallProgressPayload {
    pub slug: String,
    pub stage: InstallStage,
    pub fraction: f32,
    pub elapsed_secs: u64,
    pub log_tail: Vec<String>,
    pub error: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ActivityLogAppendedPayload {
    pub source: String,
    pub line: String,
    pub is_failure: bool,
    pub timestamp_iso: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AppearanceChangedPayload {
    pub theme: String,
    pub dark_mode: bool,
    pub reduce_motion: bool,
    pub locale: String,
    pub dpi_scale: f32,
    pub window_occluded: bool,
}

#[derive(Debug, Clone)]
pub struct RecordedEvent {
    pub name: String,
    pub payload: serde_json::Value,
}

/// Bridges Core/Backend events to all Tauri windows while remaining testable headlessly.
#[derive(Clone, Default)]
pub struct EventEmitter {
    app_handle: Arc<Mutex<Option<AppHandle>>>,
    recorded: Arc<Mutex<Vec<RecordedEvent>>>,
    record_events: bool,
}

impl EventEmitter {
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    #[must_use]
    pub fn with_recording() -> Self {
        Self {
            app_handle: Arc::new(Mutex::new(None)),
            recorded: Arc::new(Mutex::new(Vec::new())),
            record_events: true,
        }
    }

    pub fn attach_app_handle(&self, handle: AppHandle) {
        if let Ok(mut guard) = self.app_handle.lock() {
            *guard = Some(handle);
        }
    }

    #[must_use]
    pub fn app_handle(&self) -> Option<AppHandle> {
        self.app_handle.lock().ok().and_then(|guard| guard.clone())
    }

    pub fn emit_typed<T: Serialize>(&self, event_name: &str, payload: &T) {
        if self.record_events {
            if let Ok(val) = serde_json::to_value(payload) {
                if let Ok(mut rec) = self.recorded.lock() {
                    if rec.len() >= 256 {
                        rec.remove(0);
                    }
                    rec.push(RecordedEvent {
                        name: event_name.to_string(),
                        payload: val,
                    });
                }
            }
        }

        if let Ok(guard) = self.app_handle.lock() {
            if let Some(handle) = guard.as_ref() {
                let _ = handle.emit(event_name, payload);
            }
        }
    }

    #[must_use]
    pub fn take_recorded(&self) -> Vec<RecordedEvent> {
        self.recorded
            .lock()
            .map(|mut r| std::mem::take(&mut *r))
            .unwrap_or_default()
    }
}

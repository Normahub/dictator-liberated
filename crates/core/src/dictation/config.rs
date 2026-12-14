use std::path::Path;
use std::sync::Arc;

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::error::CoreResult;
use crate::persistence::PersistenceManager;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ModifierSide {
    Left,
    Right,
    Either,
    Both,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct ShortcutBinding {
    pub ctrl: bool,
    pub ctrl_side: ModifierSide,
    pub alt: bool,
    pub alt_side: ModifierSide,
    pub shift: bool,
    pub shift_side: ModifierSide,
    pub super_key: bool,
    pub super_side: ModifierSide,
    pub fn_key: bool,
    pub key_code: Option<u32>,
    pub display_label: String,
}

impl Default for ShortcutBinding {
    fn default() -> Self {
        Self {
            ctrl: false,
            ctrl_side: ModifierSide::Either,
            alt: true,
            alt_side: ModifierSide::Either,
            shift: false,
            shift_side: ModifierSide::Either,
            super_key: false,
            super_side: ModifierSide::Either,
            fn_key: false,
            key_code: None,
            display_label: "Alt".to_string(),
        }
    }
}

impl ShortcutBinding {
    #[must_use]
    pub fn default_cancel() -> Self {
        Self {
            ctrl: false,
            ctrl_side: ModifierSide::Either,
            alt: false,
            alt_side: ModifierSide::Either,
            shift: false,
            shift_side: ModifierSide::Either,
            super_key: false,
            super_side: ModifierSide::Either,
            fn_key: false,
            key_code: Some(0x1B), // Escape
            display_label: "Escape".to_string(),
        }
    }

    #[must_use]
    pub fn is_modifier_only(&self) -> bool {
        self.key_code.is_none()
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ShortcutMode {
    HoldOrDoubleTap,
    Hold,
    Tap,
    DoubleTap,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DictationEngineSelector {
    #[serde(alias = "tiny_asr")]
    Auto,
    Os,
    Whisper,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum HudPosition {
    Top,
    Bottom,
    Hidden,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum VoiceShortcutTarget {
    #[default]
    #[serde(rename = "chat", alias = "send-to-chat", alias = "send_to_chat")]
    SendToChat,
    #[serde(
        rename = "insert",
        alias = "type-into-field",
        alias = "type_into_field"
    )]
    TypeIntoField,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum HudSnapPosition {
    TopLeft,
    TopCenter,
    TopRight,
    CenterLeft,
    Center,
    CenterRight,
    BottomLeft,
    #[default]
    BottomCenter,
    BottomRight,
}

impl HudSnapPosition {
    #[must_use]
    pub fn parse_lenient(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "top-left" | "top_left" | "topleft" => Some(Self::TopLeft),
            "top-center" | "top_center" | "topcenter" | "top" => Some(Self::TopCenter),
            "top-right" | "top_right" | "topright" => Some(Self::TopRight),
            "center-left" | "center_left" | "centerleft" | "left" => Some(Self::CenterLeft),
            "center" | "middle" | "middle-center" => Some(Self::Center),
            "center-right" | "center_right" | "centerright" | "right" => Some(Self::CenterRight),
            "bottom-left" | "bottom_left" | "bottomleft" => Some(Self::BottomLeft),
            "bottom-center" | "bottom_center" | "bottomcenter" | "bottom" | "caret" => {
                Some(Self::BottomCenter)
            }
            "bottom-right" | "bottom_right" | "bottomright" => Some(Self::BottomRight),
            _ => None,
        }
    }

    #[must_use]
    pub const fn to_hud_position(self) -> HudPosition {
        match self {
            Self::TopLeft | Self::TopCenter | Self::TopRight => HudPosition::Top,
            Self::CenterLeft
            | Self::Center
            | Self::CenterRight
            | Self::BottomLeft
            | Self::BottomCenter
            | Self::BottomRight => HudPosition::Bottom,
        }
    }
}

const fn default_hud_snap_position() -> HudSnapPosition {
    HudSnapPosition::BottomCenter
}

fn default_whisper_model() -> String {
    "base".to_string()
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum HudPlacement {
    BelowTopBar,
    InsideTopBar,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ProcessingStyle {
    Flow,
    Pulse,
    Sweep,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum OnboardingStep {
    Intro,
    Permissions,
    Speech,
    TryIt,
    Ready,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct DictationOnboardingState {
    pub completed: bool,
    pub step: OnboardingStep,
    pub relaunch_timestamp: Option<i64>,
    pub resume_consumed: bool,
    pub binary_identity_requirement: Option<String>,
}

impl Default for DictationOnboardingState {
    fn default() -> Self {
        Self {
            completed: false,
            step: OnboardingStep::Intro,
            relaunch_timestamp: None,
            resume_consumed: false,
            binary_identity_requirement: None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct DictationConfig {
    pub enabled: bool,
    pub primary_shortcut: ShortcutBinding,
    pub shortcut_mode: ShortcutMode,
    pub tap_or_hold_in_tap_mode: bool,
    pub cancel_shortcut: ShortcutBinding,
    pub engine: DictationEngineSelector,
    pub locale: Option<String>,
    pub extra_whisper_languages: Vec<String>,
    #[serde(default = "default_whisper_model")]
    pub whisper_model: String,
    pub last_detected_language: Option<String>,
    pub preferred_mic_uid: Option<String>,
    pub avoid_bluetooth: bool,
    pub release_mic_when_idle: bool,
    pub sound_effects: bool,
    pub sound_volume: f32,
    pub hud_position: HudPosition,
    #[serde(default = "default_hud_snap_position")]
    pub hud_snap_position: HudSnapPosition,
    pub hud_placement: HudPlacement,
    pub processing_style: ProcessingStyle,
    pub restore_clipboard: bool,
    pub copy_only: bool,
    pub live_typing: Option<bool>,
    pub ai_cleanup: bool,
    pub mute_other_audio: bool,
    #[serde(default)]
    pub voice_shortcut_target: VoiceShortcutTarget,
    pub onboarding: DictationOnboardingState,
}

impl Default for DictationConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            primary_shortcut: ShortcutBinding::default(),
            shortcut_mode: ShortcutMode::HoldOrDoubleTap,
            tap_or_hold_in_tap_mode: false,
            cancel_shortcut: ShortcutBinding::default_cancel(),
            engine: DictationEngineSelector::Whisper,
            locale: None,
            extra_whisper_languages: Vec::new(),
            whisper_model: default_whisper_model(),
            last_detected_language: None,
            preferred_mic_uid: None,
            avoid_bluetooth: true,
            release_mic_when_idle: true,
            sound_effects: true,
            sound_volume: 0.5,
            hud_position: HudPosition::Top,
            hud_snap_position: HudSnapPosition::BottomCenter,
            hud_placement: HudPlacement::BelowTopBar,
            processing_style: ProcessingStyle::Flow,
            restore_clipboard: true,
            copy_only: false,
            live_typing: None,
            ai_cleanup: false,
            mute_other_audio: false,
            voice_shortcut_target: VoiceShortcutTarget::SendToChat,
            onboarding: DictationOnboardingState::default(),
        }
    }
}

impl DictationConfig {
    /// If `DoubleTap` is chosen with a modifier-only shortcut, falls back to `HoldOrDoubleTap` (Ch 12.1).
    #[must_use]
    pub fn effective_shortcut_mode(&self) -> ShortcutMode {
        if self.shortcut_mode == ShortcutMode::DoubleTap && self.primary_shortcut.is_modifier_only()
        {
            ShortcutMode::HoldOrDoubleTap
        } else {
            self.shortcut_mode
        }
    }

    /// Effective live typing is disabled whenever `copy_only` or `ai_cleanup` is active (Ch 12.1 / 12.5.2).
    #[must_use]
    pub fn effective_live_typing(&self) -> bool {
        self.live_typing.unwrap_or(true) && !self.copy_only && !self.ai_cleanup
    }

    /// Lenient field-by-field decoder: preserves valid settings even when individual JSON fields are malformed.
    #[must_use]
    pub fn decode_lenient_bytes(raw: &[u8]) -> Self {
        let mut cfg = Self::default();
        let Ok(val) = serde_json::from_slice::<Value>(raw) else {
            return cfg;
        };
        let Some(obj) = val.as_object() else {
            return cfg;
        };
        if let Some(v) = obj.get("enabled").and_then(Value::as_bool) {
            cfg.enabled = v;
        }
        if let Some(v) = obj
            .get("primary_shortcut")
            .and_then(|x| serde_json::from_value::<ShortcutBinding>(x.clone()).ok())
        {
            cfg.primary_shortcut = v;
        }
        if let Some(v) = obj
            .get("shortcut_mode")
            .and_then(|x| serde_json::from_value::<ShortcutMode>(x.clone()).ok())
        {
            cfg.shortcut_mode = v;
        }
        if let Some(v) = obj.get("tap_or_hold_in_tap_mode").and_then(Value::as_bool) {
            cfg.tap_or_hold_in_tap_mode = v;
        }
        if let Some(v) = obj
            .get("cancel_shortcut")
            .and_then(|x| serde_json::from_value::<ShortcutBinding>(x.clone()).ok())
        {
            cfg.cancel_shortcut = v;
        }
        if let Some(v) = obj
            .get("engine")
            .and_then(|x| serde_json::from_value::<DictationEngineSelector>(x.clone()).ok())
        {
            cfg.engine = v;
        }
        if let Some(v) = obj.get("locale").and_then(Value::as_str) {
            cfg.locale = Some(v.to_string());
        }
        if let Some(v) = obj
            .get("extra_whisper_languages")
            .and_then(|x| serde_json::from_value::<Vec<String>>(x.clone()).ok())
        {
            cfg.extra_whisper_languages = v;
        }
        if let Some(v) = obj.get("whisper_model").and_then(Value::as_str) {
            let clean = v.trim().to_ascii_lowercase();
            if matches!(clean.as_str(), "base" | "small" | "medium") {
                cfg.whisper_model = clean;
            }
        }
        if let Some(v) = obj.get("last_detected_language").and_then(Value::as_str) {
            cfg.last_detected_language = Some(v.to_string());
        }
        if let Some(v) = obj.get("preferred_mic_uid").and_then(Value::as_str) {
            cfg.preferred_mic_uid = Some(v.to_string());
        }
        if let Some(v) = obj.get("avoid_bluetooth").and_then(Value::as_bool) {
            cfg.avoid_bluetooth = v;
        }
        if let Some(v) = obj.get("release_mic_when_idle").and_then(Value::as_bool) {
            cfg.release_mic_when_idle = v;
        }
        if let Some(v) = obj.get("sound_effects").and_then(Value::as_bool) {
            cfg.sound_effects = v;
        }
        if let Some(v) = obj.get("sound_volume").and_then(Value::as_f64) {
            if v.is_finite() {
                cfg.sound_volume = (v as f32).clamp(0.0, 1.0);
            }
        }
        if let Some(v) = obj
            .get("hud_position")
            .and_then(|x| serde_json::from_value::<HudPosition>(x.clone()).ok())
        {
            cfg.hud_position = v;
        }
        if let Some(v) = obj
            .get("hud_snap_position")
            .and_then(|x| x.as_str())
            .and_then(HudSnapPosition::parse_lenient)
        {
            cfg.hud_snap_position = v;
        }
        if let Some(v) = obj
            .get("hud_placement")
            .and_then(|x| serde_json::from_value::<HudPlacement>(x.clone()).ok())
        {
            cfg.hud_placement = v;
        }
        if let Some(v) = obj
            .get("processing_style")
            .and_then(|x| serde_json::from_value::<ProcessingStyle>(x.clone()).ok())
        {
            cfg.processing_style = v;
        }
        if let Some(v) = obj.get("restore_clipboard").and_then(Value::as_bool) {
            cfg.restore_clipboard = v;
        }
        if let Some(v) = obj.get("copy_only").and_then(Value::as_bool) {
            cfg.copy_only = v;
        }
        if let Some(v) = obj.get("live_typing").and_then(Value::as_bool) {
            cfg.live_typing = Some(v);
        }
        if let Some(v) = obj.get("ai_cleanup").and_then(Value::as_bool) {
            cfg.ai_cleanup = v;
        }
        if let Some(v) = obj.get("mute_other_audio").and_then(Value::as_bool) {
            cfg.mute_other_audio = v;
        }
        if let Some(v) = obj
            .get("voice_shortcut_target")
            .and_then(|x| serde_json::from_value::<VoiceShortcutTarget>(x.clone()).ok())
        {
            cfg.voice_shortcut_target = v;
        }
        if let Some(v) = obj
            .get("onboarding")
            .and_then(|x| serde_json::from_value::<DictationOnboardingState>(x.clone()).ok())
        {
            cfg.onboarding = v;
        }
        cfg
    }

    pub async fn load_lenient(persistence: &Arc<PersistenceManager>, path: &Path) -> Self {
        match tokio::fs::read(path).await {
            Ok(bytes) => Self::decode_lenient_bytes(&bytes),
            Err(_) => {
                let _ = persistence.load_json_resilient::<Self>(path, true).await;
                Self::default()
            }
        }
    }

    pub async fn save_atomic(
        &self,
        persistence: &Arc<PersistenceManager>,
        path: &Path,
    ) -> CoreResult<()> {
        let mut copy = self.clone();
        copy.sound_volume = copy.sound_volume.clamp(0.0, 1.0);
        persistence.save_json_atomic(path, &copy).await
    }
}

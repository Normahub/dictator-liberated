use std::collections::BTreeMap;
use std::sync::Arc;

use chrono::{DateTime, Duration, Utc};
use dictator_liberated_platform_common::{
    OsPermissionKind, PermissionGrantState, PlatformServices, ViewportKeyEvent,
};
use serde::{Deserialize, Serialize};
use tokio::sync::Mutex;

use crate::error::{CoreError, CoreResult};

pub const AGENT_DESKTOP_TIMEOUT_SECS: u64 = 90;
pub const AGENT_DESKTOP_MAX_STDOUT_BYTES: usize = 256 * 1024;
pub const AGENT_DESKTOP_MAX_STDERR_BYTES: usize = 64 * 1024;
pub const AGENT_DESKTOP_MAX_OUTPUT_CHARS: usize = 60_000;
pub const AGENT_DESKTOP_TYPE_MAX_BYTES: usize = 10_000;
pub const AGENT_DESKTOP_VALUE_MAX_BYTES: usize = 128 * 1024;
pub const AGENT_DESKTOP_TOPIC_MAX_LEN: usize = 40;
pub const CURSOR_OVERLAY_COLORS: usize = 6;
pub const CURSOR_OVERLAY_WINDOW_SECS: i64 = 120;
pub const CURSOR_OVERLAY_RETRY_COOLDOWN_SECS: i64 = 60;
pub const CURSOR_LABEL_MAX_WORDS: usize = 4;

pub const FORBIDDEN_AGENT_DESKTOP_FLAGS: [&str; 12] = [
    "--physical",
    "--physical-input",
    "--screenshot",
    "--capture-screen",
    "--debug",
    "--trace",
    "--tracing",
    "--session",
    "--multi-agent",
    "--raw-hid",
    "--keylogger",
    "--dump-all",
];

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AgentDesktopTool {
    Guide { topic: Option<String> },
    Observe(String),
    Interact(String),
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AgentDesktopRequest {
    pub tool: AgentDesktopTool,
    pub flags: Vec<String>,
    pub stdin_secret_text: Option<String>,
}

impl AgentDesktopRequest {
    pub fn validate(&self) -> CoreResult<()> {
        for flag in &self.flags {
            let lower = flag.trim().to_ascii_lowercase();
            if FORBIDDEN_AGENT_DESKTOP_FLAGS
                .iter()
                .any(|f| lower == *f || lower.starts_with(&format!("{f}=")))
            {
                return Err(CoreError::Security(format!(
                    "agent-desktop flag '{flag}' is prohibited"
                )));
            }
        }
        match &self.tool {
            AgentDesktopTool::Guide { topic: Some(t) } => {
                if t.is_empty()
                    || t.len() > AGENT_DESKTOP_TOPIC_MAX_LEN
                    || !t
                        .bytes()
                        .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
                {
                    return Err(CoreError::InvalidInput(format!(
                        "guide topic '{t}' must be 1..=40 lowercase alphanumeric/hyphen chars"
                    )));
                }
                if self.stdin_secret_text.is_some() {
                    return Err(CoreError::InvalidInput(
                        "guide does not accept stdin_secret_text".into(),
                    ));
                }
            }
            AgentDesktopTool::Guide { topic: None } => {
                if self.stdin_secret_text.is_some() {
                    return Err(CoreError::InvalidInput(
                        "guide does not accept stdin_secret_text".into(),
                    ));
                }
            }
            AgentDesktopTool::Observe(_) => {
                if self.stdin_secret_text.is_some() {
                    return Err(CoreError::InvalidInput(
                        "observation tools do not accept stdin_secret_text".into(),
                    ));
                }
            }
            AgentDesktopTool::Interact(op) => {
                if let Some(txt) = &self.stdin_secret_text {
                    match op.as_str() {
                        "type" => {
                            if txt.len() > AGENT_DESKTOP_TYPE_MAX_BYTES {
                                return Err(CoreError::InvalidInput(format!(
                                    "type stdin text {} bytes exceeds 10,000 byte limit",
                                    txt.len()
                                )));
                            }
                        }
                        "set_value" | "clipboard_set" => {
                            if txt.len() > AGENT_DESKTOP_VALUE_MAX_BYTES {
                                return Err(CoreError::InvalidInput(format!(
                                    "{op} stdin text {} bytes exceeds 128 KiB limit",
                                    txt.len()
                                )));
                            }
                        }
                        _ => {
                            return Err(CoreError::InvalidInput(format!(
                                "stdin_secret_text allowed only for type, set_value, clipboard_set (got '{op}')"
                            )));
                        }
                    }
                }
            }
        }
        Ok(())
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AgentCursorOverlayState {
    pub agent_id: String,
    pub color_index: usize,
    pub label: Option<String>,
    pub last_seen_at: DateTime<Utc>,
}

/// Manages Agent-Desktop policy bounds, Accessibility permission gate, multi-agent cursor overlay,
/// and `Ctrl+Alt` takeover boundary awareness (Ch 11.6).
pub struct AgentDesktopBridge {
    platform: Arc<dyn PlatformServices>,
    active_cursors: Mutex<BTreeMap<String, AgentCursorOverlayState>>,
    overlay_retry_after: Mutex<Option<DateTime<Utc>>>,
    takeover_active: Mutex<bool>,
}

impl AgentDesktopBridge {
    #[must_use]
    pub fn new(platform: Arc<dyn PlatformServices>) -> Self {
        Self {
            platform,
            active_cursors: Mutex::new(BTreeMap::new()),
            overlay_retry_after: Mutex::new(None),
            takeover_active: Mutex::new(false),
        }
    }

    pub async fn set_takeover_active(&self, active: bool) {
        *self.takeover_active.lock().await = active;
    }

    pub async fn is_takeover_active(&self) -> bool {
        *self.takeover_active.lock().await
    }

    /// Processes a VM viewport key event; releases takeover immediately on `Ctrl+Alt` (without Shift/Super).
    pub async fn handle_viewport_key_event(&self, ev: &ViewportKeyEvent) -> bool {
        if ev.is_takeover_release_chord() {
            *self.takeover_active.lock().await = false;
            return true;
        }
        false
    }

    /// Validates an Agent-Desktop call, checking OS Accessibility permission for all non-guide tools.
    pub async fn authorize_request(&self, req: &AgentDesktopRequest) -> CoreResult<()> {
        req.validate()?;
        if matches!(req.tool, AgentDesktopTool::Guide { .. }) {
            return Ok(());
        }
        let grant = self
            .platform
            .permissions_viewport()
            .check_permission(OsPermissionKind::Accessibility)
            .await?;
        if grant != PermissionGrantState::Granted {
            return Err(CoreError::Security(format!(
                "agent-desktop requires Accessibility permission (current: {grant:?})"
            )));
        }
        Ok(())
    }

    pub async fn update_agent_cursor(
        &self,
        agent_id: &str,
        raw_label: &str,
        now: DateTime<Utc>,
    ) -> CoreResult<Vec<AgentCursorOverlayState>> {
        if let Some(until) = *self.overlay_retry_after.lock().await {
            if now < until {
                return Err(CoreError::Conflict(
                    "cursor overlay in 60s retry cooldown".into(),
                ));
            }
        }
        let mut map = self.active_cursors.lock().await;
        let cutoff = now - Duration::seconds(CURSOR_OVERLAY_WINDOW_SECS);
        map.retain(|_, v| v.last_seen_at >= cutoff);
        let idx = map.len() % CURSOR_OVERLAY_COLORS;
        let label_words: Vec<&str> = raw_label
            .split_whitespace()
            .take(CURSOR_LABEL_MAX_WORDS)
            .collect();
        let entry = AgentCursorOverlayState {
            agent_id: agent_id.to_string(),
            color_index: idx,
            label: if label_words.is_empty() {
                None
            } else {
                Some(label_words.join(" "))
            },
            last_seen_at: now,
        };
        map.insert(agent_id.to_string(), entry);
        let show_labels = map.len() > 1;
        Ok(map
            .values()
            .cloned()
            .map(|mut s| {
                if !show_labels {
                    s.label = None;
                }
                s
            })
            .collect())
    }

    pub async fn mark_overlay_failure(&self, now: DateTime<Utc>) {
        *self.overlay_retry_after.lock().await =
            Some(now + Duration::seconds(CURSOR_OVERLAY_RETRY_COOLDOWN_SECS));
    }

    pub async fn teardown_overlays(&self) {
        self.active_cursors.lock().await.clear();
    }
}

/// Truncates UTF-8 stdout safely up to 256 KiB and 60,000 chars without splitting multibyte UTF-8.
#[must_use]
pub fn truncate_agent_desktop_stdout(raw: &[u8]) -> String {
    let mut slice = if raw.len() > AGENT_DESKTOP_MAX_STDOUT_BYTES {
        &raw[..AGENT_DESKTOP_MAX_STDOUT_BYTES]
    } else {
        raw
    };
    while !slice.is_empty() && std::str::from_utf8(slice).is_err() {
        slice = &slice[..slice.len() - 1];
    }
    let text = std::str::from_utf8(slice).unwrap_or("");
    text.chars().take(AGENT_DESKTOP_MAX_OUTPUT_CHARS).collect()
}

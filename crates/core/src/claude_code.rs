use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use dictator_liberated_platform_common::{HostIdeBridge, PlatformError};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use tokio::sync::Mutex;

use crate::error::{CoreError, CoreResult};

pub const CLAUDE_STATUS_TIMEOUT_SECS: u64 = 20;
pub const CLAUDE_MAX_STEPS_RETAINED: usize = 40;
pub const CLAUDE_RECENT_STEPS_RETURNED: usize = 15;
pub const CLAUDE_STDERR_TAIL_BYTES: usize = 4_000;
pub const CLAUDE_MAX_JOB_SECS: u64 = 3 * 3600;
pub const CLAUDE_GRACE_KILL_SECS: u64 = 5;
pub const CLAUDE_SYNC_WAIT_SECS: u64 = 270;
pub const IDE_WORKSPACE_TIMEOUT_SECS: u64 = 60;
pub const IDE_OPEN_TIMEOUT_SECS: u64 = 180;

pub const STRIPPED_CLAUDE_ENV_VARS: [&str; 7] = [
    "ANTHROPIC_API_KEY",
    "ANTHROPIC_AUTH_TOKEN",
    "ANTHROPIC_BASE_URL",
    "CLAUDECODE",
    "CLAUDE_CODE_USE_BEDROCK",
    "CLAUDE_CODE_USE_VERTEX",
    "CLAUDE_CODE_USE_FOUNDRY",
];

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ClaudeCodeSettings {
    pub enabled: bool,
    pub per_task_confirmation: bool,
    pub allow_shell: bool,
    pub model_override: Option<String>,
    pub approved_folders: BTreeSet<PathBuf>,
}

impl Default for ClaudeCodeSettings {
    fn default() -> Self {
        Self {
            enabled: true,
            per_task_confirmation: true,
            allow_shell: false,
            model_override: None,
            approved_folders: BTreeSet::new(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ClaudeCodeStatusReport {
    pub binary_path: PathBuf,
    pub version: String,
    pub logged_in: bool,
    pub subscription_type: Option<String>,
    pub auth_method: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ClaudeStreamStep {
    pub kind: String,
    pub summary: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct ClaudeNdjsonTracker {
    pub session_id: Option<String>,
    pub all_steps: Vec<ClaudeStreamStep>,
    pub result_summary: Option<String>,
    pub total_turns: Option<u32>,
    pub is_error: bool,
    pub rate_limited: bool,
}

impl ClaudeNdjsonTracker {
    pub fn push_line(&mut self, line: &str) {
        let Ok(val) = serde_json::from_str::<Value>(line.trim()) else {
            return;
        };
        let ev_type = val.get("type").and_then(Value::as_str).unwrap_or("");
        match ev_type {
            "system" => {
                if let Some(sid) = val.get("session_id").and_then(Value::as_str) {
                    if is_valid_session_resume_id(sid) {
                        self.session_id = Some(sid.to_string());
                    }
                }
            }
            "assistant" => {
                let summary = val
                    .get("message")
                    .and_then(|m| m.get("content"))
                    .and_then(Value::as_array)
                    .and_then(|arr| arr.first())
                    .and_then(|blk| {
                        blk.get("name")
                            .and_then(Value::as_str)
                            .map(|n| format!("tool:{n}"))
                            .or_else(|| {
                                blk.get("text")
                                    .and_then(Value::as_str)
                                    .map(|t| t.chars().take(120).collect())
                            })
                    })
                    .unwrap_or_else(|| "assistant step".into());
                self.all_steps.push(ClaudeStreamStep {
                    kind: "assistant".into(),
                    summary,
                });
                if self.all_steps.len() > CLAUDE_MAX_STEPS_RETAINED {
                    let excess = self.all_steps.len() - CLAUDE_MAX_STEPS_RETAINED;
                    self.all_steps.drain(..excess);
                }
            }
            "result" => {
                self.result_summary = val
                    .get("result")
                    .and_then(Value::as_str)
                    .map(ToString::to_string);
                self.total_turns = val
                    .get("num_turns")
                    .and_then(Value::as_u64)
                    .map(|n| n as u32);
                self.is_error = val
                    .get("is_error")
                    .and_then(Value::as_bool)
                    .unwrap_or(false);
            }
            "rate_limit" => {
                self.rate_limited = true;
            }
            _ => {}
        }
    }

    #[must_use]
    pub fn latest_steps(&self) -> &[ClaudeStreamStep] {
        let start = self
            .all_steps
            .len()
            .saturating_sub(CLAUDE_RECENT_STEPS_RETURNED);
        &self.all_steps[start..]
    }
}

#[must_use]
pub fn is_valid_session_resume_id(raw: &str) -> bool {
    (8..=64).contains(&raw.len()) && raw.bytes().all(|b| b.is_ascii_hexdigit() || b == b'-')
}

/// Sanitizes environment for spawning local `claude` CLI subscription runtime.
#[must_use]
pub fn build_sanitized_claude_env(
    inherited: &BTreeMap<String, String>,
    extra_path_dirs: &[PathBuf],
) -> BTreeMap<String, String> {
    let mut out: BTreeMap<String, String> = inherited
        .iter()
        .filter(|(k, _)| !STRIPPED_CLAUDE_ENV_VARS.contains(&k.to_ascii_uppercase().as_str()))
        .map(|(k, v)| (k.clone(), v.clone()))
        .collect();
    if !extra_path_dirs.is_empty() {
        let joined_extra: Vec<String> = extra_path_dirs
            .iter()
            .map(|p| p.to_string_lossy().into_owned())
            .collect();
        let existing = out.get("PATH").cloned().unwrap_or_default();
        let combined = if existing.is_empty() {
            joined_extra.join(":")
        } else {
            format!("{}:{existing}", joined_extra.join(":"))
        };
        out.insert("PATH".into(), combined);
    }
    out
}

/// Validates and canonicalizes a project folder, rejecting broad/system directories (`/` , home, OS system,
/// `Desktop`, `Documents`, `Downloads`, etc.) and resolving project files to their parent folder.
pub fn validate_project_folder(
    requested: Option<&Path>,
    home_dir: Option<&Path>,
    ide_workspace: Option<&Path>,
) -> CoreResult<PathBuf> {
    let raw = requested.or(ide_workspace).ok_or_else(|| {
        CoreError::InvalidInput("no project folder or active IDE workspace".into())
    })?;
    let base = if raw.is_file() {
        raw.parent().unwrap_or(raw)
    } else {
        raw
    };
    let canonical = std::fs::canonicalize(base).map_err(|e| {
        CoreError::NotFound(format!(
            "project folder '{}' does not exist: {e}",
            base.display()
        ))
    })?;
    if !canonical.is_dir() {
        return Err(CoreError::InvalidInput(format!(
            "'{}' is not a directory",
            canonical.display()
        )));
    }

    let s = canonical.to_string_lossy().replace('\\', "/");
    let lower = s.trim_end_matches('/').to_ascii_lowercase();
    let forbidden_exact = [
        "",
        "/etc",
        "/usr",
        "/bin",
        "/sbin",
        "/var",
        "/system",
        "/library",
        "/applications",
        "c:/windows",
        "c:/program files",
        "c:/program files (x86)",
        "c:/users",
        "/users",
        "/home",
    ];
    if forbidden_exact.contains(&lower.as_str()) {
        return Err(CoreError::Security(format!(
            "broad/system folder '{}' forbidden for Claude Code CLI",
            canonical.display()
        )));
    }
    if let Some(home) = home_dir {
        let can_home = std::fs::canonicalize(home).unwrap_or_else(|_| home.to_path_buf());
        if canonical == can_home {
            return Err(CoreError::Security(
                "user home directory root forbidden for Claude Code CLI".into(),
            ));
        }
        for sub in ["Desktop", "Documents", "Downloads", "Library", ".config"] {
            if canonical == can_home.join(sub) {
                return Err(CoreError::Security(format!(
                    "broad user directory '{}' forbidden for Claude Code CLI",
                    canonical.display()
                )));
            }
        }
    }
    Ok(canonical)
}

/// Orchestrates Claude Code CLI invocations, per-folder concurrency locks, and optional IDE bridge.
pub struct ClaudeCodeCoordinator {
    active_folders: Mutex<BTreeSet<PathBuf>>,
    ide_bridge: Option<Arc<dyn HostIdeBridge>>,
}

impl Default for ClaudeCodeCoordinator {
    fn default() -> Self {
        Self::new(None)
    }
}

impl ClaudeCodeCoordinator {
    #[must_use]
    pub fn new(ide_bridge: Option<Arc<dyn HostIdeBridge>>) -> Self {
        Self {
            active_folders: Mutex::new(BTreeSet::new()),
            ide_bridge,
        }
    }

    pub fn needs_confirmation(
        &self,
        settings: &ClaudeCodeSettings,
        folder: &Path,
    ) -> CoreResult<()> {
        if !settings.enabled {
            return Err(CoreError::InvalidInput(
                "Claude Code integration disabled".into(),
            ));
        }
        if settings.per_task_confirmation || !settings.approved_folders.contains(folder) {
            return Ok(());
        }
        Ok(())
    }

    pub fn requires_prompt(&self, settings: &ClaudeCodeSettings, folder: &Path) -> bool {
        settings.per_task_confirmation || !settings.approved_folders.contains(folder)
    }

    pub async fn acquire_folder_lock(&self, canonical_folder: PathBuf) -> CoreResult<()> {
        let mut active = self.active_folders.lock().await;
        if !active.insert(canonical_folder.clone()) {
            return Err(CoreError::Conflict(format!(
                "another Claude Code job is already active in '{}'",
                canonical_folder.display()
            )));
        }
        Ok(())
    }

    pub async fn release_folder_lock(&self, canonical_folder: &Path) {
        self.active_folders.lock().await.remove(canonical_folder);
    }

    /// Queries optional `HostIdeBridge`; gracefully returns `Ok(None)` when absent or `UnsupportedOnPlatform`.
    pub async fn query_ide_workspace(&self) -> CoreResult<Option<PathBuf>> {
        let Some(bridge) = &self.ide_bridge else {
            return Ok(None);
        };
        let call = tokio::time::timeout(
            std::time::Duration::from_secs(IDE_WORKSPACE_TIMEOUT_SECS),
            bridge.call_workspace_tool("workspace_active_document", serde_json::json!({})),
        )
        .await;
        match call {
            Ok(Ok(val)) => Ok(val
                .get("workspace_path")
                .and_then(Value::as_str)
                .map(PathBuf::from)),
            Ok(Err(PlatformError::UnsupportedOnPlatform(_))) => Ok(None),
            Ok(Err(e)) if e.to_string().contains("unapproved") => {
                let open_res = tokio::time::timeout(
                    std::time::Duration::from_secs(IDE_OPEN_TIMEOUT_SECS),
                    bridge.call_workspace_tool("workspace_open", serde_json::json!({})),
                )
                .await
                .map_err(|_| CoreError::Timeout("IDE workspace_open timed out".into()))??;
                let _ = open_res;
                let retry = tokio::time::timeout(
                    std::time::Duration::from_secs(IDE_WORKSPACE_TIMEOUT_SECS),
                    bridge.call_workspace_tool("workspace_active_document", serde_json::json!({})),
                )
                .await
                .map_err(|_| CoreError::Timeout("IDE workspace retry timed out".into()))??;
                Ok(retry
                    .get("workspace_path")
                    .and_then(Value::as_str)
                    .map(PathBuf::from))
            }
            Ok(Err(e)) => Err(e.into()),
            Err(_) => Err(CoreError::Timeout(
                "IDE workspace query timed out (60s)".into(),
            )),
        }
    }
}

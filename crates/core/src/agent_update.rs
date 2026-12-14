use std::sync::Arc;
use std::time::Duration;

use dictator_liberated_platform_common::FsVolumeInspector;
use serde::{Deserialize, Serialize};
use tokio::sync::Mutex;

use crate::config::{HarnessConfig, StorageRoots};
use crate::error::{CoreError, CoreResult};
use crate::incidents::IncidentTracker;
use crate::persistence::PersistenceManager;
use crate::vm::{VmLifecycleManager, VmPhase};

pub const AGENT_UPDATE_STOP_TIMEOUT_SECS: u64 = 180; // 3m
pub const AGENT_UPDATE_SCRIPT_TIMEOUT_SECS: u64 = 20 * 60; // 20m
pub const AGENT_UPDATE_RESTART_TIMEOUT_SECS: u64 = 6 * 60; // 6m
pub const AGENT_UPDATE_VERSION_PROBES: usize = 4;
pub const AGENT_UPDATE_VERSION_PROBE_INTERVAL_SECS: u64 = 15;
pub const AGENT_UPDATE_MIN_FREE_BYTES: u64 = 2 * 1024 * 1024 * 1024; // 2 GiB
pub const NIGHTLY_WINDOW_START_HOUR: u32 = 2;
pub const NIGHTLY_WINDOW_END_HOUR: u32 = 6;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AgentUpdateCandidate {
    pub tag: String,
    pub commit_sha: String,
    pub release_notes: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct UpdateScriptOutcome {
    pub exit_code: i32,
    pub stderr: String,
}

impl UpdateScriptOutcome {
    /// Fetch/git exit codes 10 and 11 do not blame the upstream release tag.
    #[must_use]
    pub fn is_release_blamed(&self) -> bool {
        self.exit_code != 0 && self.exit_code != 10 && self.exit_code != 11
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PostUpdateCheckInput {
    pub probed_versions: Vec<String>,
    pub expected_mcp_servers: Vec<String>,
    pub actual_mcp_servers: Vec<String>,
    pub new_hermes_log_lines: Vec<String>,
    pub smoke_session_id: Option<String>,
    pub smoke_reply_text: String,
    pub expected_confirmation_word: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AgentUpdateResult {
    Succeeded {
        new_version: String,
    },
    RolledBack {
        reason: String,
        release_blamed_tag: Option<String>,
    },
}

/// Hermes guest agent self-update orchestrator with CoW 24h restore point,
/// 20m script timeout, 4x version probe, MCP parity, live smoke turn, and rollback.
pub struct AgentUpdateManager {
    persistence: Arc<PersistenceManager>,
    fs_inspector: Arc<dyn FsVolumeInspector>,
    vm_mgr: Arc<VmLifecycleManager>,
    incidents: Arc<IncidentTracker>,
    nightly_paused: Mutex<bool>,
}

impl AgentUpdateManager {
    #[must_use]
    pub fn new(
        persistence: Arc<PersistenceManager>,
        fs_inspector: Arc<dyn FsVolumeInspector>,
        vm_mgr: Arc<VmLifecycleManager>,
        incidents: Arc<IncidentTracker>,
    ) -> Self {
        Self {
            persistence,
            fs_inspector,
            vm_mgr,
            incidents,
            nightly_paused: Mutex::new(false),
        }
    }

    #[must_use]
    pub fn is_in_nightly_window(local_hour_0_23: u32) -> bool {
        (NIGHTLY_WINDOW_START_HOUR..NIGHTLY_WINDOW_END_HOUR).contains(&local_hour_0_23)
    }

    pub async fn should_run_nightly_update(
        &self,
        config: &HarnessConfig,
        candidate_tag: &str,
        local_hour: u32,
        active_chats: usize,
        active_tasks: usize,
    ) -> bool {
        if !config.auto_agent_update
            || *self.nightly_paused.lock().await
            || !Self::is_in_nightly_window(local_hour)
            || active_chats > 0
            || active_tasks > 0
        {
            return false;
        }
        config.last_failed_update_tag.as_deref() != Some(candidate_tag)
    }

    pub async fn perform_update<F, Fut>(
        &self,
        roots: &StorageRoots,
        config: &mut HarnessConfig,
        candidate: &AgentUpdateCandidate,
        run_script_and_probe: F,
    ) -> CoreResult<AgentUpdateResult>
    where
        F: FnOnce(AgentUpdateCandidate) -> Fut,
        Fut: std::future::Future<Output = CoreResult<(UpdateScriptOutcome, PostUpdateCheckInput)>>,
    {
        let phase = self.vm_mgr.phase().await;
        if phase != VmPhase::Ready && !(phase == VmPhase::Failed && config.gateway_blocked) {
            return Err(CoreError::Update(format!(
                "VM must be Ready (or Failed with gateway_blocked) for agent update, got {phase:?}"
            )));
        }

        if !config.gateway_blocked {
            if let Some(current) = &config.installed_agent_version {
                if current == &candidate.tag {
                    return Err(CoreError::Update(
                        "target version matches already installed version".into(),
                    ));
                }
            }
        }

        let caps = self
            .fs_inspector
            .inspect_volume(&roots.vm_storage_root)
            .await?;
        if caps.free_bytes < AGENT_UPDATE_MIN_FREE_BYTES {
            return Err(CoreError::Update(format!(
                "insufficient free space for agent update: {} < 2 GiB",
                caps.free_bytes
            )));
        }

        // 1. Stop VM & create 24h CoW/sparse pre-update restore point + interrupted marker
        self.vm_mgr
            .stop_vm(roots, Duration::from_secs(AGENT_UPDATE_STOP_TIMEOUT_SECS))
            .await?;

        if tokio::fs::try_exists(&roots.working_disk_path())
            .await
            .unwrap_or(false)
        {
            self.persistence
                .clone_cow_or_sparse(&roots.working_disk_path(), &roots.preupdate_disk_path())
                .await?;
        }
        self.persistence
            .write_bytes_atomic(
                &roots.update_in_progress_marker_path(),
                candidate.tag.as_bytes(),
            )
            .await?;

        // 2. Restart VM & pause integrity watch during update
        self.vm_mgr.set_integrity_paused(true).await;
        if let Err(err) = self.vm_mgr.start_vm(roots, config, false).await {
            self.vm_mgr.set_integrity_paused(false).await;
            return self
                .rollback(
                    roots,
                    config,
                    &format!("failed starting VM for update: {err}"),
                    Some(candidate.tag.clone()),
                )
                .await;
        }

        // 3. Execute 20m script + 6m restart + 4x version probe + MCP parity + log scan + live smoke turn
        let outcome = run_script_and_probe(candidate.clone()).await;
        self.vm_mgr.set_integrity_paused(false).await;

        let (script_out, check) = match outcome {
            Ok(pair) => pair,
            Err(err) => {
                return self
                    .rollback(
                        roots,
                        config,
                        &format!("update execution error: {err}"),
                        Some(candidate.tag.clone()),
                    )
                    .await;
            }
        };

        if script_out.exit_code != 0 {
            let blamed = script_out
                .is_release_blamed()
                .then(|| candidate.tag.clone());
            return self
                .rollback(
                    roots,
                    config,
                    &format!(
                        "update script exited {} ({})",
                        script_out.exit_code, script_out.stderr
                    ),
                    blamed,
                )
                .await;
        }

        if let Some(err_reason) = verify_post_update(&candidate.tag, &check) {
            return self
                .rollback(roots, config, &err_reason, Some(candidate.tag.clone()))
                .await;
        }

        // 4. Commit success
        let _ = tokio::fs::remove_file(&roots.update_in_progress_marker_path()).await;
        config.installed_agent_version = Some(candidate.tag.clone());
        config.installed_agent_commit = Some(candidate.commit_sha.clone());
        config.gateway_blocked = false;
        config.last_failed_update_tag = None;
        self.persistence
            .save_json_atomic(&roots.config_path(), config)
            .await?;

        Ok(AgentUpdateResult::Succeeded {
            new_version: candidate.tag.clone(),
        })
    }

    async fn rollback(
        &self,
        roots: &StorageRoots,
        config: &mut HarnessConfig,
        reason: &str,
        blamed_tag: Option<String>,
    ) -> CoreResult<AgentUpdateResult> {
        let _ = self
            .vm_mgr
            .stop_vm(roots, Duration::from_secs(AGENT_UPDATE_STOP_TIMEOUT_SECS))
            .await;

        if tokio::fs::try_exists(&roots.preupdate_disk_path())
            .await
            .unwrap_or(false)
        {
            self.persistence
                .clone_cow_or_sparse(&roots.preupdate_disk_path(), &roots.working_disk_path())
                .await?;
        }
        let _ = tokio::fs::remove_file(&roots.update_in_progress_marker_path()).await;

        if let Some(tag) = &blamed_tag {
            config.last_failed_update_tag = Some(tag.clone());
        }
        self.persistence
            .save_json_atomic(&roots.config_path(), config)
            .await?;
        *self.nightly_paused.lock().await = true;

        let _ = self
            .incidents
            .record("Agent update rolled back", reason, true)
            .await;

        let _ = self.vm_mgr.start_vm(roots, config, false).await;

        Ok(AgentUpdateResult::RolledBack {
            reason: reason.to_string(),
            release_blamed_tag: blamed_tag,
        })
    }

    pub async fn is_nightly_paused(&self) -> bool {
        *self.nightly_paused.lock().await
    }
}

#[must_use]
pub fn verify_post_update(expected_tag: &str, check: &PostUpdateCheckInput) -> Option<String> {
    if check.probed_versions.is_empty()
        || !check
            .probed_versions
            .iter()
            .take(AGENT_UPDATE_VERSION_PROBES)
            .any(|v| v == expected_tag)
    {
        return Some(format!(
            "version probe failed to observe expected tag '{expected_tag}'"
        ));
    }

    for expected in &check.expected_mcp_servers {
        if !check.actual_mcp_servers.iter().any(|a| a == expected) {
            return Some(format!("MCP parity check failed: missing '{expected}'"));
        }
    }

    for line in &check.new_hermes_log_lines {
        let lower = line.to_ascii_lowercase();
        if lower.contains("traceback (most recent call last)")
            || (lower.contains("mcp") && lower.contains("error"))
        {
            return Some(format!("Hermes post-update log error detected: {line}"));
        }
    }

    if check
        .smoke_session_id
        .as_deref()
        .is_none_or(|s| s.trim().is_empty())
    {
        return Some("live smoke turn missing valid session ID".into());
    }
    if !check
        .smoke_reply_text
        .to_ascii_lowercase()
        .contains(&check.expected_confirmation_word.to_ascii_lowercase())
    {
        return Some("live smoke turn failed confirmation word check".into());
    }

    None
}

use std::collections::BTreeSet;
use std::path::PathBuf;
use std::sync::Arc;

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use tokio::sync::Mutex;
use uuid::Uuid;

use crate::error::{CoreError, CoreResult};
use crate::persistence::PersistenceManager;

pub const MAX_CONCURRENT_USER_TASKS: usize = 3;
pub const MAX_CONCURRENT_DELEGATIONS: usize = 5;
pub const MAX_DELEGATION_DEPTH: u32 = 4;
pub const TASK_EXEC_TIMEOUT_SECS: u64 = 3_600;
pub const TASK_WAKE_TIMEOUT_SECS: u64 = 900;
pub const MAX_RETAINED_FINISHED_TASKS: usize = 50;
pub const MAX_TRANSCRIPT_ENTRIES: usize = 400;
pub const TRANSCRIPT_TEXT_CHUNK_CHARS: usize = 6_000;
pub const TRANSCRIPT_TOOL_OUTPUT_CHARS: usize = 800;
pub const TASK_MAX_CRASH_ATTEMPTS: u32 = 3;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum TaskStatus {
    Running,
    Finished,
    Failed,
    Stopped,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TaskTranscriptEntry {
    pub text: String,
    pub tool_output: Option<String>,
    pub recorded_at: DateTime<Utc>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BackgroundTask {
    pub id: String,
    pub chat_id: String,
    pub title: String,
    pub prompt: String,
    pub status: TaskStatus,
    pub is_delegation: bool,
    pub parent_task_id: Option<String>,
    pub target_agent_id: Option<String>,
    pub delegation_depth: u32,
    pub ancestor_agents: Vec<String>,
    pub attempts: u32,
    pub result_text: Option<String>,
    pub transcript: Vec<TaskTranscriptEntry>,
    pub created_at: DateTime<Utc>,
    pub finished_at: Option<DateTime<Utc>>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct TaskStore {
    pub tasks: Vec<BackgroundTask>,
}

/// Manages background tasks (`max 3` concurrent), delegations (`max 5`, depth `4`, cycle check),
/// crash recovery (`3` attempts), and recursive cascade cancellation.
pub struct BackgroundTaskManager {
    path: PathBuf,
    persistence: Arc<PersistenceManager>,
    lock: Mutex<()>,
}

impl BackgroundTaskManager {
    #[must_use]
    pub fn new(path: PathBuf, persistence: Arc<PersistenceManager>) -> Self {
        Self {
            path,
            persistence,
            lock: Mutex::new(()),
        }
    }

    pub async fn start_user_task(
        &self,
        chat_id: &str,
        title: &str,
        prompt: &str,
        eval_chat: bool,
        now: DateTime<Utc>,
    ) -> CoreResult<BackgroundTask> {
        if eval_chat {
            return Err(CoreError::InvalidInput(
                "user background tasks are forbidden in evaluation chats".into(),
            ));
        }

        let _guard = self.lock.lock().await;
        let mut store = self
            .persistence
            .load_json_resilient::<TaskStore>(&self.path, true)
            .await?
            .value;

        let active_user = store
            .tasks
            .iter()
            .filter(|t| !t.is_delegation && t.status == TaskStatus::Running)
            .count();
        if active_user >= MAX_CONCURRENT_USER_TASKS {
            return Err(CoreError::QuotaExceeded(format!(
                "concurrent background task limit ({MAX_CONCURRENT_USER_TASKS}) reached"
            )));
        }

        let clipped_prompt: String = prompt.chars().take(16_000).collect();
        let task = BackgroundTask {
            id: format!("tsk_{}", &Uuid::new_v4().simple().to_string()[..10]),
            chat_id: chat_id.to_string(),
            title: title.trim().to_string(),
            prompt: clipped_prompt,
            status: TaskStatus::Running,
            is_delegation: false,
            parent_task_id: None,
            target_agent_id: None,
            delegation_depth: 0,
            ancestor_agents: Vec::new(),
            attempts: 1,
            result_text: None,
            transcript: Vec::new(),
            created_at: now,
            finished_at: None,
        };
        store.tasks.push(task.clone());
        self.persistence
            .save_json_atomic(&self.path, &store)
            .await?;
        Ok(task)
    }

    pub async fn start_delegation(
        &self,
        chat_id: &str,
        caller_agent_id: &str,
        target_agent_id: &str,
        parent_task_id: Option<&str>,
        prompt: &str,
        now: DateTime<Utc>,
    ) -> CoreResult<BackgroundTask> {
        if caller_agent_id == target_agent_id {
            return Err(CoreError::InvalidInput(
                "self-delegation is forbidden".into(),
            ));
        }

        let _guard = self.lock.lock().await;
        let mut store = self
            .persistence
            .load_json_resilient::<TaskStore>(&self.path, true)
            .await?
            .value;

        let active_deleg = store
            .tasks
            .iter()
            .filter(|t| t.is_delegation && t.status == TaskStatus::Running)
            .count();
        if active_deleg >= MAX_CONCURRENT_DELEGATIONS {
            return Err(CoreError::QuotaExceeded(format!(
                "concurrent delegation limit ({MAX_CONCURRENT_DELEGATIONS}) reached"
            )));
        }

        let (depth, mut ancestors) = if let Some(pid) = parent_task_id {
            let parent = store
                .tasks
                .iter()
                .find(|t| t.id == pid)
                .ok_or_else(|| CoreError::NotFound(format!("parent task '{pid}' not found")))?;
            if parent.ancestor_agents.iter().any(|a| a == target_agent_id) {
                return Err(CoreError::InvalidInput(format!(
                    "delegation cycle detected for ancestor agent '{target_agent_id}'"
                )));
            }
            (parent.delegation_depth + 1, parent.ancestor_agents.clone())
        } else {
            (1, Vec::new())
        };

        if depth > MAX_DELEGATION_DEPTH {
            return Err(CoreError::InvalidInput(format!(
                "delegation depth {depth} exceeds maximum {MAX_DELEGATION_DEPTH}"
            )));
        }
        ancestors.push(caller_agent_id.to_string());

        let task = BackgroundTask {
            id: format!("del_{}", &Uuid::new_v4().simple().to_string()[..10]),
            chat_id: chat_id.to_string(),
            title: format!("Delegation to {target_agent_id}"),
            prompt: prompt.chars().take(16_000).collect(),
            status: TaskStatus::Running,
            is_delegation: true,
            parent_task_id: parent_task_id.map(ToString::to_string),
            target_agent_id: Some(target_agent_id.to_string()),
            delegation_depth: depth,
            ancestor_agents: ancestors,
            attempts: 1,
            result_text: None,
            transcript: Vec::new(),
            created_at: now,
            finished_at: None,
        };
        store.tasks.push(task.clone());
        self.persistence
            .save_json_atomic(&self.path, &store)
            .await?;
        Ok(task)
    }

    /// Recursively stops a task and all descendant delegations. Returns IDs stopped.
    pub async fn cascade_stop(
        &self,
        root_task_id: &str,
        now: DateTime<Utc>,
    ) -> CoreResult<Vec<String>> {
        let _guard = self.lock.lock().await;
        let mut store = self
            .persistence
            .load_json_resilient::<TaskStore>(&self.path, true)
            .await?
            .value;

        let mut to_stop = BTreeSet::new();
        to_stop.insert(root_task_id.to_string());
        loop {
            let mut added = false;
            for t in &store.tasks {
                if let Some(pid) = &t.parent_task_id {
                    if to_stop.contains(pid) && to_stop.insert(t.id.clone()) {
                        added = true;
                    }
                }
            }
            if !added {
                break;
            }
        }

        let mut stopped = Vec::new();
        for t in &mut store.tasks {
            if to_stop.contains(&t.id) && t.status == TaskStatus::Running {
                t.status = TaskStatus::Stopped;
                t.finished_at = Some(now);
                stopped.push(t.id.clone());
            }
        }
        if !stopped.is_empty() {
            self.persistence
                .save_json_atomic(&self.path, &store)
                .await?;
        }
        Ok(stopped)
    }

    /// On restart, running tasks resume up to `3` total attempts; the 4th interruption marks `Failed`.
    pub async fn recover_after_restart(
        &self,
        now: DateTime<Utc>,
    ) -> CoreResult<(Vec<String>, Vec<String>)> {
        let _guard = self.lock.lock().await;
        let mut store = self
            .persistence
            .load_json_resilient::<TaskStore>(&self.path, true)
            .await?
            .value;
        let mut resumed = Vec::new();
        let mut failed = Vec::new();

        for t in &mut store.tasks {
            if t.status == TaskStatus::Running {
                if t.attempts >= TASK_MAX_CRASH_ATTEMPTS {
                    t.status = TaskStatus::Failed;
                    t.finished_at = Some(now);
                    t.result_text = Some("exceeded 3 crash-recovery resume attempts".into());
                    failed.push(t.id.clone());
                } else {
                    t.attempts += 1;
                    resumed.push(t.id.clone());
                }
            }
        }
        self.persistence
            .save_json_atomic(&self.path, &store)
            .await?;
        Ok((resumed, failed))
    }

    pub async fn append_transcript(
        &self,
        task_id: &str,
        text: &str,
        tool_output: Option<&str>,
        now: DateTime<Utc>,
    ) -> CoreResult<()> {
        let _guard = self.lock.lock().await;
        let mut store = self
            .persistence
            .load_json_resilient::<TaskStore>(&self.path, true)
            .await?
            .value;
        if let Some(t) = store.tasks.iter_mut().find(|x| x.id == task_id) {
            t.transcript.push(TaskTranscriptEntry {
                text: text.chars().take(TRANSCRIPT_TEXT_CHUNK_CHARS).collect(),
                tool_output: tool_output
                    .map(|o| o.chars().take(TRANSCRIPT_TOOL_OUTPUT_CHARS).collect()),
                recorded_at: now,
            });
            if t.transcript.len() > MAX_TRANSCRIPT_ENTRIES {
                let excess = t.transcript.len() - MAX_TRANSCRIPT_ENTRIES;
                t.transcript.drain(0..excess);
            }
            self.persistence
                .save_json_atomic(&self.path, &store)
                .await?;
        }
        Ok(())
    }

    pub async fn complete_task(
        &self,
        task_id: &str,
        status: TaskStatus,
        result_text: Option<String>,
        now: DateTime<Utc>,
    ) -> CoreResult<()> {
        let _guard = self.lock.lock().await;
        let mut store = self
            .persistence
            .load_json_resilient::<TaskStore>(&self.path, true)
            .await?
            .value;
        if let Some(t) = store.tasks.iter_mut().find(|x| x.id == task_id) {
            t.status = status;
            t.result_text = result_text;
            t.finished_at = Some(now);
        }
        // Retain at most 50 finished/non-running tasks
        let non_running_count = store
            .tasks
            .iter()
            .filter(|t| t.status != TaskStatus::Running)
            .count();
        if non_running_count > MAX_RETAINED_FINISHED_TASKS {
            let mut to_drop = non_running_count - MAX_RETAINED_FINISHED_TASKS;
            store.tasks.retain(|t| {
                if to_drop > 0 && t.status != TaskStatus::Running {
                    to_drop -= 1;
                    false
                } else {
                    true
                }
            });
        }
        self.persistence.save_json_atomic(&self.path, &store).await
    }

    pub async fn list(&self) -> CoreResult<Vec<BackgroundTask>> {
        let _guard = self.lock.lock().await;
        let mut items = self
            .persistence
            .load_json_resilient::<TaskStore>(&self.path, true)
            .await?
            .value
            .tasks;
        items.reverse();
        Ok(items)
    }
}

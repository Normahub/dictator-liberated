use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::Arc;

use chrono::{DateTime, Duration, Utc};
use serde::{Deserialize, Serialize};
use tokio::sync::Mutex;

use crate::error::{CoreError, CoreResult};
use crate::persistence::PersistenceManager;

pub const GOAL_MAX_CONDITION_CHARS: usize = 4_000;
pub const GOAL_MIN_TURNS: u32 = 1;
pub const GOAL_MAX_TURNS: u32 = 100;
pub const GOAL_DEFAULT_TURNS: u32 = 25;
pub const GOAL_MIN_SECS: u64 = 60;
pub const GOAL_MAX_SECS: u64 = 86_400;
pub const GOAL_DEFAULT_SECS: u64 = 3 * 3600;
pub const GOAL_MAX_QUIET_TURNS: u32 = 3;
pub const GOAL_MAX_LOG_TURNS: usize = 24;
pub const GOAL_EVAL_LOG_MAX_CHARS: usize = 16_000;
pub const GOAL_RETRY_BACKOFF_SECS: [u64; 3] = [10, 30, 90];
pub const PLAN_MAX_STEPS: usize = 12;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum GoalVerdict {
    Met,
    Impossible,
    NotMet,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum GoalStatus {
    Active,
    PausedQuiet,
    PausedError,
    Met,
    Impossible,
    Exhausted,
    Cleared,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct GoalTurnRecord {
    pub summary: String,
    pub tool_names: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ChatGoal {
    pub chat_id: String,
    pub condition: String,
    pub max_turns: u32,
    pub turns_used: u32,
    pub quiet_turns: u32,
    pub retry_attempts: u32,
    pub status: GoalStatus,
    pub created_at: DateTime<Utc>,
    pub deadline_at: DateTime<Utc>,
    pub log: Vec<GoalTurnRecord>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct GoalStore {
    pub active: BTreeMap<String, ChatGoal>,
    pub last_finished: BTreeMap<String, ChatGoal>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PlanBlock {
    pub title: String,
    pub steps: Vec<String>,
}

impl PlanBlock {
    pub fn validate(&self) -> CoreResult<()> {
        if self.title.trim().is_empty() {
            return Err(CoreError::InvalidInput("plan title cannot be empty".into()));
        }
        if self.steps.is_empty() || self.steps.len() > PLAN_MAX_STEPS {
            return Err(CoreError::InvalidInput(format!(
                "plan must contain 1..={PLAN_MAX_STEPS} steps"
            )));
        }
        Ok(())
    }

    #[must_use]
    pub fn render_read_only_instructions(task: &str) -> String {
        format!(
            "[PLAN MODE - READ-ONLY] Inspect using non-mutating tools only. Refuse mutating actions until explicit user approval. Output a brief note plus a fenced plan block (title + up to {PLAN_MAX_STEPS} concrete steps).\nTask: {task}"
        )
    }
}

/// Manages `/goal` (`1..=100` turns, `60s..=86,400s`, 3-quiet pause, persistence across restarts) & `/plan`.
pub struct GoalManager {
    path: PathBuf,
    persistence: Arc<PersistenceManager>,
    lock: Mutex<()>,
}

impl GoalManager {
    #[must_use]
    pub fn new(path: PathBuf, persistence: Arc<PersistenceManager>) -> Self {
        Self {
            path,
            persistence,
            lock: Mutex::new(()),
        }
    }

    pub async fn start_goal(
        &self,
        chat_id: &str,
        condition: &str,
        max_turns: Option<u32>,
        time_limit_secs: Option<u64>,
        temporary_chat: bool,
        now: DateTime<Utc>,
    ) -> CoreResult<ChatGoal> {
        if temporary_chat {
            return Err(CoreError::InvalidInput(
                "/goal is disallowed in temporary chats".into(),
            ));
        }
        if condition.trim().is_empty() || condition.chars().count() > GOAL_MAX_CONDITION_CHARS {
            return Err(CoreError::InvalidInput(format!(
                "goal condition must be 1..={GOAL_MAX_CONDITION_CHARS} chars"
            )));
        }
        let turns = max_turns.unwrap_or(GOAL_DEFAULT_TURNS);
        if !(GOAL_MIN_TURNS..=GOAL_MAX_TURNS).contains(&turns) {
            return Err(CoreError::InvalidInput(format!(
                "goal max_turns must be {GOAL_MIN_TURNS}..={GOAL_MAX_TURNS}"
            )));
        }
        let secs = time_limit_secs.unwrap_or(GOAL_DEFAULT_SECS);
        if !(GOAL_MIN_SECS..=GOAL_MAX_SECS).contains(&secs) {
            return Err(CoreError::InvalidInput(format!(
                "goal time_limit_secs must be {GOAL_MIN_SECS}..={GOAL_MAX_SECS}"
            )));
        }

        let _guard = self.lock.lock().await;
        let mut store = self
            .persistence
            .load_json_resilient::<GoalStore>(&self.path, true)
            .await?
            .value;

        let goal = ChatGoal {
            chat_id: chat_id.to_string(),
            condition: condition.to_string(),
            max_turns: turns,
            turns_used: 0,
            quiet_turns: 0,
            retry_attempts: 0,
            status: GoalStatus::Active,
            created_at: now,
            deadline_at: now + Duration::seconds(secs as i64),
            log: Vec::new(),
        };
        store.active.insert(chat_id.to_string(), goal.clone());
        self.persistence
            .save_json_atomic(&self.path, &store)
            .await?;
        Ok(goal)
    }

    pub async fn record_turn_and_evaluate(
        &self,
        chat_id: &str,
        turn_text: &str,
        tools_used: Vec<String>,
        verdict: GoalVerdict,
        now: DateTime<Utc>,
    ) -> CoreResult<Option<ChatGoal>> {
        let _guard = self.lock.lock().await;
        let mut store = self
            .persistence
            .load_json_resilient::<GoalStore>(&self.path, true)
            .await?
            .value;

        let Some(goal) = store.active.get_mut(chat_id) else {
            return Ok(None);
        };

        goal.turns_used += 1;
        goal.retry_attempts = 0;
        if tools_used.is_empty() {
            goal.quiet_turns += 1;
        } else {
            goal.quiet_turns = 0;
        }

        goal.log.push(GoalTurnRecord {
            summary: middle_truncate(turn_text, 3_000),
            tool_names: tools_used.into_iter().take(30).collect(),
        });
        if goal.log.len() > GOAL_MAX_LOG_TURNS {
            let excess = goal.log.len() - GOAL_MAX_LOG_TURNS;
            goal.log.drain(0..excess);
        }

        match verdict {
            GoalVerdict::Met => goal.status = GoalStatus::Met,
            GoalVerdict::Impossible => goal.status = GoalStatus::Impossible,
            GoalVerdict::NotMet => {
                if goal.quiet_turns >= GOAL_MAX_QUIET_TURNS {
                    goal.status = GoalStatus::PausedQuiet;
                } else if goal.turns_used >= goal.max_turns || now >= goal.deadline_at {
                    goal.status = GoalStatus::Exhausted;
                }
            }
        }

        let updated = goal.clone();
        if matches!(
            updated.status,
            GoalStatus::Met | GoalStatus::Impossible | GoalStatus::Exhausted
        ) {
            store.active.remove(chat_id);
            store
                .last_finished
                .insert(chat_id.to_string(), updated.clone());
        }
        self.persistence
            .save_json_atomic(&self.path, &store)
            .await?;
        Ok(Some(updated))
    }

    /// Any subsequent user message unpauses a paused goal automatically.
    pub async fn unpause_on_user_message(&self, chat_id: &str) -> CoreResult<bool> {
        let _guard = self.lock.lock().await;
        let mut store = self
            .persistence
            .load_json_resilient::<GoalStore>(&self.path, true)
            .await?
            .value;
        if let Some(goal) = store.active.get_mut(chat_id) {
            if matches!(
                goal.status,
                GoalStatus::PausedQuiet | GoalStatus::PausedError
            ) {
                goal.status = GoalStatus::Active;
                goal.quiet_turns = 0;
                goal.retry_attempts = 0;
                self.persistence
                    .save_json_atomic(&self.path, &store)
                    .await?;
                return Ok(true);
            }
        }
        Ok(false)
    }

    pub async fn clear_goal(&self, chat_id: &str) -> CoreResult<bool> {
        let _guard = self.lock.lock().await;
        let mut store = self
            .persistence
            .load_json_resilient::<GoalStore>(&self.path, true)
            .await?
            .value;
        let removed = store.active.remove(chat_id);
        if let Some(mut g) = removed {
            g.status = GoalStatus::Cleared;
            store.last_finished.insert(chat_id.to_string(), g);
            self.persistence
                .save_json_atomic(&self.path, &store)
                .await?;
            return Ok(true);
        }
        Ok(false)
    }

    pub async fn get(&self, chat_id: &str) -> CoreResult<(Option<ChatGoal>, Option<ChatGoal>)> {
        let _guard = self.lock.lock().await;
        let store = self
            .persistence
            .load_json_resilient::<GoalStore>(&self.path, true)
            .await?
            .value;
        Ok((
            store.active.get(chat_id).cloned(),
            store.last_finished.get(chat_id).cloned(),
        ))
    }
}

fn middle_truncate(text: &str, max_chars: usize) -> String {
    let count = text.chars().count();
    if count <= max_chars {
        return text.to_string();
    }
    let half = (max_chars.saturating_sub(5)) / 2;
    let head: String = text.chars().take(half).collect();
    let tail: String = text.chars().skip(count - half).collect();
    format!("{head} ... {tail}")
}

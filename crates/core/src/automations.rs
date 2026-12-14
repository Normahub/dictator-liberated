use std::path::PathBuf;
use std::sync::Arc;

use chrono::{DateTime, Days, Duration, Utc};
use serde::{Deserialize, Serialize};
use tokio::sync::Mutex;
use uuid::Uuid;

use crate::error::{CoreError, CoreResult};
use crate::persistence::PersistenceManager;

pub const MAX_AUTOMATIONS_GLOBAL: usize = 30;
pub const WATCH_MIN_INTERVAL_MINS: u32 = 1;
pub const WATCH_MAX_INTERVAL_MINS: u32 = 1_440;
pub const WATCH_DEFAULT_INTERVAL_MINS: u32 = 5;
pub const SCHEDULE_MAX_DELAY_DAYS: i64 = 366;
pub const SCHEDULE_MAX_RECUR_DAYS: i64 = 31;
pub const SCHEDULE_MAX_PAST_GRACE_SECS: i64 = 60;
pub const AUTOMATION_TICK_SECS: u64 = 15;
pub const ONE_OFF_MAX_RETRIES: u32 = 3;
pub const ONE_OFF_RETRY_DELAY_SECS: i64 = 300; // 5m

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum AutomationKind {
    Watch {
        watched_chat_id: String,
        interval_mins: u32,
        last_seen_message_id: Option<i64>,
    },
    Schedule {
        recurring_interval_mins: u32, // 0 = one-off
    },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Automation {
    pub id: String,
    pub title: String,
    pub prompt: String,
    pub custom_agent_id: Option<String>,
    pub kind: AutomationKind,
    pub next_run_at: DateTime<Utc>,
    pub paused: bool,
    pub retry_count: u32,
    pub created_at: DateTime<Utc>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct AutomationStore {
    pub automations: Vec<Automation>,
}

/// Manages scheduled & watched automations (max `30` global, `15s` tick, DST wall-clock preservation).
pub struct AutomationManager {
    path: PathBuf,
    persistence: Arc<PersistenceManager>,
    lock: Mutex<()>,
}

impl AutomationManager {
    #[must_use]
    pub fn new(path: PathBuf, persistence: Arc<PersistenceManager>) -> Self {
        Self {
            path,
            persistence,
            lock: Mutex::new(()),
        }
    }

    pub async fn create_watch(
        &self,
        title: &str,
        prompt: &str,
        watched_chat_id: &str,
        interval_mins: Option<u32>,
        custom_agent_id: Option<String>,
        now: DateTime<Utc>,
    ) -> CoreResult<Automation> {
        let mins = interval_mins.unwrap_or(WATCH_DEFAULT_INTERVAL_MINS);
        if !(WATCH_MIN_INTERVAL_MINS..=WATCH_MAX_INTERVAL_MINS).contains(&mins) {
            return Err(CoreError::InvalidInput(format!(
                "watch interval must be {WATCH_MIN_INTERVAL_MINS}..={WATCH_MAX_INTERVAL_MINS} minutes"
            )));
        }
        self.insert_automation(
            title,
            prompt,
            custom_agent_id,
            AutomationKind::Watch {
                watched_chat_id: watched_chat_id.to_string(),
                interval_mins: mins,
                last_seen_message_id: None,
            },
            now,
            now,
        )
        .await
    }

    pub async fn create_schedule(
        &self,
        title: &str,
        prompt: &str,
        run_at: DateTime<Utc>,
        recurring_interval_mins: u32,
        custom_agent_id: Option<String>,
        now: DateTime<Utc>,
    ) -> CoreResult<Automation> {
        if run_at < now - Duration::seconds(SCHEDULE_MAX_PAST_GRACE_SECS) {
            return Err(CoreError::InvalidInput(
                "schedule timestamp cannot be > 60s in the past".into(),
            ));
        }
        if run_at > now + Duration::days(SCHEDULE_MAX_DELAY_DAYS) {
            return Err(CoreError::InvalidInput(format!(
                "schedule delay cannot exceed {SCHEDULE_MAX_DELAY_DAYS} days"
            )));
        }
        if i64::from(recurring_interval_mins) > SCHEDULE_MAX_RECUR_DAYS * 1_440 {
            return Err(CoreError::InvalidInput(format!(
                "recurring interval cannot exceed {SCHEDULE_MAX_RECUR_DAYS} days"
            )));
        }
        self.insert_automation(
            title,
            prompt,
            custom_agent_id,
            AutomationKind::Schedule {
                recurring_interval_mins,
            },
            run_at,
            now,
        )
        .await
    }

    async fn insert_automation(
        &self,
        title: &str,
        prompt: &str,
        custom_agent_id: Option<String>,
        kind: AutomationKind,
        next_run_at: DateTime<Utc>,
        now: DateTime<Utc>,
    ) -> CoreResult<Automation> {
        let _guard = self.lock.lock().await;
        let mut store = self
            .persistence
            .load_json_resilient::<AutomationStore>(&self.path, true)
            .await?
            .value;
        if store.automations.len() >= MAX_AUTOMATIONS_GLOBAL {
            return Err(CoreError::QuotaExceeded(format!(
                "global automations limit ({MAX_AUTOMATIONS_GLOBAL}) reached"
            )));
        }
        let item = Automation {
            id: format!("auto_{}", &Uuid::new_v4().simple().to_string()[..10]),
            title: title.trim().to_string(),
            prompt: prompt.to_string(),
            custom_agent_id,
            kind,
            next_run_at,
            paused: false,
            retry_count: 0,
            created_at: now,
        };
        store.automations.push(item.clone());
        self.persistence
            .save_json_atomic(&self.path, &store)
            .await?;
        Ok(item)
    }

    pub async fn set_paused(&self, id: &str, paused: bool) -> CoreResult<bool> {
        let _guard = self.lock.lock().await;
        let mut store = self
            .persistence
            .load_json_resilient::<AutomationStore>(&self.path, true)
            .await?
            .value;
        let Some(item) = store.automations.iter_mut().find(|a| a.id == id) else {
            return Ok(false);
        };
        item.paused = paused;
        self.persistence
            .save_json_atomic(&self.path, &store)
            .await?;
        Ok(true)
    }

    pub async fn remove(&self, id: &str) -> CoreResult<bool> {
        let _guard = self.lock.lock().await;
        let mut store = self
            .persistence
            .load_json_resilient::<AutomationStore>(&self.path, true)
            .await?
            .value;
        let before = store.automations.len();
        store.automations.retain(|a| a.id != id);
        let removed = store.automations.len() != before;
        if removed {
            self.persistence
                .save_json_atomic(&self.path, &store)
                .await?;
        }
        Ok(removed)
    }

    pub async fn cascade_remove_agent(&self, agent_id: &str) -> CoreResult<usize> {
        let _guard = self.lock.lock().await;
        let mut store = self
            .persistence
            .load_json_resilient::<AutomationStore>(&self.path, true)
            .await?
            .value;
        let before = store.automations.len();
        store
            .automations
            .retain(|a| a.custom_agent_id.as_deref() != Some(agent_id));
        let removed = before - store.automations.len();
        if removed > 0 {
            self.persistence
                .save_json_atomic(&self.path, &store)
                .await?;
        }
        Ok(removed)
    }

    pub async fn list(&self) -> CoreResult<Vec<Automation>> {
        let _guard = self.lock.lock().await;
        Ok(self
            .persistence
            .load_json_resilient::<AutomationStore>(&self.path, true)
            .await?
            .value
            .automations)
    }

    /// Advances recurring schedule preserving calendar-day multiples across DST.
    #[must_use]
    pub fn advance_schedule_timestamp(current: DateTime<Utc>, interval_mins: u32) -> DateTime<Utc> {
        if interval_mins.is_multiple_of(1_440) {
            let days = u64::from(interval_mins / 1_440);
            current
                .checked_add_days(Days::new(days))
                .unwrap_or_else(|| current + Duration::minutes(i64::from(interval_mins)))
        } else {
            current + Duration::minutes(i64::from(interval_mins))
        }
    }
}

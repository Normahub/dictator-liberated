use std::path::PathBuf;
use std::sync::Arc;

use chrono::{DateTime, Duration, Utc};
use serde::{Deserialize, Serialize};
use tokio::sync::Mutex;
use uuid::Uuid;

use crate::error::{CoreError, CoreResult};
use crate::persistence::PersistenceManager;

pub const TIMER_MIN_SECS: u64 = 1;
pub const TIMER_MAX_SECS: u64 = 86_400;
pub const MAX_PENDING_TIMERS_GLOBAL: usize = 50;
pub const TIMER_MAX_MESSAGE_CHARS: usize = 2_000;
pub const TIMER_TURN_CLOCK_MAX_SKEW_SECS: i64 = 30;
pub const TIMER_OUTBOX_HANDOFF_SECS: i64 = 60;
pub const TIMER_OFFLINE_DROP_SECS: i64 = 600;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ChatTimer {
    pub id: String,
    pub chat_id: String,
    pub message: String,
    pub eval_chat: bool,
    pub fire_at: DateTime<Utc>,
    pub created_at: DateTime<Utc>,
    pub delivered: bool,
    pub handed_to_outbox: bool,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct TimerStore {
    pub timers: Vec<ChatTimer>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TimerDeliveryDecision {
    DeliverNow(ChatTimer),
    RetryLater,
    HandoffToOutbox(ChatTimer),
    DropSilently,
}

/// Manages chat timers (`1..=86,400s`, max `50` global, `<= 2,000` chars, turn-clock alignment).
pub struct TimerManager {
    path: PathBuf,
    persistence: Arc<PersistenceManager>,
    lock: Mutex<()>,
}

impl TimerManager {
    #[must_use]
    pub fn new(path: PathBuf, persistence: Arc<PersistenceManager>) -> Self {
        Self {
            path,
            persistence,
            lock: Mutex::new(()),
        }
    }

    pub async fn schedule_timer(
        &self,
        chat_id: &str,
        delay_secs: u64,
        message: &str,
        turn_started_at: Option<DateTime<Utc>>,
        eval_chat: bool,
        now: DateTime<Utc>,
    ) -> CoreResult<ChatTimer> {
        if !(TIMER_MIN_SECS..=TIMER_MAX_SECS).contains(&delay_secs) {
            return Err(CoreError::InvalidInput(format!(
                "timer delay must be {TIMER_MIN_SECS}..={TIMER_MAX_SECS}s (longer schedules must use automations)"
            )));
        }
        if message.trim().is_empty() || message.chars().count() > TIMER_MAX_MESSAGE_CHARS {
            return Err(CoreError::InvalidInput(format!(
                "timer message must be 1..={TIMER_MAX_MESSAGE_CHARS} chars"
            )));
        }

        let _guard = self.lock.lock().await;
        let mut store = self
            .persistence
            .load_json_resilient::<TimerStore>(&self.path, true)
            .await?
            .value;
        store.timers.retain(|t| !t.delivered);

        if store.timers.len() >= MAX_PENDING_TIMERS_GLOBAL {
            return Err(CoreError::QuotaExceeded(format!(
                "global pending timer cap ({MAX_PENDING_TIMERS_GLOBAL}) reached"
            )));
        }

        // Turn-clock alignment (valid up to 30s)
        let anchor = match turn_started_at {
            Some(ts) if (now - ts).num_seconds().abs() <= TIMER_TURN_CLOCK_MAX_SKEW_SECS => ts,
            _ => now,
        };

        let timer = ChatTimer {
            id: format!("tmr_{}", &Uuid::new_v4().simple().to_string()[..10]),
            chat_id: chat_id.to_string(),
            message: message.to_string(),
            eval_chat,
            fire_at: anchor + Duration::seconds(delay_secs as i64),
            created_at: now,
            delivered: false,
            handed_to_outbox: false,
        };
        store.timers.push(timer.clone());
        self.persistence
            .save_json_atomic(&self.path, &store)
            .await?;
        Ok(timer)
    }

    #[must_use]
    pub fn evaluate_due_delivery(
        timer: &ChatTimer,
        client_online: bool,
        outbox_configured: bool,
        now: DateTime<Utc>,
    ) -> TimerDeliveryDecision {
        if timer.eval_chat {
            return TimerDeliveryDecision::DropSilently;
        }
        if client_online {
            return TimerDeliveryDecision::DeliverNow(timer.clone());
        }
        let overdue = (now - timer.fire_at).num_seconds();
        if outbox_configured && overdue >= TIMER_OUTBOX_HANDOFF_SECS {
            TimerDeliveryDecision::HandoffToOutbox(timer.clone())
        } else if overdue >= TIMER_OFFLINE_DROP_SECS {
            TimerDeliveryDecision::DropSilently
        } else {
            TimerDeliveryDecision::RetryLater
        }
    }

    pub async fn pending_count(&self) -> CoreResult<usize> {
        let _guard = self.lock.lock().await;
        let store = self
            .persistence
            .load_json_resilient::<TimerStore>(&self.path, true)
            .await?
            .value;
        Ok(store.timers.iter().filter(|t| !t.delivered).count())
    }
}

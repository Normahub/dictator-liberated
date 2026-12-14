use std::path::PathBuf;
use std::sync::Arc;

use chrono::{DateTime, Duration, Utc};
use serde::{Deserialize, Serialize};
use tokio::sync::Mutex;
use uuid::Uuid;

use crate::error::CoreResult;
use crate::persistence::PersistenceManager;

pub const PENDING_MAX_ATTEMPTS: u32 = 3;
pub const PENDING_MAX_AGE_SECS: i64 = 6 * 3600; // 6 hours
pub const PENDING_BACKOFF_STEP_SECS: i64 = 10; // 10s * attempt

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PendingRequest {
    pub id: String,
    pub chat_id: String,
    pub user_prompt: String,
    pub agent_link_instance_id: String,
    pub attempts: u32,
    pub created_at: DateTime<Utc>,
    pub next_retry_at: DateTime<Utc>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct PendingRequestStore {
    pub items: Vec<PendingRequest>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ReplayAction {
    ReconnectCheckPrompt(String),
    RestartRecoveryPrompt(String),
}

/// Persistent crash-recovery queue for interrupted requests (`max 3` attempts, `6h` max age, `10s * attempt`).
pub struct PendingRecoveryManager {
    path: PathBuf,
    persistence: Arc<PersistenceManager>,
    current_instance_id: String,
    lock: Mutex<()>,
}

impl PendingRecoveryManager {
    #[must_use]
    pub fn new(
        path: PathBuf,
        persistence: Arc<PersistenceManager>,
        current_instance_id: String,
    ) -> Self {
        Self {
            path,
            persistence,
            current_instance_id,
            lock: Mutex::new(()),
        }
    }

    pub async fn enqueue(
        &self,
        chat_id: &str,
        user_prompt: &str,
        now: DateTime<Utc>,
    ) -> CoreResult<PendingRequest> {
        let _guard = self.lock.lock().await;
        let mut store = self
            .persistence
            .load_json_resilient::<PendingRequestStore>(&self.path, true)
            .await?
            .value;
        let req = PendingRequest {
            id: Uuid::new_v4().to_string(),
            chat_id: chat_id.to_string(),
            user_prompt: user_prompt.to_string(),
            agent_link_instance_id: self.current_instance_id.clone(),
            attempts: 0,
            created_at: now,
            next_retry_at: now,
        };
        store.items.push(req.clone());
        self.persistence
            .save_json_atomic(&self.path, &store)
            .await?;
        Ok(req)
    }

    /// Claims the next due request (`next_retry_at <= now`), pruning expired (`> 6h`) or exhausted (`>= 3` attempts) entries.
    pub async fn claim_due_for_replay(
        &self,
        now: DateTime<Utc>,
    ) -> CoreResult<(Option<(PendingRequest, ReplayAction)>, Vec<PendingRequest>)> {
        let _guard = self.lock.lock().await;
        let mut store = self
            .persistence
            .load_json_resilient::<PendingRequestStore>(&self.path, true)
            .await?
            .value;

        let cutoff = now - Duration::seconds(PENDING_MAX_AGE_SECS);
        let mut permanently_failed = Vec::new();
        let mut kept = Vec::new();
        for item in store.items {
            if item.created_at < cutoff || item.attempts >= PENDING_MAX_ATTEMPTS {
                permanently_failed.push(item);
            } else {
                kept.push(item);
            }
        }
        store.items = kept;

        let mut claimed = None;
        if let Some(pos) = store.items.iter().position(|r| r.next_retry_at <= now) {
            let item = &mut store.items[pos];
            item.attempts += 1;
            item.next_retry_at =
                now + Duration::seconds(PENDING_BACKOFF_STEP_SECS * i64::from(item.attempts));

            let action = if item.agent_link_instance_id == self.current_instance_id {
                ReplayAction::ReconnectCheckPrompt(format!(
                    "[reconnect-check] Continuing interrupted request: {}",
                    item.user_prompt
                ))
            } else {
                ReplayAction::RestartRecoveryPrompt(format!(
                    "[restart-recovery] Resuming request after restart: {}",
                    item.user_prompt
                ))
            };
            claimed = Some((item.clone(), action));
        }

        self.persistence
            .save_json_atomic(&self.path, &store)
            .await?;
        Ok((claimed, permanently_failed))
    }

    /// Refunds an attempt when replay fails due to transport/not-ready errors.
    pub async fn refund_attempt(&self, id: &str, now: DateTime<Utc>) -> CoreResult<()> {
        let _guard = self.lock.lock().await;
        let mut store = self
            .persistence
            .load_json_resilient::<PendingRequestStore>(&self.path, true)
            .await?
            .value;
        if let Some(item) = store.items.iter_mut().find(|r| r.id == id) {
            item.attempts = item.attempts.saturating_sub(1);
            item.next_retry_at = now + Duration::seconds(PENDING_BACKOFF_STEP_SECS);
            self.persistence
                .save_json_atomic(&self.path, &store)
                .await?;
        }
        Ok(())
    }

    pub async fn complete_or_cancel_for_chat(&self, chat_id: &str) -> CoreResult<usize> {
        let _guard = self.lock.lock().await;
        let mut store = self
            .persistence
            .load_json_resilient::<PendingRequestStore>(&self.path, true)
            .await?
            .value;
        let before = store.items.len();
        store.items.retain(|r| r.chat_id != chat_id);
        let removed = before - store.items.len();
        if removed > 0 {
            self.persistence
                .save_json_atomic(&self.path, &store)
                .await?;
        }
        Ok(removed)
    }

    pub async fn list(&self) -> CoreResult<Vec<PendingRequest>> {
        let _guard = self.lock.lock().await;
        Ok(self
            .persistence
            .load_json_resilient::<PendingRequestStore>(&self.path, true)
            .await?
            .value
            .items)
    }
}

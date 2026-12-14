use std::path::PathBuf;
use std::sync::Arc;

use chrono::{DateTime, Duration, Utc};
use serde::{Deserialize, Serialize};
use tokio::sync::Mutex;
use uuid::Uuid;

use crate::error::{CoreError, CoreResult};
use crate::persistence::PersistenceManager;

pub const MAX_LOOPS_PER_CHAT: usize = 10;
pub const MAX_LOOPS_GLOBAL: usize = 50;
pub const LOOP_MIN_INTERVAL_SECS: u64 = 60;
pub const LOOP_MAX_LIFETIME_SECS: u64 = 7 * 86_400; // 7 days
pub const LOOP_SELF_PACED_MIN_DELAY_SECS: u64 = 60;
pub const LOOP_SELF_PACED_MAX_DELAY_SECS: u64 = 3_600;
pub const LOOP_FALLBACK_OMISSION_DELAY_SECS: u64 = 20 * 60;
pub const LOOP_REASON_MAX_CHARS: usize = 160;
pub const LOOP_MAX_CONSECUTIVE_FAILURES: u32 = 3;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum LoopPaceKind {
    FixedSecs(u64),
    SelfPaced,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ChatLoop {
    pub id: String,
    pub chat_id: String,
    pub title: String,
    pub prompt: String,
    pub custom_agent_id: Option<String>,
    pub pace: LoopPaceKind,
    pub run_count: u32,
    pub quiet_count: u32,
    pub consecutive_failures: u32,
    pub omitted_schedule_once: bool,
    pub created_at: DateTime<Utc>,
    pub expires_at: DateTime<Utc>,
    pub next_run_at: DateTime<Utc>,
    pub stopped: bool,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct LoopStore {
    pub loops: Vec<ChatLoop>,
}

/// Manages `/loop` (`10`/chat, `50` global, `60s..=7d`, fixed jitter & self-paced fallback).
pub struct LoopManager {
    path: PathBuf,
    persistence: Arc<PersistenceManager>,
    lock: Mutex<()>,
}

impl LoopManager {
    #[must_use]
    pub fn new(path: PathBuf, persistence: Arc<PersistenceManager>) -> Self {
        Self {
            path,
            persistence,
            lock: Mutex::new(()),
        }
    }

    pub async fn create_loop(
        &self,
        chat_id: &str,
        title: &str,
        prompt: &str,
        custom_agent_id: Option<String>,
        pace: LoopPaceKind,
        now: DateTime<Utc>,
    ) -> CoreResult<ChatLoop> {
        let normalized_pace = match pace {
            LoopPaceKind::FixedSecs(secs) => {
                if !(LOOP_MIN_INTERVAL_SECS..=LOOP_MAX_LIFETIME_SECS).contains(&secs) {
                    return Err(CoreError::InvalidInput(format!(
                        "fixed loop interval must be {LOOP_MIN_INTERVAL_SECS}..={LOOP_MAX_LIFETIME_SECS}s"
                    )));
                }
                // Round up to whole minutes
                let mins = secs.div_ceil(60);
                LoopPaceKind::FixedSecs(mins * 60)
            }
            LoopPaceKind::SelfPaced => LoopPaceKind::SelfPaced,
        };

        let _guard = self.lock.lock().await;
        let mut store = self
            .persistence
            .load_json_resilient::<LoopStore>(&self.path, true)
            .await?
            .value;
        store.loops.retain(|l| !l.stopped && now < l.expires_at);

        if store.loops.len() >= MAX_LOOPS_GLOBAL {
            return Err(CoreError::QuotaExceeded(format!(
                "global loop limit ({MAX_LOOPS_GLOBAL}) reached"
            )));
        }
        let chat_count = store.loops.iter().filter(|l| l.chat_id == chat_id).count();
        if chat_count >= MAX_LOOPS_PER_CHAT {
            return Err(CoreError::QuotaExceeded(format!(
                "per-chat loop limit ({MAX_LOOPS_PER_CHAT}) reached"
            )));
        }

        let lp = ChatLoop {
            id: format!("loop_{}", &Uuid::new_v4().simple().to_string()[..10]),
            chat_id: chat_id.to_string(),
            title: title.trim().to_string(),
            prompt: prompt.to_string(),
            custom_agent_id,
            pace: normalized_pace,
            run_count: 0,
            quiet_count: 0,
            consecutive_failures: 0,
            omitted_schedule_once: false,
            created_at: now,
            expires_at: now + Duration::seconds(LOOP_MAX_LIFETIME_SECS as i64),
            next_run_at: now,
            stopped: false,
        };
        store.loops.push(lp.clone());
        self.persistence
            .save_json_atomic(&self.path, &store)
            .await?;
        Ok(lp)
    }

    pub async fn stop_loop(
        &self,
        chat_id: &str,
        loop_id: Option<&str>,
        all: bool,
    ) -> CoreResult<usize> {
        let _guard = self.lock.lock().await;
        let mut store = self
            .persistence
            .load_json_resilient::<LoopStore>(&self.path, true)
            .await?
            .value;
        let mut stopped = 0;
        for lp in &mut store.loops {
            if lp.chat_id == chat_id
                && !lp.stopped
                && (all || loop_id.is_some_and(|id| lp.id == id))
            {
                lp.stopped = true;
                stopped += 1;
            }
        }
        if stopped > 0 {
            self.persistence
                .save_json_atomic(&self.path, &store)
                .await?;
        }
        Ok(stopped)
    }

    pub async fn stop_for_deleted_agent(&self, agent_id: &str) -> CoreResult<usize> {
        let _guard = self.lock.lock().await;
        let mut store = self
            .persistence
            .load_json_resilient::<LoopStore>(&self.path, true)
            .await?
            .value;
        let mut stopped = 0;
        for lp in &mut store.loops {
            if lp.custom_agent_id.as_deref() == Some(agent_id) && !lp.stopped {
                lp.stopped = true;
                stopped += 1;
            }
        }
        if stopped > 0 {
            self.persistence
                .save_json_atomic(&self.path, &store)
                .await?;
        }
        Ok(stopped)
    }

    pub async fn list_for_chat(&self, chat_id: &str) -> CoreResult<Vec<ChatLoop>> {
        let _guard = self.lock.lock().await;
        let store = self
            .persistence
            .load_json_resilient::<LoopStore>(&self.path, true)
            .await?
            .value;
        Ok(store
            .loops
            .into_iter()
            .filter(|l| l.chat_id == chat_id && !l.stopped)
            .collect())
    }

    /// Computes fixed-pace jitter bounded by `[0, min(120s, interval/10)]` for intervals `> 60s`.
    #[must_use]
    pub fn fixed_pace_jitter_secs(interval_secs: u64, rand_byte: u8) -> u64 {
        if interval_secs <= 60 {
            return 0;
        }
        let max_jitter = 120_u64.min(interval_secs / 10);
        if max_jitter == 0 {
            0
        } else {
            u64::from(rand_byte) % (max_jitter + 1)
        }
    }

    /// Applies self-paced scheduling rules: omission falls back once to 20m, terminates on 2nd omission.
    pub fn apply_self_paced_schedule(
        lp: &mut ChatLoop,
        requested_delay_secs: Option<u64>,
        reason: Option<&str>,
        stop_requested: bool,
        now: DateTime<Utc>,
    ) -> CoreResult<()> {
        if let Some(r) = reason {
            if r.chars().count() > LOOP_REASON_MAX_CHARS {
                return Err(CoreError::InvalidInput(format!(
                    "loop schedule reason exceeds {LOOP_REASON_MAX_CHARS} chars"
                )));
            }
        }
        if stop_requested {
            lp.stopped = true;
            return Ok(());
        }
        match requested_delay_secs {
            Some(d) => {
                if !(LOOP_SELF_PACED_MIN_DELAY_SECS..=LOOP_SELF_PACED_MAX_DELAY_SECS).contains(&d) {
                    return Err(CoreError::InvalidInput(format!(
                        "self-paced delay must be {LOOP_SELF_PACED_MIN_DELAY_SECS}..={LOOP_SELF_PACED_MAX_DELAY_SECS}s"
                    )));
                }
                lp.omitted_schedule_once = false;
                lp.next_run_at = now + Duration::seconds(d as i64);
            }
            None => {
                if lp.omitted_schedule_once {
                    lp.stopped = true;
                } else {
                    lp.omitted_schedule_once = true;
                    lp.next_run_at =
                        now + Duration::seconds(LOOP_FALLBACK_OMISSION_DELAY_SECS as i64);
                }
            }
        }
        Ok(())
    }
}

use std::collections::{BTreeMap, VecDeque};

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use tokio::sync::Mutex;
use uuid::Uuid;

use crate::error::{CoreError, CoreResult};

pub const MAX_QUEUED_TURNS_PER_CHAT: usize = 32;
pub const MAX_TURN_TEXT_BYTES: usize = 2 * 1024 * 1024; // 2 MiB
pub const MAX_OUTBOX_ITEMS: usize = 40;
pub const MAX_OUTBOX_ATTEMPTS: u32 = 12;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct QueuedTurn {
    pub turn_id: String,
    pub chat_id: String,
    pub predecessor_turn_id: String,
    pub client_turn_uuid: Uuid,
    pub revision_uuid: Uuid,
    pub text: String,
    pub started: bool,
    pub cancelled: bool,
    pub created_at: DateTime<Utc>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct EnqueueOutcome {
    pub turn: QueuedTurn,
    pub deduplicated: bool,
    pub queue_position: usize,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ChangeTurnOutcome {
    pub changed: bool,
    pub idempotent_hit: bool,
    pub removed: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct OutboxItem {
    pub id: String,
    pub chat_id: String,
    pub payload_text: String,
    pub attempts: u32,
    pub enqueued_at: DateTime<Utc>,
}

/// Editable Turn Queue (`<= 32` queued turns/chat, `<= 2 MiB` text, idempotent enqueue & edit)
/// paired with Persistent FIFO Outbox (`<= 40` items, `<= 12` attempts).
pub struct TurnQueueManager {
    queues: Mutex<BTreeMap<String, Vec<QueuedTurn>>>,
    outbox: Mutex<VecDeque<OutboxItem>>,
}

impl Default for TurnQueueManager {
    fn default() -> Self {
        Self::new()
    }
}

impl TurnQueueManager {
    #[must_use]
    pub fn new() -> Self {
        Self {
            queues: Mutex::new(BTreeMap::new()),
            outbox: Mutex::new(VecDeque::with_capacity(MAX_OUTBOX_ITEMS)),
        }
    }

    #[allow(clippy::too_many_arguments)]
    pub async fn enqueue(
        &self,
        chat_id: &str,
        predecessor_turn_id: &str,
        client_turn_uuid: Uuid,
        text: &str,
        streaming_enabled: bool,
        predecessor_in_memory_same_chat: bool,
        now: DateTime<Utc>,
    ) -> CoreResult<EnqueueOutcome> {
        if !streaming_enabled {
            return Err(CoreError::InvalidInput(
                "turn queueing requires streaming enabled".into(),
            ));
        }
        if text.is_empty() || text.len() > MAX_TURN_TEXT_BYTES {
            return Err(CoreError::InvalidInput(format!(
                "queued turn text must be 1..={MAX_TURN_TEXT_BYTES} bytes"
            )));
        }
        if !predecessor_in_memory_same_chat {
            return Err(CoreError::NotFound(
                "predecessor turn not active in memory for this chat".into(),
            ));
        }

        let mut queues = self.queues.lock().await;
        let list = queues.entry(chat_id.to_string()).or_default();

        if let Some((idx, existing)) = list
            .iter()
            .enumerate()
            .find(|(_, t)| t.client_turn_uuid == client_turn_uuid)
        {
            return Ok(EnqueueOutcome {
                turn: existing.clone(),
                deduplicated: true,
                queue_position: idx + 1,
            });
        }

        let active_queued = list.iter().filter(|t| !t.started && !t.cancelled).count();
        if active_queued >= MAX_QUEUED_TURNS_PER_CHAT {
            return Err(CoreError::QuotaExceeded(format!(
                "editable turn queue full ({MAX_QUEUED_TURNS_PER_CHAT} turns)"
            )));
        }

        let turn = QueuedTurn {
            turn_id: Uuid::new_v4().to_string(),
            chat_id: chat_id.to_string(),
            predecessor_turn_id: predecessor_turn_id.to_string(),
            client_turn_uuid,
            revision_uuid: client_turn_uuid,
            text: text.to_string(),
            started: false,
            cancelled: false,
            created_at: now,
        };
        list.push(turn.clone());
        let pos = list.len();
        Ok(EnqueueOutcome {
            turn,
            deduplicated: false,
            queue_position: pos,
        })
    }

    pub async fn change(
        &self,
        chat_id: &str,
        turn_id: &str,
        revision_uuid: Uuid,
        remove: bool,
        new_text: Option<&str>,
    ) -> CoreResult<ChangeTurnOutcome> {
        if !remove {
            let txt = new_text.unwrap_or("");
            if txt.is_empty() || txt.len() > MAX_TURN_TEXT_BYTES {
                return Err(CoreError::InvalidInput(
                    "replacement text must be 1..=2 MiB".into(),
                ));
            }
        }

        let mut queues = self.queues.lock().await;
        let Some(list) = queues.get_mut(chat_id) else {
            return Ok(ChangeTurnOutcome {
                changed: false,
                idempotent_hit: false,
                removed: false,
            });
        };
        let Some(turn) = list.iter_mut().find(|t| t.turn_id == turn_id) else {
            return Ok(ChangeTurnOutcome {
                changed: false,
                idempotent_hit: false,
                removed: false,
            });
        };

        if turn.revision_uuid == revision_uuid {
            return Ok(ChangeTurnOutcome {
                changed: true,
                idempotent_hit: true,
                removed: turn.cancelled,
            });
        }

        if turn.started || turn.cancelled {
            return Ok(ChangeTurnOutcome {
                changed: false,
                idempotent_hit: false,
                removed: false,
            });
        }

        turn.revision_uuid = revision_uuid;
        if remove {
            turn.cancelled = true;
            return Ok(ChangeTurnOutcome {
                changed: true,
                idempotent_hit: false,
                removed: true,
            });
        }
        turn.text = new_text.unwrap_or_default().to_string();
        Ok(ChangeTurnOutcome {
            changed: true,
            idempotent_hit: false,
            removed: false,
        })
    }

    pub async fn mark_started(&self, chat_id: &str, turn_id: &str) -> bool {
        let mut queues = self.queues.lock().await;
        if let Some(list) = queues.get_mut(chat_id) {
            if let Some(turn) = list
                .iter_mut()
                .find(|t| t.turn_id == turn_id && !t.cancelled)
            {
                turn.started = true;
                return true;
            }
        }
        false
    }

    pub async fn list_for_chat(&self, chat_id: &str) -> Vec<QueuedTurn> {
        self.queues
            .lock()
            .await
            .get(chat_id)
            .cloned()
            .unwrap_or_default()
    }

    // --- Persistent FIFO Outbox (<= 40 items) ---

    pub async fn push_outbox(
        &self,
        chat_id: &str,
        payload_text: &str,
        now: DateTime<Utc>,
    ) -> OutboxItem {
        let mut outbox = self.outbox.lock().await;
        while outbox.len() >= MAX_OUTBOX_ITEMS {
            outbox.pop_front();
        }
        let item = OutboxItem {
            id: Uuid::new_v4().to_string(),
            chat_id: chat_id.to_string(),
            payload_text: payload_text.to_string(),
            attempts: 0,
            enqueued_at: now,
        };
        outbox.push_back(item.clone());
        item
    }

    #[must_use]
    pub fn outbox_backoff_secs(refusals: u32) -> u64 {
        (5_u64.saturating_mul(u64::from(refusals))).min(30)
    }

    pub async fn drain_next_outbox(&self) -> Option<OutboxItem> {
        self.outbox.lock().await.front().cloned()
    }

    pub async fn ack_outbox_front(&self, id: &str) -> bool {
        let mut outbox = self.outbox.lock().await;
        if outbox.front().is_some_and(|i| i.id == id) {
            outbox.pop_front();
            true
        } else {
            false
        }
    }

    pub async fn record_outbox_failure(&self, id: &str) -> bool {
        let mut outbox = self.outbox.lock().await;
        if let Some(front) = outbox.front_mut() {
            if front.id == id {
                front.attempts = front.attempts.saturating_add(1);
                if front.attempts >= MAX_OUTBOX_ATTEMPTS {
                    outbox.pop_front();
                    return false;
                }
                return true;
            }
        }
        false
    }

    pub async fn outbox_len(&self) -> usize {
        self.outbox.lock().await.len()
    }
}

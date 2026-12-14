use std::collections::{HashMap, VecDeque};

use chrono::{DateTime, Duration, Utc};
use serde::{Deserialize, Serialize};
use tokio::sync::Mutex;

pub const REPLAY_TEXT_CAP_BYTES: usize = 400_000;
pub const REPLAY_MAX_EVENTS: usize = 2_000;
pub const REPLAY_CLEAR_AFTER_FINISH_SECS: i64 = 15 * 60; // 15m
pub const REPLAY_PURGE_RECORD_SECS: i64 = 24 * 3600; // 24h
pub const REATTACH_MAX_SECS: u64 = 3_600;
pub const REATTACH_HANGUP_POLL_SECS: u64 = 5;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum LiveTurnState {
    Queued,
    Running,
    Done,
    Failed,
    Stopped,
    Saved,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReplayEvent {
    pub seq: u64,
    pub kind: String,
    pub tool_call_id: Option<String>,
    pub payload: serde_json::Value,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TurnReplayRecord {
    pub turn_id: String,
    pub chat_id: String,
    pub state: LiveTurnState,
    pub text_buffer: String,
    pub text_truncated_full: bool,
    pub events: VecDeque<ReplayEvent>,
    pub next_seq: u64,
    pub final_payload: Option<serde_json::Value>,
    pub finished_at: Option<DateTime<Utc>>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReattachSlice {
    pub turn_id: String,
    pub state: LiveTurnState,
    pub missed_text: String,
    pub missed_events: Vec<ReplayEvent>,
    pub text_truncated_full: bool,
    pub final_payload: Option<serde_json::Value>,
}

/// Streaming NDJSON replay buffer (`400 KB` UTF-8 text cap + `2,000` events, `3,600s` reattach).
pub struct ReplayBufferStore {
    turns: Mutex<HashMap<String, TurnReplayRecord>>,
}

impl Default for ReplayBufferStore {
    fn default() -> Self {
        Self::new()
    }
}

impl ReplayBufferStore {
    #[must_use]
    pub fn new() -> Self {
        Self {
            turns: Mutex::new(HashMap::new()),
        }
    }

    pub async fn create_turn(&self, turn_id: &str, chat_id: &str, state: LiveTurnState) {
        let rec = TurnReplayRecord {
            turn_id: turn_id.to_string(),
            chat_id: chat_id.to_string(),
            state,
            text_buffer: String::new(),
            text_truncated_full: false,
            events: VecDeque::new(),
            next_seq: 1,
            final_payload: None,
            finished_at: None,
        };
        self.turns.lock().await.insert(turn_id.to_string(), rec);
    }

    /// Appends delta text up to the 400,000-byte UTF-8 boundary cap (latching `text_truncated_full`).
    pub async fn append_text_delta(&self, turn_id: &str, delta: &str) {
        let mut map = self.turns.lock().await;
        let Some(rec) = map.get_mut(turn_id) else {
            return;
        };
        if rec.text_truncated_full {
            return;
        }
        let remaining = REPLAY_TEXT_CAP_BYTES.saturating_sub(rec.text_buffer.len());
        if delta.len() <= remaining {
            rec.text_buffer.push_str(delta);
        } else {
            // Back off to valid UTF-8 scalar boundary
            let mut end = remaining;
            while end > 0 && !delta.is_char_boundary(end) {
                end -= 1;
            }
            rec.text_buffer.push_str(&delta[..end]);
            rec.text_truncated_full = true;
        }
    }

    /// Pushes a non-delta event (overwriting consecutive `tool_progress` with matching `tool_call_id` in place).
    pub async fn push_event(
        &self,
        turn_id: &str,
        kind: &str,
        tool_call_id: Option<&str>,
        payload: serde_json::Value,
    ) {
        let mut map = self.turns.lock().await;
        let Some(rec) = map.get_mut(turn_id) else {
            return;
        };
        let seq = rec.next_seq;
        rec.next_seq += 1;

        if kind == "tool_progress" {
            if let Some(tc_id) = tool_call_id {
                if let Some(last) = rec.events.back_mut() {
                    if last.kind == "tool_progress" && last.tool_call_id.as_deref() == Some(tc_id) {
                        last.seq = seq;
                        last.payload = payload;
                        return;
                    }
                }
            }
        }

        if rec.events.len() >= REPLAY_MAX_EVENTS {
            rec.events.pop_front();
        }
        rec.events.push_back(ReplayEvent {
            seq,
            kind: kind.to_string(),
            tool_call_id: tool_call_id.map(ToString::to_string),
            payload,
        });
    }

    pub async fn finish_turn(
        &self,
        turn_id: &str,
        state: LiveTurnState,
        final_payload: Option<serde_json::Value>,
        now: DateTime<Utc>,
    ) {
        let mut map = self.turns.lock().await;
        if let Some(rec) = map.get_mut(turn_id) {
            rec.state = state;
            rec.final_payload = final_payload;
            rec.finished_at = Some(now);
        }
    }

    /// Reattaches from `(text_byte_offset, event_seq_offset)`, returning missed UTF-8 slice & events.
    pub async fn reattach_slice(
        &self,
        turn_id: &str,
        text_byte_offset: usize,
        event_seq_offset: u64,
    ) -> Option<ReattachSlice> {
        let map = self.turns.lock().await;
        let rec = map.get(turn_id)?;
        let safe_offset = if text_byte_offset >= rec.text_buffer.len() {
            rec.text_buffer.len()
        } else {
            let mut off = text_byte_offset;
            while off < rec.text_buffer.len() && !rec.text_buffer.is_char_boundary(off) {
                off += 1;
            }
            off
        };
        let missed_text = rec.text_buffer[safe_offset..].to_string();
        let missed_events: Vec<ReplayEvent> = rec
            .events
            .iter()
            .filter(|e| e.seq > event_seq_offset)
            .cloned()
            .collect();
        Some(ReattachSlice {
            turn_id: rec.turn_id.clone(),
            state: rec.state,
            missed_text,
            missed_events,
            text_truncated_full: rec.text_truncated_full,
            final_payload: rec.final_payload.clone(),
        })
    }

    pub async fn sweep_maintenance(&self, now: DateTime<Utc>) {
        let clear_cutoff = now - Duration::seconds(REPLAY_CLEAR_AFTER_FINISH_SECS);
        let purge_cutoff = now - Duration::seconds(REPLAY_PURGE_RECORD_SECS);
        let mut map = self.turns.lock().await;
        map.retain(|_, rec| rec.finished_at.is_none_or(|fin| fin > purge_cutoff));
        for rec in map.values_mut() {
            if rec.finished_at.is_some_and(|fin| fin <= clear_cutoff) {
                rec.text_buffer.clear();
                rec.events.clear();
            }
        }
    }

    pub async fn same_chat_active(&self, chat_id: &str, turn_id: &str) -> bool {
        self.turns.lock().await.get(turn_id).is_some_and(|r| {
            r.chat_id == chat_id
                && matches!(r.state, LiveTurnState::Queued | LiveTurnState::Running)
        })
    }
}

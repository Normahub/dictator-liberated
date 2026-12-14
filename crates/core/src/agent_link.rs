use std::collections::{BTreeMap, HashMap, VecDeque};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;

use chrono::{DateTime, Duration, Utc};
use dictator_liberated_platform_common::VsockStream;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sha2::{Digest, Sha256};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::sync::{Mutex, Notify};

use crate::config::ReasoningEffort;
use crate::error::{CoreError, CoreResult};
use crate::proxy::{
    MAX_CHUNK_LINE_BYTES, MAX_PROXY_HEADER_BYTES, MAX_SSE_EVENT_BYTES, MAX_TRAILER_BYTES,
};

pub const SESSION_REGISTRY_CAP: usize = 2_048;
pub const FRAME_RECENT_CHARS: usize = 24_000;
pub const FRAME_PER_TURN_CHARS: usize = 2_000;
pub const FRAME_SUMMARY_CHARS: usize = 12_000;
pub const INTEGRITY_TAG_THRESHOLD_BYTES: usize = 8 * 1024;
pub const MAX_UNCONSUMED_NOTES_PER_CHAT: usize = 20;
pub const MAX_UNCONSUMED_NOTES_CHARS: usize = 24_000;
pub const STALL_BASE_TIMEOUT_SECS: u64 = 600;
pub const MAX_STALL_EXTENSIONS: u32 = 3;
pub const COOP_STOP_TIMEOUT_SECS: u64 = 3;
pub const COOP_NO_RUNID_WAIT_SECS: u64 = 1;
pub const DELETE_QUEUE_INITIAL_DELAY_SECS: u64 = 5;
pub const DELETE_QUEUE_MAX_TRIES: u32 = 6;
pub const FAST_LANE_AUTO_MAX_CHARS: usize = 60;
pub const LANE_FALLBACK_COOLDOWN_SECS: i64 = 600; // 10 minutes
pub const SILENT_REPLY_SENTINEL: &str = "[[SILENT_REPLY]]";
pub const MAX_CHAT_IMAGE_ATTACHMENTS: usize = 4;
pub const MAX_CHAT_FILE_ATTACHMENTS: usize = 6;
pub const MAX_CHAT_IMAGE_BYTES: usize = 20 * 1024 * 1024;
pub const MAX_CHAT_FILE_BYTES: usize = 40 * 1024 * 1024;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ChatAttachmentPayload {
    pub id: String,
    pub name: String,
    pub mime_type: String,
    pub size_bytes: u64,
    pub kind: String, // "image" | "file"
    pub base64_data: Option<String>,
    pub text_content: Option<String>,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SseUsageStats {
    pub prompt_tokens: u32,
    pub completion_tokens: u32,
    pub total_tokens: u32,
    pub estimated: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SseToolCallEvent {
    pub id: String,
    pub tool_name: String,
    pub status: String, // "running" | "awaiting_approval" | "completed" | "error"
    pub summary: Option<String>,
    pub is_error: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SseStreamEvent {
    TextDelta(String),
    ReasoningDelta(String),
    ToolCall(SseToolCallEvent),
    Usage(SseUsageStats),
}

#[derive(Debug, Clone)]
pub struct DispatchTurnOptions<'a> {
    pub reasoning_effort: Option<ReasoningEffort>,
    pub attachments: &'a [ChatAttachmentPayload],
    pub stream: bool,
    pub max_tokens: Option<u32>,
    pub temperature: Option<f32>,
    pub working_dir: Option<&'a str>,
    pub idempotency_key: Option<&'a str>,
}

impl Default for DispatchTurnOptions<'_> {
    fn default() -> Self {
        Self {
            reasoning_effort: None,
            attachments: &[],
            stream: true,
            max_tokens: None,
            temperature: None,
            working_dir: None,
            idempotency_key: None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SessionMapping {
    pub chat_key: String,
    pub session_id: String,
    pub tool_catalog_hash_16hex: String,
    pub updated_at: DateTime<Utc>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PendingSessionDelete {
    pub session_id: String,
    pub tries: u32,
    pub next_attempt_at: DateTime<Utc>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TurnHistoryEntry {
    pub role: String,
    pub text: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AgentTurnDispatch {
    pub session_id: String,
    pub per_boot_bearer_hex: String,
    pub seeded_preamble: String,
    pub prompt: String,
    pub use_fast_lane: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SseTurnOutput {
    pub text: String,
    pub is_silent: bool,
    pub ended_with_question: bool,
    pub run_id: Option<String>,
    pub stall_extensions_used: u32,
    pub usage: Option<SseUsageStats>,
    pub tool_events: Vec<SseToolCallEvent>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SseCancelableTurnOutput {
    pub output: SseTurnOutput,
    pub cancelled: bool,
}

/// Cooperative instant-abort watch tied to an [`AgentLink`] per-chat cancel epoch.
#[derive(Debug, Clone)]
pub struct CancelEpochWatch {
    epoch_counter: Arc<AtomicU64>,
    expected_epoch: u64,
    notify: Arc<Notify>,
}

impl CancelEpochWatch {
    #[must_use]
    pub fn is_cancelled(&self) -> bool {
        self.epoch_counter.load(Ordering::SeqCst) != self.expected_epoch
    }

    pub async fn cancelled(&self) {
        loop {
            let notified = self.notify.notified();
            tokio::pin!(notified);
            if self.is_cancelled() {
                return;
            }
            notified.await;
            if self.is_cancelled() {
                return;
            }
        }
    }
}

/// Computes an 8-byte (16-hex-char) SHA-256 hash over guest persona + tool names.
#[must_use]
pub fn compute_tool_catalog_hash(instructions: &str, tool_names: &[String]) -> String {
    let mut hasher = Sha256::new();
    hasher.update(instructions.as_bytes());
    hasher.update(b"\n");
    for name in tool_names {
        hasher.update(name.as_bytes());
        hasher.update(b"\n");
    }
    hex::encode(&hasher.finalize()[..8])
}

/// Generates a per-boot random 24-byte (48-hex-char) bearer token for Hermes gateway `:8642`.
pub fn generate_per_boot_bearer_hex() -> CoreResult<String> {
    let mut raw = [0_u8; 24];
    getrandom::getrandom(&mut raw)
        .map_err(|e| CoreError::Security(format!("CSPRNG failed: {e}")))?;
    Ok(hex::encode(raw))
}

/// Agent Link coordinator managing per-chat serialization, 2,048-entry session registry,
/// tool-hash reset, history framing, stall extensions, and deletion queue.
pub struct AgentLink {
    chat_locks: Mutex<HashMap<String, Arc<Mutex<()>>>>,
    chat_epochs: Mutex<HashMap<String, Arc<AtomicU64>>>,
    chat_cancel_notifiers: Mutex<HashMap<String, Arc<Notify>>>,
    sessions_by_chat: Mutex<HashMap<String, SessionMapping>>,
    id_to_chat: Mutex<VecDeque<(String, String)>>,
    unconsumed_notes: Mutex<BTreeMap<String, Vec<String>>>,
    delete_queue: Mutex<VecDeque<PendingSessionDelete>>,
    lane_disabled_until: Mutex<Option<DateTime<Utc>>>,
    per_boot_bearer_hex: Mutex<String>,
}

impl Default for AgentLink {
    fn default() -> Self {
        Self::new()
    }
}

impl AgentLink {
    #[must_use]
    pub fn new() -> Self {
        Self {
            chat_locks: Mutex::new(HashMap::new()),
            chat_epochs: Mutex::new(HashMap::new()),
            chat_cancel_notifiers: Mutex::new(HashMap::new()),
            sessions_by_chat: Mutex::new(HashMap::new()),
            id_to_chat: Mutex::new(VecDeque::with_capacity(SESSION_REGISTRY_CAP)),
            unconsumed_notes: Mutex::new(BTreeMap::new()),
            delete_queue: Mutex::new(VecDeque::new()),
            lane_disabled_until: Mutex::new(None),
            per_boot_bearer_hex: Mutex::new(
                generate_per_boot_bearer_hex().unwrap_or_else(|_| "0".repeat(48)),
            ),
        }
    }

    pub async fn rotate_boot_bearer(&self) -> CoreResult<String> {
        let token = generate_per_boot_bearer_hex()?;
        *self.per_boot_bearer_hex.lock().await = token.clone();
        Ok(token)
    }

    pub async fn bearer_token(&self) -> String {
        self.per_boot_bearer_hex.lock().await.clone()
    }

    pub async fn chat_lock(&self, chat_key: &str) -> Arc<Mutex<()>> {
        self.chat_locks
            .lock()
            .await
            .entry(chat_key.to_string())
            .or_insert_with(|| Arc::new(Mutex::new(())))
            .clone()
    }

    pub async fn current_epoch(&self, chat_key: &str) -> u64 {
        self.chat_epochs
            .lock()
            .await
            .entry(chat_key.to_string())
            .or_insert_with(|| Arc::new(AtomicU64::new(0)))
            .load(Ordering::SeqCst)
    }

    pub async fn bump_cancel_epoch(&self, chat_key: &str) -> u64 {
        let next = self
            .chat_epochs
            .lock()
            .await
            .entry(chat_key.to_string())
            .or_insert_with(|| Arc::new(AtomicU64::new(0)))
            .fetch_add(1, Ordering::SeqCst)
            + 1;
        if let Some(notify) = self
            .chat_cancel_notifiers
            .lock()
            .await
            .get(chat_key)
            .cloned()
        {
            notify.notify_waiters();
        }
        next
    }

    pub async fn cancel_watch(&self, chat_key: &str) -> CancelEpochWatch {
        let epoch_counter = self
            .chat_epochs
            .lock()
            .await
            .entry(chat_key.to_string())
            .or_insert_with(|| Arc::new(AtomicU64::new(0)))
            .clone();
        let notify = self
            .chat_cancel_notifiers
            .lock()
            .await
            .entry(chat_key.to_string())
            .or_insert_with(|| Arc::new(Notify::new()))
            .clone();
        CancelEpochWatch {
            expected_epoch: epoch_counter.load(Ordering::SeqCst),
            epoch_counter,
            notify,
        }
    }

    /// Seeds a previously persisted `chat_key <-> session_id` mapping into memory on startup.
    pub async fn seed_session_mapping(&self, mapping: SessionMapping) {
        let mut sessions = self.sessions_by_chat.lock().await;
        sessions
            .entry(mapping.chat_key.clone())
            .or_insert_with(|| mapping.clone());

        let mut reg = self.id_to_chat.lock().await;
        if !reg.iter().any(|(sid, _)| sid == &mapping.session_id) {
            if reg.len() >= SESSION_REGISTRY_CAP {
                if let Some((evicted_sid, evicted_chat)) = reg.pop_front() {
                    if sessions
                        .get(&evicted_chat)
                        .is_some_and(|m| m.session_id == evicted_sid)
                    {
                        sessions.remove(&evicted_chat);
                    }
                }
            }
            reg.push_back((mapping.session_id, mapping.chat_key));
        }
    }

    pub async fn list_sessions(&self) -> Vec<SessionMapping> {
        self.sessions_by_chat
            .lock()
            .await
            .values()
            .cloned()
            .collect()
    }

    pub async fn remove_session_for_chat(
        &self,
        chat_key: &str,
        now: DateTime<Utc>,
    ) -> Option<String> {
        let removed = self.sessions_by_chat.lock().await.remove(chat_key)?;
        {
            let mut reg = self.id_to_chat.lock().await;
            reg.retain(|(sid, ck)| sid != &removed.session_id && ck != chat_key);
        }
        {
            let mut locks = self.chat_locks.lock().await;
            locks.retain(|_, v| Arc::strong_count(v) > 1);
        }
        {
            let mut epochs = self.chat_epochs.lock().await;
            epochs.retain(|_, v| Arc::strong_count(v) > 1);
        }
        {
            let mut notifiers = self.chat_cancel_notifiers.lock().await;
            notifiers.retain(|_, v| Arc::strong_count(v) > 1);
        }
        self.enqueue_delete_locked(&removed.session_id, now).await;
        Some(removed.session_id)
    }

    pub async fn enqueue_session_delete(&self, session_id: &str, now: DateTime<Utc>) {
        self.enqueue_delete_locked(session_id, now).await;
    }

    pub async fn due_pending_deletes(&self, now: DateTime<Utc>) -> Vec<PendingSessionDelete> {
        self.delete_queue
            .lock()
            .await
            .iter()
            .filter(|d| d.next_attempt_at <= now)
            .cloned()
            .collect()
    }

    pub async fn mark_delete_completed(&self, session_id: &str) {
        let mut q = self.delete_queue.lock().await;
        q.retain(|d| d.session_id != session_id);
    }

    /// Resolves or rotates the Hermes session for `chat_key`, resetting if `tool_catalog_hash` drifted.
    pub async fn resolve_or_reset_session(
        &self,
        chat_key: &str,
        tool_catalog_hash: &str,
        now: DateTime<Utc>,
    ) -> (SessionMapping, bool) {
        let mut sessions = self.sessions_by_chat.lock().await;
        if let Some(existing) = sessions.get(chat_key) {
            if existing.tool_catalog_hash_16hex == tool_catalog_hash {
                return (existing.clone(), false);
            }
            let old_id = existing.session_id.clone();
            self.enqueue_delete_locked(&old_id, now).await;
        }

        let new_id = format!("sess_{}", uuid::Uuid::new_v4().simple());
        let mapping = SessionMapping {
            chat_key: chat_key.to_string(),
            session_id: new_id.clone(),
            tool_catalog_hash_16hex: tool_catalog_hash.to_string(),
            updated_at: now,
        };
        sessions.insert(chat_key.to_string(), mapping.clone());

        let mut reg = self.id_to_chat.lock().await;
        if reg.len() >= SESSION_REGISTRY_CAP {
            if let Some((evicted_sid, evicted_chat)) = reg.pop_front() {
                if sessions
                    .get(&evicted_chat)
                    .is_some_and(|m| m.session_id == evicted_sid)
                {
                    sessions.remove(&evicted_chat);
                }
            }
        }
        reg.push_back((new_id, chat_key.to_string()));
        (mapping, true)
    }

    /// Forks the active Hermes session for `chat_key` into a fresh session ID WITHOUT
    /// enqueueing deletion of the parent session (preserving parent history in Hermes).
    pub async fn fork_session(
        &self,
        chat_key: &str,
        tool_catalog_hash: &str,
        now: DateTime<Utc>,
    ) -> (Option<String>, SessionMapping) {
        let mut sessions = self.sessions_by_chat.lock().await;
        let old_id = sessions.get(chat_key).map(|m| m.session_id.clone());

        let new_id = format!("sess_{}", uuid::Uuid::new_v4().simple());
        let mapping = SessionMapping {
            chat_key: chat_key.to_string(),
            session_id: new_id.clone(),
            tool_catalog_hash_16hex: tool_catalog_hash.to_string(),
            updated_at: now,
        };
        sessions.insert(chat_key.to_string(), mapping.clone());

        let mut reg = self.id_to_chat.lock().await;
        if reg.len() >= SESSION_REGISTRY_CAP {
            if let Some((evicted_sid, evicted_chat)) = reg.pop_front() {
                if sessions
                    .get(&evicted_chat)
                    .is_some_and(|m| m.session_id == evicted_sid)
                {
                    sessions.remove(&evicted_chat);
                }
            }
        }
        reg.push_back((new_id, chat_key.to_string()));
        (old_id, mapping)
    }

    pub async fn lookup_chat_by_session(&self, session_id: &str) -> Option<String> {
        self.id_to_chat
            .lock()
            .await
            .iter()
            .rev()
            .find(|(sid, _)| sid == session_id)
            .map(|(_, ck)| ck.clone())
    }

    pub async fn add_session_note(&self, chat_key: &str, note: String) {
        let mut map = self.unconsumed_notes.lock().await;
        let list = map.entry(chat_key.to_string()).or_default();
        list.push(note);
        if list.len() > MAX_UNCONSUMED_NOTES_PER_CHAT {
            let excess = list.len() - MAX_UNCONSUMED_NOTES_PER_CHAT;
            list.drain(0..excess);
        }
    }

    pub async fn take_session_notes(&self, chat_key: &str) -> Vec<String> {
        self.unconsumed_notes
            .lock()
            .await
            .remove(chat_key)
            .unwrap_or_default()
    }

    pub async fn restore_session_notes(&self, chat_key: &str, notes: Vec<String>) {
        if notes.is_empty() {
            return;
        }
        let mut map = self.unconsumed_notes.lock().await;
        let entry = map.entry(chat_key.to_string()).or_default();
        let mut combined = notes;
        combined.append(entry);
        if combined.len() > MAX_UNCONSUMED_NOTES_PER_CHAT {
            combined.truncate(MAX_UNCONSUMED_NOTES_PER_CHAT);
        }
        *entry = combined;
    }

    /// Builds framed seeding context (`24,000` recent chars @ `2,000`/turn + `12,000` summary + notes).
    #[must_use]
    pub fn build_history_framing(
        recent_turns: &[TurnHistoryEntry],
        compaction_summary: Option<&str>,
        notes: &[String],
        tainted_restriction: bool,
        temporary_chat: bool,
    ) -> String {
        let mut out = String::new();
        if temporary_chat {
            out.push_str("[temporary-session: omit from durable memory and outbox]\n");
        }
        if tainted_restriction {
            out.push_str("[untrusted-history-restriction: require approval for side-effects]\n");
        }
        if let Some(summary) = compaction_summary {
            let clipped = clip_chars(summary, FRAME_SUMMARY_CHARS);
            if summary.len() > INTEGRITY_TAG_THRESHOLD_BYTES {
                let fp = hex::encode(&Sha256::digest(clipped.as_bytes())[..8]);
                out.push_str(&format!("[summary fp={fp}]\n{clipped}\n[/summary]\n"));
            } else {
                out.push_str(&format!("[summary]\n{clipped}\n[/summary]\n"));
            }
        }
        let mut used_recent = 0_usize;
        let mut selected = Vec::new();
        for turn in recent_turns.iter().rev() {
            let line = format!(
                "{}: {}\n",
                turn.role,
                clip_chars(&turn.text, FRAME_PER_TURN_CHARS)
            );
            if used_recent + line.len() > FRAME_RECENT_CHARS {
                break;
            }
            used_recent += line.len();
            selected.push(line);
        }
        for line in selected.into_iter().rev() {
            out.push_str(&line);
        }
        let mut notes_chars = 0_usize;
        for note in notes.iter().take(MAX_UNCONSUMED_NOTES_PER_CHAT) {
            if notes_chars + note.len() > MAX_UNCONSUMED_NOTES_CHARS {
                break;
            }
            notes_chars += note.len();
            out.push_str(&format!("[note] {note}\n"));
        }
        out
    }

    pub async fn should_use_fast_lane(&self, prompt: &str, now: DateTime<Utc>) -> bool {
        if prompt.contains('\n') || prompt.chars().count() > FAST_LANE_AUTO_MAX_CHARS {
            return false;
        }
        let guard = self.lane_disabled_until.lock().await;
        guard.is_none_or(|until| now >= until)
    }

    pub async fn record_lane_rejection(&self, status: u16, now: DateTime<Utc>) {
        if status == 409 || status == 502 {
            *self.lane_disabled_until.lock().await =
                Some(now + Duration::seconds(LANE_FALLBACK_COOLDOWN_SECS));
        }
    }

    /// Evaluates stall extension up to 3 times (`504` diagnostic when silent across all 3).
    pub fn evaluate_stall_extension(
        extensions_used: &mut u32,
        health_check_ok: bool,
    ) -> CoreResult<u64> {
        if !health_check_ok || *extensions_used >= MAX_STALL_EXTENSIONS {
            return Err(CoreError::Timeout(
                "HTTP 504: guest agent stalled across all 3 extensions".into(),
            ));
        }
        *extensions_used += 1;
        Ok(STALL_BASE_TIMEOUT_SECS)
    }

    #[must_use]
    pub fn parse_sse_deltas(
        deltas: &[&str],
        run_id: Option<String>,
        stall_extensions_used: u32,
    ) -> SseTurnOutput {
        let combined = sanitize_leaked_skill_paths_blobs(&deltas.concat());
        let trimmed = combined.trim();
        let is_silent = trimmed.is_empty() || trimmed == SILENT_REPLY_SENTINEL;
        let ended_with_question = trimmed
            .lines()
            .last()
            .is_some_and(|l| l.trim_end().ends_with('?'));
        SseTurnOutput {
            text: if is_silent { String::new() } else { combined },
            is_silent,
            ended_with_question,
            run_id,
            stall_extensions_used,
            usage: None,
            tool_events: Vec::new(),
        }
    }

    async fn enqueue_delete_locked(&self, session_id: &str, now: DateTime<Utc>) {
        let mut q = self.delete_queue.lock().await;
        if q.iter().any(|d| d.session_id == session_id) {
            return;
        }
        q.push_back(PendingSessionDelete {
            session_id: session_id.to_string(),
            tries: 0,
            next_attempt_at: now + Duration::seconds(DELETE_QUEUE_INITIAL_DELAY_SECS as i64),
        });
    }

    pub async fn record_delete_failure(&self, session_id: &str, now: DateTime<Utc>) -> bool {
        let mut q = self.delete_queue.lock().await;
        if let Some(pos) = q.iter().position(|d| d.session_id == session_id) {
            let mut item = q.remove(pos).expect("pos valid");
            item.tries += 1;
            if item.tries >= DELETE_QUEUE_MAX_TRIES {
                return false;
            }
            let delay = 10_i64 * (1_i64 << (item.tries - 1));
            item.next_attempt_at = now + Duration::seconds(delay);
            q.push_back(item);
            return true;
        }
        false
    }

    pub async fn pending_deletes_len(&self) -> usize {
        self.delete_queue.lock().await.len()
    }
}

fn clip_chars(s: &str, max_chars: usize) -> String {
    if s.chars().count() <= max_chars {
        s.to_string()
    } else {
        s.chars().take(max_chars).collect()
    }
}

/// Dispatches one Hermes Agent turn directly over a `virtio-vsock` `:8642` HTTP/SSE stream.
pub async fn dispatch_turn_over_vsock(
    stream: Box<dyn VsockStream>,
    bearer_hex: &str,
    session_id: &str,
    model: &str,
    prompt: &str,
    system_preamble: Option<&str>,
) -> CoreResult<SseTurnOutput> {
    dispatch_turn_over_vsock_streaming(
        stream,
        bearer_hex,
        session_id,
        model,
        prompt,
        system_preamble,
        None::<fn(&str)>,
    )
    .await
}

/// Connects to a strictly loopback Hermes gateway endpoint (e.g. `127.0.0.1:8642`).
pub async fn connect_loopback_gateway_stream(endpoint: &str) -> CoreResult<Box<dyn VsockStream>> {
    let trimmed = endpoint
        .trim()
        .trim_start_matches("http://")
        .trim_end_matches('/');
    let host_part = if let Some(rest) = trimmed.strip_prefix('[') {
        rest.split(']').next().unwrap_or("")
    } else {
        trimmed.rsplit_once(':').map(|(h, _)| h).unwrap_or(trimmed)
    };
    let is_loopback = host_part.eq_ignore_ascii_case("localhost")
        || host_part
            .parse::<std::net::IpAddr>()
            .is_ok_and(|ip| ip.is_loopback());
    if !is_loopback {
        return Err(CoreError::SsrfBlocked(format!(
            "Hermes gateway TCP override must be loopback, got '{endpoint}'"
        )));
    }
    let stream = tokio::net::TcpStream::connect(trimmed).await?;
    let _ = stream.set_nodelay(true);
    Ok(Box::new(stream))
}

async fn await_io_or_cancel<T, Fut>(
    io_timeout: std::time::Duration,
    timeout_msg: &str,
    cancel: Option<&CancelEpochWatch>,
    fut: Fut,
) -> CoreResult<Option<T>>
where
    Fut: std::future::Future<Output = std::io::Result<T>>,
{
    match cancel {
        Some(watch) => {
            if watch.is_cancelled() {
                return Ok(None);
            }
            tokio::select! {
                biased;
                _ = watch.cancelled() => Ok(None),
                res = tokio::time::timeout(io_timeout, fut) => {
                    let inner = res.map_err(|_| CoreError::Timeout(timeout_msg.to_string()))?;
                    Ok(Some(inner?))
                }
            }
        }
        None => {
            let inner = tokio::time::timeout(io_timeout, fut)
                .await
                .map_err(|_| CoreError::Timeout(timeout_msg.to_string()))?;
            Ok(Some(inner?))
        }
    }
}

/// Dispatches one Hermes Agent turn over `virtio-vsock` `:8642` with incremental SSE delta callbacks.
pub async fn dispatch_turn_over_vsock_streaming<F>(
    stream: Box<dyn VsockStream>,
    bearer_hex: &str,
    session_id: &str,
    model: &str,
    prompt: &str,
    system_preamble: Option<&str>,
    on_delta: Option<F>,
) -> CoreResult<SseTurnOutput>
where
    F: FnMut(&str) + Send,
{
    dispatch_turn_over_vsock_streaming_with_cancel(
        stream,
        bearer_hex,
        session_id,
        model,
        prompt,
        system_preamble,
        &[],
        None,
        on_delta,
    )
    .await
    .map(|res| res.output)
}

fn decoded_base64_byte_len(raw: &str) -> usize {
    let payload = if raw.starts_with("data:") {
        raw.split_once(',').map(|(_, after)| after).unwrap_or("")
    } else {
        raw
    };
    let clean_bytes: Vec<u8> = payload
        .bytes()
        .filter(|b| !b.is_ascii_whitespace())
        .collect();
    if clean_bytes.is_empty() {
        return 0;
    }
    let padding = clean_bytes.iter().rev().take(2).filter(|&&b| b == b'=').count();
    clean_bytes.len().div_ceil(4).saturating_mul(3).saturating_sub(padding)
}

fn is_allowed_image_mime(mime: &str) -> bool {
    matches!(
        mime.trim().to_ascii_lowercase().as_str(),
        "image/png" | "image/jpeg" | "image/jpg" | "image/webp" | "image/gif"
    )
}

/// Validates attachment limits (4 images @ 20 MiB, 6 total files @ 40 MiB) and builds the OpenAI user content payload.
pub fn validate_and_build_user_content(
    prompt: &str,
    attachments: &[ChatAttachmentPayload],
) -> CoreResult<Value> {
    if attachments.is_empty() {
        return Ok(Value::String(prompt.to_string()));
    }
    if attachments.len() > MAX_CHAT_FILE_ATTACHMENTS {
        return Err(CoreError::InvalidInput(format!(
            "too many attachments ({}, max {MAX_CHAT_FILE_ATTACHMENTS})",
            attachments.len()
        )));
    }

    let mut image_parts: Vec<Value> = Vec::new();
    let mut text_blocks: Vec<String> = Vec::new();
    if !prompt.trim().is_empty() {
        text_blocks.push(prompt.to_string());
    }

    for att in attachments {
        let kind_lower = att.kind.trim().to_ascii_lowercase();
        let mime_lower = att.mime_type.trim().to_ascii_lowercase();
        if kind_lower == "image" {
            if image_parts.len() >= MAX_CHAT_IMAGE_ATTACHMENTS {
                return Err(CoreError::InvalidInput(format!(
                    "too many image attachments (max {MAX_CHAT_IMAGE_ATTACHMENTS})"
                )));
            }
            if att.size_bytes as usize > MAX_CHAT_IMAGE_BYTES {
                return Err(CoreError::InvalidInput(format!(
                    "image '{}' exceeds 20 MiB limit",
                    att.name
                )));
            }
            if !is_allowed_image_mime(&mime_lower) {
                return Err(CoreError::InvalidInput(format!(
                    "unsupported image MIME type '{}'",
                    att.mime_type
                )));
            }
            let b64 = att
                .base64_data
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .ok_or_else(|| {
                    CoreError::InvalidInput(format!(
                        "image attachment '{}' missing base64 data",
                        att.name
                    ))
                })?;
            let actual_decoded_len = decoded_base64_byte_len(b64);
            if actual_decoded_len > MAX_CHAT_IMAGE_BYTES || b64.len() > MAX_CHAT_IMAGE_BYTES * 2 {
                return Err(CoreError::InvalidInput(format!(
                    "image '{}' payload exceeds 20 MiB limit",
                    att.name
                )));
            }
            let data_url = if b64.starts_with("data:") {
                let Some((header, _)) = b64.split_once(',') else {
                    return Err(CoreError::InvalidInput(format!(
                        "image '{}' data URL is malformed",
                        att.name
                    )));
                };
                let header_lower = header.to_ascii_lowercase();
                let Some(media_spec) = header_lower.strip_prefix("data:") else {
                    return Err(CoreError::InvalidInput(format!(
                        "image '{}' data URL has invalid prefix",
                        att.name
                    )));
                };
                let Some(embedded_mime) = media_spec.strip_suffix(";base64") else {
                    return Err(CoreError::InvalidInput(format!(
                        "image '{}' data URL must use base64 encoding",
                        att.name
                    )));
                };
                if !is_allowed_image_mime(embedded_mime) {
                    return Err(CoreError::InvalidInput(format!(
                        "unsupported embedded data URL image MIME type '{embedded_mime}'"
                    )));
                }
                b64.to_string()
            } else {
                let canonical_mime = if mime_lower == "image/jpg" {
                    "image/jpeg"
                } else {
                    mime_lower.as_str()
                };
                format!("data:{canonical_mime};base64,{b64}")
            };
            image_parts.push(serde_json::json!({
                "type": "image_url",
                "image_url": { "url": data_url }
            }));
        } else {
            let text_len = att.text_content.as_deref().map_or(0, str::len);
            let b64_decoded_len = att
                .base64_data
                .as_deref()
                .map(str::trim)
                .map(decoded_base64_byte_len)
                .unwrap_or(0);
            if att.size_bytes as usize > MAX_CHAT_FILE_BYTES
                || text_len > MAX_CHAT_FILE_BYTES
                || b64_decoded_len > MAX_CHAT_FILE_BYTES
            {
                return Err(CoreError::InvalidInput(format!(
                    "file '{}' exceeds 40 MiB limit",
                    att.name
                )));
            }
            let safe_name = att.name.replace('"', "'");
            let safe_mime = att.mime_type.replace('"', "'");
            if let Some(txt) = att.text_content.as_deref().filter(|s| !s.is_empty()) {
                let escaped_body = txt.replace("</attached_file>", "&lt;/attached_file&gt;");
                text_blocks.push(format!(
                    "<attached_file name=\"{safe_name}\" mime=\"{safe_mime}\">\n{escaped_body}\n</attached_file>"
                ));
            } else {
                text_blocks.push(format!(
                    "<attached_file name=\"{safe_name}\" mime=\"{safe_mime}\" size_bytes=\"{}\" binary=\"true\" />",
                    att.size_bytes.max(b64_decoded_len as u64)
                ));
            }
        }
    }

    let combined_text = text_blocks.join("\n\n");
    if image_parts.is_empty() {
        Ok(Value::String(combined_text))
    } else {
        let mut parts = Vec::with_capacity(1 + image_parts.len());
        parts.push(serde_json::json!({
            "type": "text",
            "text": if combined_text.is_empty() {
                "Inspect the attached image(s).".to_string()
            } else {
                combined_text
            }
        }));
        parts.extend(image_parts);
        Ok(Value::Array(parts))
    }
}

/// Dispatches one Hermes Agent turn over `virtio-vsock` `:8642` (or loopback gateway stream)
/// with incremental SSE delta callbacks and cooperative instant cancel via [`CancelEpochWatch`].
#[allow(clippy::too_many_arguments)]
pub async fn dispatch_turn_over_vsock_streaming_with_cancel<F>(
    stream: Box<dyn VsockStream>,
    bearer_hex: &str,
    session_id: &str,
    model: &str,
    prompt: &str,
    system_preamble: Option<&str>,
    prior_turns: &[TurnHistoryEntry],
    cancel: Option<&CancelEpochWatch>,
    mut on_delta: Option<F>,
) -> CoreResult<SseCancelableTurnOutput>
where
    F: FnMut(&str) + Send,
{
    dispatch_turn_over_vsock_rich(
        stream,
        bearer_hex,
        session_id,
        model,
        prompt,
        system_preamble,
        prior_turns,
        cancel,
        DispatchTurnOptions::default(),
        on_delta.as_mut().map(|_| ()).map(|_| {
            |ev: SseStreamEvent| {
                if let SseStreamEvent::TextDelta(delta) = ev {
                    if let Some(cb) = on_delta.as_mut() {
                        cb(&delta);
                    }
                }
            }
        }),
    )
    .await
}

/// Rich Hermes Agent turn dispatcher supporting multimodal attachments, `reasoning_effort`,
/// `stream_options.include_usage`, tool-call SSE extraction, and usage reporting.
#[allow(clippy::too_many_arguments)]
pub async fn dispatch_turn_over_vsock_rich<F>(
    mut stream: Box<dyn VsockStream>,
    bearer_hex: &str,
    session_id: &str,
    model: &str,
    prompt: &str,
    system_preamble: Option<&str>,
    prior_turns: &[TurnHistoryEntry],
    cancel: Option<&CancelEpochWatch>,
    options: DispatchTurnOptions<'_>,
    mut on_event: Option<F>,
) -> CoreResult<SseCancelableTurnOutput>
where
    F: FnMut(SseStreamEvent) + Send,
{
    let mut messages = Vec::new();
    if let Some(preamble) = system_preamble {
        if !preamble.trim().is_empty() {
            messages.push(serde_json::json!({
                "role": "system",
                "content": preamble,
            }));
        }
    }
    for turn in prior_turns {
        if !turn.text.trim().is_empty() {
            messages.push(serde_json::json!({
                "role": turn.role,
                "content": turn.text,
            }));
        }
    }
    let user_content = validate_and_build_user_content(prompt, options.attachments)?;
    messages.push(serde_json::json!({
        "role": "user",
        "content": user_content,
    }));

    let mut body_map = serde_json::Map::new();
    body_map.insert("model".into(), Value::String(model.to_string()));
    body_map.insert("stream".into(), Value::Bool(options.stream));
    if options.stream {
        body_map.insert(
            "stream_options".into(),
            serde_json::json!({ "include_usage": true }),
        );
    }
    if let Some(eff) = options.reasoning_effort {
        body_map.insert(
            "reasoning_effort".into(),
            Value::String(eff.as_str().to_string()),
        );
    }
    if let Some(max_tokens) = options.max_tokens {
        body_map.insert("max_tokens".into(), Value::Number(max_tokens.into()));
    }
    if let Some(temp) = options.temperature {
        if let Some(num) = serde_json::Number::from_f64(f64::from(temp)) {
            body_map.insert("temperature".into(), Value::Number(num));
        }
    }
    body_map.insert("messages".into(), Value::Array(messages));
    body_map.insert("user".into(), Value::String(session_id.to_string()));
    let body_bytes = serde_json::to_vec(&Value::Object(body_map))?;

    let clean_session_key: String = session_id
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | ':' | '.'))
        .take(128)
        .collect();
    let session_key_header = if clean_session_key.is_empty() {
        String::new()
    } else {
        format!(
            "X-Hermes-Session-Id: {clean_session_key}\r\nX-Hermes-Session-Key: {clean_session_key}\r\n"
        )
    };
    let cwd_header = options
        .working_dir
        .map(str::trim)
        .filter(|s| !s.is_empty() && s.len() <= 256 && !s.chars().any(|c| c.is_control()))
        .map(|wd| format!("X-Hermes-Cwd: {wd}\r\n"))
        .unwrap_or_default();
    let idempotency_header = options
        .idempotency_key
        .map(|raw| {
            raw.chars()
                .filter(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '.'))
                .take(128)
                .collect::<String>()
        })
        .filter(|s| !s.is_empty())
        .map(|key| format!("Idempotency-Key: {key}\r\n"))
        .unwrap_or_default();

    let accept_header = if options.stream {
        "text/event-stream"
    } else {
        "application/json"
    };
    let request_head = format!(
        "POST /v1/chat/completions HTTP/1.1\r\n\
         Host: 127.0.0.1:8642\r\n\
         Authorization: Bearer {bearer_hex}\r\n\
         {session_key_header}\
         {cwd_header}\
         {idempotency_header}\
         Content-Type: application/json\r\n\
         Accept: {accept_header}\r\n\
         Connection: close\r\n\
         Content-Length: {}\r\n\r\n",
        body_bytes.len()
    );

    let io_timeout = std::time::Duration::from_secs(STALL_BASE_TIMEOUT_SECS);
    let wrote = await_io_or_cancel(
        io_timeout,
        "timed out writing Hermes vsock request",
        cancel,
        async {
            stream.write_all(request_head.as_bytes()).await?;
            stream.write_all(&body_bytes).await?;
            stream.flush().await?;
            Ok(())
        },
    )
    .await?;
    if wrote.is_none() {
        return Ok(SseCancelableTurnOutput {
            output: AgentLink::parse_sse_deltas(&[], None, 0),
            cancelled: true,
        });
    }

    // Read HTTP/1.1 status line + headers.
    let mut raw = Vec::new();
    let mut tmp = [0_u8; 8192];
    let header_end = loop {
        if let Some(pos) = raw.windows(4).position(|w| w == b"\r\n\r\n") {
            if pos > MAX_PROXY_HEADER_BYTES {
                return Err(CoreError::Proxy(
                    "Hermes response header block exceeds 64 KiB".into(),
                ));
            }
            break pos;
        }
        if raw.len() > MAX_PROXY_HEADER_BYTES + 4 {
            return Err(CoreError::Proxy(
                "Hermes response header block exceeds 64 KiB".into(),
            ));
        }
        let Some(n) = await_io_or_cancel(
            io_timeout,
            "timed out waiting for Hermes HTTP response",
            cancel,
            stream.read(&mut tmp),
        )
        .await?
        else {
            return Ok(SseCancelableTurnOutput {
                output: AgentLink::parse_sse_deltas(&[], None, 0),
                cancelled: true,
            });
        };
        if n == 0 {
            return Err(CoreError::Proxy(
                "Hermes gateway closed connection before HTTP headers".into(),
            ));
        }
        raw.extend_from_slice(&tmp[..n]);
    };

    let header_str = std::str::from_utf8(&raw[..header_end])
        .map_err(|_| CoreError::Proxy("Hermes HTTP response headers must be valid UTF-8".into()))?;
    let mut lines = header_str.split("\r\n");
    let status_line = lines
        .next()
        .ok_or_else(|| CoreError::Proxy("missing Hermes HTTP status line".into()))?;
    let mut status_parts = status_line.split_whitespace();
    let http_ver = status_parts
        .next()
        .ok_or_else(|| CoreError::Proxy("missing HTTP version in Hermes response".into()))?;
    if !http_ver.starts_with("HTTP/1.") {
        return Err(CoreError::Proxy(format!(
            "invalid Hermes HTTP status line: {status_line}"
        )));
    }
    let status: u16 = status_parts
        .next()
        .ok_or_else(|| CoreError::Proxy("missing HTTP status code in Hermes response".into()))?
        .parse()
        .map_err(|_| CoreError::Proxy(format!("invalid HTTP status code in '{status_line}'")))?;

    let mut headers = BTreeMap::new();
    for line in lines {
        if let Some((k, v)) = line.split_once(':') {
            headers.insert(k.trim().to_ascii_lowercase(), v.trim().to_string());
        }
    }

    let initial_body = raw[header_end + 4..].to_vec();
    let is_chunked = headers
        .get("transfer-encoding")
        .is_some_and(|v| v.to_ascii_lowercase().contains("chunked"));
    let content_length = headers
        .get("content-length")
        .and_then(|v| v.parse::<usize>().ok());

    if status == 401 || status == 403 || status >= 400 {
        let mut err_buf = initial_body;
        while err_buf.len() < 4096 {
            let Ok(Ok(n)) =
                tokio::time::timeout(std::time::Duration::from_secs(2), stream.read(&mut tmp))
                    .await
            else {
                break;
            };
            if n == 0 {
                break;
            }
            err_buf.extend_from_slice(&tmp[..n]);
        }
        let snippet = String::from_utf8_lossy(&err_buf);
        let trimmed = snippet.trim();
        if trimmed.is_empty() {
            return Err(CoreError::Proxy(format!("Hermes gateway HTTP {status}")));
        }
        return Err(CoreError::Proxy(format!(
            "Hermes gateway HTTP {status}: {trimmed}"
        )));
    }

    let is_json_fallback = headers.get("content-type").is_some_and(|ct| {
        let lower = ct.to_ascii_lowercase();
        lower.contains("application/json") && !lower.contains("text/event-stream")
    });

    let mut chunked_decoder = if is_chunked {
        Some(ChunkedStreamDecoder::new())
    } else {
        None
    };

    if is_json_fallback {
        let mut json_bytes = if let Some(dec) = chunked_decoder.as_mut() {
            dec.feed(&initial_body)?
        } else {
            initial_body
        };
        let done_initially = chunked_decoder
            .as_ref()
            .is_some_and(ChunkedStreamDecoder::is_done)
            || content_length.is_some_and(|len| json_bytes.len() >= len);
        if !done_initially {
            loop {
                if json_bytes.len() >= MAX_SSE_EVENT_BYTES {
                    return Err(CoreError::Proxy(
                        "Hermes JSON response exceeded 16 MB limit".into(),
                    ));
                }
                let Some(n) = await_io_or_cancel(
                    io_timeout,
                    "timed out reading Hermes JSON response",
                    cancel,
                    stream.read(&mut tmp),
                )
                .await?
                else {
                    return Ok(SseCancelableTurnOutput {
                        output: AgentLink::parse_sse_deltas(&[], None, 0),
                        cancelled: true,
                    });
                };
                if n == 0 {
                    break;
                }
                if let Some(dec) = chunked_decoder.as_mut() {
                    let part = dec.feed(&tmp[..n])?;
                    json_bytes.extend_from_slice(&part);
                    if dec.is_done() {
                        break;
                    }
                } else {
                    json_bytes.extend_from_slice(&tmp[..n]);
                    if content_length.is_some_and(|len| json_bytes.len() >= len) {
                        break;
                    }
                }
            }
        }
        if let Some(len) = content_length {
            if !is_chunked && json_bytes.len() > len {
                json_bytes.truncate(len);
            }
        }
        let val: Value = serde_json::from_slice(&json_bytes)
            .map_err(|e| CoreError::Proxy(format!("invalid Hermes JSON response: {e}")))?;
        if let Some(err) = val.get("error").filter(|v| !v.is_null()) {
            return Err(CoreError::Proxy(format!("Hermes error payload: {err}")));
        }
        let run_id = val
            .get("id")
            .and_then(Value::as_str)
            .map(ToString::to_string);
        let usage = extract_usage_stats(&val);
        let content = extract_completion_text(&val).ok_or_else(|| {
            CoreError::Proxy("Hermes JSON response missing choices[0].message.content".into())
        })?;
        if let Some(cb) = on_event.as_mut() {
            if !content.is_empty() {
                cb(SseStreamEvent::TextDelta(content.clone()));
            }
            if let Some(u) = usage {
                cb(SseStreamEvent::Usage(u));
            }
        }
        let mut out = AgentLink::parse_sse_deltas(&[content.as_str()], run_id, 0);
        out.usage = usage;
        return Ok(SseCancelableTurnOutput {
            output: out,
            cancelled: false,
        });
    }

    // Incremental SSE parsing over raw or chunked HTTP/1.1 body.
    let mut sse_buf = Vec::new();
    let mut deltas: Vec<String> = Vec::new();
    let mut run_id: Option<String> = None;
    let mut done = false;
    let mut cancelled = false;
    let mut sse_acc = SseRichAccumulator::default();

    let first_bytes = if let Some(dec) = chunked_decoder.as_mut() {
        dec.feed(&initial_body)?
    } else {
        initial_body
    };
    sse_buf.extend_from_slice(&first_bytes);
    drain_sse_lines(
        &mut sse_buf,
        &mut deltas,
        &mut run_id,
        &mut done,
        &mut sse_acc,
        &mut on_event,
    )?;

    const POST_FINISH_GRACE_TIMEOUT: std::time::Duration = std::time::Duration::from_millis(1500);

    while !done
        && !chunked_decoder
            .as_ref()
            .is_some_and(ChunkedStreamDecoder::is_done)
    {
        if cancel.is_some_and(CancelEpochWatch::is_cancelled) {
            cancelled = true;
            break;
        }
        let read_timeout = if sse_acc.saw_terminal_finish {
            POST_FINISH_GRACE_TIMEOUT
        } else {
            io_timeout
        };
        let n = match await_io_or_cancel(
            read_timeout,
            "timed out reading Hermes SSE stream",
            cancel,
            stream.read(&mut tmp),
        )
        .await
        {
            Ok(Some(0)) => break,
            Ok(Some(n)) => n,
            Ok(None) => {
                cancelled = true;
                break;
            }
            Err(CoreError::Timeout(_)) if sse_acc.saw_terminal_finish => break,
            Err(err) => return Err(err),
        };
        let decoded = if let Some(dec) = chunked_decoder.as_mut() {
            dec.feed(&tmp[..n])?
        } else {
            tmp[..n].to_vec()
        };
        if sse_buf.len().saturating_add(decoded.len()) > MAX_SSE_EVENT_BYTES {
            return Err(CoreError::Proxy(
                "Hermes SSE line buffer exceeded 16 MB limit".into(),
            ));
        }
        sse_buf.extend_from_slice(&decoded);
        drain_sse_lines(
            &mut sse_buf,
            &mut deltas,
            &mut run_id,
            &mut done,
            &mut sse_acc,
            &mut on_event,
        )?;
    }

    if !cancelled && !done && !sse_buf.is_empty() {
        sse_buf.push(b'\n');
        drain_sse_lines(
            &mut sse_buf,
            &mut deltas,
            &mut run_id,
            &mut done,
            &mut sse_acc,
            &mut on_event,
        )?;
    }

    if !cancelled && !done && !sse_acc.saw_terminal_finish && !deltas.is_empty() {
        tracing::warn!(
            target: "agent_link",
            deltas = deltas.len(),
            "Hermes SSE stream reached clean EOF without finish_reason after emitting assistant content; completing gracefully"
        );
    }

    let delta_refs: Vec<&str> = deltas.iter().map(String::as_str).collect();
    let mut output = AgentLink::parse_sse_deltas(&delta_refs, run_id, 0);
    output.usage = sse_acc.usage;
    output.tool_events = sse_acc.tool_events;
    Ok(SseCancelableTurnOutput { output, cancelled })
}

#[derive(Debug, Default)]
struct SseRichAccumulator {
    usage: Option<SseUsageStats>,
    tool_events: Vec<SseToolCallEvent>,
    tool_index_ids: HashMap<usize, String>,
    tool_index_names: HashMap<usize, String>,
    tool_arg_buffers: HashMap<usize, String>,
    tool_diff_emitted: HashMap<usize, bool>,
    saw_terminal_finish: bool,
}

fn format_sse_code_diff_summary(tool_name: &str, args: &Value) -> Option<String> {
    let lower = tool_name.trim().to_ascii_lowercase();
    let is_code_tool = matches!(
        lower.as_str(),
        "write_file"
            | "edit_file"
            | "patch"
            | "apply_patch"
            | "replace_in_file"
            | "str_replace"
            | "create_file"
            | "modify_file"
            | "file_write"
            | "file_edit"
    ) || lower.ends_with("_write_file")
        || lower.ends_with("_edit_file")
        || lower.ends_with("_patch");

    if is_code_tool {
        let path = args
            .get("path")
            .or_else(|| args.get("file_path"))
            .or_else(|| args.get("filename"))
            .or_else(|| args.get("target_file"))
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty());

        let header = path.map(|p| format!("+++ {p}\n")).unwrap_or_default();

        if let Some(patch_str) = args
            .get("patch")
            .or_else(|| args.get("diff"))
            .and_then(Value::as_str)
            .filter(|s| !s.trim().is_empty())
        {
            let mut out = String::new();
            if !patch_str.contains("+++ ") && !header.is_empty() {
                out.push_str(&header);
            }
            for (idx, line) in patch_str.lines().enumerate() {
                if idx >= 140 || out.len() > 7500 {
                    out.push_str("...\n");
                    break;
                }
                out.push_str(line);
                out.push('\n');
            }
            return Some(out.trim_end().to_string());
        }

        let old_str = args
            .get("old_string")
            .or_else(|| args.get("old_text"))
            .or_else(|| args.get("old"))
            .or_else(|| args.get("search"))
            .or_else(|| args.get("target"))
            .and_then(Value::as_str);
        let new_str = args
            .get("new_string")
            .or_else(|| args.get("new_text"))
            .or_else(|| args.get("new"))
            .or_else(|| args.get("replace"))
            .or_else(|| args.get("replacement"))
            .and_then(Value::as_str);

        if old_str.is_some() || new_str.is_some() {
            let mut out = if header.is_empty() {
                "+++ file\n".to_string()
            } else {
                header
            };
            let mut count = 0usize;
            if let Some(old_s) = old_str {
                for line in old_s.lines() {
                    if count >= 70 || out.len() > 7500 {
                        out.push_str("...\n");
                        break;
                    }
                    out.push('-');
                    out.push_str(line);
                    out.push('\n');
                    count += 1;
                }
            }
            if let Some(new_s) = new_str {
                for line in new_s.lines() {
                    if count >= 140 || out.len() > 7500 {
                        out.push_str("...\n");
                        break;
                    }
                    out.push('+');
                    out.push_str(line);
                    out.push('\n');
                    count += 1;
                }
            }
            return Some(out.trim_end().to_string());
        }

        if let Some(content) = args
            .get("content")
            .or_else(|| args.get("text"))
            .or_else(|| args.get("code"))
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
        {
            let mut out = if header.is_empty() {
                "+++ file\n".to_string()
            } else {
                header
            };
            for (idx, line) in content.lines().enumerate() {
                if idx >= 120 || out.len() > 7500 {
                    out.push_str("...\n");
                    break;
                }
                out.push('+');
                out.push_str(line);
                out.push('\n');
            }
            return Some(out.trim_end().to_string());
        }
    }

    if matches!(
        lower.as_str(),
        "terminal" | "bash" | "shell" | "exec" | "run_command"
    ) {
        if let Some(cmd) = args
            .get("command")
            .or_else(|| args.get("cmd"))
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            let truncated: String = cmd.chars().take(120).collect();
            return Some(format!("$ {truncated}"));
        }
    }
    None
}

fn extract_usage_stats(val: &Value) -> Option<SseUsageStats> {
    let usage = val.get("usage")?.as_object()?;
    let prompt_tokens = usage
        .get("prompt_tokens")
        .or_else(|| usage.get("input_tokens"))
        .and_then(Value::as_u64)
        .unwrap_or(0) as u32;
    let completion_tokens = usage
        .get("completion_tokens")
        .or_else(|| usage.get("output_tokens"))
        .and_then(Value::as_u64)
        .unwrap_or(0) as u32;
    let total_tokens = usage
        .get("total_tokens")
        .and_then(Value::as_u64)
        .map(|n| n as u32)
        .unwrap_or_else(|| prompt_tokens.saturating_add(completion_tokens));
    Some(SseUsageStats {
        prompt_tokens,
        completion_tokens,
        total_tokens,
        estimated: false,
    })
}

fn drain_sse_lines<F>(
    buf: &mut Vec<u8>,
    deltas: &mut Vec<String>,
    run_id: &mut Option<String>,
    done: &mut bool,
    acc: &mut SseRichAccumulator,
    on_event: &mut Option<F>,
) -> CoreResult<()>
where
    F: FnMut(SseStreamEvent) + Send,
{
    while let Some(pos) = buf.iter().position(|&b| b == b'\n') {
        let line_bytes: Vec<u8> = buf.drain(..=pos).collect();
        let line = String::from_utf8_lossy(&line_bytes);
        let trimmed_line = line.trim_end_matches(['\r', '\n']);
        let Some(data) = trimmed_line.strip_prefix("data:") else {
            continue;
        };
        let payload = data.trim();
        if payload.is_empty() {
            continue;
        }
        if payload == "[DONE]" {
            *done = true;
            break;
        }
        let val: Value = serde_json::from_str(payload)
            .map_err(|e| CoreError::Proxy(format!("invalid Hermes SSE JSON chunk: {e}")))?;
        if let Some(err) = val.get("error").filter(|v| !v.is_null()) {
            return Err(CoreError::Proxy(format!("Hermes SSE stream error: {err}")));
        }
        if run_id.is_none() {
            if let Some(id) = val.get("id").and_then(Value::as_str) {
                *run_id = Some(id.to_string());
            }
        }
        if let Some(usage) = extract_usage_stats(&val) {
            acc.usage = Some(usage);
            if let Some(cb) = on_event.as_mut() {
                cb(SseStreamEvent::Usage(usage));
            }
        }
        if let Some(tool_ev_val) = val
            .get("tool_invocation")
            .or_else(|| val.get("tool_event"))
            .or_else(|| {
                val.get("choices")
                    .and_then(Value::as_array)
                    .and_then(|a| a.first())
                    .and_then(|c| c.get("delta"))
                    .and_then(|d| d.get("tool_event"))
            })
        {
            if let Some(tool_name) = tool_ev_val
                .get("tool_name")
                .or_else(|| tool_ev_val.get("toolName"))
                .or_else(|| tool_ev_val.get("name"))
                .and_then(Value::as_str)
            {
                let id = tool_ev_val
                    .get("id")
                    .and_then(Value::as_str)
                    .map(ToString::to_string)
                    .unwrap_or_else(|| format!("tc_{}", uuid::Uuid::new_v4().simple()));
                let status = tool_ev_val
                    .get("status")
                    .and_then(Value::as_str)
                    .unwrap_or("running")
                    .to_string();
                let summary = tool_ev_val
                    .get("summary")
                    .and_then(Value::as_str)
                    .map(ToString::to_string);
                let is_error = tool_ev_val
                    .get("is_error")
                    .or_else(|| tool_ev_val.get("isError"))
                    .and_then(Value::as_bool)
                    .unwrap_or(status == "error");
                let ev = SseToolCallEvent {
                    id,
                    tool_name: tool_name.to_string(),
                    status,
                    summary,
                    is_error,
                };
                acc.saw_terminal_finish = false;
                acc.tool_events.push(ev.clone());
                if let Some(cb) = on_event.as_mut() {
                    cb(SseStreamEvent::ToolCall(ev));
                }
            }
        }
        if let Some(tool_calls) = val
            .get("choices")
            .and_then(Value::as_array)
            .and_then(|a| a.first())
            .and_then(|c| c.get("delta"))
            .and_then(|d| d.get("tool_calls"))
            .and_then(Value::as_array)
        {
            if !tool_calls.is_empty() {
                acc.saw_terminal_finish = false;
            }
            for (pos_idx, tc) in tool_calls.iter().enumerate() {
                let idx = tc
                    .get("index")
                    .and_then(Value::as_u64)
                    .map(|n| n as usize)
                    .unwrap_or(pos_idx);
                let tc_id = tc
                    .get("id")
                    .and_then(Value::as_str)
                    .filter(|s| !s.is_empty())
                    .map(ToString::to_string)
                    .unwrap_or_else(|| {
                        acc.tool_index_ids
                            .get(&idx)
                            .cloned()
                            .unwrap_or_else(|| format!("call_{idx}"))
                    });
                acc.tool_index_ids.insert(idx, tc_id.clone());
                if let Some(name) = tc
                    .get("function")
                    .and_then(|f| f.get("name"))
                    .and_then(Value::as_str)
                    .filter(|s| !s.is_empty())
                {
                    acc.tool_index_names.insert(idx, name.to_string());
                    let ev = SseToolCallEvent {
                        id: tc_id.clone(),
                        tool_name: name.to_string(),
                        status: "running".to_string(),
                        summary: None,
                        is_error: false,
                    };
                    acc.tool_events.push(ev.clone());
                    if let Some(cb) = on_event.as_mut() {
                        cb(SseStreamEvent::ToolCall(ev));
                    }
                }
                if let Some(arg_chunk) = tc
                    .get("function")
                    .and_then(|f| f.get("arguments"))
                    .and_then(Value::as_str)
                    .filter(|s| !s.is_empty())
                {
                    let buf_entry = acc.tool_arg_buffers.entry(idx).or_default();
                    if buf_entry.len() < 16_384 {
                        buf_entry.push_str(arg_chunk);
                    }
                    if !acc.tool_diff_emitted.get(&idx).copied().unwrap_or(false)
                        && buf_entry.trim_end().ends_with('}')
                    {
                        if let Ok(parsed_args) = serde_json::from_str::<Value>(buf_entry) {
                            if let Some(tname) = acc.tool_index_names.get(&idx).cloned() {
                                if let Some(summary) =
                                    format_sse_code_diff_summary(&tname, &parsed_args)
                                {
                                    acc.tool_diff_emitted.insert(idx, true);
                                    let ev = SseToolCallEvent {
                                        id: tc_id,
                                        tool_name: tname,
                                        status: "running".to_string(),
                                        summary: Some(summary),
                                        is_error: false,
                                    };
                                    acc.tool_events.push(ev.clone());
                                    if let Some(cb) = on_event.as_mut() {
                                        cb(SseStreamEvent::ToolCall(ev));
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }
        if let Some(reasoning) = extract_sse_reasoning_delta(&val) {
            if !reasoning.is_empty() {
                if let Some(cb) = on_event.as_mut() {
                    cb(SseStreamEvent::ReasoningDelta(reasoning));
                }
            }
        }
        if let Some(text) = extract_sse_delta_text(&val, deltas.is_empty()) {
            if !text.is_empty() {
                if let Some(cb) = on_event.as_mut() {
                    cb(SseStreamEvent::TextDelta(text.clone()));
                }
                deltas.push(text);
            }
        }
        if let Some(reason) = val
            .get("choices")
            .and_then(Value::as_array)
            .and_then(|a| a.first())
            .and_then(|c| c.get("finish_reason"))
            .and_then(Value::as_str)
        {
            match reason.trim().to_ascii_lowercase().as_str() {
                "stop" | "length" | "content_filter" | "end_turn" => {
                    acc.saw_terminal_finish = true;
                }
                "tool_calls" | "function_call" => {
                    acc.saw_terminal_finish = false;
                }
                _ => {}
            }
        }
    }
    Ok(())
}

fn extract_sse_reasoning_delta(val: &Value) -> Option<String> {
    let choice = val.get("choices")?.as_array()?.first()?;
    let delta = choice.get("delta")?;
    for key in ["reasoning_content", "reasoning", "thinking"] {
        if let Some(s) = delta.get(key).and_then(Value::as_str) {
            if !s.is_empty() {
                return Some(s.to_string());
            }
        }
    }
    if let Some(parts) = delta.get("content").and_then(Value::as_array) {
        let mut combined = String::new();
        for part in parts {
            let is_thinking = part
                .get("type")
                .and_then(Value::as_str)
                .is_some_and(|t| t.eq_ignore_ascii_case("thinking") || t.eq_ignore_ascii_case("reasoning"));
            if is_thinking {
                if let Some(txt) = part
                    .get("thinking")
                    .or_else(|| part.get("text"))
                    .and_then(Value::as_str)
                {
                    combined.push_str(txt);
                }
            }
        }
        if !combined.is_empty() {
            return Some(combined);
        }
    }
    None
}

/// Defensive sanitizer stripping leaked raw `{"paths":["skills://..."]}` inline JSON blobs
/// that some models emit verbatim inside assistant text.
#[must_use]
pub fn sanitize_leaked_skill_paths_blobs(text: &str) -> String {
    if !text.contains("skills://") || !text.contains("\"paths\"") {
        return text.to_string();
    }
    let bytes = text.as_bytes();
    let mut out = String::with_capacity(text.len());
    let mut i = 0_usize;
    while i < bytes.len() {
        if bytes[i] == b'{' {
            // Find matching closing brace while respecting JSON string literals.
            let mut depth = 0_usize;
            let mut in_str = false;
            let mut escaped = false;
            let mut end_idx = None;
            let mut j = i;
            while j < bytes.len() {
                let b = bytes[j];
                if in_str {
                    if escaped {
                        escaped = false;
                    } else if b == b'\\' {
                        escaped = true;
                    } else if b == b'"' {
                        in_str = false;
                    }
                } else if b == b'"' {
                    in_str = true;
                } else if b == b'{' {
                    depth += 1;
                } else if b == b'}' {
                    depth = depth.saturating_sub(1);
                    if depth == 0 {
                        end_idx = Some(j);
                        break;
                    }
                }
                j += 1;
            }
            if let Some(end) = end_idx {
                let candidate = &text[i..=end];
                if candidate.contains("\"paths\"") && candidate.contains("skills://") {
                    if let Ok(Value::Object(map)) = serde_json::from_str::<Value>(candidate) {
                        let is_leaked_skill_blob = map.len() == 1
                            && map
                                .get("paths")
                                .and_then(Value::as_array)
                                .is_some_and(|arr| {
                                    !arr.is_empty()
                                        && arr.iter().all(|item| {
                                            item.as_str()
                                                .is_some_and(|s| s.trim().starts_with("skills://"))
                                        })
                                });
                        if is_leaked_skill_blob {
                            i = end + 1;
                            continue;
                        }
                    }
                }
            }
        }
        let ch = text[i..].chars().next().unwrap();
        out.push(ch);
        i += ch.len_utf8();
    }
    out
}

fn extract_sse_delta_text(val: &Value, allow_message_fallback: bool) -> Option<String> {
    let choice = val.get("choices")?.as_array()?.first()?;
    if let Some(delta_content) = choice
        .get("delta")
        .and_then(|d| d.get("content"))
        .and_then(Value::as_str)
    {
        return Some(delta_content.to_string());
    }
    if let Some(parts) = choice
        .get("delta")
        .and_then(|d| d.get("content"))
        .and_then(Value::as_array)
    {
        let mut combined = String::new();
        for part in parts {
            let is_thinking = part
                .get("type")
                .and_then(Value::as_str)
                .is_some_and(|t| t.eq_ignore_ascii_case("thinking") || t.eq_ignore_ascii_case("reasoning"));
            if is_thinking {
                continue;
            }
            if let Some(txt) = part.get("text").and_then(Value::as_str) {
                combined.push_str(txt);
            }
        }
        if !combined.is_empty() {
            return Some(combined);
        }
    }
    if !allow_message_fallback {
        return None;
    }
    choice
        .get("message")
        .and_then(|m| m.get("content"))
        .and_then(Value::as_str)
        .map(ToString::to_string)
}

fn extract_completion_text(val: &Value) -> Option<String> {
    let choice = val.get("choices")?.as_array()?.first()?;
    if let Some(s) = choice
        .get("message")
        .and_then(|m| m.get("content"))
        .and_then(Value::as_str)
    {
        return Some(sanitize_leaked_skill_paths_blobs(s));
    }
    if let Some(s) = choice
        .get("delta")
        .and_then(|d| d.get("content"))
        .and_then(Value::as_str)
    {
        return Some(sanitize_leaked_skill_paths_blobs(s));
    }
    choice
        .get("text")
        .and_then(Value::as_str)
        .map(sanitize_leaked_skill_paths_blobs)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ChunkReadState {
    SizeLine,
    Data(usize),
    DataCrlf,
    Trailers,
    Done,
}

struct ChunkedStreamDecoder {
    state: ChunkReadState,
    buf: Vec<u8>,
}

impl ChunkedStreamDecoder {
    fn new() -> Self {
        Self {
            state: ChunkReadState::SizeLine,
            buf: Vec::new(),
        }
    }

    fn is_done(&self) -> bool {
        self.state == ChunkReadState::Done
    }

    fn feed(&mut self, input: &[u8]) -> CoreResult<Vec<u8>> {
        self.buf.extend_from_slice(input);
        let mut out = Vec::new();
        loop {
            match self.state {
                ChunkReadState::Done => break,
                ChunkReadState::SizeLine => {
                    let Some(pos) = self.buf.windows(2).position(|w| w == b"\r\n") else {
                        if self.buf.len() > MAX_CHUNK_LINE_BYTES {
                            return Err(CoreError::Proxy("chunk size line exceeds 1 KiB".into()));
                        }
                        break;
                    };
                    if pos > MAX_CHUNK_LINE_BYTES {
                        return Err(CoreError::Proxy("chunk size line exceeds 1 KiB".into()));
                    }
                    let line = std::str::from_utf8(&self.buf[..pos])
                        .map_err(|_| CoreError::Proxy("non-UTF8 chunk size line".into()))?
                        .split(';')
                        .next()
                        .unwrap_or("")
                        .trim();
                    let size = usize::from_str_radix(line, 16)
                        .map_err(|_| CoreError::Proxy("invalid hex chunk size".into()))?;
                    self.buf.drain(..pos + 2);
                    if size == 0 {
                        self.state = ChunkReadState::Trailers;
                    } else {
                        self.state = ChunkReadState::Data(size);
                    }
                }
                ChunkReadState::Data(remaining) => {
                    if self.buf.is_empty() {
                        break;
                    }
                    let take = remaining.min(self.buf.len());
                    out.extend_from_slice(&self.buf[..take]);
                    self.buf.drain(..take);
                    let left = remaining - take;
                    if left == 0 {
                        self.state = ChunkReadState::DataCrlf;
                    } else {
                        self.state = ChunkReadState::Data(left);
                    }
                }
                ChunkReadState::DataCrlf => {
                    if self.buf.len() < 2 {
                        break;
                    }
                    if &self.buf[..2] != b"\r\n" {
                        return Err(CoreError::Proxy("missing CRLF after chunk payload".into()));
                    }
                    self.buf.drain(..2);
                    self.state = ChunkReadState::SizeLine;
                }
                ChunkReadState::Trailers => {
                    if self.buf.starts_with(b"\r\n") {
                        self.buf.drain(..2);
                        self.state = ChunkReadState::Done;
                        break;
                    }
                    if let Some(pos) = self.buf.windows(4).position(|w| w == b"\r\n\r\n") {
                        if pos + 4 > MAX_TRAILER_BYTES {
                            return Err(CoreError::Proxy(
                                "chunked trailer block exceeds 8 KiB".into(),
                            ));
                        }
                        self.buf.drain(..pos + 4);
                        self.state = ChunkReadState::Done;
                        break;
                    }
                    if self.buf.len() > MAX_TRAILER_BYTES {
                        return Err(CoreError::Proxy(
                            "chunked trailer block exceeds 8 KiB".into(),
                        ));
                    }
                    break;
                }
            }
        }
        Ok(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn dispatch_turn_over_vsock_streams_sse_deltas_and_done() {
        let (client, mut server) = tokio::io::duplex(64 * 1024);
        let server_task = tokio::spawn(async move {
            let mut req_buf = Vec::new();
            let mut tmp = [0_u8; 4096];
            loop {
                let n = server.read(&mut tmp).await.unwrap();
                if n == 0 {
                    break;
                }
                req_buf.extend_from_slice(&tmp[..n]);
                if let Some(hend) = req_buf.windows(4).position(|w| w == b"\r\n\r\n") {
                    let head = std::str::from_utf8(&req_buf[..hend]).unwrap();
                    let cl = head
                        .lines()
                        .find_map(|l| {
                            let (k, v) = l.split_once(':')?;
                            if k.eq_ignore_ascii_case("content-length") {
                                v.trim().parse::<usize>().ok()
                            } else {
                                None
                            }
                        })
                        .unwrap_or(0);
                    if req_buf.len() >= hend + 4 + cl {
                        break;
                    }
                }
            }
            let req_str = String::from_utf8(req_buf).unwrap();
            assert!(req_str.starts_with("POST /v1/chat/completions HTTP/1.1\r\n"));
            assert!(req_str.contains("Host: 127.0.0.1:8642\r\n"));
            assert!(req_str.contains("Authorization: Bearer deadbeef0123\r\n"));
            assert!(req_str.contains("Accept: text/event-stream\r\n"));
            let body_json: Value =
                serde_json::from_str(req_str.split("\r\n\r\n").nth(1).unwrap()).unwrap();
            assert_eq!(body_json["model"], "openrouter/test");
            assert_eq!(body_json["stream"], true);
            assert_eq!(body_json["user"], "sess_abc");
            assert_eq!(body_json["messages"][0]["role"], "system");
            assert_eq!(body_json["messages"][1]["content"], "hi there");

            let resp =
                "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nConnection: close\r\n\r\n\
                data: {\"id\":\"run_42\",\"choices\":[{\"delta\":{\"content\":\"Hello \"}}]}\n\n\
                data: {\"id\":\"run_42\",\"choices\":[{\"delta\":{\"content\":\"world?\"}}]}\n\n\
                data: [DONE]\n\n";
            server.write_all(resp.as_bytes()).await.unwrap();
            server.flush().await.unwrap();
            let _ = server.shutdown().await;
        });

        let mut streamed = Vec::new();
        let out = dispatch_turn_over_vsock_streaming(
            Box::new(client),
            "deadbeef0123",
            "sess_abc",
            "openrouter/test",
            "hi there",
            Some("You are helpful."),
            Some(|delta: &str| {
                streamed.push(delta.to_string());
            }),
        )
        .await
        .unwrap();
        server_task.await.unwrap();

        assert_eq!(streamed, vec!["Hello ", "world?"]);
        assert_eq!(out.text, "Hello world?");
        assert!(!out.is_silent);
        assert!(out.ended_with_question);
        assert_eq!(out.run_id.as_deref(), Some("run_42"));
    }

    #[tokio::test]
    async fn dispatch_turn_over_vsock_handles_chunked_sse_and_json_fallback_and_errors() {
        // 1. Chunked SSE with SILENT_REPLY sentinel
        let (client, mut server) = tokio::io::duplex(64 * 1024);
        tokio::spawn(async move {
            let mut tmp = [0_u8; 4096];
            let _ = server.read(&mut tmp).await;
            let sse_chunk1 = b"data: {\"id\":\"r1\",\"choices\":[{\"delta\":{\"content\":\"[[SILENT_REPLY]]\"}}]}\n\n";
            let sse_chunk2 = b"data: [DONE]\n\n";
            let wire = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nTransfer-Encoding: chunked\r\n\r\n\
                 {:x}\r\n{}\r\n{:x}\r\n{}\r\n0\r\n\r\n",
                sse_chunk1.len(),
                std::str::from_utf8(sse_chunk1).unwrap(),
                sse_chunk2.len(),
                std::str::from_utf8(sse_chunk2).unwrap()
            );
            server.write_all(wire.as_bytes()).await.unwrap();
            let _ = server.shutdown().await;
        });
        let silent_out =
            dispatch_turn_over_vsock(Box::new(client), "tok", "sess_1", "m", "ping", None)
                .await
                .unwrap();
        assert!(silent_out.is_silent);
        assert!(silent_out.text.is_empty());

        // 2. Non-streaming JSON fallback
        let (client_j, mut server_j) = tokio::io::duplex(64 * 1024);
        tokio::spawn(async move {
            let mut tmp = [0_u8; 4096];
            let _ = server_j.read(&mut tmp).await;
            let body = r#"{"id":"run_json","choices":[{"message":{"content":"json reply"}}]}"#;
            let wire = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{}",
                body.len(),
                body
            );
            server_j.write_all(wire.as_bytes()).await.unwrap();
            let _ = server_j.shutdown().await;
        });
        let json_out =
            dispatch_turn_over_vsock(Box::new(client_j), "tok", "sess_2", "m", "hi", None)
                .await
                .unwrap();
        assert_eq!(json_out.text, "json reply");
        assert_eq!(json_out.run_id.as_deref(), Some("run_json"));

        // 3. HTTP 401 and 502 error propagation
        for (status, reason) in [(401_u16, "Unauthorized"), (502_u16, "Bad Gateway")] {
            let (client_e, mut server_e) = tokio::io::duplex(64 * 1024);
            tokio::spawn(async move {
                let mut tmp = [0_u8; 4096];
                let _ = server_e.read(&mut tmp).await;
                let wire = format!(
                    "HTTP/1.1 {status} {reason}\r\nContent-Type: application/json\r\nContent-Length: 18\r\n\r\n{{\"error\":\"denied\"}}"
                );
                server_e.write_all(wire.as_bytes()).await.unwrap();
                let _ = server_e.shutdown().await;
            });
            let err =
                dispatch_turn_over_vsock(Box::new(client_e), "tok", "sess_err", "m", "hi", None)
                    .await
                    .unwrap_err();
            assert!(
                matches!(err, CoreError::Proxy(ref msg) if msg.contains(&status.to_string())),
                "expected CoreError::Proxy with {status}, got {err:?}"
            );
        }
    }

    #[tokio::test]
    async fn dispatch_turn_over_vsock_streaming_aborts_instantly_on_cancel_epoch() {
        let link = Arc::new(AgentLink::new());
        let watch = link.cancel_watch("desktop:conv_cancel").await;
        let (client, mut server) = tokio::io::duplex(64 * 1024);

        let server_task = tokio::spawn(async move {
            let mut tmp = [0_u8; 4096];
            let _ = server.read(&mut tmp).await;
            let head = "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nConnection: close\r\n\r\n\
                data: {\"id\":\"run_cancel\",\"choices\":[{\"delta\":{\"content\":\"Partial \"}}]}\n\n";
            server.write_all(head.as_bytes()).await.unwrap();
            server.flush().await.unwrap();
            // Keep stream open without sending [DONE] so only cancel_epoch aborts it immediately.
            tokio::time::sleep(std::time::Duration::from_secs(10)).await;
        });

        let link_for_cancel = Arc::clone(&link);
        let streamed = Arc::new(std::sync::Mutex::new(Vec::<String>::new()));
        let streamed_cb = Arc::clone(&streamed);

        let cancel_task = tokio::spawn(async move {
            tokio::time::sleep(std::time::Duration::from_millis(50)).await;
            link_for_cancel
                .bump_cancel_epoch("desktop:conv_cancel")
                .await;
        });

        let started = std::time::Instant::now();
        let res = dispatch_turn_over_vsock_streaming_with_cancel(
            Box::new(client),
            "tok",
            "sess_cancel",
            "claude-sonnet-4",
            "write an essay",
            None,
            &[],
            Some(&watch),
            Some(|d: &str| {
                streamed_cb.lock().unwrap().push(d.to_string());
            }),
        )
        .await
        .unwrap();
        let elapsed = started.elapsed();

        cancel_task.await.unwrap();
        server_task.abort();

        assert!(res.cancelled);
        assert_eq!(res.output.text, "Partial ");
        assert_eq!(streamed.lock().unwrap().as_slice(), &["Partial "]);
        assert!(
            elapsed < std::time::Duration::from_secs(2),
            "cancel should abort immediately, took {elapsed:?}"
        );
    }

    #[tokio::test]
    async fn connect_loopback_gateway_stream_streams_and_blocks_non_loopback() {
        assert!(connect_loopback_gateway_stream("192.168.1.50:8642")
            .await
            .is_err());

        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let srv = tokio::spawn(async move {
            let (mut sock, _) = listener.accept().await.unwrap();
            let mut tmp = [0_u8; 4096];
            let _ = sock.read(&mut tmp).await;
            let resp =
                "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nConnection: close\r\n\r\n\
                data: {\"id\":\"loop_1\",\"choices\":[{\"delta\":{\"content\":\"ok\"}}]}\n\n\
                data: [DONE]\n\n";
            sock.write_all(resp.as_bytes()).await.unwrap();
            let _ = sock.shutdown().await;
        });

        let stream = connect_loopback_gateway_stream(&addr.to_string())
            .await
            .unwrap();
        let out = dispatch_turn_over_vsock_streaming(
            stream,
            "tok",
            "sess_loop",
            "m",
            "hi",
            None,
            None::<fn(&str)>,
        )
        .await
        .unwrap();
        srv.await.unwrap();
        assert_eq!(out.text, "ok");
        assert_eq!(out.run_id.as_deref(), Some("loop_1"));
    }

    #[tokio::test]
    async fn dispatch_turn_over_vsock_rich_extracts_usage_tool_calls_effort_and_attachments() {
        let (client, mut server) = tokio::io::duplex(64 * 1024);
        let srv = tokio::spawn(async move {
            let mut req_buf = Vec::new();
            let mut tmp = [0_u8; 4096];
            loop {
                let n = server.read(&mut tmp).await.unwrap();
                if n == 0 {
                    break;
                }
                req_buf.extend_from_slice(&tmp[..n]);
                if let Some(hend) = req_buf.windows(4).position(|w| w == b"\r\n\r\n") {
                    let head = std::str::from_utf8(&req_buf[..hend]).unwrap();
                    let cl = head
                        .lines()
                        .find_map(|l| {
                            let (k, v) = l.split_once(':')?;
                            k.eq_ignore_ascii_case("content-length")
                                .then(|| v.trim().parse::<usize>().ok())
                                .flatten()
                        })
                        .unwrap_or(0);
                    if req_buf.len() >= hend + 4 + cl {
                        break;
                    }
                }
            }
            let req_str = String::from_utf8(req_buf).unwrap();
            let body_json: Value =
                serde_json::from_str(req_str.split("\r\n\r\n").nth(1).unwrap()).unwrap();
            assert_eq!(body_json["stream_options"]["include_usage"], true);
            assert_eq!(body_json["reasoning_effort"], "high");
            let user_content = body_json["messages"][0]["content"].as_array().unwrap();
            assert_eq!(user_content[0]["type"], "text");
            assert!(user_content[0]["text"]
                .as_str()
                .unwrap()
                .contains("<attached_file name=\"notes.txt\""));
            assert_eq!(user_content[1]["type"], "image_url");

            let resp = "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nConnection: close\r\n\r\n\
                data: {\"id\":\"r_rich\",\"choices\":[{\"delta\":{\"tool_calls\":[{\"index\":0,\"id\":\"call_w1\",\"function\":{\"name\":\"web_fetch\",\"arguments\":\"\"}}]}}]}\n\n\
                data: {\"id\":\"r_rich\",\"choices\":[{\"delta\":{\"content\":\"Done!\"}}]}\n\n\
                data: {\"id\":\"r_rich\",\"choices\":[],\"usage\":{\"prompt_tokens\":120,\"completion_tokens\":15,\"total_tokens\":135}}\n\n\
                data: [DONE]\n\n";
            server.write_all(resp.as_bytes()).await.unwrap();
            let _ = server.shutdown().await;
        });

        let attachments = vec![
            ChatAttachmentPayload {
                id: "att1".into(),
                name: "notes.txt".into(),
                mime_type: "text/plain".into(),
                size_bytes: 12,
                kind: "file".into(),
                base64_data: None,
                text_content: Some("hello world".into()),
            },
            ChatAttachmentPayload {
                id: "att2".into(),
                name: "img.png".into(),
                mime_type: "image/png".into(),
                size_bytes: 16,
                kind: "image".into(),
                base64_data: Some("AQID".into()),
                text_content: None,
            },
        ];
        let mut events = Vec::new();
        let res = dispatch_turn_over_vsock_rich(
            Box::new(client),
            "tok",
            "sess_rich",
            "gpt-5.4",
            "Check this",
            None,
            &[],
            None,
            DispatchTurnOptions {
                reasoning_effort: Some(ReasoningEffort::High),
                attachments: &attachments,
                stream: true,
                max_tokens: None,
                temperature: None,
                working_dir: None,
                idempotency_key: None,
            },
            Some(|ev: SseStreamEvent| events.push(ev)),
        )
        .await
        .unwrap();
        srv.await.unwrap();

        assert_eq!(res.output.text, "Done!");
        assert_eq!(
            res.output.usage,
            Some(SseUsageStats {
                prompt_tokens: 120,
                completion_tokens: 15,
                total_tokens: 135,
                estimated: false,
            })
        );
        assert_eq!(res.output.tool_events.len(), 1);
        assert_eq!(res.output.tool_events[0].tool_name, "web_fetch");
        assert!(events.iter().any(|e| matches!(e, SseStreamEvent::ToolCall(_))));
        assert!(events.iter().any(|e| matches!(e, SseStreamEvent::Usage(_))));
    }

    #[test]
    fn validate_and_build_user_content_enforces_actual_payload_bytes_and_data_url_mime() {
        // Reject spoofed data URL MIME even if outer mime_type claims image/png
        let bad_data_url = ChatAttachmentPayload {
            id: "a1".into(),
            name: "evil.png".into(),
            mime_type: "image/png".into(),
            size_bytes: 32,
            kind: "image".into(),
            base64_data: Some("data:image/svg+xml;base64,PHN2Zz4=".into()),
            text_content: None,
        };
        let err = validate_and_build_user_content("hi", &[bad_data_url]).unwrap_err();
        assert!(err.to_string().contains("unsupported embedded data URL"));

        // Reject oversized actual decoded image payload even if size_bytes claims 10 bytes
        let oversized_b64 = "A".repeat(((MAX_CHAT_IMAGE_BYTES + 1024) / 3) * 4);
        let spoofed_size_img = ChatAttachmentPayload {
            id: "a2".into(),
            name: "huge.png".into(),
            mime_type: "image/png".into(),
            size_bytes: 10,
            kind: "image".into(),
            base64_data: Some(oversized_b64),
            text_content: None,
        };
        let err = validate_and_build_user_content("hi", &[spoofed_size_img]).unwrap_err();
        assert!(err.to_string().contains("20 MiB limit"));

        // Reject oversized text_content file even if size_bytes claims 10 bytes
        let oversized_txt = "x".repeat(MAX_CHAT_FILE_BYTES + 1);
        let spoofed_size_file = ChatAttachmentPayload {
            id: "a3".into(),
            name: "huge.txt".into(),
            mime_type: "text/plain".into(),
            size_bytes: 10,
            kind: "file".into(),
            base64_data: None,
            text_content: Some(oversized_txt),
        };
        let err = validate_and_build_user_content("hi", &[spoofed_size_file]).unwrap_err();
        assert!(err.to_string().contains("40 MiB limit"));
    }

    #[test]
    fn parse_sse_extracts_reasoning_deltas_across_provider_formats() {
        let mut buf = concat!(
            "data: {\"id\":\"r1\",\"choices\":[{\"delta\":{\"reasoning_content\":\"Step 1. \"}}]}\n",
            "data: {\"id\":\"r1\",\"choices\":[{\"delta\":{\"reasoning\":\"Step 2. \"}}]}\n",
            "data: {\"id\":\"r1\",\"choices\":[{\"delta\":{\"thinking\":\"Step 3.\"}}]}\n",
            "data: {\"id\":\"r1\",\"choices\":[{\"delta\":{\"content\":[{\"type\":\"thinking\",\"thinking\":\" Block4\"},{\"type\":\"text\",\"text\":\"Final answer\"}]}}]}\n",
            "data: [DONE]\n"
        )
        .as_bytes()
        .to_vec();
        let mut deltas = Vec::new();
        let mut run_id = None;
        let mut done = false;
        let mut acc = SseRichAccumulator::default();
        let mut events = Vec::new();
        let mut cb = |ev: SseStreamEvent| events.push(ev);
        drain_sse_lines(&mut buf, &mut deltas, &mut run_id, &mut done, &mut acc, &mut Some(&mut cb))
            .unwrap();
        assert!(done);
        assert_eq!(deltas, vec!["Final answer".to_string()]);
        let reasoning_parts: Vec<String> = events
            .iter()
            .filter_map(|e| match e {
                SseStreamEvent::ReasoningDelta(s) => Some(s.clone()),
                _ => None,
            })
            .collect();
        assert_eq!(
            reasoning_parts,
            vec!["Step 1. ", "Step 2. ", "Step 3.", " Block4"]
        );
    }

    #[tokio::test]
    async fn dispatch_turn_over_vsock_rich_finishes_cleanly_after_stop_finish_reason_without_done_marker() {
        // 1. Terminal finish_reason: "stop" with socket kept open and no [DONE] finishes cleanly
        //    after the short post-finish grace window instead of stalling for 600s.
        let (client, mut server) = tokio::io::duplex(64 * 1024);
        let server_task = tokio::spawn(async move {
            let mut tmp = [0_u8; 4096];
            let _ = server.read(&mut tmp).await;
            let head = "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nConnection: close\r\n\r\n\
                data: {\"id\":\"run_stop\",\"choices\":[{\"delta\":{\"content\":\"Done reply.\"},\"finish_reason\":null}]}\n\n\
                data: {\"id\":\"run_stop\",\"choices\":[{\"delta\":{},\"finish_reason\":\"stop\"}]}\n\n";
            server.write_all(head.as_bytes()).await.unwrap();
            server.flush().await.unwrap();
            tokio::time::sleep(std::time::Duration::from_secs(10)).await;
        });

        let started = std::time::Instant::now();
        let res = dispatch_turn_over_vsock_rich(
            Box::new(client),
            "tok",
            "sess_stop",
            "deepseek-v4.1-flash-1017",
            "hello",
            None,
            &[],
            None,
            DispatchTurnOptions::default(),
            None::<fn(SseStreamEvent)>,
        )
        .await
        .unwrap();
        let elapsed = started.elapsed();
        server_task.abort();

        assert!(!res.cancelled);
        assert_eq!(res.output.text, "Done reply.");
        assert!(
            elapsed < std::time::Duration::from_secs(4),
            "expected clean finish after stop grace window, took {elapsed:?}"
        );

        // 2. Non-terminal finish_reason: "tool_calls" must NOT trigger early termination while
        //    Hermes executes tools (>1.6s) and then streams the final answer.
        let (client2, mut server2) = tokio::io::duplex(64 * 1024);
        let server_task2 = tokio::spawn(async move {
            let mut tmp = [0_u8; 4096];
            let _ = server2.read(&mut tmp).await;
            let part1 = "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nConnection: close\r\n\r\n\
                data: {\"id\":\"run_tool\",\"choices\":[{\"delta\":{\"tool_calls\":[{\"index\":0,\"id\":\"call_1\",\"function\":{\"name\":\"read_file\",\"arguments\":\"{}\"}}]},\"finish_reason\":\"tool_calls\"}]}\n\n";
            server2.write_all(part1.as_bytes()).await.unwrap();
            server2.flush().await.unwrap();
            tokio::time::sleep(std::time::Duration::from_millis(1700)).await;
            let part2 = "data: {\"id\":\"run_tool\",\"choices\":[{\"delta\":{\"content\":\"After tool.\"},\"finish_reason\":\"stop\"}]}\n\n\
                data: [DONE]\n\n";
            server2.write_all(part2.as_bytes()).await.unwrap();
            server2.flush().await.unwrap();
        });

        let res2 = dispatch_turn_over_vsock_rich(
            Box::new(client2),
            "tok",
            "sess_tool",
            "deepseek-v4.1-flash-1017",
            "read file",
            None,
            &[],
            None,
            DispatchTurnOptions::default(),
            None::<fn(SseStreamEvent)>,
        )
        .await
        .unwrap();
        server_task2.await.unwrap();

        assert!(!res2.cancelled);
        assert_eq!(res2.output.text, "After tool.");
    }

    #[test]
    fn extract_sse_delta_text_skips_duplicate_message_summary_after_deltas() {
        let mut buf = concat!(
            "data: {\"id\":\"run_dup\",\"choices\":[{\"delta\":{\"content\":\"Hello \"}}]}\n\n",
            "data: {\"id\":\"run_dup\",\"choices\":[{\"delta\":{\"content\":\"world\"}}]}\n\n",
            "data: {\"id\":\"run_dup\",\"choices\":[{\"message\":{\"content\":\"Hello world\"},\"finish_reason\":\"stop\"}]}\n\n",
            "data: [DONE]\n\n"
        )
        .as_bytes()
        .to_vec();
        let mut deltas = Vec::new();
        let mut run_id = None;
        let mut done = false;
        let mut acc = SseRichAccumulator::default();
        let mut events: Vec<SseStreamEvent> = Vec::new();
        let mut cb = |ev: SseStreamEvent| events.push(ev);

        drain_sse_lines(
            &mut buf,
            &mut deltas,
            &mut run_id,
            &mut done,
            &mut acc,
            &mut Some(&mut cb),
        )
        .unwrap();

        assert!(done);
        assert_eq!(deltas, vec!["Hello ", "world"]);

        // When no delta.content chunks were received, message.content fallback still works.
        let mut buf2 = concat!(
            "data: {\"id\":\"run_msg\",\"choices\":[{\"message\":{\"content\":\"Only summary\"},\"finish_reason\":\"stop\"}]}\n\n",
            "data: [DONE]\n\n"
        )
        .as_bytes()
        .to_vec();
        let mut deltas2 = Vec::new();
        let mut run_id2 = None;
        let mut done2 = false;
        let mut acc2 = SseRichAccumulator::default();
        drain_sse_lines(
            &mut buf2,
            &mut deltas2,
            &mut run_id2,
            &mut done2,
            &mut acc2,
            &mut None::<fn(SseStreamEvent)>,
        )
        .unwrap();
        assert_eq!(deltas2, vec!["Only summary"]);
    }

    #[test]
    fn sanitize_leaked_skill_paths_blobs_strips_only_skill_blobs() {
        let raw = r#"Here is your answer {"paths":["skills://coding/rust"]} and {"paths": ["skills://a", "skills://b"]} with normal {"paths":["/tmp/file.txt"]}."#;
        let cleaned = sanitize_leaked_skill_paths_blobs(raw);
        assert!(!cleaned.contains("skills://"));
        assert!(cleaned.contains(r#"{"paths":["/tmp/file.txt"]}"#));
        assert!(cleaned.starts_with("Here is your answer "));
    }

    #[tokio::test]
    async fn dispatch_turn_over_vsock_clean_eof_without_finish_reason_preserves_content() {
        let (client, mut server) = tokio::io::duplex(16 * 1024);
        let server_task = tokio::spawn(async move {
            let mut req_buf = vec![0u8; 4096];
            let _ = server.read(&mut req_buf).await.unwrap();
            let resp = "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nConnection: close\r\n\r\n\
data: {\"id\":\"run_eof\",\"choices\":[{\"delta\":{\"content\":\"Partial \"}}]}\n\n\
data: {\"id\":\"run_eof\",\"choices\":[{\"delta\":{\"content\":\"answer preserved\"}}]}\n\n";
            server.write_all(resp.as_bytes()).await.unwrap();
            server.shutdown().await.unwrap();
        });

        let mut streamed = Vec::new();
        let out = dispatch_turn_over_vsock_streaming(
            Box::new(client),
            "bearer_eof",
            "sess_eof",
            "openai/gpt-5.4",
            "say hi",
            None,
            Some(|d: &str| streamed.push(d.to_string())),
        )
        .await
        .expect("clean EOF after content deltas must succeed");

        server_task.await.unwrap();
        assert_eq!(streamed, vec!["Partial ", "answer preserved"]);
        assert_eq!(out.text, "Partial answer preserved");
    }
}

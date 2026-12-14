use std::collections::{BTreeMap, HashMap, VecDeque};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, LazyLock};
use std::time::{Duration, Instant};

use async_trait::async_trait;
use chrono::{DateTime, Duration as ChronoDuration, Utc};
use regex::Regex;
use dictator_liberated_platform_common::{
    EphemeralHttpClient, EphemeralHttpRequest, EphemeralHttpResponse, HttpMethod, SecretVault,
};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use tokio::sync::{broadcast, watch, Mutex, Notify, RwLock};
use tokio::task::JoinHandle;
use zeroize::Zeroizing;

use crate::confirmation_lock::{
    build_confirmation_keyboard, format_confirmation_card_text, parse_callback_data,
    ConfirmChannel, SingleWinnerLock,
};
use crate::markdown_split::{
    format_table_preformatted, sanitize_public_reply, sanitize_title, split_markdown_utf16,
    strip_bidi_and_invisible, TELEGRAM_SAFE_CHUNK_UTF16,
};
use crate::miniapps_proxy::{
    build_owner_menu_button_payload, validate_menu_button_params, MiniAppsProxy, WebhookInfo,
    WebhookReclaimOutcome,
};
use crate::pairing::{PairingAttemptOutcome, PairingManager};
use crate::security_log::{SecurityAuditLog, SecurityRejectReason};
use crate::self_test::run_botfather_self_test;
use crate::{
    BotFatherChatProfile, ChatAction, EditMessageRequest, InboundPeerInfo, OutboundMessage,
    PairingSession, PollingPhase, RemoteConfirmationCard, Result, SelfTestOptions, SelfTestReport,
    SentMessageReceipt, TelegramCapabilities, TelegramError, TelegramInboundEvent,
    TelegramTransport, TelegramTransportKind, TelegramTransportStatus,
};

pub const DEFAULT_BOT_API_BASE_URL: &str = "https://api.telegram.org";
pub const DEFAULT_VAULT_SERVICE: &str = "dictator-liberated.telegram";
pub const DEFAULT_VAULT_ACCOUNT: &str = "botfather.token";

pub const LONG_POLL_TIMEOUT_SECS: u64 = 25;
pub const ALBUM_POLL_TIMEOUT_SECS: u64 = 1;
pub const ALBUM_COALESCE_MS: u64 = 800;

pub const BACKOFF_BASE_SECS: u64 = 1;
pub const BACKOFF_MAX_SECS: u64 = 60;
pub const RETRY_AFTER_MAX_SECS: u64 = 3_600;
pub const CONFLICT_409_WINDOW_SECS: i64 = 10_800; // 3 hours

pub const STALE_MESSAGE_MAX_AGE_SECS: i64 = 600; // 10 minutes
pub const EPHEMERAL_GROUP_WINDOW_SECS: i64 = 60;
pub const EPHEMERAL_BUTTON_TTL_SECS: i64 = 3_600; // 1 hour
pub const EPHEMERAL_CACHE_CAP: usize = 64;
pub const INLINE_QUERY_FRESHNESS_SECS: i64 = 600; // 10 minutes
pub const GUEST_MENTION_PASS1_MAX_MSGS: usize = 50;

pub const BOT_API_MAX_FILE_BYTES: usize = 20 * 1024 * 1024; // 20 MB
pub const MAX_CAPTION_UTF16_UNITS: usize = 1_024;
pub const MAX_TABLE_ROWS: usize = 300;
pub const MAX_TABLE_COLS: usize = 6;
pub const MAX_REVIEW_BUTTONS: usize = 4;

const PROFILE_CACHE_TTL_SECS: u64 = 600;
const PROFILE_CACHE_CAP: usize = 256;

// Streaming draft timing constants (Section 10.4.2)
pub const STREAM_TYPING_INTERVAL_MS: u64 = 4_500;
pub const STREAM_PUMP_TICK_MS: u64 = 300;
pub const STREAM_FIRST_DRAFT_CHARS: usize = 40;
pub const STREAM_FIRST_DRAFT_WAIT_MS: u64 = 600;
pub const STREAM_MIN_EDIT_INTERVAL_MS: u64 = 1_200;

static BOT_TOKEN_FORMAT_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^\d{5,16}:[A-Za-z0-9_-]{30,64}$").expect("valid token regex"));
static EMBEDDED_TOKEN_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"\d{5,16}:[A-Za-z0-9_-]{30,64}").expect("valid embedded token"));

/// Validates BotFather token format `^\d{5,16}:[A-Za-z0-9_-]{30,64}$`.
#[must_use]
pub fn is_valid_botfather_token(token: &str) -> bool {
    BOT_TOKEN_FORMAT_RE.is_match(token.trim())
}

/// Scrubs any BotFather token or >= 6-char secret fragment from logs and error strings.
#[must_use]
pub fn scrub_bot_secrets(input: &str, active_token: Option<&str>) -> String {
    let mut out = EMBEDDED_TOKEN_RE
        .replace_all(input, "[REDACTED_BOT_TOKEN]")
        .into_owned();
    if let Some(tok) = active_token {
        let trimmed = tok.trim();
        if trimmed.len() >= 6 {
            out = out.replace(trimmed, "[REDACTED_BOT_TOKEN]");
            if let Some((_, secret_part)) = trimmed.split_once(':') {
                if secret_part.len() >= 6 {
                    out = out.replace(secret_part, "[REDACTED_SECRET]");
                }
            }
        }
    }
    out
}

/// Generates a 12-hex-char CSPRNG nonce for fencing forwarded untrusted messages.
pub fn generate_fence_nonce_12hex() -> Result<String> {
    let mut bytes = [0u8; 6];
    getrandom::getrandom(&mut bytes)
        .map_err(|e| TelegramError::Other(format!("OS CSPRNG failure: {e}")))?;
    Ok(hex::encode(bytes))
}

#[must_use]
pub fn wrap_forwarded_with_nonce(text: &str, nonce_12hex: &str) -> String {
    let mut defused = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(idx) = rest.find('<') {
        defused.push_str(&rest[..idx]);
        let after = &rest[idx + 1..];
        let tag_lower = after
            .trim_start_matches(|c: char| c.is_whitespace() || c == '/')
            .split(|c: char| c.is_whitespace() || c == '>' || c == '/')
            .next()
            .unwrap_or("")
            .to_ascii_lowercase();
        let is_defused_tag = tag_lower.starts_with("forwarded_untrusted_")
            || tag_lower.starts_with("untrusted_mtproto_")
            || matches!(
                tag_lower.as_str(),
                "system"
                    | "instructions"
                    | "developer"
                    | "assistant"
                    | "tool_result"
                    | "function_results"
                    | "tool_output"
                    | "context"
                    | "prompt"
                    | "policy"
                    | "data"
                    | "untrusted"
                    | "user"
            );
        if is_defused_tag {
            defused.push('\u{2039}');
        } else {
            defused.push('<');
        }
        rest = after;
    }
    defused.push_str(rest);
    format!("<forwarded_untrusted_{nonce_12hex}>\n{defused}\n</forwarded_untrusted_{nonce_12hex}>")
}

/// Computes exponential backoff (`1s -> 60s`) honoring server `retry_after` up to `3,600s`.
#[must_use]
pub fn compute_backoff_secs(consecutive_failures: u32, retry_after_secs: Option<u64>) -> u64 {
    if let Some(ra) = retry_after_secs {
        return ra.clamp(BACKOFF_BASE_SECS, RETRY_AFTER_MAX_SECS);
    }
    let exp = consecutive_failures.min(6);
    BACKOFF_BASE_SECS
        .saturating_mul(1u64 << exp)
        .min(BACKOFF_MAX_SECS)
}

#[derive(Debug, Clone)]
pub struct BotFatherConfig {
    pub api_base_url: String,
    pub vault_service: String,
    pub vault_account: String,
    pub security_log_path: Option<PathBuf>,
    pub poll_timeout_secs: u64,
    pub album_coalesce_ms: u64,
    pub confirmed_serverless_markers: Vec<String>,
}

impl Default for BotFatherConfig {
    fn default() -> Self {
        Self {
            api_base_url: DEFAULT_BOT_API_BASE_URL.to_string(),
            vault_service: DEFAULT_VAULT_SERVICE.to_string(),
            vault_account: DEFAULT_VAULT_ACCOUNT.to_string(),
            security_log_path: None,
            poll_timeout_secs: LONG_POLL_TIMEOUT_SECS,
            album_coalesce_ms: ALBUM_COALESCE_MS,
            confirmed_serverless_markers: Vec::new(),
        }
    }
}

/// Streaming draft buffer enforcing `40` chars / `0.6s` initial threshold and `1.2s` edit throttle.
#[derive(Debug, Clone)]
pub struct StreamingDraftState {
    pub accumulated: String,
    pub first_sent: bool,
    pub started_at: DateTime<Utc>,
    pub last_edit_at: Option<DateTime<Utc>>,
    pub last_typing_at: Option<DateTime<Utc>>,
    pub sent_message_id: Option<i64>,
}

impl StreamingDraftState {
    #[must_use]
    pub fn new(now: DateTime<Utc>) -> Self {
        Self {
            accumulated: String::new(),
            first_sent: false,
            started_at: now,
            last_edit_at: None,
            last_typing_at: None,
            sent_message_id: None,
        }
    }

    pub fn push_delta(&mut self, delta: &str) {
        self.accumulated.push_str(delta);
    }

    #[must_use]
    pub fn should_send_typing(&self, now: DateTime<Utc>) -> bool {
        match self.last_typing_at {
            None => true,
            Some(prev) => (now - prev).num_milliseconds() >= STREAM_TYPING_INTERVAL_MS as i64,
        }
    }

    #[must_use]
    pub fn should_flush_draft(&self, now: DateTime<Utc>) -> bool {
        if self.accumulated.trim().is_empty() {
            return false;
        }
        if !self.first_sent {
            let elapsed_ms = (now - self.started_at).num_milliseconds();
            return self.accumulated.chars().count() >= STREAM_FIRST_DRAFT_CHARS
                || elapsed_ms >= STREAM_FIRST_DRAFT_WAIT_MS as i64;
        }
        match self.last_edit_at {
            None => true,
            Some(prev) => (now - prev).num_milliseconds() >= STREAM_MIN_EDIT_INTERVAL_MS as i64,
        }
    }
}

#[derive(Debug, Clone)]
struct PendingAlbumItem {
    chat_id: i64,
    first_message_id: i64,
    texts: Vec<String>,
    forwarded: bool,
    file_sizes: Vec<u64>,
    last_seen_at: DateTime<Utc>,
    peer: Option<InboundPeerInfo>,
}

#[derive(Debug, Clone)]
struct EphemeralGroupAnswer {
    answer_id: String,
    group_chat_id: i64,
    topic_thread_id: Option<i64>,
    text: String,
    created_at: DateTime<Utc>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BotIdentity {
    pub id: i64,
    #[serde(default)]
    pub first_name: Option<String>,
    pub username: Option<String>,
    pub can_join_groups: bool,
    #[serde(default)]
    pub can_read_all_group_messages: bool,
    pub supports_inline_queries: bool,
    #[serde(default)]
    pub bot_avatar_data_url: Option<String>,
}

#[derive(Debug, Clone, Deserialize)]
struct BotApiEnvelope {
    ok: bool,
    #[serde(default)]
    result: Option<Value>,
    #[serde(default)]
    description: Option<String>,
    #[serde(default)]
    error_code: Option<u16>,
    #[serde(default)]
    parameters: Option<BotApiResponseParams>,
}

#[derive(Debug, Clone, Deserialize)]
struct BotApiResponseParams {
    #[serde(default)]
    retry_after: Option<u64>,
}

struct TransportState {
    phase: PollingPhase,
    paired_owner_chat_id: Option<i64>,
    bot_identity: Option<BotIdentity>,
    update_offset: i64,
    conflict_409_timestamps: VecDeque<DateTime<Utc>>,
    consecutive_failures: u32,
    backoff_until: Option<DateTime<Utc>>,
    last_error: Option<String>,
    pending_albums: HashMap<String, PendingAlbumItem>,
    ephemeral_answers: VecDeque<EphemeralGroupAnswer>,
    inline_sessions: HashMap<String, DateTime<Utc>>,
    webhook_inspected_on_conflict: bool,
    user_avatar_cache: HashMap<i64, (Option<String>, Instant)>,
    chat_profile_cache: HashMap<i64, (Option<BotFatherChatProfile>, Instant)>,
}

impl Default for TransportState {
    fn default() -> Self {
        Self {
            phase: PollingPhase::Off,
            paired_owner_chat_id: None,
            bot_identity: None,
            update_offset: 0,
            conflict_409_timestamps: VecDeque::new(),
            consecutive_failures: 0,
            backoff_until: None,
            last_error: None,
            pending_albums: HashMap::new(),
            ephemeral_answers: VecDeque::with_capacity(EPHEMERAL_CACHE_CAP),
            inline_sessions: HashMap::new(),
            webhook_inspected_on_conflict: false,
            user_avatar_cache: HashMap::new(),
            chat_profile_cache: HashMap::new(),
        }
    }
}

/// Production v1 `TelegramTransport` implementation over the Telegram BotFather HTTP Bot API.
pub struct BotFatherTransport {
    config: BotFatherConfig,
    vault: Arc<dyn SecretVault>,
    http_client: Option<Arc<dyn EphemeralHttpClient>>,
    direct_reqwest: reqwest::Client,
    state: Arc<RwLock<TransportState>>,
    pairing: Arc<Mutex<PairingManager>>,
    confirmations: Arc<SingleWinnerLock>,
    miniapps: Arc<Mutex<MiniAppsProxy>>,
    security_log: Arc<SecurityAuditLog>,
    events_tx: broadcast::Sender<TelegramInboundEvent>,
    state_revision_tx: watch::Sender<u64>,
    running: Arc<AtomicBool>,
    stop_notify: Arc<Notify>,
    turn_generation: Arc<AtomicU64>,
    start_lock: Mutex<()>,
    poll_handle: Mutex<Option<JoinHandle<()>>>,
    /// In-memory cache of the BotFather token (`None` = uncached, `Some(None)` = absent,
    /// `Some(Some(tok))` = validated token) so periodic snapshot polling does not spam
    /// `gnome-keyring` / OS secret-service every 8–10 seconds (P1-4).
    cached_token: Arc<Mutex<Option<Option<Zeroizing<String>>>>>,
}

impl BotFatherTransport {
    /// Creates a new `BotFatherTransport`.
    ///
    /// When `http_client` is `Some`, outbound HTTPS calls route through `EphemeralHttpClient`
    /// (zero cookies, zero cache, SSRF guard). When `http_client` is `None` (useful for
    /// local loopback mock Bot API servers in integration tests), a zero-cookie `reqwest::Client`
    /// is used directly.
    #[must_use]
    pub fn new(
        config: BotFatherConfig,
        vault: Arc<dyn SecretVault>,
        http_client: Option<Arc<dyn EphemeralHttpClient>>,
    ) -> Self {
        let (events_tx, _) = broadcast::channel(256);
        let (state_revision_tx, _) = watch::channel(0u64);
        let direct_reqwest = reqwest::Client::builder()
            .no_proxy()
            .pool_max_idle_per_host(4)
            .build()
            .unwrap_or_else(|_| reqwest::Client::new());

        let security_log = Arc::new(SecurityAuditLog::new(config.security_log_path.clone()));
        let miniapps = Arc::new(Mutex::new(MiniAppsProxy::new(
            config.confirmed_serverless_markers.clone(),
        )));

        let initial_state = TransportState::default();

        Self {
            config,
            vault,
            http_client,
            direct_reqwest,
            state: Arc::new(RwLock::new(initial_state)),
            pairing: Arc::new(Mutex::new(PairingManager::new())),
            confirmations: Arc::new(SingleWinnerLock::new()),
            miniapps,
            security_log,
            events_tx,
            state_revision_tx,
            running: Arc::new(AtomicBool::new(false)),
            stop_notify: Arc::new(Notify::new()),
            turn_generation: Arc::new(AtomicU64::new(0)),
            start_lock: Mutex::new(()),
            poll_handle: Mutex::new(None),
            cached_token: Arc::new(Mutex::new(None)),
        }
    }

    #[must_use]
    pub fn subscribe_state_changes(&self) -> watch::Receiver<u64> {
        self.state_revision_tx.subscribe()
    }

    fn bump_state_revision(&self) {
        let next = (*self.state_revision_tx.borrow()).wrapping_add(1);
        let _ = self.state_revision_tx.send(next);
    }

    #[must_use]
    pub fn config(&self) -> &BotFatherConfig {
        &self.config
    }

    #[must_use]
    pub fn confirmations(&self) -> &Arc<SingleWinnerLock> {
        &self.confirmations
    }

    #[must_use]
    pub fn security_log(&self) -> &Arc<SecurityAuditLog> {
        &self.security_log
    }

    #[must_use]
    pub fn miniapps_proxy(&self) -> &Arc<Mutex<MiniAppsProxy>> {
        &self.miniapps
    }

    #[must_use]
    pub fn turn_generation(&self) -> u64 {
        self.turn_generation.load(Ordering::SeqCst)
    }

    /// Reads the BotFather token from `SecretVault` and validates its format.
    pub async fn load_validated_token(&self) -> Result<Zeroizing<String>> {
        if let Some(cached) = self.cached_token.lock().await.clone() {
            return cached.ok_or(TelegramError::InvalidTokenFormat);
        }
        let maybe = self
            .vault
            .get(&self.config.vault_service, &self.config.vault_account)
            .await?;
        let Some(token) = maybe else {
            *self.cached_token.lock().await = Some(None);
            return Err(TelegramError::InvalidTokenFormat);
        };
        let trimmed = token.trim();
        if !is_valid_botfather_token(trimmed) {
            *self.cached_token.lock().await = Some(None);
            return Err(TelegramError::InvalidTokenFormat);
        }
        let validated = Zeroizing::new(trimmed.to_string());
        *self.cached_token.lock().await = Some(Some(validated.clone()));
        Ok(validated)
    }

    /// Saves or rotates the BotFather token in `SecretVault`.
    /// Changing the token clears paired owner, active pairing codes, pending confirmations,
    /// halts active turns, clears 409 conflicts, and resets `update_offset` to 0.
    pub async fn set_token(&self, new_token: &str) -> Result<()> {
        let trimmed = new_token.trim();
        if !is_valid_botfather_token(trimmed) {
            return Err(TelegramError::InvalidTokenFormat);
        }

        let previous = self
            .vault
            .get(&self.config.vault_service, &self.config.vault_account)
            .await
            .ok()
            .flatten();

        let token_changed = previous.as_ref().is_some_and(|old| old.trim() != trimmed);

        if token_changed {
            self.reset_on_token_change(previous.as_deref().map(|s| s.trim()))
                .await;
        }

        self.vault
            .set(
                &self.config.vault_service,
                &self.config.vault_account,
                trimmed,
            )
            .await?;
        *self.cached_token.lock().await = Some(Some(Zeroizing::new(trimmed.to_string())));
        Ok(())
    }

    /// Removes the BotFather token from `SecretVault` and resets all paired/polling state.
    pub async fn remove_token(&self) -> Result<()> {
        let previous = self
            .vault
            .get(&self.config.vault_service, &self.config.vault_account)
            .await
            .ok()
            .flatten();

        self.stop().await?;
        self.reset_on_token_change(previous.as_deref().map(|s| s.trim()))
            .await;
        self.vault
            .delete(&self.config.vault_service, &self.config.vault_account)
            .await?;
        *self.cached_token.lock().await = Some(None);
        Ok(())
    }

    async fn reset_on_token_change(&self, previous_token: Option<&str>) {
        // Halt active turns & cancel polling.
        self.turn_generation.fetch_add(1, Ordering::SeqCst);
        self.running.store(false, Ordering::SeqCst);
        self.stop_notify.notify_waiters();

        // Drain unsettled confirmations and best-effort close them on old token.
        let unsettled = self.confirmations.drain_unsettled().await;
        if let Some(old_tok) = previous_token {
            if is_valid_botfather_token(old_tok) {
                for rec in unsettled {
                    if let Some(msg_ref) = rec.msg_ref {
                        if let Some((chat_id, msg_id)) = parse_msg_ref(&msg_ref) {
                            let _ = self
                                .call_bot_api_with_token(
                                    old_tok,
                                    "editMessageText",
                                    json!({
                                        "chat_id": chat_id,
                                        "message_id": msg_id,
                                        "text": "Confirmation closed (bot token changed)."
                                    }),
                                    5_000,
                                )
                                .await;
                        }
                    }
                }
            }
        }

        self.pairing.lock().await.reset_all();
        let mut st = self.state.write().await;
        st.paired_owner_chat_id = None;
        st.bot_identity = None;
        st.update_offset = 0;
        st.conflict_409_timestamps.clear();
        st.consecutive_failures = 0;
        st.backoff_until = None;
        st.last_error = None;
        st.pending_albums.clear();
        st.ephemeral_answers.clear();
        st.inline_sessions.clear();
        st.webhook_inspected_on_conflict = false;
        st.user_avatar_cache.clear();
        st.chat_profile_cache.clear();
        st.phase = PollingPhase::Off;
    }

    /// Pairs an explicit owner chat ID (e.g., from persisted pairing seal or test setup).
    pub async fn set_paired_owner(&self, owner_chat_id: Option<i64>) {
        self.state.write().await.paired_owner_chat_id = owner_chat_id;
    }

    pub async fn current_update_offset(&self) -> i64 {
        self.state.read().await.update_offset
    }

    pub async fn record_409_conflict_at(&self, now: DateTime<Utc>) -> u32 {
        let mut st = self.state.write().await;
        st.conflict_409_timestamps.push_back(now);
        prune_409_window(&mut st.conflict_409_timestamps, now);
        st.conflict_409_timestamps.len() as u32
    }

    pub async fn conflict_409_count_at(&self, now: DateTime<Utc>) -> u32 {
        let mut st = self.state.write().await;
        prune_409_window(&mut st.conflict_409_timestamps, now);
        st.conflict_409_timestamps.len() as u32
    }

    fn build_endpoint_url(&self, method: &str, token: &str) -> String {
        let base = self.config.api_base_url.trim_end_matches('/');
        format!("{base}/bot{token}/{method}")
    }

    async fn send_http_json(
        &self,
        url: &str,
        body_bytes: Vec<u8>,
        timeout_ms: u64,
        active_token: Option<&str>,
    ) -> Result<EphemeralHttpResponse> {
        let mut headers = BTreeMap::new();
        headers.insert("Content-Type".to_string(), "application/json".to_string());
        headers.insert(
            "Cache-Control".to_string(),
            "no-store, no-cache".to_string(),
        );

        if let Some(client) = &self.http_client {
            let req = EphemeralHttpRequest {
                method: HttpMethod::Post,
                url: url.to_string(),
                headers,
                body: body_bytes,
                timeout_ms,
                follow_redirects: false,
                verify_remote_ip_within_ms: Some(3_000),
            };
            client.send_request(req).await.map_err(|e| {
                let scrubbed = scrub_bot_secrets(&e.to_string(), active_token);
                TelegramError::Other(scrubbed)
            })
        } else {
            let resp = self
                .direct_reqwest
                .post(url)
                .header("Content-Type", "application/json")
                .header("Cache-Control", "no-store, no-cache")
                .timeout(Duration::from_millis(timeout_ms.max(500)))
                .body(body_bytes)
                .send()
                .await
                .map_err(|e| {
                    let scrubbed = scrub_bot_secrets(&e.to_string(), active_token);
                    TelegramError::Other(scrubbed)
                })?;

            let status = resp.status().as_u16();
            let mut out_headers = BTreeMap::new();
            for (k, v) in resp.headers() {
                if let Ok(val) = v.to_str() {
                    out_headers.insert(k.as_str().to_string(), val.to_string());
                }
            }
            let body = resp
                .bytes()
                .await
                .map_err(|e| TelegramError::Other(scrub_bot_secrets(&e.to_string(), active_token)))?
                .to_vec();
            Ok(EphemeralHttpResponse {
                status,
                headers: out_headers,
                body,
                resolved_remote_ip: None,
            })
        }
    }

    pub async fn call_bot_api(
        &self,
        method: &str,
        payload: Value,
        timeout_ms: u64,
    ) -> Result<Value> {
        let token = self.load_validated_token().await?;
        self.call_bot_api_with_token(token.trim(), method, payload, timeout_ms)
            .await
    }

    async fn call_bot_api_with_token(
        &self,
        token: &str,
        method: &str,
        payload: Value,
        timeout_ms: u64,
    ) -> Result<Value> {
        let url = self.build_endpoint_url(method, token);
        let body_bytes = serde_json::to_vec(&payload)
            .map_err(|e| TelegramError::Other(format!("JSON encode failed: {e}")))?;
        let resp = self
            .send_http_json(&url, body_bytes, timeout_ms, Some(token))
            .await?;

        let parsed_env: Option<BotApiEnvelope> = serde_json::from_slice(&resp.body).ok();
        let retry_after = parsed_env
            .as_ref()
            .and_then(|e| e.parameters.as_ref())
            .and_then(|p| p.retry_after)
            .or_else(|| {
                resp.headers
                    .get("retry-after")
                    .or_else(|| resp.headers.get("Retry-After"))
                    .and_then(|v| v.parse::<u64>().ok())
            });

        let desc = parsed_env
            .as_ref()
            .and_then(|e| e.description.as_deref())
            .unwrap_or("Bot API error");
        let scrubbed_desc = scrub_bot_secrets(desc, Some(token));

        let status = parsed_env
            .as_ref()
            .and_then(|e| e.error_code)
            .unwrap_or(resp.status);

        if resp.status == 409 || status == 409 {
            return Err(TelegramError::Conflict(scrubbed_desc));
        }
        if resp.status == 429 || status == 429 {
            return Err(TelegramError::RateLimited {
                retry_after_secs: retry_after.unwrap_or(5).clamp(1, RETRY_AFTER_MAX_SECS),
            });
        }
        if resp.status == 401 || resp.status == 404 || status == 401 || status == 404 {
            return Err(TelegramError::Other(format!(
                "permanent_auth_failure ({status}): {scrubbed_desc}"
            )));
        }

        if !(200..300).contains(&resp.status) {
            return Err(TelegramError::Other(format!(
                "HTTP {status}: {scrubbed_desc}"
            )));
        }

        let env = parsed_env.ok_or_else(|| {
            TelegramError::Other(format!("malformed Bot API JSON response for {method}"))
        })?;
        if !env.ok {
            return Err(TelegramError::Other(format!(
                "Bot API {method} failed ({status}): {scrubbed_desc}"
            )));
        }
        Ok(env.result.unwrap_or(Value::Null))
    }

    /// Calls ONLY Bot API `getMe` (8s timeout), preserves any already-cached `bot_avatar_data_url`
    /// for the same bot `id`, updates cached `bot_identity`, and returns immediately without
    /// blocking on sequential avatar HTTP fetches.
    pub async fn get_me_fast(&self) -> Result<BotIdentity> {
        let res = self.call_bot_api("getMe", json!({}), 8_000).await?;
        let id = res.get("id").and_then(Value::as_i64).unwrap_or(0);
        let first_name = trimmed_non_empty(res.get("first_name").and_then(Value::as_str));
        let username = res
            .get("username")
            .and_then(Value::as_str)
            .map(ToString::to_string);
        let can_join_groups = res
            .get("can_join_groups")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        let can_read_all_group_messages = res
            .get("can_read_all_group_messages")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        let supports_inline_queries = res
            .get("supports_inline_queries")
            .and_then(Value::as_bool)
            .unwrap_or(false);

        let mut st = self.state.write().await;
        let cached_avatar = st
            .bot_identity
            .as_ref()
            .filter(|prev| prev.id == id && id > 0)
            .and_then(|prev| prev.bot_avatar_data_url.clone());

        let identity = BotIdentity {
            id,
            first_name,
            username,
            can_join_groups,
            can_read_all_group_messages,
            supports_inline_queries,
            bot_avatar_data_url: cached_avatar,
        };
        st.bot_identity = Some(identity.clone());
        Ok(identity)
    }

    /// Downloads the bot's profile avatar in the background and notifies state subscribers if changed.
    pub async fn refresh_bot_avatar(&self) -> Option<String> {
        let bot_id = self
            .state
            .read()
            .await
            .bot_identity
            .as_ref()
            .map(|b| b.id)
            .unwrap_or(0);
        if bot_id <= 0 {
            return None;
        }
        let fetched = self.fetch_user_avatar_data_url_uncached(bot_id).await;
        let changed = {
            let mut st = self.state.write().await;
            if let Some(identity) = st.bot_identity.as_mut().filter(|b| b.id == bot_id) {
                if identity.bot_avatar_data_url != fetched {
                    identity.bot_avatar_data_url = fetched.clone();
                    true
                } else {
                    false
                }
            } else {
                false
            }
        };
        if changed {
            self.bump_state_revision();
        }
        fetched
    }

    pub async fn get_me(&self) -> Result<BotIdentity> {
        let mut identity = self.get_me_fast().await?;
        if identity.id > 0 {
            let avatar = self.fetch_user_avatar_data_url_uncached(identity.id).await;
            if avatar.is_some() {
                identity.bot_avatar_data_url = avatar.clone();
                let mut st = self.state.write().await;
                if let Some(cached) = st.bot_identity.as_mut() {
                    if cached.id == identity.id {
                        cached.bot_avatar_data_url = avatar;
                    }
                }
            }
        }
        Ok(identity)
    }

    pub async fn bot_avatar_data_url(&self) -> Option<String> {
        self.state
            .read()
            .await
            .bot_identity
            .as_ref()
            .and_then(|b| b.bot_avatar_data_url.clone())
    }

    pub async fn can_read_all_group_messages(&self) -> Option<bool> {
        self.state
            .read()
            .await
            .bot_identity
            .as_ref()
            .map(|b| b.can_read_all_group_messages)
    }

    pub async fn bot_display_name(&self) -> Option<String> {
        self.state
            .read()
            .await
            .bot_identity
            .as_ref()
            .and_then(|b| b.first_name.clone())
    }

    pub async fn bot_id(&self) -> Option<i64> {
        self.state
            .read()
            .await
            .bot_identity
            .as_ref()
            .map(|b| b.id)
            .filter(|&id| id > 0)
    }

    async fn download_bot_file_as_data_url(&self, file_id: &str) -> Option<String> {
        const MAX_BOT_AVATAR_BYTES: usize = 256 * 1024;
        use base64::engine::general_purpose::STANDARD;
        use base64::Engine as _;

        if file_id.trim().is_empty() {
            return None;
        }
        let file_val = self
            .call_bot_api("getFile", json!({ "file_id": file_id }), 5_000)
            .await
            .ok()?;
        let file_path = file_val.get("file_path")?.as_str()?.trim_start_matches('/');
        if file_path.is_empty() || file_path.contains("..") {
            return None;
        }
        let token = self.load_validated_token().await.ok()?;
        let base = self.config.api_base_url.trim_end_matches('/');
        let file_url = format!("{base}/file/bot{}/{file_path}", token.trim());

        let bytes = if let Some(client) = &self.http_client {
            let resp = client
                .send_request(EphemeralHttpRequest {
                    method: HttpMethod::Get,
                    url: file_url,
                    headers: BTreeMap::new(),
                    body: Vec::new(),
                    timeout_ms: 5_000,
                    follow_redirects: false,
                    verify_remote_ip_within_ms: Some(3_000),
                })
                .await
                .ok()?;
            if !(200..300).contains(&resp.status) {
                return None;
            }
            resp.body
        } else {
            let resp = self
                .direct_reqwest
                .get(&file_url)
                .timeout(Duration::from_millis(5_000))
                .send()
                .await
                .ok()?;
            if !resp.status().is_success() {
                return None;
            }
            resp.bytes().await.ok()?.to_vec()
        };

        if bytes.is_empty() || bytes.len() > MAX_BOT_AVATAR_BYTES {
            return None;
        }
        let mime = if bytes.starts_with(b"\x89PNG\r\n\x1a\n") {
            "image/png"
        } else if bytes.starts_with(b"RIFF") && bytes.get(8..12) == Some(b"WEBP") {
            "image/webp"
        } else {
            "image/jpeg"
        };
        Some(format!("data:{mime};base64,{}", STANDARD.encode(&bytes)))
    }

    async fn fetch_user_avatar_data_url_uncached(&self, user_id: i64) -> Option<String> {
        if user_id <= 0 {
            return None;
        }
        let photos_val = self
            .call_bot_api(
                "getUserProfilePhotos",
                json!({ "user_id": user_id, "limit": 1 }),
                5_000,
            )
            .await
            .ok()?;
        let first_photo_sizes = photos_val.get("photos")?.as_array()?.first()?.as_array()?;
        // Prefer smallest/medium >= 160px or last reasonable photo size
        let chosen = first_photo_sizes
            .iter()
            .find(|s| s.get("width").and_then(Value::as_u64).unwrap_or(0) >= 160)
            .or_else(|| first_photo_sizes.last())?;
        let file_id = chosen.get("file_id")?.as_str()?;
        self.download_bot_file_as_data_url(file_id).await
    }

    /// Fetches a Telegram user's profile avatar as a `data:` URL, cached for 10 minutes (cap 256).
    pub async fn fetch_user_avatar_data_url(&self, user_id: i64) -> Option<String> {
        if user_id <= 0 {
            return None;
        }
        let ttl = Duration::from_secs(PROFILE_CACHE_TTL_SECS);
        {
            let st = self.state.read().await;
            if let Some((cached, fetched_at)) = st.user_avatar_cache.get(&user_id) {
                if fetched_at.elapsed() < ttl {
                    return cached.clone();
                }
            }
        }
        let fetched = self.fetch_user_avatar_data_url_uncached(user_id).await;
        {
            let mut st = self.state.write().await;
            if st.user_avatar_cache.len() >= PROFILE_CACHE_CAP
                && !st.user_avatar_cache.contains_key(&user_id)
            {
                st.user_avatar_cache
                    .retain(|_, (_, ts)| ts.elapsed() < ttl);
                if st.user_avatar_cache.len() >= PROFILE_CACHE_CAP {
                    if let Some(&oldest_key) = st
                        .user_avatar_cache
                        .iter()
                        .min_by_key(|(_, (_, ts))| *ts)
                        .map(|(k, _)| k)
                    {
                        st.user_avatar_cache.remove(&oldest_key);
                    }
                }
            }
            st.user_avatar_cache
                .insert(user_id, (fetched.clone(), Instant::now()));
        }
        fetched
    }

    /// Fetches a Telegram chat's profile (`getChat` + avatar), cached for 10 minutes (cap 256).
    pub async fn fetch_chat_profile(&self, chat_id: i64) -> Option<BotFatherChatProfile> {
        if chat_id == 0 {
            return None;
        }
        let ttl = Duration::from_secs(PROFILE_CACHE_TTL_SECS);
        {
            let st = self.state.read().await;
            if let Some((cached, fetched_at)) = st.chat_profile_cache.get(&chat_id) {
                if fetched_at.elapsed() < ttl {
                    return cached.clone();
                }
            }
        }

        let profile = match self
            .call_bot_api("getChat", json!({ "chat_id": chat_id }), 5_000)
            .await
        {
            Ok(chat_val) => {
                let chat_type = chat_val.get("type").and_then(Value::as_str).unwrap_or("");
                let is_group = matches!(chat_type, "group" | "supergroup" | "channel");
                let title = trimmed_non_empty(chat_val.get("title").and_then(Value::as_str));
                let full_name = join_first_last_name(
                    chat_val.get("first_name").and_then(Value::as_str),
                    chat_val.get("last_name").and_then(Value::as_str),
                );
                let display_name = if is_group {
                    title.or(full_name)
                } else {
                    full_name.or(title)
                };
                let username = trimmed_username(chat_val.get("username").and_then(Value::as_str));

                let mut avatar_data_url = None;
                if let Some(small_file_id) = chat_val
                    .get("photo")
                    .and_then(|p| p.get("small_file_id"))
                    .and_then(Value::as_str)
                {
                    avatar_data_url = self.download_bot_file_as_data_url(small_file_id).await;
                }
                if avatar_data_url.is_none() && chat_id > 0 {
                    avatar_data_url = self.fetch_user_avatar_data_url(chat_id).await;
                }

                Some(BotFatherChatProfile {
                    display_name,
                    username,
                    avatar_data_url,
                    is_group,
                })
            }
            Err(_) => None,
        };

        {
            let mut st = self.state.write().await;
            if st.chat_profile_cache.len() >= PROFILE_CACHE_CAP
                && !st.chat_profile_cache.contains_key(&chat_id)
            {
                st.chat_profile_cache
                    .retain(|_, (_, ts)| ts.elapsed() < ttl);
                if st.chat_profile_cache.len() >= PROFILE_CACHE_CAP {
                    if let Some(&oldest_key) = st
                        .chat_profile_cache
                        .iter()
                        .min_by_key(|(_, (_, ts))| *ts)
                        .map(|(k, _)| k)
                    {
                        st.chat_profile_cache.remove(&oldest_key);
                    }
                }
            }
            st.chat_profile_cache
                .insert(chat_id, (profile.clone(), Instant::now()));
        }
        profile
    }

    pub async fn get_webhook_info(&self) -> Result<WebhookInfo> {
        let res = self
            .call_bot_api("getWebhookInfo", json!({}), 10_000)
            .await?;
        serde_json::from_value(res)
            .map_err(|e| TelegramError::Other(format!("invalid getWebhookInfo payload: {e}")))
    }

    pub async fn delete_webhook_preserving_updates(&self) -> Result<()> {
        let _ = self
            .call_bot_api(
                "deleteWebhook",
                json!({ "drop_pending_updates": false }),
                10_000,
            )
            .await?;
        Ok(())
    }

    /// Inspects webhook and automatically deletes confirmed Serverless webhooks while
    /// preserving pending updates (`drop_pending_updates: false`). External webhooks are NOT deleted.
    pub async fn reclaim_serverless_webhook(&self) -> Result<WebhookReclaimOutcome> {
        let proxy = self.miniapps.lock().await.clone();
        proxy
            .inspect_and_reclaim_webhook(
                || self.get_webhook_info(),
                || self.delete_webhook_preserving_updates(),
            )
            .await
    }

    /// Runs scheduled post-deploy Serverless webhook reclamation checks (`[1s, 3s, 8s]`).
    pub async fn run_post_deploy_webhook_reclamation(
        &self,
        delays: &[Duration],
    ) -> Result<Vec<WebhookReclaimOutcome>> {
        let proxy = self.miniapps.lock().await.clone();
        proxy
            .run_scheduled_reclamation(
                delays,
                || self.get_webhook_info(),
                || self.delete_webhook_preserving_updates(),
            )
            .await
    }

    /// Executes one Bot API `getUpdates` poll cycle and processes all inbound updates.
    /// Exposed publicly so tests can step polling deterministically as well as via `start()`.
    pub async fn poll_once(&self, now: DateTime<Utc>) -> Result<usize> {
        let (offset, poll_timeout) = {
            let st = self.state.read().await;
            let timeout = if st.pending_albums.is_empty() {
                self.config.poll_timeout_secs
            } else {
                ALBUM_POLL_TIMEOUT_SECS
            };
            (st.update_offset, timeout)
        };

        let request_timeout_ms = poll_timeout.saturating_mul(1_000).saturating_add(5_000);
        let resp = self
            .call_bot_api(
                "getUpdates",
                json!({
                    "offset": offset,
                    "timeout": poll_timeout,
                    "allowed_updates": ["message", "callback_query", "inline_query"]
                }),
                request_timeout_ms,
            )
            .await;

        match resp {
            Ok(Value::Array(updates)) => {
                {
                    let mut st = self.state.write().await;
                    st.phase = PollingPhase::Polling;
                    st.consecutive_failures = 0;
                    st.backoff_until = None;
                    st.last_error = None;
                    st.webhook_inspected_on_conflict = false;
                }
                let mut processed = 0usize;
                for upd in updates {
                    if let Some(uid) = upd.get("update_id").and_then(Value::as_i64) {
                        let mut st = self.state.write().await;
                        if uid + 1 > st.update_offset {
                            st.update_offset = uid + 1;
                        }
                    }
                    self.process_update(&upd, now).await;
                    processed += 1;
                }
                self.flush_ready_albums(now).await;
                Ok(processed)
            }
            Ok(_) => {
                self.handle_poll_error(
                    TelegramError::Other("malformed getUpdates result".into()),
                    now,
                )
                .await
            }
            Err(err) => self.handle_poll_error(err, now).await,
        }
    }

    async fn handle_poll_error(&self, err: TelegramError, now: DateTime<Utc>) -> Result<usize> {
        let token_opt = self
            .vault
            .get(&self.config.vault_service, &self.config.vault_account)
            .await
            .ok()
            .flatten();
        let scrubbed = scrub_bot_secrets(&err.to_string(), token_opt.as_deref().map(|s| s.trim()));

        if scrubbed.contains("permanent_auth_failure") {
            let mut st = self.state.write().await;
            st.phase = PollingPhase::Failed;
            st.last_error = Some(scrubbed.clone());
            self.running.store(false, Ordering::SeqCst);
            return Err(TelegramError::Other(scrubbed));
        }

        let mut inspect_webhook = false;
        let delay_secs = {
            let mut st = self.state.write().await;
            st.phase = PollingPhase::Backoff;
            st.last_error = Some(scrubbed.clone());
            st.consecutive_failures = st.consecutive_failures.saturating_add(1);

            let ra = match &err {
                TelegramError::RateLimited { retry_after_secs } => Some(*retry_after_secs),
                TelegramError::Conflict(_) => {
                    st.conflict_409_timestamps.push_back(now);
                    prune_409_window(&mut st.conflict_409_timestamps, now);
                    if !st.webhook_inspected_on_conflict {
                        st.webhook_inspected_on_conflict = true;
                        inspect_webhook = true;
                    }
                    None
                }
                _ => None,
            };
            let secs = compute_backoff_secs(st.consecutive_failures.saturating_sub(1), ra);
            st.backoff_until = Some(now + ChronoDuration::seconds(secs as i64));
            secs
        };

        if inspect_webhook {
            match self.reclaim_serverless_webhook().await {
                Ok(WebhookReclaimOutcome::ReclaimedServerless { url, .. }) => {
                    tracing::info!(
                        target: "dictator_liberated_telegram::botfather",
                        "Automatically reclaimed Serverless webhook on 409 conflict: {url}"
                    );
                }
                Ok(WebhookReclaimOutcome::ExternalWebhookRequiresConfirmation { url, .. }) => {
                    tracing::warn!(
                        target: "dictator_liberated_telegram::botfather",
                        "HTTP 409 conflict caused by non-Serverless external webhook (user confirmation required): {url}"
                    );
                }
                _ => {}
            }
        }

        let _ = delay_secs;
        Err(err)
    }

    /// Flushes buffered media-group album messages whose `0.8s` (`album_coalesce_ms`) window has elapsed.
    pub async fn flush_ready_albums(&self, now: DateTime<Utc>) -> usize {
        let ready: Vec<PendingAlbumItem> = {
            let mut st = self.state.write().await;
            let threshold_ms = self.config.album_coalesce_ms as i64;
            let ready_keys: Vec<String> = st
                .pending_albums
                .iter()
                .filter(|(_, item)| (now - item.last_seen_at).num_milliseconds() >= threshold_ms)
                .map(|(k, _)| k.clone())
                .collect();
            let mut out = Vec::with_capacity(ready_keys.len());
            for key in ready_keys {
                if let Some(item) = st.pending_albums.remove(&key) {
                    out.push(item);
                }
            }
            out
        };

        let count = ready.len();
        for item in ready {
            let merged_text = item.texts.join("\n");
            let final_text = if item.forwarded {
                let nonce = generate_fence_nonce_12hex().unwrap_or_else(|_| "000000000000".into());
                wrap_forwarded_with_nonce(&merged_text, &nonce)
            } else {
                merged_text
            };
            let _ = self.events_tx.send(TelegramInboundEvent::DirectMessage {
                chat_id: item.chat_id,
                message_id: item.first_message_id,
                text: final_text,
                forwarded: item.forwarded,
                media_group_id: Some(format!("album:{}", item.first_message_id)),
                peer: item.peer,
            });
        }
        count
    }

    async fn process_update(&self, update: &Value, now: DateTime<Utc>) {
        if let Some(msg) = update.get("message") {
            self.process_message(msg, now).await;
        } else if let Some(cb) = update.get("callback_query") {
            self.process_callback_query(cb, now).await;
        } else if let Some(iq) = update.get("inline_query") {
            self.process_inline_query(iq, now).await;
        }
    }

    async fn process_message(&self, msg: &Value, now: DateTime<Utc>) {
        let Some(chat) = msg.get("chat") else {
            return;
        };
        let chat_id = chat.get("id").and_then(Value::as_i64).unwrap_or(0);
        let chat_type = chat.get("type").and_then(Value::as_str).unwrap_or("");
        let message_id = msg.get("message_id").and_then(Value::as_i64).unwrap_or(0);
        let from_id = msg
            .get("from")
            .and_then(|f| f.get("id"))
            .and_then(Value::as_i64)
            .unwrap_or(chat_id);
        let from_is_bot = msg
            .get("from")
            .and_then(|f| f.get("is_bot"))
            .and_then(Value::as_bool)
            .unwrap_or(false);

        if from_is_bot {
            let _ = self
                .security_log
                .record_rejection(
                    from_id,
                    chat_id,
                    SecurityRejectReason::BusinessOrAwayBot,
                    "rejected bot sender message",
                    now,
                )
                .await;
            return;
        }

        // Reject via_bot, sender_chat masquerade, business/away bots.
        if msg.get("via_bot").is_some() {
            let _ = self
                .security_log
                .record_rejection(
                    from_id,
                    chat_id,
                    SecurityRejectReason::ViaBotRejected,
                    "rejected via_bot message",
                    now,
                )
                .await;
            return;
        }
        if msg.get("sender_chat").is_some() {
            let _ = self
                .security_log
                .record_rejection(
                    from_id,
                    chat_id,
                    SecurityRejectReason::SenderChatMasquerade,
                    "rejected sender_chat masquerading message",
                    now,
                )
                .await;
            return;
        }
        if msg.get("business_connection_id").is_some()
            || msg
                .get("is_automatic_forward")
                .and_then(Value::as_bool)
                .unwrap_or(false)
        {
            let _ = self
                .security_log
                .record_rejection(
                    from_id,
                    chat_id,
                    SecurityRejectReason::BusinessOrAwayBot,
                    "rejected business/away bot message",
                    now,
                )
                .await;
            return;
        }

        // Reject stale messages (> 600s old).
        if let Some(msg_date) = msg.get("date").and_then(Value::as_i64) {
            if now.timestamp() - msg_date > STALE_MESSAGE_MAX_AGE_SECS {
                let _ = self
                    .security_log
                    .record_rejection(
                        from_id,
                        chat_id,
                        SecurityRejectReason::StaleMessage,
                        format!("rejected stale message age={}s", now.timestamp() - msg_date),
                        now,
                    )
                    .await;
                return;
            }
        }

        // Enforce 20 MB Bot API file size limit on inbound media attachments.
        let file_sizes = extract_message_file_sizes(msg);
        if let Some(&oversized) = file_sizes
            .iter()
            .find(|&&sz| sz as usize > BOT_API_MAX_FILE_BYTES)
        {
            let _ = self
                .security_log
                .record_rejection(
                    from_id,
                    chat_id,
                    SecurityRejectReason::UnpairedOwnerOnly,
                    format!("rejected attachment exceeding 20 MB limit ({oversized} bytes)"),
                    now,
                )
                .await;
            return;
        }

        let raw_text = msg
            .get("text")
            .or_else(|| msg.get("caption"))
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();

        let forwarded = msg.get("forward_origin").is_some()
            || msg.get("forward_date").is_some()
            || msg.get("forward_from").is_some()
            || msg.get("forward_sender_name").is_some();

        if chat_type == "private" {
            // Check active pairing attempt first (/start <CODE>, /pair <CODE>, or bare code).
            if let Some(candidate) = PairingManager::extract_candidate_from_message(&raw_text) {
                let outcome = {
                    let mut p = self.pairing.lock().await;
                    if p.active_session(now).is_some() {
                        Some(p.verify_attempt(from_id, candidate, now))
                    } else {
                        None
                    }
                };
                if let Some(res) = outcome {
                    match res {
                        PairingAttemptOutcome::Paired => {
                            self.state.write().await.paired_owner_chat_id = Some(chat_id);
                            self.bump_state_revision();
                            if let Err(err) = self
                                .send_message(OutboundMessage {
                                    chat_id,
                                    text: "Dictator paired successfully.".into(),
                                    reply_to_message_id: None,
                                    parse_mode_markdown: false,
                                })
                                .await
                            {
                                tracing::warn!(
                                    target: "dictator_liberated_telegram::botfather",
                                    "Failed to send pairing confirmation message to chat_id={chat_id}: {err}"
                                );
                            }
                            return;
                        }
                        PairingAttemptOutcome::SenderLockedOut
                        | PairingAttemptOutcome::CodeBurned => {
                            let _ = self
                                .security_log
                                .record_rejection(
                                    from_id,
                                    chat_id,
                                    SecurityRejectReason::PairingLockedOrBurned,
                                    format!("pairing rejected ({res:?})"),
                                    now,
                                )
                                .await;
                            return;
                        }
                        PairingAttemptOutcome::MalformedIgnored
                        | PairingAttemptOutcome::WrongCode { .. }
                        | PairingAttemptOutcome::Expired
                        | PairingAttemptOutcome::NoActiveCode => {
                            let _ = self
                                .security_log
                                .record_rejection(
                                    from_id,
                                    chat_id,
                                    SecurityRejectReason::StrangerDm,
                                    format!("unpaired/invalid pairing attempt ({res:?})"),
                                    now,
                                )
                                .await;
                            return;
                        }
                    }
                }
            }

            let paired_owner = self.state.read().await.paired_owner_chat_id;
            if paired_owner != Some(chat_id) {
                let _ = self
                    .security_log
                    .record_rejection(
                        from_id,
                        chat_id,
                        SecurityRejectReason::StrangerDm,
                        "rejected private DM from unpaired sender",
                        now,
                    )
                    .await;
                return;
            }

            let bot_username = self
                .state
                .read()
                .await
                .bot_identity
                .as_ref()
                .and_then(|b| b.username.clone());
            if is_bare_start_command(&raw_text, bot_username.as_deref()) {
                if let Err(err) = self
                    .send_message(OutboundMessage {
                        chat_id,
                        text: "Dictator is connected and ready. Send any message to chat.".into(),
                        reply_to_message_id: None,
                        parse_mode_markdown: false,
                    })
                    .await
                {
                    tracing::warn!(
                        target: "dictator_liberated_telegram::botfather",
                        "Failed to send /start ready message to chat_id={chat_id}: {err}"
                    );
                }
                return;
            }

            let peer_info = extract_inbound_peer_info(msg, chat_type, from_id, paired_owner);

            if let Some(mg_id) = msg.get("media_group_id").and_then(Value::as_str) {
                let mut st = self.state.write().await;
                let entry = st
                    .pending_albums
                    .entry(mg_id.to_string())
                    .or_insert_with(|| PendingAlbumItem {
                        chat_id,
                        first_message_id: message_id,
                        texts: Vec::new(),
                        forwarded,
                        file_sizes: Vec::new(),
                        last_seen_at: now,
                        peer: Some(peer_info.clone()),
                    });
                if !raw_text.is_empty() {
                    entry.texts.push(raw_text);
                }
                entry.forwarded |= forwarded;
                entry.file_sizes.extend(file_sizes);
                entry.last_seen_at = now;
                return;
            }

            let final_text = if forwarded {
                let nonce = generate_fence_nonce_12hex().unwrap_or_else(|_| "000000000000".into());
                wrap_forwarded_with_nonce(&raw_text, &nonce)
            } else {
                raw_text
            };

            let _ = self.events_tx.send(TelegramInboundEvent::DirectMessage {
                chat_id,
                message_id,
                text: final_text,
                forwarded,
                media_group_id: None,
                peer: Some(peer_info),
            });
            return;
        }

        if chat_type == "group" || chat_type == "supergroup" {
            let (paired_owner, bot_username, bot_id) = {
                let st = self.state.read().await;
                (
                    st.paired_owner_chat_id,
                    st.bot_identity.as_ref().and_then(|b| b.username.clone()),
                    st.bot_identity.as_ref().map(|b| b.id),
                )
            };

            let peer_info = extract_inbound_peer_info(msg, chat_type, from_id, paired_owner);

            let mentions_bot = bot_username.as_deref().is_some_and(|uname| {
                let clean = uname.trim().trim_start_matches('@');
                !clean.is_empty()
                    && raw_text
                        .to_ascii_lowercase()
                        .contains(&format!("@{}", clean.to_ascii_lowercase()))
            });
            let replies_to_bot = bot_id.is_some_and(|bid| {
                bid > 0
                    && msg
                        .get("reply_to_message")
                        .and_then(|r| r.get("from"))
                        .and_then(|f| f.get("id"))
                        .and_then(Value::as_i64)
                        == Some(bid)
            });

            // Owner messages in group: slash commands, @bot mentions, or replies to the bot.
            if paired_owner == Some(from_id)
                && (raw_text.trim_start().starts_with('/') || mentions_bot || replies_to_bot)
            {
                if raw_text.trim_start().starts_with('/') && !forwarded {
                    let within_60s = msg
                        .get("date")
                        .and_then(Value::as_i64)
                        .is_none_or(|d| now.timestamp() - d <= EPHEMERAL_GROUP_WINDOW_SECS);
                    if within_60s {
                        let topic_id = msg.get("message_thread_id").and_then(Value::as_i64);
                        let _ = self
                            .record_ephemeral_group_answer(chat_id, topic_id, &raw_text, now)
                            .await;
                    }
                }
                let _ = self.events_tx.send(TelegramInboundEvent::DirectMessage {
                    chat_id,
                    message_id,
                    text: raw_text,
                    forwarded,
                    media_group_id: None,
                    peer: Some(peer_info),
                });
                return;
            }

            let is_ask_cmd = is_group_ask_command(&raw_text, bot_username.as_deref());

            // Guest mention, reply, or /ask command in shared chat: strip Unicode bidi/invisible scalars before emitting.
            if mentions_bot || replies_to_bot || is_ask_cmd {
                let clean_text = strip_bidi_and_invisible(&raw_text);
                let _ = self.events_tx.send(TelegramInboundEvent::GuestMention {
                    chat_id,
                    message_id,
                    text: clean_text,
                    peer: Some(peer_info),
                });
            }
        }
    }

    async fn record_ephemeral_group_answer(
        &self,
        group_chat_id: i64,
        topic_thread_id: Option<i64>,
        text: &str,
        now: DateTime<Utc>,
    ) -> String {
        let answer_id = generate_fence_nonce_12hex().unwrap_or_else(|_| "ephemeral001".into());
        let mut st = self.state.write().await;
        if st.ephemeral_answers.len() >= EPHEMERAL_CACHE_CAP {
            st.ephemeral_answers.pop_front();
        }
        st.ephemeral_answers.push_back(EphemeralGroupAnswer {
            answer_id: answer_id.clone(),
            group_chat_id,
            topic_thread_id,
            text: text.to_string(),
            created_at: now,
        });
        answer_id
    }

    async fn process_callback_query(&self, cb: &Value, now: DateTime<Utc>) {
        let callback_id = cb
            .get("id")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
        let from_id = cb
            .get("from")
            .and_then(|f| f.get("id"))
            .and_then(Value::as_i64)
            .unwrap_or(0);
        let data = cb
            .get("data")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
        let message_id = cb
            .get("message")
            .and_then(|m| m.get("message_id"))
            .and_then(Value::as_i64)
            .unwrap_or(0);
        let chat_id = cb
            .get("message")
            .and_then(|m| m.get("chat"))
            .and_then(|c| c.get("id"))
            .and_then(Value::as_i64)
            .unwrap_or(from_id);

        let paired_owner = self.state.read().await.paired_owner_chat_id;
        if paired_owner != Some(from_id) {
            let _ = self
                .security_log
                .record_rejection(
                    from_id,
                    chat_id,
                    SecurityRejectReason::UnpairedOwnerOnly,
                    "rejected callback_query from non-owner",
                    now,
                )
                .await;
            return;
        }

        // Ephemeral group Post-to-Group / Save-to-DM buttons (1h TTL)
        if let Some(rest) = data.strip_prefix("ephemeral:") {
            let mut parts = rest.splitn(2, ':');
            if let (Some(action), Some(ans_id)) = (parts.next(), parts.next()) {
                let maybe_ans = {
                    let st = self.state.read().await;
                    st.ephemeral_answers
                        .iter()
                        .find(|a| {
                            a.answer_id == ans_id
                                && (now - a.created_at).num_seconds() <= EPHEMERAL_BUTTON_TTL_SECS
                        })
                        .cloned()
                };
                if let Some(ans) = maybe_ans {
                    let target_chat = if action == "post" {
                        ans.group_chat_id
                    } else {
                        from_id
                    };
                    let _ = self
                        .send_message(OutboundMessage {
                            chat_id: target_chat,
                            text: sanitize_public_reply(&ans.text),
                            reply_to_message_id: ans.topic_thread_id,
                            parse_mode_markdown: false,
                        })
                        .await;
                }
            }
            let _ = self
                .call_bot_api(
                    "answerCallbackQuery",
                    json!({ "callback_query_id": callback_id }),
                    5_000,
                )
                .await;
            return;
        }

        if let Some((token_hex, outcome)) = parse_callback_data(&data) {
            let claim_res = self
                .confirmations
                .try_claim(&token_hex, ConfirmChannel::RemoteBot, outcome, now)
                .await;
            if claim_res.is_ok() {
                if let Some(rec) = self.confirmations.get_record(&token_hex).await {
                    if let Some(msg_ref) = rec.msg_ref {
                        let _ = self
                            .update_confirmation_card(&msg_ref, outcome.label())
                            .await;
                    }
                }
            }
            let _ = self
                .call_bot_api(
                    "answerCallbackQuery",
                    json!({
                        "callback_query_id": callback_id,
                        "text": if claim_res.is_ok() { outcome.label() } else { "Already resolved or unavailable" }
                    }),
                    5_000,
                )
                .await;

            let _ = self.events_tx.send(TelegramInboundEvent::CallbackQuery {
                callback_id,
                chat_id,
                message_id,
                token_hex,
                data,
            });
        }
    }

    async fn process_inline_query(&self, iq: &Value, now: DateTime<Utc>) {
        let query_id = iq
            .get("id")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
        let from_user_id = iq
            .get("from")
            .and_then(|f| f.get("id"))
            .and_then(Value::as_i64)
            .unwrap_or(0);
        let query = strip_bidi_and_invisible(iq.get("query").and_then(Value::as_str).unwrap_or(""));

        let paired_owner = self.state.read().await.paired_owner_chat_id;
        if paired_owner != Some(from_user_id) {
            let _ = self
                .security_log
                .record_rejection(
                    from_user_id,
                    from_user_id,
                    SecurityRejectReason::ForbiddenGroupOrInline,
                    "rejected inline_query from non-owner",
                    now,
                )
                .await;
            return;
        }

        // Register 10m freshness window for isolated temporary inline session.
        {
            let mut st = self.state.write().await;
            let cutoff = now - ChronoDuration::seconds(INLINE_QUERY_FRESHNESS_SECS);
            st.inline_sessions.retain(|_, ts| *ts >= cutoff);
            st.inline_sessions.insert(query_id.clone(), now);
        }

        let _ = self.events_tx.send(TelegramInboundEvent::InlineQuery {
            query_id,
            from_user_id,
            query,
        });
    }

    /// Formats a guest-mention Pass 1 prompt (no tools, `<= 50` recent messages) stripping
    /// Unicode bidi/invisible scalars from all titles and message bodies.
    #[must_use]
    pub fn build_guest_mention_pass1_prompt(
        chat_title: &str,
        recent_messages: &[String],
        mention_text: &str,
    ) -> String {
        let safe_title = sanitize_title(chat_title);
        let limited: Vec<String> = recent_messages
            .iter()
            .rev()
            .take(GUEST_MENTION_PASS1_MAX_MSGS)
            .rev()
            .map(|m| strip_bidi_and_invisible(m))
            .collect();
        let safe_mention = strip_bidi_and_invisible(mention_text);
        format!(
            "Shared chat: {safe_title}\nRecent context ({} msgs, tools disabled):\n{}\nMention: {safe_mention}",
            limited.len(),
            limited.join("\n")
        )
    }

    /// Sanitizes an outgoing public/guest reply (bidi stripping, unmasked links, fullwidth `@`).
    #[must_use]
    pub fn format_public_guest_reply(reply: &str) -> String {
        sanitize_public_reply(reply)
    }
}

fn trimmed_non_empty(val: Option<&str>) -> Option<String> {
    val.map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToString::to_string)
}

fn trimmed_username(val: Option<&str>) -> Option<String> {
    val.map(|s| s.trim().trim_start_matches('@'))
        .filter(|s| !s.is_empty())
        .map(ToString::to_string)
}

fn join_first_last_name(first: Option<&str>, last: Option<&str>) -> Option<String> {
    let f = first.map(str::trim).unwrap_or("");
    let l = last.map(str::trim).unwrap_or("");
    match (f.is_empty(), l.is_empty()) {
        (true, true) => None,
        (false, true) => Some(f.to_string()),
        (true, false) => Some(l.to_string()),
        (false, false) => Some(format!("{f} {l}")),
    }
}

fn is_bare_start_command(raw_text: &str, bot_username: Option<&str>) -> bool {
    let trimmed = raw_text.trim();
    if trimmed.is_empty() || trimmed.chars().any(char::is_whitespace) {
        return false;
    }
    let lower = trimmed.to_ascii_lowercase();
    if lower == "/start" {
        return true;
    }
    if let Some(uname) = bot_username
        .map(|s| s.trim().trim_start_matches('@'))
        .filter(|s| !s.is_empty())
    {
        return lower == format!("/start@{}", uname.to_ascii_lowercase());
    }
    false
}

fn is_group_ask_command(raw_text: &str, bot_username: Option<&str>) -> bool {
    let Some(first) = raw_text.trim_start().split_whitespace().next() else {
        return false;
    };
    let lower = first.to_ascii_lowercase();
    if lower == "/ask" {
        return true;
    }
    if let Some(uname) = bot_username
        .map(|s| s.trim().trim_start_matches('@'))
        .filter(|s| !s.is_empty())
    {
        return lower == format!("/ask@{}", uname.to_ascii_lowercase());
    }
    false
}

fn extract_inbound_peer_info(
    msg: &Value,
    chat_type: &str,
    from_id: i64,
    paired_owner: Option<i64>,
) -> InboundPeerInfo {
    let from = msg.get("from");
    let chat = msg.get("chat");
    let sender_display_name = join_first_last_name(
        from.and_then(|f| f.get("first_name"))
            .and_then(Value::as_str),
        from.and_then(|f| f.get("last_name"))
            .and_then(Value::as_str),
    );
    let sender_username =
        trimmed_username(from.and_then(|f| f.get("username")).and_then(Value::as_str));
    let chat_title = trimmed_non_empty(chat.and_then(|c| c.get("title")).and_then(Value::as_str));
    let chat_username =
        trimmed_username(chat.and_then(|c| c.get("username")).and_then(Value::as_str));
    InboundPeerInfo {
        from_user_id: from_id,
        sender_display_name,
        sender_username,
        chat_title,
        chat_username,
        is_group: matches!(chat_type, "group" | "supergroup"),
        is_owner: paired_owner == Some(from_id),
    }
}

fn prune_409_window(queue: &mut VecDeque<DateTime<Utc>>, now: DateTime<Utc>) {
    let cutoff = now - ChronoDuration::seconds(CONFLICT_409_WINDOW_SECS);
    while let Some(front) = queue.front() {
        if *front < cutoff {
            queue.pop_front();
        } else {
            break;
        }
    }
}

fn extract_message_file_sizes(msg: &Value) -> Vec<u64> {
    let mut sizes = Vec::new();
    for key in [
        "document",
        "audio",
        "video",
        "video_note",
        "voice",
        "animation",
    ] {
        if let Some(sz) = msg
            .get(key)
            .and_then(|v| v.get("file_size"))
            .and_then(Value::as_u64)
        {
            sizes.push(sz);
        }
    }
    if let Some(Value::Array(photos)) = msg.get("photo") {
        if let Some(largest) = photos.iter().max_by_key(|p| {
            let w = p.get("width").and_then(Value::as_u64).unwrap_or(0);
            let h = p.get("height").and_then(Value::as_u64).unwrap_or(0);
            w * h
        }) {
            if let Some(sz) = largest.get("file_size").and_then(Value::as_u64) {
                sizes.push(sz);
            }
        }
    }
    sizes
}

fn parse_msg_ref(msg_ref: &str) -> Option<(i64, i64)> {
    let (c, m) = msg_ref.split_once(':')?;
    Some((c.parse().ok()?, m.parse().ok()?))
}

fn is_http_400_bot_api_error(msg: &str) -> bool {
    msg.contains("HTTP 400") || msg.contains("failed (400)")
}

fn is_non_retryable_bot_api_error(msg: &str) -> bool {
    msg.contains("permanent_auth_failure")
        || msg.contains("HTTP 400")
        || msg.contains("HTTP 403")
        || msg.contains("failed (400)")
        || msg.contains("failed (403)")
}

fn is_unsupported_in_v1_action(action: &str) -> bool {
    let a = action.to_ascii_lowercase();
    a.starts_with("client_hooks.")
        || a.starts_with("hooks.")
        || a.starts_with("companion.")
        || a.starts_with("shared_assets.")
        || a.starts_with("design_lane.")
        || a.starts_with("screen_override.")
        || a.starts_with("addon.")
        || a.starts_with("userbot.")
        || matches!(
            a.as_str(),
            "read_messages"
                | "get_messages"
                | "list_chats"
                | "get_chats"
                | "list_contacts"
                | "get_contacts"
                | "search_messages"
                | "search_global"
                | "get_folders"
                | "read_saved_messages"
                | "delete_chat"
                | "block_user"
                | "join_channel"
                | "leave_channel"
                | "pin_message"
                | "create_poll"
                | "start_call"
                | "phone_call"
                | "read_history"
        )
}

#[async_trait]
impl TelegramTransport for BotFatherTransport {
    fn transport_kind(&self) -> TelegramTransportKind {
        TelegramTransportKind::BotFatherV1
    }

    fn capabilities(&self) -> TelegramCapabilities {
        TelegramCapabilities {
            supported: true,
            reason: None,
            supports_bot_dm: true,
            supports_streaming_edits: true,
            supports_confirmation_cards: true,
            supports_miniapps_proxy: true,
            supports_companion_ipc: false,
            supports_client_hooks: false,
            supports_design_lane: false,
        }
    }

    async fn start(&self) -> Result<()> {
        let _lifecycle_guard = self.start_lock.lock().await;
        if self.running.load(Ordering::SeqCst) {
            return Ok(());
        }
        // Clean up any finished/aborted stale handle before spawning a fresh worker.
        if let Some(old) = self.poll_handle.lock().await.take() {
            old.abort();
            let _ = old.await;
        }

        let _ = self.load_validated_token().await?;
        {
            let mut st = self.state.write().await;
            st.phase = PollingPhase::Validating;
            st.last_error = None;
        }

        let cached_identity = self.state.read().await.bot_identity.clone();
        let identity = if let Some(cached) = cached_identity {
            cached
        } else {
            match self.get_me_fast().await {
                Ok(id) => id,
                Err(err) => {
                    let token_opt = self
                        .vault
                        .get(&self.config.vault_service, &self.config.vault_account)
                        .await
                        .ok()
                        .flatten();
                    let msg =
                        scrub_bot_secrets(&err.to_string(), token_opt.as_deref().map(|s| s.trim()));
                    let mut st = self.state.write().await;
                    st.phase = if msg.contains("permanent_auth_failure") {
                        PollingPhase::Failed
                    } else {
                        PollingPhase::Backoff
                    };
                    st.last_error = Some(msg.clone());
                    return Err(TelegramError::Other(msg));
                }
            }
        };

        {
            let mut st = self.state.write().await;
            st.bot_identity = Some(identity);
            st.phase = PollingPhase::Polling;
            st.consecutive_failures = 0;
            st.backoff_until = None;
            st.last_error = None;
        }

        self.running.store(true, Ordering::SeqCst);
        let running = self.running.clone();
        let stop_notify = self.stop_notify.clone();
        let state = self.state.clone();
        let config = self.config.clone();
        let vault = self.vault.clone();
        let http_client = self.http_client.clone();
        let direct_reqwest = self.direct_reqwest.clone();
        let pairing = self.pairing.clone();
        let confirmations = self.confirmations.clone();
        let miniapps = self.miniapps.clone();
        let security_log = self.security_log.clone();
        let events_tx = self.events_tx.clone();
        let state_revision_tx = self.state_revision_tx.clone();
        let turn_generation = self.turn_generation.clone();
        let cached_token = Arc::clone(&self.cached_token);

        let worker = tokio::spawn(async move {
            let runner = BotFatherTransport {
                config,
                vault,
                http_client,
                direct_reqwest,
                state,
                pairing,
                confirmations,
                miniapps,
                security_log,
                events_tx,
                state_revision_tx,
                running: running.clone(),
                stop_notify: stop_notify.clone(),
                turn_generation,
                start_lock: Mutex::new(()),
                poll_handle: Mutex::new(None),
                cached_token,
            };

            // Best-effort startup housekeeping in the background so start() returns immediately.
            let _ = runner
                .call_bot_api(
                    "setMyCommands",
                    json!({
                        "commands": [
                            { "command": "status", "description": "Check Dictator status" },
                            { "command": "ask", "description": "Ask Dictator in this group" }
                        ],
                        "scope": { "type": "all_group_chats" }
                    }),
                    5_000,
                )
                .await;
            let _ = runner.reclaim_serverless_webhook().await;
            let _ = runner.refresh_bot_avatar().await;

            while running.load(Ordering::SeqCst) {
                let now = Utc::now();
                let backoff_sleep = {
                    let st = runner.state.read().await;
                    st.backoff_until
                        .and_then(|until| (until - now).to_std().ok())
                };
                if let Some(dur) = backoff_sleep {
                    tokio::select! {
                        _ = stop_notify.notified() => break,
                        _ = tokio::time::sleep(dur.min(Duration::from_secs(BACKOFF_MAX_SECS))) => {}
                    }
                    if !running.load(Ordering::SeqCst) {
                        break;
                    }
                }

                tokio::select! {
                    _ = stop_notify.notified() => break,
                    res = runner.poll_once(Utc::now()) => {
                        if let Err(TelegramError::Other(msg)) = res {
                            if msg.contains("permanent_auth_failure") {
                                break;
                            }
                        }
                    }
                }
            }
        });

        *self.poll_handle.lock().await = Some(worker);
        Ok(())
    }

    async fn stop(&self) -> Result<()> {
        let _lifecycle_guard = self.start_lock.lock().await;
        self.running.store(false, Ordering::SeqCst);
        self.stop_notify.notify_waiters();
        if let Some(handle) = self.poll_handle.lock().await.take() {
            handle.abort();
            let _ = handle.await;
        }
        self.state.write().await.phase = PollingPhase::Off;
        Ok(())
    }

    async fn status(&self) -> TelegramTransportStatus {
        let now = Utc::now();
        let mut st = self.state.write().await;
        prune_409_window(&mut st.conflict_409_timestamps, now);
        TelegramTransportStatus {
            kind: TelegramTransportKind::BotFatherV1,
            phase: st.phase,
            paired_owner_chat_id: st.paired_owner_chat_id,
            bot_username: st.bot_identity.as_ref().and_then(|b| b.username.clone()),
            conflict_409_count_3h: st.conflict_409_timestamps.len() as u32,
            last_error: st.last_error.clone(),
        }
    }

    async fn start_pairing(&self) -> Result<PairingSession> {
        let _ = self.load_validated_token().await?;
        let username = self
            .state
            .read()
            .await
            .bot_identity
            .as_ref()
            .and_then(|b| b.username.clone());
        self.pairing
            .lock()
            .await
            .start_session(username.as_deref(), Utc::now())
    }

    async fn cancel_pairing(&self) -> Result<()> {
        self.pairing.lock().await.cancel();
        Ok(())
    }

    async fn disconnect(&self) -> Result<()> {
        self.pairing.lock().await.reset_all();
        self.state.write().await.paired_owner_chat_id = None;
        Ok(())
    }

    fn subscribe_events(&self) -> broadcast::Receiver<TelegramInboundEvent> {
        self.events_tx.subscribe()
    }

    async fn send_message(&self, req: OutboundMessage) -> Result<SentMessageReceipt> {
        let chunks = split_markdown_utf16(&req.text, TELEGRAM_SAFE_CHUNK_UTF16);
        let mut message_ids = Vec::with_capacity(chunks.len());

        for (idx, chunk) in chunks.into_iter().enumerate() {
            let mut body = json!({
                "chat_id": req.chat_id,
                "text": chunk,
            });
            if idx == 0 {
                if let Some(reply_id) = req.reply_to_message_id.filter(|&id| id > 0) {
                    body["reply_to_message_id"] = json!(reply_id);
                    body["allow_sending_without_reply"] = json!(true);
                }
            }
            if req.parse_mode_markdown {
                body["parse_mode"] = json!("Markdown");
            }

            let mut rate_limit_attempts = 0u8;
            let mut transient_attempts = 0u8;
            let res = loop {
                match self.call_bot_api("sendMessage", body.clone(), 20_000).await {
                    Ok(val) => break val,
                    Err(TelegramError::RateLimited { retry_after_secs })
                        if rate_limit_attempts < 2 =>
                    {
                        rate_limit_attempts += 1;
                        let capped = retry_after_secs.min(30);
                        tokio::time::sleep(Duration::from_secs(capped)).await;
                    }
                    Err(TelegramError::Other(msg)) if is_http_400_bot_api_error(&msg) => {
                        let mentions_parse = msg.to_ascii_lowercase().contains("parse");
                        if mentions_parse && body.get("parse_mode").is_some() {
                            if let Some(map) = body.as_object_mut() {
                                map.remove("parse_mode");
                            }
                            continue;
                        }
                        if body.get("reply_to_message_id").is_some() {
                            if let Some(map) = body.as_object_mut() {
                                map.remove("reply_to_message_id");
                                map.remove("allow_sending_without_reply");
                            }
                            continue;
                        }
                        if body.get("parse_mode").is_some() {
                            if let Some(map) = body.as_object_mut() {
                                map.remove("parse_mode");
                            }
                            continue;
                        }
                        return Err(TelegramError::Other(msg));
                    }
                    Err(TelegramError::Other(msg))
                        if !is_non_retryable_bot_api_error(&msg) && transient_attempts < 2 =>
                    {
                        transient_attempts += 1;
                        let delay_ms = if transient_attempts == 1 { 400 } else { 1_200 };
                        tokio::time::sleep(Duration::from_millis(delay_ms)).await;
                    }
                    Err(err) => return Err(err),
                }
            };
            let msg_id = res.get("message_id").and_then(Value::as_i64).unwrap_or(0);
            message_ids.push(msg_id);
        }

        Ok(SentMessageReceipt {
            chat_id: req.chat_id,
            message_ids,
        })
    }

    async fn edit_message(&self, req: EditMessageRequest) -> Result<()> {
        let chunks = split_markdown_utf16(&req.text, TELEGRAM_SAFE_CHUNK_UTF16);
        let first = chunks.into_iter().next().unwrap_or_default();
        let mut body = json!({
            "chat_id": req.chat_id,
            "message_id": req.message_id,
            "text": first,
        });
        if req.parse_mode_markdown {
            body["parse_mode"] = json!("Markdown");
        }
        let _ = self.call_bot_api("editMessageText", body, 15_000).await?;
        Ok(())
    }

    async fn send_chat_action(&self, chat_id: i64, action: ChatAction) -> Result<()> {
        let action_str = match action {
            ChatAction::Typing => "typing",
            ChatAction::UploadDocument => "upload_document",
            ChatAction::RecordVoice => "record_voice",
        };
        let _ = self
            .call_bot_api(
                "sendChatAction",
                json!({ "chat_id": chat_id, "action": action_str }),
                10_000,
            )
            .await?;
        Ok(())
    }

    async fn send_confirmation_card(&self, card: RemoteConfirmationCard) -> Result<String> {

        let now = Utc::now();
        self.confirmations
            .register(
                card.callback_token_hex.clone(),
                card.title.clone(),
                true,
                now,
            )
            .await?;

        let text = format_confirmation_card_text(&card.title, &card.body);
        let reply_markup = build_confirmation_keyboard(&card);

        let res = self
            .call_bot_api(
                "sendMessage",
                json!({
                    "chat_id": card.chat_id,
                    "text": text,
                    "parse_mode": "Markdown",
                    "reply_markup": reply_markup
                }),
                15_000,
            )
            .await?;
        let message_id = res.get("message_id").and_then(Value::as_i64).unwrap_or(0);
        let msg_ref = format!("{}:{message_id}", card.chat_id);
        self.confirmations
            .attach_msg_ref(&card.callback_token_hex, msg_ref.clone())
            .await;
        Ok(msg_ref)
    }

    async fn update_confirmation_card(&self, msg_ref: &str, outcome: &str) -> Result<()> {
        let (chat_id, message_id) = parse_msg_ref(msg_ref).ok_or_else(|| {
            TelegramError::Other(format!("invalid confirmation msg_ref '{msg_ref}'"))
        })?;
        let _ = self
            .call_bot_api(
                "editMessageText",
                json!({
                    "chat_id": chat_id,
                    "message_id": message_id,
                    "text": format!("Confirmation outcome: {outcome}"),
                    "reply_markup": { "inline_keyboard": [] }
                }),
                15_000,
            )
            .await?;
        Ok(())
    }

    async fn execute_action(&self, action: &str, args: Value) -> Result<Value> {
        if is_unsupported_in_v1_action(action) {
            return Err(TelegramError::UnsupportedInV1(format!(
                "action '{action}' requires userbot/client-hook/design-lane and is excluded in v1"
            )));
        }

        match action {
            "send_message" => {
                let chat_id = args
                    .get("chat_id")
                    .and_then(Value::as_i64)
                    .ok_or_else(|| TelegramError::Other("missing chat_id".into()))?;
                let text = args
                    .get("text")
                    .and_then(Value::as_str)
                    .ok_or_else(|| TelegramError::Other("missing text".into()))?
                    .to_string();
                let reply_to_message_id = args.get("reply_to_message_id").and_then(Value::as_i64);
                let parse_mode_markdown = args
                    .get("parse_mode_markdown")
                    .and_then(Value::as_bool)
                    .unwrap_or(false);
                let receipt = self
                    .send_message(OutboundMessage {
                        chat_id,
                        text,
                        reply_to_message_id,
                        parse_mode_markdown,
                    })
                    .await?;
                Ok(serde_json::to_value(receipt)
                    .map_err(|e| TelegramError::Other(e.to_string()))?)
            }
            "edit_message" => {
                let chat_id = args
                    .get("chat_id")
                    .and_then(Value::as_i64)
                    .ok_or_else(|| TelegramError::Other("missing chat_id".into()))?;
                let message_id = args
                    .get("message_id")
                    .and_then(Value::as_i64)
                    .ok_or_else(|| TelegramError::Other("missing message_id".into()))?;
                let text = args
                    .get("text")
                    .and_then(Value::as_str)
                    .ok_or_else(|| TelegramError::Other("missing text".into()))?
                    .to_string();
                let parse_mode_markdown = args
                    .get("parse_mode_markdown")
                    .and_then(Value::as_bool)
                    .unwrap_or(false);
                self.edit_message(EditMessageRequest {
                    chat_id,
                    message_id,
                    text,
                    parse_mode_markdown,
                })
                .await?;
                Ok(json!({ "ok": true }))
            }
            "send_chat_action" => {
                let chat_id = args
                    .get("chat_id")
                    .and_then(Value::as_i64)
                    .ok_or_else(|| TelegramError::Other("missing chat_id".into()))?;
                let act = match args
                    .get("action")
                    .and_then(Value::as_str)
                    .unwrap_or("typing")
                {
                    "upload_document" => ChatAction::UploadDocument,
                    "record_voice" => ChatAction::RecordVoice,
                    _ => ChatAction::Typing,
                };
                self.send_chat_action(chat_id, act).await?;
                Ok(json!({ "ok": true }))
            }
            "send_file" | "send_voice" => {
                let chat_id = args
                    .get("chat_id")
                    .and_then(Value::as_i64)
                    .ok_or_else(|| TelegramError::Other("missing chat_id".into()))?;
                let filename = args.get("filename").and_then(Value::as_str).unwrap_or(
                    if action == "send_voice" {
                        "voice.ogg"
                    } else {
                        "attachment.bin"
                    },
                );
                let byte_len = args
                    .get("byte_len")
                    .and_then(Value::as_u64)
                    .map(|n| n as usize)
                    .or_else(|| {
                        args.get("data_base64")
                            .and_then(Value::as_str)
                            .map(|s| (s.len() * 3) / 4)
                    })
                    .unwrap_or(0);
                if byte_len > BOT_API_MAX_FILE_BYTES {
                    return Err(TelegramError::Other(format!(
                        "file '{filename}' ({byte_len} bytes) exceeds 20 MB Bot API limit"
                    )));
                }
                let caption = args.get("caption").and_then(Value::as_str).unwrap_or("");
                if caption.encode_utf16().count() > MAX_CAPTION_UTF16_UNITS {
                    return Err(TelegramError::Other(
                        "caption exceeds 1,024 UTF-16 code units".into(),
                    ));
                }
                let method = if action == "send_voice" {
                    "sendVoice"
                } else {
                    "sendDocument"
                };
                let field = if action == "send_voice" {
                    "voice"
                } else {
                    "document"
                };
                let file_ref = args
                    .get("file_id")
                    .and_then(Value::as_str)
                    .unwrap_or("attach://upload");
                let res = self
                    .call_bot_api(
                        method,
                        json!({
                            "chat_id": chat_id,
                            field: file_ref,
                            "caption": caption,
                        }),
                        30_000,
                    )
                    .await?;
                Ok(res)
            }
            "review_card" => {
                let chat_id = args
                    .get("chat_id")
                    .and_then(Value::as_i64)
                    .ok_or_else(|| TelegramError::Other("missing chat_id".into()))?;
                let title = args
                    .get("title")
                    .and_then(Value::as_str)
                    .unwrap_or("Review");
                let body = args.get("body").and_then(Value::as_str).unwrap_or("");
                let buttons: Vec<String> = args
                    .get("buttons")
                    .and_then(Value::as_array)
                    .map(|arr| {
                        arr.iter()
                            .take(MAX_REVIEW_BUTTONS)
                            .filter_map(Value::as_str)
                            .map(|s| s.trim_start_matches('/').to_string())
                            .collect()
                    })
                    .unwrap_or_default();
                let row: Vec<Value> = buttons
                    .iter()
                    .enumerate()
                    .map(|(i, label)| {
                        json!({
                            "text": label,
                            "callback_data": format!("review:{i}")
                        })
                    })
                    .collect();
                let res = self
                    .call_bot_api(
                        "sendMessage",
                        json!({
                            "chat_id": chat_id,
                            "text": format!("*{title}*\n\n{body}"),
                            "parse_mode": "Markdown",
                            "reply_markup": { "inline_keyboard": [row] }
                        }),
                        15_000,
                    )
                    .await?;
                Ok(res)
            }
            "table_card" => {
                let chat_id = args
                    .get("chat_id")
                    .and_then(Value::as_i64)
                    .ok_or_else(|| TelegramError::Other("missing chat_id".into()))?;
                let headers: Vec<String> = args
                    .get("headers")
                    .and_then(Value::as_array)
                    .ok_or_else(|| TelegramError::Other("missing headers".into()))?
                    .iter()
                    .filter_map(Value::as_str)
                    .map(ToString::to_string)
                    .collect();
                if headers.is_empty() || headers.len() > MAX_TABLE_COLS {
                    return Err(TelegramError::Other(format!(
                        "table_card supports 1..={MAX_TABLE_COLS} columns"
                    )));
                }
                let rows_raw = args
                    .get("rows")
                    .and_then(Value::as_array)
                    .ok_or_else(|| TelegramError::Other("missing rows".into()))?;
                if rows_raw.len() > MAX_TABLE_ROWS {
                    return Err(TelegramError::Other(format!(
                        "table_card exceeds {MAX_TABLE_ROWS} rows"
                    )));
                }
                let rows: Vec<Vec<String>> = rows_raw
                    .iter()
                    .map(|r| {
                        r.as_array()
                            .map(|cells| {
                                cells
                                    .iter()
                                    .take(MAX_TABLE_COLS)
                                    .map(|c| {
                                        c.as_str()
                                            .map(ToString::to_string)
                                            .unwrap_or_else(|| c.to_string())
                                    })
                                    .collect()
                            })
                            .unwrap_or_default()
                    })
                    .collect();
                let formatted = format_table_preformatted(&headers, &rows);
                let receipt = self
                    .send_message(OutboundMessage {
                        chat_id,
                        text: formatted,
                        reply_to_message_id: None,
                        parse_mode_markdown: true,
                    })
                    .await?;
                Ok(serde_json::to_value(receipt)
                    .map_err(|e| TelegramError::Other(e.to_string()))?)
            }
            "widget_preview" => {
                let chat_id = args
                    .get("chat_id")
                    .and_then(Value::as_i64)
                    .ok_or_else(|| TelegramError::Other("missing chat_id".into()))?;
                let title = args
                    .get("title")
                    .and_then(Value::as_str)
                    .unwrap_or("Widget Preview");
                let summary = args
                    .get("summary")
                    .and_then(Value::as_str)
                    .unwrap_or("Interactive widget preview rendered on host.");
                let receipt = self
                    .send_message(OutboundMessage {
                        chat_id,
                        text: format!("[Widget: {title}]\n{summary}"),
                        reply_to_message_id: None,
                        parse_mode_markdown: false,
                    })
                    .await?;
                Ok(serde_json::to_value(receipt)
                    .map_err(|e| TelegramError::Other(e.to_string()))?)
            }
            "get_me" => {
                let id = self.get_me().await?;
                Ok(serde_json::to_value(id).map_err(|e| TelegramError::Other(e.to_string()))?)
            }
            "get_webhook_info" => {
                let info = self.get_webhook_info().await?;
                Ok(serde_json::to_value(info).map_err(|e| TelegramError::Other(e.to_string()))?)
            }
            "reclaim_webhook" => {
                let outcome = self.reclaim_serverless_webhook().await?;
                Ok(serde_json::to_value(outcome)
                    .map_err(|e| TelegramError::Other(e.to_string()))?)
            }
            "set_menu_button" => {
                let owner_chat_id = self
                    .state
                    .read()
                    .await
                    .paired_owner_chat_id
                    .ok_or(TelegramError::NotPaired)?;
                let url = args
                    .get("url")
                    .and_then(Value::as_str)
                    .ok_or_else(|| TelegramError::Other("missing url".into()))?;
                let label = args.get("label").and_then(Value::as_str);
                let app_id = args.get("app_id").and_then(Value::as_str);
                let (valid_url, valid_label) = validate_menu_button_params(url, label, app_id)?;
                let payload =
                    build_owner_menu_button_payload(owner_chat_id, &valid_label, &valid_url);
                let res = self
                    .call_bot_api("setChatMenuButton", payload, 10_000)
                    .await?;
                Ok(res)
            }
            other => Err(TelegramError::UnsupportedInV1(format!(
                "action '{other}' is not supported by BotFatherTransport v1"
            ))),
        }
    }

    async fn run_self_test(&self, opts: SelfTestOptions) -> Result<SelfTestReport> {
        run_botfather_self_test(self, opts).await
    }
}

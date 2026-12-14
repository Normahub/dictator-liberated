use std::collections::{BTreeMap, HashMap};
use std::time::Duration;

use chrono::{DateTime, Duration as ChronoDuration, Utc};
use dictator_liberated_telegram::{
    TelegramError, TelegramTransport, TelegramTransportKind, SERVICE_NOTIFICATIONS_CHAT_ID,
};
use serde::{Deserialize, Serialize};
use tokio::sync::Mutex;

use crate::config::TelegramPolicy;
use crate::error::{CoreError, CoreResult};

pub const FAST_PATH_MAX_MSG_CHARS: usize = 200;
pub const INSTANT_UNREAD_MAX_CHARS: usize = 60;
pub const ROUTER_DEADLINE_SECS: u64 = 6;
pub const ON_DEVICE_ROUTER_DEADLINE_SECS: u64 = 3;
pub const CHAT_CACHE_TTL_SECS: i64 = 1_800; // 30m
pub const SLOW_LOOKUP_THRESHOLD_MS: u64 = 1_500;
pub const SLOW_LOOKUP_PAUSE_SECS: i64 = 24 * 3600;
pub const MAX_CACHED_CHATS: usize = 100;
pub const MAX_CACHED_CONTACTS: usize = 500;
pub const MAX_TITLE_INDEX_ENTRIES: usize = 4_096;
pub const MAX_PHRASEBOOK_ENTRIES: usize = 2_000;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FastPathEligibilityInput {
    pub text: String,
    pub forwarded: bool,
    pub has_attachments: bool,
    pub has_goal_command: bool,
    pub plan_mode: bool,
    pub custom_agent: bool,
    pub eval_chat: bool,
    pub active_goal: bool,
    pub temporary_chat: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum FastPathIntent {
    UnreadOverview,
    UnreadCount,
    RecentChats,
    LastMessages {
        chat_title: Option<String>,
        count: u32,
    },
    SearchMessages {
        chat_title: Option<String>,
        query: String,
    },
    DelegateToFullAgent,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PhrasebookEntry {
    pub template: String,
    pub intent_kind: String,
    pub uses: u32,
    pub last_used: DateTime<Utc>,
    pub generated_pack: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CachedChatDirectory {
    pub chats: Vec<String>,
    pub contacts: Vec<String>,
    pub fetched_at: DateTime<Utc>,
    pub refusal_paused: bool,
    pub slow_paused_until: Option<DateTime<Utc>>,
}

impl Default for CachedChatDirectory {
    fn default() -> Self {
        Self {
            chats: Vec::new(),
            contacts: Vec::new(),
            fetched_at: DateTime::<Utc>::MIN_UTC,
            refusal_paused: false,
            slow_paused_until: None,
        }
    }
}

/// Evaluates whether a message is eligible for fast-path routing (Section 10.2.1).
#[must_use]
pub fn is_fast_path_eligible(input: &FastPathEligibilityInput) -> bool {
    let trimmed = input.text.trim();
    !trimmed.is_empty()
        && !trimmed.contains('\n')
        && trimmed.chars().count() <= FAST_PATH_MAX_MSG_CHARS
        && !trimmed.starts_with('/')
        && !input.forwarded
        && !input.has_attachments
        && !input.has_goal_command
        && !input.plan_mode
        && !input.custom_agent
        && !input.eval_chat
        && !input.active_goal
}

/// Instant unread detector & regex-free structural fast-path classifier (Section 10.2.2).
#[must_use]
pub fn classify_instant_or_pattern(
    text: &str,
    other_inbox_integrations_installed: bool,
    matched_chat_names: &[String],
) -> Option<FastPathIntent> {
    let trimmed = text.trim().trim_end_matches(['?', '!', '.']);
    let lower = trimmed.to_ascii_lowercase();
    let tokens: Vec<&str> = lower.split_whitespace().collect();
    if tokens.is_empty() {
        return None;
    }

    // Reject action verbs / interrogatives / conjunctions in short queries
    let forbidden = [
        "summarize",
        "translate",
        "reply",
        "forward",
        "delete",
        "why",
        "how",
        "when",
        "and",
        "or",
        "but",
        "email",
        "inbox",
        "gmail",
        "unreadable",
    ];
    if tokens.iter().any(|t| forbidden.contains(t)) {
        return None;
    }

    let mentions_telegram = tokens.iter().any(|t| *t == "telegram" || *t == "tg");

    // 1. Instant unread detector (<= 60 chars)
    if trimmed.chars().count() <= INSTANT_UNREAD_MAX_CHARS && tokens.len() <= 6 {
        let has_unread = tokens.iter().any(|t| t.starts_with("unread"));
        if has_unread {
            if matched_chat_names.is_empty()
                && !mentions_telegram
                && other_inbox_integrations_installed
            {
                // Ambiguous inbox guard: let main agent disambiguate
                return Some(FastPathIntent::DelegateToFullAgent);
            }
            if tokens
                .iter()
                .any(|t| *t == "count" || *t == "many" || *t == "number")
            {
                return Some(FastPathIntent::UnreadCount);
            }
            return Some(FastPathIntent::UnreadOverview);
        }
    }

    // 2. Recent chat list
    if matches!(
        lower.as_str(),
        "recent chats" | "list chats" | "show chats" | "my chats"
    ) {
        if matched_chat_names.is_empty() && !mentions_telegram && other_inbox_integrations_installed
        {
            return Some(FastPathIntent::DelegateToFullAgent);
        }
        return Some(FastPathIntent::RecentChats);
    }

    // 3. "last N messages" pattern
    if let Some(idx) = tokens.iter().position(|t| *t == "last") {
        if let Some(num_tok) = tokens.get(idx + 1) {
            if let Ok(n) = num_tok.parse::<u32>() {
                if (1..=200).contains(&n)
                    && tokens
                        .iter()
                        .any(|t| t.starts_with("msg") || t.starts_with("message"))
                {
                    return Some(FastPathIntent::LastMessages {
                        chat_title: matched_chat_names.first().cloned(),
                        count: n,
                    });
                }
            }
        }
    }

    // 4. Short search ("search <query>" <= 5 words)
    if let Some(rest) = lower.strip_prefix("search ") {
        let q_words: Vec<&str> = rest.split_whitespace().collect();
        if !q_words.is_empty() && q_words.len() <= 5 {
            return Some(FastPathIntent::SearchMessages {
                chat_title: matched_chat_names.first().cloned(),
                query: rest.trim().to_string(),
            });
        }
    }

    None
}

/// Route Gate racing speculative fast-path router against main agent startup (`6s` router deadline).
pub struct RouteGate {
    buffered_lines: Mutex<Vec<String>>,
    cancelled_agent: Mutex<bool>,
}

impl Default for RouteGate {
    fn default() -> Self {
        Self::new()
    }
}

impl RouteGate {
    #[must_use]
    pub fn new() -> Self {
        Self {
            buffered_lines: Mutex::new(Vec::new()),
            cancelled_agent: Mutex::new(false),
        }
    }

    pub async fn push_agent_line(&self, line: String) {
        self.buffered_lines.lock().await.push(line);
    }

    /// Races `router_fut` (bounded by `deadline`, default `6s`) against `agent_fut`.
    /// If router yields a direct answer first, cancels agent and returns `Ok(direct_reply)`.
    pub async fn race_router_vs_agent<R, A>(
        &self,
        router_fut: R,
        agent_fut: A,
        deadline: Duration,
    ) -> CoreResult<RouteRaceOutcome>
    where
        R: std::future::Future<Output = CoreResult<Option<String>>>,
        A: std::future::Future<Output = CoreResult<String>>,
    {
        tokio::pin!(router_fut);
        tokio::pin!(agent_fut);

        tokio::select! {
            r_res = tokio::time::timeout(deadline, &mut router_fut) => {
                if let Ok(Ok(Some(direct))) = r_res {
                    *self.cancelled_agent.lock().await = true;
                    return Ok(RouteRaceOutcome::FastPathWon(direct));
                }
                // Router declined, failed, or timed out -> flush buffered lines and await agent
                let flushed = std::mem::take(&mut *self.buffered_lines.lock().await);
                let agent_reply = agent_fut.await?;
                Ok(RouteRaceOutcome::AgentWon { flushed_prefix: flushed, reply: agent_reply })
            }
            a_res = &mut agent_fut => {
                let reply = a_res?;
                let flushed = std::mem::take(&mut *self.buffered_lines.lock().await);
                Ok(RouteRaceOutcome::AgentWon { flushed_prefix: flushed, reply })
            }
        }
    }

    pub async fn agent_was_cancelled(&self) -> bool {
        *self.cancelled_agent.lock().await
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RouteRaceOutcome {
    FastPathWon(String),
    AgentWon {
        flushed_prefix: Vec<String>,
        reply: String,
    },
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct CachedDialogMeta {
    chat_id: Option<i64>,
    title: String,
    username: Option<String>,
    is_secret_chat: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct CachedContactMeta {
    user_id: Option<i64>,
    display_name: String,
    username: Option<String>,
}

/// Fast-Path Router with temporary-chat isolation, 30m directory cache, phrasebook (<= 2,000),
/// and clean degradation under `TelegramTransportKind::BotFatherV1`.
pub struct FastPathRouter {
    directory: Mutex<CachedChatDirectory>,
    dialog_meta: Mutex<Vec<CachedDialogMeta>>,
    contact_meta: Mutex<Vec<CachedContactMeta>>,
    last_blocked_chats: Mutex<Vec<String>>,
    phrasebook: Mutex<BTreeMap<String, PhrasebookEntry>>,
    blacklisted_templates: Mutex<HashMap<String, DateTime<Utc>>>,
}

impl Default for FastPathRouter {
    fn default() -> Self {
        Self::new()
    }
}

impl FastPathRouter {
    #[must_use]
    pub fn new() -> Self {
        Self {
            directory: Mutex::new(CachedChatDirectory::default()),
            dialog_meta: Mutex::new(Vec::new()),
            contact_meta: Mutex::new(Vec::new()),
            last_blocked_chats: Mutex::new(Vec::new()),
            phrasebook: Mutex::new(BTreeMap::new()),
            blacklisted_templates: Mutex::new(HashMap::new()),
        }
    }

    /// Normalizes a user phrase into a template (`<chat>` + `<num>`) requiring `>= 1` literal word and `<= 10` tokens.
    #[must_use]
    pub fn extract_template(text: &str, matched_chat: Option<&str>) -> Option<String> {
        let mut working = text.trim().to_ascii_lowercase();
        if let Some(chat) = matched_chat {
            let cl = chat.to_ascii_lowercase();
            if working.contains(&cl) {
                working = working.replace(&cl, "<chat>");
            }
        }
        let mut tokens = Vec::new();
        let mut literal_words = 0_usize;
        for tok in working.split_whitespace() {
            if tok != "<chat>" && tok.len() <= 6 && tok.bytes().all(|b| b.is_ascii_digit()) {
                tokens.push("<num>".to_string());
            } else {
                if tok != "<chat>" && tok.chars().any(char::is_alphabetic) {
                    literal_words += 1;
                }
                tokens.push(tok.to_string());
            }
        }
        if literal_words == 0 || tokens.len() > 10 {
            return None;
        }
        Some(tokens.join(" "))
    }

    /// Learns a template in the phrasebook unless `temporary_chat` is true or template is blacklisted.
    pub async fn learn_phrase(
        &self,
        template: &str,
        intent_kind: &str,
        temporary_chat: bool,
        now: DateTime<Utc>,
    ) -> bool {
        if temporary_chat {
            return false;
        }
        if self
            .blacklisted_templates
            .lock()
            .await
            .contains_key(template)
        {
            return false;
        }
        let mut pb = self.phrasebook.lock().await;
        if let Some(existing) = pb.get_mut(template) {
            if existing.intent_kind != intent_kind {
                // Conflict -> evict and permanently blacklist
                pb.remove(template);
                self.blacklisted_templates
                    .lock()
                    .await
                    .insert(template.to_string(), now);
                return false;
            }
            existing.uses = existing.uses.saturating_add(1);
            existing.last_used = now;
            return true;
        }

        if pb.len() >= MAX_PHRASEBOOK_ENTRIES {
            // Evict learned entry with lowest (uses, last_used), preserving generated packs
            if let Some(evict_key) = pb
                .iter()
                .filter(|(_, v)| !v.generated_pack)
                .min_by_key(|(_, v)| (v.uses, v.last_used))
                .map(|(k, _)| k.clone())
            {
                pb.remove(&evict_key);
            }
        }
        pb.insert(
            template.to_string(),
            PhrasebookEntry {
                template: template.to_string(),
                intent_kind: intent_kind.to_string(),
                uses: 1,
                last_used: now,
                generated_pack: false,
            },
        );
        true
    }

    pub async fn lookup_phrase(
        &self,
        template: &str,
        temporary_chat: bool,
        now: DateTime<Utc>,
    ) -> Option<String> {
        let mut pb = self.phrasebook.lock().await;
        let entry = pb.get_mut(template)?;
        if !temporary_chat {
            entry.uses = entry.uses.saturating_add(1);
            entry.last_used = now;
        }
        Some(entry.intent_kind.clone())
    }

    pub async fn phrasebook_len(&self) -> usize {
        self.phrasebook.lock().await.len()
    }

    pub async fn is_blacklisted(&self, template: &str) -> bool {
        self.blacklisted_templates
            .lock()
            .await
            .contains_key(template)
    }

    /// Queries transport directory cleanly; under `BotFatherV1`, client history reads return
    /// `UnsupportedInV1` gracefully without crashing, whereas `GrammersV1` and
    /// `HybridBotFatherAndGrammers` unlock live dialog/contact lookup and instant unread routing.
    pub async fn refresh_directory_if_needed(
        &self,
        transport: &dyn TelegramTransport,
        now: DateTime<Utc>,
    ) -> CoreResult<CachedChatDirectory> {
        let blocked = self.last_blocked_chats.lock().await.clone();
        self.refresh_directory_with_blocked(transport, &blocked, now)
            .await
    }

    /// Policy-aware directory refresh filtering `blocked_chats`, `777000`, and Secret Chats
    /// on BOTH cache store and cache lookup/read (even within the 30-minute TTL window).
    pub async fn refresh_directory_for_policy(
        &self,
        transport: &dyn TelegramTransport,
        policy: &TelegramPolicy,
        now: DateTime<Utc>,
    ) -> CoreResult<CachedChatDirectory> {
        self.refresh_directory_with_blocked(transport, &policy.blocked_chats, now)
            .await
    }

    /// Searches cached chat/contact titles while filtering `blocked_chats`, `777000`, and Secret Chats.
    pub async fn search_directory(&self, query: &str, blocked_chats: &[String]) -> Vec<String> {
        let q = query.trim().to_ascii_lowercase();
        let filtered = self.filtered_directory_snapshot(blocked_chats).await;
        filtered
            .chats
            .into_iter()
            .chain(filtered.contacts)
            .filter(|name| q.is_empty() || name.to_ascii_lowercase().contains(&q))
            .collect()
    }

    async fn filtered_directory_snapshot(&self, blocked_chats: &[String]) -> CachedChatDirectory {
        let mut dir = self.directory.lock().await.clone();
        let dialogs = self.dialog_meta.lock().await;
        let contacts = self.contact_meta.lock().await;
        if !dialogs.is_empty() {
            dir.chats = dialogs
                .iter()
                .filter(|d| {
                    !is_entry_blocked(
                        d.chat_id,
                        &d.title,
                        d.username.as_deref(),
                        d.is_secret_chat,
                        blocked_chats,
                    )
                })
                .map(|d| d.title.clone())
                .take(MAX_CACHED_CHATS)
                .collect();
        } else {
            dir.chats
                .retain(|title| !is_entry_blocked(None, title, None, false, blocked_chats));
        }
        if !contacts.is_empty() {
            dir.contacts = contacts
                .iter()
                .filter(|c| {
                    !is_entry_blocked(
                        c.user_id,
                        &c.display_name,
                        c.username.as_deref(),
                        false,
                        blocked_chats,
                    )
                })
                .map(|c| c.display_name.clone())
                .take(MAX_CACHED_CONTACTS)
                .collect();
        } else {
            dir.contacts
                .retain(|name| !is_entry_blocked(None, name, None, false, blocked_chats));
        }
        dir
    }

    async fn refresh_directory_with_blocked(
        &self,
        transport: &dyn TelegramTransport,
        blocked_chats: &[String],
        now: DateTime<Utc>,
    ) -> CoreResult<CachedChatDirectory> {
        *self.last_blocked_chats.lock().await = blocked_chats.to_vec();
        let dir = self.directory.lock().await.clone();
        if dir.refusal_paused || dir.slow_paused_until.is_some_and(|u| now < u) {
            return Ok(self.filtered_directory_snapshot(blocked_chats).await);
        }
        if (now - dir.fetched_at).num_seconds() < CHAT_CACHE_TTL_SECS {
            return Ok(self.filtered_directory_snapshot(blocked_chats).await);
        }

        match transport.transport_kind() {
            TelegramTransportKind::BotFatherV1 => {
                // BotFather v1 has no companion userbot chat-history endpoint; degrade gracefully
                match transport
                    .execute_action("chats.list", serde_json::json!({"limit": MAX_CACHED_CHATS}))
                    .await
                {
                    Err(TelegramError::UnsupportedInV1(_)) => {
                        {
                            let mut guard = self.directory.lock().await;
                            guard.fetched_at = now;
                        }
                        return Ok(self.filtered_directory_snapshot(blocked_chats).await);
                    }
                    Err(e) => return Err(CoreError::Telegram(e)),
                    Ok(val) => {
                        let metas: Vec<CachedDialogMeta> = val
                            .get("chats")
                            .and_then(|c| c.as_array())
                            .map(|arr| {
                                arr.iter()
                                    .filter_map(|v| v.as_str())
                                    .map(|title| CachedDialogMeta {
                                        chat_id: None,
                                        title: title.to_string(),
                                        username: None,
                                        is_secret_chat: false,
                                    })
                                    .filter(|d| {
                                        !is_entry_blocked(
                                            d.chat_id,
                                            &d.title,
                                            d.username.as_deref(),
                                            d.is_secret_chat,
                                            blocked_chats,
                                        )
                                    })
                                    .take(MAX_CACHED_CHATS)
                                    .collect()
                            })
                            .unwrap_or_default();
                        let chats: Vec<String> = metas.iter().map(|m| m.title.clone()).collect();
                        *self.dialog_meta.lock().await = metas;
                        let mut guard = self.directory.lock().await;
                        guard.chats = chats;
                        guard.fetched_at = now;
                        return Ok(guard.clone());
                    }
                }
            }
            TelegramTransportKind::GrammersV1
            | TelegramTransportKind::HybridBotFatherAndGrammers => {
                // Fast-Path unlocked via personal MTProto directory lookup
                let val = transport
                    .execute_action("fast_path_directory", serde_json::json!({}))
                    .await?;
                let dialog_metas: Vec<CachedDialogMeta> = val
                    .get("dialogs")
                    .and_then(|d| d.as_array())
                    .map(|arr| {
                        arr.iter()
                            .filter_map(|entry| {
                                let title = entry.get("title").and_then(|t| t.as_str())?;
                                let chat_id = entry.get("chat_id").and_then(|v| v.as_i64());
                                let username = entry
                                    .get("username")
                                    .and_then(|v| v.as_str())
                                    .map(ToString::to_string);
                                let is_secret_chat = entry
                                    .get("is_secret_chat")
                                    .and_then(|v| v.as_bool())
                                    .unwrap_or(false);
                                Some(CachedDialogMeta {
                                    chat_id,
                                    title: title.to_string(),
                                    username,
                                    is_secret_chat,
                                })
                            })
                            .filter(|d| {
                                !is_entry_blocked(
                                    d.chat_id,
                                    &d.title,
                                    d.username.as_deref(),
                                    d.is_secret_chat,
                                    blocked_chats,
                                )
                            })
                            .take(MAX_CACHED_CHATS)
                            .collect()
                    })
                    .unwrap_or_default();
                let chats: Vec<String> = dialog_metas.iter().map(|m| m.title.clone()).collect();

                let contact_metas: Vec<CachedContactMeta> = val
                    .get("contacts")
                    .and_then(|c| c.as_array())
                    .map(|arr| {
                        arr.iter()
                            .filter_map(|entry| {
                                let first = entry
                                    .get("first_name")
                                    .and_then(|v| v.as_str())
                                    .unwrap_or("")
                                    .trim();
                                let last = entry
                                    .get("last_name")
                                    .and_then(|v| v.as_str())
                                    .unwrap_or("")
                                    .trim();
                                let username = entry
                                    .get("username")
                                    .and_then(|v| v.as_str())
                                    .map(ToString::to_string);
                                let full = format!("{first} {last}").trim().to_string();
                                let display_name = if full.is_empty() {
                                    username.clone()?
                                } else {
                                    full
                                };
                                let user_id = entry.get("user_id").and_then(|v| v.as_i64());
                                Some(CachedContactMeta {
                                    user_id,
                                    display_name,
                                    username,
                                })
                            })
                            .filter(|c| {
                                !is_entry_blocked(
                                    c.user_id,
                                    &c.display_name,
                                    c.username.as_deref(),
                                    false,
                                    blocked_chats,
                                )
                            })
                            .take(MAX_CACHED_CONTACTS)
                            .collect()
                    })
                    .unwrap_or_default();
                let contacts: Vec<String> = contact_metas
                    .iter()
                    .map(|c| c.display_name.clone())
                    .collect();

                *self.dialog_meta.lock().await = dialog_metas;
                *self.contact_meta.lock().await = contact_metas;
                let mut guard = self.directory.lock().await;
                guard.chats = chats;
                guard.contacts = contacts;
                guard.fetched_at = now;
                return Ok(guard.clone());
            }
            TelegramTransportKind::FutureTdlibIpc => {}
        }
        Ok(self.filtered_directory_snapshot(blocked_chats).await)
    }

    /// Queries instant unread counts & chat titles when `GrammersV1` or `HybridBotFatherAndGrammers` is active.
    pub async fn fetch_unread_overview(
        &self,
        transport: &dyn TelegramTransport,
    ) -> CoreResult<serde_json::Value> {
        let blocked = self.last_blocked_chats.lock().await.clone();
        self.fetch_unread_overview_with_blocked(transport, &blocked)
            .await
    }

    pub async fn fetch_unread_overview_for_policy(
        &self,
        transport: &dyn TelegramTransport,
        policy: &TelegramPolicy,
    ) -> CoreResult<serde_json::Value> {
        *self.last_blocked_chats.lock().await = policy.blocked_chats.clone();
        self.fetch_unread_overview_with_blocked(transport, &policy.blocked_chats)
            .await
    }

    async fn fetch_unread_overview_with_blocked(
        &self,
        transport: &dyn TelegramTransport,
        blocked_chats: &[String],
    ) -> CoreResult<serde_json::Value> {
        let mut val = match transport.transport_kind() {
            TelegramTransportKind::GrammersV1
            | TelegramTransportKind::HybridBotFatherAndGrammers => {
                transport
                    .execute_action("fast_path_unread", serde_json::json!({}))
                    .await?
            }
            TelegramTransportKind::BotFatherV1 => {
                return Err(CoreError::Telegram(TelegramError::UnsupportedInV1(
                    "personal unread detection requires active Grammers MTProto transport".into(),
                )));
            }
            TelegramTransportKind::FutureTdlibIpc => {
                transport
                    .execute_action("get_unread", serde_json::json!({}))
                    .await?
            }
        };
        filter_unread_overview_value(&mut val, blocked_chats);
        Ok(val)
    }

    pub async fn record_lookup_refusal(&self) {
        self.directory.lock().await.refusal_paused = true;
    }

    pub async fn record_slow_lookup(&self, elapsed_ms: u64, now: DateTime<Utc>) {
        if elapsed_ms > SLOW_LOOKUP_THRESHOLD_MS {
            self.directory.lock().await.slow_paused_until =
                Some(now + ChronoDuration::seconds(SLOW_LOOKUP_PAUSE_SECS));
        }
    }
}

fn is_entry_blocked(
    chat_id: Option<i64>,
    title: &str,
    username: Option<&str>,
    is_secret_chat: bool,
    blocked_chats: &[String],
) -> bool {
    if is_secret_chat || chat_id == Some(SERVICE_NOTIFICATIONS_CHAT_ID) {
        return true;
    }
    let norm_title = title.trim().to_ascii_lowercase();
    let norm_user = username.map(|u| u.trim().trim_start_matches('@').to_ascii_lowercase());
    let chat_id_str = chat_id.map(|id| id.to_string());
    if norm_title == "777000" {
        return true;
    }
    for entry in blocked_chats {
        let b = entry.trim().to_ascii_lowercase();
        let b_no_at = b.trim_start_matches('@');
        if b.is_empty() {
            continue;
        }
        if chat_id_str.as_deref() == Some(b.as_str()) {
            return true;
        }
        if norm_user.as_deref() == Some(b_no_at) {
            return true;
        }
        if norm_title == b || norm_title == b_no_at {
            return true;
        }
    }
    false
}

fn filter_unread_overview_value(val: &mut serde_json::Value, blocked_chats: &[String]) {
    let Some(obj) = val.as_object_mut() else {
        return;
    };
    let mut recomputed_total: Option<i64> = None;
    let mut recomputed_count: Option<usize> = None;
    for key in ["chats", "dialogs", "unread_chats"] {
        if let Some(arr) = obj.get_mut(key).and_then(|v| v.as_array_mut()) {
            arr.retain(|entry| {
                let chat_id = entry
                    .get("chat_id")
                    .or_else(|| entry.get("id"))
                    .and_then(|v| v.as_i64());
                let title = entry
                    .get("title")
                    .or_else(|| entry.get("name"))
                    .and_then(|v| v.as_str())
                    .unwrap_or("");
                let username = entry.get("username").and_then(|v| v.as_str());
                let is_secret = entry
                    .get("is_secret_chat")
                    .and_then(|v| v.as_bool())
                    .unwrap_or(false);
                !is_entry_blocked(chat_id, title, username, is_secret, blocked_chats)
            });
            recomputed_count = Some(arr.len());
            let sum: i64 = arr
                .iter()
                .filter_map(|e| e.get("unread_count").and_then(|v| v.as_i64()))
                .sum();
            recomputed_total = Some(sum);
        }
    }
    if let Some(total) = recomputed_total {
        if obj.contains_key("total_unread_messages") {
            obj.insert("total_unread_messages".into(), serde_json::json!(total));
        }
    }
    if let Some(cnt) = recomputed_count {
        if obj.contains_key("unread_chat_count") {
            obj.insert("unread_chat_count".into(), serde_json::json!(cnt));
        }
    }
}

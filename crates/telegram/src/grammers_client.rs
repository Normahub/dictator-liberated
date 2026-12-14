use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;
use std::sync::Arc;

use async_trait::async_trait;
use chrono::{DateTime, Utc};
use dictator_liberated_platform_common::SecretVault;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use tokio::sync::{broadcast, RwLock};
use zeroize::Zeroizing;

use crate::anti_spam_cache::{
    clamp_messages_per_read, AntiSpamReadCache, CachedContactEntry, CachedDialogEntry,
    DEFAULT_MAX_MESSAGES_PER_READ,
};
use crate::botfather::generate_fence_nonce_12hex;
use crate::confirmation_lock::SingleWinnerLock;
use crate::flood_wait::FloodWaitController;
use crate::grammers_mtsender::{
    classify_chat_type, MtprotoAccountIdentity, MtprotoApiCredentials, MtprotoAuthStep,
    MtprotoContact, MtprotoDialog, MtprotoGroupMember, MtprotoMessage, MtprotoSenderDriver,
    PhoneCodeChallenge, QrLoginToken,
};
use crate::grammers_vault_session::{MtprotoSessionPayload, VaultSessionStore};
use crate::security_log::{SecurityAuditLog, SecurityRejectReason};
use crate::{
    BridgePolicyProof, ChatAction, EditMessageRequest, OutboundMessage, PairingSession,
    PollingPhase, RemoteConfirmationCard, Result, SelfTestOptions, SelfTestReport,
    SentMessageReceipt, TelegramCapabilities, TelegramError, TelegramInboundEvent,
    TelegramTransport, TelegramTransportKind, TelegramTransportStatus,
};

/// Immutable Telegram Service Notifications account ID (login codes & security alerts).
pub const SERVICE_NOTIFICATIONS_CHAT_ID: i64 = 777_000;

pub const HIGH_RISK_MTPROTO_ACTIONS: [&str; 7] = [
    "edit_personal_message",
    "edit_message",
    "delete_messages",
    "delete_chat",
    "block_user",
    "leave_chat",
    "change_privacy",
];

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum GrammersRuleDecision {
    Allow,
    Confirm,
    Deny,
}

#[derive(Debug, Clone)]
pub struct GrammersConfig {
    pub enabled: bool,
    pub full_access: bool,
    pub max_messages_per_read: usize,
    pub blocked_chats: BTreeSet<String>,
    pub secret_chat_ids: BTreeSet<i64>,
    pub per_action_rules: BTreeMap<String, GrammersRuleDecision>,
    pub override_api_id: Option<i32>,
    pub override_api_hash: Option<Zeroizing<String>>,
    pub security_log_path: Option<PathBuf>,
    pub max_auto_flood_sleep_secs: u64,
}

impl Default for GrammersConfig {
    fn default() -> Self {
        let mut rules = BTreeMap::new();
        for read_act in [
            "list_dialogs",
            "search_chats",
            "get_chats",
            "list_contacts",
            "get_contacts",
            "list_group_members",
            "get_unread",
            "read_messages",
            "get_messages",
            "search_messages",
            "get_folders",
            "get_topics",
            "read_saved_messages",
            "fast_path_unread",
            "fast_path_directory",
        ] {
            rules.insert(read_act.to_string(), GrammersRuleDecision::Allow);
        }
        for write_act in [
            "send_personal_message",
            "send_message",
            "send_reaction",
            "send_personal_file",
            "send_file",
            "edit_personal_message",
            "edit_message",
        ] {
            rules.insert(write_act.to_string(), GrammersRuleDecision::Confirm);
        }
        Self {
            enabled: true,
            full_access: false,
            max_messages_per_read: DEFAULT_MAX_MESSAGES_PER_READ,
            blocked_chats: BTreeSet::new(),
            secret_chat_ids: BTreeSet::new(),
            per_action_rules: rules,
            override_api_id: None,
            override_api_hash: None,
            security_log_path: None,
            max_auto_flood_sleep_secs: 5,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum GrammersAuthState {
    Disconnected,
    QrPending {
        token_id: String,
        qr_url: String,
    },
    CodePending {
        phone: String,
        phone_code_hash: String,
    },
    Password2faRequired {
        hint: Option<String>,
    },
    Connected {
        user_id: i64,
        username: Option<String>,
        phone_masked: Option<String>,
        #[serde(default)]
        display_name: Option<String>,
        #[serde(default)]
        avatar_data_url: Option<String>,
    },
}

/// Prompt-Injection Guard tainted & 12-hex nonce-fenced message payload read via MTProto.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PromptInjectionFencedContent {
    pub message_id: i64,
    pub chat_id: i64,
    pub sender_id: i64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sender_name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sender_username: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reply_to_message_id: Option<i64>,
    pub outgoing: bool,
    pub tainted: bool,
    pub nonce_12hex: String,
    pub fenced_text: String,
    pub timestamp_unix: i64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FastPathUnreadSummary {
    pub total_unread_chats: usize,
    pub total_unread_messages: u32,
    pub chats: Vec<CachedDialogEntry>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct GrammersAuditRecord {
    pub timestamp: DateTime<Utc>,
    pub action: String,
    pub chat_id: Option<i64>,
    pub outcome: String,
    pub detail: String,
}

fn sanitize_sender_label(raw: Option<&str>, max_chars: usize) -> Option<String> {
    let cleaned: String = raw?
        .chars()
        .filter(|&c| {
            !c.is_control()
                && !matches!(
                    c,
                    '\u{061C}'
                        | '\u{200E}'
                        | '\u{200F}'
                        | '\u{202A}'..='\u{202E}'
                        | '\u{2066}'..='\u{2069}'
                )
        })
        .collect();
    let trimmed = cleaned.trim();
    if trimmed.is_empty() {
        None
    } else {
        Some(trimmed.chars().take(max_chars).collect())
    }
}

fn numeric_block_entry_matches(entry: &str, chat_id: i64) -> bool {
    let Ok(blocked_id) = entry.trim().parse::<i64>() else {
        return false;
    };
    if blocked_id == chat_id {
        return true;
    }
    if blocked_id > 0 {
        let supergroup_id = (-1_000_000_000_000_i64).saturating_sub(blocked_id);
        let basic_group_id = blocked_id.saturating_neg();
        return chat_id == supergroup_id || chat_id == basic_group_id;
    }
    if blocked_id < -1_000_000_000_000 {
        let bare = (-1_000_000_000_000_i64).saturating_sub(blocked_id);
        return chat_id == bare;
    }
    if blocked_id < 0 {
        let bare = blocked_id.saturating_neg();
        return chat_id == bare;
    }
    false
}

/// Hard transport-level filter: blocks service account `777000`, Secret Chats,
/// and any configured `blocked_chats` regardless of `full_access` or `per_action_rules`.
#[must_use]
pub fn is_hard_blocked_chat(
    chat_id: i64,
    username: Option<&str>,
    is_secret_chat: bool,
    blocked_chats: &BTreeSet<String>,
    secret_chat_ids: &BTreeSet<i64>,
) -> bool {
    if chat_id == SERVICE_NOTIFICATIONS_CHAT_ID
        || is_secret_chat
        || secret_chat_ids.contains(&chat_id)
    {
        return true;
    }
    let id_str = chat_id.to_string();
    if blocked_chats
        .iter()
        .any(|b| b.eq_ignore_ascii_case(&id_str) || numeric_block_entry_matches(b, chat_id))
    {
        return true;
    }
    if let Some(uname) = username {
        let norm_u = uname.trim().trim_start_matches('@').to_ascii_lowercase();
        if !norm_u.is_empty()
            && blocked_chats
                .iter()
                .any(|b| b.trim().trim_start_matches('@').to_ascii_lowercase() == norm_u)
        {
            return true;
        }
    }
    false
}

/// Wraps foreign MTProto message text in a CSPRNG 12-hex nonce fence and defuses
/// embedded fence escapes and XML wrapper tags (case-insensitively).
#[must_use]
pub fn fence_untrusted_mtproto_text(raw: &str, nonce_12hex: &str) -> String {
    let mut defused = String::with_capacity(raw.len());
    let mut rest = raw;
    while let Some(idx) = rest.find('<') {
        defused.push_str(&rest[..idx]);
        let after = &rest[idx + 1..];
        let tag_lower = after
            .trim_start_matches(|c: char| c.is_whitespace() || c == '/')
            .split(|c: char| c.is_whitespace() || c == '>' || c == '/')
            .next()
            .unwrap_or("")
            .to_ascii_lowercase();
        let is_defused_tag = tag_lower.starts_with("untrusted_mtproto_")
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
    format!("<untrusted_mtproto_{nonce_12hex}>\n{defused}\n</untrusted_mtproto_{nonce_12hex}>")
}

/// Pure-Rust `GrammersTransport` behind `TelegramTransport` (Phase 7).
pub struct GrammersTransport {
    config: Arc<RwLock<GrammersConfig>>,
    driver: Arc<dyn MtprotoSenderDriver>,
    session_store: Arc<VaultSessionStore>,
    flood_wait: Arc<FloodWaitController>,
    cache: Arc<AntiSpamReadCache>,
    security_log: Arc<SecurityAuditLog>,
    audit_records: Arc<RwLock<Vec<GrammersAuditRecord>>>,
    auth_state: Arc<RwLock<GrammersAuthState>>,
    phase: Arc<RwLock<PollingPhase>>,
    last_error: Arc<RwLock<Option<String>>>,
    confirmations: Arc<std::sync::RwLock<Arc<SingleWinnerLock>>>,
    events_tx: broadcast::Sender<TelegramInboundEvent>,
}

impl GrammersTransport {
    #[must_use]
    pub fn new(
        config: GrammersConfig,
        vault: Arc<dyn SecretVault>,
        driver: Arc<dyn MtprotoSenderDriver>,
    ) -> Self {
        let (events_tx, _) = broadcast::channel(256);
        let security_log = Arc::new(SecurityAuditLog::new(config.security_log_path.clone()));
        Self {
            config: Arc::new(RwLock::new(config)),
            driver,
            session_store: Arc::new(VaultSessionStore::new(vault)),
            flood_wait: Arc::new(FloodWaitController::new()),
            cache: Arc::new(AntiSpamReadCache::new()),
            security_log,
            audit_records: Arc::new(RwLock::new(Vec::new())),
            auth_state: Arc::new(RwLock::new(GrammersAuthState::Disconnected)),
            phase: Arc::new(RwLock::new(PollingPhase::Off)),
            last_error: Arc::new(RwLock::new(None)),
            confirmations: Arc::new(std::sync::RwLock::new(Arc::new(SingleWinnerLock::new()))),
            events_tx,
        }
    }

    #[must_use]
    pub fn confirmations(&self) -> Arc<SingleWinnerLock> {
        self.confirmations
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .clone()
    }

    pub fn bind_confirmation_lock(&self, lock: Arc<SingleWinnerLock>) {
        let mut guard = self
            .confirmations
            .write()
            .unwrap_or_else(|e| e.into_inner());
        *guard = lock;
    }

    #[must_use]
    pub fn session_store(&self) -> &Arc<VaultSessionStore> {
        &self.session_store
    }

    #[must_use]
    pub fn flood_wait(&self) -> &Arc<FloodWaitController> {
        &self.flood_wait
    }

    /// Returns an already-cached avatar data URL for `chat_id` without issuing any network calls.
    pub async fn cached_avatar_data_url(&self, chat_id: i64) -> Option<String> {
        self.driver.cached_avatar_data_url(chat_id).await
    }

    /// Resolves a rich recipient preview (display name, `@username`, and optional avatar data URL)
    /// for confirmation overlays, falling back cleanly to cached dialog/contact metadata.
    pub async fn peer_preview(
        &self,
        chat_id: i64,
    ) -> Option<crate::grammers_mtsender::MtprotoPeerPreview> {
        if let Ok(Some(preview)) = self.driver.get_peer_preview(chat_id).await {
            return Some(preview);
        }
        let now = Utc::now();
        if let Some(dialogs) = self.cache.get_dialogs(now).await {
            if let Some(d) = dialogs.into_iter().find(|d| d.chat_id == chat_id) {
                let username = d
                    .username
                    .as_deref()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(|u| {
                        if u.starts_with('@') {
                            u.to_string()
                        } else {
                            format!("@{u}")
                        }
                    });
                return Some(crate::grammers_mtsender::MtprotoPeerPreview {
                    chat_id,
                    display_name: d.title,
                    username,
                    avatar_data_url: None,
                    is_group: d.is_group,
                });
            }
        }
        None
    }

    /// Resolves a Telegram `@username` directly to a cached peer preview (chat ID, display name,
    /// username, and optional avatar data URL), even when the user is not yet in contacts.
    pub async fn resolve_username(
        &self,
        username: &str,
    ) -> Result<Option<crate::grammers_mtsender::MtprotoPeerPreview>> {
        self.driver.resolve_username(username).await
    }

    #[must_use]
    pub fn cache(&self) -> &Arc<AntiSpamReadCache> {
        &self.cache
    }

    #[must_use]
    pub fn security_log(&self) -> &Arc<SecurityAuditLog> {
        &self.security_log
    }

    pub async fn auth_state(&self) -> GrammersAuthState {
        self.auth_state.read().await.clone()
    }

    pub async fn audit_records(&self) -> Vec<GrammersAuditRecord> {
        self.audit_records.read().await.clone()
    }

    pub async fn update_policy(&self, updater: impl FnOnce(&mut GrammersConfig)) {
        {
            let mut cfg = self.config.write().await;
            updater(&mut cfg);
        }
        self.cache.invalidate().await;
    }

    pub async fn resolve_credentials(&self) -> Result<MtprotoApiCredentials> {
        let (ov_id, ov_hash) = {
            let cfg = self.config.read().await;
            (
                cfg.override_api_id,
                cfg.override_api_hash
                    .as_ref()
                    .map(|z| z.as_str().to_string()),
            )
        };
        if ov_id.is_some() || ov_hash.is_some() {
            return MtprotoApiCredentials::resolve(ov_id, ov_hash.as_deref());
        }
        if let Ok(Some((vault_id, vault_hash))) = self.session_store.load_api_creds_override().await
        {
            return MtprotoApiCredentials::resolve(Some(vault_id), Some(vault_hash.as_str()));
        }
        MtprotoApiCredentials::resolve(None, None)
    }

    pub async fn set_api_credentials_override(&self, api_id: i32, api_hash: &str) -> Result<()> {
        self.session_store
            .save_api_creds_override(api_id, api_hash)
            .await?;
        let mut cfg = self.config.write().await;
        cfg.override_api_id = Some(api_id);
        cfg.override_api_hash = Some(Zeroizing::new(api_hash.trim().to_string()));
        Ok(())
    }

    // -----------------------------------------------------------------------
    // Auth flows: QR primary + phone/code/2FA fallback + Log Out
    // -----------------------------------------------------------------------

    pub async fn start_qr_login(&self) -> Result<QrLoginToken> {
        let creds = self.resolve_credentials().await?;
        let max_sleep = self.config.read().await.max_auto_flood_sleep_secs;
        let token = self
            .flood_wait
            .execute_with_flood_wait("auth.exportLoginToken", 2, max_sleep, || {
                self.driver.start_qr_login(&creds)
            })
            .await?;
        if token.token_id == crate::grammers_live::QR_2FA_REQUIRED_TOKEN_ID {
            let hint = (!token.qr_url.is_empty()).then_some(token.qr_url.clone());
            *self.auth_state.write().await = GrammersAuthState::Password2faRequired { hint };
            return Ok(token);
        }
        *self.auth_state.write().await = GrammersAuthState::QrPending {
            token_id: token.token_id.clone(),
            qr_url: token.qr_url.clone(),
        };
        Ok(token)
    }

    /// Updates the pending QR login token/URL when Telegram rotates the login token during polling.
    /// Returns `true` if the QR URL changed.
    pub async fn update_pending_qr_token(&self, token_id: String, qr_url: String) -> bool {
        let mut st = self.auth_state.write().await;
        if let GrammersAuthState::QrPending {
            token_id: cur_id,
            qr_url: cur_url,
        } = &mut *st
        {
            if *cur_url != qr_url || *cur_id != token_id {
                let url_changed = *cur_url != qr_url;
                *cur_id = token_id;
                *cur_url = qr_url;
                return url_changed;
            }
        }
        false
    }

    /// Clears a stale `QrPending` auth state (e.g. when switching to phone login)
    /// without disturbing an active code, 2FA, or connected session.
    pub async fn clear_pending_qr_state(&self) {
        let mut st = self.auth_state.write().await;
        if matches!(*st, GrammersAuthState::QrPending { .. }) {
            *st = GrammersAuthState::Disconnected;
        }
    }

    pub async fn poll_qr_login(&self, token_id: &str) -> Result<GrammersAuthState> {
        // Ignore stale polls whose token no longer matches the active QR login flow (NORM-706).
        {
            let cur = self.auth_state.read().await.clone();
            match &cur {
                GrammersAuthState::QrPending {
                    token_id: active_id,
                    ..
                } if active_id == token_id => {}
                GrammersAuthState::QrPending { .. }
                | GrammersAuthState::Connected { .. }
                | GrammersAuthState::Password2faRequired { .. }
                | GrammersAuthState::CodePending { .. } => {
                    return Ok(cur);
                }
                GrammersAuthState::Disconnected => {}
            }
        }
        let max_sleep = self.config.read().await.max_auto_flood_sleep_secs;
        let step = self
            .flood_wait
            .execute_with_flood_wait("auth.importLoginToken", 2, max_sleep, || {
                self.driver.poll_qr_login(token_id)
            })
            .await?;
        self.apply_qr_auth_step(token_id, step).await
    }

    pub async fn send_login_code(&self, phone: &str) -> Result<PhoneCodeChallenge> {
        let creds = self.resolve_credentials().await?;
        let max_sleep = self.config.read().await.max_auto_flood_sleep_secs;
        let challenge = self
            .flood_wait
            .execute_with_flood_wait("auth.sendCode", 2, max_sleep, || {
                self.driver.send_login_code(&creds, phone)
            })
            .await?;
        *self.auth_state.write().await = GrammersAuthState::CodePending {
            phone: challenge.phone.clone(),
            phone_code_hash: challenge.phone_code_hash.clone(),
        };
        Ok(challenge)
    }

    /// Resends a Telegram login code for the currently pending phone number.
    pub async fn resend_login_code(&self) -> Result<PhoneCodeChallenge> {
        let phone = match self.auth_state.read().await.clone() {
            GrammersAuthState::CodePending { phone, .. } => phone,
            _ => {
                return Err(TelegramError::Other(
                    "No pending phone login code challenge to resend. Enter your phone number first."
                        .into(),
                ));
            }
        };
        let creds = self.resolve_credentials().await?;
        let max_sleep = self.config.read().await.max_auto_flood_sleep_secs;
        let challenge = self
            .flood_wait
            .execute_with_flood_wait("auth.resendCode", 1, max_sleep, || {
                self.driver.send_login_code(&creds, &phone)
            })
            .await?;
        *self.auth_state.write().await = GrammersAuthState::CodePending {
            phone: challenge.phone.clone(),
            phone_code_hash: challenge.phone_code_hash.clone(),
        };
        Ok(challenge)
    }

    pub async fn sign_in_code(
        &self,
        phone: &str,
        phone_code_hash: &str,
        code: &str,
    ) -> Result<GrammersAuthState> {
        let creds = self.resolve_credentials().await?;
        let max_sleep = self.config.read().await.max_auto_flood_sleep_secs;
        let step = self
            .flood_wait
            .execute_with_flood_wait("auth.signIn", 1, max_sleep, || {
                self.driver
                    .sign_in_code(&creds, phone, phone_code_hash, code)
            })
            .await?;
        self.apply_auth_step(step).await
    }

    pub async fn verify_2fa_password(&self, password: &str) -> Result<GrammersAuthState> {
        let max_sleep = self.config.read().await.max_auto_flood_sleep_secs;
        let session = self
            .flood_wait
            .execute_with_flood_wait("auth.checkPassword", 1, max_sleep, || {
                self.driver.verify_2fa_password(password)
            })
            .await?;
        self.finish_authorized_session(session).await
    }

    pub async fn restore_vaulted_session(&self) -> Result<Option<MtprotoAccountIdentity>> {
        // Never interrupt an active interactive QR, phone, or 2FA login flow with a background
        // session restore (NORM-706).
        if matches!(
            *self.auth_state.read().await,
            GrammersAuthState::QrPending { .. }
                | GrammersAuthState::CodePending { .. }
                | GrammersAuthState::Password2faRequired { .. }
        ) {
            return Ok(None);
        }
        let Some(session) = self.session_store.load_session().await? else {
            return Ok(None);
        };
        let creds = self.resolve_credentials().await?;
        let identity = self.driver.restore_session(&creds, &session).await?;
        {
            let mut st = self.auth_state.write().await;
            if matches!(
                *st,
                GrammersAuthState::QrPending { .. }
                    | GrammersAuthState::CodePending { .. }
                    | GrammersAuthState::Password2faRequired { .. }
            ) {
                return Ok(None);
            }
            *st = GrammersAuthState::Connected {
                user_id: identity.user_id,
                username: identity.username.clone(),
                phone_masked: identity.phone_masked.clone(),
                display_name: identity.display_name.clone(),
                avatar_data_url: identity.avatar_data_url.clone(),
            };
        }
        *self.phase.write().await = PollingPhase::Polling;
        Ok(Some(identity))
    }

    pub async fn log_out(&self) -> Result<()> {
        let _ = self.driver.log_out().await;
        if let Err(err) = self.session_store.logout_and_wipe().await {
            tracing::warn!(
                target: "dictator_liberated_telegram::grammers_client",
                "Vault session wipe returned error during logout (continuing local reset): {err}"
            );
        }
        self.cache.invalidate().await;
        *self.auth_state.write().await = GrammersAuthState::Disconnected;
        *self.phase.write().await = PollingPhase::Off;
        *self.last_error.write().await = None;
        self.record_audit(
            "log_out",
            None,
            "done",
            "logged out and wiped vaulted session",
        )
        .await;
        Ok(())
    }

    async fn apply_qr_auth_step(
        &self,
        expected_token_id: &str,
        step: MtprotoAuthStep,
    ) -> Result<GrammersAuthState> {
        match step {
            MtprotoAuthStep::Expired => {
                let mut st = self.auth_state.write().await;
                match &*st {
                    GrammersAuthState::QrPending { token_id, .. }
                        if token_id == expected_token_id =>
                    {
                        *st = GrammersAuthState::Disconnected;
                        Err(TelegramError::Other("QR login token expired".into()))
                    }
                    _ => {
                        // A newer QR login or another auth step superseded this stale poll;
                        // preserve the active state without resetting it.
                        Ok(st.clone())
                    }
                }
            }
            other => self.apply_auth_step(other).await,
        }
    }

    async fn apply_auth_step(&self, step: MtprotoAuthStep) -> Result<GrammersAuthState> {
        match step {
            MtprotoAuthStep::Pending => Ok(self.auth_state.read().await.clone()),
            MtprotoAuthStep::PasswordRequired { hint } => {
                let st = GrammersAuthState::Password2faRequired { hint };
                *self.auth_state.write().await = st.clone();
                Ok(st)
            }
            MtprotoAuthStep::Authorized(session) => self.finish_authorized_session(session).await,
            MtprotoAuthStep::Expired => {
                *self.auth_state.write().await = GrammersAuthState::Disconnected;
                Err(TelegramError::Other("QR login token expired".into()))
            }
        }
    }

    async fn finish_authorized_session(
        &self,
        session: MtprotoSessionPayload,
    ) -> Result<GrammersAuthState> {
        self.session_store.save_session(&session).await?;
        let st = GrammersAuthState::Connected {
            user_id: session.user_id,
            username: session.username.clone(),
            phone_masked: session.phone_masked.clone(),
            display_name: session.display_name.clone(),
            avatar_data_url: session.avatar_data_url.clone(),
        };
        *self.auth_state.write().await = st.clone();
        *self.phase.write().await = PollingPhase::Polling;
        self.record_audit(
            "auth_connected",
            Some(session.user_id),
            "done",
            "MTProto session vaulted",
        )
        .await;
        Ok(st)
    }

    // -----------------------------------------------------------------------
    // Hard Transport Filtering, Permissions v2 & Audit Guard
    // -----------------------------------------------------------------------

    async fn resolve_and_assert_chat_allowed(&self, chat_id: i64) -> Result<()> {
        // 1. Immediate fail-closed check on immutable IDs (777000, secret_chat_ids, numeric blocked_chats).
        self.assert_chat_allowed(chat_id, None, false).await?;

        // 2. Full uncapped lookup of dialog/contact metadata via `get_chat_info(chat_id)`
        //    routed through FloodWaitController so Secret Chats & username `blocked_chats`
        //    beyond the 100/500 cache window are always enforced and lookup errors fail closed.
        let max_sleep = self.config.read().await.max_auto_flood_sleep_secs;
        let info_opt = self
            .flood_wait
            .execute_with_flood_wait("channels.getChats", 2, max_sleep, || {
                self.driver.get_chat_info(chat_id)
            })
            .await?;

        if let Some(info) = info_opt {
            self.assert_chat_allowed(info.chat_id, info.username.as_deref(), info.is_secret_chat)
                .await?;
        }

        Ok(())
    }

    async fn assert_chat_allowed(
        &self,
        chat_id: i64,
        username: Option<&str>,
        is_secret_chat: bool,
    ) -> Result<()> {
        let cfg = self.config.read().await;
        if is_hard_blocked_chat(
            chat_id,
            username,
            is_secret_chat,
            &cfg.blocked_chats,
            &cfg.secret_chat_ids,
        ) {
            drop(cfg);
            let now = Utc::now();
            let _ = self
                .security_log
                .record_rejection(
                    chat_id,
                    chat_id,
                    SecurityRejectReason::ForbiddenGroupOrInline,
                    "blocked immutable chat (777000 / Secret Chat / blocked_chats)",
                    now,
                )
                .await;
            self.record_audit(
                "hard_filter",
                Some(chat_id),
                "blocked",
                "hard transport block on 777000 / Secret Chat / blocked_chats",
            )
            .await;
            return Err(TelegramError::Conflict(format!(
                "chat {chat_id} is immutably blocked at transport layer"
            )));
        }
        Ok(())
    }

    async fn check_policy(
        &self,
        action: &str,
        chat_id: Option<i64>,
        confirmation_granted: bool,
    ) -> Result<()> {
        self.check_policy_internal(action, action, chat_id, confirmation_granted, None)
            .await
    }

    async fn check_policy_for_execute(
        &self,
        requested_action: &str,
        canonical_action: &str,
        chat_id: Option<i64>,
        host_pre_confirmed: bool,
        confirmation_token_hex: Option<&str>,
    ) -> Result<()> {
        self.check_policy_internal(
            requested_action,
            canonical_action,
            chat_id,
            host_pre_confirmed,
            confirmation_token_hex,
        )
        .await
    }

    async fn check_policy_internal(
        &self,
        requested_action: &str,
        canonical_action: &str,
        chat_id: Option<i64>,
        host_pre_confirmed: bool,
        confirmation_token_hex: Option<&str>,
    ) -> Result<()> {
        let cfg = self.config.read().await;
        if !cfg.enabled {
            return Err(TelegramError::Conflict(
                "Grammers transport disabled by policy".into(),
            ));
        }

        let rule_req = cfg.per_action_rules.get(requested_action).copied();
        let rule_can = cfg.per_action_rules.get(canonical_action).copied();
        let rule = match (rule_req, rule_can) {
            (Some(GrammersRuleDecision::Deny), _) | (_, Some(GrammersRuleDecision::Deny)) => {
                GrammersRuleDecision::Deny
            }
            (Some(GrammersRuleDecision::Confirm), _) | (_, Some(GrammersRuleDecision::Confirm)) => {
                GrammersRuleDecision::Confirm
            }
            (Some(GrammersRuleDecision::Allow), _) | (_, Some(GrammersRuleDecision::Allow)) => {
                GrammersRuleDecision::Allow
            }
            (None, None) => GrammersRuleDecision::Confirm,
        };

        let high_risk = HIGH_RISK_MTPROTO_ACTIONS.contains(&requested_action)
            || HIGH_RISK_MTPROTO_ACTIONS.contains(&canonical_action);

        let full_access = cfg.full_access;
        drop(cfg);

        match rule {
            GrammersRuleDecision::Deny => {
                self.record_audit(
                    requested_action,
                    chat_id,
                    "denied",
                    "per-action rule is Deny",
                )
                .await;
                Err(TelegramError::Conflict(format!(
                    "action '{requested_action}' denied by policy"
                )))
            }
            GrammersRuleDecision::Allow if !high_risk => Ok(()),
            GrammersRuleDecision::Confirm if full_access && !high_risk => Ok(()),
            GrammersRuleDecision::Allow | GrammersRuleDecision::Confirm => {
                if host_pre_confirmed {
                    return Ok(());
                }
                if let Some(token_hex) = confirmation_token_hex {
                    let lock = self.confirmations();
                    lock.consume_approved(
                        token_hex,
                        &[requested_action, canonical_action],
                        Utc::now(),
                    )
                    .await?;
                    return Ok(());
                }
                self.record_audit(
                    requested_action,
                    chat_id,
                    "confirm_required",
                    if high_risk {
                        "high-risk action requires verified SingleWinnerLock confirmation"
                    } else {
                        "action requires verified SingleWinnerLock confirmation"
                    },
                )
                .await;
                Err(TelegramError::Conflict(format!(
                    "action '{requested_action}' requires verified SingleWinnerLock confirmation"
                )))
            }
        }
    }

    async fn record_audit(
        &self,
        action: &str,
        chat_id: Option<i64>,
        outcome: &str,
        detail: impl Into<String>,
    ) {
        let rec = GrammersAuditRecord {
            timestamp: Utc::now(),
            action: action.to_string(),
            chat_id,
            outcome: outcome.to_string(),
            detail: detail.into(),
        };
        let mut guard = self.audit_records.write().await;
        if guard.len() >= 500 {
            guard.remove(0);
        }
        guard.push(rec);
    }

    // -----------------------------------------------------------------------
    // Personal Account Operations (Cached, FloodWait-Guarded, Tainted/Fenced)
    // -----------------------------------------------------------------------

    /// Enriches dialog entries with accurate `is_contact` and `chat_type` labels
    /// (`contact` | `user` | `bot` | `group` | `channel` | `saved_messages`) by
    /// cross-referencing the owner's contact list and connected identity.
    async fn enrich_dialogs_metadata(&self, dialogs: &mut [MtprotoDialog]) {
        if dialogs.is_empty() {
            return;
        }
        let owner_user_id = match self.auth_state().await {
            GrammersAuthState::Connected { user_id, .. } => Some(user_id),
            _ => None,
        };
        let now = Utc::now();
        let mut contact_ids: std::collections::HashSet<i64> = self
            .cache
            .get_contacts(now)
            .await
            .map(|list| list.into_iter().map(|c| c.user_id).collect())
            .unwrap_or_default();
        if contact_ids.is_empty() {
            if let Ok(contacts) = self.list_owner_contacts_inner(false, false).await {
                contact_ids = contacts.into_iter().map(|c| c.user_id).collect();
            }
        }
        for d in dialogs.iter_mut() {
            let is_saved = owner_user_id == Some(d.chat_id);
            if d.is_user && !d.is_bot && !is_saved && contact_ids.contains(&d.chat_id) {
                d.is_contact = true;
            }
            d.chat_type = classify_chat_type(
                d.is_user,
                d.is_group,
                d.is_channel,
                d.is_contact,
                d.is_bot,
                is_saved,
            );
        }
    }

    pub async fn list_dialogs_filtered(&self, force_refresh: bool) -> Result<Vec<MtprotoDialog>> {
        self.check_policy("list_dialogs", None, false).await?;
        let now = Utc::now();
        let (blocked_chats, secret_ids, max_sleep) = {
            let cfg = self.config.read().await;
            (
                cfg.blocked_chats.clone(),
                cfg.secret_chat_ids.clone(),
                cfg.max_auto_flood_sleep_secs,
            )
        };

        if !force_refresh {
            if let Some(cached) = self.cache.get_dialogs(now).await {
                let mut out: Vec<MtprotoDialog> = cached
                    .into_iter()
                    .filter(|d| {
                        !is_hard_blocked_chat(
                            d.chat_id,
                            d.username.as_deref(),
                            false,
                            &blocked_chats,
                            &secret_ids,
                        )
                    })
                    .map(|d| MtprotoDialog {
                        chat_id: d.chat_id,
                        title: d.title,
                        username: d.username,
                        unread_count: d.unread_count,
                        folder_id: d.folder_id,
                        is_secret_chat: false,
                        is_channel: d.is_channel,
                        is_group: d.is_group,
                        is_user: d.is_user,
                        is_contact: d.is_contact,
                        is_bot: d.is_bot,
                        chat_type: d.chat_type,
                        topics: d
                            .topic_titles
                            .into_iter()
                            .enumerate()
                            .map(|(idx, title)| crate::grammers_mtsender::MtprotoTopic {
                                topic_id: (idx + 1) as i32,
                                title,
                                unread_count: 0,
                            })
                            .collect(),
                    })
                    .collect();
                self.enrich_dialogs_metadata(&mut out).await;
                return Ok(out);
            }
        }

        let fetch_limit = crate::anti_spam_cache::MAX_CACHED_CHATS
            .saturating_add(blocked_chats.len())
            .saturating_add(secret_ids.len())
            .saturating_add(8);
        let raw = self
            .flood_wait
            .execute_with_flood_wait("messages.getDialogs", 2, max_sleep, || {
                self.driver.list_dialogs(fetch_limit)
            })
            .await?;

        let mut filtered: Vec<MtprotoDialog> = raw
            .into_iter()
            .filter(|d| {
                !is_hard_blocked_chat(
                    d.chat_id,
                    d.username.as_deref(),
                    d.is_secret_chat,
                    &blocked_chats,
                    &secret_ids,
                )
            })
            .take(crate::anti_spam_cache::MAX_CACHED_CHATS)
            .collect();
        self.enrich_dialogs_metadata(&mut filtered).await;

        let cache_entries: Vec<CachedDialogEntry> = filtered
            .iter()
            .map(|d| CachedDialogEntry {
                chat_id: d.chat_id,
                title: d.title.clone(),
                username: d.username.clone(),
                unread_count: d.unread_count,
                folder_id: d.folder_id,
                is_channel: d.is_channel,
                is_group: d.is_group,
                is_user: d.is_user,
                is_contact: d.is_contact,
                is_bot: d.is_bot,
                chat_type: d.chat_type.clone(),
                topic_titles: d.topics.iter().map(|t| t.title.clone()).collect(),
            })
            .collect();
        self.cache.put_dialogs(cache_entries, now).await;
        self.record_audit(
            "list_dialogs",
            None,
            "done",
            format!("{} dialogs", filtered.len()),
        )
        .await;
        Ok(filtered)
    }

    pub async fn search_chats_filtered(
        &self,
        query: &str,
        limit: usize,
        force_refresh: bool,
    ) -> Result<Vec<MtprotoDialog>> {
        self.check_policy("search_chats", None, false).await?;
        let needle = query.trim().to_ascii_lowercase();
        let needle_no_at = needle.trim_start_matches('@');
        if needle_no_at.is_empty() {
            return Ok(Vec::new());
        }
        let capped = limit.clamp(1, 25);
        let now = Utc::now();
        let (blocked_chats, secret_ids, max_sleep) = {
            let cfg = self.config.read().await;
            (
                cfg.blocked_chats.clone(),
                cfg.secret_chat_ids.clone(),
                cfg.max_auto_flood_sleep_secs,
            )
        };

        let mut out: Vec<MtprotoDialog> = Vec::new();
        let mut seen = std::collections::HashSet::new();

        if !force_refresh {
            if let Some(cached) = self.cache.get_dialogs(now).await {
                for d in cached {
                    if is_hard_blocked_chat(
                        d.chat_id,
                        d.username.as_deref(),
                        false,
                        &blocked_chats,
                        &secret_ids,
                    ) {
                        continue;
                    }
                    let title_l = d.title.to_ascii_lowercase();
                    let user_l = d
                        .username
                        .as_deref()
                        .unwrap_or("")
                        .trim_start_matches('@')
                        .to_ascii_lowercase();
                    let id_s = d.chat_id.to_string();
                    if title_l.contains(needle_no_at)
                        || (!user_l.is_empty() && user_l.contains(needle_no_at))
                        || id_s.contains(needle_no_at)
                    {
                        if seen.insert(d.chat_id) {
                            out.push(MtprotoDialog {
                                chat_id: d.chat_id,
                                title: d.title,
                                username: d.username,
                                unread_count: d.unread_count,
                                folder_id: d.folder_id,
                                is_secret_chat: false,
                                is_channel: d.is_channel,
                                is_group: d.is_group,
                                is_user: d.is_user,
                                is_contact: d.is_contact,
                                is_bot: d.is_bot,
                                chat_type: d.chat_type,
                                topics: Vec::new(),
                            });
                            if out.len() >= capped {
                                break;
                            }
                        }
                    }
                }
            }
        }

        if force_refresh || out.len() < capped {
            let raw = self
                .flood_wait
                .execute_with_flood_wait("contacts.search", 2, max_sleep, || {
                    self.driver.search_chats(query, capped)
                })
                .await?;
            for d in raw {
                if is_hard_blocked_chat(
                    d.chat_id,
                    d.username.as_deref(),
                    d.is_secret_chat,
                    &blocked_chats,
                    &secret_ids,
                ) {
                    continue;
                }
                if seen.insert(d.chat_id) {
                    out.push(d);
                    if out.len() >= capped {
                        break;
                    }
                }
            }
        }

        self.enrich_dialogs_metadata(&mut out).await;
        self.record_audit(
            "search_chats",
            None,
            "done",
            format!("query={} matches={}", query.chars().take(24).collect::<String>(), out.len()),
        )
        .await;
        Ok(out)
    }

    /// Owner-UI contact list loader (bypasses AI Agent `list_contacts` policy so the owner
    /// can always pick Telegram contacts for the Auto-Responder even if Agent reading is Deny/Confirm).
    pub async fn list_owner_contacts(&self, force_refresh: bool) -> Result<Vec<MtprotoContact>> {
        self.list_owner_contacts_inner(force_refresh, true).await
    }

    async fn list_owner_contacts_inner(
        &self,
        force_refresh: bool,
        require_connected: bool,
    ) -> Result<Vec<MtprotoContact>> {
        if require_connected
            && !matches!(self.auth_state().await, GrammersAuthState::Connected { .. })
        {
            return Err(TelegramError::NotPaired);
        }
        let now = Utc::now();
        let (blocked_chats, secret_ids, max_sleep) = {
            let cfg = self.config.read().await;
            (
                cfg.blocked_chats.clone(),
                cfg.secret_chat_ids.clone(),
                cfg.max_auto_flood_sleep_secs,
            )
        };

        if !force_refresh {
            if let Some(cached) = self.cache.get_contacts(now).await {
                return Ok(cached
                    .into_iter()
                    .filter(|c| {
                        !is_hard_blocked_chat(
                            c.user_id,
                            c.username.as_deref(),
                            false,
                            &blocked_chats,
                            &secret_ids,
                        )
                    })
                    .map(|c| MtprotoContact {
                        user_id: c.user_id,
                        first_name: c.first_name,
                        last_name: c.last_name,
                        username: c.username,
                        phone_masked: c.phone_masked,
                    })
                    .collect());
            }
        }

        let fetch_limit = crate::anti_spam_cache::MAX_CACHED_CONTACTS
            .saturating_add(blocked_chats.len())
            .saturating_add(8);
        let raw = self
            .flood_wait
            .execute_with_flood_wait("contacts.getContacts", 2, max_sleep, || {
                self.driver.list_contacts(fetch_limit)
            })
            .await?;

        let filtered: Vec<MtprotoContact> = raw
            .into_iter()
            .filter(|c| {
                !is_hard_blocked_chat(
                    c.user_id,
                    c.username.as_deref(),
                    false,
                    &blocked_chats,
                    &secret_ids,
                )
            })
            .take(crate::anti_spam_cache::MAX_CACHED_CONTACTS)
            .collect();

        let cache_entries: Vec<CachedContactEntry> = filtered
            .iter()
            .map(|c| CachedContactEntry {
                user_id: c.user_id,
                first_name: c.first_name.clone(),
                last_name: c.last_name.clone(),
                username: c.username.clone(),
                phone_masked: c.phone_masked.clone(),
            })
            .collect();
        self.cache.put_contacts(cache_entries, now).await;
        Ok(filtered)
    }

    pub async fn list_contacts_filtered(&self, force_refresh: bool) -> Result<Vec<MtprotoContact>> {
        self.check_policy("list_contacts", None, false).await?;
        let now = Utc::now();
        let (blocked_chats, secret_ids, max_sleep) = {
            let cfg = self.config.read().await;
            (
                cfg.blocked_chats.clone(),
                cfg.secret_chat_ids.clone(),
                cfg.max_auto_flood_sleep_secs,
            )
        };

        if !force_refresh {
            if let Some(cached) = self.cache.get_contacts(now).await {
                return Ok(cached
                    .into_iter()
                    .filter(|c| {
                        !is_hard_blocked_chat(
                            c.user_id,
                            c.username.as_deref(),
                            false,
                            &blocked_chats,
                            &secret_ids,
                        )
                    })
                    .map(|c| MtprotoContact {
                        user_id: c.user_id,
                        first_name: c.first_name,
                        last_name: c.last_name,
                        username: c.username,
                        phone_masked: c.phone_masked,
                    })
                    .collect());
            }
        }

        let fetch_limit = crate::anti_spam_cache::MAX_CACHED_CONTACTS
            .saturating_add(blocked_chats.len())
            .saturating_add(8);
        let raw = self
            .flood_wait
            .execute_with_flood_wait("contacts.getContacts", 2, max_sleep, || {
                self.driver.list_contacts(fetch_limit)
            })
            .await?;

        let filtered: Vec<MtprotoContact> = raw
            .into_iter()
            .filter(|c| {
                !is_hard_blocked_chat(
                    c.user_id,
                    c.username.as_deref(),
                    false,
                    &blocked_chats,
                    &secret_ids,
                )
            })
            .take(crate::anti_spam_cache::MAX_CACHED_CONTACTS)
            .collect();

        let cache_entries: Vec<CachedContactEntry> = filtered
            .iter()
            .map(|c| CachedContactEntry {
                user_id: c.user_id,
                first_name: c.first_name.clone(),
                last_name: c.last_name.clone(),
                username: c.username.clone(),
                phone_masked: c.phone_masked.clone(),
            })
            .collect();
        self.cache.put_contacts(cache_entries, now).await;
        self.record_audit(
            "list_contacts",
            None,
            "done",
            format!("{} contacts", filtered.len()),
        )
        .await;
        Ok(filtered)
    }

    pub async fn list_group_members_inner(
        &self,
        chat_id: i64,
        query: Option<&str>,
        limit: usize,
    ) -> Result<Vec<MtprotoGroupMember>> {
        self.resolve_and_assert_chat_allowed(chat_id).await?;
        let max_sleep = self.config.read().await.max_auto_flood_sleep_secs;
        let members = self
            .flood_wait
            .execute_with_flood_wait("channels.getParticipants", 2, max_sleep, || {
                self.driver.list_group_members(chat_id, query, limit)
            })
            .await?;
        let blocked = self.config.read().await.blocked_chats.clone();
        let filtered: Vec<MtprotoGroupMember> = members
            .into_iter()
            .filter(|m| {
                m.user_id != SERVICE_NOTIFICATIONS_CHAT_ID
                    && !blocked.contains(&m.user_id.to_string())
                    && !m.username.as_deref().is_some_and(|u| {
                        let norm = u.trim_start_matches('@').to_ascii_lowercase();
                        blocked
                            .iter()
                            .any(|b| b.trim_start_matches('@').eq_ignore_ascii_case(&norm))
                    })
            })
            .collect();
        self.record_audit(
            "list_group_members",
            Some(chat_id),
            "done",
            format!("{} members", filtered.len()),
        )
        .await;
        Ok(filtered)
    }

    async fn current_owner_user_id(&self) -> Option<i64> {
        match *self.auth_state.read().await {
            GrammersAuthState::Connected { user_id, .. } => Some(user_id),
            _ => None,
        }
    }

    pub async fn read_messages_fenced(
        &self,
        chat_id: i64,
        requested_limit: Option<usize>,
        query: Option<&str>,
    ) -> Result<Vec<PromptInjectionFencedContent>> {
        self.resolve_and_assert_chat_allowed(chat_id).await?;
        let action_name = if query.is_some() {
            "search_messages"
        } else {
            "read_messages"
        };
        self.check_policy(action_name, Some(chat_id), false).await?;

        let (policy_cap, max_sleep) = {
            let cfg = self.config.read().await;
            (cfg.max_messages_per_read, cfg.max_auto_flood_sleep_secs)
        };
        let effective_limit = clamp_messages_per_read(requested_limit, Some(policy_cap));

        let mut msgs = self
            .flood_wait
            .execute_with_flood_wait("messages.getHistory", 2, max_sleep, || {
                self.driver.read_messages(chat_id, effective_limit, query)
            })
            .await?;

        msgs.retain(|m| {
            m.sender_id != SERVICE_NOTIFICATIONS_CHAT_ID
                && m.chat_id != SERVICE_NOTIFICATIONS_CHAT_ID
        });

        let owner_id = self.current_owner_user_id().await;
        let fenced = self.fence_messages(msgs, true, owner_id)?;
        self.record_audit(
            action_name,
            Some(chat_id),
            "done",
            format!(
                "read {} fenced messages (limit={effective_limit})",
                fenced.len()
            ),
        )
        .await;
        Ok(fenced)
    }

    pub async fn read_saved_messages(
        &self,
        requested_limit: Option<usize>,
        confirmation_granted: bool,
    ) -> Result<Vec<PromptInjectionFencedContent>> {
        self.check_policy("read_saved_messages", None, confirmation_granted)
            .await?;
        self.read_saved_messages_inner(requested_limit).await
    }

    async fn read_saved_messages_inner(
        &self,
        requested_limit: Option<usize>,
    ) -> Result<Vec<PromptInjectionFencedContent>> {
        let (policy_cap, max_sleep) = {
            let cfg = self.config.read().await;
            (cfg.max_messages_per_read, cfg.max_auto_flood_sleep_secs)
        };
        let effective_limit = clamp_messages_per_read(requested_limit, Some(policy_cap));
        let mut msgs = self
            .flood_wait
            .execute_with_flood_wait("messages.getHistory", 2, max_sleep, || {
                self.driver.get_saved_messages(effective_limit)
            })
            .await?;

        // Never expose service account 777000 messages (e.g., forwarded login codes) from Saved Messages.
        msgs.retain(|m| {
            m.sender_id != SERVICE_NOTIFICATIONS_CHAT_ID
                && m.chat_id != SERVICE_NOTIFICATIONS_CHAT_ID
        });

        let owner_id = self.current_owner_user_id().await;
        let fenced = self.fence_messages(msgs, false, owner_id)?;
        self.record_audit(
            "read_saved_messages",
            None,
            "done",
            format!("read {} saved messages", fenced.len()),
        )
        .await;
        Ok(fenced)
    }

    fn fence_messages(
        &self,
        msgs: Vec<MtprotoMessage>,
        force_foreign_taint: bool,
        owner_user_id: Option<i64>,
    ) -> Result<Vec<PromptInjectionFencedContent>> {
        let mut out = Vec::with_capacity(msgs.len());
        for m in msgs {
            let has_forwarded_marker = m.sender_name.as_deref().is_some_and(|n| {
                let l = n.to_ascii_lowercase();
                l.contains("forward") || l.starts_with("fwd")
            });
            let is_own_authored = !force_foreign_taint
                && m.outgoing
                && !has_forwarded_marker
                && match owner_user_id {
                    Some(oid) => m.sender_id == oid,
                    None => m.sender_id == m.chat_id,
                };
            let tainted = !is_own_authored;
            let nonce = generate_fence_nonce_12hex()?;
            let fenced_text = if tainted {
                fence_untrusted_mtproto_text(&m.text, &nonce)
            } else {
                m.text.clone()
            };
            out.push(PromptInjectionFencedContent {
                message_id: m.message_id,
                chat_id: m.chat_id,
                sender_id: m.sender_id,
                sender_name: sanitize_sender_label(m.sender_name.as_deref(), 96),
                sender_username: sanitize_sender_label(m.sender_username.as_deref(), 64),
                reply_to_message_id: m.reply_to_message_id,
                outgoing: m.outgoing,
                tainted,
                nonce_12hex: nonce,
                fenced_text,
                timestamp_unix: m.timestamp_unix,
            });
        }
        Ok(out)
    }

    pub async fn send_personal_message(
        &self,
        chat_id: i64,
        text: &str,
        reply_to_message_id: Option<i64>,
        confirmation_granted: bool,
    ) -> Result<i64> {
        self.resolve_and_assert_chat_allowed(chat_id).await?;
        self.check_policy("send_personal_message", Some(chat_id), confirmation_granted)
            .await?;
        self.send_personal_message_inner(chat_id, text, reply_to_message_id)
            .await
    }

    /// Sends a text reply authorized strictly by the Telegram Auto-Responder policy,
    /// independent of the AI Agent's `Action Policy Matrix` (while still enforcing
    /// immutable hard blocks: `777000`, Secret Chats, and `blocked_chats`).
    pub async fn send_auto_responder_reply(
        &self,
        chat_id: i64,
        text: &str,
        reply_to_message_id: Option<i64>,
    ) -> Result<i64> {
        self.resolve_and_assert_chat_allowed(chat_id).await?;
        self.send_personal_message_inner(chat_id, text, reply_to_message_id)
            .await
    }

    /// Sends a file authorized strictly by the Telegram Auto-Responder policy for `chat_id`,
    /// independent of the AI Agent's `Action Policy Matrix`.
    pub async fn send_auto_responder_file(
        &self,
        chat_id: i64,
        filename: &str,
        bytes: &[u8],
        caption: Option<&str>,
    ) -> Result<i64> {
        self.resolve_and_assert_chat_allowed(chat_id).await?;
        let max_sleep = self.config.read().await.max_auto_flood_sleep_secs;
        let msg_id = self
            .flood_wait
            .execute_with_flood_wait("messages.sendMedia", 2, max_sleep, || {
                self.driver
                    .send_personal_file(chat_id, filename, bytes, caption)
            })
            .await?;
        self.record_audit(
            "auto_responder_send_file",
            Some(chat_id),
            "done",
            format!("msg_id={msg_id} file={filename}"),
        )
        .await;
        Ok(msg_id)
    }

    /// Reads recent messages from `chat_id` authorized strictly by the Telegram Auto-Responder
    /// policy for that contact, returning nonce-fenced untrusted content.
    pub async fn read_auto_responder_chat_messages(
        &self,
        chat_id: i64,
        limit: Option<usize>,
    ) -> Result<Vec<PromptInjectionFencedContent>> {
        self.resolve_and_assert_chat_allowed(chat_id).await?;
        let (max_per_read, max_sleep) = {
            let cfg = self.config.read().await;
            (cfg.max_messages_per_read, cfg.max_auto_flood_sleep_secs)
        };
        let clamped = clamp_messages_per_read(limit, Some(max_per_read));
        let raw = self
            .flood_wait
            .execute_with_flood_wait("messages.getHistory", 2, max_sleep, || {
                self.driver.read_messages(chat_id, clamped, None)
            })
            .await?;
        let mut out = Vec::with_capacity(raw.len());
        for m in raw {
            if m.sender_id == SERVICE_NOTIFICATIONS_CHAT_ID
                || m.chat_id == SERVICE_NOTIFICATIONS_CHAT_ID
            {
                continue;
            }
            let nonce = generate_fence_nonce_12hex()?;
            let fenced = fence_untrusted_mtproto_text(&m.text, &nonce);
            out.push(PromptInjectionFencedContent {
                message_id: m.message_id,
                chat_id: m.chat_id,
                sender_id: m.sender_id,
                sender_name: sanitize_sender_label(m.sender_name.as_deref(), 96),
                sender_username: sanitize_sender_label(m.sender_username.as_deref(), 64),
                reply_to_message_id: m.reply_to_message_id,
                outgoing: m.outgoing,
                tainted: true,
                nonce_12hex: nonce,
                fenced_text: fenced,
                timestamp_unix: m.timestamp_unix,
            });
        }
        self.record_audit(
            "auto_responder_read_messages",
            Some(chat_id),
            "done",
            format!("{} messages", out.len()),
        )
        .await;
        Ok(out)
    }

    async fn send_personal_message_inner(
        &self,
        chat_id: i64,
        text: &str,
        reply_to_message_id: Option<i64>,
    ) -> Result<i64> {
        let max_sleep = self.config.read().await.max_auto_flood_sleep_secs;
        let msg_id = self
            .flood_wait
            .execute_with_flood_wait("messages.sendMessage", 2, max_sleep, || {
                self.driver
                    .send_personal_message(chat_id, text, reply_to_message_id)
            })
            .await?;
        self.record_audit(
            "send_personal_message",
            Some(chat_id),
            "done",
            format!("msg_id={msg_id}"),
        )
        .await;
        Ok(msg_id)
    }

    pub async fn edit_personal_message(
        &self,
        chat_id: i64,
        message_id: i64,
        text: &str,
        confirmation_granted: bool,
    ) -> Result<()> {
        self.resolve_and_assert_chat_allowed(chat_id).await?;
        self.check_policy("edit_personal_message", Some(chat_id), confirmation_granted)
            .await?;
        self.edit_personal_message_inner(chat_id, message_id, text)
            .await
    }

    async fn edit_personal_message_inner(
        &self,
        chat_id: i64,
        message_id: i64,
        text: &str,
    ) -> Result<()> {
        let max_sleep = self.config.read().await.max_auto_flood_sleep_secs;
        self.flood_wait
            .execute_with_flood_wait("messages.editMessage", 2, max_sleep, || {
                self.driver.edit_personal_message(chat_id, message_id, text)
            })
            .await?;
        self.record_audit(
            "edit_personal_message",
            Some(chat_id),
            "done",
            format!("edited msg_id={message_id}"),
        )
        .await;
        Ok(())
    }

    pub async fn send_reaction(
        &self,
        chat_id: i64,
        message_id: i64,
        emoticon: &str,
        confirmation_granted: bool,
    ) -> Result<()> {
        self.resolve_and_assert_chat_allowed(chat_id).await?;
        self.check_policy("send_reaction", Some(chat_id), confirmation_granted)
            .await?;
        self.send_reaction_inner(chat_id, message_id, emoticon)
            .await
    }

    async fn send_reaction_inner(
        &self,
        chat_id: i64,
        message_id: i64,
        emoticon: &str,
    ) -> Result<()> {
        let max_sleep = self.config.read().await.max_auto_flood_sleep_secs;
        self.flood_wait
            .execute_with_flood_wait("messages.sendReaction", 2, max_sleep, || {
                self.driver.send_reaction(chat_id, message_id, emoticon)
            })
            .await?;
        self.record_audit("send_reaction", Some(chat_id), "done", emoticon.to_string())
            .await;
        Ok(())
    }

    pub async fn send_personal_file(
        &self,
        chat_id: i64,
        filename: &str,
        bytes: &[u8],
        caption: Option<&str>,
        confirmation_granted: bool,
    ) -> Result<i64> {
        self.resolve_and_assert_chat_allowed(chat_id).await?;
        self.check_policy("send_personal_file", Some(chat_id), confirmation_granted)
            .await?;
        self.send_personal_file_inner(chat_id, filename, bytes, caption)
            .await
    }

    async fn send_personal_file_inner(
        &self,
        chat_id: i64,
        filename: &str,
        bytes: &[u8],
        caption: Option<&str>,
    ) -> Result<i64> {
        let max_sleep = self.config.read().await.max_auto_flood_sleep_secs;
        let msg_id = self
            .flood_wait
            .execute_with_flood_wait("messages.sendMedia", 2, max_sleep, || {
                self.driver
                    .send_personal_file(chat_id, filename, bytes, caption)
            })
            .await?;
        self.record_audit(
            "send_personal_file",
            Some(chat_id),
            "done",
            format!("file={filename} ({} bytes)", bytes.len()),
        )
        .await;
        Ok(msg_id)
    }

    pub async fn delete_messages(
        &self,
        chat_id: i64,
        message_ids: &[i64],
        confirmation_granted: bool,
    ) -> Result<usize> {
        self.resolve_and_assert_chat_allowed(chat_id).await?;
        self.check_policy("delete_messages", Some(chat_id), confirmation_granted)
            .await?;
        self.delete_messages_inner(chat_id, message_ids).await
    }

    async fn delete_messages_inner(&self, chat_id: i64, message_ids: &[i64]) -> Result<usize> {
        let max_sleep = self.config.read().await.max_auto_flood_sleep_secs;
        let deleted = self
            .flood_wait
            .execute_with_flood_wait("messages.deleteMessages", 2, max_sleep, || {
                self.driver.delete_messages(chat_id, message_ids)
            })
            .await?;
        self.record_audit(
            "delete_messages",
            Some(chat_id),
            "done",
            format!("deleted {deleted} messages"),
        )
        .await;
        Ok(deleted)
    }

    async fn delete_chat_inner(&self, chat_id: i64) -> Result<()> {
        let max_sleep = self.config.read().await.max_auto_flood_sleep_secs;
        self.flood_wait
            .execute_with_flood_wait("messages.deleteHistory", 2, max_sleep, || {
                self.driver.delete_chat(chat_id)
            })
            .await?;
        self.cache.invalidate().await;
        self.record_audit("delete_chat", Some(chat_id), "done", "deleted chat")
            .await;
        Ok(())
    }

    async fn block_user_inner(&self, user_id: i64) -> Result<()> {
        let max_sleep = self.config.read().await.max_auto_flood_sleep_secs;
        self.flood_wait
            .execute_with_flood_wait("contacts.block", 2, max_sleep, || {
                self.driver.block_user(user_id)
            })
            .await?;
        self.record_audit("block_user", Some(user_id), "done", "blocked user")
            .await;
        Ok(())
    }

    async fn leave_chat_inner(&self, chat_id: i64) -> Result<()> {
        let max_sleep = self.config.read().await.max_auto_flood_sleep_secs;
        self.flood_wait
            .execute_with_flood_wait("channels.leaveChannel", 2, max_sleep, || {
                self.driver.leave_chat(chat_id)
            })
            .await?;
        self.cache.invalidate().await;
        self.record_audit("leave_chat", Some(chat_id), "done", "left chat")
            .await;
        Ok(())
    }

    async fn change_privacy_inner(&self, setting: &str, value: &str) -> Result<()> {
        let max_sleep = self.config.read().await.max_auto_flood_sleep_secs;
        self.flood_wait
            .execute_with_flood_wait("account.setPrivacy", 2, max_sleep, || {
                self.driver.change_privacy(setting, value)
            })
            .await?;
        self.record_audit(
            "change_privacy",
            None,
            "done",
            format!("updated privacy setting '{setting}'"),
        )
        .await;
        Ok(())
    }

    async fn dispatch_action(
        &self,
        action: &str,
        args: Value,
        host_pre_confirmed: bool,
    ) -> Result<Value> {
        if is_excluded_client_hook_or_design_action(action) {
            return Err(TelegramError::UnsupportedInV1(format!(
                "action '{action}' (client hooks / companion IPC / design lane) is excluded in v1"
            )));
        }

        // Security invariant: NEVER trust caller-supplied `args["confirmation_granted"]`.
        // Direct callers require a verified, single-use `SingleWinnerLock` approval token;
        // `BridgePolicyProof::HostPolicyVerified` is only reachable via the typed Rust trait method.
        let token_hex = if host_pre_confirmed {
            None
        } else {
            args.get("confirmation_token_hex").and_then(Value::as_str)
        };

        match action {
            "list_dialogs" | "get_chats" => {
                self.check_policy_for_execute(
                    action,
                    "list_dialogs",
                    None,
                    host_pre_confirmed,
                    token_hex,
                )
                .await?;
                let force = args
                    .get("force_refresh")
                    .and_then(Value::as_bool)
                    .unwrap_or(false);
                let dialogs = self.list_dialogs_filtered(force).await?;
                Ok(serde_json::to_value(dialogs)
                    .map_err(|e| TelegramError::Other(e.to_string()))?)
            }
            "search_chats" => {
                self.check_policy_for_execute(
                    action,
                    "search_chats",
                    None,
                    host_pre_confirmed,
                    token_hex,
                )
                .await?;
                let query = args
                    .get("query")
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .ok_or_else(|| TelegramError::Other("missing non-empty 'query'".into()))?;
                let limit = args
                    .get("limit")
                    .and_then(Value::as_u64)
                    .map(|n| n as usize)
                    .unwrap_or(10)
                    .clamp(1, 25);
                let force = args
                    .get("force_refresh")
                    .and_then(Value::as_bool)
                    .unwrap_or(false);
                let matches = self.search_chats_filtered(query, limit, force).await?;
                Ok(serde_json::to_value(matches)
                    .map_err(|e| TelegramError::Other(e.to_string()))?)
            }
            "list_contacts" | "get_contacts" => {
                self.check_policy_for_execute(
                    action,
                    "list_contacts",
                    None,
                    host_pre_confirmed,
                    token_hex,
                )
                .await?;
                let force = args
                    .get("force_refresh")
                    .and_then(Value::as_bool)
                    .unwrap_or(false);
                let contacts = self.list_contacts_filtered(force).await?;
                Ok(serde_json::to_value(contacts)
                    .map_err(|e| TelegramError::Other(e.to_string()))?)
            }
            "list_group_members" => {
                let chat_id = args
                    .get("chat_id")
                    .and_then(Value::as_i64)
                    .ok_or_else(|| TelegramError::Other("missing chat_id".into()))?;
                let query = args
                    .get("query")
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .filter(|s| !s.is_empty());
                let limit = args
                    .get("limit")
                    .and_then(Value::as_u64)
                    .map(|n| n as usize)
                    .unwrap_or(50)
                    .clamp(1, 200);
                self.resolve_and_assert_chat_allowed(chat_id).await?;
                self.check_policy_for_execute(
                    action,
                    "list_group_members",
                    Some(chat_id),
                    host_pre_confirmed,
                    token_hex,
                )
                .await?;
                let members = self
                    .list_group_members_inner(chat_id, query, limit)
                    .await?;
                Ok(serde_json::to_value(members)
                    .map_err(|e| TelegramError::Other(e.to_string()))?)
            }
            "get_unread" | "fast_path_unread" => {
                self.check_policy_for_execute(
                    action,
                    "get_unread",
                    None,
                    host_pre_confirmed,
                    token_hex,
                )
                .await?;
                let summary = self.fast_path_unread_overview().await?;
                Ok(serde_json::to_value(summary)
                    .map_err(|e| TelegramError::Other(e.to_string()))?)
            }
            "fast_path_directory" => {
                self.check_policy_for_execute(
                    action,
                    "fast_path_directory",
                    None,
                    host_pre_confirmed,
                    token_hex,
                )
                .await?;
                let (dialogs, contacts) = self.fast_path_lookup_directory().await?;
                Ok(json!({ "dialogs": dialogs, "contacts": contacts }))
            }
            "get_folders" => {
                self.check_policy_for_execute(
                    action,
                    "get_folders",
                    None,
                    host_pre_confirmed,
                    token_hex,
                )
                .await?;
                let dialogs = self.list_dialogs_filtered(false).await?;
                let mut folders: BTreeMap<i32, Vec<i64>> = BTreeMap::new();
                for d in dialogs {
                    if let Some(fid) = d.folder_id {
                        folders.entry(fid).or_default().push(d.chat_id);
                    }
                }
                Ok(serde_json::to_value(folders)
                    .map_err(|e| TelegramError::Other(e.to_string()))?)
            }
            "get_topics" => {
                let chat_id = args
                    .get("chat_id")
                    .and_then(Value::as_i64)
                    .ok_or_else(|| TelegramError::Other("missing chat_id".into()))?;
                self.resolve_and_assert_chat_allowed(chat_id).await?;
                self.check_policy_for_execute(
                    action,
                    "get_topics",
                    Some(chat_id),
                    host_pre_confirmed,
                    token_hex,
                )
                .await?;
                let dialogs = self.list_dialogs_filtered(false).await?;
                let topics = dialogs
                    .into_iter()
                    .find(|d| d.chat_id == chat_id)
                    .map(|d| d.topics)
                    .unwrap_or_default();
                Ok(
                    serde_json::to_value(topics)
                        .map_err(|e| TelegramError::Other(e.to_string()))?,
                )
            }
            "read_messages" | "get_messages" | "search_messages" => {
                let chat_id = args
                    .get("chat_id")
                    .and_then(Value::as_i64)
                    .ok_or_else(|| TelegramError::Other("missing chat_id".into()))?;
                let query = args.get("query").and_then(Value::as_str);
                let canonical = if query.is_some() {
                    "search_messages"
                } else {
                    "read_messages"
                };
                self.resolve_and_assert_chat_allowed(chat_id).await?;
                self.check_policy_for_execute(
                    action,
                    canonical,
                    Some(chat_id),
                    host_pre_confirmed,
                    token_hex,
                )
                .await?;
                let limit = args
                    .get("limit")
                    .and_then(Value::as_u64)
                    .map(|n| n as usize);
                let msgs = self.read_messages_fenced(chat_id, limit, query).await?;
                Ok(serde_json::to_value(msgs).map_err(|e| TelegramError::Other(e.to_string()))?)
            }
            "read_saved_messages" => {
                self.check_policy_for_execute(
                    action,
                    "read_saved_messages",
                    None,
                    host_pre_confirmed,
                    token_hex,
                )
                .await?;
                let limit = args
                    .get("limit")
                    .and_then(Value::as_u64)
                    .map(|n| n as usize);
                let msgs = self.read_saved_messages_inner(limit).await?;
                Ok(serde_json::to_value(msgs).map_err(|e| TelegramError::Other(e.to_string()))?)
            }
            "send_personal_message" | "send_message" => {
                let chat_id = args
                    .get("chat_id")
                    .and_then(Value::as_i64)
                    .ok_or_else(|| TelegramError::Other("missing chat_id".into()))?;
                let text = args
                    .get("text")
                    .and_then(Value::as_str)
                    .ok_or_else(|| TelegramError::Other("missing text".into()))?;
                let reply_to = args.get("reply_to_message_id").and_then(Value::as_i64);
                self.resolve_and_assert_chat_allowed(chat_id).await?;
                self.check_policy_for_execute(
                    action,
                    "send_personal_message",
                    Some(chat_id),
                    host_pre_confirmed,
                    token_hex,
                )
                .await?;
                let msg_id = self
                    .send_personal_message_inner(chat_id, text, reply_to)
                    .await?;
                Ok(json!({ "chat_id": chat_id, "message_id": msg_id }))
            }
            "edit_personal_message" | "edit_message" => {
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
                    .ok_or_else(|| TelegramError::Other("missing text".into()))?;
                self.resolve_and_assert_chat_allowed(chat_id).await?;
                self.check_policy_for_execute(
                    action,
                    "edit_personal_message",
                    Some(chat_id),
                    host_pre_confirmed,
                    token_hex,
                )
                .await?;
                self.edit_personal_message_inner(chat_id, message_id, text)
                    .await?;
                Ok(json!({ "ok": true }))
            }
            "send_reaction" => {
                let chat_id = args
                    .get("chat_id")
                    .and_then(Value::as_i64)
                    .ok_or_else(|| TelegramError::Other("missing chat_id".into()))?;
                let message_id = args
                    .get("message_id")
                    .and_then(Value::as_i64)
                    .ok_or_else(|| TelegramError::Other("missing message_id".into()))?;
                let emoticon = args.get("emoticon").and_then(Value::as_str).unwrap_or("👍");
                self.resolve_and_assert_chat_allowed(chat_id).await?;
                self.check_policy_for_execute(
                    action,
                    "send_reaction",
                    Some(chat_id),
                    host_pre_confirmed,
                    token_hex,
                )
                .await?;
                self.send_reaction_inner(chat_id, message_id, emoticon)
                    .await?;
                Ok(json!({ "ok": true }))
            }
            "send_personal_file" | "send_file" => {
                let chat_id = args
                    .get("chat_id")
                    .and_then(Value::as_i64)
                    .ok_or_else(|| TelegramError::Other("missing chat_id".into()))?;
                let filename = args
                    .get("filename")
                    .and_then(Value::as_str)
                    .unwrap_or("file.bin");
                let caption = args.get("caption").and_then(Value::as_str);
                let bytes = if let Some(b64) = args.get("bytes_base64").and_then(Value::as_str) {
                    use base64::Engine as _;
                    base64::engine::general_purpose::STANDARD
                        .decode(b64.trim())
                        .map_err(|e| TelegramError::Other(format!("invalid bytes_base64: {e}")))?
                } else {
                    args.get("bytes")
                        .and_then(Value::as_array)
                        .map(|arr| {
                            arr.iter()
                                .filter_map(|v| v.as_u64().map(|b| b as u8))
                                .collect::<Vec<u8>>()
                        })
                        .or_else(|| {
                            args.get("text_bytes")
                                .and_then(Value::as_str)
                                .map(|s| s.as_bytes().to_vec())
                        })
                        .unwrap_or_default()
                };
                self.resolve_and_assert_chat_allowed(chat_id).await?;
                self.check_policy_for_execute(
                    action,
                    "send_personal_file",
                    Some(chat_id),
                    host_pre_confirmed,
                    token_hex,
                )
                .await?;
                let msg_id = self
                    .send_personal_file_inner(chat_id, filename, &bytes, caption)
                    .await?;
                Ok(json!({ "chat_id": chat_id, "message_id": msg_id }))
            }
            "delete_messages" => {
                let chat_id = args
                    .get("chat_id")
                    .and_then(Value::as_i64)
                    .ok_or_else(|| TelegramError::Other("missing chat_id".into()))?;
                let message_ids: Vec<i64> = args
                    .get("message_ids")
                    .and_then(Value::as_array)
                    .map(|arr| arr.iter().filter_map(Value::as_i64).collect())
                    .unwrap_or_default();
                self.resolve_and_assert_chat_allowed(chat_id).await?;
                self.check_policy_for_execute(
                    action,
                    "delete_messages",
                    Some(chat_id),
                    host_pre_confirmed,
                    token_hex,
                )
                .await?;
                let deleted = self.delete_messages_inner(chat_id, &message_ids).await?;
                Ok(json!({ "chat_id": chat_id, "deleted": deleted }))
            }
            "delete_chat" => {
                let chat_id = args
                    .get("chat_id")
                    .and_then(Value::as_i64)
                    .ok_or_else(|| TelegramError::Other("missing chat_id".into()))?;
                self.resolve_and_assert_chat_allowed(chat_id).await?;
                self.check_policy_for_execute(
                    action,
                    "delete_chat",
                    Some(chat_id),
                    host_pre_confirmed,
                    token_hex,
                )
                .await?;
                self.delete_chat_inner(chat_id).await?;
                Ok(json!({ "ok": true }))
            }
            "block_user" => {
                let user_id = args
                    .get("user_id")
                    .or_else(|| args.get("chat_id"))
                    .and_then(Value::as_i64)
                    .ok_or_else(|| TelegramError::Other("missing user_id".into()))?;
                self.resolve_and_assert_chat_allowed(user_id).await?;
                self.check_policy_for_execute(
                    action,
                    "block_user",
                    Some(user_id),
                    host_pre_confirmed,
                    token_hex,
                )
                .await?;
                self.block_user_inner(user_id).await?;
                Ok(json!({ "ok": true }))
            }
            "leave_chat" => {
                let chat_id = args
                    .get("chat_id")
                    .and_then(Value::as_i64)
                    .ok_or_else(|| TelegramError::Other("missing chat_id".into()))?;
                self.resolve_and_assert_chat_allowed(chat_id).await?;
                self.check_policy_for_execute(
                    action,
                    "leave_chat",
                    Some(chat_id),
                    host_pre_confirmed,
                    token_hex,
                )
                .await?;
                self.leave_chat_inner(chat_id).await?;
                Ok(json!({ "ok": true }))
            }
            "change_privacy" => {
                let setting = args
                    .get("setting")
                    .and_then(Value::as_str)
                    .ok_or_else(|| TelegramError::Other("missing setting".into()))?;
                let value = args
                    .get("value")
                    .and_then(Value::as_str)
                    .ok_or_else(|| TelegramError::Other("missing value".into()))?;
                self.check_policy_for_execute(
                    action,
                    "change_privacy",
                    None,
                    host_pre_confirmed,
                    token_hex,
                )
                .await?;
                self.change_privacy_inner(setting, value).await?;
                Ok(json!({ "ok": true }))
            }
            other => Err(TelegramError::UnsupportedInV1(format!(
                "action '{other}' not supported on GrammersTransport"
            ))),
        }
    }

    /// Fast-Path unread overview hook unlocked when `GrammersTransport` is active.
    pub async fn fast_path_unread_overview(&self) -> Result<FastPathUnreadSummary> {
        let dialogs = self.list_dialogs_filtered(false).await?;
        let unread_chats: Vec<CachedDialogEntry> = dialogs
            .into_iter()
            .filter(|d| d.unread_count > 0)
            .map(|d| CachedDialogEntry {
                chat_id: d.chat_id,
                title: d.title,
                username: d.username,
                unread_count: d.unread_count,
                folder_id: d.folder_id,
                is_channel: d.is_channel,
                is_group: d.is_group,
                is_user: d.is_user,
                is_contact: d.is_contact,
                is_bot: d.is_bot,
                chat_type: d.chat_type,
                topic_titles: d.topics.into_iter().map(|t| t.title).collect(),
            })
            .collect();
        let total_unread_messages = unread_chats.iter().map(|c| c.unread_count).sum();
        Ok(FastPathUnreadSummary {
            total_unread_chats: unread_chats.len(),
            total_unread_messages,
            chats: unread_chats,
        })
    }

    /// Fast-Path chat/contact lookup hook unlocked when `GrammersTransport` is active.
    pub async fn fast_path_lookup_directory(
        &self,
    ) -> Result<(Vec<CachedDialogEntry>, Vec<CachedContactEntry>)> {
        let dialogs = self.list_dialogs_filtered(false).await?;
        let contacts = self.list_contacts_filtered(false).await?;
        let d_out = dialogs
            .into_iter()
            .map(|d| CachedDialogEntry {
                chat_id: d.chat_id,
                title: d.title,
                username: d.username,
                unread_count: d.unread_count,
                folder_id: d.folder_id,
                is_channel: d.is_channel,
                is_group: d.is_group,
                is_user: d.is_user,
                is_contact: d.is_contact,
                is_bot: d.is_bot,
                chat_type: d.chat_type,
                topic_titles: d.topics.into_iter().map(|t| t.title).collect(),
            })
            .collect();
        let c_out = contacts
            .into_iter()
            .map(|c| CachedContactEntry {
                user_id: c.user_id,
                first_name: c.first_name,
                last_name: c.last_name,
                username: c.username,
                phone_masked: c.phone_masked,
            })
            .collect();
        Ok((d_out, c_out))
    }
}

fn is_excluded_client_hook_or_design_action(action: &str) -> bool {
    let a = action.to_ascii_lowercase();
    a.starts_with("client_hooks.")
        || a.starts_with("hooks.")
        || a.starts_with("companion.")
        || a.starts_with("shared_assets.")
        || a.starts_with("design_lane.")
        || a.starts_with("screen_override.")
        || a.starts_with("addon.")
}

#[async_trait]
impl TelegramTransport for GrammersTransport {
    fn transport_kind(&self) -> TelegramTransportKind {
        TelegramTransportKind::GrammersV1
    }

    fn capabilities(&self) -> TelegramCapabilities {
        TelegramCapabilities {
            supported: true,
            reason: None,
            supports_bot_dm: false,
            supports_streaming_edits: false,
            supports_confirmation_cards: false,
            supports_miniapps_proxy: false,
            supports_companion_ipc: false,
            supports_client_hooks: false,
            supports_design_lane: false,
        }
    }

    async fn start(&self) -> Result<()> {
        *self.phase.write().await = PollingPhase::Validating;
        match self.restore_vaulted_session().await {
            Ok(Some(_)) => {
                *self.phase.write().await = PollingPhase::Polling;
                *self.last_error.write().await = None;
                Ok(())
            }
            Ok(None) => {
                *self.phase.write().await = PollingPhase::Off;
                Ok(())
            }
            Err(err) => {
                *self.last_error.write().await = Some(err.to_string());
                *self.phase.write().await = PollingPhase::Failed;
                Err(err)
            }
        }
    }

    async fn stop(&self) -> Result<()> {
        *self.phase.write().await = PollingPhase::Off;
        Ok(())
    }

    async fn status(&self) -> TelegramTransportStatus {
        let auth = self.auth_state.read().await.clone();
        let (owner, uname) = match auth {
            GrammersAuthState::Connected {
                user_id, username, ..
            } => (Some(user_id), username),
            _ => (None, None),
        };
        TelegramTransportStatus {
            kind: TelegramTransportKind::GrammersV1,
            phase: *self.phase.read().await,
            paired_owner_chat_id: owner,
            bot_username: uname,
            conflict_409_count_3h: 0,
            last_error: self.last_error.read().await.clone(),
        }
    }

    async fn start_pairing(&self) -> Result<PairingSession> {
        let token = self.start_qr_login().await?;
        Ok(PairingSession {
            code: token.token_id,
            expires_in_secs: 30,
            deep_link: Some(token.qr_url),
        })
    }

    async fn cancel_pairing(&self) -> Result<()> {
        *self.auth_state.write().await = GrammersAuthState::Disconnected;
        Ok(())
    }

    async fn disconnect(&self) -> Result<()> {
        self.log_out().await
    }

    fn subscribe_events(&self) -> broadcast::Receiver<TelegramInboundEvent> {
        self.events_tx.subscribe()
    }

    async fn send_message(&self, req: OutboundMessage) -> Result<SentMessageReceipt> {
        let msg_id = self
            .send_personal_message(req.chat_id, &req.text, req.reply_to_message_id, false)
            .await?;
        Ok(SentMessageReceipt {
            chat_id: req.chat_id,
            message_ids: vec![msg_id],
        })
    }

    async fn edit_message(&self, req: EditMessageRequest) -> Result<()> {
        self.edit_personal_message(req.chat_id, req.message_id, &req.text, false)
            .await
    }

    async fn send_chat_action(&self, _chat_id: i64, _action: ChatAction) -> Result<()> {
        Ok(())
    }

    async fn send_confirmation_card(&self, _card: RemoteConfirmationCard) -> Result<String> {
        Err(TelegramError::UnsupportedInV1(
            "confirmation cards route via BotFatherTransport in hybrid mode".into(),
        ))
    }

    async fn update_confirmation_card(&self, _msg_ref: &str, _outcome: &str) -> Result<()> {
        Err(TelegramError::UnsupportedInV1(
            "confirmation cards route via BotFatherTransport in hybrid mode".into(),
        ))
    }

    async fn execute_action(&self, action: &str, args: Value) -> Result<Value> {
        self.dispatch_action(action, args, false).await
    }

    async fn execute_bridge_verified_action(
        &self,
        action: &str,
        args: Value,
        _proof: BridgePolicyProof,
    ) -> Result<Value> {
        self.dispatch_action(action, args, true).await
    }

    async fn run_self_test(&self, _opts: SelfTestOptions) -> Result<SelfTestReport> {
        let auth = self.auth_state().await;
        let guest_export_empty = self.session_store.export_for_guest_vm().is_empty();
        let blocked_777000 = self
            .read_messages_fenced(SERVICE_NOTIFICATIONS_CHAT_ID, Some(1), None)
            .await
            .is_err();

        let ok = guest_export_empty && blocked_777000;
        let checks = vec![
            format!("auth_state:{auth:?}"),
            format!("guest_vm_export_empty:{guest_export_empty}"),
            format!("immutable_block_777000:{blocked_777000}"),
        ];
        Ok(SelfTestReport {
            ok,
            checks,
            details: None,
        })
    }
}

#[cfg(test)]
mod search_chats_tests {
    use super::*;
    use crate::grammers_mtsender::SimulatedMtprotoDriver;
    use dictator_liberated_platform_common::mock::InMemorySecretVault;

    #[tokio::test]
    async fn search_chats_filtered_matches_and_excludes_blocked_and_777000() {
        let driver = Arc::new(SimulatedMtprotoDriver::new());
        driver
            .push_dialog(MtprotoDialog {
                chat_id: 101,
                title: "Alex Dev".into(),
                username: Some("alex_dev".into()),
                unread_count: 2,
                folder_id: None,
                is_secret_chat: false,
                is_channel: false,
                is_group: false,
                is_user: true,
                is_contact: false,
                is_bot: false,
                chat_type: "user".into(),
                topics: Vec::new(),
            })
            .await;
        driver
            .push_dialog(MtprotoDialog {
                chat_id: 202,
                title: "Blocked Alex".into(),
                username: Some("blocked_alex".into()),
                unread_count: 0,
                folder_id: None,
                is_secret_chat: false,
                is_channel: false,
                is_group: false,
                is_user: true,
                is_contact: false,
                is_bot: false,
                chat_type: "user".into(),
                topics: Vec::new(),
            })
            .await;
        driver
            .push_dialog(MtprotoDialog {
                chat_id: SERVICE_NOTIFICATIONS_CHAT_ID,
                title: "Telegram Alex".into(),
                username: None,
                unread_count: 0,
                folder_id: None,
                is_secret_chat: false,
                is_channel: false,
                is_group: false,
                is_user: true,
                is_contact: false,
                is_bot: false,
                chat_type: "user".into(),
                topics: Vec::new(),
            })
            .await;

        let mut cfg = GrammersConfig::default();
        cfg.blocked_chats.insert("202".into());
        let vault: Arc<dyn SecretVault> = Arc::new(InMemorySecretVault::default());
        let client = GrammersTransport::new(cfg, vault, driver);

        let hits = client.search_chats_filtered("alex", 10, true).await.unwrap();
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].chat_id, 101);
        assert_eq!(hits[0].chat_type, "user");
        assert!(!hits[0].is_contact);

        let by_handle = client.search_chats_filtered("@alex_dev", 10, true).await.unwrap();
        assert_eq!(by_handle.len(), 1);
        assert_eq!(by_handle[0].chat_id, 101);

        // Verify list_dialogs_filtered classifies contact, group, and channel distinctly
        let dialogs = client.list_dialogs_filtered(true).await.unwrap();
        let alice = dialogs.iter().find(|d| d.chat_id == 20_001).unwrap();
        assert_eq!(alice.chat_type, "contact");
        assert!(alice.is_contact);
        let group = dialogs.iter().find(|d| d.chat_id == -100_555_001).unwrap();
        assert_eq!(group.chat_type, "group");
        assert!(!group.is_contact);
        let channel = dialogs.iter().find(|d| d.chat_id == -100_888_002).unwrap();
        assert_eq!(channel.chat_type, "channel");
        assert!(!channel.is_contact);
    }

    #[tokio::test]
    async fn read_messages_preserves_sanitized_sender_and_reply_and_blocks_canonical_group_ids() {
        let driver = Arc::new(SimulatedMtprotoDriver::new());
        driver
            .push_message(MtprotoMessage {
                message_id: 777,
                chat_id: -100_555_001,
                sender_id: 42_001,
                sender_name: Some("  \u{202E}Anton\x07 Dev  ".into()),
                sender_username: Some("@anton_dev".into()),
                outgoing: false,
                text: "Deploying v2 now".into(),
                timestamp_unix: Utc::now().timestamp(),
                reply_to_message_id: Some(770),
                is_group: true,
                is_channel: false,
                chat_title: Some("Engineering Forum".into()),
            })
            .await;

        let cfg = GrammersConfig::default();
        let vault: Arc<dyn SecretVault> = Arc::new(InMemorySecretVault::default());
        let client = GrammersTransport::new(cfg, vault, driver);

        let msgs = client
            .read_messages_fenced(-100_555_001, Some(10), None)
            .await
            .unwrap();
        let m = msgs.iter().find(|m| m.message_id == 777).unwrap();
        assert_eq!(m.sender_name.as_deref(), Some("Anton Dev"));
        assert_eq!(m.sender_username.as_deref(), Some("@anton_dev"));
        assert_eq!(m.reply_to_message_id, Some(770));

        // Canonical supergroup ID (-100...) must be blocked whether configured by -100... or bare positive ID.
        let bare_id = 1_234_567_890_i64;
        let supergroup_id = -1_000_000_000_000 - bare_id;
        let basic_group_id = -bare_id;
        let secrets = BTreeSet::new();

        let blocked_by_canonical = BTreeSet::from([supergroup_id.to_string()]);
        assert!(is_hard_blocked_chat(
            supergroup_id,
            None,
            false,
            &blocked_by_canonical,
            &secrets
        ));
        assert!(is_hard_blocked_chat(
            bare_id,
            None,
            false,
            &blocked_by_canonical,
            &secrets
        ));

        let blocked_by_bare = BTreeSet::from([bare_id.to_string()]);
        assert!(is_hard_blocked_chat(
            supergroup_id,
            None,
            false,
            &blocked_by_bare,
            &secrets
        ));
        assert!(is_hard_blocked_chat(
            basic_group_id,
            None,
            false,
            &blocked_by_bare,
            &secrets
        ));
        assert!(!is_hard_blocked_chat(
            20_001,
            None,
            false,
            &blocked_by_bare,
            &secrets
        ));
    }

    #[tokio::test]
    async fn active_qr_flow_is_not_disrupted_by_stale_poll_or_background_restore() {
        use crate::grammers_mtsender::SimulatedMtprotoDriver;
        use dictator_liberated_platform_common::mock::InMemorySecretVault;

        let vault = Arc::new(InMemorySecretVault::default());
        let driver = Arc::new(SimulatedMtprotoDriver::new());
        let mut cfg = GrammersConfig::default();
        cfg.override_api_id = Some(123_456);
        cfg.override_api_hash = Some(Zeroizing::new("0123456789abcdef0123456789abcdef".into()));
        let transport = GrammersTransport::new(cfg, vault, driver);

        // Start QR login -> QrPending
        let token = transport.start_qr_login().await.unwrap();
        let active_state = transport.auth_state().await;
        assert!(matches!(
            active_state,
            GrammersAuthState::QrPending { ref token_id, .. } if token_id == &token.token_id
        ));

        // 1. Background restore_vaulted_session() must NOT disturb the active QrPending flow.
        let restored = transport.restore_vaulted_session().await.unwrap();
        assert!(restored.is_none());
        assert_eq!(transport.auth_state().await, active_state);

        // 2. A stale poll with an old token_id must NOT reset or disconnect the active QR flow.
        let after_stale = transport
            .poll_qr_login("stale-previous-token-id")
            .await
            .unwrap();
        assert_eq!(after_stale, active_state);
        assert_eq!(transport.auth_state().await, active_state);

        // 3. A stale Expired step for an old token_id must NOT transition to Disconnected.
        let after_stale_exp = transport
            .apply_qr_auth_step("stale-previous-token-id", MtprotoAuthStep::Expired)
            .await
            .unwrap();
        assert_eq!(after_stale_exp, active_state);
        assert_eq!(transport.auth_state().await, active_state);
    }
}

use std::collections::BTreeSet;
use std::path::Path;
use std::sync::Arc;

use chrono::{DateTime, Utc};
use dictator_liberated_platform_common::SecretVault;
use dictator_liberated_telegram::{
    clamp_messages_per_read, BridgePolicyProof, FastPathUnreadSummary, GrammersTransport,
    MtprotoAccountIdentity, MtprotoSessionPayload, PromptInjectionFencedContent, TelegramError,
    TelegramTransport, TelegramTransportKind, VaultSessionStore, MTPROTO_VAULT_SERVICE,
    SERVICE_NOTIFICATIONS_CHAT_ID,
};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use crate::automations::{Automation, AutomationKind, AutomationManager};
use crate::config::{HarnessConfig, RuleDecision, TelegramPolicy};
use crate::error::{CoreError, CoreResult};
use crate::fast_path::{CachedChatDirectory, FastPathRouter};
use crate::injection_guard::{
    fence_untrusted_content, generate_fence_nonce_12hex, PromptInjectionGuard,
};
use crate::journal::ActivityJournal;
use crate::permissions_v2::{
    evaluate_telegram_action, ActionVerdict, SingleWinnerLock, HIGH_RISK_WRITE_ACTIONS,
};
use crate::proxy::HostHttpProxy;

pub const HIGH_RISK_PERSONAL_ACTIONS: [&str; 10] = [
    "edit_personal_message",
    "edit_message",
    "delete_messages",
    "delete_chat",
    "block_user",
    "leave_chat",
    "change_privacy",
    "change_admin",
    "start_live_location",
    "send_personal_file",
];

const BLOCKED_GUEST_EXPORT_PREFIXES: [&str; 6] = [
    "DICTATOR_LIBERATED_TG_API_ID=",
    "DICTATOR_LIBERATED_TG_API_HASH=",
    "MTPROTO_",
    "GRAMMERS_",
    "AUTH_KEY_HEX=",
    "TELEGRAM_SESSION=",
];

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PersonalActionRequest {
    pub action: String,
    pub chat_id: i64,
    pub chat_username: Option<String>,
    pub is_secret_chat: bool,
    pub from_background_hook: bool,
    pub session_key: String,
    pub args: Value,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PersonalWatchTrigger {
    pub automation_id: String,
    pub chat_id: i64,
    pub prompt: String,
    pub fenced_messages: Vec<PromptInjectionFencedContent>,
}

/// Core bridge connecting `GrammersTransport` / `HybridTelegramTransport` to:
/// - Sealed Schema v2 `TelegramPolicy` + `ActivityJournal` audit logging
/// - Immutable hard-blocks (`777000`, Secret Chats, `blocked_chats`)
/// - `PromptInjectionGuard` taint + 12-hex nonce fencing on foreign MTProto reads
/// - Unlocked `FastPathRouter` (unread + directory) and personal-chat `watch` automations
/// - Host-only `SecretVault` storage & guest VM export filtering
pub struct GrammersCoreBridge {
    transport: Arc<dyn TelegramTransport>,
    grammers_transport: Option<Arc<GrammersTransport>>,
    injection_guard: Arc<PromptInjectionGuard>,
    fast_path: Arc<FastPathRouter>,
    journal: Option<Arc<ActivityJournal>>,
    automations: Option<Arc<AutomationManager>>,
    confirmation_lock: Option<Arc<SingleWinnerLock>>,
    secret_chat_ids: BTreeSet<i64>,
}

impl GrammersCoreBridge {
    #[must_use]
    pub fn new(
        transport: Arc<dyn TelegramTransport>,
        injection_guard: Arc<PromptInjectionGuard>,
        fast_path: Arc<FastPathRouter>,
    ) -> Self {
        Self {
            transport,
            grammers_transport: None,
            injection_guard,
            fast_path,
            journal: None,
            automations: None,
            confirmation_lock: None,
            secret_chat_ids: BTreeSet::new(),
        }
    }

    #[must_use]
    pub fn with_grammers_transport(mut self, grammers: Arc<GrammersTransport>) -> Self {
        self.grammers_transport = Some(grammers);
        self
    }

    #[must_use]
    pub fn with_journal(mut self, journal: Arc<ActivityJournal>) -> Self {
        self.journal = Some(journal);
        self
    }

    #[must_use]
    pub fn with_automations(mut self, automations: Arc<AutomationManager>) -> Self {
        self.automations = Some(automations);
        self
    }

    #[must_use]
    pub fn with_confirmation_lock(mut self, lock: Arc<SingleWinnerLock>) -> Self {
        self.confirmation_lock = Some(lock);
        self
    }

    pub fn register_secret_chat_id(&mut self, chat_id: i64) {
        self.secret_chat_ids.insert(chat_id);
    }

    #[must_use]
    pub fn is_grammers_active(&self) -> bool {
        matches!(
            self.transport.transport_kind(),
            TelegramTransportKind::GrammersV1 | TelegramTransportKind::HybridBotFatherAndGrammers
        )
    }

    /// Immutable hard-block filter across `777000`, Secret Chats, and `policy.blocked_chats`
    /// regardless of `full_access` or `per_action_rules`.
    pub async fn assert_chat_accessible(
        &self,
        policy: &TelegramPolicy,
        chat_id: i64,
        chat_username: Option<&str>,
        is_secret_chat: bool,
    ) -> CoreResult<()> {
        let secret = is_secret_chat || self.secret_chat_ids.contains(&chat_id);
        let chat_id_str = chat_id.to_string();
        let username_blocked = chat_username.is_some_and(|u| {
            let clean = u.trim().trim_start_matches('@');
            policy.is_chat_immutably_blocked(clean, false)
                || policy.is_chat_immutably_blocked(&format!("@{clean}"), false)
        });
        if chat_id == SERVICE_NOTIFICATIONS_CHAT_ID
            || policy.is_chat_immutably_blocked(&chat_id_str, secret)
            || username_blocked
        {
            self.audit(
                "grammers.hard_block",
                &format!("blocked immutable target chat_id={chat_id} secret={secret}"),
            )
            .await;
            return Err(CoreError::Security(format!(
                "chat {chat_id} is immutably blocked (777000 / Secret Chat / blocked_chats)"
            )));
        }
        Ok(())
    }

    /// Evaluates sealed Schema v2 policy + Saved Messages rule + confirmation lock,
    /// executes via active transport (clamping read limits), and emits audit log entries.
    pub async fn execute_personal_action(
        &self,
        req: &PersonalActionRequest,
        config: &HarnessConfig,
        policy: &TelegramPolicy,
        confirmation_token: Option<&str>,
        now: DateTime<Utc>,
    ) -> CoreResult<Value> {
        if !self.is_grammers_active() {
            return Err(CoreError::Telegram(TelegramError::UnsupportedInV1(
                "personal Telegram actions require active GrammersV1 or HybridBotFatherAndGrammers transport".into(),
            )));
        }

        // 1. Immutable hard block check BEFORE Full Access or per-action rules
        self.assert_chat_accessible(
            policy,
            req.chat_id,
            req.chat_username.as_deref(),
            req.is_secret_chat,
        )
        .await?;

        // 2. Saved Messages governance (read/search/forward) evaluated once without double-confirming
        let is_saved_msgs = matches!(
            req.action.as_str(),
            "read_saved_messages" | "search_saved_messages" | "forward_saved_messages"
        );
        let mut confirmation_granted = false;
        if is_saved_msgs {
            match policy.saved_messages_rule {
                RuleDecision::Deny => {
                    self.audit("grammers.deny", &format!("action={} rule=Deny", req.action))
                        .await;
                    return Err(CoreError::Security(
                        "Saved Messages access is Denied".into(),
                    ));
                }
                RuleDecision::Confirm if !policy.full_access => {
                    self.require_confirmation(&req.action, confirmation_token, now)
                        .await?;
                    confirmation_granted = true;
                }
                RuleDecision::Allow | RuleDecision::Confirm => {}
            }
        }

        // 3. Schema v2 evaluation
        let chat_id_str = req.chat_id.to_string();
        let verdict = evaluate_telegram_action(
            config,
            policy,
            &req.action,
            &chat_id_str,
            req.is_secret_chat,
            req.from_background_hook,
        );

        let high_risk = HIGH_RISK_PERSONAL_ACTIONS.contains(&req.action.as_str())
            || HIGH_RISK_WRITE_ACTIONS.contains(&req.action.as_str())
            || req.from_background_hook;
        let has_per_chat_always_allow = !req.from_background_hook
            && policy
                .always_allow_rules
                .iter()
                .any(|r| r.action == req.action && r.chat_id.as_deref() == Some(chat_id_str.as_str()));

        match verdict {
            ActionVerdict::Allow => {
                if high_risk && !confirmation_granted && !has_per_chat_always_allow {
                    self.require_confirmation(&req.action, confirmation_token, now)
                        .await?;
                    confirmation_granted = true;
                }
            }
            ActionVerdict::PromptUser => {
                if is_saved_msgs
                    && policy.saved_messages_rule == RuleDecision::Allow
                    && !policy.per_action_rules.contains_key(&req.action)
                    && !high_risk
                {
                    // Governed by saved_messages_rule == Allow when no explicit per-action override exists.
                } else if !confirmation_granted {
                    self.require_confirmation(&req.action, confirmation_token, now)
                        .await?;
                    confirmation_granted = true;
                }
            }
            ActionVerdict::Deny(reason) => {
                self.audit(
                    "grammers.deny",
                    &format!(
                        "action={} chat_id={} reason={reason}",
                        req.action, req.chat_id
                    ),
                )
                .await;
                return Err(CoreError::Security(format!(
                    "Grammers action '{}' denied: {reason}",
                    req.action
                )));
            }
        }

        // 4. Inject clamped read limit and dispatch via execute_bridge_verified_action
        let _ = confirmation_granted;
        let mut args = req.args.clone();
        if let Some(obj) = args.as_object_mut() {
            obj.remove("confirmation_granted");
            obj.entry("chat_id".to_string())
                .or_insert_with(|| json!(req.chat_id));
            if matches!(
                req.action.as_str(),
                "read_messages" | "get_messages" | "search_messages" | "read_saved_messages"
            ) {
                let req_limit = obj.get("limit").and_then(Value::as_u64).map(|n| n as usize);
                let clamped =
                    clamp_messages_per_read(req_limit, Some(policy.max_messages_per_read as usize));
                obj.insert("limit".into(), json!(clamped));
            }
        }

        let result = self
            .transport
            .execute_bridge_verified_action(
                &req.action,
                args,
                BridgePolicyProof::HostPolicyVerified,
            )
            .await?;
        self.audit(
            "grammers.exec",
            &format!("action={} chat_id={} outcome=ok", req.action, req.chat_id),
        )
        .await;
        Ok(result)
    }

    /// Reads foreign personal chat/channel messages, enforces `777000`/Secret/blocked-chat blocks,
    /// clamps `max_messages_per_read`, marks `PromptInjectionGuard` taint, and wraps every
    /// foreign message with a 12-hex nonce fence + fake XML tag defusal.
    #[allow(clippy::too_many_arguments)]
    pub async fn read_foreign_messages(
        &self,
        session_key: &str,
        chat_id: i64,
        chat_username: Option<&str>,
        is_secret_chat: bool,
        requested_limit: Option<usize>,
        query: Option<&str>,
        config: &HarnessConfig,
        policy: &TelegramPolicy,
        now: DateTime<Utc>,
    ) -> CoreResult<Vec<PromptInjectionFencedContent>> {
        let action = if query.is_some() {
            "search_messages"
        } else {
            "read_messages"
        };
        let mut args = json!({
            "chat_id": chat_id,
            "limit": clamp_messages_per_read(requested_limit, Some(policy.max_messages_per_read as usize)),
        });
        if let Some(q) = query {
            args.as_object_mut()
                .expect("object")
                .insert("query".into(), json!(q));
        }
        let req = PersonalActionRequest {
            action: action.to_string(),
            chat_id,
            chat_username: chat_username.map(ToString::to_string),
            is_secret_chat,
            from_background_hook: false,
            session_key: session_key.to_string(),
            args,
        };
        let raw_val = self
            .execute_personal_action(&req, config, policy, None, now)
            .await?;
        let mut items: Vec<PromptInjectionFencedContent> =
            serde_json::from_value(raw_val).unwrap_or_default();

        // Enforce Prompt-Injection Guard taint + core 12-hex nonce fencing on every foreign message
        self.injection_guard
            .mark_private_read(session_key, now)
            .await;
        self.injection_guard
            .mark_outside_read(session_key, now)
            .await;

        for item in &mut items {
            let nonce = generate_fence_nonce_12hex();
            let source_label = format!("grammers_chat_{chat_id}");
            item.tainted = true;
            item.nonce_12hex = nonce.clone();
            item.fenced_text = fence_untrusted_content(&source_label, &item.fenced_text, &nonce);
        }

        self.audit(
            "grammers.fenced_read",
            &format!(
                "session={session_key} chat_id={chat_id} count={} tainted=true",
                items.len()
            ),
        )
        .await;
        Ok(items)
    }

    /// Unlocks `FastPathRouter` directory + unread count lookup when `grammers` is active.
    pub async fn sync_fast_path(
        &self,
        config: &HarnessConfig,
        policy: &TelegramPolicy,
        now: DateTime<Utc>,
    ) -> CoreResult<(CachedChatDirectory, FastPathUnreadSummary)> {
        if !self.is_grammers_active() {
            return Err(CoreError::Telegram(TelegramError::UnsupportedInV1(
                "Fast-Path personal Telegram routing requires active Grammers transport".into(),
            )));
        }
        if !policy.enabled {
            return Err(CoreError::Security("Telegram policy disabled".into()));
        }
        let _ = config;
        let dir = self
            .fast_path
            .refresh_directory_for_policy(self.transport.as_ref(), policy, now)
            .await?;
        let unread_val = self
            .fast_path
            .fetch_unread_overview_for_policy(self.transport.as_ref(), policy)
            .await?;
        let unread: FastPathUnreadSummary = serde_json::from_value(unread_val)?;
        Ok((dir, unread))
    }

    /// Unlocks personal-chat `watch` automations when `grammers` is active, rejecting immutable blocked chats.
    #[allow(clippy::too_many_arguments)]
    pub async fn create_personal_chat_watch(
        &self,
        title: &str,
        prompt: &str,
        chat_id: i64,
        chat_username: Option<&str>,
        is_secret_chat: bool,
        interval_mins: Option<u32>,
        policy: &TelegramPolicy,
        now: DateTime<Utc>,
    ) -> CoreResult<Automation> {
        if !self.is_grammers_active() {
            return Err(CoreError::Telegram(TelegramError::UnsupportedInV1(
                "personal-chat watch automations require active Grammers transport".into(),
            )));
        }
        self.assert_chat_accessible(policy, chat_id, chat_username, is_secret_chat)
            .await?;
        let mgr = self.automations.as_ref().ok_or_else(|| {
            CoreError::Config("AutomationManager not configured on GrammersCoreBridge".into())
        })?;
        mgr.create_watch(
            title,
            prompt,
            &chat_id.to_string(),
            interval_mins,
            None,
            now,
        )
        .await
    }

    /// Polls due personal-chat `watch` automations.
    pub async fn poll_due_personal_watches(
        &self,
        config: &HarnessConfig,
        policy: &TelegramPolicy,
        now: DateTime<Utc>,
    ) -> CoreResult<Vec<PersonalWatchTrigger>> {
        let _ = config;
        if !self.is_grammers_active() || !policy.enabled {
            return Ok(Vec::new());
        }
        let Some(mgr) = &self.automations else {
            return Ok(Vec::new());
        };
        let list = mgr.list().await?;
        let mut triggers = Vec::new();
        for auto in list {
            if auto.paused || now < auto.next_run_at {
                continue;
            }
            if let AutomationKind::Watch {
                watched_chat_id, ..
            } = &auto.kind
            {
                let Ok(chat_id) = watched_chat_id.parse::<i64>() else {
                    continue;
                };
                if self
                    .assert_chat_accessible(policy, chat_id, None, false)
                    .await
                    .is_err()
                {
                    continue;
                }
                let session_key = format!("watch:{chat_id}");
                let msgs = self
                    .read_foreign_messages(
                        &session_key,
                        chat_id,
                        None,
                        false,
                        Some(policy.max_messages_per_read as usize),
                        None,
                        config,
                        policy,
                        now,
                    )
                    .await?;
                triggers.push(PersonalWatchTrigger {
                    automation_id: auto.id,
                    chat_id,
                    prompt: auto.prompt,
                    fenced_messages: msgs,
                });
            }
        }
        Ok(triggers)
    }

    /// Verifies host-only session storage in `SecretVault` without touching disk/VM storage.
    pub async fn restore_vaulted_account(
        vault: Arc<dyn SecretVault>,
    ) -> CoreResult<Option<MtprotoSessionPayload>> {
        let store = VaultSessionStore::new(vault);
        Ok(store.load_session().await?)
    }

    /// Filters all Grammers/MTProto session keys, auth keys, and `DICTATOR_LIBERATED_TG_API_*` credentials
    /// out of any secret bundle before exporting to the guest VM `HostHttpProxy` (`/harness/secrets.env`).
    #[must_use]
    pub fn filter_grammers_secrets_from_guest_exports(raw_exports: &str) -> String {
        raw_exports
            .lines()
            .filter(|line| {
                let trimmed = line.trim();
                let upper = trimmed
                    .strip_prefix("export ")
                    .unwrap_or(trimmed)
                    .trim_start()
                    .to_ascii_uppercase();
                !BLOCKED_GUEST_EXPORT_PREFIXES
                    .iter()
                    .any(|prefix| upper.starts_with(prefix))
                    && !trimmed.contains(MTPROTO_VAULT_SERVICE)
                    && !trimmed.contains("auth_key_hex")
            })
            .collect::<Vec<_>>()
            .join("\n")
    }

    /// Applies Grammers host-only session filtering before updating `HostHttpProxy`.
    pub async fn apply_filtered_guest_secrets(
        proxy: &HostHttpProxy,
        config: &HarnessConfig,
        raw_exports: &str,
    ) {
        let _ = config;
        let filtered = Self::filter_grammers_secrets_from_guest_exports(raw_exports);
        proxy.set_guest_secrets_env(filtered).await;
    }

    /// Verifies no plaintext Grammers session/API-hash artifacts exist anywhere under `VmStorageRoot`
    /// (recursing through `vm/`, `cache/`, and any subdirectories).
    pub fn verify_no_session_leak_in_vm_root(vm_storage_root: &Path) -> CoreResult<()> {
        if !vm_storage_root.exists() {
            return Ok(());
        }
        let mut stack = vec![vm_storage_root.to_path_buf()];
        while let Some(dir) = stack.pop() {
            for entry in std::fs::read_dir(&dir)? {
                let entry = entry?;
                let path = entry.path();
                let name = entry.file_name().to_string_lossy().to_ascii_lowercase();
                if name.contains("grammers")
                    || name.contains("mtproto")
                    || name.contains("auth_key")
                    || name.ends_with(".session")
                    || name.contains("session.bin")
                {
                    return Err(CoreError::Security(format!(
                        "host-only MTProto/Grammers session artifact '{}' must never exist under VmStorageRoot",
                        path.display()
                    )));
                }
                if entry.file_type()?.is_dir() {
                    stack.push(path);
                }
            }
        }
        Ok(())
    }

    async fn require_confirmation(
        &self,
        action: &str,
        confirmation_token: Option<&str>,
        now: DateTime<Utc>,
    ) -> CoreResult<()> {
        let lock = self.confirmation_lock.as_ref().ok_or_else(|| {
            self.record_confirm_required_blocking_hint(action);
            CoreError::Security(format!(
                "action '{action}' requires interactive host/bot confirmation"
            ))
        })?;
        let token = confirmation_token.ok_or_else(|| {
            CoreError::Security(format!("action '{action}' requires confirmation token"))
        })?;
        lock.verify_approved(token, action, now).await?;
        Ok(())
    }

    fn record_confirm_required_blocking_hint(&self, _action: &str) {}

    async fn audit(&self, category: &str, msg: &str) {
        if let Some(j) = &self.journal {
            let _ = j.append(category, msg).await;
        }
    }
}

/// Re-exports `MtprotoAccountIdentity` cleanly for downstream host inspection.
pub type BridgedAccountIdentity = MtprotoAccountIdentity;

use std::collections::{HashMap, VecDeque};

use chrono::{DateTime, Duration, Utc};
use serde::{Deserialize, Serialize};
use tokio::sync::Mutex;

use crate::config::{HarnessConfig, RuleDecision, TelegramPolicy};
use crate::error::{CoreError, CoreResult};

pub const CONFIRMATION_LIFETIME_SECS: i64 = 12 * 3600; // 12 hours
pub const EARLY_HOST_BUFFER_CAP: usize = 256;
pub const EARLY_HOST_BUFFER_TTL_SECS: i64 = 170;
pub const MAX_SINGLE_WINNER_RECORDS: usize = 1024;

pub const HIGH_RISK_WRITE_ACTIONS: [&str; 8] = [
    "delete_messages",
    "delete_chat",
    "edit_message",
    "block_user",
    "leave_chat",
    "change_privacy",
    "change_admin",
    "start_live_location",
];

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum ConfirmChannel {
    DesktopAlert,
    RemoteBot,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum ConfirmOutcome {
    ApproveOnce,
    AlwaysApprove,
    DeclineOnce,
    NeverAllow,
}

impl ConfirmOutcome {
    #[must_use]
    pub fn is_approved(self) -> bool {
        matches!(self, Self::ApproveOnce | Self::AlwaysApprove)
    }
}

/// Enforces the Approval Security Invariant (Section 13.5.4 / Ch. 7):
/// Approve button NEVER binds `Return`/`Enter`; `Escape` ALWAYS declines.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct ApprovalKeyPolicy {
    pub approve_binds_return: bool,
    pub escape_declines: bool,
}

impl Default for ApprovalKeyPolicy {
    fn default() -> Self {
        Self::enforced()
    }
}

impl ApprovalKeyPolicy {
    #[must_use]
    pub const fn enforced() -> Self {
        Self {
            approve_binds_return: false,
            escape_declines: true,
        }
    }

    pub fn validate(&self) -> CoreResult<()> {
        if self.approve_binds_return {
            return Err(CoreError::Security(
                "approval security invariant violated: Return/Enter must NEVER approve".into(),
            ));
        }
        if !self.escape_declines {
            return Err(CoreError::Security(
                "approval security invariant violated: Escape must always decline".into(),
            ));
        }
        Ok(())
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PendingConfirmRecord {
    pub token_hex: String,
    pub action: String,
    pub created_at: DateTime<Utc>,
    pub expires_at: DateTime<Utc>,
    pub winner: Option<(ConfirmChannel, ConfirmOutcome)>,
    pub allow_remote_channel: bool,
}

/// Atomic single-winner lock (`12h` lifetime, `256`-entry `170s` early host buffer)
/// racing desktop alert vs `BotFatherTransport` inline keyboard.
pub struct SingleWinnerLock {
    records: Mutex<HashMap<String, PendingConfirmRecord>>,
    early_host_buffer: Mutex<VecDeque<(String, ConfirmOutcome, DateTime<Utc>)>>,
}

impl Default for SingleWinnerLock {
    fn default() -> Self {
        Self::new()
    }
}

impl SingleWinnerLock {
    #[must_use]
    pub fn new() -> Self {
        Self {
            records: Mutex::new(HashMap::new()),
            early_host_buffer: Mutex::new(VecDeque::with_capacity(EARLY_HOST_BUFFER_CAP)),
        }
    }

    pub async fn register(
        &self,
        token_hex: String,
        action: String,
        _config: &HarnessConfig,
        now: DateTime<Utc>,
    ) -> CoreResult<PendingConfirmRecord> {
        let rec = PendingConfirmRecord {
            token_hex: token_hex.clone(),
            action,
            created_at: now,
            expires_at: now + Duration::seconds(CONFIRMATION_LIFETIME_SECS),
            winner: None,
            allow_remote_channel: true,
        };
        let mut map = self.records.lock().await;
        map.retain(|_, v| now < v.expires_at);
        while map.len() >= MAX_SINGLE_WINNER_RECORDS {
            // Prefer evicting oldest resolved record first, then oldest unresolved record.
            let victim = map
                .iter()
                .filter(|(_, v)| v.winner.is_some())
                .min_by_key(|(_, v)| v.created_at)
                .map(|(k, _)| k.clone())
                .or_else(|| {
                    map.iter()
                        .min_by_key(|(_, v)| v.created_at)
                        .map(|(k, _)| k.clone())
                });
            match victim {
                Some(k) => {
                    map.remove(&k);
                }
                None => break,
            }
        }
        map.insert(token_hex.clone(), rec.clone());

        // Check buffered early host resolution (256 cap, 170s TTL)
        let mut early = self.early_host_buffer.lock().await;
        let cutoff = now - Duration::seconds(EARLY_HOST_BUFFER_TTL_SECS);
        early.retain(|(_, _, ts)| *ts >= cutoff);
        if let Some(pos) = early.iter().position(|(t, _, _)| t == &token_hex) {
            let (_, outcome, _) = early.remove(pos).expect("position valid");
            if let Some(stored) = map.get_mut(&token_hex) {
                stored.winner = Some((ConfirmChannel::DesktopAlert, outcome));
                return Ok(stored.clone());
            }
        }
        Ok(rec)
    }

    /// Buffers an early desktop resolution arriving before remote card registration (`<= 256`, `170s`).
    pub async fn buffer_early_host_resolution(
        &self,
        token_hex: String,
        outcome: ConfirmOutcome,
        now: DateTime<Utc>,
    ) {
        let mut early = self.early_host_buffer.lock().await;
        let cutoff = now - Duration::seconds(EARLY_HOST_BUFFER_TTL_SECS);
        early.retain(|(_, _, ts)| *ts >= cutoff);
        if early.len() >= EARLY_HOST_BUFFER_CAP {
            early.pop_front();
        }
        early.push_back((token_hex, outcome, now));
    }

    /// Atomically claims the winner for `token_hex`; returns `Err` if already claimed, expired,
    /// or if `RemoteBot` tries to resolve when remote confirmations are disabled.
    pub async fn try_claim(
        &self,
        token_hex: &str,
        channel: ConfirmChannel,
        outcome: ConfirmOutcome,
        now: DateTime<Utc>,
    ) -> CoreResult<PendingConfirmRecord> {
        let mut map = self.records.lock().await;
        let rec = map.get_mut(token_hex).ok_or_else(|| {
            CoreError::NotFound(format!("unknown confirmation token '{token_hex}'"))
        })?;

        if now >= rec.expires_at {
            return Err(CoreError::Timeout("confirmation expired (> 12h)".into()));
        }
        if channel == ConfirmChannel::RemoteBot && !rec.allow_remote_channel {
            return Err(CoreError::Security(
                "remote bot confirmation disabled".into(),
            ));
        }
        if let Some((winning_ch, _)) = rec.winner {
            return Err(CoreError::Security(format!(
                "confirmation already claimed by {winning_ch:?}"
            )));
        }
        rec.winner = Some((channel, outcome));
        Ok(rec.clone())
    }

    /// Non-mutating check that `token_hex` exists, has not expired, matches `expected_action`,
    /// and has already been won by an approved outcome (`ApproveOnce` or `AlwaysApprove`).
    pub async fn verify_approved(
        &self,
        token_hex: &str,
        expected_action: &str,
        now: DateTime<Utc>,
    ) -> CoreResult<PendingConfirmRecord> {
        let map = self.records.lock().await;
        let rec = map.get(token_hex).ok_or_else(|| {
            CoreError::NotFound(format!("unknown confirmation token '{token_hex}'"))
        })?;

        if now >= rec.expires_at {
            return Err(CoreError::Timeout("confirmation expired (> 12h)".into()));
        }
        if rec.action != expected_action {
            return Err(CoreError::Security(format!(
                "confirmation token action '{}' does not match '{expected_action}'",
                rec.action
            )));
        }
        match rec.winner {
            Some((_, outcome)) if outcome.is_approved() => Ok(rec.clone()),
            Some((ch, outcome)) => Err(CoreError::Security(format!(
                "confirmation token '{token_hex}' was declined ({ch:?}: {outcome:?})"
            ))),
            None => Err(CoreError::Security(format!(
                "confirmation token '{token_hex}' has not been approved"
            ))),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ActionVerdict {
    Allow,
    PromptUser,
    Deny(&'static str),
}

/// Evaluates a Telegram/messaging action under Schema v2 matrix (Section 7.4).
#[must_use]
pub fn evaluate_telegram_action(
    config: &HarnessConfig,
    policy: &TelegramPolicy,
    action: &str,
    chat_id: &str,
    is_secret_chat: bool,
    from_background_hook: bool,
) -> ActionVerdict {
    if !policy.enabled {
        return ActionVerdict::Deny("messaging actions disabled");
    }
    if policy.is_chat_immutably_blocked(chat_id, is_secret_chat) {
        return ActionVerdict::Deny("chat is immutably blocked (secret/777000/blocked)");
    }

    let _ = config;
    let default_rule = if matches!(
            action,
            "list_dialogs" | "search_chats" | "list_contacts" | "list_group_members"
        ) {
        RuleDecision::Allow
    } else {
        RuleDecision::Confirm
    };
    let base_rule = policy
        .per_action_rules
        .get(action)
        .copied()
        .unwrap_or(default_rule);

    let is_high_risk = HIGH_RISK_WRITE_ACTIONS.contains(&action) || from_background_hook;

    // Explicit per-chat always-allow rule (strictly scoped to this exact chat_id; never global)
    let has_per_chat_always_allow = !from_background_hook
        && policy
            .always_allow_rules
            .iter()
            .any(|r| r.action == action && r.chat_id.as_deref() == Some(chat_id));
    if has_per_chat_always_allow && base_rule != RuleDecision::Deny {
        return ActionVerdict::Allow;
    }

    // High-risk writes & background hooks require confirmation unless explicitly per-chat allowed above
    if is_high_risk {
        return match base_rule {
            RuleDecision::Deny => ActionVerdict::Deny("action rule is Deny"),
            RuleDecision::Confirm | RuleDecision::Allow => ActionVerdict::PromptUser,
        };
    }

    if policy.full_access && base_rule != RuleDecision::Deny {
        return ActionVerdict::Allow;
    }

    match base_rule {
        RuleDecision::Allow => ActionVerdict::Allow,
        RuleDecision::Confirm => ActionVerdict::PromptUser,
        RuleDecision::Deny => ActionVerdict::Deny("action rule is Deny"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::AlwaysAllowRule;

    #[test]
    fn always_allow_is_strictly_per_chat() {
        let cfg = HarnessConfig::default();
        let mut policy = TelegramPolicy::default();
        policy
            .add_always_allow(AlwaysAllowRule {
                action: "leave_chat".into(),
                chat_id: Some("1001".into()),
                title: Some("SHÜM".into()),
            })
            .unwrap();
        // Legacy global rule (chat_id: None) must NOT grant global access
        policy.always_allow_rules.push(AlwaysAllowRule {
            action: "send_message".into(),
            chat_id: None,
            title: None,
        });

        assert_eq!(
            evaluate_telegram_action(&cfg, &policy, "leave_chat", "1001", false, false),
            ActionVerdict::Allow
        );
        assert_eq!(
            evaluate_telegram_action(&cfg, &policy, "leave_chat", "2002", false, false),
            ActionVerdict::PromptUser
        );
        assert_eq!(
            evaluate_telegram_action(&cfg, &policy, "send_message", "2002", false, false),
            ActionVerdict::PromptUser
        );
        // Background hooks still never auto-allow
        assert_eq!(
            evaluate_telegram_action(&cfg, &policy, "leave_chat", "1001", false, true),
            ActionVerdict::PromptUser
        );
    }

    #[tokio::test]
    async fn single_winner_lock_caps_records_within_12h_ttl() {
        let lock = SingleWinnerLock::new();
        let cfg = HarnessConfig::default();
        let base = Utc::now();
        for i in 0..(MAX_SINGLE_WINNER_RECORDS + 32) {
            lock.register(
                format!("tok-{i}"),
                "send_message".into(),
                &cfg,
                base + Duration::seconds(i as i64),
            )
            .await
            .unwrap();
        }
        assert_eq!(lock.records.lock().await.len(), MAX_SINGLE_WINNER_RECORDS);
    }
}

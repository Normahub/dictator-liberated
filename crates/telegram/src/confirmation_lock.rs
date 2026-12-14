use std::collections::{HashMap, VecDeque};
use std::sync::Arc;

use chrono::{DateTime, Duration, Utc};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use tokio::sync::{Mutex, Notify};

use crate::markdown_split::format_blockquote;
use crate::{RemoteConfirmationCard, Result, TelegramError};

pub const CONFIRMATION_LIFETIME_SECS: i64 = 12 * 3600; // 12 hours
pub const CONFIRMATION_DEFAULT_POLL_SECS: u64 = 170;
pub const EARLY_HOST_BUFFER_CAP: usize = 256;
pub const EARLY_HOST_BUFFER_TTL_SECS: i64 = 170;
pub const CONFIRM_TOKEN_HEX_LEN: usize = 32;
pub const MAX_CONFIRM_BODY_CHARS: usize = 3_000;
pub const EXPANDABLE_CONFIRM_BODY_CHARS: usize = 600;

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

    #[must_use]
    pub fn label(self) -> &'static str {
        match self {
            Self::ApproveOnce => "Approved",
            Self::AlwaysApprove => "Always Approved",
            Self::DeclineOnce => "Declined",
            Self::NeverAllow => "Never Allowed",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ConfirmationRecord {
    pub token_hex: String,
    pub action: String,
    pub msg_ref: Option<String>,
    pub created_at: DateTime<Utc>,
    pub expires_at: DateTime<Utc>,
    pub winner: Option<(ConfirmChannel, ConfirmOutcome)>,
    pub allow_remote_channel: bool,
}

/// Generates a 32-hex-char CSPRNG callback token (128 bits).
pub fn generate_callback_token_hex() -> Result<String> {
    let mut bytes = [0u8; 16];
    getrandom::getrandom(&mut bytes)
        .map_err(|e| TelegramError::Other(format!("OS CSPRNG failure: {e}")))?;
    Ok(hex::encode(bytes))
}

#[must_use]
pub fn is_valid_callback_token_hex(token: &str) -> bool {
    token.len() == CONFIRM_TOKEN_HEX_LEN
        && token
            .bytes()
            .all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

/// Formats callback data (`confirm:<32-hex>:approve` / `confirm:<32-hex>:decline`).
#[must_use]
pub fn format_callback_data(token_hex: &str, approve: bool) -> String {
    let verdict = if approve { "approve" } else { "decline" };
    format!("confirm:{token_hex}:{verdict}")
}

/// Parses callback data from an inline confirmation button.
#[must_use]
pub fn parse_callback_data(data: &str) -> Option<(String, ConfirmOutcome)> {
    let mut parts = data.split(':');
    let prefix = parts.next()?;
    let token_hex = parts.next()?;
    let verdict = parts.next()?;
    if parts.next().is_some() || prefix != "confirm" || !is_valid_callback_token_hex(token_hex) {
        return None;
    }
    let outcome = match verdict {
        "approve" => ConfirmOutcome::ApproveOnce,
        "always" => ConfirmOutcome::AlwaysApprove,
        "decline" => ConfirmOutcome::DeclineOnce,
        "never" => ConfirmOutcome::NeverAllow,
        _ => return None,
    };
    Some((token_hex.to_string(), outcome))
}

/// Builds the Telegram Bot API `reply_markup` JSON for a bidirectional confirmation card.
#[must_use]
pub fn build_confirmation_keyboard(card: &RemoteConfirmationCard) -> Value {
    let approve_cb = format_callback_data(&card.callback_token_hex, true);
    let decline_cb = format_callback_data(&card.callback_token_hex, false);
    let approve_text = if card.approve_label.trim().is_empty() {
        "Approve"
    } else {
        card.approve_label.trim()
    };
    let decline_text = if card.decline_label.trim().is_empty() {
        "Decline"
    } else {
        card.decline_label.trim()
    };

    json!({
        "inline_keyboard": [[
            { "text": approve_text, "callback_data": approve_cb },
            { "text": decline_text, "callback_data": decline_cb }
        ]]
    })
}

/// Formats confirmation card message text (`<= 3,000` chars body, expandable blockquote if `> 600` chars).
#[must_use]
pub fn format_confirmation_card_text(title: &str, body: &str) -> String {
    let clean_title = title.trim();
    let truncated_body: String = body.chars().take(MAX_CONFIRM_BODY_CHARS).collect();
    let formatted_body = if truncated_body.chars().count() > EXPANDABLE_CONFIRM_BODY_CHARS {
        let lines: Vec<&str> = truncated_body.lines().collect();
        if lines.is_empty() {
            String::new()
        } else {
            let mut out = String::new();
            for (idx, line) in lines.iter().enumerate() {
                if idx == 0 {
                    out.push_str("**>");
                } else {
                    out.push('>');
                }
                out.push_str(line);
                if idx + 1 < lines.len() {
                    out.push('\n');
                }
            }
            out.push_str("||");
            out
        }
    } else {
        format_blockquote(&truncated_body)
    };
    if clean_title.is_empty() {
        formatted_body
    } else if formatted_body.is_empty() {
        format!("*{clean_title}*")
    } else {
        format!("*{clean_title}*\n\n{formatted_body}")
    }
}

/// Atomic single-winner lock (`12h` lifetime, `256`-entry `170s` early host resolution buffer)
/// racing desktop alert vs `BotFatherTransport` inline keyboard.
pub struct SingleWinnerLock {
    records: Mutex<HashMap<String, ConfirmationRecord>>,
    early_host_buffer: Mutex<VecDeque<(String, ConfirmOutcome, DateTime<Utc>)>>,
    waiters: Mutex<HashMap<String, Arc<Notify>>>,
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
            waiters: Mutex::new(HashMap::new()),
        }
    }

    pub async fn register(
        &self,
        token_hex: String,
        action: String,
        allow_remote_channel: bool,
        now: DateTime<Utc>,
    ) -> Result<ConfirmationRecord> {
        if !is_valid_callback_token_hex(&token_hex) {
            return Err(TelegramError::Other(
                "confirmation callback token must be 32 lowercase hex digits".into(),
            ));
        }
        let rec = ConfirmationRecord {
            token_hex: token_hex.clone(),
            action,
            msg_ref: None,
            created_at: now,
            expires_at: now + Duration::seconds(CONFIRMATION_LIFETIME_SECS),
            winner: None,
            allow_remote_channel,
        };
        let mut map = self.records.lock().await;
        map.retain(|_, v| now < v.expires_at);
        {
            let mut waiters = self.waiters.lock().await;
            waiters.retain(|k, _| map.get(k).is_some_and(|r| r.winner.is_none()));
        }
        map.insert(token_hex.clone(), rec.clone());

        let mut early = self.early_host_buffer.lock().await;
        let cutoff = now - Duration::seconds(EARLY_HOST_BUFFER_TTL_SECS);
        early.retain(|(_, _, ts)| *ts >= cutoff);
        if let Some(pos) = early.iter().position(|(t, _, _)| t == &token_hex) {
            let (_, outcome, _) = early.remove(pos).expect("valid index");
            if let Some(stored) = map.get_mut(&token_hex) {
                stored.winner = Some((ConfirmChannel::DesktopAlert, outcome));
                let out = stored.clone();
                drop(early);
                drop(map);
                self.notify_token(&token_hex).await;
                return Ok(out);
            }
        }
        Ok(rec)
    }

    pub async fn attach_msg_ref(&self, token_hex: &str, msg_ref: String) {
        let mut map = self.records.lock().await;
        if let Some(rec) = map.get_mut(token_hex) {
            rec.msg_ref = Some(msg_ref);
        }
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

    /// Atomically claims the winner for `token_hex`.
    /// Returns `Err` if unknown, expired (`>= 12h`), already claimed, or if `RemoteBot` attempts
    /// resolution while remote confirmations are disabled.
    pub async fn try_claim(
        &self,
        token_hex: &str,
        channel: ConfirmChannel,
        outcome: ConfirmOutcome,
        now: DateTime<Utc>,
    ) -> Result<ConfirmationRecord> {
        let claimed = {
            let mut map = self.records.lock().await;
            let rec = map.get_mut(token_hex).ok_or_else(|| {
                TelegramError::Other(format!("unknown confirmation token '{token_hex}'"))
            })?;
            if now >= rec.expires_at {
                return Err(TelegramError::Other(
                    "confirmation expired (> 12h lifetime)".into(),
                ));
            }
            if channel == ConfirmChannel::RemoteBot && !rec.allow_remote_channel {
                return Err(TelegramError::Conflict(
                    "remote bot confirmation disabled".into(),
                ));
            }
            if let Some((winner_ch, _)) = rec.winner {
                return Err(TelegramError::Conflict(format!(
                    "confirmation already claimed by {winner_ch:?}"
                )));
            }
            rec.winner = Some((channel, outcome));
            rec.clone()
        };
        self.notify_token(token_hex).await;
        Ok(claimed)
    }

    pub async fn get_record(&self, token_hex: &str) -> Option<ConfirmationRecord> {
        let map = self.records.lock().await;
        map.get(token_hex).cloned()
    }

    pub async fn find_by_msg_ref(&self, msg_ref: &str) -> Option<ConfirmationRecord> {
        let map = self.records.lock().await;
        map.values()
            .find(|r| r.msg_ref.as_deref() == Some(msg_ref))
            .cloned()
    }

    /// Verifies and atomically consumes a single-use approved `SingleWinnerLock` token
    /// for one of `expected_actions`.
    pub async fn consume_approved(
        &self,
        token_hex: &str,
        expected_actions: &[&str],
        now: DateTime<Utc>,
    ) -> Result<ConfirmationRecord> {
        let mut map = self.records.lock().await;
        let rec = map.get(token_hex).ok_or_else(|| {
            TelegramError::Conflict(format!(
                "unknown or consumed confirmation token '{token_hex}'"
            ))
        })?;
        if now >= rec.expires_at {
            let expired = map.remove(token_hex);
            drop(map);
            let _ = expired;
            self.waiters.lock().await.remove(token_hex);
            return Err(TelegramError::Conflict(
                "confirmation token expired (> 12h lifetime)".into(),
            ));
        }
        if !expected_actions.iter().any(|a| *a == rec.action) {
            return Err(TelegramError::Conflict(format!(
                "confirmation token action mismatch (expected one of {expected_actions:?}, got '{}')",
                rec.action
            )));
        }
        let Some((_, outcome)) = rec.winner else {
            return Err(TelegramError::Conflict(
                "confirmation token has not been approved yet".into(),
            ));
        };
        if !outcome.is_approved() {
            return Err(TelegramError::Conflict(format!(
                "confirmation token was declined ({outcome:?})"
            )));
        }
        let consumed = map.remove(token_hex).expect("checked present");
        drop(map);
        self.waiters.lock().await.remove(token_hex);
        Ok(consumed)
    }

    /// Drains all unsettled confirmation records (used when BotFather token is changed/removed).
    pub async fn drain_unsettled(&self) -> Vec<ConfirmationRecord> {
        let mut map = self.records.lock().await;
        let unsettled: Vec<ConfirmationRecord> = map
            .values()
            .filter(|r| r.winner.is_none())
            .cloned()
            .collect();
        map.clear();
        drop(map);
        self.early_host_buffer.lock().await.clear();
        let mut waiters = self.waiters.lock().await;
        for (_, n) in waiters.drain() {
            n.notify_waiters();
        }
        unsettled
    }

    async fn notify_token(&self, token_hex: &str) {
        let notify = {
            let mut waiters = self.waiters.lock().await;
            waiters.remove(token_hex)
        };
        if let Some(n) = notify {
            n.notify_waiters();
        }
    }

    /// Waits up to `timeout` for a winner to be recorded on `token_hex`.
    /// Registers the `Notified` future while holding `records` lock to prevent lost wakeups.
    pub async fn wait_for_winner(
        &self,
        token_hex: &str,
        timeout: std::time::Duration,
    ) -> Option<(ConfirmChannel, ConfirmOutcome)> {
        let notify = {
            let map = self.records.lock().await;
            if let Some(rec) = map.get(token_hex) {
                if rec.winner.is_some() {
                    return rec.winner;
                }
            }
            let mut waiters = self.waiters.lock().await;
            waiters
                .entry(token_hex.to_string())
                .or_insert_with(|| Arc::new(Notify::new()))
                .clone()
        };

        // Register waiter under records lock via `enable()` BEFORE dropping lock.
        let notified = notify.notified();
        tokio::pin!(notified);
        {
            let map = self.records.lock().await;
            if let Some(winner) = map.get(token_hex).and_then(|rec| rec.winner) {
                drop(map);
                self.waiters.lock().await.remove(token_hex);
                return Some(winner);
            }
            notified.as_mut().enable();
        }

        let _ = tokio::time::timeout(timeout, notified).await;
        let res = self.get_record(token_hex).await.and_then(|r| r.winner);
        if res.is_some() {
            self.waiters.lock().await.remove(token_hex);
        }
        res
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn single_winner_lock_12h_race_and_early_host_buffer() {
        let lock = Arc::new(SingleWinnerLock::new());
        let token = generate_callback_token_hex().unwrap();
        assert!(is_valid_callback_token_hex(&token));

        let now = Utc::now();
        lock.register(token.clone(), "send_email".into(), true, now)
            .await
            .unwrap();

        // Race DesktopAlert vs RemoteBot concurrently
        let l1 = lock.clone();
        let t1 = token.clone();
        let h1 = tokio::spawn(async move {
            l1.try_claim(
                &t1,
                ConfirmChannel::DesktopAlert,
                ConfirmOutcome::ApproveOnce,
                now + Duration::seconds(1),
            )
            .await
        });

        let l2 = lock.clone();
        let t2 = token.clone();
        let h2 = tokio::spawn(async move {
            l2.try_claim(
                &t2,
                ConfirmChannel::RemoteBot,
                ConfirmOutcome::DeclineOnce,
                now + Duration::seconds(1),
            )
            .await
        });

        let (r1, r2) = tokio::join!(h1, h2);
        let r1 = r1.unwrap();
        let r2 = r2.unwrap();
        // Exactly one winner succeeds, the other gets Conflict.
        assert!(r1.is_ok() ^ r2.is_ok());

        // Expiration after 12 hours
        let token2 = generate_callback_token_hex().unwrap();
        lock.register(token2.clone(), "write_file".into(), true, now)
            .await
            .unwrap();
        let expired = lock
            .try_claim(
                &token2,
                ConfirmChannel::RemoteBot,
                ConfirmOutcome::ApproveOnce,
                now + Duration::seconds(CONFIRMATION_LIFETIME_SECS),
            )
            .await;
        assert!(expired.is_err());

        // Early host resolution buffer
        let token3 = generate_callback_token_hex().unwrap();
        lock.buffer_early_host_resolution(token3.clone(), ConfirmOutcome::DeclineOnce, now)
            .await;
        let rec3 = lock
            .register(
                token3,
                "delete_file".into(),
                true,
                now + Duration::seconds(5),
            )
            .await
            .unwrap();
        assert_eq!(
            rec3.winner,
            Some((ConfirmChannel::DesktopAlert, ConfirmOutcome::DeclineOnce))
        );
    }
}

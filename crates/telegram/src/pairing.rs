use std::collections::{HashMap, VecDeque};

use chrono::{DateTime, Duration, Utc};
use serde::{Deserialize, Serialize};
use subtle::ConstantTimeEq;

use crate::{PairingSession, Result, TelegramError};

pub const PAIRING_ALPHABET: &[u8; 32] = b"23456789ABCDEFGHJKLMNPQRSTUVWXYZ";
pub const PAIRING_CODE_CHARS: usize = 8;
pub const PAIRING_TTL_SECS: i64 = 600;
pub const PAIRING_SENDER_WINDOW_SECS: i64 = 600;
pub const PAIRING_MAX_FAILURES_PER_SENDER: usize = 5;
pub const PAIRING_MAX_TOTAL_FAILURES_BURN: usize = 20;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ActivePairingCode {
    pub raw_code: String,
    pub formatted_code: String,
    pub created_at: DateTime<Utc>,
    pub expires_at: DateTime<Utc>,
    pub total_failures: usize,
    pub burned: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PairingAttemptOutcome {
    Paired,
    NoActiveCode,
    Expired,
    MalformedIgnored,
    SenderLockedOut,
    WrongCode { remaining_before_burn: usize },
    CodeBurned,
}

/// Manages 8-character CSPRNG BotFather pairing codes with constant-time comparison,
/// per-sender 5/10m lockout, and 20-total-failure immediate code burn.
#[derive(Debug, Default)]
pub struct PairingManager {
    active: Option<ActivePairingCode>,
    sender_failures: HashMap<i64, VecDeque<DateTime<Utc>>>,
}

impl PairingManager {
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Generates an 8-char CSPRNG code over `PAIRING_ALPHABET` using OS CSPRNG rejection sampling.
    pub fn generate_code_raw() -> Result<String> {
        let mut out = String::with_capacity(PAIRING_CODE_CHARS);
        let mut buf = [0u8; 32];
        // Rejection sampling: 256 is divisible by 32, so < 256 is unbiased;
        // we still draw byte-by-byte through explicit modulo rejection < 224 to be doubly conservative.
        while out.len() < PAIRING_CODE_CHARS {
            getrandom::getrandom(&mut buf)
                .map_err(|e| TelegramError::Other(format!("OS CSPRNG failure: {e}")))?;
            for &byte in &buf {
                if byte < 224 {
                    let idx = (byte % 32) as usize;
                    out.push(PAIRING_ALPHABET[idx] as char);
                    if out.len() == PAIRING_CODE_CHARS {
                        break;
                    }
                }
            }
        }
        Ok(out)
    }

    #[must_use]
    pub fn format_code(raw: &str) -> String {
        if raw.len() == PAIRING_CODE_CHARS {
            format!("{}-{}", &raw[..4], &raw[4..])
        } else {
            raw.to_string()
        }
    }

    /// Starts (or regenerates) a fresh pairing session valid for 600s, clearing burn/failure state for the new code.
    pub fn start_session(
        &mut self,
        bot_username: Option<&str>,
        now: DateTime<Utc>,
    ) -> Result<PairingSession> {
        let raw_code = Self::generate_code_raw()?;
        let formatted_code = Self::format_code(&raw_code);
        self.active = Some(ActivePairingCode {
            raw_code: raw_code.clone(),
            formatted_code: formatted_code.clone(),
            created_at: now,
            expires_at: now + Duration::seconds(PAIRING_TTL_SECS),
            total_failures: 0,
            burned: false,
        });

        let deep_link = bot_username
            .map(|u| u.trim_start_matches('@'))
            .filter(|u| !u.is_empty())
            .map(|u| format!("https://t.me/{u}?start={formatted_code}"));

        Ok(PairingSession {
            code: formatted_code,
            expires_in_secs: PAIRING_TTL_SECS as u64,
            deep_link,
        })
    }

    pub fn cancel(&mut self) {
        self.active = None;
    }

    /// Clears active pairing session and per-sender rate-limit state (used on token change/removal).
    pub fn reset_all(&mut self) {
        self.active = None;
        self.sender_failures.clear();
    }

    #[must_use]
    pub fn active_session(&self, now: DateTime<Utc>) -> Option<&ActivePairingCode> {
        self.active
            .as_ref()
            .filter(|c| !c.burned && now < c.expires_at)
    }

    /// Parses `/start <CODE>` or `/pair <CODE>` (handling optional `@bot_username` suffix).
    #[must_use]
    pub fn extract_candidate_from_command(text: &str) -> Option<&str> {
        let trimmed = text.trim();
        let mut parts = trimmed.splitn(2, char::is_whitespace);
        let cmd = parts.next()?;
        let rest = parts.next()?.trim();
        let base_cmd = cmd.split('@').next()?.to_ascii_lowercase();
        if base_cmd == "/start" || base_cmd == "/pair" {
            if rest.is_empty() {
                None
            } else {
                Some(rest)
            }
        } else {
            None
        }
    }

    /// Parses `/start <CODE>`, `/pair <CODE>`, or a bare 8-char pairing code (with or without hyphen).
    #[must_use]
    pub fn extract_candidate_from_message(text: &str) -> Option<&str> {
        if let Some(candidate) = Self::extract_candidate_from_command(text) {
            return Some(candidate);
        }
        let trimmed = text.trim();
        if Self::normalize_candidate(trimmed).is_some() {
            Some(trimmed)
        } else {
            None
        }
    }

    /// Normalizes a candidate pairing code: strips spaces/hyphens, uppercases UTF-8/ASCII,
    /// and returns `Some(8-byte normalized string)` only if length is 8 and all characters
    /// belong to the 32-char unambiguous alphabet. Malformed input returns `None`.
    #[must_use]
    pub fn normalize_candidate(candidate: &str) -> Option<String> {
        let stripped: String = candidate
            .trim()
            .chars()
            .filter(|c| !c.is_whitespace() && *c != '-')
            .map(|c| c.to_ascii_uppercase())
            .collect();
        if stripped.len() != PAIRING_CODE_CHARS || !stripped.is_ascii() {
            return None;
        }
        if stripped
            .as_bytes()
            .iter()
            .all(|b| PAIRING_ALPHABET.contains(b))
        {
            Some(stripped)
        } else {
            None
        }
    }

    fn prune_sender_window(&mut self, sender_id: i64, now: DateTime<Utc>) {
        let cutoff = now - Duration::seconds(PAIRING_SENDER_WINDOW_SECS);
        if let Some(q) = self.sender_failures.get_mut(&sender_id) {
            while let Some(front) = q.front() {
                if *front < cutoff {
                    q.pop_front();
                } else {
                    break;
                }
            }
            if q.is_empty() {
                self.sender_failures.remove(&sender_id);
            }
        }
    }

    #[must_use]
    pub fn is_sender_locked_out(&mut self, sender_id: i64, now: DateTime<Utc>) -> bool {
        self.prune_sender_window(sender_id, now);
        self.sender_failures
            .get(&sender_id)
            .is_some_and(|q| q.len() >= PAIRING_MAX_FAILURES_PER_SENDER)
    }

    /// Verifies a pairing attempt from `sender_id` with constant-time comparison.
    ///
    /// - Malformed length/characters fail silently without incrementing counters.
    /// - >= 5 failures per sender within 10 minutes locks out that sender.
    /// - >= 20 total failures across all senders immediately burns the active code.
    pub fn verify_attempt(
        &mut self,
        sender_id: i64,
        candidate: &str,
        now: DateTime<Utc>,
    ) -> PairingAttemptOutcome {
        let Some(active_snapshot) = self.active.as_ref().cloned() else {
            return PairingAttemptOutcome::NoActiveCode;
        };
        if active_snapshot.burned {
            return PairingAttemptOutcome::CodeBurned;
        }
        if now >= active_snapshot.expires_at {
            self.active = None;
            return PairingAttemptOutcome::Expired;
        }

        // Malformed lengths/characters fail silently without incrementing counters.
        let Some(normalized) = Self::normalize_candidate(candidate) else {
            return PairingAttemptOutcome::MalformedIgnored;
        };

        // Check per-sender 10m lockout window.
        if self.is_sender_locked_out(sender_id, now) {
            return PairingAttemptOutcome::SenderLockedOut;
        }

        // Constant-time UTF-8 byte comparison against active 8-char code.
        let matched: bool = normalized
            .as_bytes()
            .ct_eq(active_snapshot.raw_code.as_bytes())
            .into();

        if matched {
            self.active = None;
            self.sender_failures.remove(&sender_id);
            return PairingAttemptOutcome::Paired;
        }

        // Record failure for sender and global code burn budget.
        self.sender_failures
            .entry(sender_id)
            .or_default()
            .push_back(now);
        let sender_locked = self.is_sender_locked_out(sender_id, now);

        if let Some(active_mut) = self.active.as_mut() {
            active_mut.total_failures = active_mut.total_failures.saturating_add(1);
            if active_mut.total_failures >= PAIRING_MAX_TOTAL_FAILURES_BURN {
                active_mut.burned = true;
                return PairingAttemptOutcome::CodeBurned;
            }
            if sender_locked {
                return PairingAttemptOutcome::SenderLockedOut;
            }
            return PairingAttemptOutcome::WrongCode {
                remaining_before_burn: PAIRING_MAX_TOTAL_FAILURES_BURN - active_mut.total_failures,
            };
        }

        PairingAttemptOutcome::NoActiveCode
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn generates_valid_8_char_unambiguous_code() {
        let mut mgr = PairingManager::new();
        let now = Utc::now();
        let session = mgr.start_session(Some("dictator_liberated_test_bot"), now).unwrap();
        assert_eq!(session.expires_in_secs, 600);
        assert_eq!(session.code.len(), 9);
        assert_eq!(session.code.as_bytes()[4], b'-');
        let raw: String = session.code.chars().filter(|c| *c != '-').collect();
        assert_eq!(raw.len(), 8);
        assert!(raw.as_bytes().iter().all(|b| PAIRING_ALPHABET.contains(b)));
        assert!(!raw.contains(['I', 'O', '0', '1']));
        assert_eq!(
            session.deep_link.as_deref(),
            Some(format!("https://t.me/dictator_liberated_test_bot?start={}", session.code).as_str())
        );
    }

    #[test]
    fn malformed_inputs_do_not_increment_failure_counters() {
        let mut mgr = PairingManager::new();
        let now = Utc::now();
        let _ = mgr.start_session(None, now).unwrap();

        for bad in ["", "ABC", "1234567890", "IIII-OOOO", "2345-678!"] {
            assert_eq!(
                mgr.verify_attempt(100, bad, now),
                PairingAttemptOutcome::MalformedIgnored
            );
        }
        assert_eq!(mgr.active_session(now).unwrap().total_failures, 0);
        assert!(!mgr.is_sender_locked_out(100, now));
    }

    #[test]
    fn five_failures_per_sender_locks_out_and_twenty_total_burns_code() {
        let mut mgr = PairingManager::new();
        let now = Utc::now();
        let session = mgr.start_session(None, now).unwrap();
        let wrong = if session.code == "2345-6789" {
            "9876-5432"
        } else {
            "2345-6789"
        };

        // Sender 1 fails 5 times -> locked out on 5th
        for i in 0..4 {
            assert!(matches!(
                mgr.verify_attempt(1, wrong, now + Duration::seconds(i)),
                PairingAttemptOutcome::WrongCode { .. }
            ));
        }
        assert_eq!(
            mgr.verify_attempt(1, wrong, now + Duration::seconds(5)),
            PairingAttemptOutcome::SenderLockedOut
        );
        // Even correct code is rejected while sender 1 is locked out within 10m
        assert_eq!(
            mgr.verify_attempt(1, &session.code, now + Duration::seconds(10)),
            PairingAttemptOutcome::SenderLockedOut
        );

        // Senders 2..=4 each fail 5 times (total = 5 + 15 = 20 -> burns on 20th)
        for sender in 2..=4 {
            for attempt in 0..5 {
                let res = mgr.verify_attempt(sender, wrong, now + Duration::seconds(20 + attempt));
                if sender == 4 && attempt == 4 {
                    assert_eq!(res, PairingAttemptOutcome::CodeBurned);
                } else if attempt == 4 {
                    assert_eq!(res, PairingAttemptOutcome::SenderLockedOut);
                } else {
                    assert!(matches!(res, PairingAttemptOutcome::WrongCode { .. }));
                }
            }
        }

        // Now even a fresh sender with the right code sees CodeBurned
        assert_eq!(
            mgr.verify_attempt(999, &session.code, now + Duration::seconds(30)),
            PairingAttemptOutcome::CodeBurned
        );
    }

    #[test]
    fn ttl_expires_at_600_seconds() {
        let mut mgr = PairingManager::new();
        let now = Utc::now();
        let session = mgr.start_session(None, now).unwrap();
        assert_eq!(
            mgr.verify_attempt(42, &session.code, now + Duration::seconds(600)),
            PairingAttemptOutcome::Expired
        );
    }

    #[test]
    fn extract_candidate_from_message_accepts_commands_and_bare_codes() {
        assert_eq!(
            PairingManager::extract_candidate_from_message("/pair 64NT-93C6"),
            Some("64NT-93C6")
        );
        assert_eq!(
            PairingManager::extract_candidate_from_message("/start 64NT-93C6"),
            Some("64NT-93C6")
        );
        assert_eq!(
            PairingManager::extract_candidate_from_message("64NT-93C6"),
            Some("64NT-93C6")
        );
        assert_eq!(
            PairingManager::extract_candidate_from_message("64NT93C6"),
            Some("64NT93C6")
        );
        assert_eq!(
            PairingManager::extract_candidate_from_message("hello"),
            None
        );
    }
}

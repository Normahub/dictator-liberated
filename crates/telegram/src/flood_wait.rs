use std::collections::HashMap;
use std::future::Future;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::LazyLock;
use std::time::Duration;

use chrono::{DateTime, Duration as ChronoDuration, Utc};
use regex::Regex;
use tokio::sync::Mutex;

use crate::{Result, TelegramError};

pub const MIN_FLOOD_WAIT_SECS: u64 = 1;
pub const MAX_FLOOD_WAIT_SECS: u64 = 86_400; // 24 hours
pub const MAX_FLOOD_BACKOFF_EXTRA_SECS: u64 = 60;

static FLOOD_WAIT_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)FLOOD_(?:PREMIUM_)?WAIT_(\d+)|SlowModeWait\((\d+)\)")
        .expect("valid flood wait regex")
});

/// Parses `FLOOD_WAIT_<secs>` (or `FLOOD_PREMIUM_WAIT_<secs>` / `SlowModeWait(<secs>)`) from an RPC error.
#[must_use]
pub fn parse_flood_wait_secs(error_text: &str) -> Option<u64> {
    let caps = FLOOD_WAIT_RE.captures(error_text)?;
    let digits = caps.get(1).or_else(|| caps.get(2))?.as_str();
    let secs = digits.parse::<u64>().ok()?;
    Some(secs.clamp(MIN_FLOOD_WAIT_SECS, MAX_FLOOD_WAIT_SECS))
}

#[derive(Debug, Clone)]
struct FloodEntry {
    blocked_until: DateTime<Utc>,
    consecutive_hits: u32,
    last_wait_secs: u64,
    epoch: u64,
}

/// Coordinates Telegram MTProto `FLOOD_WAIT_<secs>` deadlines and bounded exponential backoff
/// to guarantee callers never tight-loop retry.
#[derive(Debug, Default)]
pub struct FloodWaitController {
    methods: Mutex<HashMap<String, FloodEntry>>,
    global_blocked_until: Mutex<Option<DateTime<Utc>>>,
    next_epoch: AtomicU64,
}

impl FloodWaitController {
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Computes wait duration honoring `retry_after_secs` plus bounded exponential extra backoff
    /// on repeated consecutive hits (`0s` on first hit, then `1s`, `2s`, `4s`... up to `60s`).
    #[must_use]
    pub fn compute_wait_secs(retry_after_secs: u64, consecutive_hits: u32) -> u64 {
        let base = retry_after_secs.clamp(MIN_FLOOD_WAIT_SECS, MAX_FLOOD_WAIT_SECS);
        let extra = if consecutive_hits <= 1 {
            0
        } else {
            let exp = (consecutive_hits - 2).min(6);
            (1u64 << exp).min(MAX_FLOOD_BACKOFF_EXTRA_SECS)
        };
        base.saturating_add(extra).min(MAX_FLOOD_WAIT_SECS)
    }

    pub async fn current_epoch(&self, method: &str) -> u64 {
        self.methods.lock().await.get(method).map_or(0, |e| e.epoch)
    }

    /// Records a flood wait hit for `method`, updating its deadline and returning the wait duration.
    pub async fn record_flood_wait(
        &self,
        method: &str,
        retry_after_secs: u64,
        now: DateTime<Utc>,
    ) -> Duration {
        let new_epoch = self
            .next_epoch
            .fetch_add(1, Ordering::SeqCst)
            .saturating_add(1);
        let mut map = self.methods.lock().await;
        let entry = map.entry(method.to_string()).or_insert(FloodEntry {
            blocked_until: now,
            consecutive_hits: 0,
            last_wait_secs: 0,
            epoch: new_epoch,
        });
        entry.consecutive_hits = entry.consecutive_hits.saturating_add(1);
        entry.epoch = new_epoch;
        let wait_secs = Self::compute_wait_secs(retry_after_secs, entry.consecutive_hits);
        let deadline = now + ChronoDuration::seconds(wait_secs as i64);
        if deadline > entry.blocked_until {
            entry.blocked_until = deadline;
        }
        entry.last_wait_secs = wait_secs;
        drop(map);

        Duration::from_secs(wait_secs)
    }

    /// Records a transport-wide global flood-wait deadline affecting all methods.
    pub async fn record_global_flood_wait(
        &self,
        retry_after_secs: u64,
        now: DateTime<Utc>,
    ) -> Duration {
        let wait_secs = retry_after_secs.clamp(MIN_FLOOD_WAIT_SECS, MAX_FLOOD_WAIT_SECS);
        let deadline = now + ChronoDuration::seconds(wait_secs as i64);
        let mut global = self.global_blocked_until.lock().await;
        if global.is_none_or(|g| deadline > g) {
            *global = Some(deadline);
        }
        Duration::from_secs(wait_secs)
    }

    /// Resets consecutive flood counter for `method` ONLY if no active future cooldown exists.
    pub async fn record_success(&self, method: &str) {
        self.record_success_at(method, None, Utc::now()).await;
    }

    /// Resets consecutive flood counter for `method` ONLY if `now >= blocked_until`
    /// and (when supplied) `expected_epoch == entry.epoch`.
    pub async fn record_success_at(
        &self,
        method: &str,
        expected_epoch: Option<u64>,
        now: DateTime<Utc>,
    ) {
        let mut map = self.methods.lock().await;
        if let Some(entry) = map.get(method) {
            let cooldown_active = now < entry.blocked_until;
            let epoch_changed = expected_epoch.is_some_and(|exp| exp != entry.epoch);
            if !cooldown_active && !epoch_changed {
                map.remove(method);
            }
        }
    }

    /// Returns remaining wait duration if `method` (or global transport) is currently in flood-wait cooldown.
    pub async fn remaining_wait(&self, method: &str, now: DateTime<Utc>) -> Option<Duration> {
        let method_until = self
            .methods
            .lock()
            .await
            .get(method)
            .map(|e| e.blocked_until);
        let global_until = *self.global_blocked_until.lock().await;

        let effective = match (method_until, global_until) {
            (Some(a), Some(b)) => Some(a.max(b)),
            (Some(a), None) => Some(a),
            (None, Some(b)) => Some(b),
            (None, None) => None,
        }?;

        if now < effective {
            (effective - now).to_std().ok()
        } else {
            None
        }
    }

    /// Fails fast with `TelegramError::RateLimited` if `method` is still within its flood-wait deadline.
    pub async fn check_or_rate_limited(&self, method: &str, now: DateTime<Utc>) -> Result<()> {
        if let Some(rem) = self.remaining_wait(method, now).await {
            let secs = rem.as_secs().max(1);
            return Err(TelegramError::RateLimited {
                retry_after_secs: secs,
            });
        }
        Ok(())
    }

    /// Sleeps once until any active flood-wait deadline expires (zero tight-loop polling).
    pub async fn wait_if_needed(&self, method: &str) {
        if let Some(rem) = self.remaining_wait(method, Utc::now()).await {
            if !rem.is_zero() {
                tokio::time::sleep(rem).await;
            }
        }
    }

    /// Runs `op` with flood-wait tracking. If `op` fails with `RateLimited { retry_after_secs }`
    /// (or `Other` containing `FLOOD_WAIT_<secs>`):
    /// - Records exact deadline + exponential backoff.
    /// - If `retry_after_secs <= max_auto_sleep_secs` and attempts remain, sleeps once for the full deadline and retries.
    /// - Otherwise returns `Err(TelegramError::RateLimited { retry_after_secs })` immediately without looping.
    pub async fn execute_with_flood_wait<F, Fut, T>(
        &self,
        method: &str,
        max_retries: u32,
        max_auto_sleep_secs: u64,
        mut op: F,
    ) -> Result<T>
    where
        F: FnMut() -> Fut,
        Fut: Future<Output = Result<T>>,
    {
        let mut attempt = 0u32;
        loop {
            if let Some(rem) = self.remaining_wait(method, Utc::now()).await {
                let rem_secs = rem.as_secs().max(1);
                if rem_secs > max_auto_sleep_secs {
                    return Err(TelegramError::RateLimited {
                        retry_after_secs: rem_secs,
                    });
                }
                tokio::time::sleep(rem).await;
            }

            let op_epoch = self.current_epoch(method).await;
            match op().await {
                Ok(val) => {
                    self.record_success_at(method, Some(op_epoch), Utc::now())
                        .await;
                    return Ok(val);
                }
                Err(err) => {
                    let wait_secs_opt = match &err {
                        TelegramError::RateLimited { retry_after_secs } => Some(*retry_after_secs),
                        TelegramError::Other(msg) => parse_flood_wait_secs(msg),
                        _ => None,
                    };

                    let Some(raw_secs) = wait_secs_opt else {
                        return Err(err);
                    };

                    let wait_dur = self.record_flood_wait(method, raw_secs, Utc::now()).await;
                    let wait_secs = wait_dur.as_secs().max(1);
                    if attempt >= max_retries || wait_secs > max_auto_sleep_secs {
                        return Err(TelegramError::RateLimited {
                            retry_after_secs: wait_secs,
                        });
                    }
                    attempt += 1;
                    tokio::time::sleep(wait_dur).await;
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_flood_wait_variants_and_computes_exponential_backoff() {
        assert_eq!(parse_flood_wait_secs("RPC 420: FLOOD_WAIT_42"), Some(42));
        assert_eq!(parse_flood_wait_secs("FLOOD_PREMIUM_WAIT_15"), Some(15));
        assert_eq!(parse_flood_wait_secs("SlowModeWait(90)"), Some(90));
        assert_eq!(parse_flood_wait_secs("unrelated error"), None);

        assert_eq!(FloodWaitController::compute_wait_secs(10, 1), 10);
        assert_eq!(FloodWaitController::compute_wait_secs(10, 2), 11);
        assert_eq!(FloodWaitController::compute_wait_secs(10, 3), 12);
        assert_eq!(FloodWaitController::compute_wait_secs(10, 4), 14);
    }

    #[tokio::test]
    async fn enforces_deadline_without_tight_loop_retries() {
        let ctrl = FloodWaitController::new();
        let now = Utc::now();
        let wait = ctrl.record_flood_wait("messages.getHistory", 30, now).await;
        assert_eq!(wait, Duration::from_secs(30));

        // Concurrent/stale `record_success` MUST NOT wipe an active cooldown!
        ctrl.record_success("messages.getHistory").await;
        let still_blocked = ctrl
            .remaining_wait("messages.getHistory", now + ChronoDuration::seconds(5))
            .await;
        assert!(still_blocked.is_some());

        // Calling before deadline expires returns RateLimited immediately
        let err = ctrl
            .check_or_rate_limited("messages.getHistory", now + ChronoDuration::seconds(5))
            .await
            .unwrap_err();
        assert!(matches!(
            err,
            TelegramError::RateLimited {
                retry_after_secs: 25
            }
        ));

        // After deadline expires, record_success_at clears entry when epoch matches
        let ep = ctrl.current_epoch("messages.getHistory").await;
        ctrl.record_success_at(
            "messages.getHistory",
            Some(ep),
            now + ChronoDuration::seconds(31),
        )
        .await;
        assert!(ctrl
            .check_or_rate_limited("messages.getHistory", now + ChronoDuration::seconds(31))
            .await
            .is_ok());
    }
}

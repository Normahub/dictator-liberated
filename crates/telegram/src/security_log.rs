use std::collections::{HashMap, VecDeque};
use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};

use chrono::{DateTime, Duration, Utc};
use serde::{Deserialize, Serialize};
use tokio::sync::Mutex;

pub const SECURITY_LOG_MAX_BYTES: usize = 512 * 1024; // 512 KB
pub const SECURITY_LOG_THROTTLE_WINDOW_SECS: i64 = 600; // 10 minutes
pub const SECURITY_LOG_MAX_PER_SENDER_10M: usize = 5;
pub const MAIN_LOG_MAX_PER_SENDER_10M: usize = 1;
pub const THROTTLE_SENDER_MAP_CAP: usize = 500;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SecurityRejectReason {
    StrangerDm,
    ViaBotRejected,
    SenderChatMasquerade,
    BusinessOrAwayBot,
    StaleMessage,
    PairingLockedOrBurned,
    UnpairedOwnerOnly,
    ForbiddenGroupOrInline,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SecurityAuditEntry {
    pub timestamp: DateTime<Utc>,
    pub sender_id: i64,
    pub chat_id: i64,
    pub reason: SecurityRejectReason,
    pub detail: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LogThrottleDecision {
    pub write_security_jsonl: bool,
    pub emit_main_log: bool,
}

#[derive(Default)]
struct ThrottleState {
    security_windows: HashMap<i64, VecDeque<DateTime<Utc>>>,
    main_windows: HashMap<i64, VecDeque<DateTime<Utc>>>,
    sender_order: VecDeque<i64>,
}

impl ThrottleState {
    fn evict_if_needed(&mut self) {
        while self.sender_order.len() > THROTTLE_SENDER_MAP_CAP {
            if let Some(oldest) = self.sender_order.pop_front() {
                self.security_windows.remove(&oldest);
                self.main_windows.remove(&oldest);
            }
        }
    }

    fn record_and_check(&mut self, sender_id: i64, now: DateTime<Utc>) -> LogThrottleDecision {
        let cutoff = now - Duration::seconds(SECURITY_LOG_THROTTLE_WINDOW_SECS);
        if !self.security_windows.contains_key(&sender_id)
            && !self.main_windows.contains_key(&sender_id)
        {
            self.sender_order.push_back(sender_id);
        }

        let sec_q = self.security_windows.entry(sender_id).or_default();
        while let Some(front) = sec_q.front() {
            if *front < cutoff {
                sec_q.pop_front();
            } else {
                break;
            }
        }
        let write_security_jsonl = if sec_q.len() < SECURITY_LOG_MAX_PER_SENDER_10M {
            sec_q.push_back(now);
            true
        } else {
            false
        };

        let main_q = self.main_windows.entry(sender_id).or_default();
        while let Some(front) = main_q.front() {
            if *front < cutoff {
                main_q.pop_front();
            } else {
                break;
            }
        }
        let emit_main_log = if main_q.len() < MAIN_LOG_MAX_PER_SENDER_10M {
            main_q.push_back(now);
            true
        } else {
            false
        };

        self.evict_if_needed();
        LogThrottleDecision {
            write_security_jsonl,
            emit_main_log,
        }
    }
}

/// Throttled rolling `bot_security.jsonl` logger (512 KB cap, truncated to newer half).
pub struct SecurityAuditLog {
    path: Option<PathBuf>,
    max_bytes: usize,
    throttle: Mutex<ThrottleState>,
    write_lock: Mutex<()>,
    in_memory_entries: Mutex<Vec<SecurityAuditEntry>>,
}

impl SecurityAuditLog {
    #[must_use]
    pub fn new(path: Option<PathBuf>) -> Self {
        Self::with_max_bytes(path, SECURITY_LOG_MAX_BYTES)
    }

    #[must_use]
    pub fn with_max_bytes(path: Option<PathBuf>, max_bytes: usize) -> Self {
        Self {
            path,
            max_bytes: max_bytes.max(512),
            throttle: Mutex::new(ThrottleState::default()),
            write_lock: Mutex::new(()),
            in_memory_entries: Mutex::new(Vec::new()),
        }
    }

    #[must_use]
    pub fn path(&self) -> Option<&Path> {
        self.path.as_deref()
    }

    /// Records a security rejection if within per-sender 10m throttle budgets.
    /// Returns the throttle decision indicating whether the JSONL and main logs fired.
    pub async fn record_rejection(
        &self,
        sender_id: i64,
        chat_id: i64,
        reason: SecurityRejectReason,
        detail: impl Into<String>,
        now: DateTime<Utc>,
    ) -> LogThrottleDecision {
        let decision = {
            let mut st = self.throttle.lock().await;
            st.record_and_check(sender_id, now)
        };

        if !decision.write_security_jsonl {
            return decision;
        }

        let entry = SecurityAuditEntry {
            timestamp: now,
            sender_id,
            chat_id,
            reason,
            detail: detail.into(),
        };

        if decision.emit_main_log {
            tracing::warn!(
                target: "dictator_liberated_telegram::security",
                sender_id = entry.sender_id,
                chat_id = entry.chat_id,
                reason = ?entry.reason,
                "BotFather inbound security rejection: {}",
                entry.detail
            );
        }

        {
            const MAX_IN_MEMORY_SECURITY_ENTRIES: usize = 500;
            let mut mem = self.in_memory_entries.lock().await;
            mem.push(entry.clone());
            if mem.len() > MAX_IN_MEMORY_SECURITY_ENTRIES {
                let excess = mem.len() - MAX_IN_MEMORY_SECURITY_ENTRIES;
                mem.drain(0..excess);
            }
        }

        if let Some(path) = &self.path {
            let _guard = self.write_lock.lock().await;
            if let Err(err) = append_rolling_jsonl(path, &entry, self.max_bytes) {
                tracing::warn!(
                    target: "dictator_liberated_telegram::security",
                    "failed to write bot_security.jsonl: {err}"
                );
            }
        }

        decision
    }

    pub async fn recent_in_memory(&self) -> Vec<SecurityAuditEntry> {
        self.in_memory_entries.lock().await.clone()
    }
}

fn append_rolling_jsonl(
    path: &Path,
    entry: &SecurityAuditEntry,
    max_bytes: usize,
) -> std::io::Result<()> {
    if let Some(parent) = path.parent() {
        if !parent.as_os_str().is_empty() {
            fs::create_dir_all(parent)?;
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                let _ = fs::set_permissions(parent, fs::Permissions::from_mode(0o700));
            }
        }
    }

    let mut line = serde_json::to_string(entry).map_err(std::io::Error::other)?;
    line.push('\n');

    {
        let mut file = OpenOptions::new().create(true).append(true).open(path)?;
        file.write_all(line.as_bytes())?;
        file.flush()?;
    }

    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = fs::set_permissions(path, fs::Permissions::from_mode(0o600));
    }

    let meta = fs::metadata(path)?;
    if meta.len() as usize > max_bytes {
        truncate_to_newer_half(path, max_bytes)?;
    }
    Ok(())
}

/// Truncates `path` to its newer half aligned to a clean JSONL line boundary.
fn truncate_to_newer_half(path: &Path, max_bytes: usize) -> std::io::Result<()> {
    let raw = fs::read(path)?;
    if raw.len() <= max_bytes {
        return Ok(());
    }
    let target_start = raw.len() / 2;
    let slice_start = raw[target_start..]
        .iter()
        .position(|&b| b == b'\n')
        .map(|pos| target_start + pos + 1)
        .unwrap_or(target_start);

    let newer_half = if slice_start < raw.len() {
        &raw[slice_start..]
    } else {
        // Single giant line fallback: keep trailing half capped to max_bytes / 2.
        let keep = (max_bytes / 2).min(raw.len());
        &raw[raw.len() - keep..]
    };

    let tmp_path = path.with_extension("jsonl.tmp");
    {
        let mut tmp = OpenOptions::new()
            .create(true)
            .write(true)
            .truncate(true)
            .open(&tmp_path)?;
        tmp.write_all(newer_half)?;
        tmp.flush()?;
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = fs::set_permissions(&tmp_path, fs::Permissions::from_mode(0o600));
    }
    fs::rename(&tmp_path, path)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::TempDir;

    #[tokio::test]
    async fn throttles_per_sender_and_rolls_over_512kb_cap() {
        let dir = TempDir::new().unwrap();
        let log_path = dir.path().join("bot_security.jsonl");
        let log = SecurityAuditLog::new(Some(log_path.clone()));
        let now = Utc::now();

        // First 5 rejections for sender 777 succeed in security log; only 1st emits main log.
        for i in 0..7 {
            let d = log
                .record_rejection(
                    777,
                    777,
                    SecurityRejectReason::StrangerDm,
                    format!("attempt {i}"),
                    now + Duration::seconds(i),
                )
                .await;
            assert_eq!(d.emit_main_log, i == 0);
            assert_eq!(d.write_security_jsonl, i < 5);
        }

        // Test rolling truncation when exceeding 512 KB (using distinct senders to bypass throttle)
        let big_detail = "x".repeat(2048);
        for s in 1..=300 {
            let _ = log
                .record_rejection(
                    10_000 + s,
                    10_000 + s,
                    SecurityRejectReason::StrangerDm,
                    &big_detail,
                    now,
                )
                .await;
        }
        let meta = fs::metadata(&log_path).unwrap();
        assert!(meta.len() as usize <= SECURITY_LOG_MAX_BYTES);
        let content = fs::read_to_string(&log_path).unwrap();
        for line in content.lines() {
            let parsed: SecurityAuditEntry = serde_json::from_str(line).unwrap();
            assert_eq!(parsed.reason, SecurityRejectReason::StrangerDm);
        }
    }
}

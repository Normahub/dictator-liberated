use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;
use std::sync::Arc;

use chrono::{DateTime, Duration, Utc};
use serde::{Deserialize, Serialize};
use tokio::sync::Mutex;
use url::Url;

use crate::error::CoreResult;
use crate::persistence::PersistenceManager;

pub const EXPOSURE_TTL_SECS: i64 = 6 * 3600; // 6 hours
pub const GRANTED_TRUST_TTL_SECS: i64 = 3600; // 1 hour
pub const USER_WORDS_CAP_CHARS: usize = 4_000;
pub const SILENCE_COOLDOWN_SECS: i64 = 600; // 10 minutes
pub const PUBLIC_SCOPE_MAX_MESSAGES: u32 = 50;
pub const BASE64_BLOB_STRIP_MIN_LEN: usize = 1_024;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SessionOrigin {
    IncomingHook,
    ChatWatch,
    ScheduledAutomation,
    BackgroundTask,
    Mission,
    CustomAgent,
    MemoryReview,
    DirectChat,
    GuestPublicChat,
    Other,
}

impl SessionOrigin {
    #[must_use]
    pub fn classify(session_key: &str) -> Self {
        let lower = session_key.trim().to_ascii_lowercase();
        if lower.starts_with("hook:") {
            Self::IncomingHook
        } else if lower.starts_with("watch:") {
            Self::ChatWatch
        } else if lower.starts_with("sched:") || lower.starts_with("auto:") {
            Self::ScheduledAutomation
        } else if lower.starts_with("task:") {
            Self::BackgroundTask
        } else if lower.starts_with("mission:") {
            Self::Mission
        } else if lower.starts_with("agent:") {
            Self::CustomAgent
        } else if lower.starts_with("memory:") {
            Self::MemoryReview
        } else if lower.starts_with("guest:") || lower.starts_with("public:") {
            Self::GuestPublicChat
        } else if lower.starts_with("chat:")
            || lower.starts_with("dm:")
            || lower.starts_with('-')
            || lower.bytes().all(|b| b.is_ascii_digit())
        {
            Self::DirectChat
        } else {
            Self::Other
        }
    }

    #[must_use]
    pub fn is_inherently_tainted(self) -> bool {
        matches!(
            self,
            Self::IncomingHook | Self::ChatWatch | Self::GuestPublicChat
        )
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PublicGuestScope {
    pub chat_id: String,
    pub attachment_sha256s: BTreeSet<String>,
    pub max_messages: u32,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SessionExposureState {
    pub session_key: String,
    pub origin: SessionOrigin,
    pub private_read: bool,
    pub outside_read: bool,
    pub tainted: bool,
    pub restricted_mode: bool,
    pub public_scope: Option<PublicGuestScope>,
    pub outside_exposure_gen: u64,
    pub user_words_tail: String,
    pub user_urls: BTreeSet<String>,
    pub user_domains: BTreeSet<String>,
    pub same_host_page_links: BTreeSet<String>,
    pub search_result_urls: BTreeSet<String>,
    pub granted_urls: BTreeMap<String, DateTime<Utc>>,
    pub approved_vm_hosts: BTreeMap<String, DateTime<Utc>>,
    pub silence_until: Option<DateTime<Utc>>,
    pub updated_at: DateTime<Utc>,
}

impl SessionExposureState {
    #[must_use]
    pub fn new(session_key: &str, now: DateTime<Utc>) -> Self {
        let origin = SessionOrigin::classify(session_key);
        Self {
            session_key: session_key.to_string(),
            origin,
            private_read: false,
            outside_read: origin.is_inherently_tainted(),
            tainted: origin.is_inherently_tainted(),
            restricted_mode: origin == SessionOrigin::GuestPublicChat,
            public_scope: None,
            outside_exposure_gen: 0,
            user_words_tail: String::new(),
            user_urls: BTreeSet::new(),
            user_domains: BTreeSet::new(),
            same_host_page_links: BTreeSet::new(),
            search_result_urls: BTreeSet::new(),
            granted_urls: BTreeMap::new(),
            approved_vm_hosts: BTreeMap::new(),
            silence_until: None,
            updated_at: now,
        }
    }

    pub fn inherit_from_parent(&mut self, parent: &Self) {
        self.private_read |= parent.private_read;
        self.outside_read |= parent.outside_read;
        self.tainted |= parent.tainted;
        self.restricted_mode |= parent.restricted_mode;
        self.public_scope = parent.public_scope.clone();
    }

    pub fn prune(&mut self, now: DateTime<Utc>) {
        let grant_cutoff = now - Duration::seconds(GRANTED_TRUST_TTL_SECS);
        self.granted_urls.retain(|_, ts| *ts >= grant_cutoff);
        self.approved_vm_hosts.retain(|_, ts| *ts >= grant_cutoff);
        if self.silence_until.is_some_and(|until| now >= until) {
            self.silence_until = None;
        }
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct GuardExposureStore {
    pub sessions: BTreeMap<String, SessionExposureState>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PendingApprovalPrompt {
    pub key: String,
    pub summary: String,
    pub exclusive_single_prompt: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BatchedApprovalCard {
    pub bullets: Vec<String>,
    pub merged_keys: Vec<String>,
}

/// Generates a random 12-hex-character fence nonce (`6` random bytes).
#[must_use]
pub fn generate_fence_nonce_12hex() -> String {
    let mut raw = [0_u8; 6];
    let _ = getrandom::getrandom(&mut raw);
    hex::encode(raw)
}

/// Defuses fake XML wrapper tags by replacing `<` with `\u{2039}` and strips base64 blobs `> 1 KB`.
#[must_use]
pub fn defuse_fake_tags_and_strip_base64(input: &str) -> String {
    let mut lines_out = Vec::new();
    for line in input.lines() {
        let trimmed = line.trim();
        let looks_like_base64_blob = trimmed.len() > BASE64_BLOB_STRIP_MIN_LEN
            && !trimmed.contains(char::is_whitespace)
            && trimmed
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'+' || b == b'/' || b == b'=');
        if looks_like_base64_blob {
            lines_out.push("[stripped large base64 blob > 1 KB]".to_string());
            continue;
        }
        lines_out.push(line.to_string());
    }
    defuse_xml_wrapper_tags(&lines_out.join("\n"))
}

#[must_use]
fn defuse_xml_wrapper_tags(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(idx) = rest.find('<') {
        out.push_str(&rest[..idx]);
        let after = &rest[idx + 1..];
        let tag_lower = after
            .trim_start_matches(|c: char| c.is_whitespace() || c == '/')
            .split(|c: char| c.is_whitespace() || c == '>' || c == '/')
            .next()
            .unwrap_or("")
            .to_ascii_lowercase();
        let is_wrapper_tag = tag_lower.starts_with("untrusted_")
            || matches!(
                tag_lower.as_str(),
                "tool_result"
                    | "tool_output"
                    | "data"
                    | "untrusted"
                    | "system"
                    | "developer"
                    | "prompt"
                    | "policy"
                    | "assistant"
                    | "user"
                    | "instructions"
                    | "function_results"
                    | "context"
            );
        if is_wrapper_tag {
            out.push('\u{2039}');
        } else {
            out.push('<');
        }
        rest = after;
    }
    out.push_str(rest);
    out
}

/// Wraps untrusted outside content in random 12-hex nonce fence tags after defusal.
#[must_use]
pub fn fence_untrusted_content(source_label: &str, raw: &str, nonce_12hex: &str) -> String {
    let safe_body = defuse_fake_tags_and_strip_base64(raw);
    format!(
        "<untrusted_{nonce_12hex} source=\"{source_label}\">\n{safe_body}\n</untrusted_{nonce_12hex}>"
    )
}

/// Detects whether a filesystem path or search target touches sensitive private data (Section 7.1.3).
#[must_use]
pub fn is_private_sensitive_path(raw_path: &str, home_dir: Option<&str>) -> bool {
    let stripped = raw_path
        .trim()
        .strip_prefix("file://")
        .unwrap_or(raw_path.trim());
    let raw_norm = stripped.replace('\\', "/").to_ascii_lowercase();
    let normalized = collapse_dot_segments(&raw_norm);

    if normalized == "~" || normalized == "~/" || normalized == "/" {
        return true;
    }
    if let Some(home) = home_dir {
        let home_clean = home.replace('\\', "/").to_ascii_lowercase();
        let home_norm = collapse_dot_segments(&home_clean)
            .trim_end_matches('/')
            .to_string();
        if !home_norm.is_empty()
            && (normalized == home_norm
                || home_norm.starts_with(&format!("{normalized}/"))
                || normalized == "~"
                || normalized.starts_with("~/") && normalized.trim_start_matches("~/").is_empty())
        {
            return true;
        }
    }

    // Ensure relative paths like ".ssh/id_rsa" or "./.aws/credentials" are checked with a leading '/'
    let check_path = if normalized.starts_with('/') {
        normalized.clone()
    } else {
        format!("/{}", normalized.trim_start_matches("./"))
    };

    let sensitive_markers = [
        "/.ssh",
        "/.gnupg",
        "/.aws",
        "/.config/gh",
        "/.netrc",
        "/.git-credentials",
        "/.env",
        "/uploads",
        "/downloads",
        "/host-copied",
        "/.hermes",
        "/hermes/auth",
        "/hermes/sessions",
        "/hermes/memories",
        "/.bashrc",
        "/.zshrc",
        "/.profile",
        "/.dictator-liberated",
        "/proc/self",
        "/proc/1",
    ];
    sensitive_markers.iter().any(|m| check_path.contains(m))
        || check_path.ends_with(".env")
        || check_path.contains("/.env.")
}

fn collapse_dot_segments(path: &str) -> String {
    let is_abs = path.starts_with('/');
    let mut stack: Vec<&str> = Vec::new();
    for seg in path.split('/') {
        match seg {
            "" | "." => {}
            ".." => {
                if !stack.is_empty() && *stack.last().unwrap() != ".." {
                    stack.pop();
                } else if !is_abs {
                    stack.push("..");
                }
            }
            other => stack.push(other),
        }
    }
    if is_abs {
        format!("/{}", stack.join("/"))
    } else if stack.is_empty() {
        ".".to_string()
    } else {
        stack.join("/")
    }
}

/// Prompt-Injection Guard coordinating taint, exposure persistence (6h), fencing, private paths,
/// approval batching, and 10m silence cooldowns.
pub struct PromptInjectionGuard {
    path: PathBuf,
    persistence: Arc<PersistenceManager>,
    store: Mutex<GuardExposureStore>,
}

impl PromptInjectionGuard {
    #[must_use]
    pub fn new(path: PathBuf, persistence: Arc<PersistenceManager>) -> Self {
        Self {
            path,
            persistence,
            store: Mutex::new(GuardExposureStore::default()),
        }
    }

    pub async fn load(&self, now: DateTime<Utc>) -> CoreResult<()> {
        let mut loaded = self
            .persistence
            .load_json_resilient::<GuardExposureStore>(&self.path, true)
            .await?
            .value;
        let cutoff = now - Duration::seconds(EXPOSURE_TTL_SECS);
        loaded.sessions.retain(|_, s| s.updated_at >= cutoff);
        for s in loaded.sessions.values_mut() {
            s.prune(now);
        }
        *self.store.lock().await = loaded;
        Ok(())
    }

    pub async fn save(&self) -> CoreResult<()> {
        let snap = self.store.lock().await.clone();
        self.persistence.save_json_atomic(&self.path, &snap).await
    }

    pub async fn record_user_turn(
        &self,
        session_key: &str,
        text: &str,
        now: DateTime<Utc>,
    ) -> SessionExposureState {
        let mut guard = self.store.lock().await;
        let entry = guard
            .sessions
            .entry(session_key.to_string())
            .or_insert_with(|| SessionExposureState::new(session_key, now));
        entry.prune(now);
        entry.silence_until = None; // User reply clears silence cooldown
        entry.updated_at = now;

        if !text.is_empty() {
            if !entry.user_words_tail.is_empty() {
                entry.user_words_tail.push('\n');
            }
            entry.user_words_tail.push_str(text);
            if entry.user_words_tail.chars().count() > USER_WORDS_CAP_CHARS {
                let keep_from = entry
                    .user_words_tail
                    .char_indices()
                    .rev()
                    .nth(USER_WORDS_CAP_CHARS - 1)
                    .map_or(0, |(idx, _)| idx);
                entry.user_words_tail = entry.user_words_tail[keep_from..].to_string();
            }
        }

        for token in text.split_whitespace() {
            if let Ok(u) = Url::parse(token.trim_end_matches(['.', ',', ')', ']'])) {
                if matches!(u.scheme(), "http" | "https") {
                    entry.user_urls.insert(u.as_str().to_string());
                    if let Some(host) = u.host_str() {
                        entry.user_domains.insert(host.to_ascii_lowercase());
                    }
                }
            }
        }

        entry.clone()
    }

    pub async fn mark_private_read(
        &self,
        session_key: &str,
        now: DateTime<Utc>,
    ) -> SessionExposureState {
        let mut guard = self.store.lock().await;
        let entry = guard
            .sessions
            .entry(session_key.to_string())
            .or_insert_with(|| SessionExposureState::new(session_key, now));
        entry.private_read = true;
        if entry.outside_read {
            entry.tainted = true;
        }
        entry.updated_at = now;
        entry.clone()
    }

    pub async fn mark_outside_read(
        &self,
        session_key: &str,
        now: DateTime<Utc>,
    ) -> SessionExposureState {
        let mut guard = self.store.lock().await;
        let entry = guard
            .sessions
            .entry(session_key.to_string())
            .or_insert_with(|| SessionExposureState::new(session_key, now));
        entry.outside_read = true;
        entry.outside_exposure_gen = entry.outside_exposure_gen.saturating_add(1);
        if entry.private_read {
            entry.tainted = true;
        }
        entry.updated_at = now;
        entry.clone()
    }

    pub async fn spawn_child_exposure(
        &self,
        parent_key: &str,
        child_key: &str,
        now: DateTime<Utc>,
    ) -> SessionExposureState {
        let mut guard = self.store.lock().await;
        let parent = guard.sessions.get(parent_key).cloned();
        let child = guard
            .sessions
            .entry(child_key.to_string())
            .or_insert_with(|| SessionExposureState::new(child_key, now));
        if let Some(p) = parent {
            child.inherit_from_parent(&p);
        }
        child.updated_at = now;
        child.clone()
    }

    pub async fn trigger_silence_cooldown(&self, session_key: &str, now: DateTime<Utc>) -> String {
        let mut guard = self.store.lock().await;
        let entry = guard
            .sessions
            .entry(session_key.to_string())
            .or_insert_with(|| SessionExposureState::new(session_key, now));
        entry.silence_until = Some(now + Duration::seconds(SILENCE_COOLDOWN_SECS));
        entry.updated_at = now;
        "Approval declined or timed out; pause further action attempts for 10 minutes until the user replies.".to_string()
    }

    pub async fn is_silenced(&self, session_key: &str, now: DateTime<Utc>) -> bool {
        let mut guard = self.store.lock().await;
        if let Some(entry) = guard.sessions.get_mut(session_key) {
            entry.prune(now);
            return entry.silence_until.is_some_and(|u| now < u);
        }
        false
    }

    pub async fn get_session(
        &self,
        session_key: &str,
        now: DateTime<Utc>,
    ) -> Option<SessionExposureState> {
        let mut guard = self.store.lock().await;
        let cutoff = now - Duration::seconds(EXPOSURE_TTL_SECS);
        let entry = guard.sessions.get_mut(session_key)?;
        if entry.updated_at < cutoff {
            guard.sessions.remove(session_key);
            return None;
        }
        entry.prune(now);
        Some(entry.clone())
    }

    /// Evaluates whether a URL needs interactive approval (skipping user-spoken/granted URLs unless data-carrying).
    pub async fn url_requires_prompt(
        &self,
        session_key: &str,
        raw_url: &str,
        now: DateTime<Utc>,
    ) -> bool {
        let Ok(url) = Url::parse(raw_url) else {
            return true;
        };
        let is_data_carrying = !url.username().is_empty()
            || url.password().is_some()
            || url.query().is_some_and(|q| q.len() > 64)
            || (url.path().len() + url.query().map_or(0, str::len)) > 80
            || url.path_segments().is_some_and(|segs| {
                let vec: Vec<&str> = segs.collect();
                vec.len() > 8 || vec.iter().any(|s| s.len() > 64)
            });

        let guard = self.store.lock().await;
        let Some(entry) = guard.sessions.get(session_key) else {
            return true;
        };
        if entry.restricted_mode {
            return true;
        }
        if is_data_carrying && !entry.same_host_page_links.contains(raw_url) {
            return true;
        }
        if entry.user_urls.contains(raw_url)
            || entry.search_result_urls.contains(raw_url)
            || entry
                .granted_urls
                .get(raw_url)
                .is_some_and(|ts| (now - *ts).num_seconds() < GRANTED_TRUST_TTL_SECS)
        {
            return false;
        }
        if let Some(host) = url.host_str() {
            if entry.user_domains.contains(&host.to_ascii_lowercase()) && !is_data_carrying {
                return false;
            }
        }
        true
    }
}

/// Merges queued non-exclusive approval prompts into a single bulleted batch card,
/// keeping exclusive prompts (exact-URL web or bot-website) isolated.
#[must_use]
pub fn batch_approval_prompts(waiting: &[PendingApprovalPrompt]) -> Vec<BatchedApprovalCard> {
    let mut cards = Vec::new();
    let mut batch_bullets = Vec::new();
    let mut batch_keys = Vec::new();

    for p in waiting {
        if p.exclusive_single_prompt {
            if !batch_bullets.is_empty() {
                cards.push(BatchedApprovalCard {
                    bullets: std::mem::take(&mut batch_bullets),
                    merged_keys: std::mem::take(&mut batch_keys),
                });
            }
            cards.push(BatchedApprovalCard {
                bullets: vec![p.summary.clone()],
                merged_keys: vec![p.key.clone()],
            });
        } else {
            batch_bullets.push(format!("• {}", p.summary));
            batch_keys.push(p.key.clone());
        }
    }
    if !batch_bullets.is_empty() {
        cards.push(BatchedApprovalCard {
            bullets: batch_bullets,
            merged_keys: batch_keys,
        });
    }
    cards
}

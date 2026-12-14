use std::collections::{BTreeSet, HashMap};
use std::path::PathBuf;
use std::sync::Arc;

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use tokio::sync::Mutex;

use crate::diagnostics::SecretScrubber;
use crate::embeddings_cache::cosine_similarity;
use crate::error::{CoreError, CoreResult};
use crate::persistence::PersistenceManager;

pub const MAX_LOCAL_MEMORIES: usize = 400;
pub const MEMORY_ITEM_MAX_CHARS: usize = 500;
pub const MEMORY_SECRET_DIGIT_BLOCK_MIN: usize = 12;
pub const MEMORY_CONVERSATION_LOG_CAP: usize = 1_500;
pub const MEMORY_TURN_MAX_CHARS: usize = 2_000;
pub const MEMORY_INJECT_MAX_LINES: usize = 3;
pub const MEMORY_INJECT_MAX_BYTES: usize = 1_200;
pub const DAILY_REFLECTION_MIN_HOURS: i64 = 20;
pub const DAILY_REFLECTION_MIN_TURNS: usize = 6;
pub const DAILY_REFLECTION_MAX_OPS: usize = 60;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum MemoryKind {
    Profile,
    Preference,
    Person,
    Project,
    Routine,
    Fact,
}

impl MemoryKind {
    pub fn parse(raw: &str) -> CoreResult<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "profile" => Ok(Self::Profile),
            "preference" => Ok(Self::Preference),
            "person" => Ok(Self::Person),
            "project" => Ok(Self::Project),
            "routine" => Ok(Self::Routine),
            "fact" => Ok(Self::Fact),
            other => Err(CoreError::InvalidInput(format!(
                "unknown memory kind '{other}' (expected profile, preference, person, project, routine, or fact)"
            ))),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MemoryItem {
    pub id: u64,
    pub kind: MemoryKind,
    pub text: String,
    pub source: String,
    pub uses: u32,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ConversationTurn {
    pub chat_id: String,
    pub user_text: String,
    pub reply_text: String,
    pub timestamp: DateTime<Utc>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct LocalMemoryFile {
    pub next_id: u64,
    pub items: Vec<MemoryItem>,
    pub turns: Vec<ConversationTurn>,
    pub last_reflection_at: Option<DateTime<Utc>>,
    pub turns_since_reflection: usize,
}

#[derive(Debug, Clone, PartialEq)]
pub struct MemoryMatch {
    pub item: MemoryItem,
    pub keyword_score: i32,
    pub cosine_sim: f32,
    pub combined_score: f32,
}

/// Checks if a string contains `>= 12` digits (ignoring spaces & hyphens) to block card/account/secret numbers.
#[must_use]
pub fn contains_secret_digit_run(text: &str) -> bool {
    let mut run = 0_usize;
    for ch in text.chars() {
        if ch.is_ascii_digit() {
            run += 1;
            if run >= MEMORY_SECRET_DIGIT_BLOCK_MIN {
                return true;
            }
        } else if ch != ' ' && ch != '-' {
            run = 0;
        }
    }
    false
}

#[must_use]
fn redact_secret_digit_runs(input: &str) -> String {
    if !contains_secret_digit_run(input) {
        return input.to_string();
    }
    let mut out = String::with_capacity(input.len());
    let chars: Vec<char> = input.chars().collect();
    let mut i = 0;
    while i < chars.len() {
        if chars[i].is_ascii_digit() {
            let mut j = i;
            let mut digit_count = 0;
            while j < chars.len()
                && (chars[j].is_ascii_digit() || chars[j] == ' ' || chars[j] == '-')
            {
                if chars[j].is_ascii_digit() {
                    digit_count += 1;
                }
                j += 1;
            }
            if digit_count >= MEMORY_SECRET_DIGIT_BLOCK_MIN {
                out.push_str("[REDACTED:DIGITS]");
                i = j;
                continue;
            }
        }
        out.push(chars[i]);
        i += 1;
    }
    out
}

#[must_use]
fn normalize_alnum_lower(s: &str) -> String {
    s.chars()
        .filter(|c| c.is_alphanumeric())
        .flat_map(char::to_lowercase)
        .collect()
}

/// Local Memory Store (`<= 400` facts across 6 kinds, `<= 500` chars, blocks `>= 12` digits,
/// hybrid keyword+cosine search, daily reflection `>= 20h` & `>= 6` turns).
pub struct LocalMemoryStore {
    path: PathBuf,
    persistence: Arc<PersistenceManager>,
    lock: Mutex<()>,
    scrubber: Mutex<Option<Arc<SecretScrubber>>>,
}

impl LocalMemoryStore {
    #[must_use]
    pub fn new(path: PathBuf, persistence: Arc<PersistenceManager>) -> Self {
        Self {
            path,
            persistence,
            lock: Mutex::new(()),
            scrubber: Mutex::new(None),
        }
    }

    #[must_use]
    pub fn with_scrubber(self, scrubber: Arc<SecretScrubber>) -> Self {
        Self {
            path: self.path,
            persistence: self.persistence,
            lock: self.lock,
            scrubber: Mutex::new(Some(scrubber)),
        }
    }

    pub async fn set_scrubber(&self, scrubber: Arc<SecretScrubber>) {
        *self.scrubber.lock().await = Some(scrubber);
    }

    pub async fn remember(
        &self,
        kind: MemoryKind,
        text: &str,
        source: &str,
        now: DateTime<Utc>,
    ) -> CoreResult<MemoryItem> {
        let trimmed = text.trim();
        if trimmed.is_empty() || trimmed.chars().count() > MEMORY_ITEM_MAX_CHARS {
            return Err(CoreError::InvalidInput(format!(
                "memory text must be 1..={MEMORY_ITEM_MAX_CHARS} chars"
            )));
        }
        if contains_secret_digit_run(trimmed) {
            return Err(CoreError::Security(
                "memory rejected: contains >= 12 consecutive digits (card/account/secret guard)"
                    .into(),
            ));
        }
        let scrubber_opt = self.scrubber.lock().await.clone();
        if let Some(s) = &scrubber_opt {
            if s.scrub_str(trimmed).1 > 0 {
                return Err(CoreError::Security(
                    "memory rejected: contains vaulted secret value".into(),
                ));
            }
        }
        if SecretScrubber::scrub_common_secret_patterns(trimmed) != trimmed {
            return Err(CoreError::Security(
                "memory rejected: contains secret token pattern".into(),
            ));
        }

        let _guard = self.lock.lock().await;
        let mut store = self
            .persistence
            .load_json_resilient::<LocalMemoryFile>(&self.path, true)
            .await?
            .value;
        if store.next_id == 0 {
            store.next_id = 1;
        }

        let norm_new = normalize_alnum_lower(trimmed);
        // Deduplication: exact or > 12-char substring containment updates in place
        if let Some(existing) = store.items.iter_mut().find(|item| {
            let norm_old = normalize_alnum_lower(&item.text);
            norm_old == norm_new
                || (norm_new.len() > 12 && norm_old.contains(&norm_new))
                || (norm_old.len() > 12 && norm_new.contains(&norm_old))
        }) {
            existing.kind = kind;
            existing.text = trimmed.to_string();
            existing.source = source.to_string();
            existing.updated_at = now;
            existing.uses = existing.uses.saturating_add(1);
            let out = existing.clone();
            self.persistence
                .save_json_atomic(&self.path, &store)
                .await?;
            return Ok(out);
        }

        // Evict non-profile item with lowest (uses, updated_at) if at 400 cap
        if store.items.len() >= MAX_LOCAL_MEMORIES {
            if let Some(evict_idx) = store
                .items
                .iter()
                .enumerate()
                .filter(|(_, it)| it.kind != MemoryKind::Profile)
                .min_by_key(|(_, it)| (it.uses, it.updated_at))
                .map(|(i, _)| i)
                .or(Some(0))
            {
                store.items.remove(evict_idx);
            }
        }

        let id = store.next_id;
        store.next_id += 1;
        let item = MemoryItem {
            id,
            kind,
            text: trimmed.to_string(),
            source: source.to_string(),
            uses: 0,
            created_at: now,
            updated_at: now,
        };
        store.items.push(item.clone());
        self.persistence
            .save_json_atomic(&self.path, &store)
            .await?;
        Ok(item)
    }

    pub async fn forget(&self, id: u64) -> CoreResult<bool> {
        let _guard = self.lock.lock().await;
        let mut store = self
            .persistence
            .load_json_resilient::<LocalMemoryFile>(&self.path, true)
            .await?
            .value;
        let before = store.items.len();
        store.items.retain(|i| i.id != id);
        let removed = store.items.len() != before;
        if removed {
            self.persistence
                .save_json_atomic(&self.path, &store)
                .await?;
        }
        Ok(removed)
    }

    pub async fn clear_all(&self) -> CoreResult<()> {
        let _guard = self.lock.lock().await;
        self.persistence
            .save_json_atomic(&self.path, &LocalMemoryFile::default())
            .await
    }

    pub async fn list(&self) -> CoreResult<Vec<MemoryItem>> {
        let _guard = self.lock.lock().await;
        Ok(self
            .persistence
            .load_json_resilient::<LocalMemoryFile>(&self.path, true)
            .await?
            .value
            .items)
    }

    pub async fn last_reflection_at(&self) -> CoreResult<Option<DateTime<Utc>>> {
        let _guard = self.lock.lock().await;
        Ok(self
            .persistence
            .load_json_resilient::<LocalMemoryFile>(&self.path, true)
            .await?
            .value
            .last_reflection_at)
    }

    pub async fn record_turn(
        &self,
        chat_id: &str,
        user_text: &str,
        reply_text: &str,
        now: DateTime<Utc>,
    ) -> CoreResult<()> {
        let scrubber_opt = self.scrubber.lock().await.clone();
        self.record_turn_inner(chat_id, user_text, reply_text, now, scrubber_opt.as_deref())
            .await
    }

    pub async fn record_turn_scrubbed(
        &self,
        chat_id: &str,
        user_text: &str,
        reply_text: &str,
        now: DateTime<Utc>,
        scrubber: &SecretScrubber,
    ) -> CoreResult<()> {
        self.record_turn_inner(chat_id, user_text, reply_text, now, Some(scrubber))
            .await
    }

    async fn record_turn_inner(
        &self,
        chat_id: &str,
        user_text: &str,
        reply_text: &str,
        now: DateTime<Utc>,
        scrubber: Option<&SecretScrubber>,
    ) -> CoreResult<()> {
        let scrub_text = |raw: &str| -> String {
            let after_vault = match scrubber {
                Some(s) => s.scrub_str(raw).0,
                None => raw.to_string(),
            };
            let after_patterns = SecretScrubber::scrub_common_secret_patterns(&after_vault);
            redact_secret_digit_runs(&after_patterns)
        };
        let safe_user = scrub_text(user_text);
        let safe_reply = scrub_text(reply_text);

        let _guard = self.lock.lock().await;
        let mut store = self
            .persistence
            .load_json_resilient::<LocalMemoryFile>(&self.path, true)
            .await?
            .value;
        store.turns.push(ConversationTurn {
            chat_id: chat_id.to_string(),
            user_text: safe_user.chars().take(MEMORY_TURN_MAX_CHARS).collect(),
            reply_text: safe_reply.chars().take(MEMORY_TURN_MAX_CHARS).collect(),
            timestamp: now,
        });
        if store.turns.len() > MEMORY_CONVERSATION_LOG_CAP {
            let excess = store.turns.len() - MEMORY_CONVERSATION_LOG_CAP;
            store.turns.drain(0..excess);
        }
        store.turns_since_reflection += 1;
        self.persistence.save_json_atomic(&self.path, &store).await
    }

    pub async fn is_daily_reflection_due(&self, now: DateTime<Utc>) -> CoreResult<bool> {
        let _guard = self.lock.lock().await;
        let store = self
            .persistence
            .load_json_resilient::<LocalMemoryFile>(&self.path, true)
            .await?
            .value;
        if store.turns_since_reflection < DAILY_REFLECTION_MIN_TURNS {
            return Ok(false);
        }
        let elapsed_ok = match store.last_reflection_at {
            None => true,
            Some(prev) => (now - prev).num_hours() >= DAILY_REFLECTION_MIN_HOURS,
        };
        Ok(elapsed_ok)
    }

    pub async fn mark_reflection_completed(&self, now: DateTime<Utc>) -> CoreResult<()> {
        let _guard = self.lock.lock().await;
        let mut store = self
            .persistence
            .load_json_resilient::<LocalMemoryFile>(&self.path, true)
            .await?
            .value;
        store.last_reflection_at = Some(now);
        store.turns_since_reflection = 0;
        self.persistence.save_json_atomic(&self.path, &store).await
    }

    /// Hybrid keyword + cosine similarity search (Section 8.8.1).
    pub async fn search_hybrid(
        &self,
        query: &str,
        query_embedding: Option<&[f32]>,
        item_embeddings: &HashMap<String, Vec<f32>>,
        limit: usize,
    ) -> CoreResult<Vec<MemoryMatch>> {
        let _guard = self.lock.lock().await;
        let store = self
            .persistence
            .load_json_resilient::<LocalMemoryFile>(&self.path, true)
            .await?
            .value;

        let q_tokens = tokenize_keywords(query);
        let mut candidates: Vec<MemoryMatch> = Vec::new();

        for item in store.items {
            let kw = score_keywords(&q_tokens, &item.text);
            let cos = match (query_embedding, item_embeddings.get(&item.text)) {
                (Some(qe), Some(ie)) => cosine_similarity(qe, ie),
                _ => 0.0,
            };
            let combined = cos + 0.05 * (kw as f32);
            if kw > 0 || cos >= 0.12 {
                candidates.push(MemoryMatch {
                    item,
                    keyword_score: kw,
                    cosine_sim: cos,
                    combined_score: combined,
                });
            }
        }

        candidates.sort_by(|a, b| {
            b.combined_score
                .partial_cmp(&a.combined_score)
                .unwrap_or(std::cmp::Ordering::Equal)
        });
        if let Some(top_score) = candidates.first().map(|m| m.combined_score) {
            candidates.retain(|m| m.keyword_score > 0 || (top_score - m.combined_score) <= 0.10);
        }
        candidates.truncate(limit);
        Ok(candidates)
    }

    /// Formats up to 3 unique memory lines within `1,200` UTF-8 bytes for context injection.
    #[must_use]
    pub fn format_context_injection(matches: &[MemoryMatch]) -> Vec<String> {
        let mut out = Vec::new();
        let mut bytes = 0_usize;
        let mut seen = BTreeSet::new();
        for m in matches {
            if out.len() >= MEMORY_INJECT_MAX_LINES {
                break;
            }
            if !seen.insert(m.item.text.clone()) {
                continue;
            }
            let line = format!("[{:?}] {}", m.item.kind, m.item.text);
            if bytes + line.len() > MEMORY_INJECT_MAX_BYTES {
                break;
            }
            bytes += line.len();
            out.push(line);
        }
        out
    }
}

fn tokenize_keywords(s: &str) -> Vec<String> {
    const STOPWORDS: [&str; 12] = [
        "the", "and", "for", "with", "that", "this", "from", "are", "was", "were", "have", "has",
    ];
    s.to_ascii_lowercase()
        .split(|c: char| !c.is_ascii_alphanumeric())
        .filter(|w| w.len() > 2 && !STOPWORDS.contains(w))
        .map(ToString::to_string)
        .collect()
}

fn score_keywords(query_tokens: &[String], text: &str) -> i32 {
    let text_tokens = tokenize_keywords(text);
    let mut score = 0_i32;
    for qt in query_tokens {
        for tt in &text_tokens {
            if qt == tt || (qt.len() > 5 && tt.starts_with(qt)) {
                score += if qt.len() > 5 { 3 } else { 2 };
                break;
            }
        }
    }
    score
}

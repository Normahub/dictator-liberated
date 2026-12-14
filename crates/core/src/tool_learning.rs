use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;
use std::sync::Arc;

use chrono::{DateTime, Duration, Utc};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sha2::{Digest, Sha256};

use crate::error::CoreResult;
use crate::persistence::PersistenceManager;

pub const MAX_TOOL_LESSONS: usize = 200;
pub const MAX_LESSONS_PER_TOOL: usize = 6;
pub const MAX_VOCAB_WORDS: usize = 4_000;
pub const MAX_WORDS_PER_TOOL: usize = 60;
pub const LESSON_TTL_DAYS: i64 = 90;
pub const COOLDOWN_DAYS: i64 = 90;
pub const MAX_PREDICTED_TOOLS: usize = 3;
pub const MIN_PREDICT_SCORE: f64 = 0.35;
pub const MAX_INJECTED_LESSONS: usize = 4;
pub const MAX_INJECTED_PER_TOOL: usize = 2;
pub const MIN_FIX_ARG_SIMILARITY: f64 = 0.30;
pub const MAX_ERROR_SIG_CHARS: usize = 80;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LessonKind {
    Fix,
    Pitfall,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ToolLesson {
    pub id: u64,
    pub tool_key: String,
    pub kind: LessonKind,
    pub error_signature: String,
    pub guidance: String,
    pub sightings: u32,
    pub helpful: u32,
    pub harmful: u32,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

impl ToolLesson {
    #[must_use]
    pub fn is_ready(&self) -> bool {
        match self.kind {
            LessonKind::Fix => self.sightings >= 1,
            LessonKind::Pitfall => self.sightings >= 2,
        }
    }

    #[must_use]
    pub fn rank_score(&self) -> i64 {
        let fix_bonus = if self.kind == LessonKind::Fix { 1 } else { 0 };
        2 * i64::from(self.helpful) - 3 * i64::from(self.harmful)
            + i64::from(self.sightings.min(5))
            + fix_bonus
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ToolStats {
    pub calls: u64,
    pub failures: u64,
    pub total_duration_ms: u64,
    pub schema_hash_12hex: String,
    pub top_words: BTreeMap<String, u32>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LessonCooldown {
    pub tool_key: String,
    pub error_signature: String,
    pub until: DateTime<Utc>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct ToolLearningStoreFile {
    pub next_id: u64,
    pub stats: BTreeMap<String, ToolStats>,
    pub lessons: Vec<ToolLesson>,
    pub cooldowns: Vec<LessonCooldown>,
}

/// Tool Lesson Learning, Prediction & Schema-Hash Drift Auto-Reset (Ch 7.3.3).
pub struct ToolLearningEngine {
    persistence: Arc<PersistenceManager>,
    path: PathBuf,
}

impl ToolLearningEngine {
    #[must_use]
    pub fn new(persistence: Arc<PersistenceManager>, path: PathBuf) -> Self {
        Self { persistence, path }
    }

    /// Computes first 6 bytes (`12` hex chars) of SHA-256 over serialized parameter schema.
    #[must_use]
    pub fn schema_hash_12hex(schema: &Value) -> String {
        let bytes = serde_json::to_vec(schema).unwrap_or_default();
        let digest = Sha256::digest(&bytes);
        hex::encode(&digest[..6])
    }

    /// Normalizes error signatures: quoted strings -> `...`, numbers -> `#`, truncated `<= 80` chars.
    #[must_use]
    pub fn normalize_error_signature(raw: &str) -> String {
        let mut out = String::with_capacity(raw.len().min(MAX_ERROR_SIG_CHARS));
        let mut in_quote: Option<char> = None;
        let mut prev_digit = false;
        for ch in raw.trim().chars() {
            if let Some(q) = in_quote {
                if ch == q {
                    in_quote = None;
                    out.push_str("...");
                    out.push(q);
                }
                continue;
            }
            if ch == '"' || ch == '\'' {
                in_quote = Some(ch);
                out.push(ch);
                prev_digit = false;
            } else if ch.is_ascii_digit() {
                if !prev_digit {
                    out.push('#');
                    prev_digit = true;
                }
            } else {
                prev_digit = false;
                out.push(if ch == '\n' || ch == '\r' { ' ' } else { ch });
            }
        }
        out.chars().take(MAX_ERROR_SIG_CHARS).collect()
    }

    pub async fn load(&self, now: DateTime<Utc>) -> CoreResult<ToolLearningStoreFile> {
        let mut store = self
            .persistence
            .load_json_resilient::<ToolLearningStoreFile>(&self.path, true)
            .await?
            .value;
        prune_learning(&mut store, now);
        Ok(store)
    }

    /// Registers a tool's parameter schema; returns `true` if schema hash drifted and purged lessons/cooldowns.
    pub async fn register_schema(
        &self,
        raw_tool_key: &str,
        schema: &Value,
        now: DateTime<Utc>,
    ) -> CoreResult<bool> {
        let tool_key = normalize_tool_key(raw_tool_key);
        let new_hash = Self::schema_hash_12hex(schema);
        let mut store = self.load(now).await?;
        let entry = store.stats.entry(tool_key.clone()).or_default();
        let drifted = !entry.schema_hash_12hex.is_empty() && entry.schema_hash_12hex != new_hash;
        entry.schema_hash_12hex = new_hash;

        if drifted {
            store.lessons.retain(|l| l.tool_key != tool_key);
            store.cooldowns.retain(|c| c.tool_key != tool_key);
        }
        self.persistence
            .save_json_atomic(&self.path, &store)
            .await?;
        Ok(drifted)
    }

    pub async fn record_invocation(
        &self,
        raw_tool_key: &str,
        prompt_text: &str,
        duration_ms: u64,
        success: bool,
        now: DateTime<Utc>,
    ) -> CoreResult<()> {
        let tool_key = normalize_tool_key(raw_tool_key);
        let mut store = self.load(now).await?;
        let stats = store.stats.entry(tool_key).or_default();
        stats.calls += 1;
        if !success {
            stats.failures += 1;
        }
        stats.total_duration_ms += duration_ms;

        for word in tokenize_words(prompt_text) {
            *stats.top_words.entry(word).or_insert(0) += 1;
        }
        if stats.top_words.len() > MAX_WORDS_PER_TOOL {
            let mut pairs: Vec<(String, u32)> = stats
                .top_words
                .iter()
                .map(|(k, v)| (k.clone(), *v))
                .collect();
            pairs.sort_by_key(|a| std::cmp::Reverse(a.1));
            pairs.truncate(MAX_WORDS_PER_TOOL);
            stats.top_words = pairs.into_iter().collect();
        }
        enforce_global_vocab_cap(&mut store.stats);

        if success {
            // Clear pitfall lessons on clean tool success
            let key_ref = normalize_tool_key(raw_tool_key);
            store
                .lessons
                .retain(|l| !(l.tool_key == key_ref && l.kind == LessonKind::Pitfall));
        }

        self.persistence
            .save_json_atomic(&self.path, &store)
            .await?;
        Ok(())
    }

    /// Attempts to learn a fix lesson when a failed call is followed in-turn by a successful retry.
    pub async fn learn_fix_from_retry(
        &self,
        raw_tool_key: &str,
        error_msg: &str,
        failed_args: &Value,
        succeeded_args: &Value,
        is_unsafe_tool: bool,
        now: DateTime<Utc>,
    ) -> CoreResult<Option<ToolLesson>> {
        let sim = arg_word_similarity(failed_args, succeeded_args);
        let superset = is_strict_key_superset(failed_args, succeeded_args);
        if sim < MIN_FIX_ARG_SIMILARITY && !superset {
            return Ok(None);
        }

        let tool_key = normalize_tool_key(raw_tool_key);
        let sig = Self::normalize_error_signature(error_msg);
        let mut store = self.load(now).await?;
        if store
            .cooldowns
            .iter()
            .any(|c| c.tool_key == tool_key && c.error_signature == sig && now < c.until)
        {
            return Ok(None);
        }

        let guidance = if is_unsafe_tool {
            let keys: Vec<String> = succeeded_args
                .as_object()
                .map(|m| m.keys().cloned().collect())
                .unwrap_or_default();
            format!("Retry with keys [{}] ([REDACTED_VALUES])", keys.join(", "))
        } else {
            format!("Retry succeeded after adjusting arguments for '{sig}'")
        };

        let lesson = upsert_lesson(&mut store, tool_key, LessonKind::Fix, sig, guidance, now);
        prune_learning(&mut store, now);
        self.persistence
            .save_json_atomic(&self.path, &store)
            .await?;
        Ok(Some(lesson))
    }

    /// Records a non-transient/non-environmental failure toward a pitfall lesson (ready at 2 sightings).
    pub async fn record_pitfall_candidate(
        &self,
        raw_tool_key: &str,
        error_msg: &str,
        is_transient_or_env: bool,
        now: DateTime<Utc>,
    ) -> CoreResult<Option<ToolLesson>> {
        if is_transient_or_env {
            return Ok(None);
        }
        let tool_key = normalize_tool_key(raw_tool_key);
        let sig = Self::normalize_error_signature(error_msg);
        let mut store = self.load(now).await?;
        if store
            .cooldowns
            .iter()
            .any(|c| c.tool_key == tool_key && c.error_signature == sig && now < c.until)
        {
            return Ok(None);
        }
        let guidance = format!("Avoid repeating failure pattern: {sig}");
        let lesson = upsert_lesson(
            &mut store,
            tool_key,
            LessonKind::Pitfall,
            sig,
            guidance,
            now,
        );
        prune_learning(&mut store, now);
        self.persistence
            .save_json_atomic(&self.path, &store)
            .await?;
        Ok(Some(lesson))
    }

    /// Predicts up to 3 relevant tools from learned word vocabulary (`score >= 0.35`).
    pub async fn predict_tools(&self, prompt: &str, now: DateTime<Utc>) -> CoreResult<Vec<String>> {
        let store = self.load(now).await?;
        let words = tokenize_words(prompt);
        if words.is_empty() {
            return Ok(Vec::new());
        }

        let mut scored: Vec<(f64, String)> = Vec::new();
        for (tool, st) in &store.stats {
            if st.top_words.is_empty() {
                continue;
            }
            let hits = words
                .iter()
                .filter(|w| st.top_words.contains_key(*w))
                .count();
            let score = hits as f64 / words.len() as f64;
            if score >= MIN_PREDICT_SCORE {
                scored.push((score, tool.clone()));
            }
        }
        scored.sort_by(|a, b| b.0.total_cmp(&a.0).then_with(|| a.1.cmp(&b.1)));
        scored.truncate(MAX_PREDICTED_TOOLS);
        Ok(scored.into_iter().map(|(_, t)| t).collect())
    }

    /// Selects up to `4` ready lessons (max `2` per tool) ranked by weighted score.
    pub async fn select_lessons_for_injection(
        &self,
        now: DateTime<Utc>,
    ) -> CoreResult<Vec<ToolLesson>> {
        let store = self.load(now).await?;
        let mut ready: Vec<ToolLesson> = store
            .lessons
            .into_iter()
            .filter(ToolLesson::is_ready)
            .collect();
        ready.sort_by(|a, b| {
            b.rank_score()
                .cmp(&a.rank_score())
                .then_with(|| b.updated_at.cmp(&a.updated_at))
        });
        let mut per_tool: BTreeMap<String, usize> = BTreeMap::new();
        let mut selected = Vec::with_capacity(MAX_INJECTED_LESSONS);
        for l in ready {
            let count = per_tool.entry(l.tool_key.clone()).or_insert(0);
            if *count >= MAX_INJECTED_PER_TOOL {
                continue;
            }
            *count += 1;
            selected.push(l);
            if selected.len() >= MAX_INJECTED_LESSONS {
                break;
            }
        }
        Ok(selected)
    }

    pub async fn credit_lesson(
        &self,
        lesson_id: u64,
        helpful: bool,
        now: DateTime<Utc>,
    ) -> CoreResult<()> {
        let mut store = self.load(now).await?;
        if let Some(pos) = store.lessons.iter().position(|l| l.id == lesson_id) {
            if helpful {
                store.lessons[pos].helpful += 1;
                store.lessons[pos].updated_at = now;
            } else {
                store.lessons[pos].harmful += 1;
                store.lessons[pos].updated_at = now;
                if store.lessons[pos].harmful >= 2
                    && store.lessons[pos].harmful > store.lessons[pos].helpful
                {
                    let removed = store.lessons.remove(pos);
                    store.cooldowns.push(LessonCooldown {
                        tool_key: removed.tool_key,
                        error_signature: removed.error_signature,
                        until: now + Duration::days(COOLDOWN_DAYS),
                    });
                }
            }
        }
        prune_learning(&mut store, now);
        self.persistence
            .save_json_atomic(&self.path, &store)
            .await?;
        Ok(())
    }
}

fn upsert_lesson(
    store: &mut ToolLearningStoreFile,
    tool_key: String,
    kind: LessonKind,
    sig: String,
    guidance: String,
    now: DateTime<Utc>,
) -> ToolLesson {
    if let Some(existing) = store
        .lessons
        .iter_mut()
        .find(|l| l.tool_key == tool_key && l.kind == kind && l.error_signature == sig)
    {
        existing.sightings += 1;
        existing.guidance = guidance;
        existing.updated_at = now;
        return existing.clone();
    }
    store.next_id += 1;
    let lesson = ToolLesson {
        id: store.next_id,
        tool_key: tool_key.clone(),
        kind,
        error_signature: sig,
        guidance,
        sightings: 1,
        helpful: 0,
        harmful: 0,
        created_at: now,
        updated_at: now,
    };
    store.lessons.push(lesson.clone());
    // Enforce per-tool cap (6)
    let mut matching_indices: Vec<usize> = store
        .lessons
        .iter()
        .enumerate()
        .filter(|(_, l)| l.tool_key == tool_key)
        .map(|(i, _)| i)
        .collect();
    if matching_indices.len() > MAX_LESSONS_PER_TOOL {
        matching_indices.sort_by_key(|&i| store.lessons[i].rank_score());
        let drop_idx = matching_indices[0];
        store.lessons.remove(drop_idx);
    }
    lesson
}

fn prune_learning(store: &mut ToolLearningStoreFile, now: DateTime<Utc>) {
    let cutoff = now - Duration::days(LESSON_TTL_DAYS);
    store.lessons.retain(|l| l.updated_at >= cutoff);
    store.cooldowns.retain(|c| c.until > now);
    if store.lessons.len() > MAX_TOOL_LESSONS {
        store.lessons.sort_by_key(ToolLesson::rank_score);
        let excess = store.lessons.len() - MAX_TOOL_LESSONS;
        store.lessons.drain(0..excess);
    }
}

fn enforce_global_vocab_cap(stats: &mut BTreeMap<String, ToolStats>) {
    let mut unique: BTreeSet<String> = BTreeSet::new();
    for st in stats.values() {
        unique.extend(st.top_words.keys().cloned());
    }
    if unique.len() <= MAX_VOCAB_WORDS {
        return;
    }
    // Trim lowest-frequency words globally across tool stats
    for st in stats.values_mut() {
        let mut pairs: Vec<(String, u32)> =
            st.top_words.iter().map(|(k, v)| (k.clone(), *v)).collect();
        pairs.sort_by_key(|a| std::cmp::Reverse(a.1));
        pairs.truncate(MAX_WORDS_PER_TOOL / 2);
        st.top_words = pairs.into_iter().collect();
    }
}

#[must_use]
pub fn normalize_tool_key(raw: &str) -> String {
    raw.trim().to_ascii_lowercase().replace('-', "_")
}

fn tokenize_words(text: &str) -> BTreeSet<String> {
    text.split(|c: char| !c.is_alphanumeric())
        .map(|w| w.to_ascii_lowercase())
        .filter(|w| w.len() >= 3)
        .collect()
}

fn arg_word_similarity(a: &Value, b: &Value) -> f64 {
    let wa = tokenize_words(&a.to_string());
    let wb = tokenize_words(&b.to_string());
    if wa.is_empty() || wb.is_empty() {
        return 0.0;
    }
    let inter = wa.intersection(&wb).count() as f64;
    let union = wa.union(&wb).count() as f64;
    inter / union
}

fn is_strict_key_superset(old: &Value, new: &Value) -> bool {
    let (Some(o), Some(n)) = (old.as_object(), new.as_object()) else {
        return false;
    };
    n.len() > o.len() && o.keys().all(|k| n.contains_key(k))
}

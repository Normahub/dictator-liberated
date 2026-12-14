use std::collections::BTreeSet;
use std::path::PathBuf;
use std::sync::Arc;

use chrono::{DateTime, Duration, Utc};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::error::CoreResult;
use crate::persistence::PersistenceManager;

pub const MAX_SHORTCUT_RECIPES: usize = 300;
pub const SHORTCUT_TTL_DAYS: i64 = 30;
pub const MAX_SHORTCUT_STEPS: usize = 4;
pub const MAX_SHORTCUT_ARG_CHARS: usize = 600;
pub const MAX_SHORTCUT_PROMPT_CHARS: usize = 300;
pub const MIN_MATCH_OVERLAP: f64 = 0.60;

const UNSAFE_MUTATION_KEYWORDS: [&str; 17] = [
    "write", "edit", "delete", "remove", "create", "send", "post", "update", "set", "block",
    "unblock", "drop", "run", "exec", "call", "mutate", "put",
];

const EXCLUDED_LOOKUP_GUIDE_KEYWORDS: [&str; 4] = ["guide", "docs", "help", "describe"];

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ShortcutScope {
    User,
    Eval,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ShortcutStep {
    pub tool_key: String,
    pub arguments_json: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ShortcutRecipe {
    pub id: u64,
    pub scope: ShortcutScope,
    pub prompt_summary: String,
    pub prompt_words: BTreeSet<String>,
    pub steps: Vec<ShortcutStep>,
    pub uses: u32,
    pub misses: u32,
    pub created_at: DateTime<Utc>,
    pub last_used_at: DateTime<Utc>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct ShortcutStoreFile {
    pub next_id: u64,
    pub recipes: Vec<ShortcutRecipe>,
}

/// Turn Shortcuts store (`<= 300` recipes, `30d` TTL, `<= 4` deduplicated read-only steps) (Ch 7.3.2).
pub struct TurnShortcutStore {
    persistence: Arc<PersistenceManager>,
    path: PathBuf,
}

impl TurnShortcutStore {
    #[must_use]
    pub fn new(persistence: Arc<PersistenceManager>, path: PathBuf) -> Self {
        Self { persistence, path }
    }

    pub async fn load(&self, now: DateTime<Utc>) -> CoreResult<ShortcutStoreFile> {
        let mut store = self
            .persistence
            .load_json_resilient::<ShortcutStoreFile>(&self.path, true)
            .await?
            .value;
        prune_store(&mut store, now);
        Ok(store)
    }

    /// Captures a successful read-only tool sequence from a completed turn.
    pub async fn capture_turn(
        &self,
        scope: ShortcutScope,
        raw_user_prompt: &str,
        raw_steps: &[(String, Value)],
        now: DateTime<Utc>,
    ) -> CoreResult<Option<ShortcutRecipe>> {
        if raw_steps.is_empty() {
            return Ok(None);
        }

        // Collapse consecutive pagination/count retries and exclude unsafe/lookup tools.
        let mut steps: Vec<ShortcutStep> = Vec::new();
        for (tool_key, args) in raw_steps {
            let lower = tool_key.to_ascii_lowercase();
            if UNSAFE_MUTATION_KEYWORDS
                .iter()
                .any(|kw| lower.split(['.', '_', '-']).any(|tok| tok == *kw))
            {
                return Ok(None);
            }
            if EXCLUDED_LOOKUP_GUIDE_KEYWORDS
                .iter()
                .any(|kw| lower.contains(kw))
            {
                continue;
            }

            let compact_args = normalize_args_for_shortcut(args);
            if let Some(prev) = steps.last_mut() {
                if prev.tool_key == *tool_key && is_pagination_retry(args) {
                    *prev = ShortcutStep {
                        tool_key: tool_key.clone(),
                        arguments_json: compact_args,
                    };
                    continue;
                }
            }
            let step = ShortcutStep {
                tool_key: tool_key.clone(),
                arguments_json: compact_args,
            };
            if !steps.contains(&step) {
                steps.push(step);
                if steps.len() >= MAX_SHORTCUT_STEPS {
                    break;
                }
            }
        }

        if steps.is_empty() {
            return Ok(None);
        }

        let clean_prompt = strip_bracketed_preambles(raw_user_prompt);
        let prompt_summary: String = clean_prompt
            .trim()
            .chars()
            .take(MAX_SHORTCUT_PROMPT_CHARS)
            .collect();
        let words = extract_meaningful_words(&prompt_summary);
        if words.len() < 2 {
            return Ok(None);
        }

        let mut store = self.load(now).await?;
        store.next_id += 1;
        let recipe = ShortcutRecipe {
            id: store.next_id,
            scope,
            prompt_summary,
            prompt_words: words,
            steps,
            uses: 1,
            misses: 0,
            created_at: now,
            last_used_at: now,
        };
        store.recipes.push(recipe.clone());
        prune_store(&mut store, now);
        self.persistence
            .save_json_atomic(&self.path, &store)
            .await?;
        Ok(Some(recipe))
    }

    /// Matches an incoming prompt against recipes in the matching scope.
    pub async fn match_prompt(
        &self,
        scope: ShortcutScope,
        prompt: &str,
        now: DateTime<Utc>,
    ) -> CoreResult<Option<ShortcutRecipe>> {
        let store = self.load(now).await?;
        let query_words = extract_meaningful_words(&strip_bracketed_preambles(prompt));
        if query_words.len() < 2 {
            return Ok(None);
        }

        let mut best: Option<(f64, ShortcutRecipe)> = None;
        for recipe in &store.recipes {
            if recipe.scope != scope {
                continue;
            }
            let shared: Vec<&String> = query_words.intersection(&recipe.prompt_words).collect();
            if shared.len() < 2 || !shared.iter().any(|w| w.chars().count() >= 4) {
                continue;
            }
            let denom = query_words.len().min(recipe.prompt_words.len()) as f64;
            let score = shared.len() as f64 / denom;
            if score >= MIN_MATCH_OVERLAP && best.as_ref().is_none_or(|(b, _)| score > *b) {
                best = Some((score, recipe.clone()));
            }
        }
        Ok(best.map(|(_, r)| r))
    }

    pub async fn record_outcome(
        &self,
        recipe_id: u64,
        hit: bool,
        now: DateTime<Utc>,
    ) -> CoreResult<()> {
        let mut store = self.load(now).await?;
        if let Some(rec) = store.recipes.iter_mut().find(|r| r.id == recipe_id) {
            if hit {
                rec.uses += 1;
                rec.last_used_at = now;
            } else {
                rec.misses += 1;
            }
        }
        prune_store(&mut store, now);
        self.persistence
            .save_json_atomic(&self.path, &store)
            .await?;
        Ok(())
    }

    /// Purges all shortcuts referencing a drifted tool schema (Ch 7.3.3).
    pub async fn purge_for_tool(&self, tool_key: &str, now: DateTime<Utc>) -> CoreResult<usize> {
        let mut store = self.load(now).await?;
        let before = store.recipes.len();
        store
            .recipes
            .retain(|r| !r.steps.iter().any(|s| s.tool_key == tool_key));
        let removed = before.saturating_sub(store.recipes.len());
        if removed > 0 {
            self.persistence
                .save_json_atomic(&self.path, &store)
                .await?;
        }
        Ok(removed)
    }
}

fn prune_store(store: &mut ShortcutStoreFile, now: DateTime<Utc>) {
    let cutoff = now - Duration::days(SHORTCUT_TTL_DAYS);
    store
        .recipes
        .retain(|r| r.last_used_at >= cutoff && !(r.misses >= 2 && r.misses > r.uses));
    if store.recipes.len() > MAX_SHORTCUT_RECIPES {
        store.recipes.sort_by_key(|r| (r.uses, r.last_used_at));
        let excess = store.recipes.len() - MAX_SHORTCUT_RECIPES;
        store.recipes.drain(0..excess);
    }
}

fn normalize_args_for_shortcut(args: &Value) -> String {
    let serialized = serde_json::to_string(args).unwrap_or_else(|_| "{}".into());
    serialized.chars().take(MAX_SHORTCUT_ARG_CHARS).collect()
}

fn is_pagination_retry(args: &Value) -> bool {
    args.as_object().is_some_and(|obj| {
        obj.contains_key("offset")
            || obj.contains_key("page")
            || obj.contains_key("cursor")
            || obj.contains_key("limit")
    })
}

fn strip_bracketed_preambles(raw: &str) -> String {
    let mut s = raw.trim();
    while s.starts_with('[') {
        if let Some(end) = s.find(']') {
            s = s[end + 1..].trim_start();
        } else {
            break;
        }
    }
    s.to_string()
}

fn extract_meaningful_words(text: &str) -> BTreeSet<String> {
    const STOPWORDS: [&str; 12] = [
        "the", "and", "for", "with", "from", "that", "this", "what", "when", "into", "your", "show",
    ];
    text.split(|c: char| !c.is_alphanumeric())
        .map(|w| w.to_ascii_lowercase())
        .filter(|w| w.len() >= 3 && !STOPWORDS.contains(&w.as_str()))
        .collect()
}

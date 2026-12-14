use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Arc;

use chrono::{DateTime, Duration, Utc};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use tokio::sync::Mutex;

use crate::error::CoreResult;
use crate::persistence::PersistenceManager;

pub const EMBEDDING_BATCH_SIZE: usize = 32;
pub const EMBEDDING_LIVE_CAP: usize = 128;
pub const EMBEDDING_BACKGROUND_CAP: usize = 2_000;
pub const EMBEDDING_FAILURE_COOLDOWN_SECS: i64 = 60;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EmbeddingRole {
    Query,
    Document,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct EmbeddingsCacheStore {
    pub model_id: String,
    pub vectors: HashMap<String, Vec<f32>>, // keyed by 24-hex SHA-256 prefix
}

/// Computes a 24-hex-char SHA-256 prefix cache key for `text`.
#[must_use]
pub fn compute_embedding_key_24hex(text: &str) -> String {
    let digest = Sha256::digest(text.as_bytes());
    hex::encode(&digest[..12])
}

/// Formats text with model-specific query/document prefixes (Qwen3-embedding, Nomic-embed, Nemotron/E5).
#[must_use]
pub fn format_with_model_prefix(model_id: &str, role: EmbeddingRole, text: &str) -> String {
    let lower = model_id.to_ascii_lowercase();
    if lower.contains("qwen3-embedding") {
        match role {
            EmbeddingRole::Query => format!("Instruct: Retrieve relevant memory.\nQuery: {text}"),
            EmbeddingRole::Document => text.to_string(),
        }
    } else if lower.contains("nomic-embed") {
        match role {
            EmbeddingRole::Query => format!("search_query: {text}"),
            EmbeddingRole::Document => format!("search_document: {text}"),
        }
    } else if lower.contains("nemotron") || lower.contains("e5") {
        match role {
            EmbeddingRole::Query => format!("query: {text}"),
            EmbeddingRole::Document => format!("passage: {text}"),
        }
    } else {
        text.to_string()
    }
}

#[must_use]
pub fn cosine_similarity(a: &[f32], b: &[f32]) -> f32 {
    if a.is_empty() || a.len() != b.len() {
        return 0.0;
    }
    let mut dot = 0.0_f32;
    let mut na = 0.0_f32;
    let mut nb = 0.0_f32;
    for (x, y) in a.iter().zip(b.iter()) {
        dot += x * y;
        na += x * x;
        nb += y * y;
    }
    let denom = na.sqrt() * nb.sqrt();
    if denom <= f32::EPSILON {
        0.0
    } else {
        dot / denom
    }
}

/// Local Embeddings Cache (`24-hex` SHA-256 prefix, model-resetting, `32`-text batches, `60s` cooldown -> keyword fallback).
pub struct EmbeddingsCache {
    path: PathBuf,
    persistence: Arc<PersistenceManager>,
    store: Mutex<EmbeddingsCacheStore>,
    cooldown_until: Mutex<Option<DateTime<Utc>>>,
}

impl EmbeddingsCache {
    #[must_use]
    pub fn new(path: PathBuf, persistence: Arc<PersistenceManager>) -> Self {
        Self {
            path,
            persistence,
            store: Mutex::new(EmbeddingsCacheStore::default()),
            cooldown_until: Mutex::new(None),
        }
    }

    pub async fn load(&self, active_model: &str) -> CoreResult<()> {
        let mut loaded = self
            .persistence
            .load_json_resilient::<EmbeddingsCacheStore>(&self.path, true)
            .await?
            .value;
        if loaded.model_id != active_model {
            loaded.model_id = active_model.to_string();
            loaded.vectors.clear();
        }
        *self.store.lock().await = loaded;
        Ok(())
    }

    pub async fn save(&self) -> CoreResult<()> {
        let snap = self.store.lock().await.clone();
        self.persistence.save_json_atomic(&self.path, &snap).await
    }

    pub async fn clear_and_set_model(&self, active_model: &str) -> CoreResult<()> {
        let mut guard = self.store.lock().await;
        guard.model_id = active_model.to_string();
        guard.vectors.clear();
        let snap = guard.clone();
        drop(guard);
        self.persistence.save_json_atomic(&self.path, &snap).await
    }

    pub async fn get_cached(&self, model_id: &str, text: &str) -> Option<Vec<f32>> {
        let guard = self.store.lock().await;
        if guard.model_id != model_id {
            return None;
        }
        let key = compute_embedding_key_24hex(text);
        guard.vectors.get(&key).cloned()
    }

    pub async fn put_cached(&self, model_id: &str, text: &str, vector: Vec<f32>) {
        let mut guard = self.store.lock().await;
        if guard.model_id != model_id {
            guard.model_id = model_id.to_string();
            guard.vectors.clear();
        }
        guard
            .vectors
            .insert(compute_embedding_key_24hex(text), vector);
    }

    pub async fn is_in_cooldown(&self, now: DateTime<Utc>) -> bool {
        self.cooldown_until
            .lock()
            .await
            .is_some_and(|until| now < until)
    }

    pub async fn trigger_failure_cooldown(&self, now: DateTime<Utc>) {
        *self.cooldown_until.lock().await =
            Some(now + Duration::seconds(EMBEDDING_FAILURE_COOLDOWN_SECS));
    }

    /// Resolves embeddings in batches of `32` (`<= 128` live / `<= 2,000` background),
    /// returning cached + newly computed vectors or falling back gracefully on cooldown/error.
    pub async fn embed_texts<F, Fut>(
        &self,
        model_id: &str,
        role: EmbeddingRole,
        texts: &[String],
        is_background: bool,
        now: DateTime<Utc>,
        embed_batch_fn: F,
    ) -> HashMap<String, Vec<f32>>
    where
        F: Fn(Vec<String>) -> Fut,
        Fut: std::future::Future<Output = CoreResult<Vec<Vec<f32>>>>,
    {
        let cap = if is_background {
            EMBEDDING_BACKGROUND_CAP
        } else {
            EMBEDDING_LIVE_CAP
        };
        let mut results = HashMap::new();
        let mut missing = Vec::new();

        for text in texts.iter().take(cap) {
            if let Some(vec) = self.get_cached(model_id, text).await {
                results.insert(text.clone(), vec);
            } else {
                missing.push(text.clone());
            }
        }

        if missing.is_empty() || self.is_in_cooldown(now).await {
            return results;
        }

        for chunk in missing.chunks(EMBEDDING_BATCH_SIZE) {
            let formatted: Vec<String> = chunk
                .iter()
                .map(|t| format_with_model_prefix(model_id, role, t))
                .collect();
            match embed_batch_fn(formatted).await {
                Ok(vecs) if vecs.len() == chunk.len() => {
                    for (raw, vec) in chunk.iter().zip(vecs) {
                        self.put_cached(model_id, raw, vec.clone()).await;
                        results.insert(raw.clone(), vec);
                    }
                }
                _ => {
                    self.trigger_failure_cooldown(now).await;
                    break;
                }
            }
        }
        results
    }
}

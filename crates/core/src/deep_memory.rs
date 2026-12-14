use std::collections::VecDeque;
use std::sync::atomic::{AtomicU64, Ordering};

use chrono::{DateTime, Duration, Utc};
use serde::{Deserialize, Serialize};
use tokio::sync::Mutex;

use crate::error::{CoreError, CoreResult};

pub const DEEP_MEMORY_VSOCK_PORT: u32 = 8888;
pub const DEEP_MEMORY_RAM_CAP_GIB: u32 = 3;
pub const DEEP_MEMORY_OMP_THREADS: u32 = 2;
pub const DEEP_MEMORY_CIRCUIT_FAILURES: u32 = 3;
pub const DEEP_MEMORY_PAUSE_SECS: i64 = 600; // 10 minutes
pub const DEEP_MEMORY_MEDIAN_BLOCK_MS: u64 = 1_500;
pub const DEEP_MEMORY_RETAIN_MIN_TURNS: usize = 4;
pub const DEEP_MEMORY_RETAIN_MIN_AGE_SECS: i64 = 600;
pub const DEEP_MEMORY_DOC_MAX_CHARS: usize = 12_000;
pub const DEEP_MEMORY_BATCH_MAX_DOCS: usize = 10;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DeepMemoryModelFileSpec {
    pub file_name: String,
    pub model_role: String,
    pub expected_bytes: u64,
    pub sha256: String,
}

/// The 7 ONNX/FlashRank model asset definitions (~245 MB total: `multilingual-e5-small` ONNX int8 + `ms-marco-MultiBERT-L-12` FlashRank).
#[must_use]
pub fn deep_memory_model_manifest() -> Vec<DeepMemoryModelFileSpec> {
    vec![
        DeepMemoryModelFileSpec {
            file_name: "multilingual-e5-small-int8.onnx".into(),
            model_role: "embedding".into(),
            expected_bytes: 118_000_000,
            sha256: "e500000000000000000000000000000000000000000000000000000000000001".into(),
        },
        DeepMemoryModelFileSpec {
            file_name: "multilingual-e5-small-tokenizer.json".into(),
            model_role: "embedding_tokenizer".into(),
            expected_bytes: 17_000_000,
            sha256: "e500000000000000000000000000000000000000000000000000000000000002".into(),
        },
        DeepMemoryModelFileSpec {
            file_name: "multilingual-e5-small-config.json".into(),
            model_role: "embedding_config".into(),
            expected_bytes: 2_048,
            sha256: "e500000000000000000000000000000000000000000000000000000000000003".into(),
        },
        DeepMemoryModelFileSpec {
            file_name: "ms-marco-MultiBERT-L-12-int8.onnx".into(),
            model_role: "reranker".into(),
            expected_bytes: 108_000_000,
            sha256: "f1a5000000000000000000000000000000000000000000000000000000000004".into(),
        },
        DeepMemoryModelFileSpec {
            file_name: "ms-marco-MultiBERT-L-12-tokenizer.json".into(),
            model_role: "reranker_tokenizer".into(),
            expected_bytes: 950_000,
            sha256: "f1a5000000000000000000000000000000000000000000000000000000000005".into(),
        },
        DeepMemoryModelFileSpec {
            file_name: "ms-marco-MultiBERT-L-12-vocab.txt".into(),
            model_role: "reranker_vocab".into(),
            expected_bytes: 995_000,
            sha256: "f1a5000000000000000000000000000000000000000000000000000000000006".into(),
        },
        DeepMemoryModelFileSpec {
            file_name: "ms-marco-MultiBERT-L-12-config.json".into(),
            model_role: "reranker_config".into(),
            expected_bytes: 1_536,
            sha256: "f1a5000000000000000000000000000000000000000000000000000000000007".into(),
        },
    ]
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DeepMemoryRecallResult {
    pub facts: Vec<String>,
    pub elapsed_ms: u64,
    pub fast: bool,
    pub clear_generation: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PendingRetainOp {
    pub id: String,
    pub doc_text: String,
    pub clear_generation: u64,
}

/// Deep Memory coordinator (Hindsight + pgvector on vsock `:8888`) with circuit breaker
/// and monotonic `clear_generation` race guard preventing stale callbacks from repopulating wiped UI/state.
pub struct DeepMemoryManager {
    clear_generation: AtomicU64,
    paused: Mutex<bool>,
    consecutive_failures: Mutex<u32>,
    circuit_open_until: Mutex<Option<DateTime<Utc>>>,
    recent_latencies_ms: Mutex<VecDeque<u64>>,
    pending_retains: Mutex<VecDeque<PendingRetainOp>>,
    recalled_facts: Mutex<Vec<String>>,
}

impl Default for DeepMemoryManager {
    fn default() -> Self {
        Self::new()
    }
}

impl DeepMemoryManager {
    #[must_use]
    pub fn new() -> Self {
        Self {
            clear_generation: AtomicU64::new(1),
            paused: Mutex::new(false),
            consecutive_failures: Mutex::new(0),
            circuit_open_until: Mutex::new(None),
            recent_latencies_ms: Mutex::new(VecDeque::with_capacity(5)),
            pending_retains: Mutex::new(VecDeque::with_capacity(200)),
            recalled_facts: Mutex::new(Vec::new()),
        }
    }

    #[must_use]
    pub fn current_clear_generation(&self) -> u64 {
        self.clear_generation.load(Ordering::SeqCst)
    }

    /// Increments monotonic `clear_generation`, wipes in-flight/cached facts & pending retains so
    /// any returning async recall/sync from an older generation is discarded on arrival.
    pub async fn clear_all_memories(&self) -> u64 {
        let mut pending = self.pending_retains.lock().await;
        let mut recalled = self.recalled_facts.lock().await;
        let next_gen = self.clear_generation.fetch_add(1, Ordering::SeqCst) + 1;
        pending.clear();
        recalled.clear();
        next_gen
    }

    pub async fn set_paused(&self, paused: bool) {
        *self.paused.lock().await = paused;
    }

    pub async fn is_paused(&self) -> bool {
        *self.paused.lock().await
    }

    /// Applies an async recall callback ONLY if `result.clear_generation == current_clear_generation()`.
    pub async fn accept_recall_if_fresh(&self, result: DeepMemoryRecallResult) -> bool {
        let mut recalled = self.recalled_facts.lock().await;
        if result.clear_generation != self.current_clear_generation() {
            return false;
        }
        *recalled = result.facts;
        true
    }

    pub async fn cached_facts(&self) -> Vec<String> {
        self.recalled_facts.lock().await.clone()
    }

    pub async fn queue_retain(&self, id: &str, doc_text: &str) {
        let clipped: String = doc_text.chars().take(DEEP_MEMORY_DOC_MAX_CHARS).collect();
        let mut q = self.pending_retains.lock().await;
        let gen = self.current_clear_generation();
        if q.len() >= 200 {
            q.pop_front();
        }
        q.push_back(PendingRetainOp {
            id: id.to_string(),
            doc_text: clipped,
            clear_generation: gen,
        });
    }

    pub async fn pending_retain_count(&self) -> usize {
        self.pending_retains.lock().await.len()
    }

    pub async fn should_skip_blocking_recall(&self, now: DateTime<Utc>) -> bool {
        if *self.paused.lock().await {
            return true;
        }
        if self
            .circuit_open_until
            .lock()
            .await
            .is_some_and(|until| now < until)
        {
            return true;
        }
        let lats = self.recent_latencies_ms.lock().await;
        if lats.len() == 5 {
            let mut sorted: Vec<u64> = lats.iter().copied().collect();
            sorted.sort_unstable();
            if sorted[2] > DEEP_MEMORY_MEDIAN_BLOCK_MS {
                return true;
            }
        }
        false
    }

    pub async fn record_call_success(&self, elapsed_ms: u64) {
        *self.consecutive_failures.lock().await = 0;
        *self.circuit_open_until.lock().await = None;
        let mut lats = self.recent_latencies_ms.lock().await;
        if lats.len() >= 5 {
            lats.pop_front();
        }
        lats.push_back(elapsed_ms);
    }

    pub async fn record_call_failure(&self, now: DateTime<Utc>) -> bool {
        let mut fails = self.consecutive_failures.lock().await;
        *fails += 1;
        if *fails >= DEEP_MEMORY_CIRCUIT_FAILURES {
            *self.circuit_open_until.lock().await =
                Some(now + Duration::seconds(DEEP_MEMORY_PAUSE_SECS));
            return true; // Circuit breaker tripped
        }
        false
    }

    pub async fn execute_recall<F, Fut>(
        &self,
        now: DateTime<Utc>,
        recall_fn: F,
    ) -> CoreResult<Option<DeepMemoryRecallResult>>
    where
        F: FnOnce(u64) -> Fut,
        Fut: std::future::Future<Output = CoreResult<(Vec<String>, u64)>>,
    {
        let started_gen = self.current_clear_generation();
        if self.should_skip_blocking_recall(now).await {
            return Ok(None);
        }
        match recall_fn(started_gen).await {
            Ok((facts, elapsed_ms)) => {
                self.record_call_success(elapsed_ms).await;
                let res = DeepMemoryRecallResult {
                    facts,
                    elapsed_ms,
                    fast: elapsed_ms <= DEEP_MEMORY_MEDIAN_BLOCK_MS,
                    clear_generation: started_gen,
                };
                if !self.accept_recall_if_fresh(res.clone()).await {
                    return Err(CoreError::Conflict(
                        "deep memory recall discarded due to concurrent clear_generation increment"
                            .into(),
                    ));
                }
                Ok(Some(res))
            }
            Err(e) => {
                self.record_call_failure(now).await;
                Err(e)
            }
        }
    }
}

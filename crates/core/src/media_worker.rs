use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;

use async_trait::async_trait;
use chrono::{DateTime, Duration, Utc};
use dictator_liberated_platform_common::{
    HostScriptsAndLocalMedia, MediaWorkerRequest, MediaWorkerResponse, PlatformError,
};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use tokio::sync::Mutex;

use crate::error::{CoreError, CoreResult};

pub const MAX_IMAGE_PIXELS: u64 = 40_000_000; // 40 MP
pub const MAX_IMAGE_DIM_PX: u32 = 16_384;
pub const MAX_VIDEO_DIM_PX: u32 = 1_280;
pub const MIN_LANG_CONFIDENCE: f32 = 0.5;
pub const WORKER_IDLE_REAP_SECS: i64 = 60;
pub const IMAGE_IPC_TIMEOUT_SECS: u64 = 90;
pub const VIDEO_IPC_EXTRA_SECS: u64 = 30;
pub const MAX_OCR_CHARS: usize = 6_000;
pub const MAX_VIDEO_MIDPOINTS: usize = 16;
pub const DEFAULT_VIDEO_MIDPOINTS: usize = 10;
pub const MAX_BRIEF_CACHE_ENTRIES: usize = 200;
pub const MAX_BRIEF_CHARS: usize = 600;

pub const UPLOAD_TOKEN_MIN_LEN: usize = 8;
pub const UPLOAD_TOKEN_MAX_LEN: usize = 64;
pub const MAX_CHUNK_BYTES: usize = 32 * 1024 * 1024;
pub const MAX_ASSEMBLED_BYTES: usize = 200 * 1024 * 1024;
pub const UPLOAD_FOLDER_SOFT_CAP_BYTES: usize = 600 * 1024 * 1024;
pub const PARTIAL_UPLOAD_MAX_AGE_SECS: i64 = 3_600;
pub const EVICT_FILE_MIN_AGE_SECS: i64 = 600;

/// Abstracts an out-of-process NDJSON media worker child session so supervisors can
/// reset buffers and retry once in a fresh process if the worker crashes mid-request.
#[async_trait]
pub trait MediaWorkerSessionBackend: Send + Sync {
    async fn send_ndjson_request(
        &self,
        request_id: u64,
        req: &MediaWorkerRequest,
    ) -> CoreResult<MediaWorkerResponse>;

    async fn reset_and_respawn(&self) -> CoreResult<()>;
}

/// Default backend delegating directly to `PlatformServices::scripts_media()`.
pub struct PlatformMediaWorkerBackend {
    inner: Arc<dyn HostScriptsAndLocalMedia>,
}

impl PlatformMediaWorkerBackend {
    #[must_use]
    pub fn new(inner: Arc<dyn HostScriptsAndLocalMedia>) -> Self {
        Self { inner }
    }
}

#[async_trait]
impl MediaWorkerSessionBackend for PlatformMediaWorkerBackend {
    async fn send_ndjson_request(
        &self,
        _request_id: u64,
        req: &MediaWorkerRequest,
    ) -> CoreResult<MediaWorkerResponse> {
        Ok(self.inner.invoke_media_worker(req.clone()).await?)
    }

    async fn reset_and_respawn(&self) -> CoreResult<()> {
        Ok(())
    }
}

/// Out-of-process NDJSON Media Worker Supervisor (Ch 11.3):
/// enforces image/video bounds, monotonic request IDs, idle reap (`60s`), and crash-restart single retry.
pub struct MediaWorkerSupervisor {
    backend: Arc<dyn MediaWorkerSessionBackend>,
    next_request_id: AtomicU64,
    state: Mutex<WorkerProcessState>,
}

#[derive(Debug, Clone, Default)]
struct WorkerProcessState {
    alive: bool,
    generation: u64,
    last_used_at: Option<DateTime<Utc>>,
    restart_count: u64,
}

impl MediaWorkerSupervisor {
    #[must_use]
    pub fn from_platform(scripts_media: Arc<dyn HostScriptsAndLocalMedia>) -> Self {
        Self::new(Arc::new(PlatformMediaWorkerBackend::new(scripts_media)))
    }

    #[must_use]
    pub fn new(backend: Arc<dyn MediaWorkerSessionBackend>) -> Self {
        Self {
            backend,
            next_request_id: AtomicU64::new(1),
            state: Mutex::new(WorkerProcessState::default()),
        }
    }

    pub async fn worker_generation(&self) -> u64 {
        self.state.lock().await.generation
    }

    pub async fn restart_count(&self) -> u64 {
        self.state.lock().await.restart_count
    }

    pub async fn is_alive(&self) -> bool {
        self.state.lock().await.alive
    }

    /// Reaps idle worker after 60 seconds of inactivity.
    pub async fn reap_if_idle(&self, now: DateTime<Utc>) -> bool {
        let mut st = self.state.lock().await;
        if st.alive
            && st
                .last_used_at
                .is_some_and(|t| (now - t).num_seconds() >= WORKER_IDLE_REAP_SECS)
        {
            st.alive = false;
            return true;
        }
        false
    }

    /// Validates media request bounds, dispatches with monotonic NDJSON ID, and retries once
    /// in a fresh worker process if the worker crashes mid-request.
    pub async fn execute(
        &self,
        req: MediaWorkerRequest,
        now: DateTime<Utc>,
    ) -> CoreResult<MediaWorkerResponse> {
        validate_media_request_bounds(&req)?;
        let req_id = self.next_request_id.fetch_add(1, Ordering::SeqCst);

        {
            let mut st = self.state.lock().await;
            if !st.alive {
                st.alive = true;
                st.generation += 1;
            }
            st.last_used_at = Some(now);
        }

        let first = self.backend.send_ndjson_request(req_id, &req).await;
        match first {
            Ok(resp) => Ok(sanitize_media_response(resp)),
            Err(err) if is_worker_crash_error(&err) => {
                // Close handles, reset buffers, respawn worker, and retry once.
                self.backend.reset_and_respawn().await?;
                {
                    let mut st = self.state.lock().await;
                    st.alive = true;
                    st.generation += 1;
                    st.restart_count += 1;
                    st.last_used_at = Some(now);
                }
                let retry_id = self.next_request_id.fetch_add(1, Ordering::SeqCst);
                let retry = self.backend.send_ndjson_request(retry_id, &req).await?;
                Ok(sanitize_media_response(retry))
            }
            Err(other) => Err(other),
        }
    }
}

fn is_worker_crash_error(err: &CoreError) -> bool {
    match err {
        CoreError::Io(_) => true,
        CoreError::Platform(PlatformError::Io(_)) => true,
        CoreError::Platform(PlatformError::Other(msg))
        | CoreError::Vm(msg)
        | CoreError::Proxy(msg) => {
            let l = msg.to_ascii_lowercase();
            l.contains("crash")
                || l.contains("eof")
                || l.contains("broken pipe")
                || l.contains("died")
        }
        _ => false,
    }
}

pub fn validate_media_request_bounds(req: &MediaWorkerRequest) -> CoreResult<()> {
    match req {
        MediaWorkerRequest::InspectImage { max_megapixels, .. } => {
            if *max_megapixels == 0 || (*max_megapixels as u64) * 1_000_000 > MAX_IMAGE_PIXELS {
                return Err(CoreError::InvalidInput(format!(
                    "image max_megapixels {max_megapixels} exceeds 40 MP bound"
                )));
            }
            Ok(())
        }
        MediaWorkerRequest::ExtractVideoFrames { max_dim, .. } => {
            if *max_dim == 0 || *max_dim > MAX_VIDEO_DIM_PX {
                return Err(CoreError::InvalidInput(format!(
                    "video max_dim {max_dim} exceeds {MAX_VIDEO_DIM_PX}px bound"
                )));
            }
            Ok(())
        }
        MediaWorkerRequest::DominantColors { count, .. } => {
            if *count == 0 || *count > 3 {
                return Err(CoreError::InvalidInput(
                    "dominant color count must be 1..=3".into(),
                ));
            }
            Ok(())
        }
        _ => Ok(()),
    }
}

pub fn validate_image_dimensions(width: u32, height: u32) -> CoreResult<()> {
    let pixels = u64::from(width) * u64::from(height);
    if pixels > MAX_IMAGE_PIXELS {
        return Err(CoreError::InvalidInput(format!(
            "image {width}x{height} ({pixels} px) exceeds 40 MP ceiling"
        )));
    }
    if width > MAX_IMAGE_DIM_PX || height > MAX_IMAGE_DIM_PX {
        return Err(CoreError::InvalidInput(format!(
            "image dimension exceeds {MAX_IMAGE_DIM_PX}px cap"
        )));
    }
    Ok(())
}

fn sanitize_media_response(resp: MediaWorkerResponse) -> MediaWorkerResponse {
    match resp {
        MediaWorkerResponse::OcrResult { text } => MediaWorkerResponse::OcrResult {
            text: text.chars().take(MAX_OCR_CHARS).collect(),
        },
        MediaWorkerResponse::LanguageDetect {
            language,
            confidence,
        } => {
            if confidence < MIN_LANG_CONFIDENCE {
                MediaWorkerResponse::LanguageDetect {
                    language: None,
                    confidence,
                }
            } else {
                MediaWorkerResponse::LanguageDetect {
                    language,
                    confidence,
                }
            }
        }
        MediaWorkerResponse::DominantColors { hex_colors } => MediaWorkerResponse::DominantColors {
            hex_colors: hex_colors.into_iter().take(3).collect(),
        },
        other => other,
    }
}

/// Computes video midpoint sample timestamps and tolerance for timestamp deduplication (Ch 11.3.2).
#[must_use]
pub fn compute_video_sample_midpoints(
    duration_ms: u64,
    requested_frames: usize,
) -> (Vec<u64>, u64) {
    let frames = requested_frames.clamp(1, MAX_VIDEO_MIDPOINTS);
    if duration_ms == 0 {
        return (vec![0], 0);
    }
    let step = duration_ms as f64 / frames as f64;
    let pts = (0..frames)
        .map(|i| ((i as f64 + 0.5) * step).round() as u64)
        .collect();
    let tolerance_ms = (duration_ms / (2 * frames as u64)).min(1_000);
    (pts, tolerance_ms)
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CachedMediaBrief {
    pub mime: String,
    pub sha256_hex: String,
    pub brief: String,
}

#[derive(Debug, Default)]
pub struct MediaBriefCache {
    entries: BTreeMap<String, CachedMediaBrief>,
    order: Vec<String>,
}

impl MediaBriefCache {
    #[must_use]
    pub fn cache_key(mime: &str, bytes: &[u8]) -> (String, String) {
        let sha = hex::encode(Sha256::digest(bytes));
        (format!("{mime}:{sha}"), sha)
    }

    pub fn insert(&mut self, mime: &str, bytes: &[u8], brief: &str) {
        let (key, sha) = Self::cache_key(mime, bytes);
        let clipped: String = brief.chars().take(MAX_BRIEF_CHARS).collect();
        if !self.entries.contains_key(&key) {
            if self.order.len() >= MAX_BRIEF_CACHE_ENTRIES {
                let oldest = self.order.remove(0);
                self.entries.remove(&oldest);
            }
            self.order.push(key.clone());
        }
        self.entries.insert(
            key,
            CachedMediaBrief {
                mime: mime.to_string(),
                sha256_hex: sha,
                brief: clipped,
            },
        );
    }

    #[must_use]
    pub fn get(&self, mime: &str, bytes: &[u8]) -> Option<&CachedMediaBrief> {
        let (key, _) = Self::cache_key(mime, bytes);
        self.entries.get(&key)
    }
}

#[derive(Debug, Clone)]
struct PartialUpload {
    token: String,
    extension: String,
    bytes: Vec<u8>,
    updated_at: DateTime<Utc>,
}

/// Manages chunked video/audio uploads (`8..=64` ASCII alnum token, `<= 32 MiB` chunks,
/// `<= 200 MiB` assembled, `600 MiB` folder soft cap, `1h` partial sweep).
pub struct ChunkedUploadManager {
    staging_dir: PathBuf,
    partials: BTreeMap<String, PartialUpload>,
}

impl ChunkedUploadManager {
    #[must_use]
    pub fn new(staging_dir: PathBuf) -> Self {
        Self {
            staging_dir,
            partials: BTreeMap::new(),
        }
    }

    pub fn validate_token(token: &str) -> CoreResult<()> {
        if !(UPLOAD_TOKEN_MIN_LEN..=UPLOAD_TOKEN_MAX_LEN).contains(&token.len())
            || !token.bytes().all(|b| b.is_ascii_alphanumeric())
        {
            return Err(CoreError::InvalidInput(
                "upload token must be 8..=64 ASCII alphanumerics".into(),
            ));
        }
        Ok(())
    }

    pub fn append_chunk(
        &mut self,
        token: &str,
        offset: usize,
        chunk: &[u8],
        extension: Option<&str>,
        final_chunk: bool,
        now: DateTime<Utc>,
    ) -> CoreResult<Option<PathBuf>> {
        Self::validate_token(token)?;
        if chunk.len() > MAX_CHUNK_BYTES {
            return Err(CoreError::InvalidInput(
                "decoded upload chunk exceeds 32 MiB".into(),
            ));
        }
        self.sweep_stale(now);

        if offset == 0 {
            let ext = extension
                .unwrap_or("mp4")
                .trim_start_matches('.')
                .chars()
                .filter(char::is_ascii_alphanumeric)
                .take(8)
                .collect::<String>();
            self.partials.insert(
                token.to_string(),
                PartialUpload {
                    token: token.to_string(),
                    extension: if ext.is_empty() { "mp4".into() } else { ext },
                    bytes: Vec::new(),
                    updated_at: now,
                },
            );
        }

        let current_total: usize = self.partials.values().map(|p| p.bytes.len()).sum();
        if current_total + chunk.len() > UPLOAD_FOLDER_SOFT_CAP_BYTES {
            self.evict_over_cap(now, chunk.len());
        }

        let entry = self.partials.get_mut(token).ok_or_else(|| {
            CoreError::InvalidInput("chunk offset != 0 for unknown upload token".into())
        })?;
        if offset != entry.bytes.len() {
            return Err(CoreError::Conflict(format!(
                "chunk offset mismatch: expected {}, got {offset}",
                entry.bytes.len()
            )));
        }
        if entry.bytes.len() + chunk.len() > MAX_ASSEMBLED_BYTES {
            self.partials.remove(token);
            return Err(CoreError::QuotaExceeded(
                "assembled upload exceeds 200 MiB ceiling".into(),
            ));
        }
        entry.bytes.extend_from_slice(chunk);
        entry.updated_at = now;

        if !final_chunk {
            return Ok(None);
        }
        let finished = self.partials.remove(token).expect("present");
        std::fs::create_dir_all(&self.staging_dir)?;
        let out_path = self.staging_dir.join(format!(
            "{}_{}.{}",
            finished.token,
            uuid::Uuid::new_v4(),
            finished.extension
        ));
        std::fs::write(&out_path, &finished.bytes)?;
        Ok(Some(out_path))
    }

    pub fn sweep_stale(&mut self, now: DateTime<Utc>) {
        let cutoff = now - Duration::seconds(PARTIAL_UPLOAD_MAX_AGE_SECS);
        self.partials.retain(|_, p| p.updated_at >= cutoff);
    }

    fn evict_over_cap(&mut self, now: DateTime<Utc>, incoming_bytes: usize) {
        let evict_cutoff = now - Duration::seconds(EVICT_FILE_MIN_AGE_SECS);
        while self.partials.values().map(|p| p.bytes.len()).sum::<usize>() + incoming_bytes
            > UPLOAD_FOLDER_SOFT_CAP_BYTES
        {
            let oldest = self
                .partials
                .values()
                .filter(|p| p.updated_at <= evict_cutoff)
                .min_by_key(|p| p.updated_at)
                .map(|p| p.token.clone());
            let Some(tok) = oldest else {
                break;
            };
            self.partials.remove(&tok);
        }
    }
}

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;

use chrono::{DateTime, Duration, Utc};
use dictator_liberated_platform_common::{PlatformServices, VisualCompanionShm};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use tokio::sync::Mutex;

use crate::dictation::asr_racing::{encode_whisper_wav_16khz, EngineAvailability};
use crate::dictation::config::DictationConfig;
use crate::dictation::gesture_sm::GestureInput;
use crate::dictation::hud_state::HudSnapshot;
use crate::dictation::ring_buffer::CANONICAL_SAMPLE_RATE_HZ;
use crate::dictation::session_sm::{DictationSessionCoordinator, SessionCapturePhase};
use crate::ipc_server::{IpcRequest, IpcResponse, IpcRouteDelegate, PeerScope};
use crate::strict_json::parse_strict_json_bytes;

pub const DIAGNOSTICS_MODE_DURATION_MINS: i64 = 30;
pub const MAX_INJECTED_AUDIO_SECS: usize = 60;
pub const TRAILING_SILENCE_MS: usize = 400;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DictationDiagnosticsStatus {
    pub enabled: bool,
    pub onboarding_completed: bool,
    pub diagnostics_mode_until: Option<DateTime<Utc>>,
    pub phase: crate::dictation::session_sm::SessionCapturePhase,
    pub hud: HudSnapshot,
    pub gap_warn_count: u64,
    pub ring_samples: usize,
    pub visual_companion_attached: bool,
}

/// Local Control IPC route handler for `/v1/dictation/*` (Ch 12.7).
pub struct DictationDiagnosticsApi {
    coordinator: Arc<Mutex<DictationSessionCoordinator>>,
    platform: Arc<dyn PlatformServices>,
    visual_companion: Option<Arc<dyn VisualCompanionShm>>,
    diagnostics_mode_until: Mutex<Option<DateTime<Utc>>>,
    availability: Mutex<EngineAvailability>,
    next_injected_chunk_start_ms: AtomicU64,
}

impl DictationDiagnosticsApi {
    #[must_use]
    pub fn new(
        config: DictationConfig,
        platform: Arc<dyn PlatformServices>,
        visual_companion: Option<Arc<dyn VisualCompanionShm>>,
        availability: EngineAvailability,
    ) -> Self {
        let coord = DictationSessionCoordinator::new(config, platform.clone(), false, false);
        Self {
            coordinator: Arc::new(Mutex::new(coord)),
            platform,
            visual_companion,
            diagnostics_mode_until: Mutex::new(None),
            availability: Mutex::new(availability),
            next_injected_chunk_start_ms: AtomicU64::new(0),
        }
    }

    pub async fn status(&self, now: DateTime<Utc>) -> DictationDiagnosticsStatus {
        let mut diag_until = self.diagnostics_mode_until.lock().await;
        if diag_until.is_some_and(|u| now >= u) {
            *diag_until = None;
        }
        let coord = self.coordinator.lock().await;
        DictationDiagnosticsStatus {
            enabled: coord.config.enabled,
            onboarding_completed: coord.config.onboarding.completed,
            diagnostics_mode_until: *diag_until,
            phase: coord.phase(),
            hud: coord.hud.snapshot().clone(),
            gap_warn_count: coord.ring_buffer.gap_warn_count,
            ring_samples: coord.ring_buffer.len(),
            visual_companion_attached: self.visual_companion.is_some(),
        }
    }

    pub async fn handle_dictation_route(
        &self,
        req: &IpcRequest,
        now: DateTime<Utc>,
    ) -> Option<IpcResponse> {
        if !req.path.starts_with("/v1/dictation/") && req.path != "/v1/dictation" {
            return None;
        }
        let sub = req
            .path
            .trim_start_matches("/v1/dictation")
            .trim_start_matches('/');
        match (req.method.as_str(), sub) {
            ("GET", "status") | ("GET", "") => {
                let st = self.status(now).await;
                Some(IpcResponse::json(200, &json!(st)))
            }
            ("POST", "diagnostics-mode") => {
                let until = now + Duration::minutes(DIAGNOSTICS_MODE_DURATION_MINS);
                *self.diagnostics_mode_until.lock().await = Some(until);
                Some(IpcResponse::json(
                    200,
                    &json!({"ok": true, "diagnostics_mode_until": until}),
                ))
            }
            ("POST", "start") => {
                let avail = self.availability.lock().await.clone();
                let mut coord = self.coordinator.lock().await;
                if let Err(e) = coord.begin_armed(&avail, now).await {
                    return Some(IpcResponse::json(500, &json!({"error": e.to_string()})));
                }
                if let Err(e) = coord.promote_to_recording(now).await {
                    return Some(IpcResponse::json(500, &json!({"error": e.to_string()})));
                }
                Some(IpcResponse::json(
                    200,
                    &json!({"ok": true, "phase": coord.phase()}),
                ))
            }
            ("POST", "stop") => {
                let avail = self.availability.lock().await.clone();
                let mut coord = self.coordinator.lock().await;
                let _ = coord.finish_capture(now).await;
                let sid = coord
                    .finalize_tail_and_submit(&avail, now)
                    .await
                    .ok()
                    .flatten();
                Some(IpcResponse::json(
                    200,
                    &json!({"ok": true, "session_id": sid}),
                ))
            }
            ("POST", "toggle") => {
                let avail = self.availability.lock().await.clone();
                let mut coord = self.coordinator.lock().await;
                if matches!(
                    coord.phase(),
                    SessionCapturePhase::Armed | SessionCapturePhase::Recording
                ) {
                    let _ = coord.finish_capture(now).await;
                    let sid = coord
                        .finalize_tail_and_submit(&avail, now)
                        .await
                        .ok()
                        .flatten();
                    Some(IpcResponse::json(
                        200,
                        &json!({"ok": true, "action": "stopped", "phase": coord.phase(), "session_id": sid}),
                    ))
                } else {
                    if let Err(e) = coord.begin_armed(&avail, now).await {
                        return Some(IpcResponse::json(500, &json!({"error": e.to_string()})));
                    }
                    if let Err(e) = coord.promote_to_recording(now).await {
                        return Some(IpcResponse::json(500, &json!({"error": e.to_string()})));
                    }
                    Some(IpcResponse::json(
                        200,
                        &json!({"ok": true, "action": "started", "phase": coord.phase()}),
                    ))
                }
            }
            ("POST", "cancel") => {
                let mut coord = self.coordinator.lock().await;
                let _ = coord.discard_capture(true, now).await;
                Some(IpcResponse::json(
                    200,
                    &json!({"ok": true, "phase": coord.phase()}),
                ))
            }
            ("POST", "press") => {
                let avail = self.availability.lock().await.clone();
                let mut coord = self.coordinator.lock().await;
                let ts_ns = (now.timestamp_nanos_opt().unwrap_or(0)).max(0) as u64;
                let _ = coord
                    .process_gesture_input(
                        GestureInput::ModifierChanged {
                            modifiers: crate::dictation::gesture_sm::MOD_ALT,
                            side_mask: 0,
                            timestamp_ns: ts_ns,
                        },
                        &avail,
                        now,
                    )
                    .await;
                Some(IpcResponse::json(
                    200,
                    &json!({"ok": true, "phase": coord.phase()}),
                ))
            }
            ("POST", "release") => {
                let avail = self.availability.lock().await.clone();
                let mut coord = self.coordinator.lock().await;
                let ts_ns = (now.timestamp_nanos_opt().unwrap_or(0)).max(0) as u64;
                let _ = coord
                    .process_gesture_input(
                        GestureInput::ModifierChanged {
                            modifiers: 0,
                            side_mask: 0,
                            timestamp_ns: ts_ns,
                        },
                        &avail,
                        now,
                    )
                    .await;
                Some(IpcResponse::json(
                    200,
                    &json!({"ok": true, "phase": coord.phase()}),
                ))
            }
            ("POST", "inject-audio") => {
                let body = match parse_strict_json_bytes(&req.body) {
                    Ok(v) => v,
                    Err(e) => {
                        return Some(IpcResponse::json(400, &json!({"error": e.to_string()})))
                    }
                };
                let max_samples = MAX_INJECTED_AUDIO_SECS * CANONICAL_SAMPLE_RATE_HZ;
                let mut samples: Vec<f32> = body
                    .get("samples")
                    .and_then(Value::as_array)
                    .map(|arr| {
                        arr.iter()
                            .take(max_samples)
                            .filter_map(|v| v.as_f64().map(|f| f as f32))
                            .collect()
                    })
                    .unwrap_or_default();
                let silence_samples = (TRAILING_SILENCE_MS * CANONICAL_SAMPLE_RATE_HZ) / 1000;
                samples.resize(samples.len() + silence_samples, 0.0);

                let mut coord = self.coordinator.lock().await;
                let prev_ms = self.next_injected_chunk_start_ms.load(Ordering::SeqCst);
                let start_ms = prev_ms.max(coord.ring_buffer.next_chunk_start_ms());
                coord.ring_buffer.push_chunk(start_ms, &samples, false);
                let dur_ms =
                    ((samples.len() as u64).saturating_mul(1000)) / (CANONICAL_SAMPLE_RATE_HZ as u64);
                self.next_injected_chunk_start_ms
                    .store(start_ms.saturating_add(dur_ms.max(1)), Ordering::SeqCst);
                coord.push_capture_audio(&samples);
                Some(IpcResponse::json(
                    200,
                    &json!({"ok": true, "injected_samples": samples.len()}),
                ))
            }
            ("GET", "export-wav") => {
                let coord = self.coordinator.lock().await;
                let samples = coord.ring_buffer.snapshot_trailing_ms(10_000);
                match encode_whisper_wav_16khz(&samples) {
                    Ok(wav) => Some(IpcResponse {
                        status: 200,
                        content_type: "audio/wav",
                        headers: std::collections::BTreeMap::new(),
                        body: wav,
                    }),
                    Err(e) => Some(IpcResponse::json(500, &json!({"error": e.to_string()}))),
                }
            }
            ("GET", "hud-snapshot") => {
                let coord = self.coordinator.lock().await;
                Some(IpcResponse::json(200, &json!(coord.hud.snapshot())))
            }
            ("GET", "caret-probe") => match self
                .platform
                .input_accessibility()
                .query_focus_snapshot(300)
                .await
            {
                Ok(snap) => Some(IpcResponse::json(200, &json!(snap))),
                Err(e) => Some(IpcResponse::json(500, &json!({"error": e.to_string()}))),
            },
            ("POST", "visual-cue") => {
                if let Some(shm) = &self.visual_companion {
                    let st = self.status(now).await;
                    let _ = shm.publish_status_frame(&json!(st)).await;
                    Some(IpcResponse::json(
                        200,
                        &json!({"ok": true, "published": true}),
                    ))
                } else {
                    Some(IpcResponse::json(
                        200,
                        &json!({"ok": true, "published": false, "reason": "VisualCompanionShm not attached"}),
                    ))
                }
            }
            ("GET", "visual-status") => Some(IpcResponse::json(
                200,
                &json!({"attached": self.visual_companion.is_some()}),
            )),
            ("POST", "test-keys") => {
                let _ = self
                    .platform
                    .input_accessibility()
                    .send_chord_breaker()
                    .await;
                Some(IpcResponse::json(200, &json!({"ok": true})))
            }
            _ => Some(IpcResponse::json(
                404,
                &json!({"error": "unknown dictation diagnostics route", "path": req.path}),
            )),
        }
    }
}

#[async_trait::async_trait]
impl IpcRouteDelegate for DictationDiagnosticsApi {
    async fn handle_active_route(&self, req: &IpcRequest, scope: PeerScope) -> Option<IpcResponse> {
        if scope < PeerScope::Full {
            return None;
        }
        self.handle_dictation_route(req, Utc::now()).await
    }
}

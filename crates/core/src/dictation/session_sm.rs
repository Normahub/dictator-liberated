use std::collections::VecDeque;
use std::sync::Arc;

use chrono::{DateTime, Utc};
use dictator_liberated_platform_common::{
    OsPermissionKind, PermissionGrantState, PlatformServices, SilencedOutputToken,
    VmViewportSession,
};
use serde::{Deserialize, Serialize};

use crate::dictation::asr_racing::{
    resolve_candidate_locales, select_recognition_plan, EngineAvailability, EngineBlockingReason,
    MultiLocaleRacer, RecognitionPlan,
};
use crate::dictation::chimes::{synthesize_chime, ChimeKind, DoneToneGate, SynthesizedChime};
use crate::dictation::cleanup_validator::CleanupCircuitBreaker;
use crate::dictation::config::{DictationConfig, ShortcutMode};
use crate::dictation::gesture_sm::{GestureAction, GestureInput, GestureStateMachine};
use crate::dictation::hud_state::HudStateMachine;
use crate::dictation::insertion_router::{
    route_final_insertion, InsertionContext, InsertionOutcome, CLIPBOARD_RESTORE_DELAY_MS,
};
use crate::dictation::ring_buffer::{
    analyze_pre_release_audio, select_audio_input_device, should_reject_silence,
    AudioRingBuffer16k, MAX_RECORDING_SECS, PRE_ROLL_MS,
};
use crate::error::CoreResult;

pub const ARMED_INTENTIONAL_MS: i64 = 300;
pub const OUTPUT_SILENCER_DELAY_MS: i64 = 350;
pub const MAX_ACTIVE_PRE_RELEASE_SAMPLES: usize = (MAX_RECORDING_SECS as usize) * 16_000;
pub const MAX_ACTIVE_TAIL_SAMPLES: usize = 60 * 16_000;
pub const MAX_FIFO_JOBS: usize = 32;
pub const MAX_EMITTED_CHIMES: usize = 128;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SessionCapturePhase {
    Idle,
    Armed,
    Recording,
    Finishing,
}

#[derive(Debug, Clone, PartialEq)]
pub struct TranscriptionJob {
    pub session_id: u64,
    pub pre_release_samples: Vec<f32>,
    pub tail_samples: Vec<f32>,
    pub plan: RecognitionPlan,
    pub completed_text: Option<String>,
}

/// Dictation Session State Machine & Coordinator (Ch 12.3):
/// connects `GestureStateMachine`, 10s `AudioRingBuffer16k`, warm/cold mic & 350ms output silencer,
/// multi-locale ASR racing, cleanup breaker, insertion router, chimes, and HUD state.
pub struct DictationSessionCoordinator {
    pub config: DictationConfig,
    pub platform: Arc<dyn PlatformServices>,
    pub gesture_sm: GestureStateMachine,
    pub ring_buffer: AudioRingBuffer16k,
    pub hud: HudStateMachine,
    pub cleanup_breaker: CleanupCircuitBreaker,
    pub done_gate: DoneToneGate,
    phase: SessionCapturePhase,
    next_session_id: u64,
    active_session_id: Option<u64>,
    armed_at: Option<DateTime<Utc>>,
    recording_started_at: Option<DateTime<Utc>>,
    silenced_output: Option<SilencedOutputToken>,
    silencer_pending_since: Option<DateTime<Utc>>,
    active_pre_release: Vec<f32>,
    active_tail: Vec<f32>,
    deferred_start_queued: bool,
    fifo_jobs: VecDeque<TranscriptionJob>,
    emitted_chimes: VecDeque<ChimeKind>,
    active_plan: Option<RecognitionPlan>,
    pub active_racer: Option<MultiLocaleRacer>,
    vm_takeover_active: bool,
    viewport_session: Option<Arc<dyn VmViewportSession>>,
}

impl DictationSessionCoordinator {
    #[must_use]
    pub fn new(
        config: DictationConfig,
        platform: Arc<dyn PlatformServices>,
        reduce_motion: bool,
        dark_mode: bool,
    ) -> Self {
        let gesture_sm = GestureStateMachine::new(
            config.primary_shortcut.clone(),
            config.cancel_shortcut.clone(),
            config.shortcut_mode,
            config.tap_or_hold_in_tap_mode,
        );
        let hud = HudStateMachine::new(
            config.hud_position,
            config.hud_placement,
            config.processing_style,
            reduce_motion,
            dark_mode,
        );
        Self {
            config,
            platform,
            gesture_sm,
            ring_buffer: AudioRingBuffer16k::new(),
            hud,
            cleanup_breaker: CleanupCircuitBreaker::default(),
            done_gate: DoneToneGate::default(),
            phase: SessionCapturePhase::Idle,
            next_session_id: 1,
            active_session_id: None,
            armed_at: None,
            recording_started_at: None,
            silenced_output: None,
            silencer_pending_since: None,
            active_pre_release: Vec::new(),
            active_tail: Vec::new(),
            deferred_start_queued: false,
            fifo_jobs: VecDeque::new(),
            emitted_chimes: VecDeque::new(),
            active_plan: None,
            active_racer: None,
            vm_takeover_active: false,
            viewport_session: None,
        }
    }

    pub fn set_vm_takeover_active(&mut self, active: bool) {
        self.vm_takeover_active = active;
    }

    pub fn attach_viewport_session(&mut self, session: Arc<dyn VmViewportSession>) {
        self.viewport_session = Some(session);
    }

    #[must_use]
    pub fn phase(&self) -> SessionCapturePhase {
        self.phase
    }

    #[must_use]
    pub fn fifo_job_ids(&self) -> Vec<u64> {
        self.fifo_jobs.iter().map(|j| j.session_id).collect()
    }

    #[must_use]
    pub fn take_emitted_chimes(&mut self) -> Vec<ChimeKind> {
        self.emitted_chimes.drain(..).collect()
    }

    #[must_use]
    pub fn is_mic_kept_warm(&self) -> bool {
        !self.config.release_mic_when_idle
    }

    pub async fn select_preferred_mic_uid(&self) -> CoreResult<Option<String>> {
        let devices = self.platform.audio().list_input_devices().await?;
        let lid = self.platform.audio().lid_state().await?;
        Ok(select_audio_input_device(
            &devices,
            self.config.preferred_mic_uid.as_deref(),
            self.config.avoid_bluetooth,
            lid,
        )
        .map(|d| d.uid.clone()))
    }

    pub async fn process_gesture_input(
        &mut self,
        input: GestureInput,
        avail: &EngineAvailability,
        now: DateTime<Utc>,
    ) -> CoreResult<()> {
        let actions = self.gesture_sm.handle_input(input);
        for action in actions {
            match action {
                GestureAction::Start { .. } => {
                    self.begin_armed(avail, now).await?;
                }
                GestureAction::Finish { .. } => {
                    self.finish_capture(now).await?;
                }
                GestureAction::Discard { .. } => {
                    self.discard_capture(false, now).await?;
                }
                GestureAction::Cancel { via_shortcut, .. } => {
                    self.discard_capture(via_shortcut, now).await?;
                }
                GestureAction::EmitChordBreaker => {
                    let _ = self
                        .platform
                        .input_accessibility()
                        .send_chord_breaker()
                        .await;
                }
            }
        }
        Ok(())
    }

    pub async fn begin_armed(
        &mut self,
        avail: &EngineAvailability,
        now: DateTime<Utc>,
    ) -> CoreResult<()> {
        if self.phase == SessionCapturePhase::Finishing {
            self.deferred_start_queued = true;
            return Ok(());
        }
        if self.phase != SessionCapturePhase::Idle {
            return Ok(());
        }

        let locales = resolve_candidate_locales(
            self.config.locale.as_deref(),
            self.config.last_detected_language.as_deref(),
            &["en-US".into()],
            &[],
        );
        match select_recognition_plan(self.config.engine, &locales, avail) {
            Ok(plan) => {
                self.active_racer = Some(MultiLocaleRacer::new(&plan.candidate_locales));
                self.active_plan = Some(plan);
            }
            Err(_reason) => {
                self.active_plan = None;
                self.active_racer = None;
                self.active_session_id = None;
                self.active_pre_release.clear();
                self.active_tail.clear();
                self.phase = SessionCapturePhase::Armed;
                self.armed_at = Some(now);
                self.hud.arm(now);
                return Ok(());
            }
        }

        let sid = self.next_session_id;
        self.next_session_id += 1;
        self.active_session_id = Some(sid);
        self.phase = SessionCapturePhase::Armed;
        self.armed_at = Some(now);
        self.active_pre_release = self.ring_buffer.snapshot_trailing_ms(PRE_ROLL_MS);
        self.active_tail.clear();
        self.hud.arm(now);
        Ok(())
    }

    /// Promotes Armed -> Recording on 300ms timer or explicit API start, opening cold mic & queuing silencer.
    pub async fn promote_to_recording(&mut self, now: DateTime<Utc>) -> CoreResult<()> {
        if self.phase != SessionCapturePhase::Armed {
            return Ok(());
        }
        if self.active_plan.is_none() {
            // 300ms intentional press with no available engine -> error tone + HUD error
            self.play_chime(ChimeKind::Error);
            self.hud
                .enter_error_silence(Some("No speech engine ready".into()), now);
            self.phase = SessionCapturePhase::Idle;
            self.armed_at = None;
            return Ok(());
        }

        let _ = self.select_preferred_mic_uid().await?;
        self.phase = SessionCapturePhase::Recording;
        self.recording_started_at = Some(now);
        self.hud.start_listening(now);
        self.play_chime(ChimeKind::Start);
        if self.config.mute_other_audio {
            self.silencer_pending_since = Some(now);
        }
        Ok(())
    }

    pub fn push_capture_audio(&mut self, samples_16k: &[f32]) {
        match self.phase {
            SessionCapturePhase::Armed | SessionCapturePhase::Recording => {
                self.active_pre_release.extend_from_slice(samples_16k);
                if self.active_pre_release.len() > MAX_ACTIVE_PRE_RELEASE_SAMPLES {
                    let excess = self.active_pre_release.len() - MAX_ACTIVE_PRE_RELEASE_SAMPLES;
                    self.active_pre_release.drain(..excess);
                }
            }
            SessionCapturePhase::Finishing => {
                self.active_tail.extend_from_slice(samples_16k);
                if self.active_tail.len() > MAX_ACTIVE_TAIL_SAMPLES {
                    let excess = self.active_tail.len() - MAX_ACTIVE_TAIL_SAMPLES;
                    self.active_tail.drain(..excess);
                }
            }
            SessionCapturePhase::Idle => {}
        }
    }

    /// Periodic tick advancing 300ms Armed promotion, 350ms output silencer, 15m safety cap, and HUD timers.
    pub async fn tick(&mut self, now: DateTime<Utc>) -> CoreResult<()> {
        self.hud.tick(now);

        if self.phase == SessionCapturePhase::Armed {
            if let Some(armed) = self.armed_at {
                if (now - armed).num_milliseconds() >= ARMED_INTENTIONAL_MS {
                    self.promote_to_recording(now).await?;
                }
            }
        }

        if self.phase == SessionCapturePhase::Recording {
            if let Some(since) = self.silencer_pending_since {
                if (now - since).num_milliseconds() >= OUTPUT_SILENCER_DELAY_MS {
                    self.silencer_pending_since = None;
                    if let Ok(tok) = self.platform.audio().mute_default_output_verified().await {
                        self.silenced_output = Some(tok);
                    }
                }
            }
            if let Some(started) = self.recording_started_at {
                if (now - started).num_seconds() >= MAX_RECORDING_SECS as i64 {
                    self.finish_capture(now).await?;
                }
            }
        }
        Ok(())
    }

    pub async fn finish_capture(&mut self, now: DateTime<Utc>) -> CoreResult<()> {
        match self.phase {
            SessionCapturePhase::Armed => {
                let elapsed = self.armed_at.map_or(0, |a| (now - a).num_milliseconds());
                if elapsed < ARMED_INTENTIONAL_MS {
                    return self.discard_capture(false, now).await;
                }
                self.promote_to_recording(now).await?;
            }
            SessionCapturePhase::Recording => {}
            _ => return Ok(()),
        }

        self.restore_output_if_silenced().await;
        self.done_gate.mark_speech_stopped(now);

        if should_reject_silence(&self.active_pre_release) {
            self.active_pre_release.clear();
            self.active_tail.clear();
            self.active_session_id = None;
            self.phase = SessionCapturePhase::Idle;
            self.hud.hide_immediately();
            return Ok(());
        }

        self.phase = SessionCapturePhase::Finishing;
        self.play_chime(ChimeKind::Stop);
        Ok(())
    }

    /// Completes tail capture and submits job into FIFO queue (replaying deferred start if queued).
    pub async fn finalize_tail_and_submit(
        &mut self,
        avail: &EngineAvailability,
        now: DateTime<Utc>,
    ) -> CoreResult<Option<u64>> {
        if self.phase != SessionCapturePhase::Finishing {
            return Ok(None);
        }
        let sid = self.active_session_id.take().unwrap_or(0);
        let plan = self.active_plan.take().unwrap_or(RecognitionPlan {
            primary: crate::dictation::asr_racing::AsrEngineKind::VmWhisper,
            backup: None,
            candidate_locales: vec!["en-US".into()],
        });
        let job = TranscriptionJob {
            session_id: sid,
            pre_release_samples: std::mem::take(&mut self.active_pre_release),
            tail_samples: std::mem::take(&mut self.active_tail),
            plan,
            completed_text: None,
        };
        while self.fifo_jobs.len() >= MAX_FIFO_JOBS {
            self.fifo_jobs.pop_front();
        }
        self.fifo_jobs.push_back(job);
        self.phase = SessionCapturePhase::Idle;
        self.recording_started_at = None;
        self.hud.enter_cleanup(now);

        if self.deferred_start_queued {
            self.deferred_start_queued = false;
            self.begin_armed(avail, now).await?;
        }
        Ok(Some(sid))
    }

    pub async fn discard_capture(
        &mut self,
        user_initiated_cancel: bool,
        _now: DateTime<Utc>,
    ) -> CoreResult<()> {
        self.restore_output_if_silenced().await;
        self.active_pre_release.clear();
        self.active_tail.clear();
        self.active_session_id = None;
        self.active_plan = None;
        self.active_racer = None;
        self.armed_at = None;
        self.recording_started_at = None;
        self.phase = SessionCapturePhase::Idle;
        self.hud.hide_immediately();
        if user_initiated_cancel {
            self.play_chime(ChimeKind::Cancel);
        }
        Ok(())
    }

    /// Completes the head FIFO job if it matches `session_id`, guaranteeing strict FIFO insertion order.
    pub async fn flush_completed_job(
        &mut self,
        session_id: u64,
        text: &str,
        origin_app_pid: u32,
        now: DateTime<Utc>,
    ) -> CoreResult<Option<InsertionOutcome>> {
        let Some(front) = self.fifo_jobs.front() else {
            return Ok(None);
        };
        if front.session_id != session_id {
            if let Some(slot) = self
                .fifo_jobs
                .iter_mut()
                .find(|j| j.session_id == session_id)
            {
                slot.completed_text = Some(text.to_string());
            }
            return Ok(None);
        }
        let _ = self.fifo_jobs.pop_front();
        let outcome = self.deliver_text(text, origin_app_pid, now).await?;

        while let Some(next_done) = self
            .fifo_jobs
            .front()
            .and_then(|j| j.completed_text.clone())
        {
            let _ = self.fifo_jobs.pop_front();
            let _ = self.deliver_text(&next_done, origin_app_pid, now).await?;
        }
        Ok(Some(outcome))
    }

    async fn deliver_text(
        &mut self,
        text: &str,
        origin_app_pid: u32,
        now: DateTime<Utc>,
    ) -> CoreResult<InsertionOutcome> {
        let accessibility_granted = matches!(
            self.platform
                .permissions_viewport()
                .check_permission(OsPermissionKind::Accessibility)
                .await,
            Ok(PermissionGrantState::Granted)
        );
        let vm_takeover_active = if let Some(vp) = &self.viewport_session {
            vp.is_takeover_active().await
        } else {
            self.vm_takeover_active
        };
        let outcome = route_final_insertion(
            text,
            InsertionContext {
                origin_app_pid,
                copy_only: self.config.copy_only,
                accessibility_granted,
                restore_clipboard: self.config.restore_clipboard,
                vm_takeover_active,
                pre_snapshot: None,
                restore_delay_ms: CLIPBOARD_RESTORE_DELAY_MS,
            },
            self.platform.input_accessibility().as_ref(),
            self.platform.clipboard().as_ref(),
        )
        .await?;

        match &outcome {
            InsertionOutcome::AbortedSecureField { warning } => {
                self.play_chime(ChimeKind::Error);
                self.hud.enter_error_silence(Some(warning.clone()), now);
            }
            InsertionOutcome::CopiedOnly { notice }
            | InsertionOutcome::FocusMovedCopied { notice, .. }
            | InsertionOutcome::VmDesktopCopied { notice } => {
                if self.done_gate.can_play_done(now) {
                    self.play_chime(ChimeKind::Done);
                }
                self.hud.finish_insertion(Some(notice.clone()), now);
            }
            _ => {
                if self.done_gate.can_play_done(now) {
                    self.play_chime(ChimeKind::Done);
                }
                self.hud.finish_insertion(None, now);
            }
        }
        Ok(outcome)
    }

    #[must_use]
    pub fn pre_release_stats(&self) -> (f32, f32) {
        analyze_pre_release_audio(&self.active_pre_release)
    }

    fn play_chime(&mut self, kind: ChimeKind) -> Option<SynthesizedChime> {
        if !self.config.sound_effects {
            return None;
        }
        if self.emitted_chimes.len() >= MAX_EMITTED_CHIMES {
            self.emitted_chimes.pop_front();
        }
        self.emitted_chimes.push_back(kind);
        Some(synthesize_chime(kind))
    }

    async fn restore_output_if_silenced(&mut self) {
        self.silencer_pending_since = None;
        if let Some(tok) = self.silenced_output.take() {
            let _ = self
                .platform
                .audio()
                .restore_output_if_still_silenced(&tok)
                .await;
        }
    }

    /// Helper explaining why `DoubleTap` fell back to `HoldOrDoubleTap` if modifier-only.
    #[must_use]
    pub fn mode_explanation(&self) -> Option<&'static str> {
        if self.config.shortcut_mode == ShortcutMode::DoubleTap
            && self.config.primary_shortcut.is_modifier_only()
        {
            Some("Double-tap-only requires a key combination; using hold-or-double-tap")
        } else {
            None
        }
    }
}

pub fn check_blocking_reason_for_start(
    selector: crate::dictation::config::DictationEngineSelector,
    locales: &[String],
    avail: &EngineAvailability,
) -> Option<EngineBlockingReason> {
    select_recognition_plan(selector, locales, avail).err()
}

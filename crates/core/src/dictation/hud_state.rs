use chrono::{DateTime, Duration, Utc};
use serde::{Deserialize, Serialize};

use crate::dictation::config::{HudPlacement, HudPosition, ProcessingStyle};
use crate::dictation::ring_buffer::AudioMeterBlock;

pub const POINTER_MONITOR_POLL_MS: u64 = 16;
pub const PROCESSING_MIN_BUSY_SECS: f64 = 0.2;
pub const TRANSIENT_NOTICE_MS: i64 = 2_800; // 2.8 s
pub const ERROR_SILENCE_HOLD_MS: i64 = 600; // 0.6 s
pub const REDUCED_MOTION_CROSSFADE_SECS: f64 = 0.16;
pub const CARET_ARRIVAL_MAX_WORDS: usize = 8;
pub const CARET_ARRIVAL_STAGGER_MS: u64 = 40;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum HudPhase {
    Hidden,
    Armed,
    Listening,
    Transcribing,
    Cleanup,
    Insertion,
    ErrorSilence,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct HudLevelMeter {
    pub auto_level: bool,
    pub noise_floor_db: f32,
    pub speech_peak_db: f32,
    pub normalized_level: f32,
    pub bars: [f32; 5],
}

impl Default for HudLevelMeter {
    fn default() -> Self {
        Self {
            auto_level: true,
            noise_floor_db: -55.0,
            speech_peak_db: -25.0,
            normalized_level: 0.0,
            bars: [0.0; 5],
        }
    }
}

impl HudLevelMeter {
    /// Updates meter bars using 40ms attack / 3s release on speech peak and 0.3s fall / 6s rise on noise floor,
    /// enforcing `>= 16 dB` span and `24 dB` dynamic range (or fixed `-40..-10 dBFS`).
    pub fn push_block(&mut self, block: AudioMeterBlock, dt_secs: f32) {
        let rms = block.rms_dbfs.clamp(-90.0, 0.0);
        let norm = if self.auto_level {
            if rms < self.noise_floor_db {
                let alpha = (dt_secs / 0.3).clamp(0.0, 1.0);
                self.noise_floor_db += alpha * (rms - self.noise_floor_db);
            } else {
                let alpha = (dt_secs / 6.0).clamp(0.0, 1.0);
                self.noise_floor_db += alpha * (rms - self.noise_floor_db);
            }
            if rms > self.speech_peak_db {
                let alpha = (dt_secs / 0.04).clamp(0.0, 1.0);
                self.speech_peak_db += alpha * (rms - self.speech_peak_db);
            } else {
                let alpha = (dt_secs / 3.0).clamp(0.0, 1.0);
                self.speech_peak_db += alpha * (rms - self.speech_peak_db);
            }
            let span = (self.speech_peak_db - self.noise_floor_db).clamp(16.0, 24.0);
            ((rms - self.noise_floor_db) / span).clamp(0.0, 1.0)
        } else {
            ((rms - (-40.0)) / 30.0).clamp(0.0, 1.0)
        };
        self.normalized_level = norm;
        self.bars = [
            (norm * 0.65).clamp(0.05, 1.0),
            (norm * 0.85).clamp(0.05, 1.0),
            norm.clamp(0.05, 1.0),
            (norm * 0.85).clamp(0.05, 1.0),
            (norm * 0.65).clamp(0.05, 1.0),
        ];
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CaretArrivalChunk {
    pub word: String,
    pub stagger_ms: u64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct HudSnapshot {
    pub phase: HudPhase,
    pub position: HudPosition,
    pub placement: HudPlacement,
    pub processing_style: ProcessingStyle,
    pub reduce_motion: bool,
    pub dark_mode: bool,
    pub committed_text: String,
    pub volatile_text: String,
    pub rtl: bool,
    pub transient_notice: Option<String>,
    pub meter: HudLevelMeter,
}

/// Floating Dictation HUD & Live Transcript Pill state machine (Ch 12.6).
#[derive(Debug, Clone)]
pub struct HudStateMachine {
    snapshot: HudSnapshot,
    phase_entered_at: Option<DateTime<Utc>>,
    phase_expires_at: Option<DateTime<Utc>>,
}

impl HudStateMachine {
    #[must_use]
    pub fn new(
        position: HudPosition,
        placement: HudPlacement,
        processing_style: ProcessingStyle,
        reduce_motion: bool,
        dark_mode: bool,
    ) -> Self {
        Self {
            snapshot: HudSnapshot {
                phase: HudPhase::Hidden,
                position,
                placement,
                processing_style,
                reduce_motion,
                dark_mode,
                committed_text: String::new(),
                volatile_text: String::new(),
                rtl: false,
                transient_notice: None,
                meter: HudLevelMeter::default(),
            },
            phase_entered_at: None,
            phase_expires_at: None,
        }
    }

    #[must_use]
    pub fn snapshot(&self) -> &HudSnapshot {
        &self.snapshot
    }

    pub fn arm(&mut self, now: DateTime<Utc>) {
        self.snapshot.phase = HudPhase::Armed;
        self.snapshot.committed_text.clear();
        self.snapshot.volatile_text.clear();
        self.snapshot.transient_notice = None;
        self.snapshot.rtl = false;
        self.phase_entered_at = Some(now);
        self.phase_expires_at = None;
    }

    pub fn start_listening(&mut self, now: DateTime<Utc>) {
        self.snapshot.phase = HudPhase::Listening;
        self.snapshot.committed_text.clear();
        self.snapshot.volatile_text.clear();
        self.snapshot.rtl = false;
        self.snapshot.transient_notice = None;
        self.phase_entered_at = Some(now);
        self.phase_expires_at = None;
    }

    pub fn push_audio_meter(&mut self, block: AudioMeterBlock, dt_secs: f32) {
        self.snapshot.meter.push_block(block, dt_secs);
    }

    pub fn update_live_transcript(&mut self, committed: &str, volatile: &str) {
        if !matches!(
            self.snapshot.phase,
            HudPhase::Listening | HudPhase::Transcribing
        ) {
            return;
        }
        self.snapshot.committed_text = committed.to_string();
        self.snapshot.volatile_text = volatile.to_string();
        self.snapshot.rtl = detect_rtl_script(committed) || detect_rtl_script(volatile);
    }

    pub fn update_transcript(&mut self, committed: &str, volatile: &str, now: DateTime<Utc>) {
        self.snapshot.phase = HudPhase::Transcribing;
        self.snapshot.committed_text = committed.to_string();
        self.snapshot.volatile_text = volatile.to_string();
        self.snapshot.rtl = detect_rtl_script(committed) || detect_rtl_script(volatile);
        self.phase_entered_at = Some(now);
        self.phase_expires_at = None;
    }

    pub fn enter_cleanup(&mut self, now: DateTime<Utc>) {
        self.snapshot.phase = HudPhase::Cleanup;
        self.phase_entered_at = Some(now);
        self.phase_expires_at = None;
    }

    pub fn finish_insertion(&mut self, transient_notice: Option<String>, now: DateTime<Utc>) {
        self.snapshot.transient_notice = transient_notice.clone();
        self.phase_entered_at = Some(now);
        if transient_notice.is_some() {
            self.snapshot.phase = HudPhase::Insertion;
            self.phase_expires_at = Some(now + Duration::milliseconds(TRANSIENT_NOTICE_MS));
        } else {
            self.snapshot.phase = HudPhase::Hidden;
            self.phase_expires_at = None;
        }
    }

    pub fn enter_error_silence(&mut self, reason: Option<String>, now: DateTime<Utc>) {
        self.snapshot.phase = HudPhase::ErrorSilence;
        self.snapshot.transient_notice = reason;
        self.phase_entered_at = Some(now);
        self.phase_expires_at = Some(now + Duration::milliseconds(ERROR_SILENCE_HOLD_MS));
    }

    pub fn hide_immediately(&mut self) {
        self.snapshot.phase = HudPhase::Hidden;
        self.snapshot.committed_text.clear();
        self.snapshot.volatile_text.clear();
        self.snapshot.transient_notice = None;
        self.phase_expires_at = None;
    }

    pub fn tick(&mut self, now: DateTime<Utc>) {
        if let Some(exp) = self.phase_expires_at {
            if now >= exp {
                self.hide_immediately();
            }
        }
    }

    /// Computes caret arrival animation chunks (<= 8 words, 40ms stagger) when motion enabled & visible.
    #[must_use]
    pub fn build_caret_arrival_chunks(&self, inserted_text: &str) -> Vec<CaretArrivalChunk> {
        if self.snapshot.reduce_motion || self.snapshot.position == HudPosition::Hidden {
            return Vec::new();
        }
        inserted_text
            .split_whitespace()
            .take(CARET_ARRIVAL_MAX_WORDS)
            .enumerate()
            .map(|(i, w)| CaretArrivalChunk {
                word: w.to_string(),
                stagger_ms: (i as u64) * CARET_ARRIVAL_STAGGER_MS,
            })
            .collect()
    }
}

/// Detects RTL scripts (Hebrew, Arabic/Persian, Syriac, Thaana) for automatic Live Transcript Pill mirroring.
#[must_use]
pub fn detect_rtl_script(text: &str) -> bool {
    text.chars().any(|ch| {
        let cp = ch as u32;
        (0x0590..=0x05FF).contains(&cp)
            || (0x0600..=0x06FF).contains(&cp)
            || (0x0700..=0x077F).contains(&cp)
            || (0x0780..=0x07BF).contains(&cp)
            || (0x08A0..=0x08FF).contains(&cp)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn start_listening_clears_stale_transcript_and_rtl() {
        let now = Utc::now();
        let mut sm = HudStateMachine::new(
            HudPosition::Bottom,
            HudPlacement::BelowTopBar,
            ProcessingStyle::Flow,
            false,
            true,
        );
        sm.start_listening(now);
        sm.update_transcript("مرحبا", "بالعالم", now);
        assert!(sm.snapshot().rtl);
        assert_eq!(sm.snapshot().committed_text, "مرحبا");
        assert_eq!(sm.snapshot().volatile_text, "بالعالم");

        sm.start_listening(now);
        assert_eq!(sm.snapshot().phase, HudPhase::Listening);
        assert!(sm.snapshot().committed_text.is_empty());
        assert!(sm.snapshot().volatile_text.is_empty());
        assert!(!sm.snapshot().rtl);
    }

    #[test]
    fn update_live_transcript_preserves_listening_and_ignores_inactive_phases() {
        let now = Utc::now();
        let mut sm = HudStateMachine::new(
            HudPosition::Bottom,
            HudPlacement::BelowTopBar,
            ProcessingStyle::Flow,
            false,
            true,
        );

        // Ignored while hidden
        sm.update_live_transcript("stale", "text");
        assert_eq!(sm.snapshot().phase, HudPhase::Hidden);
        assert!(sm.snapshot().committed_text.is_empty());

        // Preserves Listening while streaming
        sm.start_listening(now);
        sm.update_live_transcript("Привет", "как дела");
        assert_eq!(sm.snapshot().phase, HudPhase::Listening);
        assert_eq!(sm.snapshot().committed_text, "Привет");
        assert_eq!(sm.snapshot().volatile_text, "как дела");

        // Ignored after insertion / error-silence
        sm.finish_insertion(Some("Done".into()), now);
        sm.update_live_transcript("late", "partial");
        assert_eq!(sm.snapshot().phase, HudPhase::Insertion);
        assert_eq!(sm.snapshot().committed_text, "Привет");

        sm.enter_error_silence(Some("No speech".into()), now);
        sm.update_live_transcript("late2", "partial2");
        assert_eq!(sm.snapshot().phase, HudPhase::ErrorSilence);
        assert_eq!(sm.snapshot().committed_text, "Привет");
    }
}

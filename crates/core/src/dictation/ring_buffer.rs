use std::collections::VecDeque;

use dictator_liberated_platform_common::{AudioInputDevice, AudioTransportKind, LidState};

pub const CANONICAL_SAMPLE_RATE_HZ: usize = 16_000;
pub const RING_DURATION_SECS: usize = 10;
pub const RING_CAPACITY_SAMPLES: usize = CANONICAL_SAMPLE_RATE_HZ * RING_DURATION_SECS; // 160,000
pub const PRE_ROLL_MS: u64 = 450;
pub const TAIL_MS: u64 = 200;
pub const TAIL_SLACK_MS: u64 = 100;
pub const MAX_RECORDING_SECS: u64 = 15 * 60; // 15 minutes
pub const SILENCE_REJECT_DBFS: f32 = -50.0;
pub const VOICE_FALLBACK_MIN_DBFS: f32 = -40.0;
pub const VOICE_FALLBACK_MIN_SECS: f32 = 0.5;
pub const GAP_ZERO_FILL_MAX_MS: u64 = 2_000;
pub const TAIL_GAP_FAIL_MS: u64 = 250;
pub const GAP_WARN_THRESHOLD_MS: u64 = 50;
pub const RMS_BLOCK_SAMPLES: usize = 160; // 10 ms at 16 kHz

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RingPushOutcome {
    Ok {
        trimmed_overlap_samples: usize,
        zero_filled_samples: usize,
    },
    ResetLargeGap {
        gap_ms: u64,
    },
    ActiveTailGapFailed {
        gap_ms: u64,
    },
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct AudioMeterBlock {
    pub rms_dbfs: f32,
    pub peak_dbfs: f32,
}

/// 10-second 16 kHz mono `f32` circular ring buffer handling clock overlaps, gap zero-fills/resets,
/// 450 ms pre-roll extraction, 30 ms sliding-window `-50 dBFS` silence rejection, and 15m safety cap (Ch 12.3.2).
#[derive(Debug, Clone)]
pub struct AudioRingBuffer16k {
    samples: VecDeque<f32>,
    last_end_ms: Option<u64>,
    pub gap_warn_count: u64,
}

impl Default for AudioRingBuffer16k {
    fn default() -> Self {
        Self::new()
    }
}

impl AudioRingBuffer16k {
    #[must_use]
    pub fn new() -> Self {
        Self {
            samples: VecDeque::with_capacity(RING_CAPACITY_SAMPLES),
            last_end_ms: None,
            gap_warn_count: 0,
        }
    }

    #[must_use]
    pub fn len(&self) -> usize {
        self.samples.len()
    }

    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.samples.is_empty()
    }

    pub fn clear(&mut self) {
        self.samples.clear();
        self.last_end_ms = None;
    }

    #[must_use]
    pub fn next_chunk_start_ms(&self) -> u64 {
        self.last_end_ms.unwrap_or(0)
    }

    /// Pushes mono 16 kHz samples starting at `chunk_start_ms`.
    /// Handles clock overlaps (trims redundant prefix), gaps `<= 2s` (zero-fills), and gaps `> 2s` (resets).
    pub fn push_chunk(
        &mut self,
        chunk_start_ms: u64,
        pcm: &[f32],
        active_capture_tail: bool,
    ) -> RingPushOutcome {
        let mut trimmed_overlap_samples = 0_usize;
        let mut zero_filled_samples = 0_usize;
        let mut start_offset_samples = 0_usize;

        if let Some(prev_end_ms) = self.last_end_ms {
            if chunk_start_ms < prev_end_ms {
                let overlap_ms = prev_end_ms - chunk_start_ms;
                let skip = ((overlap_ms as usize) * CANONICAL_SAMPLE_RATE_HZ) / 1000;
                trimmed_overlap_samples = skip.min(pcm.len());
                start_offset_samples = trimmed_overlap_samples;
            } else if chunk_start_ms > prev_end_ms {
                let gap_ms = chunk_start_ms - prev_end_ms;
                if gap_ms > GAP_WARN_THRESHOLD_MS {
                    self.gap_warn_count += 1;
                }
                if active_capture_tail && gap_ms > TAIL_GAP_FAIL_MS {
                    self.clear();
                    return RingPushOutcome::ActiveTailGapFailed { gap_ms };
                }
                if gap_ms > GAP_ZERO_FILL_MAX_MS {
                    self.clear();
                    self.push_bounded(pcm);
                    let dur_ms = ((pcm.len() as u64) * 1000) / (CANONICAL_SAMPLE_RATE_HZ as u64);
                    self.last_end_ms = Some(chunk_start_ms + dur_ms);
                    return RingPushOutcome::ResetLargeGap { gap_ms };
                }
                let zeros = ((gap_ms as usize) * CANONICAL_SAMPLE_RATE_HZ) / 1000;
                zero_filled_samples = zeros;
                for _ in 0..zeros {
                    self.push_sample(0.0);
                }
            }
        }

        let slice = &pcm[start_offset_samples..];
        self.push_bounded(slice);
        let full_dur_ms = ((pcm.len() as u64) * 1000) / (CANONICAL_SAMPLE_RATE_HZ as u64);
        let candidate_end = chunk_start_ms + full_dur_ms;
        self.last_end_ms = Some(
            self.last_end_ms
                .map_or(candidate_end, |prev| prev.max(candidate_end)),
        );

        RingPushOutcome::Ok {
            trimmed_overlap_samples,
            zero_filled_samples,
        }
    }

    fn push_sample(&mut self, s: f32) {
        if self.samples.len() >= RING_CAPACITY_SAMPLES {
            self.samples.pop_front();
        }
        self.samples.push_back(s);
    }

    fn push_bounded(&mut self, slice: &[f32]) {
        for &s in slice {
            self.push_sample(s);
        }
    }

    /// Extracts trailing `ms` samples (`450 ms` pre-roll at capture start).
    #[must_use]
    pub fn snapshot_trailing_ms(&self, ms: u64) -> Vec<f32> {
        let count = (((ms as usize) * CANONICAL_SAMPLE_RATE_HZ) / 1000).min(self.samples.len());
        let start = self.samples.len() - count;
        self.samples.iter().skip(start).copied().collect()
    }

    /// Averages multi-channel interleaved PCM into mono 16 kHz before feeding ring buffer.
    #[must_use]
    pub fn downmix_to_mono(interleaved: &[f32], channels: usize) -> Vec<f32> {
        if channels <= 1 {
            return interleaved.to_vec();
        }
        interleaved
            .chunks_exact(channels)
            .map(|frame| frame.iter().sum::<f32>() / (channels as f32))
            .collect()
    }
}

/// Computes loudest 30 ms (`480`-sample) window dBFS and voiced duration over pre-release audio.
#[must_use]
pub fn analyze_pre_release_audio(samples: &[f32]) -> (f32, f32) {
    if samples.is_empty() {
        return (-120.0, 0.0);
    }
    let win = 480_usize.min(samples.len()); // 30 ms at 16 kHz
    let mut max_rms = 0.0_f32;
    let mut voiced_samples = 0_usize;

    for chunk in samples.chunks(win) {
        let sum_sq: f32 = chunk.iter().map(|s| s * s).sum();
        let rms = (sum_sq / (chunk.len() as f32)).sqrt();
        if rms > max_rms {
            max_rms = rms;
        }
        let dbfs = if rms <= 1e-6 {
            -120.0
        } else {
            20.0 * rms.log10()
        };
        if dbfs >= VOICE_FALLBACK_MIN_DBFS {
            voiced_samples += chunk.len();
        }
    }
    let max_dbfs = if max_rms <= 1e-6 {
        -120.0
    } else {
        20.0 * max_rms.log10()
    };
    let voiced_secs = voiced_samples as f32 / CANONICAL_SAMPLE_RATE_HZ as f32;
    (max_dbfs, voiced_secs)
}

#[must_use]
pub fn should_reject_silence(pre_release_samples: &[f32]) -> bool {
    if pre_release_samples.is_empty() {
        return true;
    }
    let (loudest_30ms_dbfs, _) = analyze_pre_release_audio(pre_release_samples);
    loudest_30ms_dbfs < SILENCE_REJECT_DBFS
}

#[must_use]
pub fn compute_block_meter(samples_160: &[f32]) -> AudioMeterBlock {
    if samples_160.is_empty() {
        return AudioMeterBlock {
            rms_dbfs: -120.0,
            peak_dbfs: -120.0,
        };
    }
    let sum_sq: f32 = samples_160.iter().map(|s| s * s).sum();
    let rms = (sum_sq / samples_160.len() as f32).sqrt();
    let peak = samples_160.iter().map(|s| s.abs()).fold(0.0_f32, f32::max);
    let to_db = |v: f32| if v <= 1e-6 { -120.0 } else { 20.0 * v.log10() };
    AudioMeterBlock {
        rms_dbfs: to_db(rms),
        peak_dbfs: to_db(peak),
    }
}

/// Device selection policy (Ch 12.3.2):
/// (1) configured UID if connected, (2) OS default (or first), (3) if `avoid_bluetooth` and Bluetooth selected,
/// prefer BuiltIn when lid open, else USB/Other non-virtual, falling back to Bluetooth only if none exists.
#[must_use]
pub fn select_audio_input_device<'a>(
    devices: &'a [AudioInputDevice],
    preferred_uid: Option<&str>,
    avoid_bluetooth: bool,
    lid: LidState,
) -> Option<&'a AudioInputDevice> {
    if let Some(uid) = preferred_uid {
        if let Some(found) = devices.iter().find(|d| d.uid == uid) {
            if !avoid_bluetooth || found.transport != AudioTransportKind::Bluetooth {
                return Some(found);
            }
        }
    }
    let initial = devices
        .iter()
        .find(|d| d.is_default)
        .or_else(|| devices.first())?;
    if !avoid_bluetooth || initial.transport != AudioTransportKind::Bluetooth {
        return Some(initial);
    }

    if lid == LidState::Open {
        if let Some(builtin) = devices
            .iter()
            .find(|d| d.transport == AudioTransportKind::BuiltIn)
        {
            return Some(builtin);
        }
    }
    if let Some(wired) = devices.iter().find(|d| {
        matches!(
            d.transport,
            AudioTransportKind::Usb | AudioTransportKind::Other
        )
    }) {
        return Some(wired);
    }
    if let Some(builtin) = devices
        .iter()
        .find(|d| d.transport == AudioTransportKind::BuiltIn)
    {
        return Some(builtin);
    }
    Some(initial)
}

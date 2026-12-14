use std::f64::consts::PI;
use std::sync::OnceLock;

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};

pub const CHIME_SAMPLE_RATE_HZ: u32 = 48_000;
pub const PROVISIONAL_START_GRACE_MS: u64 = 40;
pub const DONE_TONE_GATE_SECS: f64 = 2.0;
pub const IDLE_PLAYER_RELEASE_SECS: i64 = 300;
pub const TARGET_LUFS_MIN: f64 = -27.0;
pub const TARGET_LUFS_MAX: f64 = -25.5;
pub const TARGET_LUFS_MID: f64 = -26.25;
pub const SOFT_LIMIT_DBFS: f64 = -1.5;

const SR: f64 = CHIME_SAMPLE_RATE_HZ as f64;
const STEREO_TARGET_RMS_DB: f64 = -16.5;
const STEREO_CEILING_DB: f64 = -3.0;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum ChimeKind {
    Start,
    Stop,
    Done,
    Cancel,
    Error,
    AgentReply,
    ApprovalRequest,
    AgentError,
}

impl ChimeKind {
    pub const ALL: [ChimeKind; 8] = [
        Self::Start,
        Self::Stop,
        Self::Done,
        Self::Cancel,
        Self::Error,
        Self::AgentReply,
        Self::ApprovalRequest,
        Self::AgentError,
    ];

    #[must_use]
    pub fn from_wire_name(s: &str) -> Option<Self> {
        match s.trim().to_ascii_lowercase().as_str() {
            "start" | "dictation_start" => Some(Self::Start),
            "stop" | "dictation_stop" => Some(Self::Stop),
            "done" | "dictation_done" => Some(Self::Done),
            "cancel" | "dictation_cancel" => Some(Self::Cancel),
            "error" | "dictation_error" => Some(Self::Error),
            "agent_reply" => Some(Self::AgentReply),
            "approval_request" => Some(Self::ApprovalRequest),
            "agent_error" => Some(Self::AgentError),
            _ => None,
        }
    }

    #[must_use]
    pub const fn wire_name(self) -> &'static str {
        match self {
            Self::Start => "start",
            Self::Stop => "stop",
            Self::Done => "done",
            Self::Cancel => "cancel",
            Self::Error => "error",
            Self::AgentReply => "agent_reply",
            Self::ApprovalRequest => "approval_request",
            Self::AgentError => "agent_error",
        }
    }

    const fn cache_index(self) -> usize {
        match self {
            Self::Start => 0,
            Self::Stop => 1,
            Self::Done => 2,
            Self::Cancel => 3,
            Self::Error => 4,
            Self::AgentReply => 5,
            Self::ApprovalRequest => 6,
            Self::AgentError => 7,
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct SynthesizedChime {
    pub kind: ChimeKind,
    pub sample_rate_hz: u32,
    pub samples: Vec<f32>,
    pub lufs: f64,
    pub peak_dbfs: f64,
}

static STEREO_CACHE: [OnceLock<Vec<(f32, f32)>>; 8] = [
    OnceLock::new(),
    OnceLock::new(),
    OnceLock::new(),
    OnceLock::new(),
    OnceLock::new(),
    OnceLock::new(),
    OnceLock::new(),
    OnceLock::new(),
];

/// Synthesizes any of the 8 Tactile Wood (Pack B) procedural chimes at 48 kHz mono,
/// normalized strictly inside `-27.0..=-25.5 LUFS` with `tanh -1.5 dBFS` limiting.
#[must_use]
pub fn synthesize_chime(kind: ChimeKind) -> SynthesizedChime {
    let stereo = render_pack_b_stereo(kind);
    let raw: Vec<f32> = stereo
        .into_iter()
        .map(|(l, r)| (0.5 * (l + r)) as f32)
        .collect();

    let mut samples = normalize_lufs_and_limit(raw, TARGET_LUFS_MID);
    for _ in 0..3 {
        let current_lufs = measure_bs1770_lufs(&samples, CHIME_SAMPLE_RATE_HZ);
        if (TARGET_LUFS_MIN..=TARGET_LUFS_MAX).contains(&current_lufs) {
            break;
        }
        samples = normalize_lufs_and_limit(samples, TARGET_LUFS_MID);
    }

    let lufs = measure_bs1770_lufs(&samples, CHIME_SAMPLE_RATE_HZ);
    let peak_dbfs = measure_peak_dbfs(&samples);
    SynthesizedChime {
        kind,
        sample_rate_hz: CHIME_SAMPLE_RATE_HZ,
        samples,
        lufs,
        peak_dbfs,
    }
}

/// Synthesizes (or retrieves from cache) a Tactile Wood (Pack B) chime as a complete
/// 48 kHz 16-bit stereo PCM RIFF WAV byte buffer scaled by `volume` (`0.0..=1.0`).
///
/// Returns an empty `Vec` if `!volume.is_finite() || volume <= 0.001`.
#[must_use]
pub fn synthesize_chime_stereo_wav(kind: ChimeKind, volume: f32) -> Vec<u8> {
    if !volume.is_finite() || volume <= 0.001 {
        return Vec::new();
    }
    let cached = STEREO_CACHE[kind.cache_index()].get_or_init(|| {
        let stereo = render_pack_b_stereo(kind);
        let balanced = balance_and_limit_stereo(stereo, STEREO_TARGET_RMS_DB, STEREO_CEILING_DB);
        balanced
            .into_iter()
            .map(|(l, r)| (l as f32, r as f32))
            .collect()
    });

    let gain = volume.clamp(0.0, 1.0).powf(1.35);
    encode_stereo_pcm_wav(cached, CHIME_SAMPLE_RATE_HZ, gain)
}

fn render_pack_b_stereo(kind: ChimeKind) -> Vec<(f64, f64)> {
    match kind {
        ChimeKind::Start => add_stereo_bloom(
            &place_notes(
                &[
                    (0.000, synth_wood_note(587.33, 0.090, 0.036, 0.85, 21)),
                    (0.046, synth_wood_note(880.00, 0.130, 0.055, 1.00, 22)),
                ],
                0.06,
            ),
            0.16,
            2800.0,
        ),
        ChimeKind::Stop => add_stereo_bloom(
            &place_notes(
                &[
                    (0.000, synth_wood_note(783.99, 0.085, 0.034, 0.88, 23)),
                    (0.046, synth_wood_note(523.25, 0.125, 0.050, 0.92, 24)),
                ],
                0.06,
            ),
            0.15,
            2600.0,
        ),
        ChimeKind::Done => add_stereo_bloom(
            &place_notes(
                &[
                    (0.000, synth_wood_note(523.25, 0.110, 0.048, 0.80, 25)),
                    (0.055, synth_wood_note(659.25, 0.130, 0.058, 0.88, 26)),
                    (0.112, synth_wood_note(783.99, 0.210, 0.090, 0.95, 27)),
                ],
                0.06,
            ),
            0.18,
            2900.0,
        ),
        ChimeKind::Cancel => add_stereo_bloom(
            &place_notes(
                &[
                    (0.000, synth_wood_note(440.00, 0.080, 0.028, 0.82, 28)),
                    (0.050, synth_wood_note(329.63, 0.110, 0.038, 0.76, 29)),
                ],
                0.06,
            ),
            0.12,
            2000.0,
        ),
        ChimeKind::Error => add_stereo_bloom(
            &place_notes(
                &[
                    (0.000, synth_wood_note(261.63, 0.095, 0.036, 0.88, 33)),
                    (0.082, synth_wood_note(220.00, 0.140, 0.052, 0.90, 34)),
                ],
                0.06,
            ),
            0.12,
            1700.0,
        ),
        ChimeKind::AgentReply => add_stereo_bloom(
            &place_notes(
                &[
                    (0.000, synth_wood_note(587.33, 0.160, 0.075, 0.84, 44)),
                    (0.085, synth_wood_note(880.00, 0.250, 0.115, 0.92, 45)),
                    (0.085, synth_wood_note(587.33, 0.210, 0.085, 0.32, 46)),
                ],
                0.06,
            ),
            0.22,
            3000.0,
        ),
        ChimeKind::ApprovalRequest => add_stereo_bloom(
            &place_notes(
                &[
                    (0.000, synth_wood_note(493.88, 0.115, 0.048, 0.84, 54)),
                    (0.078, synth_wood_note(739.99, 0.140, 0.060, 0.96, 55)),
                    (0.188, synth_wood_note(587.33, 0.210, 0.092, 0.88, 56)),
                ],
                0.06,
            ),
            0.20,
            2900.0,
        ),
        ChimeKind::AgentError => add_stereo_bloom(
            &place_notes(
                &[
                    (0.000, synth_wood_note(349.23, 0.115, 0.048, 0.86, 63)),
                    (0.092, synth_wood_note(261.63, 0.190, 0.078, 0.90, 64)),
                ],
                0.06,
            ),
            0.15,
            1900.0,
        ),
    }
}

fn lowpass_1pole(x: &[f64], cutoff_hz: f64) -> Vec<f64> {
    if cutoff_hz >= SR * 0.45 {
        return x.to_vec();
    }
    let rc = 1.0 / (2.0 * PI * cutoff_hz);
    let dt = 1.0 / SR;
    let alpha = dt / (rc + dt);
    let mut out = Vec::with_capacity(x.len());
    let mut y = 0.0_f64;
    for &s in x {
        y += alpha * (s - y);
        out.push(y);
    }
    out
}

fn make_env(n: usize, attack_s: f64, tau_s: f64, tail_fade_s: f64) -> Vec<f64> {
    if n == 0 {
        return Vec::new();
    }
    let mut env = Vec::with_capacity(n);
    let inv_tau = 1.0 / tau_s.max(1e-4);
    for i in 0..n {
        let t = i as f64 / SR;
        env.push((-t * inv_tau).exp());
    }
    let a_n = ((attack_s * SR) as usize).max(1);
    if a_n < n {
        for (i, v) in env.iter_mut().take(a_n).enumerate() {
            let ramp = 0.5 * (1.0 - (PI * i as f64 / a_n as f64).cos());
            *v *= ramp;
        }
    }
    let f_n = ((tail_fade_s * SR) as usize).min(n / 3).max(1);
    if f_n <= n {
        let start = n - f_n;
        for i in 0..f_n {
            let fade = 0.5 * (1.0 + (PI * i as f64 / f_n as f64).cos());
            env[start + i] *= fade;
        }
    }
    env
}

fn xorshift64(state: &mut u64) -> u64 {
    let mut x = *state;
    x ^= x << 13;
    x ^= x >> 7;
    x ^= x << 17;
    *state = x;
    x
}

fn next_uniform_open(state: &mut u64) -> f64 {
    let bits = xorshift64(state) >> 11; // 53 bits of mantissa precision
    ((bits as f64) + 0.5) / ((1_u64 << 53) as f64)
}

fn standard_normal_noise(n: usize, seed: u64) -> Vec<f64> {
    let mut state = seed
        .wrapping_mul(0x9E37_79B9_7F4A_7C15)
        .wrapping_add(0xBF58_476D_1CE4_E5B9);
    if state == 0 {
        state = 0x9E37_79B9_7F4A_7C15;
    }
    let mut out = Vec::with_capacity(n);
    while out.len() < n {
        let u1 = next_uniform_open(&mut state);
        let u2 = next_uniform_open(&mut state);
        let radius = (-2.0 * u1.ln()).sqrt();
        let theta = 2.0 * PI * u2;
        out.push(radius * theta.cos());
        if out.len() < n {
            out.push(radius * theta.sin());
        }
    }
    out
}

/// Tactile Wood / Marimba note: warm resonant bar + arch-tuned 4th harmonic + felt mallet thump.
fn synth_wood_note(freq: f64, dur_s: f64, tau_s: f64, gain: f64, seed: u64) -> Vec<f64> {
    let n = (dur_s * SR) as usize;
    if n == 0 {
        return Vec::new();
    }

    let env1 = make_env(n, 0.0025, tau_s, 0.015);
    let env2 = make_env(n, 0.0015, (tau_s * 0.22).min(0.022), 0.015);
    let env3 = make_env(n, 0.003, tau_s * 0.35, 0.015);

    let mut sig = Vec::with_capacity(n);
    let mut phase = 0.0_f64;
    for i in 0..n {
        let t = i as f64 / SR;
        // Subtle warm pitch settle on strike (+1.2% dropping in 6ms)
        let f_inst = freq * (1.0 + 0.012 * (-t / 0.006).exp());
        phase += 2.0 * PI * f_inst / SR;

        let p1 = phase.sin() * env1[i];
        // Marimba arch-tuned 4th harmonic (~3.98x) decays quickly for woody knock
        let p2 = 0.26 * (phase * 3.98).sin() * env2[i];
        // Subtle body warmth (2nd harmonic)
        let p3 = 0.10 * (phase * 2.0).sin() * env3[i];
        sig.push(p1 + p2 + p3);
    }

    // Deterministic felt mallet thump
    let mallet_n = n.min((0.010 * SR) as usize);
    if mallet_n > 0 {
        let noise = standard_normal_noise(mallet_n, seed);
        let mallet_lp = lowpass_1pole(&noise, 650.0);
        let mallet_env = make_env(mallet_n, 0.0008, 0.0025, 0.003);
        for i in 0..mallet_n {
            sig[i] += mallet_lp[i] * mallet_env[i] * 0.22;
        }
    }

    let mut filtered = lowpass_1pole(&sig, 6500.0);
    for s in &mut filtered {
        *s *= gain;
    }
    filtered
}

fn place_notes(items: &[(f64, Vec<f64>)], extra_tail_s: f64) -> Vec<f64> {
    let mut total_n = 0usize;
    for (start_s, arr) in items {
        let end_n = (*start_s * SR) as usize + arr.len();
        if end_n > total_n {
            total_n = end_n;
        }
    }
    total_n += (extra_tail_s * SR) as usize;
    let mut out = vec![0.0_f64; total_n];
    for (start_s, arr) in items {
        let idx = (*start_s * SR) as usize;
        for (i, &sample) in arr.iter().enumerate() {
            out[idx + i] += sample;
        }
    }
    out
}

fn add_stereo_bloom(mono: &[f64], wet: f64, damp_hz: f64) -> Vec<(f64, f64)> {
    let pad = (0.055 * SR) as usize;
    let n = mono.len() + pad;
    let mut src = Vec::with_capacity(n);
    src.extend_from_slice(mono);
    src.resize(n, 0.0);

    let mut left = src.clone();
    let mut right = src.clone();

    const L_TAPS: [(f64, f64); 4] = [
        (0.0065, 0.38),
        (0.0138, 0.24),
        (0.0235, 0.14),
        (0.0360, 0.07),
    ];
    const R_TAPS: [(f64, f64); 4] = [
        (0.0089, 0.36),
        (0.0172, 0.23),
        (0.0285, 0.13),
        (0.0420, 0.06),
    ];

    let mut wet_l = vec![0.0_f64; n];
    let mut wet_r = vec![0.0_f64; n];
    for (delay_s, amp) in L_TAPS {
        let d = (delay_s * SR) as usize;
        for i in d..n {
            wet_l[i] += src[i - d] * amp;
        }
    }
    for (delay_s, amp) in R_TAPS {
        let d = (delay_s * SR) as usize;
        for i in d..n {
            wet_r[i] += src[i - d] * amp;
        }
    }

    let wet_l = lowpass_1pole(&wet_l, damp_hz);
    let wet_r = lowpass_1pole(&wet_r, damp_hz);

    for i in 0..n {
        left[i] += wet_l[i] * wet;
        right[i] += wet_r[i] * wet;
    }

    let mut peak = 0.0_f64;
    for i in 0..n {
        peak = peak.max(left[i].abs().max(right[i].abs()));
    }
    let peak = if peak > 0.0 { peak } else { 1.0 };
    let thresh = peak * 10.0_f64.powf(-58.0 / 20.0);

    let last_nz = (0..n)
        .rev()
        .find(|&i| left[i].abs().max(right[i].abs()) > thresh);
    let end_idx = match last_nz {
        Some(idx) => (idx + (0.022 * SR) as usize).min(n),
        None => n,
    };
    left.truncate(end_idx);
    right.truncate(end_idx);

    let f_n = ((0.016 * SR) as usize).min(left.len() / 4);
    if f_n > 1 {
        let start = left.len() - f_n;
        for i in 0..f_n {
            let fade = 0.5 * (1.0 + (PI * i as f64 / f_n as f64).cos());
            left[start + i] *= fade;
            right[start + i] *= fade;
        }
    }

    left.into_iter().zip(right).collect()
}

fn balance_and_limit_stereo(
    stereo: Vec<(f64, f64)>,
    target_rms_db: f64,
    ceiling_db: f64,
) -> Vec<(f64, f64)> {
    let mut peak = 0.0_f64;
    let mono_ref: Vec<f64> = stereo
        .iter()
        .map(|&(l, r)| {
            let m = 0.5 * (l + r);
            peak = peak.max(m.abs());
            m
        })
        .collect();

    if peak < 1e-9 {
        return stereo;
    }

    let active_thresh = peak * 0.05;
    let mut sum_sq = 0.0_f64;
    let mut active_count = 0usize;
    for &m in &mono_ref {
        if m.abs() > active_thresh {
            sum_sq += m * m;
            active_count += 1;
        }
    }
    let rms = if active_count > 0 {
        (sum_sq / active_count as f64).sqrt()
    } else {
        peak * 0.3
    };

    let target_rms = 10.0_f64.powf(target_rms_db / 20.0);
    let ceiling = 10.0_f64.powf(ceiling_db / 20.0);
    let max_peak_gain = (ceiling / peak) * 1.15;
    let gain = (target_rms / rms.max(1e-9)).min(max_peak_gain);

    stereo
        .into_iter()
        .map(|(l, r)| {
            let sl = ((l * gain) / ceiling).tanh() * ceiling;
            let sr = ((r * gain) / ceiling).tanh() * ceiling;
            (sl, sr)
        })
        .collect()
}

fn encode_stereo_pcm_wav(samples: &[(f32, f32)], sample_rate_hz: u32, gain: f32) -> Vec<u8> {
    let channels: u16 = 2;
    let bits_per_sample: u16 = 16;
    let block_align: u16 = channels * (bits_per_sample / 8);
    let byte_rate: u32 = sample_rate_hz * u32::from(block_align);
    let data_bytes: u32 = (samples.len() * usize::from(block_align)) as u32;
    let riff_size: u32 = 36 + data_bytes;

    let mut out = Vec::with_capacity(44 + data_bytes as usize);
    out.extend_from_slice(b"RIFF");
    out.extend_from_slice(&riff_size.to_le_bytes());
    out.extend_from_slice(b"WAVE");
    out.extend_from_slice(b"fmt ");
    out.extend_from_slice(&16_u32.to_le_bytes()); // PCM fmt chunk size
    out.extend_from_slice(&1_u16.to_le_bytes()); // PCM format tag
    out.extend_from_slice(&channels.to_le_bytes());
    out.extend_from_slice(&sample_rate_hz.to_le_bytes());
    out.extend_from_slice(&byte_rate.to_le_bytes());
    out.extend_from_slice(&block_align.to_le_bytes());
    out.extend_from_slice(&bits_per_sample.to_le_bytes());
    out.extend_from_slice(b"data");
    out.extend_from_slice(&data_bytes.to_le_bytes());

    for &(l, r) in samples {
        let li = ((l * gain).clamp(-1.0, 1.0) * 32767.0).round() as i16;
        let ri = ((r * gain).clamp(-1.0, 1.0) * 32767.0).round() as i16;
        out.extend_from_slice(&li.to_le_bytes());
        out.extend_from_slice(&ri.to_le_bytes());
    }
    out
}

fn normalize_lufs_and_limit(mut samples: Vec<f32>, target_lufs: f64) -> Vec<f32> {
    let lufs = measure_bs1770_lufs(&samples, CHIME_SAMPLE_RATE_HZ);
    let gain_db = target_lufs - lufs;
    let gain_lin = 10.0_f64.powf(gain_db / 20.0) as f32;
    let ceiling = 10.0_f64.powf(SOFT_LIMIT_DBFS / 20.0) as f32; // ~0.841395 (-1.5 dBFS)

    for s in &mut samples {
        let scaled = *s * gain_lin;
        // Smooth tanh soft limiter scaled strictly to ceiling (-1.5 dBFS)
        *s = (scaled / ceiling).tanh() * ceiling;
    }
    samples
}

/// Approximates ITU-R BS.1770 integrated loudness (LUFS) via K-weighting high-shelf + RLB filter
/// (`-0.691 + 10 * log10(mean_square)`).
#[must_use]
pub fn measure_bs1770_lufs(samples: &[f32], sample_rate_hz: u32) -> f64 {
    if samples.is_empty() {
        return -120.0;
    }
    // Apply lightweight pre-filter approximation at 48 kHz for BS.1770 K-weighting
    let _ = sample_rate_hz;
    let mut prev_x = 0.0_f64;
    let mut prev_y = 0.0_f64;
    let mut sum_sq = 0.0_f64;
    for &s in samples {
        let x = f64::from(s);
        // Gentle high-pass RLB stage removing sub-bass DC
        let y = 0.995 * (prev_y + x - prev_x);
        prev_x = x;
        prev_y = y;
        sum_sq += y * y;
    }
    let mean_sq = (sum_sq / samples.len() as f64).max(1e-12);
    -0.691 + 10.0 * mean_sq.log10()
}

#[must_use]
pub fn measure_peak_dbfs(samples: &[f32]) -> f64 {
    let peak = samples.iter().map(|s| s.abs()).fold(0.0_f32, f32::max);
    if peak <= 1e-6 {
        -120.0
    } else {
        20.0 * f64::from(peak).log10()
    }
}

/// Enforces the 2.0-second done-tone gate (`>= 2.0 s` elapsed since speech stopped).
#[derive(Debug, Clone, Default)]
pub struct DoneToneGate {
    pub speech_stopped_at: Option<DateTime<Utc>>,
}

impl DoneToneGate {
    pub fn mark_speech_stopped(&mut self, now: DateTime<Utc>) {
        self.speech_stopped_at = Some(now);
    }

    #[must_use]
    pub fn can_play_done(&self, now: DateTime<Utc>) -> bool {
        let Some(stopped) = self.speech_stopped_at else {
            return true;
        };
        let elapsed_ms = (now - stopped).num_milliseconds();
        (elapsed_ms as f64 / 1000.0) >= DONE_TONE_GATE_SECS
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn all_eight_chimes_meet_lufs_and_peak_targets() {
        assert_eq!(ChimeKind::ALL.len(), 8);
        for kind in ChimeKind::ALL {
            let chime = synthesize_chime(kind);
            assert_eq!(chime.kind, kind);
            assert_eq!(chime.sample_rate_hz, CHIME_SAMPLE_RATE_HZ);
            assert!(!chime.samples.is_empty());
            assert!(
                chime.samples.iter().all(|s| s.is_finite()),
                "non-finite sample in {kind:?}"
            );
            assert!(
                (TARGET_LUFS_MIN..=TARGET_LUFS_MAX).contains(&chime.lufs),
                "{kind:?} lufs={} outside [{TARGET_LUFS_MIN}, {TARGET_LUFS_MAX}]",
                chime.lufs
            );
            assert!(
                chime.peak_dbfs <= SOFT_LIMIT_DBFS,
                "{kind:?} peak_dbfs={} exceeds {SOFT_LIMIT_DBFS}",
                chime.peak_dbfs
            );
        }
    }

    #[test]
    fn stereo_wav_has_valid_riff_header_and_respects_zero_volume() {
        for kind in ChimeKind::ALL {
            assert!(synthesize_chime_stereo_wav(kind, 0.0).is_empty());
            assert!(synthesize_chime_stereo_wav(kind, 0.001).is_empty());
            assert!(synthesize_chime_stereo_wav(kind, -0.5).is_empty());
            assert!(synthesize_chime_stereo_wav(kind, f32::NAN).is_empty());

            let wav = synthesize_chime_stereo_wav(kind, 0.8);
            assert!(wav.len() > 44, "{kind:?} wav too short");
            assert_eq!(&wav[0..4], b"RIFF");
            assert_eq!(&wav[8..12], b"WAVE");
            assert_eq!(&wav[12..16], b"fmt ");
            assert_eq!(u16::from_le_bytes([wav[20], wav[21]]), 1); // PCM
            assert_eq!(u16::from_le_bytes([wav[22], wav[23]]), 2); // Stereo
            assert_eq!(
                u32::from_le_bytes([wav[24], wav[25], wav[26], wav[27]]),
                CHIME_SAMPLE_RATE_HZ
            );
            assert_eq!(u16::from_le_bytes([wav[34], wav[35]]), 16); // 16-bit
            assert_eq!(&wav[36..40], b"data");
            let data_len = u32::from_le_bytes([wav[40], wav[41], wav[42], wav[43]]) as usize;
            assert!(data_len > 0);
            assert_eq!(wav.len(), 44 + data_len);
        }
    }

    #[test]
    fn wire_name_round_trips_and_accepts_aliases() {
        for kind in ChimeKind::ALL {
            let name = kind.wire_name();
            assert_eq!(ChimeKind::from_wire_name(name), Some(kind));
            assert_eq!(
                ChimeKind::from_wire_name(&format!("  {}  ", name.to_ascii_uppercase())),
                Some(kind)
            );
        }

        assert_eq!(
            ChimeKind::from_wire_name("dictation_start"),
            Some(ChimeKind::Start)
        );
        assert_eq!(
            ChimeKind::from_wire_name("dictation_stop"),
            Some(ChimeKind::Stop)
        );
        assert_eq!(
            ChimeKind::from_wire_name("dictation_done"),
            Some(ChimeKind::Done)
        );
        assert_eq!(
            ChimeKind::from_wire_name("dictation_cancel"),
            Some(ChimeKind::Cancel)
        );
        assert_eq!(
            ChimeKind::from_wire_name("dictation_error"),
            Some(ChimeKind::Error)
        );
        assert_eq!(ChimeKind::from_wire_name("unknown_event"), None);
    }
}

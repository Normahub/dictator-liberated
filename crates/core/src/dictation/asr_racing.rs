use std::collections::BTreeSet;

use serde::{Deserialize, Serialize};

use crate::dictation::config::DictationEngineSelector;
use crate::dictation::ring_buffer::{VOICE_FALLBACK_MIN_DBFS, VOICE_FALLBACK_MIN_SECS};
use crate::error::{CoreError, CoreResult};

pub const WHISPER_VSOCK_PORT: u32 = 8643;
pub const WHISPER_MAX_WAV_BYTES: usize = 25 * 1024 * 1024;
pub const STREAMING_BATCH_SAMPLES: usize = 1_920; // 120 ms at 16 kHz

pub const RACE_MAX_CONCURRENT_LOCALES: usize = 2;
pub const RACE_MIN_LOCK_MS: u64 = 1_500;
pub const RACE_LEAD_THRESHOLD: f64 = 0.12;
pub const RACE_FORCE_LOCK_MS: u64 = 6_000;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AsrEngineKind {
    ModernOsStreaming,
    ModernOsGeneral,
    LegacyOs,
    VmWhisper,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EngineBlockingReason {
    ModelDownloading,
    ModelNotDownloaded,
    SpeechPermissionOff,
    LanguageUnsupported,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct EngineAvailability {
    pub modern_os_streaming_ready: bool,
    pub modern_os_general_ready: bool,
    pub legacy_os_ready: bool,
    pub whisper_ready: bool,
    pub speech_permission_granted: bool,
    pub model_downloading: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RecognitionPlan {
    pub primary: AsrEngineKind,
    pub backup: Option<AsrEngineKind>,
    pub candidate_locales: Vec<String>,
}

/// Normalizes base languages to primary regional BCP-47 locales (`en->en-US`, `uk->uk-UA`, etc.).
#[must_use]
pub fn normalize_locale_tag(raw: &str) -> String {
    let trimmed = raw.trim().replace('_', "-");
    let lower = trimmed.to_ascii_lowercase();
    if let Some((base, region)) = lower.split_once('-') {
        format!("{base}-{}", region.to_ascii_uppercase())
    } else {
        match lower.as_str() {
            "en" => "en-US".into(),
            "es" => "es-ES".into(),
            "pt" => "pt-BR".into(),
            "zh" => "zh-CN".into(),
            "uk" => "uk-UA".into(),
            "ru" => "ru-RU".into(),
            "it" => "it-IT".into(),
            "fa" => "fa-IR".into(),
            other if !other.is_empty() => format!("{other}-{}", other.to_ascii_uppercase()),
            _ => "en-US".into(),
        }
    }
}

/// Resolves up to 3 candidate locales deduplicated by base language (Ch 12.4).
#[must_use]
pub fn resolve_candidate_locales(
    explicit_locale: Option<&str>,
    last_detected: Option<&str>,
    os_preferred: &[String],
    keyboard_langs: &[String],
) -> Vec<String> {
    if let Some(exp) = explicit_locale.filter(|s| !s.trim().is_empty()) {
        return vec![normalize_locale_tag(exp)];
    }

    let mut out = Vec::new();
    let mut seen_bases = BTreeSet::new();
    let combined = last_detected
        .into_iter()
        .chain(os_preferred.iter().map(String::as_str))
        .chain(keyboard_langs.iter().map(String::as_str));

    for raw in combined {
        let norm = normalize_locale_tag(raw);
        let base = norm.split('-').next().unwrap_or(&norm).to_ascii_lowercase();
        if seen_bases.insert(base) {
            out.push(norm);
            if out.len() >= 3 {
                break;
            }
        }
    }
    if out.is_empty() {
        out.push("en-US".into());
    }
    out
}

/// Selects primary and backup ASR engines per Ch 12.4 Automatic Plan Order.
pub fn select_recognition_plan(
    selector: DictationEngineSelector,
    locales: &[String],
    avail: &EngineAvailability,
) -> Result<RecognitionPlan, EngineBlockingReason> {
    match selector {
        DictationEngineSelector::Whisper => {
            if avail.whisper_ready {
                Ok(RecognitionPlan {
                    primary: AsrEngineKind::VmWhisper,
                    backup: None,
                    candidate_locales: locales.to_vec(),
                })
            } else {
                Err(EngineBlockingReason::ModelNotDownloaded)
            }
        }
        DictationEngineSelector::Os => {
            if !avail.speech_permission_granted {
                return Err(EngineBlockingReason::SpeechPermissionOff);
            }
            let os = if avail.modern_os_streaming_ready {
                AsrEngineKind::ModernOsStreaming
            } else if avail.modern_os_general_ready {
                AsrEngineKind::ModernOsGeneral
            } else if avail.legacy_os_ready {
                AsrEngineKind::LegacyOs
            } else {
                return Err(if avail.model_downloading {
                    EngineBlockingReason::ModelDownloading
                } else {
                    EngineBlockingReason::ModelNotDownloaded
                });
            };
            Ok(RecognitionPlan {
                primary: os,
                backup: None,
                candidate_locales: locales
                    .iter()
                    .take(RACE_MAX_CONCURRENT_LOCALES)
                    .cloned()
                    .collect(),
            })
        }
        DictationEngineSelector::Auto => {
            if avail.speech_permission_granted {
                if avail.modern_os_streaming_ready {
                    return Ok(RecognitionPlan {
                        primary: AsrEngineKind::ModernOsStreaming,
                        backup: avail.whisper_ready.then_some(AsrEngineKind::VmWhisper),
                        candidate_locales: locales
                            .iter()
                            .take(RACE_MAX_CONCURRENT_LOCALES)
                            .cloned()
                            .collect(),
                    });
                }
                if avail.modern_os_general_ready {
                    return Ok(RecognitionPlan {
                        primary: AsrEngineKind::ModernOsGeneral,
                        backup: avail.whisper_ready.then_some(AsrEngineKind::VmWhisper),
                        candidate_locales: locales
                            .iter()
                            .take(RACE_MAX_CONCURRENT_LOCALES)
                            .cloned()
                            .collect(),
                    });
                }
                if avail.legacy_os_ready {
                    return Ok(RecognitionPlan {
                        primary: AsrEngineKind::LegacyOs,
                        backup: avail.whisper_ready.then_some(AsrEngineKind::VmWhisper),
                        candidate_locales: locales
                            .iter()
                            .take(RACE_MAX_CONCURRENT_LOCALES)
                            .cloned()
                            .collect(),
                    });
                }
            }

            if avail.whisper_ready {
                return Ok(RecognitionPlan {
                    primary: AsrEngineKind::VmWhisper,
                    backup: None,
                    candidate_locales: locales.to_vec(),
                });
            }

            if avail.model_downloading {
                Err(EngineBlockingReason::ModelDownloading)
            } else if !avail.speech_permission_granted {
                Err(EngineBlockingReason::SpeechPermissionOff)
            } else {
                Err(EngineBlockingReason::ModelNotDownloaded)
            }
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct LocaleCandidateState {
    pub locale: String,
    pub priority_index: usize,
    pub committed_text: String,
    pub volatile_text: String,
    pub previous_tokens: Vec<String>,
    pub prefix_stability: f64,
    pub confidence_ema: f64,
}

impl LocaleCandidateState {
    #[must_use]
    pub fn new(locale: String, priority_index: usize) -> Self {
        Self {
            locale,
            priority_index,
            committed_text: String::new(),
            volatile_text: String::new(),
            previous_tokens: Vec::new(),
            prefix_stability: 0.0,
            confidence_ema: 0.0,
        }
    }

    pub fn update_hypothesis(&mut self, committed: &str, volatile: &str, confidence: f64) {
        self.committed_text = committed.to_string();
        self.volatile_text = volatile.to_string();

        let full = self.full_text();
        let tokens: Vec<String> = full.split_whitespace().map(ToString::to_string).collect();
        let max_len = tokens.len().max(self.previous_tokens.len());
        let lcp = tokens
            .iter()
            .zip(self.previous_tokens.iter())
            .take_while(|(a, b)| a == b)
            .count();
        self.prefix_stability = if max_len == 0 {
            0.0
        } else {
            lcp as f64 / max_len as f64
        };
        self.previous_tokens = tokens;

        let clamped_conf = confidence.clamp(0.0, 1.0);
        self.confidence_ema = if self.confidence_ema == 0.0 {
            clamped_conf
        } else {
            0.5 * self.confidence_ema + 0.5 * clamped_conf
        };
    }

    #[must_use]
    pub fn full_text(&self) -> String {
        match (
            self.committed_text.trim().is_empty(),
            self.volatile_text.trim().is_empty(),
        ) {
            (false, false) => format!(
                "{} {}",
                self.committed_text.trim(),
                self.volatile_text.trim()
            ),
            (false, true) => self.committed_text.trim().to_string(),
            (true, false) => self.volatile_text.trim().to_string(),
            (true, true) => String::new(),
        }
    }

    #[must_use]
    pub fn score(&self) -> f64 {
        let nl = compute_nl_plausibility(&self.full_text());
        compute_race_score(
            self.prefix_stability,
            self.confidence_ema,
            nl,
            self.priority_index,
        )
    }
}

/// Computes `0.4 * prefix_stability + 0.3 * confidence_ema + 0.3 * nl_plausibility + 0.02 * priority_0_tiebreak`.
#[must_use]
pub fn compute_race_score(
    prefix_stability: f64,
    confidence_ema: f64,
    nl_plausibility: f64,
    priority_index: usize,
) -> f64 {
    let tie = if priority_index == 0 { 0.02 } else { 0.0 };
    0.4 * prefix_stability.clamp(0.0, 1.0)
        + 0.3 * confidence_ema.clamp(0.0, 1.0)
        + 0.3 * nl_plausibility.clamp(0.0, 1.0)
        + tie
}

#[must_use]
pub fn compute_nl_plausibility(text: &str) -> f64 {
    let letters = text.chars().filter(|c| c.is_alphabetic()).count();
    if letters >= 10 {
        1.0
    } else {
        (letters as f64) / 10.0
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct RaceWinner {
    pub locale: String,
    pub score: f64,
    pub cancelled_locales: Vec<String>,
}

/// Multi-locale concurrent racer (`<= 2` locales, locks winner at `>= 1.5s` if lead `>= 0.12`, or at `6.0s`).
pub struct MultiLocaleRacer {
    candidates: Vec<LocaleCandidateState>,
    locked_winner: Option<RaceWinner>,
}

impl MultiLocaleRacer {
    #[must_use]
    pub fn new(locales: &[String]) -> Self {
        let candidates = locales
            .iter()
            .take(RACE_MAX_CONCURRENT_LOCALES)
            .enumerate()
            .map(|(i, l)| LocaleCandidateState::new(l.clone(), i))
            .collect();
        Self {
            candidates,
            locked_winner: None,
        }
    }

    pub fn update_candidate(
        &mut self,
        locale: &str,
        committed: &str,
        volatile: &str,
        confidence: f64,
    ) {
        if self.locked_winner.is_some() {
            return;
        }
        if let Some(c) = self.candidates.iter_mut().find(|c| c.locale == locale) {
            c.update_hypothesis(committed, volatile, confidence);
        }
    }

    pub fn evaluate(&mut self, elapsed_since_first_speech_ms: u64) -> Option<&RaceWinner> {
        if self.locked_winner.is_some() {
            return self.locked_winner.as_ref();
        }
        if self.candidates.is_empty() {
            return None;
        }
        if self.candidates.len() == 1 {
            let only = &self.candidates[0];
            self.locked_winner = Some(RaceWinner {
                locale: only.locale.clone(),
                score: only.score(),
                cancelled_locales: Vec::new(),
            });
            return self.locked_winner.as_ref();
        }

        let mut scored: Vec<(f64, usize)> = self
            .candidates
            .iter()
            .enumerate()
            .map(|(i, c)| (c.score(), i))
            .collect();
        scored.sort_by(|a, b| b.0.total_cmp(&a.0).then_with(|| a.1.cmp(&b.1)));

        let (best_score, best_idx) = scored[0];
        let (second_score, _) = scored[1];
        let lead = best_score - second_score;

        let should_lock = elapsed_since_first_speech_ms >= RACE_FORCE_LOCK_MS
            || (elapsed_since_first_speech_ms >= RACE_MIN_LOCK_MS && lead >= RACE_LEAD_THRESHOLD);

        if should_lock {
            let winner_loc = self.candidates[best_idx].locale.clone();
            let cancelled = self
                .candidates
                .iter()
                .filter(|c| c.locale != winner_loc)
                .map(|c| c.locale.clone())
                .collect();
            self.locked_winner = Some(RaceWinner {
                locale: winner_loc,
                score: best_score,
                cancelled_locales: cancelled,
            });
        }
        self.locked_winner.as_ref()
    }

    #[must_use]
    pub fn locked_winner(&self) -> Option<&RaceWinner> {
        self.locked_winner.as_ref()
    }
}

/// Cross-engine fallback rule (Ch 12.4): retries backup once when Auto mode, empty/no-speech/truncated,
/// `pre_release_dbfs >= -40.0`, and `voiced_secs >= 0.5`.
#[must_use]
pub fn should_run_cross_engine_fallback(
    selector: DictationEngineSelector,
    has_backup: bool,
    already_retried: bool,
    pre_release_dbfs: f32,
    voiced_secs: f32,
) -> bool {
    selector == DictationEngineSelector::Auto
        && has_backup
        && !already_retried
        && pre_release_dbfs >= VOICE_FALLBACK_MIN_DBFS
        && voiced_secs >= VOICE_FALLBACK_MIN_SECS
}

/// Encodes mono 16 kHz `f32` PCM into a 16-bit PCM WAV byte vector (`<= 25 MB` for Whisper `:8643`).
pub fn encode_whisper_wav_16khz(samples: &[f32]) -> CoreResult<Vec<u8>> {
    let data_bytes = samples.len() * 2;
    let total_bytes = 44 + data_bytes;
    if total_bytes > WHISPER_MAX_WAV_BYTES {
        return Err(CoreError::QuotaExceeded(format!(
            "Whisper WAV payload {total_bytes} bytes exceeds 25 MB limit"
        )));
    }
    let mut out = Vec::with_capacity(total_bytes);
    out.extend_from_slice(b"RIFF");
    out.extend_from_slice(&((36 + data_bytes) as u32).to_le_bytes());
    out.extend_from_slice(b"WAVEfmt ");
    out.extend_from_slice(&16_u32.to_le_bytes()); // PCM chunk size
    out.extend_from_slice(&1_u16.to_le_bytes()); // PCM format
    out.extend_from_slice(&1_u16.to_le_bytes()); // mono
    out.extend_from_slice(&16_000_u32.to_le_bytes()); // sample rate
    out.extend_from_slice(&32_000_u32.to_le_bytes()); // byte rate
    out.extend_from_slice(&2_u16.to_le_bytes()); // block align
    out.extend_from_slice(&16_u16.to_le_bytes()); // bits/sample
    out.extend_from_slice(b"data");
    out.extend_from_slice(&(data_bytes as u32).to_le_bytes());
    for &s in samples {
        let clamped = if s.is_finite() {
            s.clamp(-1.0, 1.0)
        } else {
            0.0
        };
        let i16_val = (clamped * 32_767.0).round() as i16;
        out.extend_from_slice(&i16_val.to_le_bytes());
    }
    Ok(out)
}

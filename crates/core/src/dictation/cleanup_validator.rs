use std::collections::HashSet;

use chrono::{DateTime, Duration, Utc};
use serde::{Deserialize, Serialize};

pub const CLEANUP_MIN_WORDS: usize = 3;
pub const CLEANUP_MAX_CHARS: usize = 6_000;
pub const CLEANUP_TIMEOUT_SECS: u64 = 8;
pub const CLEANUP_SLOW_THRESHOLD_MS: u64 = 5_000;
pub const CLEANUP_BREAKER_SECS: i64 = 60;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum CleanupRejectReason {
    WordCountOutOfBounds {
        input_words: usize,
        output_words: usize,
    },
    StemVocabularyMismatch {
        out_in_in_ratio_pct: u32,
        in_in_out_ratio_pct: u32,
    },
    EdgeAnchorMismatch,
    UnfamiliarRunExceeded(usize),
    LanguageScriptMismatch,
}

#[derive(Debug, Clone, Default)]
pub struct CleanupCircuitBreaker {
    open_until: Option<DateTime<Utc>>,
}

impl CleanupCircuitBreaker {
    #[must_use]
    pub fn is_open(&self, now: DateTime<Utc>) -> bool {
        self.open_until.is_some_and(|until| now < until)
    }

    pub fn record_outcome(&mut self, elapsed_ms: u64, succeeded: bool, now: DateTime<Utc>) {
        if !succeeded || elapsed_ms >= CLEANUP_SLOW_THRESHOLD_MS {
            self.open_until = Some(now + Duration::seconds(CLEANUP_BREAKER_SECS));
        } else if self.open_until.is_some_and(|until| now >= until) {
            self.open_until = None;
        }
    }
}

/// Checks eligibility: `>= 3` words, `<= 6,000` chars, and NEVER runs when password/OS secure input is active.
#[must_use]
pub fn is_cleanup_eligible(
    text: &str,
    is_password_field: bool,
    os_secure_input: bool,
    breaker: &CleanupCircuitBreaker,
    now: DateTime<Utc>,
) -> bool {
    if is_password_field || os_secure_input || breaker.is_open(now) {
        return false;
    }
    let trimmed = text.trim();
    if trimmed.chars().count() > CLEANUP_MAX_CHARS {
        return false;
    }
    trimmed.split_whitespace().count() >= CLEANUP_MIN_WORDS
}

#[must_use]
pub fn cleanup_token_budget(raw_text: &str) -> u32 {
    ((raw_text.len() / 2) + 256).max(256) as u32
}

#[must_use]
pub fn build_cleanup_prompt(raw_text: &str) -> String {
    format!(
        "Proofread punctuation, casing, and obvious speech-recognition typos only. \
         Do NOT answer questions, translate, summarize, or add words.\n\
         <dictation_transcript>\n{raw_text}\n</dictation_transcript>"
    )
}

/// Runs all 5 anti-hallucination validator checks from Ch 12.5.1.
pub fn validate_cleanup_output(
    raw_input: &str,
    cleaned_output: &str,
    expected_lang_base: Option<&str>,
) -> Result<(), CleanupRejectReason> {
    let in_words = tokenize_words(raw_input);
    let out_words = tokenize_words(cleaned_output);
    let in_count = in_words.len();
    let out_count = out_words.len();

    if in_count == 0 || out_count == 0 {
        return Err(CleanupRejectReason::WordCountOutOfBounds {
            input_words: in_count,
            output_words: out_count,
        });
    }

    // 1. Word count bounds: 60%..=130%+1 (>= 40% if < 15 input words)
    let min_allowed = if in_count < 15 {
        ((in_count as f64) * 0.40).floor() as usize
    } else {
        ((in_count as f64) * 0.60).floor() as usize
    };
    let max_allowed = ((in_count as f64) * 1.30).ceil() as usize + 1;
    if out_count < min_allowed.max(1) || out_count > max_allowed {
        return Err(CleanupRejectReason::WordCountOutOfBounds {
            input_words: in_count,
            output_words: out_count,
        });
    }

    // 5. Matching detected natural language (script check before stem matching so translations are diagnosed clearly)
    if let Some(lang) = expected_lang_base {
        let base = lang.split('-').next().unwrap_or(lang).to_ascii_lowercase();
        let in_script = dominant_script(raw_input);
        let out_script = dominant_script(cleaned_output);
        if in_script != ScriptFamily::Other && out_script != ScriptFamily::Other {
            let expected_script = match base.as_str() {
                "ru" | "uk" => ScriptFamily::Cyrillic,
                "fa" => ScriptFamily::Arabic,
                "en" | "es" | "it" | "pt" => ScriptFamily::Latin,
                _ => in_script,
            };
            if out_script != expected_script && out_script != in_script {
                return Err(CleanupRejectReason::LanguageScriptMismatch);
            }
        }
    }

    // 2. 4-char stem vocabulary anchoring: >= 60% output in input and >= 40% input in output
    let in_stems: HashSet<String> = in_words.iter().map(|w| stem4(w)).collect();
    let out_stems: HashSet<String> = out_words.iter().map(|w| stem4(w)).collect();

    let out_matched = out_words
        .iter()
        .filter(|w| in_stems.contains(&stem4(w)))
        .count();
    let in_matched = in_words
        .iter()
        .filter(|w| out_stems.contains(&stem4(w)))
        .count();

    let out_in_in_ratio = out_matched as f64 / out_count as f64;
    let in_in_out_ratio = in_matched as f64 / in_count as f64;
    if out_in_in_ratio < 0.60 || in_in_out_ratio < 0.40 {
        return Err(CleanupRejectReason::StemVocabularyMismatch {
            out_in_in_ratio_pct: (out_in_in_ratio * 100.0).round() as u32,
            in_in_out_ratio_pct: (in_in_out_ratio * 100.0).round() as u32,
        });
    }

    // 3. Edge anchoring: first word (or >= 2 of first 3) + last word within Levenshtein <= 2 of last 3 input words
    let first_ok = in_words
        .iter()
        .take(3)
        .any(|w| levenshtein(&out_words[0], w) <= 2)
        || (out_count >= 3
            && in_words.len() >= 3
            && out_words[..3]
                .iter()
                .filter(|ow| in_words[..3].iter().any(|iw| levenshtein(ow, iw) <= 2))
                .count()
                >= 2);
    let last_out = &out_words[out_count - 1];
    let last_ok = in_words
        .iter()
        .rev()
        .take(3)
        .any(|iw| levenshtein(last_out, iw) <= 2);
    if !first_ok || !last_ok {
        return Err(CleanupRejectReason::EdgeAnchorMismatch);
    }

    // 4. No >= 3 consecutive unfamiliar words
    let mut consecutive_unfamiliar = 0_usize;
    for w in &out_words {
        if !in_stems.contains(&stem4(w)) {
            consecutive_unfamiliar += 1;
            if consecutive_unfamiliar >= 3 {
                return Err(CleanupRejectReason::UnfamiliarRunExceeded(
                    consecutive_unfamiliar,
                ));
            }
        } else {
            consecutive_unfamiliar = 0;
        }
    }

    Ok(())
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ScriptFamily {
    Latin,
    Cyrillic,
    Arabic,
    Other,
}

fn dominant_script(text: &str) -> ScriptFamily {
    let mut latin = 0_usize;
    let mut cyr = 0_usize;
    let mut arab = 0_usize;
    for ch in text.chars() {
        if !ch.is_alphabetic() {
            continue;
        }
        let cp = ch as u32;
        if (0x0400..=0x04FF).contains(&cp) {
            cyr += 1;
        } else if (0x0600..=0x06FF).contains(&cp) {
            arab += 1;
        } else if ch.is_ascii_alphabetic() || (0x00C0..=0x024F).contains(&cp) {
            latin += 1;
        }
    }
    if cyr >= latin && cyr >= arab && cyr > 0 {
        ScriptFamily::Cyrillic
    } else if arab >= latin && arab > cyr && arab > 0 {
        ScriptFamily::Arabic
    } else if latin > 0 {
        ScriptFamily::Latin
    } else {
        ScriptFamily::Other
    }
}

fn tokenize_words(s: &str) -> Vec<String> {
    s.split(|c: char| {
        c.is_whitespace()
            || matches!(
                c,
                ',' | '.' | '!' | '?' | ';' | ':' | '"' | '(' | ')' | '[' | ']'
            )
    })
    .map(|w| w.trim().to_lowercase())
    .filter(|w| !w.is_empty())
    .collect()
}

fn stem4(word: &str) -> String {
    word.chars().take(4).collect()
}

fn levenshtein(a: &str, b: &str) -> usize {
    let va: Vec<char> = a.chars().collect();
    let vb: Vec<char> = b.chars().collect();
    if va.is_empty() {
        return vb.len();
    }
    if vb.is_empty() {
        return va.len();
    }
    let mut prev: Vec<usize> = (0..=vb.len()).collect();
    let mut cur = vec![0; vb.len() + 1];
    for (i, ca) in va.iter().enumerate() {
        cur[0] = i + 1;
        for (j, cb) in vb.iter().enumerate() {
            let cost = usize::from(ca != cb);
            cur[j + 1] = (prev[j + 1] + 1).min(cur[j] + 1).min(prev[j] + cost);
        }
        std::mem::swap(&mut prev, &mut cur);
    }
    prev[vb.len()]
}

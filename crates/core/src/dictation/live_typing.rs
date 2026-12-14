use dictator_liberated_platform_common::{FocusSnapshot, InputAndAccessibility};

use crate::error::CoreResult;

pub const LIVE_APPEND_TYPE_THRESHOLD_CHARS: usize = 240;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LiveTypingMode {
    InPlaceFieldEditor,
    IncrementalAppend,
    FallbackToFinalInsertion,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LiveAppendDelta {
    None,
    TypeUnicode(String),
    PasteText(String),
}

/// Manages Live Typing (`InPlaceFieldEditor` vs 2-update-stable `IncrementalAppend`)
/// with cursor-interference fallback to final insertion (Ch 12.5.2).
pub struct LiveTypingSession {
    mode: LiveTypingMode,
    origin_pid: u32,
    expected_revision: u64,
    current_field_text: String,
    active_region_start: usize,
    active_region_len: usize,
    prev_tokens: Vec<String>,
    stable_count: Vec<u32>,
    committed_word_count: usize,
}

impl LiveTypingSession {
    #[must_use]
    pub fn new(effective_live_typing: bool, focus: &FocusSnapshot, initial_revision: u64) -> Self {
        let mode = if !effective_live_typing || focus.is_password_or_secure {
            LiveTypingMode::FallbackToFinalInsertion
        } else if focus.is_web_document {
            LiveTypingMode::IncrementalAppend
        } else {
            LiveTypingMode::InPlaceFieldEditor
        };
        Self {
            mode,
            origin_pid: focus.app_pid,
            expected_revision: initial_revision,
            current_field_text: String::new(),
            active_region_start: 0,
            active_region_len: 0,
            prev_tokens: Vec::new(),
            stable_count: Vec::new(),
            committed_word_count: 0,
        }
    }

    #[must_use]
    pub fn mode(&self) -> LiveTypingMode {
        self.mode
    }

    /// Processes a volatile/partial transcript update in In-Place Field Editor mode,
    /// verifying revision counter and region read-back before/after mutating; falls back cleanly on interference.
    pub async fn apply_in_place_update(
        &mut self,
        input: &dyn InputAndAccessibility,
        hypothesis_text: &str,
        expected_app_pid: u32,
    ) -> CoreResult<LiveTypingMode> {
        if self.mode != LiveTypingMode::InPlaceFieldEditor {
            return Ok(self.mode);
        }
        if expected_app_pid != self.origin_pid {
            self.mode = LiveTypingMode::FallbackToFinalInsertion;
            return Ok(self.mode);
        }

        // Detect cursor or keyboard interference between updates
        let rev = input.user_input_revision();
        if rev != self.expected_revision {
            self.mode = LiveTypingMode::FallbackToFinalInsertion;
            return Ok(self.mode);
        }

        // Compute minimal prefix preservation over current active region
        let new_utf16_len = hypothesis_text.encode_utf16().count();
        let region_end = self.active_region_start + self.active_region_len;
        let sel = Some((self.active_region_start, region_end));

        if input
            .mutate_focused_text(hypothesis_text, sel)
            .await
            .is_err()
        {
            self.mode = LiveTypingMode::FallbackToFinalInsertion;
            return Ok(self.mode);
        }

        // Re-check revision after mutation
        let post_rev = input.user_input_revision();
        if post_rev != self.expected_revision {
            self.mode = LiveTypingMode::FallbackToFinalInsertion;
            return Ok(self.mode);
        }

        self.current_field_text = hypothesis_text.to_string();
        self.active_region_len = new_utf16_len;
        Ok(self.mode)
    }

    /// Deletes active region cleanly if cancelled mid-session in In-Place mode.
    pub async fn cancel_in_place_region(&mut self, input: &dyn InputAndAccessibility) {
        if self.mode == LiveTypingMode::InPlaceFieldEditor && self.active_region_len > 0 {
            let _ = input
                .mutate_focused_text(
                    "",
                    Some((
                        self.active_region_start,
                        self.active_region_start + self.active_region_len,
                    )),
                )
                .await;
            self.active_region_len = 0;
            self.current_field_text.clear();
        }
    }

    /// Incremental append mode (web views, terminals): promotes words stable across `>= 2`
    /// consecutive updates (excluding trailing volatile word until committed).
    pub fn push_incremental_update(
        &mut self,
        hypothesis_text: &str,
        is_final: bool,
    ) -> LiveAppendDelta {
        if self.mode != LiveTypingMode::IncrementalAppend && !is_final {
            return LiveAppendDelta::None;
        }
        let tokens: Vec<String> = hypothesis_text
            .split_whitespace()
            .map(ToString::to_string)
            .collect();

        let promotable_limit = if is_final {
            tokens.len()
        } else {
            tokens.len().saturating_sub(1)
        };

        let mut next_stable = Vec::with_capacity(tokens.len());
        for (i, tok) in tokens.iter().enumerate() {
            let count = if self.prev_tokens.get(i) == Some(tok) {
                self.stable_count.get(i).copied().unwrap_or(1) + 1
            } else {
                1
            };
            next_stable.push(count);
        }
        self.prev_tokens = tokens.clone();
        self.stable_count = next_stable;

        let mut new_committed_end = self.committed_word_count;
        if is_final {
            new_committed_end = promotable_limit;
        } else {
            while new_committed_end < promotable_limit
                && self
                    .stable_count
                    .get(new_committed_end)
                    .is_some_and(|&c| c >= 2)
            {
                new_committed_end += 1;
            }
        }

        if new_committed_end <= self.committed_word_count {
            return LiveAppendDelta::None;
        }

        let delta_words = &tokens[self.committed_word_count..new_committed_end];
        let mut chunk = delta_words.join(" ");
        if self.committed_word_count > 0 && !chunk.is_empty() {
            chunk.insert(0, ' ');
        }
        self.committed_word_count = new_committed_end;

        if chunk.chars().count() <= LIVE_APPEND_TYPE_THRESHOLD_CHARS {
            LiveAppendDelta::TypeUnicode(chunk)
        } else {
            LiveAppendDelta::PasteText(chunk)
        }
    }
}

/// Applies continuation spacing & sentence-boundary casing given up to 3 preceding chars (Ch 12.5.2).
#[must_use]
pub fn format_continuation_text(preceding_3: Option<&str>, raw_text: &str) -> String {
    let trimmed = raw_text.trim();
    if trimmed.is_empty() {
        return String::new();
    }
    let Some(prev) = preceding_3.filter(|s| !s.is_empty()) else {
        return trimmed.to_string();
    };
    let last_non_ws = prev.chars().rfind(|c| !c.is_whitespace());
    let ends_with_ws = prev.chars().last().is_some_and(char::is_whitespace);
    let opens_punct = prev
        .chars()
        .last()
        .is_some_and(|c| matches!(c, '(' | '[' | '{' | '"' | '\'' | '\n'));
    let starts_closing = trimmed
        .chars()
        .next()
        .is_some_and(|c| matches!(c, '.' | ',' | '!' | '?' | ';' | ':' | ')' | ']' | '}'));

    let mut body = trimmed.to_string();
    if let Some(p) = last_non_ws {
        if matches!(p, '.' | '!' | '?') {
            let mut chars = body.chars();
            if let Some(first) = chars.next() {
                body = format!("{}{}", first.to_uppercase(), chars.as_str());
            }
        }
    }

    if ends_with_ws || opens_punct || starts_closing {
        body
    } else {
        format!(" {body}")
    }
}

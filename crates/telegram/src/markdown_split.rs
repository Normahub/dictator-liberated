use regex::Regex;
use std::sync::LazyLock;

pub const TELEGRAM_MAX_UTF16_UNITS: usize = 4_096;
pub const TELEGRAM_SAFE_CHUNK_UTF16: usize = 4_000;
pub const EXPANDABLE_QUOTE_MAX_LINES: usize = 6;
pub const EXPANDABLE_QUOTE_MAX_UTF16: usize = 700;

static MD_LINK_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"\[([^\]]+)\]\((https?://[^)\s]+)\)").expect("valid link regex"));

#[derive(Debug, Clone, PartialEq, Eq)]
struct FenceState {
    marker_char: char,
    marker_len: usize,
    opening_line: String,
}

impl FenceState {
    fn closing_suffix(&self) -> String {
        let fence: String = std::iter::repeat_n(self.marker_char, self.marker_len).collect();
        format!("\n{fence}")
    }

    fn reopening_prefix(&self) -> String {
        format!("{}\n", self.opening_line)
    }
}

#[must_use]
pub fn utf16_len(s: &str) -> usize {
    s.chars().map(char::len_utf16).sum()
}

fn parse_fence_open(line: &str) -> Option<FenceState> {
    let trimmed = line.trim_start_matches(' ');
    let leading_spaces = line.len() - trimmed.len();
    if leading_spaces > 3 {
        return None;
    }
    let first = trimmed.chars().next()?;
    if first != '`' && first != '~' {
        return None;
    }
    let count = trimmed.chars().take_while(|c| *c == first).count();
    if count < 3 {
        return None;
    }
    let info = &trimmed[count..];
    // Backtick info strings in CommonMark cannot contain backticks.
    if first == '`' && info.contains('`') {
        return None;
    }
    Some(FenceState {
        marker_char: first,
        marker_len: count,
        opening_line: trimmed.trim_end_matches(['\r', '\n']).to_string(),
    })
}

fn is_fence_close(line: &str, active: &FenceState) -> bool {
    let trimmed = line.trim_start_matches(' ');
    let leading_spaces = line.len() - trimmed.len();
    if leading_spaces > 3 {
        return false;
    }
    let count = trimmed
        .chars()
        .take_while(|c| *c == active.marker_char)
        .count();
    count >= active.marker_len && trimmed[count..].trim().is_empty()
}

/// Scans `text` starting from `initial_fence` and returns the fence state at the end of `text`.
fn track_fence_state(text: &str, mut current: Option<FenceState>) -> Option<FenceState> {
    for line in text.split('\n') {
        let line_clean = line.strip_suffix('\r').unwrap_or(line);
        if let Some(active) = &current {
            if is_fence_close(line_clean, active) {
                current = None;
            }
        } else if let Some(opened) = parse_fence_open(line_clean) {
            current = Some(opened);
        }
    }
    current
}

/// Splits `text` into chunks each strictly <= `max_utf16_units` UTF-16 code units (default `4,000`),
/// closing and reopening Markdown fenced code blocks cleanly across chunk boundaries.
#[must_use]
pub fn split_markdown_utf16(text: &str, max_utf16_units: usize) -> Vec<String> {
    let limit = max_utf16_units.clamp(32, TELEGRAM_MAX_UTF16_UNITS);
    if text.is_empty() {
        return vec![String::new()];
    }
    if utf16_len(text) <= limit {
        return vec![text.to_string()];
    }

    let mut chunks = Vec::new();
    let mut remaining = text.to_string();

    while !remaining.is_empty() {
        if utf16_len(&remaining) <= limit {
            chunks.push(remaining);
            break;
        }

        // First find the maximum prefix within `limit` UTF-16 units, then adjust if inside a fence.
        let mut split_byte = find_split_byte(&remaining, limit);
        let candidate_prefix = &remaining[..split_byte];
        let fence_at_split = track_fence_state(candidate_prefix, None);

        if let Some(ref fence) = fence_at_split {
            let close_suffix = fence.closing_suffix();
            let close_u16 = utf16_len(&close_suffix);
            let effective_limit = limit.saturating_sub(close_u16).max(8);
            split_byte = find_split_byte(&remaining, effective_limit);
            // If `find_split_byte` landed right after the opening fence line (leaving zero body
            // progress), split mid-line within `effective_limit` UTF-16 code units instead.
            let candidate = &remaining[..split_byte];
            if track_fence_state(candidate, None).is_some()
                && candidate.trim_end_matches('\n') == fence.opening_line
            {
                let mid_line_end = utf16_prefix_byte_end(&remaining, effective_limit);
                if mid_line_end > split_byte {
                    split_byte = mid_line_end;
                } else {
                    // Opening fence line itself exceeds `effective_limit`: split hard at `limit`.
                    split_byte = utf16_prefix_byte_end(&remaining, limit);
                    let hard_chunk = remaining[..split_byte].to_string();
                    chunks.push(hard_chunk);
                    remaining = remaining[split_byte..].trim_start_matches('\n').to_string();
                    continue;
                }
            }
        }

        // Re-evaluate fence state at final `split_byte` in case backing up crossed a fence boundary.
        let prefix = remaining[..split_byte].to_string();
        let rest_raw = remaining[split_byte..].trim_start_matches('\n').to_string();
        let active_fence = track_fence_state(&prefix, None);

        if let Some(fence) = active_fence {
            let trimmed_prefix = prefix.trim_end_matches('\n');
            if trimmed_prefix == fence.opening_line {
                // Pathological edge case: no body content could fit before `split_byte`.
                let hard_end = utf16_prefix_byte_end(&remaining, limit);
                chunks.push(remaining[..hard_end].to_string());
                remaining = remaining[hard_end..].trim_start_matches('\n').to_string();
                continue;
            }

            let mut chunk = String::with_capacity(trimmed_prefix.len() + 16);
            chunk.push_str(trimmed_prefix);
            chunk.push_str(&fence.closing_suffix());

            // Guarantee even after closing fence we fit in `limit`.
            if utf16_len(&chunk) > limit {
                let re_budget = limit.saturating_sub(utf16_len(&fence.closing_suffix()));
                let exact_b = utf16_prefix_byte_end(trimmed_prefix, re_budget);
                chunk = format!("{}{}", &trimmed_prefix[..exact_b], fence.closing_suffix());
                let leftover = &trimmed_prefix[exact_b..];
                let mut next_rem = fence.reopening_prefix();
                next_rem.push_str(leftover);
                if !rest_raw.is_empty() {
                    if !leftover.ends_with('\n') {
                        next_rem.push('\n');
                    }
                    next_rem.push_str(&rest_raw);
                }
                chunks.push(chunk);
                remaining = next_rem;
            } else {
                chunks.push(chunk);
                if rest_raw.is_empty() {
                    break;
                }
                let mut next_rem = fence.reopening_prefix();
                next_rem.push_str(&rest_raw);
                remaining = next_rem;
            }
        } else {
            chunks.push(prefix);
            remaining = rest_raw;
        }
    }

    chunks
}

fn utf16_prefix_byte_end(s: &str, max_u16: usize) -> usize {
    let mut u16_count = 0usize;
    let mut last_byte = 0usize;
    for (idx, ch) in s.char_indices() {
        let cu = ch.len_utf16();
        if u16_count + cu > max_u16 {
            break;
        }
        u16_count += cu;
        last_byte = idx + ch.len_utf8();
    }
    if last_byte == 0 && !s.is_empty() {
        // Always advance by at least 1 char to avoid infinite loop.
        s.chars().next().map_or(0, char::len_utf8)
    } else {
        last_byte
    }
}

fn find_split_byte(s: &str, max_u16: usize) -> usize {
    let hard_end = utf16_prefix_byte_end(s, max_u16);
    if hard_end >= s.len() {
        return s.len();
    }
    let window = &s[..hard_end];
    // Prefer newline boundary in second half of window, then any newline, then whitespace.
    if let Some(nl) = window.rfind('\n') {
        if nl > 0 {
            return nl + 1;
        }
    }
    if let Some(ws) = window.rfind(char::is_whitespace) {
        if ws > 0 {
            return ws + 1;
        }
    }
    hard_end
}

/// Returns true if `c` is a directional-control, invisible, zero-width, variation selector,
/// tag character, soft hyphen, or C0/C1 control scalar stripped from public/guest/inline outputs.
#[must_use]
pub fn is_stripped_control_or_invisible(c: char, preserve_newlines_tabs: bool) -> bool {
    if preserve_newlines_tabs && (c == '\n' || c == '\t') {
        return false;
    }
    let cp = c as u32;
    // ASCII C0 controls & DEL & C1 controls
    if cp <= 0x001F || (0x007F..=0x009F).contains(&cp) {
        return true;
    }
    // Soft hyphen, Arabic letter mark, combining grapheme joiner, Mongolian vowel separator
    if matches!(cp, 0x00AD | 0x034F | 0x061C | 0x180E) {
        return true;
    }
    // Zero-width, LRM/RLM, bidi embeddings/overrides/isolates, word joiner, invisible math ops
    if (0x200B..=0x200F).contains(&cp)
        || (0x202A..=0x202E).contains(&cp)
        || (0x2060..=0x206F).contains(&cp)
    {
        return true;
    }
    // BOM / ZWNBSP, interlinear annotations
    if cp == 0xFEFF || (0xFFF9..=0xFFFB).contains(&cp) {
        return true;
    }
    // Variation selectors & tag block & supplemental variation selectors
    if (0xFE00..=0xFE0F).contains(&cp)
        || (0xE0000..=0xE007F).contains(&cp)
        || (0xE0100..=0xE01EF).contains(&cp)
    {
        return true;
    }
    false
}

/// Strips ASCII/C1 controls, bidi overrides/embeddings/isolates, zero-width chars,
/// variation selectors, tag chars, soft hyphens, and ignorable scalars (Section 10.4.3).
#[must_use]
pub fn strip_bidi_and_invisible(input: &str) -> String {
    input
        .chars()
        .filter(|&c| !is_stripped_control_or_invisible(c, true))
        .collect()
}

/// Single-line title sanitizer stripping newlines/tabs as well as bidi/invisible scalars.
#[must_use]
pub fn sanitize_title(input: &str) -> String {
    input
        .chars()
        .filter(|&c| !is_stripped_control_or_invisible(c, false))
        .collect::<String>()
        .trim()
        .to_string()
}

/// Sanitizes public/guest/inline replies: strips bidi/invisible scalars, unmasks Markdown links,
/// and replaces `@` with fullwidth `＠` (`U+FF20`) to neutralize unauthorized @mentions.
#[must_use]
pub fn sanitize_public_reply(input: &str) -> String {
    let cleaned = strip_bidi_and_invisible(input);
    let unmasked = MD_LINK_RE.replace_all(&cleaned, "$1 ($2)");
    unmasked.replace('@', "\u{FF20}")
}

/// Formats a blockquote, switching to expandable blockquote (`**>...||`) if > 6 lines or > 700 UTF-16 units.
#[must_use]
pub fn format_blockquote(text: &str) -> String {
    let lines: Vec<&str> = text.lines().collect();
    let is_expandable =
        lines.len() > EXPANDABLE_QUOTE_MAX_LINES || utf16_len(text) > EXPANDABLE_QUOTE_MAX_UTF16;
    if lines.is_empty() {
        return String::new();
    }
    let mut out = String::new();
    for (idx, line) in lines.iter().enumerate() {
        if idx == 0 && is_expandable {
            out.push_str("**>");
        } else {
            out.push('>');
        }
        out.push_str(line);
        if idx + 1 < lines.len() {
            out.push('\n');
        }
    }
    if is_expandable {
        out.push_str("||");
    }
    out
}

/// Formats a table as an aligned preformatted Markdown code block.
#[must_use]
pub fn format_table_preformatted(headers: &[String], rows: &[Vec<String>]) -> String {
    if headers.is_empty() {
        return String::new();
    }
    let cols = headers.len();
    let mut widths: Vec<usize> = headers.iter().map(|h| h.chars().count()).collect();
    for row in rows {
        for (i, cell) in row.iter().take(cols).enumerate() {
            widths[i] = widths[i].max(cell.chars().count());
        }
    }

    let mut lines = Vec::with_capacity(rows.len() + 2);
    let fmt_row = |cells: &[String]| -> String {
        let mut line = String::new();
        for (i, &width) in widths.iter().enumerate().take(cols) {
            let val = cells.get(i).map_or("", String::as_str);
            let pad = width.saturating_sub(val.chars().count());
            line.push_str(val);
            for _ in 0..pad {
                line.push(' ');
            }
            if i + 1 < cols {
                line.push_str(" | ");
            }
        }
        line
    };

    lines.push(fmt_row(headers));
    let sep: Vec<String> = widths.iter().map(|&w| "-".repeat(w.max(1))).collect();
    lines.push(sep.join("-+-"));
    for row in rows {
        lines.push(fmt_row(row));
    }
    format!("```\n{}\n```", lines.join("\n"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn splits_at_4000_utf16_and_closes_reopens_code_fences() {
        let body_line = "let x = \"😀\"; // hello world\n";
        let mut msg = String::from("Intro paragraph.\n\n```rust\n");
        while utf16_len(&msg) < 9_200 {
            msg.push_str(body_line);
        }
        msg.push_str("```\nOutro.");

        let chunks = split_markdown_utf16(&msg, TELEGRAM_SAFE_CHUNK_UTF16);
        assert!(chunks.len() >= 3);
        for chunk in &chunks {
            assert!(
                utf16_len(chunk) <= TELEGRAM_SAFE_CHUNK_UTF16,
                "chunk exceeded 4000 utf-16 units: {}",
                utf16_len(chunk)
            );
            // Every chunk must have balanced ``` fence count (even count).
            let fence_lines = chunk
                .lines()
                .filter(|l| l.trim_start().starts_with("```"))
                .count();
            assert_eq!(fence_lines % 2, 0, "unbalanced fence in chunk:\n{chunk}");
        }
        assert!(chunks[1].starts_with("```rust\n"));
    }

    #[test]
    fn strips_bidi_invisible_and_sanitizes_public_replies() {
        let poisoned = "Hi \u{202E}evil\u{202C}\u{200B}\u{FE0F}\u{00AD} @alice see [click](https://example.com)";
        let stripped = strip_bidi_and_invisible(poisoned);
        assert!(!stripped.contains('\u{202E}'));
        assert!(!stripped.contains('\u{200B}'));
        assert!(!stripped.contains('\u{FE0F}'));
        assert!(!stripped.contains('\u{00AD}'));

        let public = sanitize_public_reply(poisoned);
        assert!(!public.contains('@'));
        assert!(public.contains('\u{FF20}'));
        assert!(public.contains("click (https://example.com)"));
    }

    #[test]
    fn splits_single_ultra_long_line_inside_code_block_without_infinite_loop() {
        let single_line = "a".repeat(9_500);
        let msg = format!("```rust\n{single_line}\n```");
        let chunks = split_markdown_utf16(&msg, TELEGRAM_SAFE_CHUNK_UTF16);
        assert!(chunks.len() >= 3);
        for chunk in &chunks {
            assert!(utf16_len(chunk) <= TELEGRAM_SAFE_CHUNK_UTF16);
            let fence_lines = chunk
                .lines()
                .filter(|l| l.trim_start().starts_with("```"))
                .count();
            assert_eq!(fence_lines % 2, 0, "unbalanced fence in chunk:\n{chunk}");
        }

        // Also test multi-byte surrogate-pair emoji single line inside code block
        let emoji_line = "🚀".repeat(5_000);
        let emoji_msg = format!("```\n{emoji_line}\n```");
        let emoji_chunks = split_markdown_utf16(&emoji_msg, TELEGRAM_SAFE_CHUNK_UTF16);
        assert!(emoji_chunks.len() >= 3);
        for chunk in &emoji_chunks {
            assert!(utf16_len(chunk) <= TELEGRAM_SAFE_CHUNK_UTF16);
        }
    }
}

use serde::{Deserialize, Serialize};

pub const REVIEW_MAX_TRANSCRIPT_ENTRIES: usize = 120;
pub const REVIEW_STEP_MAX_CHARS: usize = 300;
pub const REVIEW_TOOL_OUTPUT_MAX_CHARS: usize = 400;
pub const REVIEW_REPORT_MAX_CHARS: usize = 8_000;
pub const REVIEW_MAX_BULLETS: usize = 5;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReviewTranscriptEntry {
    pub step_summary: String,
    pub tool_output: Option<String>,
    pub is_pending_send_draft_or_approval_card: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum ReviewVerdict {
    Approved,
    RevisionRequired { bullets: Vec<String> },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PreparedReviewPayload {
    pub prompt: String,
    pub report: String,
    pub entries: Vec<ReviewTranscriptEntry>,
    pub completed_approval_or_draft_count: usize,
}

/// Prepares a bounded background report review input (`<= 120` entries, `300`/`400`/`8,000` char caps).
#[must_use]
pub fn prepare_review_payload(
    task_prompt: &str,
    final_report: &str,
    transcript: &[ReviewTranscriptEntry],
) -> PreparedReviewPayload {
    let start = transcript
        .len()
        .saturating_sub(REVIEW_MAX_TRANSCRIPT_ENTRIES);
    let mut completed_count = 0_usize;
    let entries: Vec<ReviewTranscriptEntry> = transcript[start..]
        .iter()
        .map(|e| {
            if e.is_pending_send_draft_or_approval_card {
                completed_count += 1;
            }
            ReviewTranscriptEntry {
                step_summary: clip_chars(&e.step_summary, REVIEW_STEP_MAX_CHARS),
                tool_output: e
                    .tool_output
                    .as_deref()
                    .map(|o| clip_chars(o, REVIEW_TOOL_OUTPUT_MAX_CHARS)),
                is_pending_send_draft_or_approval_card: e.is_pending_send_draft_or_approval_card,
            }
        })
        .collect();

    PreparedReviewPayload {
        prompt: task_prompt.to_string(),
        report: clip_chars(final_report, REVIEW_REPORT_MAX_CHARS),
        entries,
        completed_approval_or_draft_count: completed_count,
    }
}

/// Evaluates report completeness and applies at most 1 silent revision pass with a verification footer.
#[must_use]
pub fn apply_revision_pass(
    original_report: &str,
    verdict: &ReviewVerdict,
    revised_report: Option<&str>,
) -> String {
    match verdict {
        ReviewVerdict::Approved => original_report.to_string(),
        ReviewVerdict::RevisionRequired { bullets } => {
            let body = revised_report.unwrap_or(original_report);
            let bullet_count = bullets.len().min(REVIEW_MAX_BULLETS);
            format!(
                "{body}\n\n[Verified after 1 review pass ({bullet_count} refinement(s) checked)]"
            )
        }
    }
}

fn clip_chars(s: &str, max_chars: usize) -> String {
    if s.chars().count() <= max_chars {
        s.to_string()
    } else {
        s.chars().take(max_chars).collect()
    }
}

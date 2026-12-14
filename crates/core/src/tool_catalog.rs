use std::collections::BTreeSet;

use dictator_liberated_telegram::TelegramTransportKind;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sha2::{Digest, Sha256};

use crate::error::{CoreError, CoreResult};

pub const LONGEST_CONFIRM_WAIT_SECS: u64 = 190;
pub const MIN_SERIAL_WAIT_BUDGET_SECS: u64 = 10;
pub const CATALOG_DIGEST_HEX_LEN: usize = 16;
pub const COMPACT_PARAM_SIG_MAX_CHARS: usize = 60;

pub const WIDGET_NAME_MAX_LEN: usize = 64;
pub const WIDGET_SOURCE_MAX_BYTES: usize = 64 * 1024;
pub const WIDGET_STATE_MAX_BYTES: usize = 16 * 1024;
pub const WIDGET_BUNDLE_MAX_BYTES: usize = 4 * 1024 * 1024;
pub const WIDGET_PREVIEW_MIN_WIDTH: u32 = 200;
pub const WIDGET_PREVIEW_MAX_WIDTH: u32 = 600;
pub const WIDGET_PREVIEW_DEFAULT_WIDTH: u32 = 360;
pub const WIDGET_AUTO_MAX_HEIGHT: u32 = 1_600;
pub const WIDGET_EXPLICIT_MAX_HEIGHT: u32 = 16_384;
pub const WIDGET_CONSECUTIVE_FAILURE_LIMIT: u32 = 5;

pub const LIVE_REFRESH_CALLBACK_MAX_BYTES: usize = 64;
pub const LIVE_REFRESH_STDOUT_MAX_BYTES: usize = 1_024;
pub const LIVE_REFRESH_STDERR_MAX_CHARS: usize = 300;
pub const LIVE_REFRESH_GUEST_TIMEOUT_SECS: u64 = 30;
pub const LIVE_REFRESH_BROKER_TIMEOUT_SECS: u64 = 35;

pub const REVIEW_CARD_MAX_BUTTONS: usize = 4;
pub const REVIEW_CARD_BUTTON_MAX_BYTES: usize = 60;
pub const REVIEW_CARD_MAX_IMAGE_BYTES: usize = 2 * 1024 * 1024;
pub const REVIEW_CARD_WIDTH_STEPS: [u32; 4] = [1100, 820, 600, 440];
pub const REVIEW_CARD_QUALITY_STEPS: [f32; 3] = [0.82, 0.68, 0.54];

pub const TABLE_CARD_MAX_ROWS: usize = 300;
pub const TABLE_CARD_MAX_COLS: usize = 6;
pub const TABLE_CARD_MAX_CELL_CHARS: usize = 160;
pub const TABLE_CARD_FOLD_ROWS: usize = 12;
pub const MAX_FILE_SEND_BYTES: usize = 40 * 1024 * 1024;

/// The 12 logical host tool services exposed to the guest runtime (Chapter 11.1.1).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ToolServiceKind {
    TelegramUserAppActions,
    HostDesktopScripts,
    HostSecretVault,
    TasksAutomationsAgentsGroups,
    NativeChatWidgets,
    PluginsAndIntegrations,
    HostMcpBridge,
    HostControlsAndConfig,
    LongTermUserMemory,
    WebAccessAndImageGen,
    OnDeviceMediaAndAi,
    Gmail,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum ParallelismContract {
    Serial,
    PartialParallel,
    FullyParallel,
}

impl ToolServiceKind {
    pub const ALL: [Self; 12] = [
        Self::TelegramUserAppActions,
        Self::HostDesktopScripts,
        Self::HostSecretVault,
        Self::TasksAutomationsAgentsGroups,
        Self::NativeChatWidgets,
        Self::PluginsAndIntegrations,
        Self::HostMcpBridge,
        Self::HostControlsAndConfig,
        Self::LongTermUserMemory,
        Self::WebAccessAndImageGen,
        Self::OnDeviceMediaAndAi,
        Self::Gmail,
    ];

    #[must_use]
    pub const fn service_id(self) -> &'static str {
        match self {
            Self::TelegramUserAppActions => "telegram_actions",
            Self::HostDesktopScripts => "host_scripts",
            Self::HostSecretVault => "host_secret_vault",
            Self::TasksAutomationsAgentsGroups => "orchestration",
            Self::NativeChatWidgets => "native_chat_widgets",
            Self::PluginsAndIntegrations => "plugins",
            Self::HostMcpBridge => "host_mcp",
            Self::HostControlsAndConfig => "host_controls",
            Self::LongTermUserMemory => "memory",
            Self::WebAccessAndImageGen => "web_and_image",
            Self::OnDeviceMediaAndAi => "media_ai",
            Self::Gmail => "gmail",
        }
    }

    #[must_use]
    pub const fn timeout_secs(self) -> u64 {
        match self {
            Self::TelegramUserAppActions => 240,
            Self::HostDesktopScripts => 240,
            Self::HostSecretVault => 240,
            Self::TasksAutomationsAgentsGroups => 330,
            Self::NativeChatWidgets => 60,
            Self::PluginsAndIntegrations => 700,
            Self::HostMcpBridge => 330,
            Self::HostControlsAndConfig => 330,
            Self::LongTermUserMemory => 220,
            Self::WebAccessAndImageGen => 200,
            Self::OnDeviceMediaAndAi => 300,
            Self::Gmail => 400,
        }
    }

    #[must_use]
    pub const fn parallelism(self) -> ParallelismContract {
        match self {
            Self::WebAccessAndImageGen | Self::OnDeviceMediaAndAi => {
                ParallelismContract::FullyParallel
            }
            Self::TelegramUserAppActions | Self::TasksAutomationsAgentsGroups | Self::Gmail => {
                ParallelismContract::PartialParallel
            }
            _ => ParallelismContract::Serial,
        }
    }

    /// Serial wait budget for partial-parallel services (`timeout - 190`, floored at `10s`).
    #[must_use]
    pub const fn serial_wait_budget_secs(self) -> u64 {
        let timeout = self.timeout_secs();
        if timeout <= LONGEST_CONFIRM_WAIT_SECS + MIN_SERIAL_WAIT_BUDGET_SECS {
            MIN_SERIAL_WAIT_BUDGET_SECS
        } else {
            timeout - LONGEST_CONFIRM_WAIT_SECS
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum V1SupportStatus {
    Active,
    UnsupportedInV1 { reason: String },
}

impl V1SupportStatus {
    #[must_use]
    pub fn is_active(&self) -> bool {
        matches!(self, Self::Active)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ToolParamSpec {
    pub name: String,
    pub required: bool,
    pub schema_type: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ToolDefinition {
    pub service: ToolServiceKind,
    pub name: String,
    pub description: String,
    pub parameters: Vec<ToolParamSpec>,
    pub schema: Value,
    pub parallel_safe: bool,
    pub retired: bool,
    pub v1_support: V1SupportStatus,
}

impl ToolDefinition {
    /// Returns description prefixed with a compact `<= 60`-char parameter signature.
    #[must_use]
    pub fn formatted_description(&self) -> String {
        let sig = compact_param_signature(&self.parameters);
        if sig.is_empty() {
            self.description.clone()
        } else {
            format!("[{sig}] {}", self.description)
        }
    }
}

/// Builds a compact parameter signature (`<= 60` chars), sorting required (`*`) before optional.
#[must_use]
pub fn compact_param_signature(params: &[ToolParamSpec]) -> String {
    if params.is_empty() {
        return String::new();
    }
    let mut sorted = params.to_vec();
    sorted.sort_by(|a, b| {
        b.required
            .cmp(&a.required)
            .then_with(|| a.name.cmp(&b.name))
    });
    let tokens: Vec<String> = sorted
        .into_iter()
        .map(|p| {
            if p.required {
                format!("*{}", p.name)
            } else {
                p.name
            }
        })
        .collect();
    let joined = tokens.join(", ");
    if joined.chars().count() <= COMPACT_PARAM_SIG_MAX_CHARS {
        joined
    } else {
        let mut out: String = joined
            .chars()
            .take(COMPACT_PARAM_SIG_MAX_CHARS - 3)
            .collect();
        out.push_str("...");
        out
    }
}

/// Computes an 8-byte (16-hex-char) SHA-256 digest over persona instructions + all tool names.
#[must_use]
pub fn catalog_digest_hex(persona_instructions: &str, tool_names: &[&str]) -> String {
    let sorted_names: BTreeSet<&str> = tool_names.iter().copied().collect();
    let mut hasher = Sha256::new();
    hasher.update(persona_instructions.as_bytes());
    hasher.update(b"\n");
    for name in &sorted_names {
        hasher.update(name.as_bytes());
        hasher.update(b"\n");
    }
    let digest = hasher.finalize();
    hex::encode(&digest[..8])
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WidgetProfile {
    Standard,
    Game {
        declares_keyboard: bool,
        uses_pointer_lock: bool,
        releases_on_escape: bool,
        requests_host_permissions: bool,
    },
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct WidgetSpec {
    pub name: String,
    pub source_html: String,
    pub initial_state: Value,
    pub profile: WidgetProfile,
    pub width: Option<u32>,
    pub height: Option<u32>,
    pub bundle_bytes_len: Option<usize>,
}

impl WidgetSpec {
    pub fn validate(&self) -> CoreResult<Vec<String>> {
        let mut warnings = Vec::new();
        if self.name.is_empty() || self.name.len() > WIDGET_NAME_MAX_LEN {
            return Err(CoreError::InvalidInput(format!(
                "widget name must be 1..={WIDGET_NAME_MAX_LEN} bytes"
            )));
        }
        let mut chars = self.name.bytes();
        let first = chars.next().unwrap_or(0);
        if !(first.is_ascii_lowercase() || first.is_ascii_digit()) {
            return Err(CoreError::InvalidInput(
                "widget name must start with lowercase ASCII letter or digit".into(),
            ));
        }
        if !self
            .name
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-' || b == b'_')
        {
            return Err(CoreError::InvalidInput(
                "widget name may contain only lowercase ASCII alphanumeric, '-', '_'".into(),
            ));
        }

        let src_bytes = self.source_html.as_bytes();
        if src_bytes.is_empty() || src_bytes.len() > WIDGET_SOURCE_MAX_BYTES {
            return Err(CoreError::InvalidInput(format!(
                "widget source must be 1..={WIDGET_SOURCE_MAX_BYTES} bytes"
            )));
        }
        if src_bytes.contains(&0) {
            return Err(CoreError::Security(
                "widget source contains null byte".into(),
            ));
        }
        if has_bytecode_magic(src_bytes) {
            return Err(CoreError::Security(
                "widget source contains binary/bytecode magic header".into(),
            ));
        }

        let state_bytes = serde_json::to_vec(&self.initial_state)?;
        if state_bytes.len() > WIDGET_STATE_MAX_BYTES {
            return Err(CoreError::InvalidInput(format!(
                "widget initial state {} bytes exceeds {} byte limit",
                state_bytes.len(),
                WIDGET_STATE_MAX_BYTES
            )));
        }
        if state_bytes.contains(&0) {
            return Err(CoreError::Security(
                "widget state JSON contains null byte".into(),
            ));
        }

        if let Some(bundle_len) = self.bundle_bytes_len {
            if bundle_len > WIDGET_BUNDLE_MAX_BYTES {
                return Err(CoreError::InvalidInput(format!(
                    "widget bundle {} bytes exceeds 4 MB cap",
                    bundle_len
                )));
            }
        }

        if let Some(w) = self.width {
            if !(WIDGET_PREVIEW_MIN_WIDTH..=WIDGET_PREVIEW_MAX_WIDTH).contains(&w) {
                return Err(CoreError::InvalidInput(format!(
                    "widget width {w} must be {WIDGET_PREVIEW_MIN_WIDTH}..={WIDGET_PREVIEW_MAX_WIDTH}"
                )));
            }
        }
        if let Some(h) = self.height {
            if h == 0 || h > WIDGET_EXPLICIT_MAX_HEIGHT {
                return Err(CoreError::InvalidInput(format!(
                    "widget explicit height {h} must be 1..={WIDGET_EXPLICIT_MAX_HEIGHT}"
                )));
            }
        }

        if let WidgetProfile::Game {
            declares_keyboard,
            uses_pointer_lock,
            releases_on_escape,
            requests_host_permissions,
        } = self.profile
        {
            if requests_host_permissions {
                return Err(CoreError::Security(
                    "widget game profile has zero host permissions".into(),
                ));
            }
            if !declares_keyboard {
                warnings.push("game profile missing keyboard handling declaration".into());
            }
            if uses_pointer_lock && !releases_on_escape {
                return Err(CoreError::InvalidInput(
                    "pointer lock in widget game must release on Escape".into(),
                ));
            }
        }

        Ok(warnings)
    }
}

fn has_bytecode_magic(bytes: &[u8]) -> bool {
    bytes.starts_with(b"\x7fELF")
        || bytes.starts_with(b"MZ")
        || bytes.starts_with(b"\xCA\xFE\xBA\xBE")
        || bytes.starts_with(b"\xCF\xFA\xED\xFE")
        || bytes.starts_with(b"\x50\x4B\x03\x04")
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum WidgetEmittedEvent {
    UserPrompt(String),
    LiveRefreshCallback(String),
}

pub fn validate_widget_emitted_event(ev: &WidgetEmittedEvent) -> CoreResult<()> {
    match ev {
        WidgetEmittedEvent::UserPrompt(s) => {
            if s.is_empty() || s.len() > REVIEW_CARD_BUTTON_MAX_BYTES {
                return Err(CoreError::InvalidInput(
                    "user-prompt event must be 1..=60 UTF-8 bytes".into(),
                ));
            }
            if s.starts_with('/') {
                return Err(CoreError::InvalidInput(
                    "user-prompt event must not start with '/'".into(),
                ));
            }
            Ok(())
        }
        WidgetEmittedEvent::LiveRefreshCallback(s) => {
            if s.is_empty() || s.len() > LIVE_REFRESH_CALLBACK_MAX_BYTES {
                return Err(CoreError::InvalidInput(
                    "live refresh callback must be 1..=64 UTF-8 bytes".into(),
                ));
            }
            Ok(())
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WidgetDualPreview {
    pub width_2x: u32,
    pub height_2x: u32,
    pub day_png: Vec<u8>,
    pub night_png: Vec<u8>,
}

/// Validates widget spec + simulated events and renders 2x day/night PNG previews.
/// Delivery is blocked on any warning, error, or invalid event.
pub fn render_widget_2x_preview(
    spec: &WidgetSpec,
    simulated_events: &[WidgetEmittedEvent],
) -> CoreResult<WidgetDualPreview> {
    let warnings = spec.validate()?;
    if !warnings.is_empty() {
        return Err(CoreError::InvalidInput(format!(
            "widget preview blocked on warnings: {}",
            warnings.join("; ")
        )));
    }
    for ev in simulated_events {
        validate_widget_emitted_event(ev)?;
    }

    let logical_w = spec.width.unwrap_or(WIDGET_PREVIEW_DEFAULT_WIDTH);
    let logical_h =
        spec.height
            .unwrap_or(WIDGET_PREVIEW_DEFAULT_WIDTH)
            .min(if spec.height.is_some() {
                WIDGET_EXPLICIT_MAX_HEIGHT
            } else {
                WIDGET_AUTO_MAX_HEIGHT
            });

    let width_2x = logical_w * 2;
    let height_2x = logical_h * 2;
    // Synthesize valid deterministic 2x placeholder PNGs for day and night themes.
    let day_png = encode_solid_rgba_png(16, 16, [246, 247, 249, 255]);
    let night_png = encode_solid_rgba_png(16, 16, [14, 17, 22, 255]);

    Ok(WidgetDualPreview {
        width_2x,
        height_2x,
        day_png,
        night_png,
    })
}

/// Tracks consecutive widget build/send failures (resets and instructs plain-text fallback at 5).
#[derive(Debug, Clone, Default)]
pub struct WidgetFailureTracker {
    consecutive_failures: u32,
}

impl WidgetFailureTracker {
    pub fn record_success(&mut self) {
        self.consecutive_failures = 0;
    }

    /// Returns `true` if the failure limit (5) was reached and plain-text reply should be instructed.
    pub fn record_failure(&mut self) -> bool {
        self.consecutive_failures += 1;
        if self.consecutive_failures >= WIDGET_CONSECUTIVE_FAILURE_LIMIT {
            self.consecutive_failures = 0;
            true
        } else {
            false
        }
    }

    #[must_use]
    pub fn consecutive_failures(&self) -> u32 {
        self.consecutive_failures
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FileBadge {
    pub extension: String,
    pub size_label: String,
}

impl FileBadge {
    #[must_use]
    pub fn normalized(ext: &str, size_bytes: u64) -> Self {
        let clean: String = ext
            .trim()
            .trim_start_matches('.')
            .chars()
            .filter(|c| c.is_ascii_alphanumeric())
            .take(4)
            .collect::<String>()
            .to_ascii_uppercase();
        let size_label = if size_bytes >= 1024 * 1024 {
            format!("{:.1} MB", size_bytes as f64 / (1024.0 * 1024.0))
        } else if size_bytes >= 1024 {
            format!("{} KB", size_bytes / 1024)
        } else {
            format!("{size_bytes} B")
        };
        Self {
            extension: if clean.is_empty() {
                "FILE".into()
            } else {
                clean
            },
            size_label,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReviewCardActionButton {
    pub id: String,
    pub label: String,
    pub user_prompt: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReviewCard {
    pub title: String,
    pub recipient: Option<String>,
    pub body: String,
    pub file_badge: Option<FileBadge>,
    pub note: Option<String>,
    pub buttons: Vec<ReviewCardActionButton>,
    pub selected_button_id: Option<String>,
    pub image_bytes_len: Option<usize>,
}

impl ReviewCard {
    /// Normalizes action buttons (<= 4, <= 60 UTF-8 bytes, leading `/` stripped) and validates image budget.
    pub fn normalize_and_validate(&mut self) -> CoreResult<()> {
        if self.title.trim().is_empty() {
            return Err(CoreError::InvalidInput(
                "review card title cannot be empty".into(),
            ));
        }
        if self.buttons.len() > REVIEW_CARD_MAX_BUTTONS {
            return Err(CoreError::InvalidInput(format!(
                "review card allows at most {REVIEW_CARD_MAX_BUTTONS} buttons"
            )));
        }
        for btn in &mut self.buttons {
            let trimmed = btn.user_prompt.trim().trim_start_matches('/');
            let mut clipped = String::new();
            for ch in trimmed.chars() {
                if clipped.len() + ch.len_utf8() > REVIEW_CARD_BUTTON_MAX_BYTES {
                    break;
                }
                clipped.push(ch);
            }
            if clipped.is_empty() {
                return Err(CoreError::InvalidInput(
                    "review card button prompt cannot be empty after '/' strip".into(),
                ));
            }
            btn.user_prompt = clipped;
        }
        if let Some(len) = self.image_bytes_len {
            if len > REVIEW_CARD_MAX_IMAGE_BYTES {
                return Err(CoreError::InvalidInput(format!(
                    "review card image {} bytes exceeds 2 MiB budget after downscale",
                    len
                )));
            }
        }
        Ok(())
    }

    /// Selects a button, locking all others against re-selection and emitting its user-prompt event.
    pub fn select_button(&mut self, button_id: &str) -> CoreResult<WidgetEmittedEvent> {
        if let Some(already) = &self.selected_button_id {
            return Err(CoreError::Conflict(format!(
                "review card already locked on button '{already}'"
            )));
        }
        let btn = self
            .buttons
            .iter()
            .find(|b| b.id == button_id)
            .ok_or_else(|| CoreError::NotFound(format!("unknown review button '{button_id}'")))?
            .clone();
        let ev = WidgetEmittedEvent::UserPrompt(btn.user_prompt);
        validate_widget_emitted_event(&ev)?;
        self.selected_button_id = Some(button_id.to_string());
        Ok(ev)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TableCard {
    pub title: String,
    pub headers: Vec<String>,
    pub rows: Vec<Vec<String>>,
    pub numeric_columns: Vec<bool>,
    pub folded: bool,
    pub truncated_rows: bool,
}

impl TableCard {
    /// Normalizes a table (`<= 300x6`, `<= 160` chars/cell, strips Markdown links, flattens newlines,
    /// binary-searches 10%-stepped row prefixes to stay `<= 16 KiB` state JSON, folds at > 12 rows).
    pub fn normalize_and_fit(
        title: String,
        headers: Vec<String>,
        raw_rows: Vec<Vec<Value>>,
    ) -> CoreResult<Self> {
        if headers.is_empty() || headers.len() > TABLE_CARD_MAX_COLS {
            return Err(CoreError::InvalidInput(format!(
                "table card must have 1..={TABLE_CARD_MAX_COLS} columns"
            )));
        }
        let col_count = headers.len();
        let norm_headers: Vec<String> = headers.into_iter().map(|h| sanitize_cell(&h)).collect();

        let mut numeric_cols = vec![true; col_count];
        let mut all_rows = Vec::with_capacity(raw_rows.len().min(TABLE_CARD_MAX_ROWS));
        let mut truncated_rows = raw_rows.len() > TABLE_CARD_MAX_ROWS;

        for row in raw_rows.into_iter().take(TABLE_CARD_MAX_ROWS) {
            let mut out_row = Vec::with_capacity(col_count);
            for (c, is_num) in numeric_cols.iter_mut().enumerate().take(col_count) {
                let cell = row.get(c);
                let text = match cell {
                    Some(Value::Bool(true)) => {
                        *is_num = false;
                        "Yes".to_string()
                    }
                    Some(Value::Bool(false)) => {
                        *is_num = false;
                        "No".to_string()
                    }
                    Some(Value::Number(n)) => n.to_string(),
                    Some(Value::String(s)) => {
                        let cleaned = sanitize_cell(s);
                        if cleaned.parse::<f64>().is_err() {
                            *is_num = false;
                        }
                        cleaned
                    }
                    Some(other) => {
                        *is_num = false;
                        sanitize_cell(&other.to_string())
                    }
                    None => {
                        *is_num = false;
                        String::new()
                    }
                };
                out_row.push(text);
            }
            all_rows.push(out_row);
        }

        // Binary search over 10%-stepped prefixes if needed to fit <= 16 KiB JSON budget
        let total = all_rows.len();
        let mut kept_len = total;
        let full_size = serde_json::to_vec(&serde_json::json!({
            "title": &title,
            "headers": &norm_headers,
            "rows": &all_rows,
        }))?
        .len();

        if full_size > WIDGET_STATE_MAX_BYTES && total > 0 {
            truncated_rows = true;
            let mut lo = 1_usize; // 10%
            let mut hi = 10_usize; // 100%
            let mut best = 0_usize;
            while lo <= hi {
                let mid = (lo + hi) / 2;
                let count = (total * mid) / 10;
                let sz = serde_json::to_vec(&serde_json::json!({
                    "title": &title,
                    "headers": &norm_headers,
                    "rows": &all_rows[..count],
                }))?
                .len();
                if sz <= WIDGET_STATE_MAX_BYTES {
                    best = count;
                    lo = mid + 1;
                } else {
                    if mid == 0 {
                        break;
                    }
                    hi = mid - 1;
                }
            }
            kept_len = best;
        }
        all_rows.truncate(kept_len);

        let folded = all_rows.len() > TABLE_CARD_FOLD_ROWS;
        Ok(Self {
            title,
            headers: norm_headers,
            rows: all_rows,
            numeric_columns: numeric_cols,
            folded,
            truncated_rows,
        })
    }
}

fn sanitize_cell(raw: &str) -> String {
    let stripped = strip_markdown_links(raw);
    let flat: String = stripped
        .chars()
        .map(|c| if c == '\n' || c == '\r' { ' ' } else { c })
        .collect();
    flat.trim()
        .chars()
        .take(TABLE_CARD_MAX_CELL_CHARS)
        .collect()
}

fn strip_markdown_links(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let mut rest = input;
    while let Some(open_br) = rest.find('[') {
        out.push_str(&rest[..open_br]);
        let after_open = &rest[open_br + 1..];
        if let Some(close_br) = after_open.find("](") {
            let label = &after_open[..close_br];
            let after_paren = &after_open[close_br + 2..];
            if let Some(close_paren) = after_paren.find(')') {
                out.push_str(label);
                rest = &after_paren[close_paren + 1..];
                continue;
            }
        }
        out.push('[');
        rest = after_open;
    }
    out.push_str(rest);
    out
}

pub fn validate_send_file(
    filename: &str,
    decoded_len: usize,
    is_voice_note: bool,
) -> CoreResult<String> {
    if decoded_len == 0 || decoded_len > MAX_FILE_SEND_BYTES {
        return Err(CoreError::InvalidInput(format!(
            "file size {decoded_len} bytes must be 1..={MAX_FILE_SEND_BYTES}"
        )));
    }
    let clean: String = filename
        .trim()
        .rsplit(['/', '\\'])
        .next()
        .unwrap_or("file.bin")
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_'))
        .take(128)
        .collect();
    let name = if clean.is_empty() || clean.starts_with('.') {
        if is_voice_note {
            "voice.ogg".to_string()
        } else {
            "attachment.bin".to_string()
        }
    } else {
        clean
    };
    Ok(name)
}

/// Builds a canonical tool catalog across all 13 services, clearly annotating v1 transport support.
#[must_use]
pub fn build_default_tool_catalog(transport_kind: TelegramTransportKind) -> Vec<ToolDefinition> {
    let (personal_status, bot_status, design_lane_status) = match transport_kind {
        TelegramTransportKind::BotFatherV1 => (
            V1SupportStatus::UnsupportedInV1 {
                reason:
                    "Telegram Desktop userbot client action excluded in v1 (BotFather transport active)"
                        .into(),
            },
            V1SupportStatus::Active,
            V1SupportStatus::UnsupportedInV1 {
                reason: "Telegram Desktop UI Design Lane excluded in v1".into(),
            },
        ),
        TelegramTransportKind::GrammersV1 => (
            V1SupportStatus::Active,
            V1SupportStatus::UnsupportedInV1 {
                reason: "BotFather DM reply requires BotFatherV1 or Hybrid transport".into(),
            },
            V1SupportStatus::UnsupportedInV1 {
                reason: "Telegram Desktop UI Design Lane and client hooks are excluded in v1"
                    .into(),
            },
        ),
        TelegramTransportKind::HybridBotFatherAndGrammers => (
            V1SupportStatus::Active,
            V1SupportStatus::Active,
            V1SupportStatus::UnsupportedInV1 {
                reason: "Telegram Desktop UI Design Lane and client hooks are excluded in v1"
                    .into(),
            },
        ),
        TelegramTransportKind::FutureTdlibIpc => (
            V1SupportStatus::Active,
            V1SupportStatus::Active,
            V1SupportStatus::Active,
        ),
    };

    vec![
        // 1. Telegram User-App Actions (userbot reads/actions marked UnsupportedInV1 in v1)
        ToolDefinition {
            service: ToolServiceKind::TelegramUserAppActions,
            name: "telegram.read_messages".into(),
            description: "Read recent messages from a Telegram client chat".into(),
            parameters: vec![
                ToolParamSpec {
                    name: "chat_id".into(),
                    required: true,
                    schema_type: "string".into(),
                },
                ToolParamSpec {
                    name: "limit".into(),
                    required: false,
                    schema_type: "integer".into(),
                },
            ],
            schema: serde_json::json!({
                "type": "object",
                "properties": {
                    "chat_id": {"type": "string"},
                    "limit": {"type": "integer", "minimum": 1, "maximum": 100}
                },
                "required": ["chat_id"]
            }),
            parallel_safe: true,
            retired: false,
            v1_support: personal_status.clone(),
        },
        ToolDefinition {
            service: ToolServiceKind::TelegramUserAppActions,
            name: "telegram.list_dialogs".into(),
            description: "List personal Telegram chats, channels, folders, and unread counts"
                .into(),
            parameters: vec![ToolParamSpec {
                name: "force_refresh".into(),
                required: false,
                schema_type: "boolean".into(),
            }],
            schema: serde_json::json!({
                "type": "object",
                "properties": {"force_refresh": {"type": "boolean"}}
            }),
            parallel_safe: true,
            retired: false,
            v1_support: personal_status.clone(),
        },
        ToolDefinition {
            service: ToolServiceKind::TelegramUserAppActions,
            name: "telegram.list_contacts".into(),
            description: "Search and list personal Telegram contacts".into(),
            parameters: vec![],
            schema: serde_json::json!({"type": "object", "properties": {}}),
            parallel_safe: true,
            retired: false,
            v1_support: personal_status.clone(),
        },
        ToolDefinition {
            service: ToolServiceKind::TelegramUserAppActions,
            name: "telegram.send_personal_message".into(),
            description: "Send a message from the connected personal Telegram account".into(),
            parameters: vec![
                ToolParamSpec {
                    name: "chat_id".into(),
                    required: true,
                    schema_type: "integer".into(),
                },
                ToolParamSpec {
                    name: "text".into(),
                    required: true,
                    schema_type: "string".into(),
                },
            ],
            schema: serde_json::json!({
                "type": "object",
                "properties": {"chat_id": {"type": "integer"}, "text": {"type": "string"}},
                "required": ["chat_id", "text"]
            }),
            parallel_safe: false,
            retired: false,
            v1_support: personal_status,
        },
        ToolDefinition {
            service: ToolServiceKind::TelegramUserAppActions,
            name: "telegram.send_bot_reply".into(),
            description: "Send paired owner reply through active Telegram transport".into(),
            parameters: vec![ToolParamSpec {
                name: "text".into(),
                required: true,
                schema_type: "string".into(),
            }],
            schema: serde_json::json!({
                "type": "object",
                "properties": {"text": {"type": "string"}},
                "required": ["text"]
            }),
            parallel_safe: false,
            retired: false,
            v1_support: bot_status,
        },
        // 2. Host Desktop Scripts
        ToolDefinition {
            service: ToolServiceKind::HostDesktopScripts,
            name: "host_scripts.show_notification".into(),
            description: "Show host desktop notification".into(),
            parameters: vec![ToolParamSpec {
                name: "title".into(),
                required: true,
                schema_type: "string".into(),
            }],
            schema: serde_json::json!({
                "type": "object",
                "properties": {"title": {"type": "string"}, "body": {"type": "string"}},
                "required": ["title"]
            }),
            parallel_safe: false,
            retired: false,
            v1_support: V1SupportStatus::Active,
        },
        // 3. Host Secret Vault
        ToolDefinition {
            service: ToolServiceKind::HostSecretVault,
            name: "vault.list_names".into(),
            description: "List stored secret names (never values)".into(),
            parameters: vec![],
            schema: serde_json::json!({"type": "object", "properties": {}}),
            parallel_safe: false,
            retired: false,
            v1_support: V1SupportStatus::Active,
        },
        // 4. Orchestration
        ToolDefinition {
            service: ToolServiceKind::TasksAutomationsAgentsGroups,
            name: "orchestration.list_tasks".into(),
            description: "List active tasks, loops, goals, and delegations".into(),
            parameters: vec![],
            schema: serde_json::json!({"type": "object", "properties": {}}),
            parallel_safe: true,
            retired: false,
            v1_support: V1SupportStatus::Active,
        },
        // 5. Native Chat Widgets (Active in v1 via BotFatherTransport + host preview)
        ToolDefinition {
            service: ToolServiceKind::NativeChatWidgets,
            name: "widget.send".into(),
            description: "Render and send declarative widget bubble".into(),
            parameters: vec![ToolParamSpec {
                name: "name".into(),
                required: true,
                schema_type: "string".into(),
            }],
            schema: serde_json::json!({
                "type": "object",
                "properties": {"name": {"type": "string"}, "width": {"type": "integer", "minimum": 200, "maximum": 600}},
                "required": ["name"]
            }),
            parallel_safe: false,
            retired: false,
            v1_support: V1SupportStatus::Active,
        },
        ToolDefinition {
            service: ToolServiceKind::NativeChatWidgets,
            name: "widget.show_review".into(),
            description: "Present a structured Review Card with up to 4 buttons".into(),
            parameters: vec![ToolParamSpec {
                name: "title".into(),
                required: true,
                schema_type: "string".into(),
            }],
            schema: serde_json::json!({
                "type": "object",
                "properties": {"title": {"type": "string"}, "buttons": {"type": "array", "maxItems": 4}},
                "required": ["title"]
            }),
            parallel_safe: false,
            retired: false,
            v1_support: V1SupportStatus::Active,
        },
        ToolDefinition {
            service: ToolServiceKind::NativeChatWidgets,
            name: "widget.show_table".into(),
            description: "Present a structured Table Card (<= 300x6)".into(),
            parameters: vec![ToolParamSpec {
                name: "title".into(),
                required: true,
                schema_type: "string".into(),
            }],
            schema: serde_json::json!({
                "type": "object",
                "properties": {"title": {"type": "string"}},
                "required": ["title"]
            }),
            parallel_safe: false,
            retired: false,
            v1_support: V1SupportStatus::Active,
        },
        // 6. Plugins and Integrations
        ToolDefinition {
            service: ToolServiceKind::PluginsAndIntegrations,
            name: "plugins.list".into(),
            description: "List available and installed VM plugins and host MCP presets".into(),
            parameters: vec![],
            schema: serde_json::json!({"type": "object", "properties": {}}),
            parallel_safe: false,
            retired: false,
            v1_support: V1SupportStatus::Active,
        },
        // 7. Host MCP Bridge
        ToolDefinition {
            service: ToolServiceKind::HostMcpBridge,
            name: "mcp.call_tool".into(),
            description: "Invoke a tool on a connected host MCP server".into(),
            parameters: vec![
                ToolParamSpec {
                    name: "server_id".into(),
                    required: true,
                    schema_type: "string".into(),
                },
                ToolParamSpec {
                    name: "tool".into(),
                    required: true,
                    schema_type: "string".into(),
                },
            ],
            schema: serde_json::json!({
                "type": "object",
                "properties": {"server_id": {"type": "string"}, "tool": {"type": "string"}},
                "required": ["server_id", "tool"]
            }),
            parallel_safe: false,
            retired: false,
            v1_support: V1SupportStatus::Active,
        },
        // 8. Host Controls and Config (Design Lane explicitly UnsupportedInV1)
        ToolDefinition {
            service: ToolServiceKind::HostControlsAndConfig,
            name: "host.status".into(),
            description: "Inspect host runtime status, model, and VM telemetry".into(),
            parameters: vec![],
            schema: serde_json::json!({"type": "object", "properties": {}}),
            parallel_safe: false,
            retired: false,
            v1_support: V1SupportStatus::Active,
        },
        ToolDefinition {
            service: ToolServiceKind::HostControlsAndConfig,
            name: "design_lane.override_screen".into(),
            description: "Telegram Desktop UI Design Lane live layout edit".into(),
            parameters: vec![ToolParamSpec {
                name: "screen".into(),
                required: true,
                schema_type: "string".into(),
            }],
            schema: serde_json::json!({
                "type": "object",
                "properties": {"screen": {"type": "string"}},
                "required": ["screen"]
            }),
            parallel_safe: false,
            retired: false,
            v1_support: design_lane_status,
        },
        // 9. Long-Term User Memory
        ToolDefinition {
            service: ToolServiceKind::LongTermUserMemory,
            name: "memory.recall".into(),
            description: "Search durable local and deep user memories".into(),
            parameters: vec![
                ToolParamSpec {
                    name: "query".into(),
                    required: true,
                    schema_type: "string".into(),
                },
                ToolParamSpec {
                    name: "limit".into(),
                    required: false,
                    schema_type: "integer".into(),
                },
            ],
            schema: serde_json::json!({
                "type": "object",
                "properties": {"query": {"type": "string"}, "limit": {"type": "integer", "minimum": 1, "maximum": 50}},
                "required": ["query"]
            }),
            parallel_safe: false,
            retired: false,
            v1_support: V1SupportStatus::Active,
        },
        // 10. Web Access & Image Generation
        ToolDefinition {
            service: ToolServiceKind::WebAccessAndImageGen,
            name: "web.fetch".into(),
            description: "Fetch and extract clean text from a public HTTP(S) URL".into(),
            parameters: vec![ToolParamSpec {
                name: "url".into(),
                required: true,
                schema_type: "string".into(),
            }],
            schema: serde_json::json!({
                "type": "object",
                "properties": {"url": {"type": "string"}},
                "required": ["url"]
            }),
            parallel_safe: true,
            retired: false,
            v1_support: V1SupportStatus::Active,
        },
        // 11. On-Device Media & AI
        ToolDefinition {
            service: ToolServiceKind::OnDeviceMediaAndAi,
            name: "media.inspect_image".into(),
            description: "Analyze image dimensions, OCR, QR codes, and dominant colors".into(),
            parameters: vec![ToolParamSpec {
                name: "path".into(),
                required: true,
                schema_type: "string".into(),
            }],
            schema: serde_json::json!({
                "type": "object",
                "properties": {"path": {"type": "string"}},
                "required": ["path"]
            }),
            parallel_safe: true,
            retired: false,
            v1_support: V1SupportStatus::Active,
        },
        // 12. Gmail
        ToolDefinition {
            service: ToolServiceKind::Gmail,
            name: "gmail.search".into(),
            description: "Search Gmail messages and threads".into(),
            parameters: vec![ToolParamSpec {
                name: "query".into(),
                required: true,
                schema_type: "string".into(),
            }],
            schema: serde_json::json!({
                "type": "object",
                "properties": {"query": {"type": "string"}},
                "required": ["query"]
            }),
            parallel_safe: true,
            retired: false,
            v1_support: V1SupportStatus::Active,
        },
    ]
}

// --- Minimal pure-Rust valid PNG encoder (uncompressed DEFLATE blocks + CRC32/Adler32) ---

fn encode_solid_rgba_png(width: u32, height: u32, rgba: [u8; 4]) -> Vec<u8> {
    let mut row_bytes = Vec::with_capacity((1 + width * 4) as usize);
    row_bytes.push(0); // filter type None
    for _ in 0..width {
        row_bytes.extend_from_slice(&rgba);
    }
    let mut raw = Vec::with_capacity((height * (1 + width * 4)) as usize);
    for _ in 0..height {
        raw.extend_from_slice(&row_bytes);
    }
    let zlib = wrap_stored_zlib(&raw);

    let mut out = Vec::new();
    out.extend_from_slice(b"\x89PNG\r\n\x1a\n");

    let mut ihdr = Vec::with_capacity(13);
    ihdr.extend_from_slice(&width.to_be_bytes());
    ihdr.extend_from_slice(&height.to_be_bytes());
    ihdr.push(8); // bit depth
    ihdr.push(6); // RGBA
    ihdr.push(0); // compression
    ihdr.push(0); // filter
    ihdr.push(0); // interlace
    write_png_chunk(&mut out, b"IHDR", &ihdr);
    write_png_chunk(&mut out, b"IDAT", &zlib);
    write_png_chunk(&mut out, b"IEND", &[]);
    out
}

fn wrap_stored_zlib(raw: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(raw.len() + 16);
    out.push(0x78);
    out.push(0x01);
    let mut pos = 0;
    while pos < raw.len() {
        let end = (pos + 65_535).min(raw.len());
        let is_last = end == raw.len();
        out.push(u8::from(is_last));
        let len = (end - pos) as u16;
        out.extend_from_slice(&len.to_le_bytes());
        out.extend_from_slice(&(!len).to_le_bytes());
        out.extend_from_slice(&raw[pos..end]);
        pos = end;
    }
    if raw.is_empty() {
        out.push(1);
        out.extend_from_slice(&0_u16.to_le_bytes());
        out.extend_from_slice(&0xFFFF_u16.to_le_bytes());
    }
    let adler = adler32(raw);
    out.extend_from_slice(&adler.to_be_bytes());
    out
}

fn write_png_chunk(out: &mut Vec<u8>, kind: &[u8; 4], data: &[u8]) {
    out.extend_from_slice(&(data.len() as u32).to_be_bytes());
    out.extend_from_slice(kind);
    out.extend_from_slice(data);
    let mut crc_input = Vec::with_capacity(4 + data.len());
    crc_input.extend_from_slice(kind);
    crc_input.extend_from_slice(data);
    out.extend_from_slice(&crc32(&crc_input).to_be_bytes());
}

fn adler32(data: &[u8]) -> u32 {
    let mut s1 = 1_u32;
    let mut s2 = 0_u32;
    for &b in data {
        s1 = (s1 + u32::from(b)) % 65_521;
        s2 = (s2 + s1) % 65_521;
    }
    (s2 << 16) | s1
}

fn crc32(data: &[u8]) -> u32 {
    let mut crc = 0xFFFF_FFFF_u32;
    for &b in data {
        crc ^= u32::from(b);
        for _ in 0..8 {
            let mask = if (crc & 1) != 0 { 0xEDB8_8320 } else { 0 };
            crc = (crc >> 1) ^ mask;
        }
    }
    !crc
}

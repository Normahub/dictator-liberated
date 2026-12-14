use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::future::Future;
use std::io::Write;
use std::net::IpAddr;
use std::path::Path;
use std::sync::LazyLock;
use std::time::Duration;

use flate2::write::GzEncoder;
use flate2::Compression;
use regex::Regex;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use url::Url;

use crate::{Result, TelegramError};

pub const MINIAPP_BLANK_LOADER_MAX_BYTES: usize = 4 * 1024; // 4 KiB
pub const MINIAPP_MAX_GZIPPED_BYTES: usize = 60 * 1024; // 60 KiB total budget
pub const MINIAPP_WEBAPP_SCRIPT_BUDGET_BYTES: usize = 21 * 1024; // 21 KiB reserved
pub const MINIAPP_MAX_RAW_ASSETS_BYTES: usize = 1024 * 1024; // 1 MiB
pub const MINIAPP_MAX_SCRIPTS: usize = 64;
pub const MINIAPP_MIN_TABLES: usize = 1;
pub const MINIAPP_MAX_TABLES: usize = 20;
pub const MINIAPP_MIN_COLUMNS: usize = 1;
pub const MINIAPP_MAX_COLUMNS: usize = 30;
pub const MINIAPP_MAX_IDENT_LEN: usize = 32;
pub const MINIAPP_TEXT_MAX_LEN_CAP: usize = 20_000;
pub const MINIAPP_TEXT_DEFAULT_LEN: usize = 1_000;
pub const MENU_BUTTON_URL_MAX_CHARS: usize = 2_048;
pub const MENU_BUTTON_LABEL_MAX_CHARS: usize = 32;
pub const MAX_SAFE_INT_53: i64 = 9_007_199_254_740_991;
pub const MIN_SAFE_INT_53: i64 = -9_007_199_254_740_991;

/// Canonical post-deploy automatic Serverless webhook reclamation schedule (`1s`, `3s`, `8s`).
pub const WEBHOOK_RECLAIM_POST_DEPLOY_DELAYS_SECS: [u64; 3] = [1, 3, 8];
pub const WEBHOOK_RESTORE_POLL_TIMEOUT_SECS: u64 = 15;
pub const WEBHOOK_RESTORE_POLL_INTERVAL_MS: u64 = 100;

static IDENT_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^[a-z][a-z0-9_]{0,31}$").expect("valid ident regex"));
static BOTFATHER_TOKEN_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"\b\d{5,16}:[A-Za-z0-9_-]{30,64}\b").expect("valid token re"));
static GITHUB_TOKEN_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"\bgh[pousr]_[A-Za-z0-9_]{20,}\b").expect("valid gh re"));
static SLACK_TOKEN_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"\bxox[baprs]-[A-Za-z0-9-]{10,}\b").expect("valid slack re"));
static AWS_KEY_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"\bAKIA[0-9A-Z]{16}\b").expect("valid aws re"));
static GOOGLE_KEY_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"\bAIza[0-9A-Za-z_-]{35}\b").expect("valid google re"));
static PEM_KEY_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"-----BEGIN [A-Z0-9 ]*PRIVATE KEY-----").expect("valid pem re"));

const RESERVED_COLUMN_NAMES: [&str; 3] = ["id", "created_at", "updated_at"];

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ColumnType {
    Text,
    Integer,
    Real,
    Boolean,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MiniAppColumn {
    pub name: String,
    #[serde(rename = "type")]
    pub col_type: ColumnType,
    #[serde(default)]
    pub required: bool,
    #[serde(default)]
    pub max_length: Option<usize>,
    #[serde(default)]
    pub min: Option<f64>,
    #[serde(default)]
    pub max: Option<f64>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MiniAppTable {
    pub name: String,
    pub columns: Vec<MiniAppColumn>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MiniAppDbSchema {
    pub tables: Vec<MiniAppTable>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DestructiveMigrationDiff {
    pub dropped_tables: Vec<String>,
    pub dropped_columns: Vec<String>,
    pub altered_columns: Vec<String>,
}

impl DestructiveMigrationDiff {
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.dropped_tables.is_empty()
            && self.dropped_columns.is_empty()
            && self.altered_columns.is_empty()
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WebhookInfo {
    pub url: String,
    #[serde(default)]
    pub pending_update_count: u64,
    #[serde(default)]
    pub has_custom_certificate: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum WebhookReclaimOutcome {
    AlreadyClear,
    ReclaimedServerless {
        url: String,
        pending_update_count: u64,
    },
    ExternalWebhookRequiresConfirmation {
        url: String,
        pending_update_count: u64,
    },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MiniAppProjectSpec {
    pub app_id: String,
    pub serverless_origin: String,
    pub loader_html: String,
    pub assets: BTreeMap<String, Vec<u8>>,
    pub schema_json: String,
}

/// Validates blank public loader (`<= 4 KiB`, no inline `<script>` body).
pub fn validate_blank_loader(loader_html: &str) -> Result<()> {
    if loader_html.len() > MINIAPP_BLANK_LOADER_MAX_BYTES {
        return Err(TelegramError::Other(format!(
            "miniapp public loader exceeds {} bytes ({} bytes)",
            MINIAPP_BLANK_LOADER_MAX_BYTES,
            loader_html.len()
        )));
    }
    let lower = loader_html.to_ascii_lowercase();
    // Reject inline scripts (a <script ...> tag lacking src= or having non-whitespace before </script>).
    let mut rest = lower.as_str();
    while let Some(pos) = rest.find("<script") {
        let after = &rest[pos + 7..];
        let Some(gt) = after.find('>') else {
            return Err(TelegramError::Other(
                "malformed <script> tag in loader".into(),
            ));
        };
        let attrs = &after[..gt];
        let body_and_tail = &after[gt + 1..];
        let Some(end_pos) = body_and_tail.find("</script>") else {
            return Err(TelegramError::Other(
                "unclosed <script> tag in loader".into(),
            ));
        };
        let inline_body = body_and_tail[..end_pos].trim();
        if !attrs.contains("src=") || !inline_body.is_empty() {
            return Err(TelegramError::Other(
                "miniapp blank loader forbids inline script content".into(),
            ));
        }
        rest = &body_and_tail[end_pos + 9..];
    }
    Ok(())
}

/// Validates vanilla HTML/CSS/JS asset bundle sizes (`1..64` scripts, `<= 1 MiB` raw,
/// `<= 60 KiB` gzipped with `21 KiB` reserved for `telegram-web-app.js`).
pub fn validate_bundle_assets(assets: &BTreeMap<String, Vec<u8>>) -> Result<usize> {
    let mut script_count = 0usize;
    let mut raw_total = 0usize;
    let mut encoder = GzEncoder::new(Vec::new(), Compression::default());

    for (name, bytes) in assets {
        let lower = name.to_ascii_lowercase();
        if lower.ends_with(".js") || lower.ends_with(".mjs") {
            script_count += 1;
        }
        raw_total = raw_total.saturating_add(bytes.len());
        if raw_total > MINIAPP_MAX_RAW_ASSETS_BYTES {
            return Err(TelegramError::Other(format!(
                "miniapp raw CSS/JS assets exceed {} bytes",
                MINIAPP_MAX_RAW_ASSETS_BYTES
            )));
        }
        encoder
            .write_all(bytes)
            .map_err(|e| TelegramError::Other(format!("gzip encode failed: {e}")))?;
    }

    if !(1..=MINIAPP_MAX_SCRIPTS).contains(&script_count) {
        return Err(TelegramError::Other(format!(
            "miniapp must contain 1..={} scripts (found {script_count})",
            MINIAPP_MAX_SCRIPTS
        )));
    }

    let compressed = encoder
        .finish()
        .map_err(|e| TelegramError::Other(format!("gzip finalize failed: {e}")))?;
    let max_agent_gzip = MINIAPP_MAX_GZIPPED_BYTES - MINIAPP_WEBAPP_SCRIPT_BUDGET_BYTES;
    if compressed.len() > max_agent_gzip {
        return Err(TelegramError::Other(format!(
            "miniapp gzipped assets ({} bytes) exceed {} byte budget ({} KiB total minus 21 KiB web-app script)",
            compressed.len(),
            max_agent_gzip,
            MINIAPP_MAX_GZIPPED_BYTES / 1024
        )));
    }

    Ok(compressed.len())
}

fn validate_identifier(ident: &str, kind: &str) -> Result<()> {
    if ident.len() > MINIAPP_MAX_IDENT_LEN || !IDENT_RE.is_match(ident) {
        return Err(TelegramError::Other(format!(
            "invalid miniapp {kind} identifier '{ident}'"
        )));
    }
    if ident.starts_with("sqlite_") {
        return Err(TelegramError::Other(format!(
            "miniapp {kind} identifier '{ident}' uses reserved sqlite_ prefix"
        )));
    }
    Ok(())
}

/// Checks JSON string for duplicate object keys at any nesting depth.
fn check_no_duplicate_json_keys(raw: &str) -> Result<()> {
    fn scan_ws(bytes: &[u8], i: &mut usize) {
        while *i < bytes.len() && matches!(bytes[*i], b' ' | b'\t' | b'\r' | b'\n') {
            *i += 1;
        }
    }
    fn parse_str(bytes: &[u8], i: &mut usize) -> Result<String> {
        if bytes.get(*i) != Some(&b'"') {
            return Err(TelegramError::Other("expected JSON string".into()));
        }
        *i += 1;
        let start = *i;
        while *i < bytes.len() {
            match bytes[*i] {
                b'\\' => {
                    *i += 2;
                }
                b'"' => {
                    let s = std::str::from_utf8(&bytes[start..*i])
                        .map_err(|_| TelegramError::Other("invalid UTF-8 in JSON".into()))?
                        .to_string();
                    *i += 1;
                    return Ok(s);
                }
                _ => *i += 1,
            }
        }
        Err(TelegramError::Other("unterminated JSON string".into()))
    }
    fn walk_val(bytes: &[u8], i: &mut usize, depth: usize) -> Result<()> {
        if depth > 32 {
            return Err(TelegramError::Other("JSON nesting exceeds depth 32".into()));
        }
        scan_ws(bytes, i);
        match bytes.get(*i) {
            Some(b'{') => {
                *i += 1;
                scan_ws(bytes, i);
                let mut seen = BTreeSet::new();
                if bytes.get(*i) == Some(&b'}') {
                    *i += 1;
                    return Ok(());
                }
                loop {
                    scan_ws(bytes, i);
                    let key = parse_str(bytes, i)?;
                    if !seen.insert(key.clone()) {
                        return Err(TelegramError::Other(format!(
                            "duplicate JSON key '{key}' in miniapp schema"
                        )));
                    }
                    scan_ws(bytes, i);
                    if bytes.get(*i) != Some(&b':') {
                        return Err(TelegramError::Other("expected ':' in JSON object".into()));
                    }
                    *i += 1;
                    walk_val(bytes, i, depth + 1)?;
                    scan_ws(bytes, i);
                    match bytes.get(*i) {
                        Some(b',') => *i += 1,
                        Some(b'}') => {
                            *i += 1;
                            break;
                        }
                        _ => {
                            return Err(TelegramError::Other("expected ',' or '}' in JSON".into()))
                        }
                    }
                }
                Ok(())
            }
            Some(b'[') => {
                *i += 1;
                scan_ws(bytes, i);
                if bytes.get(*i) == Some(&b']') {
                    *i += 1;
                    return Ok(());
                }
                loop {
                    walk_val(bytes, i, depth + 1)?;
                    scan_ws(bytes, i);
                    match bytes.get(*i) {
                        Some(b',') => *i += 1,
                        Some(b']') => {
                            *i += 1;
                            break;
                        }
                        _ => {
                            return Err(TelegramError::Other("expected ',' or ']' in JSON".into()))
                        }
                    }
                }
                Ok(())
            }
            Some(b'"') => {
                let _ = parse_str(bytes, i)?;
                Ok(())
            }
            Some(_) => {
                while *i < bytes.len()
                    && !matches!(bytes[*i], b',' | b'}' | b']' | b' ' | b'\t' | b'\r' | b'\n')
                {
                    *i += 1;
                }
                Ok(())
            }
            None => Err(TelegramError::Other("unexpected end of JSON".into())),
        }
    }

    let bytes = raw.as_bytes();
    let mut idx = 0usize;
    walk_val(bytes, &mut idx, 0)?;
    Ok(())
}

/// Parses and validates strict miniapp JSON schema (`1..=20` tables, `1..=30` columns).
pub fn parse_and_validate_schema(schema_json: &str) -> Result<MiniAppDbSchema> {
    check_no_duplicate_json_keys(schema_json)?;
    let schema: MiniAppDbSchema = serde_json::from_str(schema_json)
        .map_err(|e| TelegramError::Other(format!("invalid miniapp schema JSON: {e}")))?;

    if !(MINIAPP_MIN_TABLES..=MINIAPP_MAX_TABLES).contains(&schema.tables.len()) {
        return Err(TelegramError::Other(format!(
            "miniapp schema must declare {MINIAPP_MIN_TABLES}..={MINIAPP_MAX_TABLES} tables (found {})",
            schema.tables.len()
        )));
    }

    let mut table_names = BTreeSet::new();
    for table in &schema.tables {
        validate_identifier(&table.name, "table")?;
        if !table_names.insert(table.name.clone()) {
            return Err(TelegramError::Other(format!(
                "duplicate table '{}'",
                table.name
            )));
        }
        if !(MINIAPP_MIN_COLUMNS..=MINIAPP_MAX_COLUMNS).contains(&table.columns.len()) {
            return Err(TelegramError::Other(format!(
                "table '{}' must declare {MINIAPP_MIN_COLUMNS}..={MINIAPP_MAX_COLUMNS} columns",
                table.name
            )));
        }
        let mut col_names = BTreeSet::new();
        for col in &table.columns {
            validate_identifier(&col.name, "column")?;
            if RESERVED_COLUMN_NAMES.contains(&col.name.as_str()) {
                return Err(TelegramError::Other(format!(
                    "column '{}.{}' uses reserved name",
                    table.name, col.name
                )));
            }
            if !col_names.insert(col.name.clone()) {
                return Err(TelegramError::Other(format!(
                    "duplicate column '{}.{}'",
                    table.name, col.name
                )));
            }
            match col.col_type {
                ColumnType::Text => {
                    let len = col.max_length.unwrap_or(MINIAPP_TEXT_DEFAULT_LEN);
                    if !(1..=MINIAPP_TEXT_MAX_LEN_CAP).contains(&len) {
                        return Err(TelegramError::Other(format!(
                            "text column '{}.{}' max_length must be 1..={MINIAPP_TEXT_MAX_LEN_CAP}",
                            table.name, col.name
                        )));
                    }
                }
                ColumnType::Integer | ColumnType::Real => {
                    if let (Some(min), Some(max)) = (col.min, col.max) {
                        if !min.is_finite() || !max.is_finite() || min > max {
                            return Err(TelegramError::Other(format!(
                                "numeric column '{}.{}' has invalid min/max bounds",
                                table.name, col.name
                            )));
                        }
                    }
                    if col.col_type == ColumnType::Integer {
                        for bound in [col.min, col.max].into_iter().flatten() {
                            if !bound.is_finite()
                                || bound < MIN_SAFE_INT_53 as f64
                                || bound > MAX_SAFE_INT_53 as f64
                            {
                                return Err(TelegramError::Other(format!(
                                    "integer column '{}.{}' bound exceeds 53-bit range",
                                    table.name, col.name
                                )));
                            }
                        }
                    }
                }
                ColumnType::Boolean => {}
            }
        }
    }

    Ok(schema)
}

/// Detects destructive schema migrations (dropped tables/columns or altered column types/required flags).
#[must_use]
pub fn detect_destructive_migration(
    previous: &MiniAppDbSchema,
    next: &MiniAppDbSchema,
) -> DestructiveMigrationDiff {
    let next_tables: BTreeMap<&str, &MiniAppTable> =
        next.tables.iter().map(|t| (t.name.as_str(), t)).collect();
    let mut dropped_tables = Vec::new();
    let mut dropped_columns = Vec::new();
    let mut altered_columns = Vec::new();

    for old_table in &previous.tables {
        let Some(new_table) = next_tables.get(old_table.name.as_str()) else {
            dropped_tables.push(old_table.name.clone());
            continue;
        };
        let new_cols: BTreeMap<&str, &MiniAppColumn> = new_table
            .columns
            .iter()
            .map(|c| (c.name.as_str(), c))
            .collect();
        for old_col in &old_table.columns {
            let Some(new_col) = new_cols.get(old_col.name.as_str()) else {
                dropped_columns.push(format!("{}.{}", old_table.name, old_col.name));
                continue;
            };
            if old_col.col_type != new_col.col_type || old_col.required != new_col.required {
                altered_columns.push(format!("{}.{}", old_table.name, old_col.name));
            }
        }
    }

    DestructiveMigrationDiff {
        dropped_tables,
        dropped_columns,
        altered_columns,
    }
}

/// Scans in-memory text or directory tree for symlinks, known host secrets, or credential patterns.
pub fn scan_text_for_secrets(content: &str, known_secrets: &[String]) -> Option<&'static str> {
    for secret in known_secrets {
        if secret.len() >= 6 && content.contains(secret.as_str()) {
            return Some("known host secret");
        }
    }
    if BOTFATHER_TOKEN_RE.is_match(content) {
        return Some("BotFather token pattern");
    }
    if GITHUB_TOKEN_RE.is_match(content) {
        return Some("GitHub token pattern");
    }
    if SLACK_TOKEN_RE.is_match(content) {
        return Some("Slack token pattern");
    }
    if AWS_KEY_RE.is_match(content) {
        return Some("AWS access key pattern");
    }
    if GOOGLE_KEY_RE.is_match(content) {
        return Some("Google API key pattern");
    }
    if PEM_KEY_RE.is_match(content) {
        return Some("PEM private key header");
    }
    None
}

/// Rejects symlinks and scans every file under `project_dir` for leaked secrets.
pub fn scan_project_dir_for_secrets(project_dir: &Path, known_secrets: &[String]) -> Result<()> {
    if !project_dir.exists() {
        return Ok(());
    }
    let mut stack = vec![project_dir.to_path_buf()];
    while let Some(dir) = stack.pop() {
        for entry in fs::read_dir(&dir)
            .map_err(|e| TelegramError::Other(format!("read miniapps dir failed: {e}")))?
        {
            let entry =
                entry.map_err(|e| TelegramError::Other(format!("read dir entry failed: {e}")))?;
            let path = entry.path();
            let meta = fs::symlink_metadata(&path)
                .map_err(|e| TelegramError::Other(format!("lstat failed: {e}")))?;
            if meta.file_type().is_symlink() {
                return Err(TelegramError::Other(format!(
                    "symlinks forbidden in miniapp project: {}",
                    path.display()
                )));
            }
            if meta.is_dir() {
                stack.push(path);
            } else if meta.is_file() {
                let bytes = fs::read(&path)
                    .map_err(|e| TelegramError::Other(format!("read miniapp file failed: {e}")))?;
                let text = String::from_utf8_lossy(&bytes);
                if let Some(kind) = scan_text_for_secrets(&text, known_secrets) {
                    return Err(TelegramError::Other(format!(
                        "secret detected ({kind}) in miniapp file {}",
                        path.display()
                    )));
                }
            }
        }
    }
    Ok(())
}

/// Validates owner-private menu button URL & label (HTTPS port 443, public non-IP host, no credentials).
pub fn validate_menu_button_params(
    url_str: &str,
    label: Option<&str>,
    expected_serverless_app_id: Option<&str>,
) -> Result<(String, String)> {
    if url_str.chars().count() > MENU_BUTTON_URL_MAX_CHARS {
        return Err(TelegramError::Other(
            "menu button URL exceeds 2,048 chars".into(),
        ));
    }
    let parsed = Url::parse(url_str)
        .map_err(|e| TelegramError::Other(format!("invalid menu button URL: {e}")))?;
    if parsed.scheme() != "https" {
        return Err(TelegramError::Other(
            "menu button URL must use https://".into(),
        ));
    }
    if parsed.port().is_some_and(|p| p != 443) {
        return Err(TelegramError::Other(
            "menu button URL must use default HTTPS port 443".into(),
        ));
    }
    if !parsed.username().is_empty() || parsed.password().is_some() {
        return Err(TelegramError::Other(
            "menu button URL must not contain embedded credentials".into(),
        ));
    }
    let host = parsed
        .host_str()
        .filter(|h| !h.is_empty())
        .ok_or_else(|| TelegramError::Other("menu button URL missing host".into()))?
        .to_ascii_lowercase();
    if host == "localhost"
        || host.ends_with(".localhost")
        || host.ends_with(".local")
        || host.parse::<IpAddr>().is_ok()
    {
        return Err(TelegramError::Other(
            "menu button URL must be a public non-IP hostname".into(),
        ));
    }
    if let Some(app_id) = expected_serverless_app_id {
        if !app_id.is_empty()
            && !host.contains(&app_id.to_ascii_lowercase())
            && !parsed.path().contains(app_id)
        {
            return Err(TelegramError::Other(
                "Serverless menu button URL does not match paired bot app ID".into(),
            ));
        }
    }

    let clean_label = label.unwrap_or("Open").trim();
    if clean_label.contains('\n') || clean_label.contains('\r') {
        return Err(TelegramError::Other(
            "menu button label must be single-line".into(),
        ));
    }
    if clean_label.is_empty() || clean_label.chars().count() > MENU_BUTTON_LABEL_MAX_CHARS {
        return Err(TelegramError::Other(format!(
            "menu button label must be 1..={MENU_BUTTON_LABEL_MAX_CHARS} chars"
        )));
    }
    Ok((parsed.to_string(), clean_label.to_string()))
}

/// Builds the Bot API `setChatMenuButton` payload scoped strictly to the owner's private chat.
#[must_use]
pub fn build_owner_menu_button_payload(owner_chat_id: i64, label: &str, url: &str) -> Value {
    json!({
        "chat_id": owner_chat_id,
        "menu_button": {
            "type": "web_app",
            "text": label,
            "web_app": { "url": url }
        }
    })
}

/// Returns true when `webhook_url` is a confirmed Serverless webhook belonging to the paired bot's
/// Mini App / Serverless deployment (safe to automatically delete while preserving pending updates).
#[must_use]
pub fn is_confirmed_serverless_webhook(
    webhook_url: &str,
    confirmed_serverless_origins_or_ids: &[String],
) -> bool {
    let Ok(parsed) = Url::parse(webhook_url.trim()) else {
        return false;
    };
    if parsed.scheme() != "https" {
        return false;
    }
    let Some(host) = parsed.host_str().map(str::to_ascii_lowercase) else {
        return false;
    };

    for marker in confirmed_serverless_origins_or_ids {
        let m = marker.trim().to_ascii_lowercase();
        if m.is_empty() {
            continue;
        }
        if let Ok(origin_url) = Url::parse(&m) {
            if let Some(origin_host) = origin_url.host_str() {
                if host == origin_host.to_ascii_lowercase() {
                    return true;
                }
            }
        } else if host == m || host.starts_with(&format!("{m}.")) {
            return true;
        }
    }

    false
}

/// Host Mini Apps Serverless proxy and automatic webhook reclaimer.
#[derive(Debug, Default, Clone)]
pub struct MiniAppsProxy {
    pub confirmed_serverless_markers: Vec<String>,
}

impl MiniAppsProxy {
    #[must_use]
    pub fn new(confirmed_serverless_markers: Vec<String>) -> Self {
        Self {
            confirmed_serverless_markers,
        }
    }

    pub fn add_confirmed_marker(&mut self, marker: impl Into<String>) {
        let m = marker.into();
        if !m.is_empty() && !self.confirmed_serverless_markers.contains(&m) {
            self.confirmed_serverless_markers.push(m);
        }
    }

    /// Inspects the bot's active webhook via `get_webhook_info` and automatically deletes it
    /// (preserving pending updates: `drop_pending_updates: false`) ONLY if it matches a confirmed
    /// Serverless webhook. Non-Serverless external webhooks are never auto-deleted.
    pub async fn inspect_and_reclaim_webhook<FGet, FutGet, FDel, FutDel>(
        &self,
        get_webhook_info: FGet,
        delete_webhook_preserving_updates: FDel,
    ) -> Result<WebhookReclaimOutcome>
    where
        FGet: FnOnce() -> FutGet,
        FutGet: Future<Output = Result<WebhookInfo>>,
        FDel: FnOnce() -> FutDel,
        FutDel: Future<Output = Result<()>>,
    {
        let info = get_webhook_info().await?;
        let url = info.url.trim().to_string();
        if url.is_empty() {
            return Ok(WebhookReclaimOutcome::AlreadyClear);
        }

        if is_confirmed_serverless_webhook(&url, &self.confirmed_serverless_markers) {
            delete_webhook_preserving_updates().await?;
            return Ok(WebhookReclaimOutcome::ReclaimedServerless {
                url,
                pending_update_count: info.pending_update_count,
            });
        }

        Ok(WebhookReclaimOutcome::ExternalWebhookRequiresConfirmation {
            url,
            pending_update_count: info.pending_update_count,
        })
    }

    /// Runs automatic post-deploy Serverless webhook reclamation checks across `delays`
    /// (canonical schedule: `[1s, 3s, 8s]` post-deploy).
    pub async fn run_scheduled_reclamation<FGet, FutGet, FDel, FutDel>(
        &self,
        delays: &[Duration],
        mut get_webhook_info: FGet,
        mut delete_webhook_preserving_updates: FDel,
    ) -> Result<Vec<WebhookReclaimOutcome>>
    where
        FGet: FnMut() -> FutGet,
        FutGet: Future<Output = Result<WebhookInfo>>,
        FDel: FnMut() -> FutDel,
        FutDel: Future<Output = Result<()>>,
    {
        let mut outcomes = Vec::with_capacity(delays.len());
        let mut prev_elapsed = Duration::ZERO;
        for &target_offset in delays {
            let sleep_dur = target_offset.saturating_sub(prev_elapsed);
            if !sleep_dur.is_zero() {
                tokio::time::sleep(sleep_dur).await;
            }
            prev_elapsed = target_offset;

            let info = get_webhook_info().await?;
            let url = info.url.trim().to_string();
            if url.is_empty() {
                outcomes.push(WebhookReclaimOutcome::AlreadyClear);
            } else if is_confirmed_serverless_webhook(&url, &self.confirmed_serverless_markers) {
                delete_webhook_preserving_updates().await?;
                outcomes.push(WebhookReclaimOutcome::ReclaimedServerless {
                    url,
                    pending_update_count: info.pending_update_count,
                });
            } else {
                outcomes.push(WebhookReclaimOutcome::ExternalWebhookRequiresConfirmation {
                    url,
                    pending_update_count: info.pending_update_count,
                });
            }
        }
        Ok(outcomes)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn validates_schema_and_detects_destructive_migrations() {
        let s1 = r#"{
            "tables": [{
                "name": "tasks",
                "columns": [
                    { "name": "title", "type": "text", "required": true, "max_length": 200 },
                    { "name": "priority", "type": "integer", "min": 1, "max": 5 }
                ]
            }]
        }"#;
        let parsed1 = parse_and_validate_schema(s1).unwrap();

        // Duplicate key must be rejected
        let dup = r#"{"tables":[{"name":"a","name":"b","columns":[{"name":"x","type":"text"}]}]}"#;
        assert!(parse_and_validate_schema(dup).is_err());

        // Safe addition
        let s2 = r#"{
            "tables": [{
                "name": "tasks",
                "columns": [
                    { "name": "title", "type": "text", "required": true, "max_length": 500 },
                    { "name": "priority", "type": "integer", "min": 1, "max": 5 },
                    { "name": "done", "type": "boolean" }
                ]
            }]
        }"#;
        let parsed2 = parse_and_validate_schema(s2).unwrap();
        assert!(detect_destructive_migration(&parsed1, &parsed2).is_empty());

        // Destructive drop + type change
        let s3 = r#"{
            "tables": [{
                "name": "tasks",
                "columns": [
                    { "name": "title", "type": "integer", "required": true }
                ]
            }]
        }"#;
        let parsed3 = parse_and_validate_schema(s3).unwrap();
        let diff = detect_destructive_migration(&parsed1, &parsed3);
        assert_eq!(diff.dropped_columns, vec!["tasks.priority"]);
        assert_eq!(diff.altered_columns, vec!["tasks.title"]);
    }

    #[test]
    fn secret_scanner_catches_tokens_and_keys() {
        assert!(scan_text_for_secrets(
            "const t = '123456789:ABCDEFGHIJKLMNOPQRSTUVWXYZabcdef';",
            &[],
        )
        .is_some());
        assert!(scan_text_for_secrets("AKIAIOSFODNN7EXAMPLE", &[]).is_some());
        assert!(scan_text_for_secrets("clean js code", &[]).is_none());
    }

    #[test]
    fn confirmed_serverless_webhook_matching_ignores_external_urls() {
        let markers = vec!["https://my-app.serverless.example".to_string()];
        assert!(is_confirmed_serverless_webhook(
            "https://my-app.serverless.example/webhook",
            &markers
        ));
        assert!(!is_confirmed_serverless_webhook(
            "https://evil-external.example/webhook",
            &markers
        ));
    }
}

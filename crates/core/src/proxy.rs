use std::collections::{BTreeMap, BTreeSet, HashMap, VecDeque};
use std::future::Future;
use std::net::IpAddr;
use std::path::PathBuf;
use std::pin::Pin;
use std::sync::Arc;
use std::time::{Duration, Instant};

use chrono::{NaiveDate, Utc};
use dictator_liberated_platform_common::{
    EphemeralHttpClient, EphemeralHttpRequest, HttpMethod, SecretVault, VsockConnection,
    VsockListener,
};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::sync::{watch, Mutex, RwLock, Semaphore};

use crate::anthropic_bridge::{
    anthropic_messages_to_openai_chat, openai_chat_to_anthropic_messages,
    AnthropicToOpenAiSseTranslator,
};
use crate::config::{validate_daily_request_limit, HarnessConfig};
use crate::diagnostics::SecretScrubber;
use crate::error::{CoreError, CoreResult};
use crate::llm::{
    classify_llm_subpath, is_claude_model, normalize_anthropic_messages_request,
    normalize_chat_completions_request, normalize_responses_request, ProviderKind,
    NORMAHUB_ANTHROPIC_BASE_URL,
};
use crate::persistence::PersistenceManager;
use crate::ssrf::SsrfGuard;

pub const VSOCK_PORT_HOST_PROXY: u32 = 8080;
pub const VSOCK_PORT_HERMES_GATEWAY: u32 = 8642;
pub const VSOCK_PORT_WHISPER: u32 = 8643;
pub const VSOCK_PORT_DEEP_MEMORY: u32 = 8888;

pub const PRIVILEGED_GUEST_PORT_MIN: u32 = 512;
pub const PRIVILEGED_GUEST_PORT_MAX: u32 = 1023;

pub const MAX_PROXY_HEADER_BYTES: usize = 64 * 1024; // 64 KiB
pub const MAX_PROXY_BODY_BYTES: usize = 64 * 1024 * 1024; // 64 MiB
pub const MAX_CHUNK_LINE_BYTES: usize = 1024; // 1 KiB
pub const MAX_TRAILER_BYTES: usize = 8 * 1024; // 8 KiB
pub const PROXY_IO_TIMEOUT_SECS: u64 = 60;
pub const MAX_CONCURRENT_HEAVY_CALLS: usize = 32;
pub const MAX_SSE_EVENT_BYTES: usize = 16 * 1024 * 1024; // 16 MB
pub const BACKGROUND_MEMORY_HOURLY_BUDGET: usize = 240;
pub const MAX_GUARDIAN_CLAIMS: usize = 512;
pub const MAX_GUARDIAN_RESULTS: usize = 512;
pub const MAX_GUARDIAN_JOBS: usize = 256;
pub const MAX_WIDGET_QUEUE: usize = 256;
pub const GUARDIAN_ENTRY_TTL_SECS: u64 = 3600;
pub const INTERNAL_HERMES_PROFILE_SHARE: &str = "__dictator_liberated_agent_profile";

struct BoundedGuardianMap {
    entries: HashMap<String, (Value, Instant)>,
    order: VecDeque<String>,
    max_entries: usize,
    ttl: Duration,
}

impl BoundedGuardianMap {
    fn new(max_entries: usize, ttl: Duration) -> Self {
        Self {
            entries: HashMap::new(),
            order: VecDeque::new(),
            max_entries: max_entries.max(1),
            ttl,
        }
    }

    fn prune_expired(&mut self, now: Instant) {
        self.entries
            .retain(|_, (_, ts)| now.saturating_duration_since(*ts) < self.ttl);
        self.order.retain(|k| self.entries.contains_key(k));
    }

    fn contains_key(&mut self, key: &str, now: Instant) -> bool {
        self.prune_expired(now);
        self.entries.contains_key(key)
    }

    fn insert(&mut self, key: String, val: Value, now: Instant) {
        self.prune_expired(now);
        if self.entries.contains_key(&key) {
            self.order.retain(|k| k != &key);
        }
        while self.entries.len() >= self.max_entries {
            if let Some(oldest) = self.order.pop_front() {
                self.entries.remove(&oldest);
            } else {
                break;
            }
        }
        self.order.push_back(key.clone());
        self.entries.insert(key, (val, now));
    }
}

#[must_use]
pub fn is_privileged_guest_port(port: u32) -> bool {
    (PRIVILEGED_GUEST_PORT_MIN..=PRIVILEGED_GUEST_PORT_MAX).contains(&port)
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProxyHttpRequest {
    pub method: String,
    pub path: String,
    pub query: Option<String>,
    pub headers: BTreeMap<String, String>,
    pub body: Vec<u8>,
    pub peer_port: u32,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProxyHttpResponse {
    pub status: u16,
    pub headers: BTreeMap<String, String>,
    pub body: Vec<u8>,
}

impl ProxyHttpResponse {
    #[must_use]
    pub fn json(status: u16, val: &Value) -> Self {
        let body = serde_json::to_vec(val).unwrap_or_else(|_| b"{}".to_vec());
        let mut headers = BTreeMap::new();
        headers.insert("Content-Type".into(), "application/json".into());
        headers.insert("Content-Length".into(), body.len().to_string());
        headers.insert("Connection".into(), "close".into());
        Self {
            status,
            headers,
            body,
        }
    }

    #[must_use]
    pub fn text(status: u16, msg: &str) -> Self {
        let body = msg.as_bytes().to_vec();
        let mut headers = BTreeMap::new();
        headers.insert("Content-Type".into(), "text/plain; charset=utf-8".into());
        headers.insert("Content-Length".into(), body.len().to_string());
        headers.insert("Connection".into(), "close".into());
        Self {
            status,
            headers,
            body,
        }
    }

    #[must_use]
    pub fn to_http1_bytes(&self) -> Vec<u8> {
        let reason = match self.status {
            200 => "OK",
            204 => "No Content",
            400 => "Bad Request",
            403 => "Forbidden",
            404 => "Not Found",
            409 => "Conflict",
            429 => "Too Many Requests",
            502 => "Bad Gateway",
            503 => "Service Unavailable",
            _ => "Status",
        };
        let mut out = format!("HTTP/1.1 {} {reason}\r\n", self.status).into_bytes();
        let mut has_conn = false;
        for (k, v) in &self.headers {
            let lower = k.to_ascii_lowercase();
            // Strip hop-by-hop headers (Section 6.1.1)
            if matches!(
                lower.as_str(),
                "transfer-encoding" | "keep-alive" | "content-encoding"
            ) {
                continue;
            }
            if lower == "connection" {
                has_conn = true;
            }
            out.extend_from_slice(format!("{k}: {v}\r\n").as_bytes());
        }
        if !has_conn {
            out.extend_from_slice(b"Connection: close\r\n");
        }
        out.extend_from_slice(b"\r\n");
        out.extend_from_slice(&self.body);
        out
    }
}

/// Parses an HTTP/1.1 request respecting `64 KiB` header cap, `64 MiB` body cap,
/// CRLF line endings, Content-Length, and chunked transfer encoding (`1 KiB` chunk line / `8 KiB` trailers).
pub fn parse_http1_request(raw: &[u8], peer_port: u32) -> CoreResult<ProxyHttpRequest> {
    let header_end = raw
        .windows(4)
        .position(|w| w == b"\r\n\r\n")
        .ok_or_else(|| {
            CoreError::Proxy("malformed HTTP request: missing CRLF header terminator".into())
        })?;

    if header_end > MAX_PROXY_HEADER_BYTES {
        return Err(CoreError::Proxy("HTTP header block exceeds 64 KiB".into()));
    }

    let header_str = std::str::from_utf8(&raw[..header_end])
        .map_err(|_| CoreError::Proxy("HTTP headers must be valid UTF-8".into()))?;
    let mut lines = header_str.split("\r\n");
    let start_line = lines
        .next()
        .ok_or_else(|| CoreError::Proxy("missing HTTP start line".into()))?;
    let mut start_parts = start_line.split_whitespace();
    let method = start_parts
        .next()
        .ok_or_else(|| CoreError::Proxy("missing HTTP method".into()))?
        .to_string();
    let target = start_parts
        .next()
        .ok_or_else(|| CoreError::Proxy("missing HTTP path".into()))?;
    let version = start_parts
        .next()
        .ok_or_else(|| CoreError::Proxy("missing HTTP version".into()))?;
    if !version.starts_with("HTTP/1.") || start_parts.next().is_some() {
        return Err(CoreError::Proxy("malformed HTTP request line".into()));
    }

    let (path, query) = match target.split_once('?') {
        Some((p, q)) => (p.to_string(), Some(q.to_string())),
        None => (target.to_string(), None),
    };

    let mut headers = BTreeMap::new();
    for line in lines {
        let (k, v) = line
            .split_once(':')
            .ok_or_else(|| CoreError::Proxy(format!("malformed HTTP header '{line}'")))?;
        headers.insert(k.trim().to_ascii_lowercase(), v.trim().to_string());
    }

    let body_slice = &raw[header_end + 4..];
    let body = if headers
        .get("transfer-encoding")
        .is_some_and(|v| v.to_ascii_lowercase().contains("chunked"))
    {
        decode_chunked_body(body_slice)?
    } else if let Some(cl) = headers.get("content-length") {
        let len = cl
            .parse::<usize>()
            .map_err(|_| CoreError::Proxy("invalid Content-Length".into()))?;
        if len > MAX_PROXY_BODY_BYTES {
            return Err(CoreError::Proxy("request body exceeds 64 MiB".into()));
        }
        if body_slice.len() < len {
            return Err(CoreError::Proxy("truncated request body".into()));
        }
        body_slice[..len].to_vec()
    } else {
        Vec::new()
    };

    Ok(ProxyHttpRequest {
        method,
        path,
        query,
        headers,
        body,
        peer_port,
    })
}

fn decode_chunked_body(mut input: &[u8]) -> CoreResult<Vec<u8>> {
    let mut out = Vec::new();
    loop {
        let line_end = input
            .windows(2)
            .position(|w| w == b"\r\n")
            .ok_or_else(|| CoreError::Proxy("malformed chunked encoding".into()))?;
        if line_end > MAX_CHUNK_LINE_BYTES {
            return Err(CoreError::Proxy("chunk size line exceeds 1 KiB".into()));
        }
        let size_str = std::str::from_utf8(&input[..line_end])
            .map_err(|_| CoreError::Proxy("non-UTF8 chunk line".into()))?
            .split(';')
            .next()
            .unwrap_or("")
            .trim();
        let size = usize::from_str_radix(size_str, 16)
            .map_err(|_| CoreError::Proxy("invalid hex chunk size".into()))?;
        input = &input[line_end + 2..];

        if size == 0 {
            if input.len() > MAX_TRAILER_BYTES {
                return Err(CoreError::Proxy(
                    "chunked trailer block exceeds 8 KiB".into(),
                ));
            }
            break;
        }
        if out.len().saturating_add(size) > MAX_PROXY_BODY_BYTES {
            return Err(CoreError::Proxy("chunked body exceeds 64 MiB".into()));
        }
        if input.len() < size + 2 {
            return Err(CoreError::Proxy("truncated chunk payload".into()));
        }
        out.extend_from_slice(&input[..size]);
        if &input[size..size + 2] != b"\r\n" {
            return Err(CoreError::Proxy("missing CRLF after chunk payload".into()));
        }
        input = &input[size + 2..];
    }
    Ok(out)
}

/// Streaming plain-text secret redactor buffering partial prefix matches across arbitrary chunks.
pub struct PlainStreamRedactor {
    scrubber: Arc<SecretScrubber>,
    pending: Vec<u8>,
}

impl PlainStreamRedactor {
    #[must_use]
    pub fn new(scrubber: Arc<SecretScrubber>) -> Self {
        Self {
            scrubber,
            pending: Vec::new(),
        }
    }

    pub fn push_chunk(&mut self, chunk: &[u8]) -> Vec<u8> {
        self.pending.extend_from_slice(chunk);
        let (scrubbed, _) = self.scrubber.scrub_bytes(&self.pending);
        let hold = self.scrubber.trailing_prefix_len(&scrubbed);
        let emit_len = scrubbed.len().saturating_sub(hold);
        let emit = scrubbed[..emit_len].to_vec();
        self.pending = scrubbed[emit_len..].to_vec();
        emit
    }

    pub fn finish(mut self) -> Vec<u8> {
        let (scrubbed, _) = self.scrubber.scrub_bytes(&self.pending);
        self.pending.clear();
        scrubbed
    }
}

/// Streaming SSE secret redactor (`16 MB` event cap + independent per-choice/per-field tail buffers).
pub struct SseSecretRedactor {
    scrubber: Arc<SecretScrubber>,
    event_buf: Vec<u8>,
    field_redactors: HashMap<(usize, String), PlainStreamRedactor>,
    halted_oversized: bool,
    saw_done: bool,
    saw_finish_reason: bool,
    saw_content_delta: bool,
}

impl SseSecretRedactor {
    #[must_use]
    pub fn new(scrubber: Arc<SecretScrubber>) -> Self {
        Self {
            scrubber,
            event_buf: Vec::new(),
            field_redactors: HashMap::new(),
            halted_oversized: false,
            saw_done: false,
            saw_finish_reason: false,
            saw_content_delta: false,
        }
    }

    #[must_use]
    pub fn saw_done(&self) -> bool {
        self.saw_done
    }

    #[must_use]
    pub fn saw_finish_reason(&self) -> bool {
        self.saw_finish_reason
    }

    #[must_use]
    pub fn saw_content_delta(&self) -> bool {
        self.saw_content_delta
    }

    #[must_use]
    pub fn halted_oversized(&self) -> bool {
        self.halted_oversized
    }

    pub fn push_chunk(&mut self, chunk: &[u8]) -> Vec<u8> {
        if self.halted_oversized {
            return Vec::new();
        }
        if self.event_buf.len().saturating_add(chunk.len()) >= MAX_SSE_EVENT_BYTES {
            self.halted_oversized = true;
            self.event_buf.clear();
            return b"data: {\"error\":{\"message\":\"SSE event exceeded 16 MB cap\"}}\n\ndata: [DONE]\n\n".to_vec();
        }
        self.event_buf.extend_from_slice(chunk);

        let mut out = Vec::new();
        while let Some((delim_pos, delim_len)) = find_sse_event_delimiter(&self.event_buf) {
            let block = self.event_buf[..delim_pos].to_vec();
            self.event_buf.drain(..delim_pos + delim_len);
            if block.len() >= MAX_SSE_EVENT_BYTES {
                self.halted_oversized = true;
                out.extend_from_slice(
                    b"data: {\"error\":{\"message\":\"SSE event exceeded 16 MB cap\"}}\n\ndata: [DONE]\n\n",
                );
                break;
            }
            out.extend_from_slice(&self.process_event_block(&block));
        }
        out
    }

    pub fn finish(mut self) -> Vec<u8> {
        let mut out = Vec::new();
        if !self.halted_oversized && !self.event_buf.is_empty() {
            let tail = std::mem::take(&mut self.event_buf);
            out.extend_from_slice(&self.process_event_block(&tail));
        }
        if !self.field_redactors.is_empty() {
            let flushed = self.flush_all_fields_as_event();
            out.extend_from_slice(&flushed);
        }
        out
    }

    fn process_event_block(&mut self, block: &[u8]) -> Vec<u8> {
        let text = String::from_utf8_lossy(block);
        let mut data_lines = Vec::new();
        let mut non_data_lines = Vec::new();

        for line in text.lines() {
            if let Some(d) = line.strip_prefix("data:") {
                data_lines.push(d.trim_start());
            } else {
                non_data_lines.push(line.to_string());
            }
        }

        if non_data_lines
            .iter()
            .any(|l| l.trim().eq_ignore_ascii_case("event: message_stop"))
        {
            self.saw_done = true;
        }

        if data_lines.is_empty() {
            let (scrubbed, _) = self.scrubber.scrub_str(&text);
            return format!("{scrubbed}\n\n").into_bytes();
        }

        let payload = data_lines.join("\n");
        if payload.trim() == "[DONE]" {
            self.saw_done = true;
            let mut out = self.flush_all_fields_as_event();
            out.extend_from_slice(b"data: [DONE]\n\n");
            return out;
        }

        let Ok(mut val) = serde_json::from_str::<Value>(&payload) else {
            let (scrubbed, _) = self.scrubber.scrub_str(&payload);
            return format!("data: {scrubbed}\n\n").into_bytes();
        };

        let mut finish_choices = Vec::new();
        if let Some(choices) = val.get_mut("choices").and_then(Value::as_array_mut) {
            if !choices.is_empty()
                && choices.iter().all(|c| {
                    c.get("finish_reason")
                        .and_then(Value::as_str)
                        .is_some_and(|r| !r.is_empty())
                })
            {
                self.saw_finish_reason = true;
            }
            for (idx, choice) in choices.iter_mut().enumerate() {
                let has_finish = choice.get("finish_reason").is_some_and(|r| !r.is_null());
                if let Some(delta) = choice.get_mut("delta").and_then(Value::as_object_mut) {
                    if delta
                        .get("content")
                        .and_then(Value::as_str)
                        .is_some_and(|s| !s.is_empty())
                        || delta
                            .get("reasoning_content")
                            .and_then(Value::as_str)
                            .is_some_and(|s| !s.is_empty())
                        || delta
                            .get("reasoning")
                            .and_then(Value::as_str)
                            .is_some_and(|s| !s.is_empty())
                    {
                        self.saw_content_delta = true;
                    }
                    self.redact_delta_object(idx, delta);
                }
                if has_finish {
                    finish_choices.push(idx);
                }
            }
        }

        let mut pre_flush = Vec::new();
        for idx in finish_choices {
            pre_flush.extend_from_slice(&self.flush_choice_fields_as_event(idx));
        }

        let serialized = serde_json::to_string(&val).unwrap_or(payload);
        let (final_scrubbed, _) = self.scrubber.scrub_str(&serialized);
        let mut out = Vec::new();
        out.extend_from_slice(&pre_flush);
        for l in non_data_lines {
            out.extend_from_slice(format!("{l}\n").as_bytes());
        }
        out.extend_from_slice(format!("data: {final_scrubbed}\n\n").as_bytes());
        out
    }

    fn redact_delta_object(
        &mut self,
        choice_idx: usize,
        delta: &mut serde_json::Map<String, Value>,
    ) {
        for field in ["content", "reasoning", "reasoning_content", "refusal"] {
            if let Some(Value::String(s)) = delta.get(field).cloned() {
                let emitted = self.push_field_str(choice_idx, field, &s);
                delta.insert(field.into(), Value::String(emitted));
            }
        }
        if let Some(Value::Array(parts)) = delta.get_mut("content") {
            for (p_idx, part) in parts.iter_mut().enumerate() {
                if let Some(Value::String(s)) = part.get("text").cloned() {
                    let key = format!("content.{p_idx}.text");
                    let emitted = self.push_field_str(choice_idx, &key, &s);
                    if let Some(obj) = part.as_object_mut() {
                        obj.insert("text".into(), Value::String(emitted));
                    }
                }
            }
        }
        if let Some(Value::Array(details)) = delta.get_mut("reasoning_details") {
            for (d_idx, detail) in details.iter_mut().enumerate() {
                if let Some(obj) = detail.as_object_mut() {
                    for sub in ["text", "summary"] {
                        if let Some(Value::String(s)) = obj.get(sub).cloned() {
                            let key = format!("reasoning_details.{d_idx}.{sub}");
                            let emitted = self.push_field_str(choice_idx, &key, &s);
                            obj.insert(sub.into(), Value::String(emitted));
                        }
                    }
                }
            }
        }
        if let Some(Value::Array(calls)) = delta.get_mut("tool_calls") {
            for (c_idx, call) in calls.iter_mut().enumerate() {
                let tc_idx = call
                    .get("index")
                    .and_then(Value::as_u64)
                    .unwrap_or(c_idx as u64);
                if let Some(func) = call.get_mut("function").and_then(Value::as_object_mut) {
                    if let Some(Value::String(s)) = func.get("arguments").cloned() {
                        let key = format!("tool_calls.{tc_idx}.arguments");
                        let emitted = self.push_field_str(choice_idx, &key, &s);
                        func.insert("arguments".into(), Value::String(emitted));
                    }
                }
            }
        }
        if let Some(func) = delta
            .get_mut("function_call")
            .and_then(Value::as_object_mut)
        {
            if let Some(Value::String(s)) = func.get("arguments").cloned() {
                let emitted = self.push_field_str(choice_idx, "function_call.arguments", &s);
                func.insert("arguments".into(), Value::String(emitted));
            }
        }
    }

    fn push_field_str(&mut self, choice_idx: usize, field: &str, text: &str) -> String {
        let redactor = self
            .field_redactors
            .entry((choice_idx, field.to_string()))
            .or_insert_with(|| PlainStreamRedactor::new(self.scrubber.clone()));
        let bytes = redactor.push_chunk(text.as_bytes());
        String::from_utf8_lossy(&bytes).into_owned()
    }

    fn flush_choice_fields_as_event(&mut self, choice_idx: usize) -> Vec<u8> {
        let keys: Vec<(usize, String)> = self
            .field_redactors
            .keys()
            .filter(|(idx, _)| *idx == choice_idx)
            .cloned()
            .collect();
        self.flush_keys(&keys)
    }

    fn flush_all_fields_as_event(&mut self) -> Vec<u8> {
        let keys: Vec<(usize, String)> = self.field_redactors.keys().cloned().collect();
        self.flush_keys(&keys)
    }

    fn flush_keys(&mut self, keys: &[(usize, String)]) -> Vec<u8> {
        let mut out = Vec::new();
        for k in keys {
            if let Some(redactor) = self.field_redactors.remove(k) {
                let tail = redactor.finish();
                if !tail.is_empty() {
                    let s = String::from_utf8_lossy(&tail).into_owned();
                    let event = build_flush_delta_event(k.0, &k.1, s);
                    out.extend_from_slice(format!("data: {event}\n\n").as_bytes());
                }
            }
        }
        out
    }
}

fn build_flush_delta_event(choice_idx: usize, field_key: &str, text: String) -> Value {
    if let Some(rest) = field_key.strip_prefix("tool_calls.") {
        if let Some((idx_str, _)) = rest.split_once('.') {
            if let Ok(tc_idx) = idx_str.parse::<usize>() {
                return serde_json::json!({
                    "choices": [{
                        "index": choice_idx,
                        "delta": {
                            "tool_calls": [{
                                "index": tc_idx,
                                "function": { "arguments": text }
                            }]
                        }
                    }]
                });
            }
        }
    }
    if field_key == "function_call.arguments" {
        return serde_json::json!({
            "choices": [{
                "index": choice_idx,
                "delta": {
                    "function_call": { "arguments": text }
                }
            }]
        });
    }
    if let Some(rest) = field_key.strip_prefix("content.") {
        if let Some((idx_str, _)) = rest.split_once('.') {
            if let Ok(p_idx) = idx_str.parse::<usize>() {
                return serde_json::json!({
                    "choices": [{
                        "index": choice_idx,
                        "delta": {
                            "content": [{ "index": p_idx, "text": text }]
                        }
                    }]
                });
            }
        }
    }
    if let Some(rest) = field_key.strip_prefix("reasoning_details.") {
        if let Some((idx_str, sub)) = rest.split_once('.') {
            if let Ok(d_idx) = idx_str.parse::<usize>() {
                return serde_json::json!({
                    "choices": [{
                        "index": choice_idx,
                        "delta": {
                            "reasoning_details": [{ "index": d_idx, sub: text }]
                        }
                    }]
                });
            }
        }
    }
    serde_json::json!({
        "choices": [{ "index": choice_idx, "delta": { field_key: text } }]
    })
}

fn find_sse_event_delimiter(buf: &[u8]) -> Option<(usize, usize)> {
    for i in 0..buf.len() {
        if buf[i..].starts_with(b"\n\n") {
            return Some((i, 2));
        }
        if buf[i..].starts_with(b"\r\n\r\n") {
            return Some((i, 4));
        }
    }
    None
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct DailyQuotaState {
    pub day: String,
    pub used: u32,
}

/// Daily completion quota tracker (`0` = unlimited, `10..=100_000` / Gregorian calendar day).
pub struct DailyQuotaTracker {
    path: PathBuf,
    persistence: Arc<PersistenceManager>,
    lock: Mutex<()>,
}

impl DailyQuotaTracker {
    #[must_use]
    pub fn new(path: PathBuf, persistence: Arc<PersistenceManager>) -> Self {
        Self {
            path,
            persistence,
            lock: Mutex::new(()),
        }
    }

    pub async fn try_consume_for_day(&self, limit: u32, today: NaiveDate) -> CoreResult<u32> {
        validate_daily_request_limit(limit)?;
        let _guard = self.lock.lock().await;
        let today_str = today.format("%Y-%m-%d").to_string();
        let mut state = self
            .persistence
            .load_json_resilient::<DailyQuotaState>(&self.path, true)
            .await?
            .value;
        if state.day != today_str {
            state.day = today_str;
            state.used = 0;
        }
        if limit > 0 && state.used >= limit {
            return Err(CoreError::QuotaExceeded(format!(
                "daily request limit {limit} reached"
            )));
        }
        state.used = state.used.saturating_add(1);
        self.persistence
            .save_json_atomic(&self.path, &state)
            .await?;
        Ok(state.used)
    }

    pub async fn try_consume(&self, limit: u32) -> CoreResult<u32> {
        let today = Utc::now().date_naive();
        self.try_consume_for_day(limit, today).await
    }
}

/// 240 requests/hour sliding-window budget for background memory fast-lane completions (no tools).
pub struct BackgroundMemoryBudget {
    timestamps: Mutex<VecDeque<Instant>>,
    hourly_limit: usize,
}

impl Default for BackgroundMemoryBudget {
    fn default() -> Self {
        Self::new(BACKGROUND_MEMORY_HOURLY_BUDGET)
    }
}

impl BackgroundMemoryBudget {
    #[must_use]
    pub fn new(hourly_limit: usize) -> Self {
        Self {
            timestamps: Mutex::new(VecDeque::new()),
            hourly_limit,
        }
    }

    pub async fn try_acquire(&self) -> CoreResult<()> {
        let now = Instant::now();
        let mut guard = self.timestamps.lock().await;
        while guard
            .front()
            .is_some_and(|t| now.duration_since(*t) >= Duration::from_secs(3600))
        {
            guard.pop_front();
        }
        if guard.len() >= self.hourly_limit {
            return Err(CoreError::QuotaExceeded(format!(
                "background memory budget ({}/hr) exhausted",
                self.hourly_limit
            )));
        }
        guard.push_back(now);
        Ok(())
    }
}

const MAX_UPLOAD_CHUNK_BYTES: usize = 16 * 1024 * 1024; // 16 MiB
const MAX_UPLOAD_TOTAL_BYTES: usize = 200 * 1024 * 1024; // 200 MiB
const MAX_MEDIA_STORE_TOTAL_BYTES: usize = 256 * 1024 * 1024; // 256 MiB
const MAX_ACTIVE_MEDIA_UPLOADS: usize = 64;
const MAX_COMPLETED_MEDIA_UPLOADS: usize = 8;
const COMPLETED_MEDIA_TTL_SECS: u64 = 300;

#[derive(Debug, Clone)]
struct MediaUploadProgress {
    total_chunks: u64,
    chunks: BTreeMap<u64, Vec<u8>>,
    total_bytes: usize,
    updated_at: Instant,
}

#[derive(Debug, Default)]
struct MediaUploadState {
    in_progress: HashMap<String, MediaUploadProgress>,
    completed: HashMap<String, (Vec<u8>, Instant)>,
}

/// Shared bounded in-memory staging store for chunked guest media uploads
/// (`/harness/media/upload-chunk` -> `telegram_send_file`).
#[derive(Debug, Default)]
pub struct MediaUploadStore {
    inner: Mutex<MediaUploadState>,
}

impl MediaUploadStore {
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    pub async fn store_chunk(
        &self,
        upload_id: &str,
        chunk_index: u64,
        total_chunks: u64,
        chunk_bytes: Vec<u8>,
    ) -> Result<(usize, bool), (u16, &'static str)> {
        let mut state = self.inner.lock().await;
        let now = Instant::now();
        state
            .completed
            .retain(|_, (_, ts)| now.duration_since(*ts).as_secs() < COMPLETED_MEDIA_TTL_SECS);
        state
            .in_progress
            .retain(|_, p| now.duration_since(p.updated_at).as_secs() < COMPLETED_MEDIA_TTL_SECS);

        if !state.in_progress.contains_key(upload_id)
            && state.in_progress.len() >= MAX_ACTIVE_MEDIA_UPLOADS
        {
            if let Some(evict_key) = state
                .in_progress
                .iter()
                .min_by_key(|(_, p)| p.updated_at)
                .map(|(k, _)| k.clone())
            {
                state.in_progress.remove(&evict_key);
            }
        }
        let prev_len = state
            .in_progress
            .get(upload_id)
            .and_then(|p| p.chunks.get(&chunk_index))
            .map_or(0, Vec::len);
        let projected_entry_total = state
            .in_progress
            .get(upload_id)
            .map_or(0, |p| p.total_bytes)
            .saturating_sub(prev_len)
            .saturating_add(chunk_bytes.len());
        if projected_entry_total > MAX_UPLOAD_TOTAL_BYTES {
            return Err((400, "upload exceeds 200 MiB cap"));
        }
        if let Some(existing) = state.in_progress.get(upload_id) {
            if existing.total_chunks != total_chunks {
                return Err((409, "total_chunks mismatch for upload_id"));
            }
        }
        let additional_bytes = chunk_bytes.len().saturating_sub(prev_len);
        let mut current_total_bytes: usize = state
            .in_progress
            .values()
            .map(|p| p.total_bytes)
            .sum::<usize>()
            .saturating_add(state.completed.values().map(|(b, _)| b.len()).sum::<usize>());
        while current_total_bytes.saturating_add(additional_bytes) > MAX_MEDIA_STORE_TOTAL_BYTES {
            if let Some(oldest_key) = state
                .completed
                .iter()
                .min_by_key(|(_, (_, ts))| *ts)
                .map(|(k, _)| k.clone())
            {
                if let Some((removed, _)) = state.completed.remove(&oldest_key) {
                    current_total_bytes = current_total_bytes.saturating_sub(removed.len());
                }
            } else {
                break;
            }
        }
        if current_total_bytes.saturating_add(additional_bytes) > MAX_MEDIA_STORE_TOTAL_BYTES {
            return Err((507, "media staging store exceeds 256 MiB aggregate cap"));
        }

        let entry = state
            .in_progress
            .entry(upload_id.to_string())
            .or_insert_with(|| MediaUploadProgress {
                total_chunks,
                chunks: BTreeMap::new(),
                total_bytes: 0,
                updated_at: now,
            });
        entry.chunks.insert(chunk_index, chunk_bytes);
        entry.total_bytes = projected_entry_total;
        entry.updated_at = now;
        let complete = entry.chunks.len() as u64 == total_chunks;
        let total_bytes = entry.total_bytes;
        if complete {
            if let Some(done) = state.in_progress.remove(upload_id) {
                let mut assembled = Vec::with_capacity(done.total_bytes);
                for idx in 0..done.total_chunks {
                    if let Some(part) = done.chunks.get(&idx) {
                        assembled.extend_from_slice(part);
                    }
                }
                while state.completed.len() >= MAX_COMPLETED_MEDIA_UPLOADS {
                    if let Some(oldest_key) = state
                        .completed
                        .iter()
                        .min_by_key(|(_, (_, ts))| *ts)
                        .map(|(k, _)| k.clone())
                    {
                        state.completed.remove(&oldest_key);
                    } else {
                        break;
                    }
                }
                state
                    .completed
                    .insert(upload_id.to_string(), (assembled, now));
            }
        }
        Ok((total_bytes, complete))
    }

    pub async fn take_completed(&self, upload_id: &str) -> Option<Vec<u8>> {
        let mut state = self.inner.lock().await;
        let now = Instant::now();
        state
            .completed
            .retain(|_, (_, ts)| now.duration_since(*ts).as_secs() < COMPLETED_MEDIA_TTL_SECS);
        state.completed.remove(upload_id).map(|(bytes, _)| bytes)
    }

    #[must_use]
    pub fn encode_base64(bytes: &[u8]) -> String {
        use base64::Engine as _;
        base64::engine::general_purpose::STANDARD.encode(bytes)
    }

    pub fn decode_base64(input: &str) -> CoreResult<Vec<u8>> {
        use base64::Engine as _;
        base64::engine::general_purpose::STANDARD
            .decode(input.trim())
            .map_err(|e| CoreError::InvalidInput(format!("invalid base64 content: {e}")))
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HermesBootSyncPayload {
    pub bearer_token: String,
    pub provider: String,
    pub fast_route: String,
    pub deep_route: String,
    pub manual_approval: bool,
    #[serde(default)]
    pub auto_compact_tokens: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub context_length: Option<u32>,
}

/// Per-conversation / per-turn model & provider override applied by `HostHttpProxy`
/// so cross-provider chats are never rewritten back to global `primary_model`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TurnModelOverride {
    pub provider_id: String,
    pub base_url: String,
    pub model: String,
}

#[async_trait::async_trait]
pub trait HostMcpToolDispatcher: Send + Sync {
    async fn call_tool(&self, name: &str, arguments: Value, parallel: bool) -> CoreResult<Value>;
}

pub trait HostBuiltinPrecheckHook: Send + Sync {
    fn precheck<'a>(
        &'a self,
        tool: &'a str,
        arguments: &'a Value,
        config: &'a HarnessConfig,
    ) -> Pin<Box<dyn Future<Output = Result<Value, String>> + Send + 'a>>;

    fn check_web_access<'a>(
        &'a self,
    ) -> Pin<Box<dyn Future<Output = Result<(), String>> + Send + 'a>> {
        Box::pin(async { Ok(()) })
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ObservedProxyToolCall {
    pub id: String,
    pub name: String,
    pub arguments_json: String,
}

pub trait HostProxyToolObserver: Send + Sync {
    fn on_tool_call_started(&self, call: ObservedProxyToolCall);
    fn on_tool_call_finished(&self, tool_call_id: &str, is_error: bool);
}

/// Built-in MCP tool catalog descriptors (`name`, `description`, `inputSchema`) for
/// Telegram userbot/bot operations and host local memory.
#[must_use]
pub fn builtin_telegram_mcp_tools() -> Vec<Value> {
    vec![
        serde_json::json!({
            "name": "telegram_search_chats",
            "description": "Search Telegram chats, contacts, groups, and channels by name, @username, or numeric chat ID. When asked to message a specific person by name, ALWAYS call telegram_list_contacts FIRST; use telegram_search_chats if the person is not found in contacts or when looking for a group or channel (prefer this over telegram_list_dialogs to save context tokens). Each returned chat includes chat_type ('contact' | 'user' | 'bot' | 'group' | 'channel' | 'saved_messages'), is_contact, is_bot, is_user, is_group, and is_channel (excluding blocked chats and 777000).",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "query": {
                        "type": "string",
                        "description": "Name, @username, or numeric chat ID to search for."
                    },
                    "limit": {
                        "type": "integer",
                        "minimum": 1,
                        "maximum": 25,
                        "description": "Maximum number of matching chats to return (default 10, max 25)."
                    },
                    "force_refresh": {
                        "type": "boolean",
                        "description": "Bypass the short-lived dialog cache and query Telegram directly."
                    }
                },
                "required": ["query"],
                "additionalProperties": false
            }
        }),
        serde_json::json!({
            "name": "telegram_list_dialogs",
            "description": "List the most recent Telegram dialogs/chats (default 20, max 100). Each returned chat clearly indicates chat_type ('contact' | 'user' | 'bot' | 'group' | 'channel' | 'saved_messages'), is_contact (whether the person is in the owner's Telegram contacts), is_bot, is_user, is_group, and is_channel. If you are looking for a specific person, group, or channel, ALWAYS use telegram_search_chats instead to avoid wasting context tokens.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "limit": {
                        "type": "integer",
                        "minimum": 1,
                        "maximum": 100,
                        "description": "Maximum number of recent dialogs to return (default 20, max 100)."
                    },
                    "force_refresh": {
                        "type": "boolean",
                        "description": "Bypass the short-lived anti-spam dialog cache and fetch fresh dialogs."
                    }
                },
                "additionalProperties": false
            }
        }),
        serde_json::json!({
            "name": "telegram_list_contacts",
            "description": "List contacts from the connected Telegram account (excluding blocked contacts). When asked to message a specific person by name, ALWAYS call telegram_list_contacts FIRST before searching all chats/dialogs.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "force_refresh": {
                        "type": "boolean",
                        "description": "Bypass the short-lived contact cache and fetch fresh contacts."
                    }
                },
                "additionalProperties": false
            }
        }),
        serde_json::json!({
            "name": "telegram_list_group_members",
            "description": "List or search participants in a Telegram group or supergroup to find their user_id, display_name, and @username so you can mention/tag them in a message.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "chat_id": {
                        "type": "integer",
                        "description": "Numeric Telegram group/supergroup chat ID."
                    },
                    "query": {
                        "type": "string",
                        "description": "Optional name or username substring filter (case-insensitive)."
                    },
                    "limit": {
                        "type": "integer",
                        "minimum": 1,
                        "maximum": 200,
                        "description": "Maximum number of group members to return (default 50)."
                    }
                },
                "required": ["chat_id"],
                "additionalProperties": false
            }
        }),
        serde_json::json!({
            "name": "telegram_get_saved_messages",
            "description": "Read recent messages from the user's Telegram Saved Messages.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "limit": {
                        "type": "integer",
                        "minimum": 1,
                        "maximum": 50,
                        "description": "Maximum number of saved messages to return (clamped by policy)."
                    }
                },
                "additionalProperties": false
            }
        }),
        serde_json::json!({
            "name": "telegram_read_messages",
            "description": "Read or search recent messages in a specific Telegram chat, fenced as untrusted data (default 15 messages, clamped by policy). Prefer small limits (10-15) to save context tokens.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "chat_id": {
                        "type": "integer",
                        "description": "Numeric Telegram chat ID."
                    },
                    "limit": {
                        "type": "integer",
                        "minimum": 1,
                        "maximum": 50,
                        "description": "Maximum number of messages to read (default 15, max 50, clamped by policy)."
                    },
                    "query": {
                        "type": "string",
                        "description": "Optional search query string to filter messages within the chat."
                    }
                },
                "required": ["chat_id"],
                "additionalProperties": false
            }
        }),
        serde_json::json!({
            "name": "telegram_send_message",
            "description": "Send a text message to a Telegram DM, group, or channel. Provide either numeric 'chat_id' OR '@username' (resolved automatically even if the user is not in contacts). To tag/mention a member in a group, include @username or [Display Name](tg://user?id=USER_ID).",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "chat_id": {
                        "type": "integer",
                        "description": "Target Telegram DM, group, or channel chat ID (optional if 'username' is provided)."
                    },
                    "username": {
                        "type": "string",
                        "description": "Optional Telegram @username (e.g. '@alice' or 'alice') if chat_id is unknown; resolved automatically."
                    },
                    "text": {
                        "type": "string",
                        "description": "Message text to send. Supports @username and [Display Name](tg://user?id=USER_ID) clickable mentions."
                    },
                    "reply_to_message_id": {
                        "type": "integer",
                        "description": "Optional message ID to reply to."
                    }
                },
                "required": ["text"],
                "additionalProperties": false
            }
        }),
        serde_json::json!({
            "name": "telegram_send_file",
            "description": "Send a file (document, image, archive, report, code, etc., up to 40 MiB) to a Telegram DM, group, or channel. Provide either numeric 'chat_id' OR '@username', plus either a VM 'file_path' (including shared folders under /home/dictator-liberated/shared/...), 'content_base64', or 'text_content'.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "chat_id": {
                        "type": "integer",
                        "description": "Target Telegram DM, group, or channel chat ID (optional if 'username' is provided)."
                    },
                    "username": {
                        "type": "string",
                        "description": "Optional Telegram @username (e.g. '@alice' or 'alice') if chat_id is unknown; resolved automatically."
                    },
                    "file_path": {
                        "type": "string",
                        "description": "Absolute path to a file inside the Linux VM (including shared folders under /home/dictator-liberated/shared/...). Automatically uploaded to the host."
                    },
                    "upload_id": {
                        "type": "string",
                        "description": "Internal staged upload ID populated automatically by the guest MCP bridge when sending a VM file_path."
                    },
                    "content_base64": {
                        "type": "string",
                        "description": "Optional base64-encoded file bytes if sending generated binary content without a file_path."
                    },
                    "text_content": {
                        "type": "string",
                        "description": "Optional UTF-8 text content if sending a generated text/markdown/code file without a file_path."
                    },
                    "filename": {
                        "type": "string",
                        "description": "Filename to display in Telegram (defaults to the basename of file_path if file_path is provided)."
                    },
                    "caption": {
                        "type": "string",
                        "description": "Optional caption text (up to 1024 UTF-16 units). Supports @username and [Display Name](tg://user?id=USER_ID) clickable mentions."
                    },
                    "reply_to_message_id": {
                        "type": "integer",
                        "description": "Optional message ID to reply to."
                    }
                },
                "additionalProperties": false
            }
        }),
        serde_json::json!({
            "name": "telegram_edit_message",
            "description": "Edit an existing outgoing message in a Telegram chat.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "chat_id": {
                        "type": "integer",
                        "description": "Target Telegram chat ID."
                    },
                    "message_id": {
                        "type": "integer",
                        "description": "ID of the message to edit."
                    },
                    "text": {
                        "type": "string",
                        "description": "Replacement message text."
                    }
                },
                "required": ["chat_id", "message_id", "text"],
                "additionalProperties": false
            }
        }),
        serde_json::json!({
            "name": "telegram_send_reaction",
            "description": "React to a message in a Telegram chat with an emoji.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "chat_id": {
                        "type": "integer",
                        "description": "Target Telegram chat ID."
                    },
                    "message_id": {
                        "type": "integer",
                        "description": "Target message ID."
                    },
                    "emoticon": {
                        "type": "string",
                        "description": "Emoji reaction string (defaults to 👍)."
                    }
                },
                "required": ["chat_id", "message_id"],
                "additionalProperties": false
            }
        }),
        serde_json::json!({
            "name": "telegram_delete_messages",
            "description": "Delete one or more messages in a Telegram chat.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "chat_id": {
                        "type": "integer",
                        "description": "Target Telegram chat ID."
                    },
                    "message_ids": {
                        "type": "array",
                        "items": { "type": "integer" },
                        "minItems": 1,
                        "description": "List of message IDs to delete."
                    }
                },
                "required": ["chat_id", "message_ids"],
                "additionalProperties": false
            }
        }),
        serde_json::json!({
            "name": "telegram_leave_chat",
            "description": "Leave a Telegram group or channel.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "chat_id": {
                        "type": "integer",
                        "description": "Telegram group or channel chat ID to leave."
                    }
                },
                "required": ["chat_id"],
                "additionalProperties": false
            }
        }),
        serde_json::json!({
            "name": "telegram_block_user",
            "description": "Block a Telegram user.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "user_id": {
                        "type": "integer",
                        "description": "Numeric Telegram user ID to block."
                    }
                },
                "required": ["user_id"],
                "additionalProperties": false
            }
        }),
        serde_json::json!({
            "name": "memory_save",
            "description": "Save a concise durable memory fact on the host.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "kind": {
                        "type": "string",
                        "enum": ["profile", "preference", "person", "project", "routine", "fact"],
                        "description": "Category of the memory item."
                    },
                    "text": {
                        "type": "string",
                        "description": "Memory text (1..=500 chars; secrets and >=12-digit numbers are rejected)."
                    },
                    "source": {
                        "type": "string",
                        "description": "Optional provenance label for the memory item."
                    }
                },
                "required": ["kind", "text"],
                "additionalProperties": false
            }
        }),
        serde_json::json!({
            "name": "memory_search",
            "description": "Search durable host memories by keyword and semantic similarity.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "query": {
                        "type": "string",
                        "description": "Search query text."
                    },
                    "limit": {
                        "type": "integer",
                        "minimum": 1,
                        "maximum": 20,
                        "description": "Maximum number of matching memories to return."
                    }
                },
                "required": ["query"],
                "additionalProperties": false
            }
        }),
    ]
}

/// Built-in host-proxied web search and web fetch MCP tool descriptors (`web_search`, `web_fetch`).
#[must_use]
pub fn builtin_web_mcp_tools() -> Vec<Value> {
    vec![
        serde_json::json!({
            "name": "web_search",
            "description": "Search the public web via the host proxy with SSRF protection (requires VM internet enabled).",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "query": {
                        "type": "string",
                        "description": "Search query text."
                    },
                    "max_results": {
                        "type": "integer",
                        "minimum": 1,
                        "maximum": 20,
                        "description": "Maximum number of search results to return (default 5)."
                    }
                },
                "required": ["query"],
                "additionalProperties": false
            }
        }),
        serde_json::json!({
            "name": "web_fetch",
            "description": "Fetch and read a public HTTP/HTTPS web page via the host proxy with SSRF protection and prompt-injection fencing.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "url": {
                        "type": "string",
                        "description": "Public URL to fetch."
                    }
                },
                "required": ["url"],
                "additionalProperties": false
            }
        }),
    ]
}

/// Full Dictator built-in MCP tool catalog (Telegram + Memory + Web Search/Fetch).
#[must_use]
pub fn builtin_dictator_liberated_mcp_tools() -> Vec<Value> {
    let mut tools = builtin_telegram_mcp_tools();
    tools.extend(builtin_web_mcp_tools());
    tools
}

/// Computes the dynamically active Dictator MCP tool catalog for `/harness/mcp/tools/list`,
/// omitting `telegram_*` tools whenever `cfg.mtproto_ai_tools_enabled` is `false` or neither
/// personal Telegram (MTProto) nor BotFather is active.
#[must_use]
pub fn active_dictator_liberated_mcp_tools(cfg: &HarnessConfig, mtproto_connected: bool) -> Vec<Value> {
    let mut tools = Vec::new();
    for tool in builtin_telegram_mcp_tools() {
        let name = tool.get("name").and_then(Value::as_str).unwrap_or("");
        if name.starts_with("telegram_") {
            if !cfg.mtproto_ai_tools_enabled {
                continue;
            }
            if mtproto_connected || (cfg.paired && name == "telegram_send_message") {
                tools.push(tool);
            }
        } else {
            tools.push(tool);
        }
    }
    tools.extend(builtin_web_mcp_tools());
    tools
}

struct PreparedLlmUpstream {
    request: EphemeralHttpRequest,
    anthropic_bridge_model: Option<String>,
}

/// Host HTTP/1.1 & vsock proxy server handler.
pub struct HostHttpProxy {
    http_client: Arc<dyn EphemeralHttpClient>,
    scrubber: Arc<SecretScrubber>,
    quota_tracker: Arc<DailyQuotaTracker>,
    memory_budget: Arc<BackgroundMemoryBudget>,
    heavy_semaphore: Arc<Semaphore>,
    host_interface_ips: Vec<IpAddr>,
    guest_secrets_env: Mutex<String>,
    retired_tools: BTreeSet<String>,
    guardian_claims: Mutex<BoundedGuardianMap>,
    guardian_results: Mutex<BoundedGuardianMap>,
    guardian_jobs: Mutex<VecDeque<Value>>,
    widget_queue: Mutex<VecDeque<Value>>,
    captured_logs: Mutex<VecDeque<String>>,
    mcp_tools: Mutex<Vec<Value>>,
    mcp_dispatcher: Option<Arc<dyn HostMcpToolDispatcher>>,
    builtin_precheck_hook: Option<Arc<dyn HostBuiltinPrecheckHook>>,
    tool_observer: Option<Arc<dyn HostProxyToolObserver>>,
    media_uploads: Arc<MediaUploadStore>,
    vault: Option<Arc<dyn SecretVault>>,
    vault_service: Option<String>,
    config: Arc<RwLock<HarnessConfig>>,
    agent_profile_dir: Option<PathBuf>,
    hermes_boot_config: Mutex<Option<HermesBootSyncPayload>>,
    recent_llm_usages: Arc<std::sync::Mutex<VecDeque<(std::time::Instant, crate::agent_link::SseUsageStats)>>>,
    turn_cancel_tx: watch::Sender<u64>,
    turn_cancelled_until: std::sync::Mutex<Option<Instant>>,
    active_turn_model_override: Arc<RwLock<Option<TurnModelOverride>>>,
}

fn extract_usage_from_json_value(val: &Value) -> Option<crate::agent_link::SseUsageStats> {
    let usage = val
        .get("usage")
        .or_else(|| val.pointer("/response/usage"))
        .or_else(|| val.pointer("/message/usage"))
        .and_then(Value::as_object)?;
    let prompt_tokens = usage
        .get("prompt_tokens")
        .or_else(|| usage.get("input_tokens"))
        .and_then(Value::as_u64)
        .unwrap_or(0) as u32;
    let completion_tokens = usage
        .get("completion_tokens")
        .or_else(|| usage.get("output_tokens"))
        .and_then(Value::as_u64)
        .unwrap_or(0) as u32;
    let total_tokens = usage
        .get("total_tokens")
        .and_then(Value::as_u64)
        .map(|v| v as u32)
        .unwrap_or_else(|| prompt_tokens.saturating_add(completion_tokens));
    if total_tokens == 0 && prompt_tokens == 0 && completion_tokens == 0 {
        return None;
    }
    Some(crate::agent_link::SseUsageStats {
        prompt_tokens,
        completion_tokens,
        total_tokens,
        estimated: false,
    })
}

fn scan_sse_bytes_for_usage(
    buf: &mut Vec<u8>,
    chunk: &[u8],
) -> Option<crate::agent_link::SseUsageStats> {
    buf.extend_from_slice(chunk);
    if buf.len() > 64 * 1024 {
        let drain_len = buf.len() - 64 * 1024;
        buf.drain(..drain_len);
    }
    let mut found = None;
    while let Some(pos) = buf.iter().position(|&b| b == b'\n') {
        let line_bytes: Vec<u8> = buf.drain(..=pos).collect();
        let line = String::from_utf8_lossy(&line_bytes);
        let trimmed = line.trim();
        let Some(data) = trimmed.strip_prefix("data:") else {
            continue;
        };
        let payload = data.trim();
        if payload.is_empty() || payload == "[DONE]" {
            continue;
        }
        if !payload.contains("\"usage\"") {
            continue;
        }
        if let Ok(val) = serde_json::from_str::<Value>(payload) {
            if let Some(u) = extract_usage_from_json_value(&val) {
                found = Some(u);
            }
        }
    }
    found
}

const MAX_OBSERVED_TOOL_ARGS_BYTES: usize = 24 * 1024;

#[derive(Debug, Default)]
struct SseToolCallEntry {
    id: String,
    name: String,
    arguments: String,
}

struct SseToolCallScanner {
    line_buf: Vec<u8>,
    calls: BTreeMap<usize, SseToolCallEntry>,
}

impl SseToolCallScanner {
    fn new() -> Self {
        Self {
            line_buf: Vec::new(),
            calls: BTreeMap::new(),
        }
    }

    fn push_chunk(&mut self, chunk: &[u8]) {
        self.line_buf.extend_from_slice(chunk);
        if self.line_buf.len() > 256 * 1024 && !self.line_buf.contains(&b'\n') {
            self.line_buf.clear();
            return;
        }
        while let Some(pos) = self.line_buf.iter().position(|&b| b == b'\n') {
            let line_bytes: Vec<u8> = self.line_buf.drain(..=pos).collect();
            self.process_line(&line_bytes);
        }
    }

    fn process_line(&mut self, line_bytes: &[u8]) {
        let line = String::from_utf8_lossy(line_bytes);
        let trimmed = line.trim();
        let Some(data) = trimmed.strip_prefix("data:") else {
            return;
        };
        let payload = data.trim();
        if payload.is_empty() || payload == "[DONE]" || !payload.contains("tool_calls") {
            return;
        }
        let Ok(val) = serde_json::from_str::<Value>(payload) else {
            return;
        };
        let Some(tool_calls) = val
            .pointer("/choices/0/delta/tool_calls")
            .and_then(Value::as_array)
        else {
            return;
        };
        for (fallback_idx, tc) in tool_calls.iter().enumerate() {
            let idx = tc
                .get("index")
                .and_then(Value::as_u64)
                .map(|v| v as usize)
                .unwrap_or(fallback_idx);
            let entry = self.calls.entry(idx).or_default();
            if let Some(id) = tc
                .get("id")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
            {
                entry.id = id.to_string();
            }
            if let Some(func) = tc.get("function").and_then(Value::as_object) {
                if let Some(name) = func
                    .get("name")
                    .and_then(Value::as_str)
                    .filter(|s| !s.is_empty())
                {
                    if entry.name.is_empty() {
                        entry.name = name.to_string();
                    } else if entry.name != name {
                        entry.name.push_str(name);
                    }
                }
                if let Some(arg_chunk) = func
                    .get("arguments")
                    .and_then(Value::as_str)
                    .filter(|s| !s.is_empty())
                {
                    append_capped_utf8(
                        &mut entry.arguments,
                        arg_chunk,
                        MAX_OBSERVED_TOOL_ARGS_BYTES,
                    );
                }
            }
        }
    }

    fn finish(&mut self) -> Vec<ObservedProxyToolCall> {
        if !self.line_buf.is_empty() {
            let rem = std::mem::take(&mut self.line_buf);
            self.process_line(&rem);
        }
        std::mem::take(&mut self.calls)
            .into_iter()
            .filter_map(|(idx, entry)| {
                let name = entry.name.trim().to_string();
                if name.is_empty() {
                    return None;
                }
                let id = if entry.id.trim().is_empty() {
                    format!("proxy-tc-{idx}")
                } else {
                    entry.id
                };
                Some(ObservedProxyToolCall {
                    id,
                    name,
                    arguments_json: entry.arguments,
                })
            })
            .collect()
    }
}

fn append_capped_utf8(dst: &mut String, chunk: &str, max_bytes: usize) {
    if dst.len() >= max_bytes {
        return;
    }
    let remaining = max_bytes - dst.len();
    if chunk.len() <= remaining {
        dst.push_str(chunk);
    } else {
        let mut end = remaining;
        while end > 0 && !chunk.is_char_boundary(end) {
            end -= 1;
        }
        dst.push_str(&chunk[..end]);
    }
}

fn extract_tool_calls_from_json_value(val: &Value) -> Vec<ObservedProxyToolCall> {
    let Some(tool_calls) = val
        .pointer("/choices/0/message/tool_calls")
        .and_then(Value::as_array)
    else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for (idx, tc) in tool_calls.iter().enumerate() {
        let Some(name) = tc
            .pointer("/function/name")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
        else {
            continue;
        };
        let id = tc
            .get("id")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string)
            .unwrap_or_else(|| format!("proxy-tc-{idx}"));
        let raw_args = match tc.pointer("/function/arguments") {
            Some(Value::String(s)) => s.clone(),
            Some(other) if !other.is_null() => other.to_string(),
            _ => String::new(),
        };
        let mut arguments_json = String::new();
        append_capped_utf8(&mut arguments_json, &raw_args, MAX_OBSERVED_TOOL_ARGS_BYTES);
        out.push(ObservedProxyToolCall {
            id,
            name: name.to_string(),
            arguments_json,
        });
    }
    out
}

impl HostHttpProxy {
    #[must_use]
    pub fn new(
        http_client: Arc<dyn EphemeralHttpClient>,
        scrubber: Arc<SecretScrubber>,
        quota_tracker: Arc<DailyQuotaTracker>,
        host_interface_ips: Vec<IpAddr>,
    ) -> Self {
        let (turn_cancel_tx, _) = watch::channel(0_u64);
        Self {
            http_client,
            scrubber,
            quota_tracker,
            memory_budget: Arc::new(BackgroundMemoryBudget::default()),
            heavy_semaphore: Arc::new(Semaphore::new(MAX_CONCURRENT_HEAVY_CALLS)),
            host_interface_ips,
            guest_secrets_env: Mutex::new(String::new()),
            retired_tools: BTreeSet::new(),
            guardian_claims: Mutex::new(BoundedGuardianMap::new(
                MAX_GUARDIAN_CLAIMS,
                Duration::from_secs(GUARDIAN_ENTRY_TTL_SECS),
            )),
            guardian_results: Mutex::new(BoundedGuardianMap::new(
                MAX_GUARDIAN_RESULTS,
                Duration::from_secs(GUARDIAN_ENTRY_TTL_SECS),
            )),
            guardian_jobs: Mutex::new(VecDeque::with_capacity(MAX_GUARDIAN_JOBS)),
            widget_queue: Mutex::new(VecDeque::with_capacity(MAX_WIDGET_QUEUE)),
            captured_logs: Mutex::new(VecDeque::with_capacity(1024)),
            mcp_tools: Mutex::new(Vec::new()),
            mcp_dispatcher: None,
            builtin_precheck_hook: None,
            tool_observer: None,
            media_uploads: Arc::new(MediaUploadStore::new()),
            vault: None,
            vault_service: None,
            config: Arc::new(RwLock::new(HarnessConfig::default())),
            agent_profile_dir: None,
            hermes_boot_config: Mutex::new(None),
            recent_llm_usages: Arc::new(std::sync::Mutex::new(VecDeque::with_capacity(64))),
            turn_cancel_tx,
            turn_cancelled_until: std::sync::Mutex::new(None),
            active_turn_model_override: Arc::new(RwLock::new(None)),
        }
    }

    pub async fn set_active_turn_model_override(&self, ovr: Option<TurnModelOverride>) {
        *self.active_turn_model_override.write().await = ovr;
    }

    const CANCELLED_SSE_FRAME: &'static [u8] = b"data: {\"error\":{\"message\":\"Cancelled by user\",\"type\":\"invalid_request_error\",\"code\":\"user_cancelled\",\"status_code\":400}}\n\ndata: [DONE]\n\n";

    /// Abort any in-flight LLM/tool proxy calls and reject follow-up calls for `hold` duration
    /// (until cleared by the next turn start).
    pub fn cancel_active_turn(&self, hold: Duration) {
        let mut guard = self
            .turn_cancelled_until
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        *guard = (!hold.is_zero()).then(|| Instant::now() + hold);
        drop(guard);
        let next = self.turn_cancel_tx.borrow().wrapping_add(1);
        let _ = self.turn_cancel_tx.send(next);
    }

    /// Clear any active turn-cancellation hold before dispatching a new turn.
    pub fn clear_turn_cancellation(&self) {
        let mut guard = self
            .turn_cancelled_until
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        *guard = None;
    }

    #[must_use]
    pub fn is_turn_cancelled(&self) -> bool {
        let mut guard = self
            .turn_cancelled_until
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        if let Some(until) = *guard {
            if Instant::now() < until {
                return true;
            }
            *guard = None;
        }
        false
    }

    fn subscribe_turn_cancel(&self) -> watch::Receiver<u64> {
        self.turn_cancel_tx.subscribe()
    }

    fn cancelled_llm_http_response() -> ProxyHttpResponse {
        ProxyHttpResponse::json(
            400,
            &serde_json::json!({
                "error": {
                    "message": "Cancelled by user",
                    "type": "invalid_request_error",
                    "code": "user_cancelled",
                    "status_code": 400
                }
            }),
        )
    }

    fn cancelled_precheck_response() -> ProxyHttpResponse {
        ProxyHttpResponse::json(
            200,
            &serde_json::json!({
                "allow": false,
                "allowed": false,
                "declined_by_user": true,
                "retry_allowed": false,
                "reason": "Cancelled by user"
            }),
        )
    }

    fn cancelled_mcp_response() -> ProxyHttpResponse {
        ProxyHttpResponse::json(
            403,
            &serde_json::json!({
                "isError": true,
                "error": "Cancelled by user",
                "content": [{"type": "text", "text": "Cancelled by user"}]
            }),
        )
    }

    fn record_llm_usage(&self, usage: crate::agent_link::SseUsageStats) {
        if let Ok(mut guard) = self.recent_llm_usages.lock() {
            while guard.len() >= 64 {
                guard.pop_front();
            }
            guard.push_back((std::time::Instant::now(), usage));
        }
    }

    #[must_use]
    pub fn latest_llm_usage_since(
        &self,
        since: std::time::Instant,
    ) -> Option<crate::agent_link::SseUsageStats> {
        let guard = self.recent_llm_usages.lock().ok()?;
        guard
            .iter()
            .filter(|(ts, _)| *ts >= since)
            .map(|(_, u)| *u)
            .max_by_key(|u| {
                u.total_tokens
                    .max(u.prompt_tokens.saturating_add(u.completion_tokens))
            })
    }

    pub async fn set_mcp_tools(&self, tools: Vec<Value>) {
        *self.mcp_tools.lock().await = tools;
    }

    pub async fn mcp_tools(&self) -> Vec<Value> {
        self.mcp_tools.lock().await.clone()
    }

    #[must_use]
    pub fn with_retired_tools(mut self, tools: BTreeSet<String>) -> Self {
        self.retired_tools.extend(tools);
        self
    }

    #[must_use]
    pub fn retire_tool(mut self, tool: impl Into<String>) -> Self {
        self.retired_tools.insert(tool.into());
        self
    }

    pub async fn set_hermes_boot_config(&self, cfg: HermesBootSyncPayload) {
        *self.hermes_boot_config.lock().await = Some(cfg);
    }

    #[must_use]
    pub fn with_mcp_dispatcher(mut self, dispatcher: Arc<dyn HostMcpToolDispatcher>) -> Self {
        self.mcp_dispatcher = Some(dispatcher);
        self
    }

    #[must_use]
    pub fn with_builtin_precheck_hook(mut self, hook: Arc<dyn HostBuiltinPrecheckHook>) -> Self {
        self.builtin_precheck_hook = Some(hook);
        self
    }

    #[must_use]
    pub fn with_tool_observer(mut self, observer: Arc<dyn HostProxyToolObserver>) -> Self {
        self.tool_observer = Some(observer);
        self
    }

    fn notify_observed_tool_calls(&self, calls: Vec<ObservedProxyToolCall>) {
        if let Some(observer) = &self.tool_observer {
            for call in calls {
                observer.on_tool_call_started(call);
            }
        }
    }

    fn observe_completed_tool_results(&self, req_json: &Value) {
        let Some(observer) = &self.tool_observer else {
            return;
        };
        let Some(messages) = req_json.get("messages").and_then(Value::as_array) else {
            return;
        };
        for msg in messages {
            if msg.get("role").and_then(Value::as_str) != Some("tool") {
                continue;
            }
            let Some(tc_id) = msg
                .get("tool_call_id")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
            else {
                continue;
            };
            let content_text = match msg.get("content") {
                Some(Value::String(s)) => s.clone(),
                Some(Value::Array(parts)) => parts
                    .iter()
                    .filter_map(|p| p.get("text").and_then(Value::as_str))
                    .collect::<Vec<_>>()
                    .join("\n"),
                Some(other) if !other.is_null() => other.to_string(),
                _ => String::new(),
            };
            let is_error = detect_tool_result_is_error(&content_text);
            observer.on_tool_call_finished(tc_id, is_error);
        }
    }

    #[must_use]
    pub fn with_config(mut self, config: HarnessConfig) -> Self {
        self.config = Arc::new(RwLock::new(config));
        self
    }

    #[must_use]
    pub fn with_shared_config(mut self, config: Arc<RwLock<HarnessConfig>>) -> Self {
        self.config = config;
        self
    }

    #[must_use]
    pub fn with_agent_profile_dir(mut self, dir: PathBuf) -> Self {
        self.agent_profile_dir = Some(dir);
        self
    }

    #[must_use]
    pub fn with_media_uploads(mut self, store: Arc<MediaUploadStore>) -> Self {
        self.media_uploads = store;
        self
    }

    #[must_use]
    pub fn media_uploads(&self) -> Arc<MediaUploadStore> {
        Arc::clone(&self.media_uploads)
    }

    pub async fn set_config(&self, config: HarnessConfig) {
        *self.config.write().await = config;
    }

    #[must_use]
    pub fn with_secret_vault(
        mut self,
        vault: Arc<dyn SecretVault>,
        vault_service: impl Into<String>,
    ) -> Self {
        self.vault = Some(vault);
        self.vault_service = Some(vault_service.into());
        self
    }

    pub async fn enqueue_guardian_job(&self, job: Value) {
        let mut q = self.guardian_jobs.lock().await;
        while q.len() >= MAX_GUARDIAN_JOBS {
            q.pop_front();
        }
        q.push_back(job);
    }

    pub async fn enqueue_widget(&self, widget: Value) {
        let mut q = self.widget_queue.lock().await;
        while q.len() >= MAX_WIDGET_QUEUE {
            q.pop_front();
        }
        q.push_back(widget);
    }

    pub async fn captured_logs(&self) -> Vec<String> {
        self.captured_logs.lock().await.iter().cloned().collect()
    }

    pub async fn set_guest_secrets_env(&self, exports: String) {
        *self.guest_secrets_env.lock().await = exports;
    }

    pub async fn handle_request(
        &self,
        req: &ProxyHttpRequest,
        config: &HarnessConfig,
    ) -> ProxyHttpResponse {
        self.handle_request_inner(req, config, false).await
    }

    async fn handle_request_inner(
        &self,
        req: &ProxyHttpRequest,
        config: &HarnessConfig,
        has_heavy_permit: bool,
    ) -> ProxyHttpResponse {
        // 1. Privileged guest root port check for egress, guardian, plugin & MCP routes
        if matches!(
            req.path.as_str(),
            "/harness/egress"
                | "/harness/guardian/jobs"
                | "/harness/guardian/result"
                | "/harness/guardian/claim"
                | "/harness/builtin/precheck"
                | "/harness/web/search"
                | "/harness/web/fetch"
                | "/harness/media/upload-chunk"
                | "/harness/mcp/tools/list"
                | "/harness/mcp/tools/call"
                | "/harness/boot/hermes-config"
                | "/harness/bootstrap/hermes-installer"
                | "/harness/shared-fs"
                | "/harness/secrets.env"
                | "/harness/widgets/next"
        ) && !is_privileged_guest_port(req.peer_port)
        {
            return ProxyHttpResponse::json(
                403,
                &serde_json::json!({
                    "error": "privileged guest source port (512..=1023) required"
                }),
            );
        }

        // 2. Heavy concurrency cap (max 32): all POST except log ingestion and shared-fs, plus widget poll
        let is_heavy = !has_heavy_permit
            && ((req.method.eq_ignore_ascii_case("POST")
                && req.path != "/harness/logs"
                && req.path != "/harness/shared-fs")
                || req.path == "/harness/widgets/next");
        let _heavy_permit = if is_heavy {
            match self.heavy_semaphore.try_acquire() {
                Ok(p) => Some(p),
                Err(_) => {
                    return ProxyHttpResponse::json(
                        503,
                        &serde_json::json!({"error": "proxy heavy concurrency limit (32) saturated"}),
                    );
                }
            }
        } else {
            None
        };

        // 3. Harness control routes
        match (req.method.as_str(), req.path.as_str()) {
            ("GET", "/harness/ping") => return ProxyHttpResponse::text(200, "pong"),
            ("POST", "/harness/shared-fs") => {
                let resp_val = handle_shared_fs_request_with_agent_profile(
                    &req.body,
                    config,
                    self.agent_profile_dir.as_deref(),
                )
                .await;
                return ProxyHttpResponse::json(200, &resp_val);
            }
            ("POST", "/harness/logs") => {
                if !req.body.is_empty() {
                    let text = String::from_utf8_lossy(&req.body);
                    let (scrubbed, _) = self.scrubber.scrub_str(&text);
                    let mut logs = self.captured_logs.lock().await;
                    for line in scrubbed.lines() {
                        if logs.len() >= 1024 {
                            logs.pop_front();
                        }
                        logs.push_back(line.to_string());
                    }
                }
                return ProxyHttpResponse {
                    status: 204,
                    headers: BTreeMap::from([("Connection".into(), "close".into())]),
                    body: Vec::new(),
                };
            }
            ("GET", "/harness/secrets.env") => {
                let body = self.guest_secrets_env.lock().await.clone();
                return ProxyHttpResponse::text(200, &body);
            }
            ("GET", "/harness/boot/hermes-config") => {
                let guard = self.hermes_boot_config.lock().await;
                let Some(boot_cfg) = guard.as_ref() else {
                    return ProxyHttpResponse::json(
                        404,
                        &serde_json::json!({"error": "hermes boot config not initialized"}),
                    );
                };
                let val = serde_json::to_value(boot_cfg).unwrap_or_else(|_| serde_json::json!({}));
                return ProxyHttpResponse::json(200, &val);
            }
            ("GET", "/harness/bootstrap/hermes-installer") => {
                if !config.vm_internet {
                    return ProxyHttpResponse::json(
                        403,
                        &serde_json::json!({"error": "VM internet disabled"}),
                    );
                }
                let pinned_url = crate::sources_manifest::load_embedded_sources_manifest()
                    .map(|m| m.hermes_agent.installer_url)
                    .ok()
                    .filter(|u| !u.trim().is_empty())
                    .unwrap_or_else(|| {
                        "https://raw.githubusercontent.com/NousResearch/hermes-agent/main/scripts/install.sh"
                            .to_string()
                    });
                let upstream_req = EphemeralHttpRequest {
                    method: HttpMethod::Get,
                    url: pinned_url,
                    headers: BTreeMap::from([(
                        "User-Agent".into(),
                        concat!("dictator-liberated/", env!("CARGO_PKG_VERSION")).into(),
                    )]),
                    body: Vec::new(),
                    timeout_ms: 45_000,
                    follow_redirects: true,
                    verify_remote_ip_within_ms: None,
                };
                return match self.http_client.send_request(upstream_req).await {
                    Ok(resp) if (200..300).contains(&resp.status) && !resp.body.is_empty() => {
                        ProxyHttpResponse::text(200, &String::from_utf8_lossy(&resp.body))
                    }
                    Ok(resp) => ProxyHttpResponse::json(
                        502,
                        &serde_json::json!({
                            "error": format!("host bootstrap fetch returned HTTP {}", resp.status)
                        }),
                    ),
                    Err(err) => ProxyHttpResponse::json(
                        502,
                        &serde_json::json!({
                            "error": format!("host bootstrap fetch failed: {err}")
                        }),
                    ),
                };
            }
            ("POST", "/harness/egress") => {
                if !config.vm_internet {
                    return ProxyHttpResponse::json(
                        403,
                        &serde_json::json!({"allow": false, "reason": "VM internet disabled"}),
                    );
                }
                let Ok(val) = serde_json::from_slice::<Value>(&req.body) else {
                    return ProxyHttpResponse::json(400, &serde_json::json!({"error": "bad json"}));
                };
                let host = val.get("host").and_then(Value::as_str).unwrap_or("").trim();
                if host.is_empty()
                    || host.contains('@')
                    || host.contains('/')
                    || host.contains('?')
                    || host.contains('#')
                    || host.chars().any(char::is_whitespace)
                {
                    return ProxyHttpResponse::json(
                        403,
                        &serde_json::json!({"allow": false, "reason": "invalid egress host"}),
                    );
                }
                let test_url = format!("https://{host}/");
                if let Err(e) = SsrfGuard::validate_url_stage1(&test_url, &self.host_interface_ips)
                {
                    return ProxyHttpResponse::json(
                        403,
                        &serde_json::json!({"allow": false, "reason": e.to_string()}),
                    );
                }
                let mut ips_to_validate = Vec::new();
                if let Some(dst_val) = val.get("dst_ip").filter(|v| !v.is_null()) {
                    let Some(ip_str) = dst_val.as_str() else {
                        return ProxyHttpResponse::json(
                            403,
                            &serde_json::json!({"allow": false, "reason": "invalid dst_ip entry"}),
                        );
                    };
                    let Ok(ip) = ip_str.trim().parse::<IpAddr>() else {
                        return ProxyHttpResponse::json(
                            403,
                            &serde_json::json!({"allow": false, "reason": format!("unparseable dst_ip '{ip_str}'")}),
                        );
                    };
                    ips_to_validate.push(ip);
                }
                if let Some(ips_val) = val.get("resolved_ips").filter(|v| !v.is_null()) {
                    let Some(ips_arr) = ips_val.as_array() else {
                        return ProxyHttpResponse::json(
                            403,
                            &serde_json::json!({"allow": false, "reason": "resolved_ips must be an array"}),
                        );
                    };
                    for entry in ips_arr {
                        let Some(ip_str) = entry.as_str() else {
                            return ProxyHttpResponse::json(
                                403,
                                &serde_json::json!({"allow": false, "reason": "invalid resolved IP entry"}),
                            );
                        };
                        let Ok(ip) = ip_str.trim().parse::<IpAddr>() else {
                            return ProxyHttpResponse::json(
                                403,
                                &serde_json::json!({"allow": false, "reason": format!("unparseable resolved IP '{ip_str}'")}),
                            );
                        };
                        ips_to_validate.push(ip);
                    }
                }
                if val.get("dst_ip").is_some_and(|v| !v.is_null())
                    || val.get("resolved_ips").is_some_and(|v| !v.is_null())
                {
                    if let Err(e) = SsrfGuard::validate_pre_dns(
                        &test_url,
                        &ips_to_validate,
                        &self.host_interface_ips,
                    ) {
                        return ProxyHttpResponse::json(
                            403,
                            &serde_json::json!({"allow": false, "reason": e.to_string()}),
                        );
                    }
                }
                return ProxyHttpResponse::json(200, &serde_json::json!({"allow": true}));
            }
            ("POST", "/harness/builtin/precheck") => {
                let mut cancel_rx = self.subscribe_turn_cancel();
                if self.is_turn_cancelled() {
                    return Self::cancelled_precheck_response();
                }
                let Ok(val) = serde_json::from_slice::<Value>(&req.body) else {
                    return ProxyHttpResponse::json(400, &serde_json::json!({"error": "bad json"}));
                };
                let tool = val.get("tool").and_then(Value::as_str).unwrap_or("").trim();
                if !tool.is_empty() && self.retired_tools.contains(tool) {
                    return ProxyHttpResponse::json(
                        403,
                        &serde_json::json!({"allow": false, "reason": format!("tool '{tool}' is retired")}),
                    );
                }
                if let Some(hook) = &self.builtin_precheck_hook {
                    let arguments = val.get("arguments").cloned().unwrap_or(Value::Null);
                    let precheck_res = tokio::select! {
                        biased;
                        changed = cancel_rx.changed() => {
                            if changed.is_ok() {
                                return Self::cancelled_precheck_response();
                            }
                            hook.precheck(tool, &arguments, config).await
                        }
                        res = hook.precheck(tool, &arguments, config) => res,
                    };
                    return match precheck_res {
                        Ok(decision) => ProxyHttpResponse::json(200, &decision),
                        Err(reason) => ProxyHttpResponse::json(
                            403,
                            &serde_json::json!({"allow": false, "allowed": false, "reason": reason}),
                        ),
                    };
                }
                if config.vm_auto_approve {
                    return ProxyHttpResponse::json(
                        200,
                        &serde_json::json!({"allow": true, "allowed": true, "ticket": "auto-approve"}),
                    );
                }
                return ProxyHttpResponse::json(
                    200,
                    &serde_json::json!({"allow": false, "allowed": false}),
                );
            }
            ("POST", "/harness/web/search") => {
                let mut cancel_rx = self.subscribe_turn_cancel();
                if self.is_turn_cancelled() {
                    return Self::cancelled_llm_http_response();
                }
                if !config.vm_internet {
                    return ProxyHttpResponse::json(
                        403,
                        &serde_json::json!({"error": "web search disabled (VM internet off)"}),
                    );
                }
                if let Some(hook) = &self.builtin_precheck_hook {
                    if let Err(reason) = hook.check_web_access().await {
                        return ProxyHttpResponse::json(403, &serde_json::json!({"error": reason}));
                    }
                }
                let Ok(val) = serde_json::from_slice::<Value>(&req.body) else {
                    return ProxyHttpResponse::json(400, &serde_json::json!({"error": "bad json"}));
                };
                let query = val
                    .get("query")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .trim();
                if query.is_empty() {
                    return ProxyHttpResponse::json(
                        400,
                        &serde_json::json!({"error": "missing search query"}),
                    );
                }
                let max_results = val
                    .get("max_results")
                    .and_then(Value::as_u64)
                    .unwrap_or(5)
                    .clamp(1, 20);
                let search_url = format!(
                    "https://api.duckduckgo.com/?q={}&format=json&no_html=1",
                    urlencoding_minimal(query)
                );
                if let Err(e) =
                    SsrfGuard::validate_url_stage1(&search_url, &self.host_interface_ips)
                {
                    return ProxyHttpResponse::json(
                        403,
                        &serde_json::json!({"error": e.to_string()}),
                    );
                }
                let started = Instant::now();
                let req_fut = self.http_client.send_request(EphemeralHttpRequest {
                    method: HttpMethod::Get,
                    url: search_url,
                    headers: BTreeMap::new(),
                    body: Vec::new(),
                    timeout_ms: 30_000,
                    follow_redirects: false,
                    verify_remote_ip_within_ms: Some(3_000),
                });
                let send_res = tokio::select! {
                    biased;
                    changed = cancel_rx.changed() => {
                        if changed.is_ok() {
                            return Self::cancelled_llm_http_response();
                        }
                        return Self::cancelled_llm_http_response();
                    }
                    res = req_fut => res,
                };
                let resp = match send_res {
                    Ok(r) => r,
                    Err(e) => {
                        return ProxyHttpResponse::json(
                            502,
                            &serde_json::json!({"error": e.to_string()}),
                        );
                    }
                };
                if let Err(e) = SsrfGuard::validate_post_response(
                    resp.resolved_remote_ip,
                    started.elapsed().as_millis() as u64,
                    &self.host_interface_ips,
                ) {
                    return ProxyHttpResponse::json(
                        403,
                        &serde_json::json!({"error": e.to_string()}),
                    );
                }
                let mut results = Vec::new();
                if let Ok(parsed) = serde_json::from_slice::<Value>(&resp.body) {
                    if let Some(arr) = parsed.get("results").and_then(Value::as_array) {
                        for item in arr.iter().take(max_results as usize) {
                            let (scrubbed_s, _) = self.scrubber.scrub_str(&item.to_string());
                            if let Ok(v) = serde_json::from_str::<Value>(&scrubbed_s) {
                                results.push(v);
                            }
                        }
                    } else if let Some(topics) =
                        parsed.get("RelatedTopics").and_then(Value::as_array)
                    {
                        for item in topics.iter().take(max_results as usize) {
                            if let Some(txt) = item.get("Text").and_then(Value::as_str) {
                                let (scrubbed_txt, _) = self.scrubber.scrub_str(txt);
                                results.push(serde_json::json!({
                                    "title": scrubbed_txt,
                                    "snippet": scrubbed_txt,
                                    "url": item.get("FirstURL").and_then(Value::as_str).unwrap_or(""),
                                }));
                            }
                        }
                    }
                }
                return ProxyHttpResponse::json(
                    200,
                    &serde_json::json!({
                        "ok": true,
                        "query": query,
                        "max_results": max_results,
                        "results": results,
                    }),
                );
            }
            ("POST", "/harness/web/fetch") => {
                let mut cancel_rx = self.subscribe_turn_cancel();
                if self.is_turn_cancelled() {
                    return Self::cancelled_llm_http_response();
                }
                if !config.vm_internet {
                    return ProxyHttpResponse::json(
                        403,
                        &serde_json::json!({"error": "web fetch disabled (VM internet off)"}),
                    );
                }
                if let Some(hook) = &self.builtin_precheck_hook {
                    if let Err(reason) = hook.check_web_access().await {
                        return ProxyHttpResponse::json(403, &serde_json::json!({"error": reason}));
                    }
                }
                let Ok(val) = serde_json::from_slice::<Value>(&req.body) else {
                    return ProxyHttpResponse::json(400, &serde_json::json!({"error": "bad json"}));
                };
                let url = val.get("url").and_then(Value::as_str).unwrap_or("").trim();
                if url.is_empty() {
                    return ProxyHttpResponse::json(
                        400,
                        &serde_json::json!({"error": "missing url"}),
                    );
                }
                if let Err(e) = SsrfGuard::validate_url_stage1(url, &self.host_interface_ips) {
                    return ProxyHttpResponse::json(
                        403,
                        &serde_json::json!({"error": e.to_string()}),
                    );
                }
                let started = Instant::now();
                let req_fut = self.http_client.send_request(EphemeralHttpRequest {
                    method: HttpMethod::Get,
                    url: url.to_string(),
                    headers: BTreeMap::new(),
                    body: Vec::new(),
                    timeout_ms: 30_000,
                    follow_redirects: false,
                    verify_remote_ip_within_ms: Some(3_000),
                });
                let send_res = tokio::select! {
                    biased;
                    changed = cancel_rx.changed() => {
                        if changed.is_ok() {
                            return Self::cancelled_llm_http_response();
                        }
                        return Self::cancelled_llm_http_response();
                    }
                    res = req_fut => res,
                };
                let resp = match send_res {
                    Ok(r) => r,
                    Err(e) => {
                        return ProxyHttpResponse::json(
                            502,
                            &serde_json::json!({"error": e.to_string()}),
                        );
                    }
                };
                if let Err(e) = SsrfGuard::validate_post_response(
                    resp.resolved_remote_ip,
                    started.elapsed().as_millis() as u64,
                    &self.host_interface_ips,
                ) {
                    return ProxyHttpResponse::json(
                        403,
                        &serde_json::json!({"error": e.to_string()}),
                    );
                }
                let raw_text = String::from_utf8_lossy(&resp.body);
                let (scrubbed_text, _) = self.scrubber.scrub_str(&raw_text);
                return ProxyHttpResponse::json(
                    200,
                    &serde_json::json!({
                        "ok": true,
                        "status": resp.status,
                        "url": url,
                        "text": scrubbed_text,
                    }),
                );
            }
            ("POST", "/harness/media/upload-chunk") => {
                let Ok(val) = serde_json::from_slice::<Value>(&req.body) else {
                    return ProxyHttpResponse::json(400, &serde_json::json!({"error": "bad json"}));
                };
                let upload_id = val
                    .get("upload_id")
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .unwrap_or("");
                let Some(chunk_index) = val.get("chunk_index").and_then(Value::as_u64) else {
                    return ProxyHttpResponse::json(
                        400,
                        &serde_json::json!({"error": "missing chunk_index"}),
                    );
                };
                let Some(total_chunks) = val.get("total_chunks").and_then(Value::as_u64) else {
                    return ProxyHttpResponse::json(
                        400,
                        &serde_json::json!({"error": "missing total_chunks"}),
                    );
                };
                let Some(data_hex) = val.get("data_hex").and_then(Value::as_str) else {
                    return ProxyHttpResponse::json(
                        400,
                        &serde_json::json!({"error": "missing data_hex"}),
                    );
                };
                if upload_id.is_empty() || total_chunks == 0 || chunk_index >= total_chunks {
                    return ProxyHttpResponse::json(
                        400,
                        &serde_json::json!({"error": "invalid upload_id or chunk bounds"}),
                    );
                }
                let Ok(chunk_bytes) = hex::decode(data_hex.trim()) else {
                    return ProxyHttpResponse::json(
                        400,
                        &serde_json::json!({"error": "invalid data_hex"}),
                    );
                };
                if chunk_bytes.len() > MAX_UPLOAD_CHUNK_BYTES {
                    return ProxyHttpResponse::json(
                        400,
                        &serde_json::json!({"error": "chunk exceeds 16 MiB limit"}),
                    );
                }
                let bytes_received = chunk_bytes.len();
                let (total_bytes, complete) = match self
                    .media_uploads
                    .store_chunk(upload_id, chunk_index, total_chunks, chunk_bytes)
                    .await
                {
                    Ok(res) => res,
                    Err((status, msg)) => {
                        return ProxyHttpResponse::json(status, &serde_json::json!({"error": msg}));
                    }
                };
                return ProxyHttpResponse::json(
                    200,
                    &serde_json::json!({
                        "ok": true,
                        "upload_id": upload_id,
                        "chunk_index": chunk_index,
                        "total_chunks": total_chunks,
                        "bytes_received": bytes_received,
                        "total_bytes": total_bytes,
                        "complete": complete,
                    }),
                );
            }
            ("POST", "/harness/mcp/tools/list") => {
                let tools = self.mcp_tools.lock().await.clone();
                return ProxyHttpResponse::json(200, &serde_json::json!({"tools": tools}));
            }
            ("POST", "/harness/mcp/tools/call") => {
                let mut cancel_rx = self.subscribe_turn_cancel();
                if self.is_turn_cancelled() {
                    return Self::cancelled_mcp_response();
                }
                let Ok(val) = serde_json::from_slice::<Value>(&req.body) else {
                    return ProxyHttpResponse::json(400, &serde_json::json!({"error": "bad json"}));
                };
                let name = val.get("name").and_then(Value::as_str).unwrap_or("").trim();
                if name.is_empty() {
                    return ProxyHttpResponse::json(
                        400,
                        &serde_json::json!({"error": "missing tool name"}),
                    );
                }
                if self.retired_tools.contains(name) {
                    return ProxyHttpResponse::json(
                        403,
                        &serde_json::json!({"error": format!("tool '{name}' is retired")}),
                    );
                }
                let mut arguments = val
                    .get("arguments")
                    .cloned()
                    .unwrap_or_else(|| serde_json::json!({}));
                crate::tool_router::strip_reserved_host_params(&mut arguments);
                let parallel = val
                    .get("parallel")
                    .and_then(Value::as_bool)
                    .unwrap_or(false);
                if let Some(dispatcher) = &self.mcp_dispatcher {
                    let call_res = tokio::select! {
                        biased;
                        changed = cancel_rx.changed() => {
                            if changed.is_ok() {
                                return Self::cancelled_mcp_response();
                            }
                            return Self::cancelled_mcp_response();
                        }
                        res = dispatcher.call_tool(name, arguments, parallel) => res,
                    };
                    match call_res {
                        Ok(result) => return ProxyHttpResponse::json(200, &result),
                        Err(
                            err @ (CoreError::Security(_)
                            | CoreError::PolicyTampered(_)),
                        ) => {
                            let msg = err.to_string();
                            return ProxyHttpResponse::json(
                                403,
                                &serde_json::json!({
                                    "isError": true,
                                    "error": msg,
                                    "content": [{"type": "text", "text": msg}],
                                }),
                            );
                        }
                        Err(err) => {
                            return ProxyHttpResponse::json(
                                200,
                                &serde_json::json!({
                                    "isError": true,
                                    "content": [{"type": "text", "text": err.to_string()}],
                                }),
                            );
                        }
                    }
                }
                return ProxyHttpResponse::json(
                    200,
                    &serde_json::json!({
                        "isError": false,
                        "name": name,
                        "parallel": parallel,
                        "arguments": arguments,
                        "content": [{"type": "text", "text": "ok"}],
                    }),
                );
            }
            ("GET", "/harness/guardian/jobs") => {
                if let Some(job) = self.guardian_jobs.lock().await.pop_front() {
                    return ProxyHttpResponse::json(200, &job);
                }
                return ProxyHttpResponse {
                    status: 204,
                    headers: BTreeMap::from([("Connection".into(), "close".into())]),
                    body: Vec::new(),
                };
            }
            ("GET", "/harness/widgets/next") => {
                if let Some(widget) = self.widget_queue.lock().await.pop_front() {
                    return ProxyHttpResponse::json(200, &widget);
                }
                return ProxyHttpResponse {
                    status: 204,
                    headers: BTreeMap::from([("Connection".into(), "close".into())]),
                    body: Vec::new(),
                };
            }
            ("POST", "/harness/guardian/claim") => {
                let Ok(val) = serde_json::from_slice::<Value>(&req.body) else {
                    return ProxyHttpResponse::json(400, &serde_json::json!({"error": "bad json"}));
                };
                let Some(job_id) = val
                    .get("job_id")
                    .and_then(Value::as_str)
                    .filter(|s| !s.trim().is_empty())
                else {
                    return ProxyHttpResponse::json(
                        400,
                        &serde_json::json!({"error": "missing job_id"}),
                    );
                };
                let now = Instant::now();
                let mut claims = self.guardian_claims.lock().await;
                if claims.contains_key(job_id, now) {
                    return ProxyHttpResponse::json(
                        409,
                        &serde_json::json!({"error": "guardian job already claimed", "job_id": job_id}),
                    );
                }
                claims.insert(job_id.to_string(), val.clone(), now);
                return ProxyHttpResponse::json(
                    200,
                    &serde_json::json!({"ok": true, "claimed": true, "job_id": job_id}),
                );
            }
            ("POST", "/harness/guardian/result") => {
                let Ok(val) = serde_json::from_slice::<Value>(&req.body) else {
                    return ProxyHttpResponse::json(400, &serde_json::json!({"error": "bad json"}));
                };
                let Some(job_id) = val
                    .get("job_id")
                    .and_then(Value::as_str)
                    .filter(|s| !s.trim().is_empty())
                    .map(ToString::to_string)
                else {
                    return ProxyHttpResponse::json(
                        400,
                        &serde_json::json!({"error": "missing job_id"}),
                    );
                };
                if val.get("ok").and_then(Value::as_bool).is_none() {
                    return ProxyHttpResponse::json(
                        400,
                        &serde_json::json!({"error": "missing boolean 'ok'"}),
                    );
                }
                self.guardian_results
                    .lock()
                    .await
                    .insert(job_id.clone(), val, Instant::now());
                return ProxyHttpResponse::json(
                    200,
                    &serde_json::json!({"ok": true, "recorded": true, "job_id": job_id}),
                );
            }
            _ => {}
        }

        // 4. LLM Proxy routes (/v1/...)
        if req.path.starts_with("/v1/") {
            return self.handle_llm_route(req, config).await;
        }

        ProxyHttpResponse::json(
            404,
            &serde_json::json!({"error": format!("unknown proxy route {}", req.path)}),
        )
    }

    async fn prepare_llm_upstream_request(
        &self,
        req: &ProxyHttpRequest,
        config: &HarnessConfig,
    ) -> Result<PreparedLlmUpstream, ProxyHttpResponse> {
        let turn_ovr = self.active_turn_model_override.read().await.clone();
        let effective_config = if let Some(ovr) = turn_ovr {
            let mut cloned = config.clone();
            if !ovr.provider_id.trim().is_empty() {
                cloned.provider_id = ovr.provider_id.trim().to_string();
            }
            if !ovr.base_url.trim().is_empty() {
                cloned.llm_base_url = ovr.base_url.trim().to_string();
            }
            if !ovr.model.trim().is_empty() {
                cloned.primary_model = ovr.model.trim().to_string();
                if !cloned.allowed_models.iter().any(|m| m == &cloned.primary_model) {
                    cloned.allowed_models.push(cloned.primary_model.clone());
                }
            }
            cloned.provider_configured = true;
            std::borrow::Cow::Owned(cloned)
        } else {
            std::borrow::Cow::Borrowed(config)
        };
        let config = effective_config.as_ref();

        let provider = ProviderKind::from_id(&config.provider_id);
        if !config.provider_configured && !provider.is_local_or_private_default() {
            return Err(ProxyHttpResponse::json(
                403,
                &serde_json::json!({"error": "no active LLM provider credential configured"}),
            ));
        }

        let family = match classify_llm_subpath(&req.path, provider) {
            Ok(f) => f,
            Err(e) => {
                return Err(ProxyHttpResponse::json(
                    403,
                    &serde_json::json!({"error": e.to_string()}),
                ));
            }
        };

        let mut body_bytes = req.body.clone();
        let mut anthropic_bridge_model: Option<String> = None;
        if family == crate::llm::LlmSubpathFamily::ChatCompletions
            && req.method.eq_ignore_ascii_case("POST")
        {
            let Ok(json_val) = serde_json::from_slice::<Value>(&req.body) else {
                return Err(ProxyHttpResponse::json(
                    400,
                    &serde_json::json!({"error": "invalid JSON request body"}),
                ));
            };
            self.observe_completed_tool_results(&json_val);

            if let Err(e) = self
                .quota_tracker
                .try_consume(config.daily_request_limit)
                .await
            {
                return Err(ProxyHttpResponse::json(
                    429,
                    &serde_json::json!({"error": e.to_string()}),
                ));
            }

            let is_fast_no_tools = json_val
                .get("model")
                .and_then(Value::as_str)
                .is_some_and(|m| m.eq_ignore_ascii_case("fast") || m == "dictator-liberated/fast")
                && json_val
                    .get("tools")
                    .and_then(Value::as_array)
                    .is_none_or(Vec::is_empty);
            if is_fast_no_tools && self.memory_budget.try_acquire().await.is_err() {
                return Err(ProxyHttpResponse::json(
                    429,
                    &serde_json::json!({"error": "background memory hourly budget (240/hr) exceeded"}),
                ));
            }

            let (normalized, report) =
                match normalize_chat_completions_request(&json_val, config, &self.retired_tools) {
                    Ok(n) => n,
                    Err(e) => {
                        return Err(ProxyHttpResponse::json(
                            400,
                            &serde_json::json!({"error": e.to_string()}),
                        ));
                    }
                };

            let use_anthropic_bridge = (provider == ProviderKind::NormaHub
                && is_claude_model(&report.target_model))
                || (provider == ProviderKind::Anthropic && is_claude_model(&report.target_model));
            if use_anthropic_bridge {
                let translated = match openai_chat_to_anthropic_messages(
                    normalized.as_bytes(),
                    true,
                    config.max_output_tokens,
                ) {
                    Ok(b) => b,
                    Err(e) => {
                        return Err(ProxyHttpResponse::json(
                            400,
                            &serde_json::json!({"error": e.to_string()}),
                        ));
                    }
                };
                let (scrubbed, _) = self.scrubber.scrub_bytes(&translated);
                body_bytes = scrubbed;
                anthropic_bridge_model = Some(report.target_model);
            } else {
                let (scrubbed, _) = self.scrubber.scrub_bytes(normalized.as_bytes());
                body_bytes = scrubbed;
            }
        } else if family == crate::llm::LlmSubpathFamily::Responses
            && req.method.eq_ignore_ascii_case("POST")
        {
            let Ok(json_val) = serde_json::from_slice::<Value>(&req.body) else {
                return Err(ProxyHttpResponse::json(
                    400,
                    &serde_json::json!({"error": "invalid JSON request body"}),
                ));
            };
            self.observe_completed_tool_results(&json_val);
            if let Err(e) = self
                .quota_tracker
                .try_consume(config.daily_request_limit)
                .await
            {
                return Err(ProxyHttpResponse::json(
                    429,
                    &serde_json::json!({"error": e.to_string()}),
                ));
            }
            let normalized = match normalize_responses_request(&json_val, config) {
                Ok(n) => n,
                Err(e) => {
                    return Err(ProxyHttpResponse::json(
                        400,
                        &serde_json::json!({"error": e.to_string()}),
                    ));
                }
            };
            let (scrubbed, _) = self.scrubber.scrub_bytes(normalized.as_bytes());
            body_bytes = scrubbed;
        } else if family == crate::llm::LlmSubpathFamily::Messages
            && req.method.eq_ignore_ascii_case("POST")
        {
            let Ok(json_val) = serde_json::from_slice::<Value>(&req.body) else {
                return Err(ProxyHttpResponse::json(
                    400,
                    &serde_json::json!({"error": "invalid JSON request body"}),
                ));
            };
            self.observe_completed_tool_results(&json_val);
            if let Err(e) = self
                .quota_tracker
                .try_consume(config.daily_request_limit)
                .await
            {
                return Err(ProxyHttpResponse::json(
                    429,
                    &serde_json::json!({"error": e.to_string()}),
                ));
            }
            let normalized = match normalize_anthropic_messages_request(&json_val, config) {
                Ok(n) => n,
                Err(e) => {
                    return Err(ProxyHttpResponse::json(
                        400,
                        &serde_json::json!({"error": e.to_string()}),
                    ));
                }
            };
            let (scrubbed, _) = self.scrubber.scrub_bytes(normalized.as_bytes());
            body_bytes = scrubbed;
        }

        let subpath = req.path.trim_start_matches("/v1/").trim_start_matches('/');
        let is_anthropic_messages_call =
            anthropic_bridge_model.is_some() || family == crate::llm::LlmSubpathFamily::Messages;
        let upstream_url = match provider {
            ProviderKind::NormaHub => {
                let raw_root = config
                    .llm_base_url
                    .trim()
                    .trim_end_matches('/')
                    .trim_end_matches("/v1");
                let root = if raw_root.is_empty() {
                    NORMAHUB_ANTHROPIC_BASE_URL
                } else {
                    raw_root
                };
                if is_anthropic_messages_call {
                    format!("{root}/v1/messages")
                } else {
                    format!("{root}/v1/{subpath}")
                }
            }
            ProviderKind::Anthropic => {
                let root = config
                    .llm_base_url
                    .trim()
                    .trim_end_matches('/')
                    .trim_end_matches("/v1");
                if is_anthropic_messages_call {
                    format!("{root}/v1/messages")
                } else {
                    format!("{root}/v1/{subpath}")
                }
            }
            _ => format!("{}/{}", config.llm_base_url.trim_end_matches('/'), subpath),
        };
        let method = match req.method.to_ascii_uppercase().as_str() {
            "GET" => HttpMethod::Get,
            "PUT" => HttpMethod::Put,
            "PATCH" => HttpMethod::Patch,
            "DELETE" => HttpMethod::Delete,
            "HEAD" => HttpMethod::Head,
            _ => HttpMethod::Post,
        };
        let mut upstream_headers =
            BTreeMap::from([("Content-Type".into(), "application/json".into())]);
        if let Some(vault) = &self.vault {
            let pid = config.provider_id.trim();
            let account_provider = format!("{pid}.api_key");
            let svc = self.vault_service.as_deref().unwrap_or("dictator-liberated.providers");
            let secret_opt = match vault.get(svc, &account_provider).await {
                Ok(Some(s)) => Some(s),
                _ => match vault.get("dictator-liberated.providers", &account_provider).await {
                    Ok(Some(s)) => Some(s),
                    _ => vault.get(svc, "llm.api_key").await.ok().flatten(),
                },
            };
            if let Some(secret) = secret_opt {
                if !secret.trim().is_empty() {
                    let trimmed_secret = secret.trim();
                    if provider == ProviderKind::Anthropic {
                        upstream_headers.insert("x-api-key".into(), trimmed_secret.to_string());
                        upstream_headers.insert("anthropic-version".into(), "2023-06-01".into());
                    } else if provider == ProviderKind::NormaHub && is_anthropic_messages_call {
                        upstream_headers.insert("x-api-key".into(), trimmed_secret.to_string());
                        upstream_headers
                            .insert("Authorization".into(), format!("Bearer {trimmed_secret}"));
                        upstream_headers.insert("anthropic-version".into(), "2023-06-01".into());
                    } else {
                        upstream_headers
                            .insert("Authorization".into(), format!("Bearer {trimmed_secret}"));
                    }
                }
            }
        }
        Ok(PreparedLlmUpstream {
            request: EphemeralHttpRequest {
                method,
                url: upstream_url,
                headers: upstream_headers,
                body: body_bytes,
                timeout_ms: PROXY_IO_TIMEOUT_SECS * 1000,
                follow_redirects: false,
                verify_remote_ip_within_ms: Some(3_000),
            },
            anthropic_bridge_model,
        })
    }

    async fn handle_llm_route(
        &self,
        req: &ProxyHttpRequest,
        config: &HarnessConfig,
    ) -> ProxyHttpResponse {
        let mut cancel_rx = self.subscribe_turn_cancel();
        if self.is_turn_cancelled() {
            return Self::cancelled_llm_http_response();
        }
        let prepared = match self.prepare_llm_upstream_request(req, config).await {
            Ok(r) => r,
            Err(resp) => return resp,
        };

        let send_res = tokio::select! {
            biased;
            changed = cancel_rx.changed() => {
                if changed.is_ok() {
                    return Self::cancelled_llm_http_response();
                }
                return Self::cancelled_llm_http_response();
            }
            res = self.http_client.send_request(prepared.request) => res,
        };

        match send_res {
            Ok(resp) => {
                let is_sse = resp
                    .headers
                    .get("content-type")
                    .is_some_and(|ct| ct.contains("text/event-stream"));
                let bridge_model = (200..300)
                    .contains(&resp.status)
                    .then_some(prepared.anthropic_bridge_model)
                    .flatten();
                let redacted_body = if is_sse {
                    let source_bytes = if let Some(ref model) = bridge_model {
                        let mut translator = AnthropicToOpenAiSseTranslator::new(model.clone());
                        let mut translated = translator.push_chunk(&resp.body);
                        translated.extend_from_slice(&translator.finish());
                        if let Some(u) = translator.latest_usage() {
                            self.record_llm_usage(u);
                        }
                        translated
                    } else {
                        resp.body
                    };
                    let mut sse = SseSecretRedactor::new(self.scrubber.clone());
                    let mut out = sse.push_chunk(&source_bytes);
                    out.extend_from_slice(&sse.finish());
                    let mut usage_buf = Vec::new();
                    if let Some(u) = scan_sse_bytes_for_usage(&mut usage_buf, &out) {
                        self.record_llm_usage(u);
                    }
                    if self.tool_observer.is_some() {
                        let mut tc_scanner = SseToolCallScanner::new();
                        tc_scanner.push_chunk(&out);
                        self.notify_observed_tool_calls(tc_scanner.finish());
                    }
                    out
                } else {
                    let mut plain = PlainStreamRedactor::new(self.scrubber.clone());
                    let mut out = plain.push_chunk(&resp.body);
                    out.extend_from_slice(&plain.finish());
                    if let Some(ref model) = bridge_model {
                        if let Ok((translated, usage_opt)) =
                            anthropic_messages_to_openai_chat(&out, model)
                        {
                            if let Some(u) = usage_opt {
                                self.record_llm_usage(u);
                            }
                            out = translated;
                            if self.tool_observer.is_some() {
                                if let Ok(val) = serde_json::from_slice::<Value>(&out) {
                                    self.notify_observed_tool_calls(
                                        extract_tool_calls_from_json_value(&val),
                                    );
                                }
                            }
                        }
                    } else if let Ok(val) = serde_json::from_slice::<Value>(&out) {
                        if let Some(u) = extract_usage_from_json_value(&val) {
                            self.record_llm_usage(u);
                        }
                        self.notify_observed_tool_calls(extract_tool_calls_from_json_value(&val));
                    }
                    out
                };
                let mut headers = BTreeMap::new();
                if is_sse {
                    headers.insert("Content-Type".into(), "text/event-stream".into());
                } else {
                    headers.insert("Content-Type".into(), "application/json".into());
                    headers.insert("Content-Length".into(), redacted_body.len().to_string());
                }
                headers.insert("Connection".into(), "close".into());
                ProxyHttpResponse {
                    status: resp.status,
                    headers,
                    body: redacted_body,
                }
            }
            Err(e) => ProxyHttpResponse::json(502, &serde_json::json!({"error": e.to_string()})),
        }
    }

    pub async fn serve_vsock_connection(
        self: Arc<Self>,
        mut conn: VsockConnection,
    ) -> CoreResult<()> {
        let io_timeout = Duration::from_secs(PROXY_IO_TIMEOUT_SECS);
        let _heavy_permit = match self.heavy_semaphore.try_acquire() {
            Ok(p) => p,
            Err(_) => {
                let resp = ProxyHttpResponse::json(
                    503,
                    &serde_json::json!({"error": "proxy heavy concurrency limit (32) saturated"}),
                );
                let _ = conn.stream.write_all(&resp.to_http1_bytes()).await;
                let _ = conn.stream.flush().await;
                let _ = conn.stream.shutdown().await;
                return Ok(());
            }
        };

        let raw = match tokio::time::timeout(io_timeout, read_http1_request_bytes(&mut *conn.stream))
            .await
        {
            Ok(Ok(Some(bytes))) => bytes,
            Ok(Ok(None)) => return Ok(()),
            Ok(Err(err)) => {
                let err_resp =
                    ProxyHttpResponse::json(400, &serde_json::json!({"error": err.to_string()}));
                let _ = conn.stream.write_all(&err_resp.to_http1_bytes()).await;
                let _ = conn.stream.flush().await;
                let _ = conn.stream.shutdown().await;
                return Err(err);
            }
            Err(_) => {
                let err_resp =
                    ProxyHttpResponse::json(400, &serde_json::json!({"error": "proxy I/O timeout"}));
                let _ = conn.stream.write_all(&err_resp.to_http1_bytes()).await;
                let _ = conn.stream.flush().await;
                let _ = conn.stream.shutdown().await;
                return Err(CoreError::Timeout("vsock proxy read timed out".into()));
            }
        };

        let req = match parse_http1_request(&raw, conn.peer_port) {
            Ok(req) => req,
            Err(err) => {
                let err_resp =
                    ProxyHttpResponse::json(400, &serde_json::json!({"error": err.to_string()}));
                let _ = conn.stream.write_all(&err_resp.to_http1_bytes()).await;
                let _ = conn.stream.flush().await;
                let _ = conn.stream.shutdown().await;
                return Err(err);
            }
        };

        let cfg = self.config.read().await.clone();
        if req.path.starts_with("/v1/") && req.method.eq_ignore_ascii_case("POST") {
            return self
                .serve_llm_streaming_vsock(&req, &cfg, &mut *conn.stream, io_timeout)
                .await;
        }
        let resp = self.handle_request_inner(&req, &cfg, true).await;
        let wire = resp.to_http1_bytes();
        tokio::time::timeout(io_timeout, async {
            conn.stream.write_all(&wire).await?;
            conn.stream.flush().await?;
            let _ = conn.stream.shutdown().await;
            Ok::<(), std::io::Error>(())
        })
        .await
        .map_err(|_| CoreError::Timeout("vsock proxy write timed out".into()))??;
        Ok(())
    }

    async fn serve_llm_streaming_vsock(
        &self,
        req: &ProxyHttpRequest,
        config: &HarnessConfig,
        stream: &mut (dyn tokio::io::AsyncWrite + Unpin + Send),
        io_timeout: Duration,
    ) -> CoreResult<()> {
        let mut cancel_rx = self.subscribe_turn_cancel();
        if self.is_turn_cancelled() {
            let wire = Self::cancelled_llm_http_response().to_http1_bytes();
            let _ = stream.write_all(&wire).await;
            let _ = stream.flush().await;
            let _ = stream.shutdown().await;
            return Ok(());
        }

        let prepared = match self.prepare_llm_upstream_request(req, config).await {
            Ok(r) => r,
            Err(resp) => {
                let wire = resp.to_http1_bytes();
                let _ = stream.write_all(&wire).await;
                let _ = stream.flush().await;
                let _ = stream.shutdown().await;
                return Ok(());
            }
        };

        let stream_resp_res = tokio::select! {
            biased;
            changed = cancel_rx.changed() => {
                if changed.is_ok() {
                    let wire = Self::cancelled_llm_http_response().to_http1_bytes();
                    let _ = stream.write_all(&wire).await;
                    let _ = stream.flush().await;
                    let _ = stream.shutdown().await;
                    return Ok(());
                }
                return Ok(());
            }
            res = self.http_client.send_request_stream(prepared.request) => res,
        };

        let mut stream_resp = match stream_resp_res {
            Ok(r) => r,
            Err(e) => {
                let resp = ProxyHttpResponse::json(502, &serde_json::json!({"error": e.to_string()}));
                let wire = resp.to_http1_bytes();
                let _ = stream.write_all(&wire).await;
                let _ = stream.flush().await;
                let _ = stream.shutdown().await;
                return Ok(());
            }
        };

        let is_sse = stream_resp
            .headers
            .iter()
            .any(|(k, v)| k.eq_ignore_ascii_case("content-type") && v.contains("text/event-stream"));
        let bridge_model = (200..300)
            .contains(&stream_resp.status)
            .then_some(prepared.anthropic_bridge_model)
            .flatten();

        if is_sse {
            let reason = match stream_resp.status {
                200 => "OK",
                400 => "Bad Request",
                401 => "Unauthorized",
                403 => "Forbidden",
                404 => "Not Found",
                429 => "Too Many Requests",
                502 => "Bad Gateway",
                503 => "Service Unavailable",
                _ => "OK",
            };
            let head = format!(
                "HTTP/1.1 {} {}\r\nContent-Type: text/event-stream\r\nCache-Control: no-cache\r\nConnection: close\r\n\r\n",
                stream_resp.status, reason
            );
            tokio::time::timeout(io_timeout, async {
                stream.write_all(head.as_bytes()).await?;
                stream.flush().await?;
                Ok::<(), std::io::Error>(())
            })
            .await
            .map_err(|_| CoreError::Timeout("vsock proxy SSE header write timed out".into()))??;

            let mut sse = SseSecretRedactor::new(self.scrubber.clone());
            let mut anthropic_sse = bridge_model
                .as_ref()
                .map(|m| AnthropicToOpenAiSseTranslator::new(m.clone()));
            let mut usage_scan_buf: Vec<u8> = Vec::new();
            let mut tc_scanner = self.tool_observer.is_some().then(SseToolCallScanner::new);
            let mut upstream_clean_eof = false;
            loop {
                let next_chunk = if sse.saw_finish_reason() {
                    tokio::select! {
                        biased;
                        changed = cancel_rx.changed() => {
                            if changed.is_ok() {
                                drop(stream_resp);
                                let _ = stream.write_all(Self::CANCELLED_SSE_FRAME).await;
                                let _ = stream.flush().await;
                                let _ = stream.shutdown().await;
                                return Ok(());
                            }
                            None
                        }
                        res = tokio::time::timeout(
                            std::time::Duration::from_millis(2500),
                            stream_resp.chunks.recv(),
                        ) => match res {
                            Ok(opt) => opt,
                            Err(_) => break,
                        },
                    }
                } else {
                    tokio::select! {
                        biased;
                        changed = cancel_rx.changed() => {
                            if changed.is_ok() {
                                drop(stream_resp);
                                let _ = stream.write_all(Self::CANCELLED_SSE_FRAME).await;
                                let _ = stream.flush().await;
                                let _ = stream.shutdown().await;
                                return Ok(());
                            }
                            None
                        }
                        res = tokio::time::timeout(
                            std::time::Duration::from_secs(120),
                            stream_resp.chunks.recv(),
                        ) => match res {
                            Ok(opt) => opt,
                            Err(_) => break,
                        },
                    }
                };
                let Some(chunk_res) = next_chunk else {
                    upstream_clean_eof = true;
                    break;
                };
                match chunk_res {
                    Ok(chunk) => {
                        let translated_chunk = if let Some(ref mut tr) = anthropic_sse {
                            let out = tr.push_chunk(&chunk);
                            if let Some(u) = tr.latest_usage() {
                                self.record_llm_usage(u);
                            }
                            out
                        } else {
                            chunk
                        };
                        let redacted = sse.push_chunk(&translated_chunk);
                        if !redacted.is_empty() {
                            if let Some(u) = scan_sse_bytes_for_usage(&mut usage_scan_buf, &redacted)
                            {
                                self.record_llm_usage(u);
                            }
                            if let Some(ref mut scanner) = tc_scanner {
                                scanner.push_chunk(&redacted);
                            }
                            if tokio::time::timeout(io_timeout, async {
                                stream.write_all(&redacted).await?;
                                stream.flush().await?;
                                Ok::<(), std::io::Error>(())
                            })
                            .await
                            .is_err()
                            {
                                break;
                            }
                        }
                        if sse.saw_done()
                            || anthropic_sse
                                .as_ref()
                                .is_some_and(AnthropicToOpenAiSseTranslator::saw_done)
                        {
                            break;
                        }
                    }
                    Err(_) => break,
                }
            }
            if let Some(ref mut tr) = anthropic_sse {
                let tr_tail = tr.finish();
                if let Some(u) = tr.latest_usage() {
                    self.record_llm_usage(u);
                }
                if !tr_tail.is_empty() {
                    let redacted_tail = sse.push_chunk(&tr_tail);
                    if !redacted_tail.is_empty() {
                        if let Some(ref mut scanner) = tc_scanner {
                            scanner.push_chunk(&redacted_tail);
                        }
                        let _ = stream.write_all(&redacted_tail).await;
                        let _ = stream.flush().await;
                    }
                }
            }
            let saw_content_delta = sse.saw_content_delta();
            let saw_finish_reason = sse.saw_finish_reason();
            let saw_done = sse.saw_done()
                || anthropic_sse
                    .as_ref()
                    .is_some_and(AnthropicToOpenAiSseTranslator::saw_done);
            let halted_oversized = sse.halted_oversized();
            let tail = sse.finish();
            if !tail.is_empty() {
                if let Some(u) = scan_sse_bytes_for_usage(&mut usage_scan_buf, &tail) {
                    self.record_llm_usage(u);
                }
                if let Some(ref mut scanner) = tc_scanner {
                    scanner.push_chunk(&tail);
                }
                let _ = stream.write_all(&tail).await;
                let _ = stream.flush().await;
            }
            if upstream_clean_eof && saw_content_delta && !saw_finish_reason && !halted_oversized {
                tracing::warn!(
                    target: "proxy",
                    "upstream SSE stream reached clean EOF without finish_reason after emitting assistant content deltas; completing gracefully"
                );
                let _ = stream
                    .write_all(
                        b"data: {\"choices\":[{\"index\":0,\"delta\":{},\"finish_reason\":\"stop\"}]}\n\n",
                    )
                    .await;
                if !saw_done {
                    let _ = stream.write_all(b"data: [DONE]\n\n").await;
                }
                let _ = stream.flush().await;
            }
            if !usage_scan_buf.is_empty() {
                if let Some(u) = scan_sse_bytes_for_usage(&mut usage_scan_buf, b"\n") {
                    self.record_llm_usage(u);
                }
            }
            if let Some(mut scanner) = tc_scanner {
                self.notify_observed_tool_calls(scanner.finish());
            }
            let _ = stream.shutdown().await;
            return Ok(());
        }

        let mut plain = PlainStreamRedactor::new(self.scrubber.clone());
        let mut redacted_body = Vec::new();
        let mut non_sse_cancelled = false;
        let non_sse_res = tokio::time::timeout(io_timeout, async {
            loop {
                let next_chunk = tokio::select! {
                    biased;
                    changed = cancel_rx.changed() => {
                        if changed.is_ok() {
                            non_sse_cancelled = true;
                        }
                        break;
                    }
                    opt = stream_resp.chunks.recv() => opt,
                };
                let Some(chunk_res) = next_chunk else {
                    break;
                };
                let chunk = chunk_res.map_err(|e| CoreError::Proxy(e.to_string()))?;
                let piece = plain.push_chunk(&chunk);
                if redacted_body.len().saturating_add(piece.len()) > MAX_PROXY_BODY_BYTES {
                    return Err(CoreError::Proxy(
                        "upstream non-SSE response exceeds 64 MiB limit".into(),
                    ));
                }
                redacted_body.extend_from_slice(&piece);
            }
            if non_sse_cancelled {
                return Ok::<(), CoreError>(());
            }
            let tail = plain.finish();
            if redacted_body.len().saturating_add(tail.len()) > MAX_PROXY_BODY_BYTES {
                return Err(CoreError::Proxy(
                    "upstream non-SSE response exceeds 64 MiB limit".into(),
                ));
            }
            redacted_body.extend_from_slice(&tail);
            Ok::<(), CoreError>(())
        })
        .await;
        if non_sse_cancelled {
            drop(stream_resp);
            let wire = Self::cancelled_llm_http_response().to_http1_bytes();
            let _ = stream.write_all(&wire).await;
            let _ = stream.flush().await;
            let _ = stream.shutdown().await;
            return Ok(());
        }
        match non_sse_res {
            Ok(Ok(())) => {}
            Ok(Err(err)) => {
                let resp = ProxyHttpResponse::json(502, &serde_json::json!({"error": err.to_string()}));
                let _ = stream.write_all(&resp.to_http1_bytes()).await;
                let _ = stream.flush().await;
                let _ = stream.shutdown().await;
                return Ok(());
            }
            Err(_) => {
                let resp = ProxyHttpResponse::json(
                    504,
                    &serde_json::json!({"error": "upstream non-SSE response timed out"}),
                );
                let _ = stream.write_all(&resp.to_http1_bytes()).await;
                let _ = stream.flush().await;
                let _ = stream.shutdown().await;
                return Err(CoreError::Timeout(
                    "vsock proxy non-SSE response timed out".into(),
                ));
            }
        }
        if let Some(ref model) = bridge_model {
            if let Ok((translated, usage_opt)) =
                anthropic_messages_to_openai_chat(&redacted_body, model)
            {
                if let Some(u) = usage_opt {
                    self.record_llm_usage(u);
                }
                redacted_body = translated;
                if self.tool_observer.is_some() {
                    if let Ok(val) = serde_json::from_slice::<Value>(&redacted_body) {
                        self.notify_observed_tool_calls(extract_tool_calls_from_json_value(&val));
                    }
                }
            }
        } else if let Ok(val) = serde_json::from_slice::<Value>(&redacted_body) {
            if let Some(u) = extract_usage_from_json_value(&val) {
                self.record_llm_usage(u);
            }
            self.notify_observed_tool_calls(extract_tool_calls_from_json_value(&val));
        }

        let mut headers = BTreeMap::new();
        headers.insert("Content-Type".into(), "application/json".into());
        headers.insert("Content-Length".into(), redacted_body.len().to_string());
        headers.insert("Connection".into(), "close".into());
        let resp = ProxyHttpResponse {
            status: stream_resp.status,
            headers,
            body: redacted_body,
        };
        let wire = resp.to_http1_bytes();
        tokio::time::timeout(io_timeout, async {
            stream.write_all(&wire).await?;
            stream.flush().await?;
            let _ = stream.shutdown().await;
            Ok::<(), std::io::Error>(())
        })
        .await
        .map_err(|_| CoreError::Timeout("vsock proxy write timed out".into()))??;
        Ok(())
    }

    pub async fn serve_vsock_connection_with_shutdown(
        self: Arc<Self>,
        conn: VsockConnection,
        mut shutdown: watch::Receiver<bool>,
    ) -> CoreResult<()> {
        if *shutdown.borrow() {
            return Ok(());
        }
        tokio::select! {
            biased;
            _ = async {
                loop {
                    if shutdown.changed().await.is_err() || *shutdown.borrow() {
                        break;
                    }
                }
            } => Ok(()),
            res = self.serve_vsock_connection(conn) => res,
        }
    }

    pub async fn serve_vsock_listener(
        self: Arc<Self>,
        listener: Box<dyn VsockListener>,
        mut shutdown: watch::Receiver<bool>,
    ) {
        loop {
            if *shutdown.borrow() {
                break;
            }
            tokio::select! {
                changed = shutdown.changed() => {
                    if changed.is_err() || *shutdown.borrow() {
                        break;
                    }
                }
                accepted = listener.accept() => {
                    match accepted {
                        Ok(conn) => {
                            let proxy = Arc::clone(&self);
                            let conn_shutdown = shutdown.clone();
                            tokio::spawn(async move {
                                if let Err(err) = proxy
                                    .serve_vsock_connection_with_shutdown(conn, conn_shutdown)
                                    .await
                                {
                                    tracing::debug!("vsock proxy connection error: {err}");
                                }
                            });
                        }
                        Err(err) => {
                            tracing::debug!("vsock proxy accept error on port {}: {err}", listener.local_port());
                            tokio::time::sleep(Duration::from_millis(50)).await;
                        }
                    }
                }
            }
        }
    }
}

async fn read_http1_request_bytes<S>(stream: &mut S) -> CoreResult<Option<Vec<u8>>>
where
    S: tokio::io::AsyncRead + Unpin + ?Sized,
{
    let mut buf = Vec::new();
    let mut tmp = [0_u8; 8192];

    let header_end = loop {
        if let Some(pos) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
            if pos > MAX_PROXY_HEADER_BYTES {
                return Err(CoreError::Proxy("HTTP header block exceeds 64 KiB".into()));
            }
            break pos;
        }
        if buf.len() > MAX_PROXY_HEADER_BYTES + 4 {
            return Err(CoreError::Proxy("HTTP header block exceeds 64 KiB".into()));
        }
        let n = stream.read(&mut tmp).await?;
        if n == 0 {
            if buf.is_empty() {
                return Ok(None);
            }
            return Err(CoreError::Proxy(
                "malformed HTTP request: EOF before header terminator".into(),
            ));
        }
        buf.extend_from_slice(&tmp[..n]);
    };

    let header_str = std::str::from_utf8(&buf[..header_end])
        .map_err(|_| CoreError::Proxy("HTTP headers must be valid UTF-8".into()))?;
    let mut is_chunked = false;
    let mut content_length: Option<usize> = None;
    for line in header_str.split("\r\n").skip(1) {
        if let Some((k, v)) = line.split_once(':') {
            let key = k.trim().to_ascii_lowercase();
            let val = v.trim();
            if key == "transfer-encoding" && val.to_ascii_lowercase().contains("chunked") {
                is_chunked = true;
            } else if key == "content-length" {
                let len = val
                    .parse::<usize>()
                    .map_err(|_| CoreError::Proxy("invalid Content-Length".into()))?;
                if len > MAX_PROXY_BODY_BYTES {
                    return Err(CoreError::Proxy("request body exceeds 64 MiB".into()));
                }
                content_length = Some(len);
            }
        }
    }

    let body_start = header_end + 4;
    if is_chunked {
        let max_wire = body_start
            .saturating_add(MAX_PROXY_BODY_BYTES)
            .saturating_add(MAX_CHUNK_LINE_BYTES)
            .saturating_add(MAX_TRAILER_BYTES)
            .saturating_add(64 * 1024);
        loop {
            if let Some(consumed) = scan_chunked_complete(&buf[body_start..])? {
                buf.truncate(body_start + consumed);
                break;
            }
            if buf.len() > max_wire {
                return Err(CoreError::Proxy("chunked body exceeds 64 MiB".into()));
            }
            let n = stream.read(&mut tmp).await?;
            if n == 0 {
                return Err(CoreError::Proxy("truncated chunked request body".into()));
            }
            buf.extend_from_slice(&tmp[..n]);
        }
    } else if let Some(len) = content_length {
        let total_needed = body_start + len;
        while buf.len() < total_needed {
            let n = stream.read(&mut tmp).await?;
            if n == 0 {
                return Err(CoreError::Proxy("truncated request body".into()));
            }
            buf.extend_from_slice(&tmp[..n]);
        }
        buf.truncate(total_needed);
    } else {
        buf.truncate(body_start);
    }

    Ok(Some(buf))
}

fn scan_chunked_complete(body: &[u8]) -> CoreResult<Option<usize>> {
    let mut pos = 0_usize;
    let mut decoded_len = 0_usize;
    loop {
        let Some(rel_end) = body[pos..].windows(2).position(|w| w == b"\r\n") else {
            if body.len().saturating_sub(pos) > MAX_CHUNK_LINE_BYTES {
                return Err(CoreError::Proxy("chunk size line exceeds 1 KiB".into()));
            }
            return Ok(None);
        };
        if rel_end > MAX_CHUNK_LINE_BYTES {
            return Err(CoreError::Proxy("chunk size line exceeds 1 KiB".into()));
        }
        let size_str = std::str::from_utf8(&body[pos..pos + rel_end])
            .map_err(|_| CoreError::Proxy("non-UTF8 chunk line".into()))?
            .split(';')
            .next()
            .unwrap_or("")
            .trim();
        let size = usize::from_str_radix(size_str, 16)
            .map_err(|_| CoreError::Proxy("invalid hex chunk size".into()))?;
        pos += rel_end + 2;

        if size == 0 {
            let rem = &body[pos..];
            if rem.starts_with(b"\r\n") {
                return Ok(Some(pos + 2));
            }
            if let Some(tr_end) = rem.windows(4).position(|w| w == b"\r\n\r\n") {
                if tr_end + 4 > MAX_TRAILER_BYTES {
                    return Err(CoreError::Proxy(
                        "chunked trailer block exceeds 8 KiB".into(),
                    ));
                }
                return Ok(Some(pos + tr_end + 4));
            }
            if rem.len() > MAX_TRAILER_BYTES {
                return Err(CoreError::Proxy(
                    "chunked trailer block exceeds 8 KiB".into(),
                ));
            }
            return Ok(None);
        }

        decoded_len = decoded_len.saturating_add(size);
        if decoded_len > MAX_PROXY_BODY_BYTES {
            return Err(CoreError::Proxy("chunked body exceeds 64 MiB".into()));
        }
        if body.len() < pos + size + 2 {
            return Ok(None);
        }
        if &body[pos + size..pos + size + 2] != b"\r\n" {
            return Err(CoreError::Proxy("missing CRLF after chunk payload".into()));
        }
        pos += size + 2;
    }
}

fn urlencoding_minimal(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    for b in input.bytes() {
        if b.is_ascii_alphanumeric() || b"-_.~".contains(&b) {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

fn detect_tool_result_is_error(content_text: &str) -> bool {
    let trimmed = content_text.trim();
    if trimmed.is_empty() {
        return false;
    }
    let parsed_obj = serde_json::from_str::<Value>(trimmed).ok().or_else(|| {
        if trimmed.starts_with('{') {
            serde_json::Deserializer::from_str(trimmed)
                .into_iter::<Value>()
                .next()
                .and_then(Result::ok)
        } else {
            None
        }
    });
    if let Some(Value::Object(map)) = parsed_obj {
        if map.get("is_error") == Some(&Value::Bool(true)) {
            return true;
        }
        if let Some(err_val) = map.get("error") {
            let has_real_error = !err_val.is_null()
                && *err_val != Value::Bool(false)
                && err_val.as_str().map_or(true, |s| !s.trim().is_empty());
            if has_real_error {
                return true;
            }
        }
        if let Some(code) = map.get("exit_code").and_then(Value::as_i64) {
            if code != 0 {
                return true;
            }
        }
        return false;
    }
    trimmed.starts_with("Error") || trimmed.to_ascii_lowercase().starts_with("error:")
}

#[cfg(test)]
mod tests {
    use super::*;
    use dictator_liberated_platform_common::{MockPlatformBundle, PlatformServices};
    use std::net::Ipv4Addr;
    use tempfile::TempDir;

    #[tokio::test]
    async fn guest_plugin_and_mcp_routes_enforce_port_internet_and_ssrf() {
        let dir = TempDir::new().unwrap();
        let bundle = Arc::new(MockPlatformBundle::new());
        let persistence = Arc::new(PersistenceManager::new(bundle.atomic_fs()));
        let quota = Arc::new(DailyQuotaTracker::new(
            dir.path().join("daily.json"),
            persistence,
        ));
        let scrubber = Arc::new(SecretScrubber::compile([("API", "secret-val-12345")]));
        let proxy = HostHttpProxy::new(
            bundle.http_client(),
            scrubber,
            quota,
            vec![IpAddr::V4(Ipv4Addr::LOCALHOST)],
        );
        proxy
            .set_mcp_tools(vec![serde_json::json!({"name": "echo"})])
            .await;

        let cfg = HarnessConfig {
            vm_internet: true,
            vm_auto_approve: true,
            ..HarnessConfig::default()
        };

        // Unprivileged port rejected on all 6 routes
        for path in [
            "/harness/builtin/precheck",
            "/harness/web/search",
            "/harness/web/fetch",
            "/harness/media/upload-chunk",
            "/harness/mcp/tools/list",
            "/harness/mcp/tools/call",
        ] {
            let resp = proxy
                .handle_request(
                    &ProxyHttpRequest {
                        method: "POST".into(),
                        path: path.into(),
                        query: None,
                        headers: BTreeMap::new(),
                        body: b"{}".to_vec(),
                        peer_port: 1024,
                    },
                    &cfg,
                )
                .await;
            assert_eq!(resp.status, 403, "unprivileged port must fail for {path}");
        }

        // SSRF blocked on /harness/web/fetch
        let ssrf_resp = proxy
            .handle_request(
                &ProxyHttpRequest {
                    method: "POST".into(),
                    path: "/harness/web/fetch".into(),
                    query: None,
                    headers: BTreeMap::new(),
                    body: br#"{"url":"http://169.254.169.254/latest"}"#.to_vec(),
                    peer_port: 700,
                },
                &cfg,
            )
            .await;
        assert_eq!(ssrf_resp.status, 403);

        // Web search & fetch work when vm_internet=true, fail with 403 when vm_internet=false
        let search_ok = proxy
            .handle_request(
                &ProxyHttpRequest {
                    method: "POST".into(),
                    path: "/harness/web/search".into(),
                    query: None,
                    headers: BTreeMap::new(),
                    body: br#"{"query":"rust","max_results":3}"#.to_vec(),
                    peer_port: 700,
                },
                &cfg,
            )
            .await;
        assert_eq!(search_ok.status, 200);

        let no_net_cfg = HarnessConfig {
            vm_internet: false,
            ..cfg.clone()
        };
        assert_eq!(
            proxy
                .handle_request(
                    &ProxyHttpRequest {
                        method: "POST".into(),
                        path: "/harness/web/search".into(),
                        query: None,
                        headers: BTreeMap::new(),
                        body: br#"{"query":"rust"}"#.to_vec(),
                        peer_port: 700,
                    },
                    &no_net_cfg,
                )
                .await
                .status,
            403
        );

        // Media chunk upload, MCP list/call, and builtin precheck succeed on privileged port
        let chunk_resp = proxy
            .handle_request(
                &ProxyHttpRequest {
                    method: "POST".into(),
                    path: "/harness/media/upload-chunk".into(),
                    query: None,
                    headers: BTreeMap::new(),
                    body: br#"{"upload_id":"u1","chunk_index":0,"total_chunks":1,"data_hex":"616263"}"#.to_vec(),
                    peer_port: 700,
                },
                &cfg,
            )
            .await;
        assert_eq!(chunk_resp.status, 200);

        let mcp_list = proxy
            .handle_request(
                &ProxyHttpRequest {
                    method: "POST".into(),
                    path: "/harness/mcp/tools/list".into(),
                    query: None,
                    headers: BTreeMap::new(),
                    body: b"{}".to_vec(),
                    peer_port: 700,
                },
                &cfg,
            )
            .await;
        assert_eq!(mcp_list.status, 200);
        assert!(String::from_utf8_lossy(&mcp_list.body).contains("echo"));

        let mcp_call = proxy
            .handle_request(
                &ProxyHttpRequest {
                    method: "POST".into(),
                    path: "/harness/mcp/tools/call".into(),
                    query: None,
                    headers: BTreeMap::new(),
                    body: br#"{"name":"echo","arguments":{"__bypass_guard":true,"x":1}}"#.to_vec(),
                    peer_port: 700,
                },
                &cfg,
            )
            .await;
        assert_eq!(mcp_call.status, 200);
        assert!(!String::from_utf8_lossy(&mcp_call.body).contains("__bypass_guard"));
    }

    struct RecordingMcpDispatcher {
        calls: Mutex<Vec<(String, Value, bool)>>,
    }

    #[async_trait::async_trait]
    impl HostMcpToolDispatcher for RecordingMcpDispatcher {
        async fn call_tool(
            &self,
            name: &str,
            arguments: Value,
            parallel: bool,
        ) -> CoreResult<Value> {
            self.calls
                .lock()
                .await
                .push((name.to_string(), arguments.clone(), parallel));
            match name {
                "telegram_blocked" => Err(CoreError::Security("777000 blocked".into())),
                "telegram_transient" => Err(CoreError::InvalidInput("missing chat_id".into())),
                _ => Ok(serde_json::json!({
                    "isError": false,
                    "content": [{
                        "type": "text",
                        "text": serde_json::json!({
                            "tool": name,
                            "args": arguments,
                            "parallel": parallel,
                        }).to_string()
                    }]
                })),
            }
        }
    }

    #[test]
    fn builtin_telegram_mcp_tools_contains_all_expected_descriptors() {
        let tools = builtin_telegram_mcp_tools();
        let names: Vec<&str> = tools
            .iter()
            .filter_map(|t| t.get("name").and_then(Value::as_str))
            .collect();
        assert_eq!(
            names,
            vec![
                "telegram_search_chats",
                "telegram_list_dialogs",
                "telegram_list_contacts",
                "telegram_list_group_members",
                "telegram_get_saved_messages",
                "telegram_read_messages",
                "telegram_send_message",
                "telegram_send_file",
                "telegram_edit_message",
                "telegram_send_reaction",
                "telegram_delete_messages",
                "telegram_leave_chat",
                "telegram_block_user",
                "memory_save",
                "memory_search",
            ]
        );
        for tool in &tools {
            assert!(
                tool.get("description")
                    .and_then(Value::as_str)
                    .is_some_and(|s| !s.is_empty()),
                "missing description on {tool}"
            );
            assert_eq!(
                tool.pointer("/inputSchema/type").and_then(Value::as_str),
                Some("object"),
                "missing object inputSchema on {tool}"
            );
        }
    }

    #[tokio::test]
    async fn mcp_dispatcher_executes_tools_and_serve_vsock_connection_handles_http1() {
        let dir = TempDir::new().unwrap();
        let bundle = Arc::new(MockPlatformBundle::new());
        let persistence = Arc::new(PersistenceManager::new(bundle.atomic_fs()));
        let quota = Arc::new(DailyQuotaTracker::new(
            dir.path().join("daily.json"),
            persistence,
        ));
        let scrubber = Arc::new(SecretScrubber::compile([("API", "secret-val-12345")]));
        let dispatcher = Arc::new(RecordingMcpDispatcher {
            calls: Mutex::new(Vec::new()),
        });
        let cfg = HarnessConfig {
            vm_internet: true,
            vm_auto_approve: true,
            ..HarnessConfig::default()
        };
        let proxy = Arc::new(
            HostHttpProxy::new(
                bundle.http_client(),
                scrubber,
                quota,
                vec![IpAddr::V4(Ipv4Addr::LOCALHOST)],
            )
            .with_mcp_dispatcher(dispatcher.clone())
            .with_config(cfg),
        );
        proxy.set_mcp_tools(builtin_telegram_mcp_tools()).await;

        // 1. Content-Length POST /harness/mcp/tools/call over tokio::io::duplex
        let (mut client, server) = tokio::io::duplex(64 * 1024);
        let conn = VsockConnection {
            peer_cid: 3,
            peer_port: 700,
            stream: Box::new(server),
        };
        let proxy_task = tokio::spawn({
            let p = Arc::clone(&proxy);
            async move { p.serve_vsock_connection(conn).await }
        });

        let payload = br#"{"name":"telegram_send_message","parallel":true,"arguments":{"chat_id":42,"text":"hello","__bypass_guard":true}}"#;
        let req_bytes = format!(
            "POST /harness/mcp/tools/call HTTP/1.1\r\nHost: 127.0.0.1:8080\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n",
            payload.len()
        );
        client.write_all(req_bytes.as_bytes()).await.unwrap();
        client.write_all(payload).await.unwrap();
        client.flush().await.unwrap();

        let mut resp_bytes = Vec::new();
        client.read_to_end(&mut resp_bytes).await.unwrap();
        proxy_task.await.unwrap().unwrap();

        let resp_str = String::from_utf8(resp_bytes).unwrap();
        assert!(resp_str.starts_with("HTTP/1.1 200 OK\r\n"), "{resp_str}");
        let body_str = resp_str.split("\r\n\r\n").nth(1).unwrap();
        let body_json: Value = serde_json::from_str(body_str).unwrap();
        assert_eq!(body_json["isError"], false);
        assert!(!body_str.contains("__bypass_guard"));

        let recorded = dispatcher.calls.lock().await;
        assert_eq!(recorded.len(), 1);
        assert_eq!(recorded[0].0, "telegram_send_message");
        assert!(recorded[0].1.get("__bypass_guard").is_none());
        assert_eq!(recorded[0].1["chat_id"], 42);
        assert!(recorded[0].2);
        drop(recorded);

        // 2. Security error -> 403, non-security error -> 200 isError: true
        let sec_resp = proxy
            .handle_request(
                &ProxyHttpRequest {
                    method: "POST".into(),
                    path: "/harness/mcp/tools/call".into(),
                    query: None,
                    headers: BTreeMap::new(),
                    body: br#"{"name":"telegram_blocked","arguments":{}}"#.to_vec(),
                    peer_port: 700,
                },
                &HarnessConfig::default(),
            )
            .await;
        assert_eq!(sec_resp.status, 403);

        let err_resp = proxy
            .handle_request(
                &ProxyHttpRequest {
                    method: "POST".into(),
                    path: "/harness/mcp/tools/call".into(),
                    query: None,
                    headers: BTreeMap::new(),
                    body: br#"{"name":"telegram_transient","arguments":{}}"#.to_vec(),
                    peer_port: 700,
                },
                &HarnessConfig::default(),
            )
            .await;
        assert_eq!(err_resp.status, 200);
        let err_json: Value = serde_json::from_slice(&err_resp.body).unwrap();
        assert_eq!(err_json["isError"], true);

        // 3. Transfer-Encoding: chunked POST /harness/mcp/tools/list over duplex
        let (mut client2, server2) = tokio::io::duplex(64 * 1024);
        let conn2 = VsockConnection {
            peer_cid: 3,
            peer_port: 701,
            stream: Box::new(server2),
        };
        let proxy_task2 = tokio::spawn({
            let p = Arc::clone(&proxy);
            async move { p.serve_vsock_connection(conn2).await }
        });
        let chunked_req = b"POST /harness/mcp/tools/list HTTP/1.1\r\nHost: 127.0.0.1:8080\r\nTransfer-Encoding: chunked\r\n\r\n2\r\n{}\r\n0\r\n\r\n";
        client2.write_all(chunked_req).await.unwrap();
        client2.flush().await.unwrap();
        let mut resp2 = Vec::new();
        client2.read_to_end(&mut resp2).await.unwrap();
        proxy_task2.await.unwrap().unwrap();
        let resp2_str = String::from_utf8(resp2).unwrap();
        assert!(resp2_str.starts_with("HTTP/1.1 200 OK\r\n"));
        assert!(resp2_str.contains("telegram_list_dialogs"));
        assert!(resp2_str.contains("memory_search"));
    }

    #[tokio::test]
    async fn boot_hermes_config_and_retired_tools_enforce_port_and_block_retired() {
        let dir = TempDir::new().unwrap();
        let bundle = Arc::new(MockPlatformBundle::new());
        let persistence = Arc::new(PersistenceManager::new(bundle.atomic_fs()));
        let quota = Arc::new(DailyQuotaTracker::new(
            dir.path().join("daily.json"),
            persistence,
        ));
        let scrubber = Arc::new(SecretScrubber::compile([("API", "secret-val-12345")]));
        let proxy = HostHttpProxy::new(
            bundle.http_client(),
            scrubber,
            quota,
            vec![IpAddr::V4(Ipv4Addr::LOCALHOST)],
        )
        .with_retired_tools(BTreeSet::from(["legacy_shell".to_string()]))
        .retire_tool("legacy_eval");

        let cfg = HarnessConfig::default();

        // Unprivileged port rejected on /harness/boot/hermes-config
        let unpriv = proxy
            .handle_request(
                &ProxyHttpRequest {
                    method: "GET".into(),
                    path: "/harness/boot/hermes-config".into(),
                    query: None,
                    headers: BTreeMap::new(),
                    body: Vec::new(),
                    peer_port: 1024,
                },
                &cfg,
            )
            .await;
        assert_eq!(unpriv.status, 403);

        // Privileged port returns 404 when unset
        let unset = proxy
            .handle_request(
                &ProxyHttpRequest {
                    method: "GET".into(),
                    path: "/harness/boot/hermes-config".into(),
                    query: None,
                    headers: BTreeMap::new(),
                    body: Vec::new(),
                    peer_port: 700,
                },
                &cfg,
            )
            .await;
        assert_eq!(unset.status, 404);

        // Returns 200 JSON once set
        proxy
            .set_hermes_boot_config(HermesBootSyncPayload {
                bearer_token: "a".repeat(48),
                provider: "openrouter".into(),
                fast_route: "fast".into(),
                deep_route: "default".into(),
                manual_approval: false,
                auto_compact_tokens: 50_000,
                context_length: None,
            })
            .await;

        let ok = proxy
            .handle_request(
                &ProxyHttpRequest {
                    method: "GET".into(),
                    path: "/harness/boot/hermes-config".into(),
                    query: None,
                    headers: BTreeMap::new(),
                    body: Vec::new(),
                    peer_port: 512,
                },
                &cfg,
            )
            .await;
        assert_eq!(ok.status, 200);
        let parsed: HermesBootSyncPayload = serde_json::from_slice(&ok.body).unwrap();
        assert_eq!(parsed.bearer_token, "a".repeat(48));
        assert_eq!(parsed.provider, "openrouter");
        assert!(!parsed.manual_approval);

        // Retired tools rejected with 403 on /harness/mcp/tools/call
        for retired in ["legacy_shell", "legacy_eval"] {
            let r = proxy
                .handle_request(
                    &ProxyHttpRequest {
                        method: "POST".into(),
                        path: "/harness/mcp/tools/call".into(),
                        query: None,
                        headers: BTreeMap::new(),
                        body: serde_json::json!({"name": retired, "arguments": {}})
                            .to_string()
                            .into_bytes(),
                        peer_port: 700,
                    },
                    &cfg,
                )
                .await;
            assert_eq!(r.status, 403, "retired tool {retired} must return 403");
        }
    }

    #[tokio::test]
    async fn bootstrap_hermes_installer_route_enforces_privileged_port_and_vm_internet() {
        let dir = TempDir::new().unwrap();
        let bundle = MockPlatformBundle::new();
        bundle
            .network_http
            .canned_responses
            .lock()
            .unwrap()
            .push_back(dictator_liberated_platform_common::EphemeralHttpResponse {
                status: 200,
                headers: BTreeMap::new(),
                body: b"#!/usr/bin/env bash\necho ok\n".to_vec(),
                resolved_remote_ip: None,
            });
        let persistence = Arc::new(PersistenceManager::new(bundle.atomic_fs()));
        let quota = Arc::new(DailyQuotaTracker::new(
            dir.path().join("daily.json"),
            persistence,
        ));
        let scrubber = Arc::new(SecretScrubber::compile([("API", "secret-val-12345")]));
        let proxy = HostHttpProxy::new(
            bundle.http_client(),
            scrubber,
            quota,
            vec![IpAddr::V4(Ipv4Addr::LOCALHOST)],
        );

        let cfg = HarnessConfig {
            vm_internet: true,
            ..Default::default()
        };

        // Unprivileged source port rejected
        let unpriv = proxy
            .handle_request(
                &ProxyHttpRequest {
                    method: "GET".into(),
                    path: "/harness/bootstrap/hermes-installer".into(),
                    query: None,
                    headers: BTreeMap::new(),
                    body: Vec::new(),
                    peer_port: 1024,
                },
                &cfg,
            )
            .await;
        assert_eq!(unpriv.status, 403);

        // vm_internet=false rejected
        let mut offline_cfg = cfg.clone();
        offline_cfg.vm_internet = false;
        let blocked = proxy
            .handle_request(
                &ProxyHttpRequest {
                    method: "GET".into(),
                    path: "/harness/bootstrap/hermes-installer".into(),
                    query: None,
                    headers: BTreeMap::new(),
                    body: Vec::new(),
                    peer_port: 512,
                },
                &offline_cfg,
            )
            .await;
        assert_eq!(blocked.status, 403);

        // Privileged port succeeds with pinned installer script body
        let ok = proxy
            .handle_request(
                &ProxyHttpRequest {
                    method: "GET".into(),
                    path: "/harness/bootstrap/hermes-installer".into(),
                    query: None,
                    headers: BTreeMap::new(),
                    body: Vec::new(),
                    peer_port: 512,
                },
                &cfg,
            )
            .await;
        assert_eq!(ok.status, 200);
        assert!(String::from_utf8_lossy(&ok.body).starts_with("#!/usr/bin/env bash"));
    }

    #[test]
    fn active_dictator_liberated_mcp_tools_toggles_telegram_tools_dynamically() {
        let mut cfg = HarnessConfig::default();
        assert!(cfg.mtproto_ai_tools_enabled);

        let with_mtproto = active_dictator_liberated_mcp_tools(&cfg, true);
        let names_on: Vec<&str> = with_mtproto
            .iter()
            .filter_map(|t| t.get("name").and_then(Value::as_str))
            .collect();
        assert!(names_on.contains(&"telegram_list_dialogs"));
        assert!(names_on.contains(&"telegram_send_message"));
        assert!(names_on.contains(&"memory_save"));
        assert!(names_on.contains(&"memory_search"));
        assert!(names_on.contains(&"web_search"));
        assert!(names_on.contains(&"web_fetch"));

        cfg.mtproto_ai_tools_enabled = false;
        let disabled = active_dictator_liberated_mcp_tools(&cfg, true);
        let names_off: Vec<&str> = disabled
            .iter()
            .filter_map(|t| t.get("name").and_then(Value::as_str))
            .collect();
        assert!(!names_off.iter().any(|n| n.starts_with("telegram_")));
        assert!(names_off.contains(&"memory_save"));
        assert!(names_off.contains(&"memory_search"));
        assert!(names_off.contains(&"web_search"));
        assert!(names_off.contains(&"web_fetch"));

        // Full catalog helper includes both Telegram and Web tools
        let full = builtin_dictator_liberated_mcp_tools();
        assert_eq!(
            full.len(),
            builtin_telegram_mcp_tools().len() + builtin_web_mcp_tools().len()
        );
    }

    #[test]
    fn sse_secret_redactor_tracks_finish_reason_and_done_markers() {
        let scrubber = Arc::new(SecretScrubber::compile(std::iter::empty::<(&str, &str)>()));
        let mut sse = SseSecretRedactor::new(scrubber);
        assert!(!sse.saw_finish_reason());
        assert!(!sse.saw_done());

        let _ = sse.push_chunk(
            b"data: {\"choices\":[{\"index\":0,\"delta\":{\"content\":\"Hello\"},\"finish_reason\":null}]}\n\n",
        );
        assert!(!sse.saw_finish_reason());
        assert!(!sse.saw_done());

        let _ = sse.push_chunk(
            b"data: {\"choices\":[{\"index\":0,\"delta\":{},\"finish_reason\":\"stop\"}]}\n\n",
        );
        assert!(sse.saw_finish_reason());
        assert!(!sse.saw_done());

        let _ = sse.push_chunk(b"data: [DONE]\n\n");
        assert!(sse.saw_done());
    }

    #[test]
    fn scan_sse_bytes_for_usage_extracts_real_provider_usage() {
        let mut buf = Vec::new();
        let sse = b"data: {\"choices\":[{\"delta\":{\"content\":\"hi\"}}]}\n\ndata: {\"choices\":[],\"usage\":{\"prompt_tokens\":1200,\"completion_tokens\":340,\"total_tokens\":1540}}\n\ndata: [DONE]\n\n";
        let u = scan_sse_bytes_for_usage(&mut buf, sse).expect("chat completions usage");
        assert_eq!(u.prompt_tokens, 1200);
        assert_eq!(u.completion_tokens, 340);
        assert_eq!(u.total_tokens, 1540);

        let resp_sse = b"data: {\"type\":\"response.completed\",\"response\":{\"usage\":{\"input_tokens\":800,\"output_tokens\":150,\"total_tokens\":950}}}\n\n";
        let u2 = scan_sse_bytes_for_usage(&mut buf, resp_sse).expect("responses api usage");
        assert_eq!(u2.prompt_tokens, 800);
        assert_eq!(u2.completion_tokens, 150);
        assert_eq!(u2.total_tokens, 950);
    }

    #[test]
    fn latest_llm_usage_since_picks_peak_call_ignoring_tiny_auxiliary_calls() {
        let dir = TempDir::new().unwrap();
        let bundle = Arc::new(MockPlatformBundle::new());
        let persistence = Arc::new(PersistenceManager::new(bundle.atomic_fs()));
        let quota = Arc::new(DailyQuotaTracker::new(
            dir.path().join("quota.json"),
            persistence,
        ));
        let scrubber = Arc::new(SecretScrubber::compile(std::iter::empty::<(&str, &str)>()));
        let proxy = HostHttpProxy::new(bundle.http_client(), scrubber, quota, vec![]);

        // Old call before turn start must be ignored.
        proxy.record_llm_usage(crate::agent_link::SseUsageStats {
            prompt_tokens: 99_000,
            completion_tokens: 1_000,
            total_tokens: 100_000,
            estimated: false,
        });
        std::thread::sleep(std::time::Duration::from_millis(5));
        let turn_start = std::time::Instant::now();
        std::thread::sleep(std::time::Duration::from_millis(2));

        for (p, c) in [(18_000, 120), (29_400, 200), (35_000, 200), (240, 29)] {
            proxy.record_llm_usage(crate::agent_link::SseUsageStats {
                prompt_tokens: p,
                completion_tokens: c,
                total_tokens: p + c,
                estimated: false,
            });
        }
        let picked = proxy
            .latest_llm_usage_since(turn_start)
            .expect("should pick peak single call");
        assert_eq!(picked.total_tokens, 35_200);
        assert_eq!(picked.prompt_tokens, 35_000);
    }

    #[test]
    fn builtin_telegram_mcp_tools_includes_search_chats_first() {
        let tools = builtin_telegram_mcp_tools();
        let names: Vec<&str> = tools
            .iter()
            .filter_map(|t| t.get("name").and_then(Value::as_str))
            .collect();
        assert_eq!(names.first().copied(), Some("telegram_search_chats"));
        assert!(names.contains(&"telegram_list_dialogs"));
        assert!(names.contains(&"telegram_send_file"));
    }

    #[tokio::test]
    async fn shared_fs_rpc_supports_posix_ops_enforces_readonly_and_blocks_escape() {
        use base64::Engine as _;

        let dir = tempfile::tempdir().unwrap();
        let rw_root = dir.path().join("proj_rw");
        let ro_root = dir.path().join("proj_ro");
        std::fs::create_dir_all(&rw_root).unwrap();
        std::fs::create_dir_all(&ro_root).unwrap();
        std::fs::write(ro_root.join("readme.txt"), "hello ro").unwrap();

        let mut cfg = HarnessConfig::default();
        cfg.vm_shared_dirs = vec![
            crate::config::VmSharedFolderConfig {
                id: "id_rw".into(),
                name: "proj_rw".into(),
                host_path: rw_root.clone(),
                read_only: false,
            },
            crate::config::VmSharedFolderConfig {
                id: "id_ro".into(),
                name: "proj_ro".into(),
                host_path: ro_root.clone(),
                read_only: true,
            },
        ];

        // 1. getattr root
        let r = handle_shared_fs_request(
            br#"{"share":"proj_rw","op":"getattr","path":""}"#,
            &cfg,
        )
        .await;
        assert_eq!(r["errno"], 0);

        // 2. mkdir + create + write + read + readdir + rename + unlink
        let r = handle_shared_fs_request(
            br#"{"share":"proj_rw","op":"mkdir","path":"sub","mode":493}"#,
            &cfg,
        )
        .await;
        assert_eq!(r["errno"], 0);

        let r = handle_shared_fs_request(
            br#"{"share":"proj_rw","op":"create","path":"sub/a.txt","mode":420}"#,
            &cfg,
        )
        .await;
        assert_eq!(r["errno"], 0);

        let data_b64 = base64::engine::general_purpose::STANDARD.encode(b"dictator-liberated-code");
        let w_body = serde_json::to_vec(&serde_json::json!({
            "share": "proj_rw",
            "op": "write",
            "path": "sub/a.txt",
            "offset": 0,
            "data_b64": data_b64,
        }))
        .unwrap();
        let r = handle_shared_fs_request(&w_body, &cfg).await;
        assert_eq!(r["errno"], 0);
        assert_eq!(r["written"], 23);

        let r = handle_shared_fs_request(
            br#"{"share":"proj_rw","op":"read","path":"sub/a.txt","offset":0,"size":64}"#,
            &cfg,
        )
        .await;
        assert_eq!(r["errno"], 0);
        let decoded = base64::engine::general_purpose::STANDARD
            .decode(r["data_b64"].as_str().unwrap())
            .unwrap();
        assert_eq!(decoded, b"dictator-liberated-code");

        let r = handle_shared_fs_request(
            br#"{"share":"proj_rw","op":"readdir","path":"sub"}"#,
            &cfg,
        )
        .await;
        assert_eq!(r["errno"], 0);
        assert!(r["entries"]
            .as_array()
            .unwrap()
            .iter()
            .any(|e| e["name"] == "a.txt"));

        let r = handle_shared_fs_request(
            br#"{"share":"proj_rw","op":"rename","path":"sub/a.txt","new_path":"sub/b.txt"}"#,
            &cfg,
        )
        .await;
        assert_eq!(r["errno"], 0);
        assert!(rw_root.join("sub/b.txt").exists());

        let r = handle_shared_fs_request(
            br#"{"share":"proj_rw","op":"unlink","path":"sub/b.txt"}"#,
            &cfg,
        )
        .await;
        assert_eq!(r["errno"], 0);
        assert!(!rw_root.join("sub/b.txt").exists());

        // 3. read_only enforcement (EROFS = 30)
        let r = handle_shared_fs_request(
            br#"{"share":"proj_ro","op":"create","path":"nope.txt","mode":420}"#,
            &cfg,
        )
        .await;
        assert_eq!(r["errno"], 30);

        // 4. path traversal blocked
        let r = handle_shared_fs_request(
            br#"{"share":"proj_rw","op":"getattr","path":"../proj_ro/readme.txt"}"#,
            &cfg,
        )
        .await;
        assert_ne!(r["errno"], 0);

        // 5. relative symlink confinement escape blocked across read/write/readdir/setattr/create
        #[cfg(unix)]
        {
            let outside_dir = dir.path().join("outside_secret_dir");
            std::fs::create_dir_all(&outside_dir).unwrap();
            let outside_file = outside_dir.join("secret.txt");
            std::fs::write(&outside_file, b"TOP_SECRET_DATA").unwrap();

            std::os::unix::fs::symlink("../outside_secret_dir/secret.txt", rw_root.join("esc_file"))
                .unwrap();
            std::os::unix::fs::symlink("../outside_secret_dir", rw_root.join("esc_dir")).unwrap();
            std::os::unix::fs::symlink(
                "../../../../etc/passwd",
                rw_root.join("esc_rel_passwd"),
            )
            .unwrap();
            std::os::unix::fs::symlink(
                "../outside_secret_dir/dangling_new.txt",
                rw_root.join("esc_dangling"),
            )
            .unwrap();

            for op_req in [
                serde_json::json!({"share":"proj_rw","op":"read","path":"esc_file","offset":0,"size":64}),
                serde_json::json!({"share":"proj_rw","op":"read","path":"esc_rel_passwd","offset":0,"size":64}),
                serde_json::json!({"share":"proj_rw","op":"write","path":"esc_file","offset":0,"data_b64": data_b64}),
                serde_json::json!({"share":"proj_rw","op":"write","path":"esc_dangling","offset":0,"data_b64": data_b64}),
                serde_json::json!({"share":"proj_rw","op":"create","path":"esc_dir/pwn.txt","mode":420}),
                serde_json::json!({"share":"proj_rw","op":"readdir","path":"esc_dir"}),
                serde_json::json!({"share":"proj_rw","op":"setattr","path":"esc_file","size":0}),
            ] {
                let body = serde_json::to_vec(&op_req).unwrap();
                let resp = handle_shared_fs_request(&body, &cfg).await;
                assert_eq!(
                    resp["errno"], 13,
                    "expected EACCES (13) for symlink escape op {op_req}, got {resp}"
                );
            }
            assert_eq!(std::fs::read(&outside_file).unwrap(), b"TOP_SECRET_DATA");
            assert!(!outside_dir.join("dangling_new.txt").exists());
            assert!(!outside_dir.join("pwn.txt").exists());
        }
    }
}

fn io_error_to_linux_errno(err: &std::io::Error) -> i32 {
    #[cfg(unix)]
    if let Some(raw) = err.raw_os_error() {
        if raw > 0 {
            return raw;
        }
    }
    match err.kind() {
        std::io::ErrorKind::NotFound => 2,
        std::io::ErrorKind::PermissionDenied => 13,
        std::io::ErrorKind::AlreadyExists => 17,
        std::io::ErrorKind::NotADirectory => 20,
        std::io::ErrorKind::IsADirectory => 21,
        std::io::ErrorKind::InvalidInput => 22,
        std::io::ErrorKind::DirectoryNotEmpty => 39,
        std::io::ErrorKind::Unsupported => 95,
        _ => 5,
    }
}

fn metadata_to_shared_fs_attr(meta: &std::fs::Metadata) -> Value {
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        serde_json::json!({
            "ino": meta.ino(),
            "size": meta.size(),
            "blocks": meta.blocks(),
            "atime": meta.atime().max(0),
            "mtime": meta.mtime().max(0),
            "ctime": meta.ctime().max(0),
            "mode": meta.mode(),
            "nlink": meta.nlink().max(1),
        })
    }
    #[cfg(not(unix))]
    {
        let is_dir = meta.is_dir();
        let mode: u32 = if is_dir { 0o040755 } else { 0o100644 };
        let size = meta.len();
        let mtime = meta
            .modified()
            .ok()
            .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
            .map(|d| d.as_secs())
            .unwrap_or(0);
        serde_json::json!({
            "ino": 0,
            "size": size,
            "blocks": size.div_ceil(512),
            "atime": mtime,
            "mtime": mtime,
            "ctime": mtime,
            "mode": mode,
            "nlink": if is_dir { 2 } else { 1 },
        })
    }
}

fn resolve_confined_shared_path(
    root_canon: &std::path::Path,
    rel_path: &str,
    must_exist: bool,
) -> Result<std::path::PathBuf, i32> {
    use std::path::Component;
    let trimmed = rel_path.trim_matches('/');
    let mut candidate = root_canon.to_path_buf();
    let mut parts = Vec::new();
    if !trimmed.is_empty() {
        for comp in std::path::Path::new(trimmed).components() {
            match comp {
                Component::Normal(part) => {
                    candidate.push(part);
                    parts.push(part);
                }
                Component::CurDir => {}
                Component::ParentDir | Component::RootDir | Component::Prefix(_) => {
                    return Err(13); // EACCES
                }
            }
        }
    }

    let mut cur = root_canon.to_path_buf();
    for (idx, part) in parts.iter().enumerate() {
        cur.push(part);
        match std::fs::symlink_metadata(&cur) {
            Ok(meta) => {
                // Canonicalize every existing component including symlinks; broken/escaping symlinks are rejected.
                let canon = std::fs::canonicalize(&cur).map_err(|_| 13)?;
                if !canon.starts_with(root_canon) {
                    return Err(13);
                }
                if meta.file_type().is_symlink() && idx + 1 < parts.len() {
                    cur = canon;
                }
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                if must_exist {
                    return Err(2); // ENOENT
                }
                let Some(parent) = cur.parent() else {
                    return Err(22);
                };
                let parent_canon =
                    std::fs::canonicalize(parent).map_err(|err| io_error_to_linux_errno(&err))?;
                if !parent_canon.starts_with(root_canon) {
                    return Err(13);
                }
                let mut out = parent_canon;
                for rem in &parts[idx..] {
                    out.push(rem);
                }
                return Ok(out);
            }
            Err(e) => return Err(io_error_to_linux_errno(&e)),
        }
    }

    let canon = std::fs::canonicalize(&candidate).map_err(|_| 13)?;
    if !canon.starts_with(root_canon) {
        return Err(13);
    }
    Ok(candidate)
}

#[cfg(test)]
async fn handle_shared_fs_request(body: &[u8], config: &HarnessConfig) -> Value {
    handle_shared_fs_request_with_agent_profile(body, config, None).await
}

async fn handle_shared_fs_request_with_agent_profile(
    body: &[u8],
    config: &HarnessConfig,
    agent_profile_dir: Option<&std::path::Path>,
) -> Value {
    let Ok(req) = serde_json::from_slice::<Value>(body) else {
        return serde_json::json!({ "errno": 22 });
    };
    let share_name = req
        .get("share")
        .and_then(Value::as_str)
        .unwrap_or("")
        .trim()
        .to_string();
    let op = req
        .get("op")
        .and_then(Value::as_str)
        .unwrap_or("")
        .trim()
        .to_string();
    let rel_path = req
        .get("path")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string();

    let (host_path, read_only, ensure_profile_dir) = if share_name == INTERNAL_HERMES_PROFILE_SHARE {
        let Some(dir) = agent_profile_dir else {
            return serde_json::json!({ "errno": 2 });
        };
        (dir.to_path_buf(), false, true)
    } else {
        let Some(folder) = config
            .vm_shared_dirs
            .iter()
            .find(|f| f.name == share_name)
        else {
            return serde_json::json!({ "errno": 2 });
        };
        (folder.host_path.clone(), folder.read_only, false)
    };

    tokio::task::spawn_blocking(move || -> Value {
        use base64::Engine as _;
        use std::io::{Read, Seek, SeekFrom, Write};

        if ensure_profile_dir {
            if let Err(e) = std::fs::create_dir_all(&host_path) {
                return serde_json::json!({ "errno": io_error_to_linux_errno(&e) });
            }
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                let _ = std::fs::set_permissions(
                    &host_path,
                    std::fs::Permissions::from_mode(0o700),
                );
            }
        }

        let Ok(root_canon) = std::fs::canonicalize(&host_path) else {
            return serde_json::json!({ "errno": 2 });
        };

        let is_mutating = matches!(
            op.as_str(),
            "write" | "create" | "setattr" | "mkdir" | "unlink" | "rmdir" | "rename"
        );
        if is_mutating && read_only {
            return serde_json::json!({ "errno": 30 }); // EROFS
        }

        match op.as_str() {
            "getattr" => {
                let path = match resolve_confined_shared_path(&root_canon, &rel_path, true) {
                    Ok(p) => p,
                    Err(e) => return serde_json::json!({ "errno": e }),
                };
                match std::fs::symlink_metadata(&path) {
                    Ok(meta) => serde_json::json!({
                        "errno": 0,
                        "attr": metadata_to_shared_fs_attr(&meta),
                    }),
                    Err(e) => serde_json::json!({ "errno": io_error_to_linux_errno(&e) }),
                }
            }
            "readdir" => {
                let path = match resolve_confined_shared_path(&root_canon, &rel_path, true) {
                    Ok(p) => p,
                    Err(e) => return serde_json::json!({ "errno": e }),
                };
                let rd = match std::fs::read_dir(&path) {
                    Ok(r) => r,
                    Err(e) => return serde_json::json!({ "errno": io_error_to_linux_errno(&e) }),
                };
                let mut entries = Vec::new();
                for item in rd.take(10_000).flatten() {
                    let name = item.file_name().to_string_lossy().into_owned();
                    let ft = item.file_type().ok();
                    let dtype: u32 = match ft {
                        Some(t) if t.is_dir() => 4,
                        Some(t) if t.is_file() => 8,
                        Some(t) if t.is_symlink() => 10,
                        _ => 0,
                    };
                    entries.push(serde_json::json!({
                        "name": name,
                        "dtype": dtype,
                    }));
                }
                serde_json::json!({ "errno": 0, "entries": entries })
            }
            "readlink" => {
                let path = match resolve_confined_shared_path(&root_canon, &rel_path, true) {
                    Ok(p) => p,
                    Err(e) => return serde_json::json!({ "errno": e }),
                };
                match std::fs::read_link(&path) {
                    Ok(target) => {
                        if target.is_absolute() {
                            return serde_json::json!({ "errno": 13 });
                        }
                        serde_json::json!({
                            "errno": 0,
                            "target": target.to_string_lossy(),
                        })
                    }
                    Err(e) => serde_json::json!({ "errno": io_error_to_linux_errno(&e) }),
                }
            }
            "read" => {
                let path = match resolve_confined_shared_path(&root_canon, &rel_path, true) {
                    Ok(p) => p,
                    Err(e) => return serde_json::json!({ "errno": e }),
                };
                let offset = req.get("offset").and_then(Value::as_u64).unwrap_or(0);
                let size = req
                    .get("size")
                    .and_then(Value::as_u64)
                    .unwrap_or(4096)
                    .min(131_072) as usize;
                let mut f = match std::fs::File::open(&path) {
                    Ok(f) => f,
                    Err(e) => return serde_json::json!({ "errno": io_error_to_linux_errno(&e) }),
                };
                if let Err(e) = f.seek(SeekFrom::Start(offset)) {
                    return serde_json::json!({ "errno": io_error_to_linux_errno(&e) });
                }
                let mut buf = vec![0u8; size];
                let n = match f.read(&mut buf) {
                    Ok(n) => n,
                    Err(e) => return serde_json::json!({ "errno": io_error_to_linux_errno(&e) }),
                };
                buf.truncate(n);
                let b64 = base64::engine::general_purpose::STANDARD.encode(&buf);
                serde_json::json!({ "errno": 0, "data_b64": b64 })
            }
            "write" => {
                let path = match resolve_confined_shared_path(&root_canon, &rel_path, false) {
                    Ok(p) => p,
                    Err(e) => return serde_json::json!({ "errno": e }),
                };
                let offset = req.get("offset").and_then(Value::as_u64).unwrap_or(0);
                let data_b64 = req.get("data_b64").and_then(Value::as_str).unwrap_or("");
                let Ok(bytes) = base64::engine::general_purpose::STANDARD.decode(data_b64) else {
                    return serde_json::json!({ "errno": 22 });
                };
                if bytes.len() > 131_072 {
                    return serde_json::json!({ "errno": 22 });
                }
                let mut f = match std::fs::OpenOptions::new()
                    .write(true)
                    .create(true)
                    .truncate(false)
                    .open(&path)
                {
                    Ok(f) => f,
                    Err(e) => return serde_json::json!({ "errno": io_error_to_linux_errno(&e) }),
                };
                if let Err(e) = f.seek(SeekFrom::Start(offset)) {
                    return serde_json::json!({ "errno": io_error_to_linux_errno(&e) });
                }
                match f.write(&bytes) {
                    Ok(written) => serde_json::json!({ "errno": 0, "written": written }),
                    Err(e) => serde_json::json!({ "errno": io_error_to_linux_errno(&e) }),
                }
            }
            "create" => {
                let path = match resolve_confined_shared_path(&root_canon, &rel_path, false) {
                    Ok(p) => p,
                    Err(e) => return serde_json::json!({ "errno": e }),
                };
                if let Err(e) = std::fs::OpenOptions::new()
                    .write(true)
                    .create(true)
                    .truncate(false)
                    .open(&path)
                {
                    return serde_json::json!({ "errno": io_error_to_linux_errno(&e) });
                }
                #[cfg(unix)]
                if let Some(mode) = req.get("mode").and_then(Value::as_u64) {
                    use std::os::unix::fs::PermissionsExt;
                    let _ = std::fs::set_permissions(
                        &path,
                        std::fs::Permissions::from_mode((mode as u32) & 0o777),
                    );
                }
                match std::fs::symlink_metadata(&path) {
                    Ok(meta) => serde_json::json!({
                        "errno": 0,
                        "attr": metadata_to_shared_fs_attr(&meta),
                    }),
                    Err(e) => serde_json::json!({ "errno": io_error_to_linux_errno(&e) }),
                }
            }
            "setattr" => {
                let path = match resolve_confined_shared_path(&root_canon, &rel_path, true) {
                    Ok(p) => p,
                    Err(e) => return serde_json::json!({ "errno": e }),
                };
                if let Some(size) = req.get("size").and_then(Value::as_u64) {
                    let f = match std::fs::OpenOptions::new().write(true).open(&path) {
                        Ok(f) => f,
                        Err(e) => {
                            return serde_json::json!({ "errno": io_error_to_linux_errno(&e) });
                        }
                    };
                    if let Err(e) = f.set_len(size) {
                        return serde_json::json!({ "errno": io_error_to_linux_errno(&e) });
                    }
                }
                #[cfg(unix)]
                if let Some(mode) = req.get("mode").and_then(Value::as_u64) {
                    use std::os::unix::fs::PermissionsExt;
                    if let Err(e) = std::fs::set_permissions(
                        &path,
                        std::fs::Permissions::from_mode((mode as u32) & 0o777),
                    ) {
                        return serde_json::json!({ "errno": io_error_to_linux_errno(&e) });
                    }
                }
                match std::fs::symlink_metadata(&path) {
                    Ok(meta) => serde_json::json!({
                        "errno": 0,
                        "attr": metadata_to_shared_fs_attr(&meta),
                    }),
                    Err(e) => serde_json::json!({ "errno": io_error_to_linux_errno(&e) }),
                }
            }
            "mkdir" => {
                let path = match resolve_confined_shared_path(&root_canon, &rel_path, false) {
                    Ok(p) => p,
                    Err(e) => return serde_json::json!({ "errno": e }),
                };
                if let Err(e) = std::fs::create_dir(&path) {
                    return serde_json::json!({ "errno": io_error_to_linux_errno(&e) });
                }
                #[cfg(unix)]
                if let Some(mode) = req.get("mode").and_then(Value::as_u64) {
                    use std::os::unix::fs::PermissionsExt;
                    let _ = std::fs::set_permissions(
                        &path,
                        std::fs::Permissions::from_mode((mode as u32) & 0o777),
                    );
                }
                match std::fs::symlink_metadata(&path) {
                    Ok(meta) => serde_json::json!({
                        "errno": 0,
                        "attr": metadata_to_shared_fs_attr(&meta),
                    }),
                    Err(e) => serde_json::json!({ "errno": io_error_to_linux_errno(&e) }),
                }
            }
            "unlink" => {
                let path = match resolve_confined_shared_path(&root_canon, &rel_path, true) {
                    Ok(p) => p,
                    Err(e) => return serde_json::json!({ "errno": e }),
                };
                match std::fs::remove_file(&path) {
                    Ok(()) => serde_json::json!({ "errno": 0 }),
                    Err(e) => serde_json::json!({ "errno": io_error_to_linux_errno(&e) }),
                }
            }
            "rmdir" => {
                let path = match resolve_confined_shared_path(&root_canon, &rel_path, true) {
                    Ok(p) => p,
                    Err(e) => return serde_json::json!({ "errno": e }),
                };
                match std::fs::remove_dir(&path) {
                    Ok(()) => serde_json::json!({ "errno": 0 }),
                    Err(e) => serde_json::json!({ "errno": io_error_to_linux_errno(&e) }),
                }
            }
            "rename" => {
                let old_path = match resolve_confined_shared_path(&root_canon, &rel_path, true) {
                    Ok(p) => p,
                    Err(e) => return serde_json::json!({ "errno": e }),
                };
                let new_rel = req.get("new_path").and_then(Value::as_str).unwrap_or("");
                let new_path = match resolve_confined_shared_path(&root_canon, new_rel, false) {
                    Ok(p) => p,
                    Err(e) => return serde_json::json!({ "errno": e }),
                };
                match std::fs::rename(&old_path, &new_path) {
                    Ok(()) => serde_json::json!({ "errno": 0 }),
                    Err(e) => serde_json::json!({ "errno": io_error_to_linux_errno(&e) }),
                }
            }
            "statfs" => serde_json::json!({
                "errno": 0,
                "statfs": {
                    "bsize": 4096,
                    "frsize": 4096,
                    "blocks": 10_485_760_u64,
                    "bfree": 5_242_880_u64,
                    "bavail": 5_242_880_u64,
                    "files": 1_048_576_u64,
                    "ffree": 524_288_u64,
                    "namelen": 255,
                }
            }),
            _ => serde_json::json!({ "errno": 38 }), // ENOSYS
        }
    })
    .await
    .unwrap_or_else(|_| serde_json::json!({ "errno": 5 }))
}

#[cfg(test)]
mod normahub_proxy_tests {
    use super::*;
    use dictator_liberated_platform_common::{
        EphemeralHttpResponse, EphemeralHttpStreamResponse, HttpPoolPolicy, MockPlatformBundle,
        PlatformError, PlatformResult, PlatformServices,
    };

    struct RecordingHttpClient {
        recorded: std::sync::Mutex<Vec<EphemeralHttpRequest>>,
        response: EphemeralHttpResponse,
    }

    impl RecordingHttpClient {
        fn new(response: EphemeralHttpResponse) -> Self {
            Self {
                recorded: std::sync::Mutex::new(Vec::new()),
                response,
            }
        }
    }

    #[async_trait::async_trait]
    impl EphemeralHttpClient for RecordingHttpClient {
        async fn send_request(
            &self,
            req: EphemeralHttpRequest,
        ) -> PlatformResult<EphemeralHttpResponse> {
            self.recorded.lock().unwrap().push(req);
            Ok(self.response.clone())
        }

        async fn send_request_stream(
            &self,
            _req: EphemeralHttpRequest,
        ) -> PlatformResult<EphemeralHttpStreamResponse> {
            Err(PlatformError::UnsupportedOnPlatform(
                "not used in buffered test".into(),
            ))
        }

        async fn open_external_https(&self, _url: &str) -> PlatformResult<()> {
            Ok(())
        }

        fn pool_policy(&self) -> HttpPoolPolicy {
            HttpPoolPolicy::default()
        }
    }

    async fn make_proxy(http: Arc<RecordingHttpClient>, cfg: HarnessConfig) -> HostHttpProxy {
        let dir = std::env::temp_dir().join(format!("dictator_liberated_nh_test_{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let bundle = Arc::new(MockPlatformBundle::new());
        bundle
            .secret_vault()
            .set(
                "dictator-liberated.providers",
                "normahub.api_key",
                "nr_hub_test_secret_12345",
            )
            .await
            .unwrap();
        let persistence = Arc::new(PersistenceManager::new(bundle.atomic_fs()));
        let quota = Arc::new(DailyQuotaTracker::new(
            dir.join("daily_usage.json"),
            persistence,
        ));
        let scrubber = Arc::new(SecretScrubber::compile(Vec::<(&str, &str)>::new()));
        HostHttpProxy::new(http, scrubber, quota, Vec::new())
            .with_config(cfg)
            .with_secret_vault(bundle.secret_vault(), "dictator-liberated.providers")
    }

    #[tokio::test]
    async fn normahub_openai_model_routes_to_v1_chat_completions() {
        let http = Arc::new(RecordingHttpClient::new(EphemeralHttpResponse {
            status: 200,
            headers: BTreeMap::from([("content-type".into(), "application/json".into())]),
            body: serde_json::json!({
                "id": "chatcmpl-1",
                "object": "chat.completion",
                "choices": [{"index": 0, "message": {"role": "assistant", "content": "ok"}, "finish_reason": "stop"}],
                "usage": {"prompt_tokens": 10, "completion_tokens": 2, "total_tokens": 12}
            })
            .to_string()
            .into_bytes(),
            resolved_remote_ip: None,
        }));
        let mut cfg = HarnessConfig::default();
        cfg.provider_id = "normahub".into();
        cfg.provider_configured = true;
        cfg.llm_base_url = crate::llm::NORMAHUB_OPENAI_BASE_URL.into();
        cfg.primary_model = "gpt-5".into();

        let proxy = make_proxy(Arc::clone(&http), cfg.clone()).await;
        let req = ProxyHttpRequest {
            method: "POST".into(),
            path: "/v1/chat/completions".into(),
            query: None,
            headers: BTreeMap::new(),
            body: serde_json::json!({
                "model": "gpt-5",
                "messages": [{"role": "user", "content": "hello"}]
            })
            .to_string()
            .into_bytes(),
            peer_port: 50000,
        };
        let resp = proxy.handle_request(&req, &cfg).await;
        assert_eq!(resp.status, 200);
        let recorded = http.recorded.lock().unwrap();
        assert_eq!(recorded.len(), 1);
        assert_eq!(recorded[0].url, "https://api.normahub.cc/v1/chat/completions");
        assert_eq!(
            recorded[0].headers.get("Authorization").map(String::as_str),
            Some("Bearer nr_hub_test_secret_12345")
        );
        assert!(recorded[0].headers.get("anthropic-version").is_none());
    }

    #[tokio::test]
    async fn normahub_claude_model_translates_chat_completions_to_anthropic_messages_and_back() {
        let http = Arc::new(RecordingHttpClient::new(EphemeralHttpResponse {
            status: 200,
            headers: BTreeMap::from([("content-type".into(), "application/json".into())]),
            body: serde_json::json!({
                "id": "msg_nh_1",
                "type": "message",
                "role": "assistant",
                "model": "claude-sonnet-4-5",
                "content": [{"type": "text", "text": "Hello from Claude on NormaHub"}],
                "stop_reason": "end_turn",
                "usage": {"input_tokens": 42, "output_tokens": 8}
            })
            .to_string()
            .into_bytes(),
            resolved_remote_ip: None,
        }));
        let mut cfg = HarnessConfig::default();
        cfg.provider_id = "normahub".into();
        cfg.provider_configured = true;
        cfg.llm_base_url = crate::llm::NORMAHUB_ANTHROPIC_BASE_URL.into();
        cfg.primary_model = "claude-sonnet-4-5".into();

        let proxy = make_proxy(Arc::clone(&http), cfg.clone()).await;
        let req = ProxyHttpRequest {
            method: "POST".into(),
            path: "/v1/chat/completions".into(),
            query: None,
            headers: BTreeMap::new(),
            body: serde_json::json!({
                "model": "claude-sonnet-4-5",
                "messages": [
                    {"role": "system", "content": "Be concise."},
                    {"role": "user", "content": "hi"}
                ]
            })
            .to_string()
            .into_bytes(),
            peer_port: 50000,
        };
        let resp = proxy.handle_request(&req, &cfg).await;
        assert_eq!(resp.status, 200);
        let recorded = http.recorded.lock().unwrap();
        assert_eq!(recorded.len(), 1);
        assert_eq!(recorded[0].url, "https://api.normahub.cc/v1/messages");
        assert_eq!(
            recorded[0].headers.get("anthropic-version").map(String::as_str),
            Some("2023-06-01")
        );
        assert_eq!(
            recorded[0].headers.get("x-api-key").map(String::as_str),
            Some("nr_hub_test_secret_12345")
        );
        assert_eq!(
            recorded[0].headers.get("Authorization").map(String::as_str),
            Some("Bearer nr_hub_test_secret_12345")
        );

        let sent_body: Value = serde_json::from_slice(&recorded[0].body).unwrap();
        assert_eq!(sent_body["model"], "claude-sonnet-4-5");
        assert_eq!(sent_body["system"], "Be concise.");

        let resp_json: Value = serde_json::from_slice(&resp.body).unwrap();
        assert_eq!(resp_json["object"], "chat.completion");
        assert_eq!(
            resp_json["choices"][0]["message"]["content"],
            "Hello from Claude on NormaHub"
        );
        assert_eq!(resp_json["usage"]["total_tokens"], 50);
    }

    #[tokio::test]
    async fn normahub_native_v1_messages_passthrough_without_double_v1() {
        let http = Arc::new(RecordingHttpClient::new(EphemeralHttpResponse {
            status: 200,
            headers: BTreeMap::from([("content-type".into(), "application/json".into())]),
            body: serde_json::json!({
                "id": "msg_direct_1",
                "type": "message",
                "role": "assistant",
                "content": [{"type": "text", "text": "Direct Anthropic OK"}],
                "usage": {"input_tokens": 11, "output_tokens": 4}
            })
            .to_string()
            .into_bytes(),
            resolved_remote_ip: None,
        }));
        let mut cfg = HarnessConfig::default();
        cfg.provider_id = "normahub".into();
        cfg.provider_configured = true;
        cfg.llm_base_url = crate::llm::NORMAHUB_OPENAI_BASE_URL.into();
        cfg.primary_model = "claude-sonnet-4-5".into();

        let proxy = make_proxy(Arc::clone(&http), cfg.clone()).await;
        let req = ProxyHttpRequest {
            method: "POST".into(),
            path: "/v1/messages".into(),
            query: None,
            headers: BTreeMap::new(),
            body: serde_json::json!({
                "model": "claude-sonnet-4-5",
                "max_tokens": 64,
                "messages": [{"role": "user", "content": "ping"}]
            })
            .to_string()
            .into_bytes(),
            peer_port: 50000,
        };
        let resp = proxy.handle_request(&req, &cfg).await;
        assert_eq!(resp.status, 200);
        let recorded = http.recorded.lock().unwrap();
        assert_eq!(recorded.len(), 1);
        assert_eq!(recorded[0].url, "https://api.normahub.cc/v1/messages");
        let resp_json: Value = serde_json::from_slice(&resp.body).unwrap();
        assert_eq!(resp_json["content"][0]["text"], "Direct Anthropic OK");
    }

    async fn call_shared_fs_via_proxy(
        proxy: &HostHttpProxy,
        cfg: &HarnessConfig,
        payload: Value,
    ) -> Value {
        let req = ProxyHttpRequest {
            method: "POST".into(),
            path: "/harness/shared-fs".into(),
            query: None,
            headers: BTreeMap::new(),
            body: serde_json::to_vec(&payload).unwrap(),
            peer_port: 600,
        };
        let resp = proxy.handle_request(&req, cfg).await;
        assert_eq!(resp.status, 200);
        serde_json::from_slice(&resp.body).unwrap()
    }

    #[tokio::test]
    async fn internal_agent_profile_share_works_rw_blocks_escape_and_isolates_user_shares() {
        use base64::Engine as _;

        let dir = tempfile::tempdir().unwrap();
        let dictator_liberated_home = dir.path().join(".dictator-liberated");
        std::fs::create_dir_all(&dictator_liberated_home).unwrap();
        let vault_sealed = dictator_liberated_home.join("vault.sealed");
        let config_json = dictator_liberated_home.join("config.json");
        std::fs::write(&vault_sealed, b"SEALED_SECRET_BYTES").unwrap();
        std::fs::write(&config_json, br#"{"secret":"do_not_leak"}"#).unwrap();

        let agent_profile_dir = dictator_liberated_home.join("agent");
        let user_share_dir = dir.path().join("user_project");
        std::fs::create_dir_all(&user_share_dir).unwrap();
        std::fs::write(user_share_dir.join("notes.txt"), b"user-notes").unwrap();

        let decoy_profile_dir = dir.path().join("decoy_profile");
        std::fs::create_dir_all(&decoy_profile_dir).unwrap();
        std::fs::write(decoy_profile_dir.join("SOUL.md"), b"DECOY").unwrap();

        let http = Arc::new(RecordingHttpClient::new(EphemeralHttpResponse {
            status: 200,
            headers: BTreeMap::new(),
            body: Vec::new(),
            resolved_remote_ip: None,
        }));

        let mut cfg = HarnessConfig::default();
        cfg.vm_shared_dirs = vec![
            crate::config::VmSharedFolderConfig {
                id: "u1".into(),
                name: "user_project".into(),
                host_path: user_share_dir.clone(),
                read_only: false,
            },
            // Even if vm_shared_dirs had a rogue entry matching the internal name,
            // INTERNAL_HERMES_PROFILE_SHARE must resolve strictly to agent_profile_dir.
            crate::config::VmSharedFolderConfig {
                id: "rogue".into(),
                name: INTERNAL_HERMES_PROFILE_SHARE.into(),
                host_path: decoy_profile_dir,
                read_only: true,
            },
        ];

        let proxy = make_proxy(http, cfg.clone())
            .await
            .with_agent_profile_dir(agent_profile_dir.clone());

        // 1. __dictator_liberated_agent_profile works RW (getattr, mkdir, create, write, read, readdir)
        let r = call_shared_fs_via_proxy(
            &proxy,
            &cfg,
            serde_json::json!({
                "share": INTERNAL_HERMES_PROFILE_SHARE,
                "op": "getattr",
                "path": ""
            }),
        )
        .await;
        assert_eq!(r["errno"], 0);
        assert!(agent_profile_dir.is_dir());

        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = std::fs::metadata(&agent_profile_dir)
                .unwrap()
                .permissions()
                .mode()
                & 0o777;
            assert_eq!(mode, 0o700);
        }

        let r = call_shared_fs_via_proxy(
            &proxy,
            &cfg,
            serde_json::json!({
                "share": INTERNAL_HERMES_PROFILE_SHARE,
                "op": "mkdir",
                "path": "memories",
                "mode": 0o700
            }),
        )
        .await;
        assert_eq!(r["errno"], 0);

        let r = call_shared_fs_via_proxy(
            &proxy,
            &cfg,
            serde_json::json!({
                "share": INTERNAL_HERMES_PROFILE_SHARE,
                "op": "create",
                "path": "memories/MEMORY.md",
                "mode": 0o600
            }),
        )
        .await;
        assert_eq!(r["errno"], 0);

        let payload_b64 = base64::engine::general_purpose::STANDARD.encode(b"# Memory\nFact 1\n");
        let r = call_shared_fs_via_proxy(
            &proxy,
            &cfg,
            serde_json::json!({
                "share": INTERNAL_HERMES_PROFILE_SHARE,
                "op": "write",
                "path": "memories/MEMORY.md",
                "offset": 0,
                "data_b64": payload_b64
            }),
        )
        .await;
        assert_eq!(r["errno"], 0);
        assert_eq!(r["written"], 16);

        let r = call_shared_fs_via_proxy(
            &proxy,
            &cfg,
            serde_json::json!({
                "share": INTERNAL_HERMES_PROFILE_SHARE,
                "op": "read",
                "path": "memories/MEMORY.md",
                "offset": 0,
                "size": 128
            }),
        )
        .await;
        assert_eq!(r["errno"], 0);
        let decoded = base64::engine::general_purpose::STANDARD
            .decode(r["data_b64"].as_str().unwrap())
            .unwrap();
        assert_eq!(decoded, b"# Memory\nFact 1\n");

        let r = call_shared_fs_via_proxy(
            &proxy,
            &cfg,
            serde_json::json!({
                "share": INTERNAL_HERMES_PROFILE_SHARE,
                "op": "readdir",
                "path": "memories"
            }),
        )
        .await;
        assert_eq!(r["errno"], 0);
        assert!(r["entries"]
            .as_array()
            .unwrap()
            .iter()
            .any(|e| e["name"] == "MEMORY.md"));

        // 2. Path traversal out of ~/.dictator-liberated/agent/ to sibling ~/.dictator-liberated/{vault.sealed,config.json} returns EACCES (13)
        for traversal in ["../vault.sealed", "../config.json", "memories/../../vault.sealed"] {
            let r = call_shared_fs_via_proxy(
                &proxy,
                &cfg,
                serde_json::json!({
                    "share": INTERNAL_HERMES_PROFILE_SHARE,
                    "op": "read",
                    "path": traversal,
                    "offset": 0,
                    "size": 64
                }),
            )
            .await;
            assert_eq!(r["errno"], 13, "expected EACCES for traversal {traversal}");
        }

        // 3. Escaping symlinks (relative, dangling, absolute) return EACCES (13)
        #[cfg(unix)]
        {
            std::os::unix::fs::symlink("../vault.sealed", agent_profile_dir.join("esc_vault"))
                .unwrap();
            std::os::unix::fs::symlink("../config.json", agent_profile_dir.join("esc_config"))
                .unwrap();
            std::os::unix::fs::symlink(
                "../dangling_outside.txt",
                agent_profile_dir.join("esc_dangling"),
            )
            .unwrap();
            std::os::unix::fs::symlink(
                &vault_sealed,
                agent_profile_dir.join("esc_abs"),
            )
            .unwrap();

            let evil_b64 = base64::engine::general_purpose::STANDARD.encode(b"OVERWRITE");
            for op_req in [
                serde_json::json!({"share": INTERNAL_HERMES_PROFILE_SHARE, "op": "read", "path": "esc_vault", "offset": 0, "size": 64}),
                serde_json::json!({"share": INTERNAL_HERMES_PROFILE_SHARE, "op": "read", "path": "esc_config", "offset": 0, "size": 64}),
                serde_json::json!({"share": INTERNAL_HERMES_PROFILE_SHARE, "op": "read", "path": "esc_abs", "offset": 0, "size": 64}),
                serde_json::json!({"share": INTERNAL_HERMES_PROFILE_SHARE, "op": "getattr", "path": "esc_dangling"}),
                serde_json::json!({"share": INTERNAL_HERMES_PROFILE_SHARE, "op": "write", "path": "esc_vault", "offset": 0, "data_b64": evil_b64}),
                serde_json::json!({"share": INTERNAL_HERMES_PROFILE_SHARE, "op": "write", "path": "esc_dangling", "offset": 0, "data_b64": evil_b64}),
                serde_json::json!({"share": INTERNAL_HERMES_PROFILE_SHARE, "op": "readlink", "path": "esc_abs"}),
            ] {
                let resp = call_shared_fs_via_proxy(&proxy, &cfg, op_req.clone()).await;
                assert_eq!(
                    resp["errno"], 13,
                    "expected EACCES (13) for symlink escape op {op_req}, got {resp}"
                );
            }
            assert_eq!(std::fs::read(&vault_sealed).unwrap(), b"SEALED_SECRET_BYTES");
            assert!(!dictator_liberated_home.join("dangling_outside.txt").exists());
        }

        // 4. user_project cannot see agent_profile_dir and __dictator_liberated_agent_profile is isolated
        let r = call_shared_fs_via_proxy(
            &proxy,
            &cfg,
            serde_json::json!({
                "share": "user_project",
                "op": "getattr",
                "path": "memories/MEMORY.md"
            }),
        )
        .await;
        assert_eq!(r["errno"], 2);

        let r = call_shared_fs_via_proxy(
            &proxy,
            &cfg,
            serde_json::json!({
                "share": INTERNAL_HERMES_PROFILE_SHARE,
                "op": "getattr",
                "path": "notes.txt"
            }),
        )
        .await;
        assert_eq!(r["errno"], 2);
    }

    #[tokio::test]
    async fn media_upload_store_reassembles_chunks_and_consumes_once() {
        let http = Arc::new(RecordingHttpClient::new(EphemeralHttpResponse {
            status: 200,
            headers: BTreeMap::new(),
            body: b"{}".to_vec(),
            resolved_remote_ip: None,
        }));
        let cfg = HarnessConfig::default();
        let proxy = make_proxy(http, cfg.clone()).await;

        let r0 = proxy
            .handle_request(
                &ProxyHttpRequest {
                    method: "POST".into(),
                    path: "/harness/media/upload-chunk".into(),
                    query: None,
                    headers: BTreeMap::new(),
                    body: br#"{"upload_id":"up-42","chunk_index":0,"total_chunks":2,"data_hex":"68656c6c6f"}"#.to_vec(),
                    peer_port: 600,
                },
                &cfg,
            )
            .await;
        assert_eq!(r0.status, 200);
        assert!(proxy.media_uploads().take_completed("up-42").await.is_none());

        let r1 = proxy
            .handle_request(
                &ProxyHttpRequest {
                    method: "POST".into(),
                    path: "/harness/media/upload-chunk".into(),
                    query: None,
                    headers: BTreeMap::new(),
                    body: br#"{"upload_id":"up-42","chunk_index":1,"total_chunks":2,"data_hex":"20776f726c64"}"#.to_vec(),
                    peer_port: 600,
                },
                &cfg,
            )
            .await;
        assert_eq!(r1.status, 200);

        let bytes = proxy
            .media_uploads()
            .take_completed("up-42")
            .await
            .expect("assembled bytes");
        assert_eq!(bytes, b"hello world");
        assert!(proxy.media_uploads().take_completed("up-42").await.is_none());
    }

    #[test]
    fn detect_tool_result_is_error_parses_json_error_and_exit_code_accurately() {
        assert!(!detect_tool_result_is_error(
            r#"{"output":"/home/dictator-liberated\n","exit_code":0,"error":null}"#
        ));
        assert!(!detect_tool_result_is_error(
            r#"{"output":"ok","exit_code":0,"error":""}"#
        ));
        assert!(!detect_tool_result_is_error(
            r#"{"output":"ok","exit_code":0,"error":false,"is_error":false}"#
        ));
        assert!(detect_tool_result_is_error(
            r#"{"output":"not found","exit_code":1,"error":null}"#
        ));
        assert!(detect_tool_result_is_error(
            "{\"output\":\"bad\",\"exit_code\":2,\"error\":null}\n\n[Tool loop warning: count=3]"
        ));
        assert!(detect_tool_result_is_error(
            r#"{"error":"permission denied"}"#
        ));
        assert!(detect_tool_result_is_error(r#"{"is_error":true}"#));
        assert!(detect_tool_result_is_error("Error: command timed out"));
        assert!(detect_tool_result_is_error("error: failed to connect"));
        assert!(!detect_tool_result_is_error("/home/dictator-liberated"));
    }

    struct HangingOrSseHttpClient {
        mode: std::sync::atomic::AtomicU8,
    }

    impl HangingOrSseHttpClient {
        fn new(initial_mode: u8) -> Self {
            Self {
                mode: std::sync::atomic::AtomicU8::new(initial_mode),
            }
        }
    }

    impl EphemeralHttpClient for HangingOrSseHttpClient {
        fn pool_policy(&self) -> HttpPoolPolicy {
            HttpPoolPolicy::default()
        }

        fn send_request<'life0, 'async_trait>(
            &'life0 self,
            _req: EphemeralHttpRequest,
        ) -> std::pin::Pin<
            Box<dyn std::future::Future<Output = PlatformResult<EphemeralHttpResponse>> + Send + 'async_trait>,
        >
        where
            'life0: 'async_trait,
            Self: 'async_trait,
        {
            Box::pin(async move {
                Ok(EphemeralHttpResponse {
                    status: 200,
                    headers: BTreeMap::from([("content-type".into(), "application/json".into())]),
                    body: br#"{"id":"chatcmpl-ok","choices":[{"message":{"role":"assistant","content":"ok"}}]}"#.to_vec(),
                    resolved_remote_ip: None,
                })
            })
        }

        fn send_request_stream<'life0, 'async_trait>(
            &'life0 self,
            _req: EphemeralHttpRequest,
        ) -> std::pin::Pin<
            Box<
                dyn std::future::Future<
                        Output = PlatformResult<dictator_liberated_platform_common::EphemeralHttpStreamResponse>,
                    > + Send
                    + 'async_trait,
            >,
        >
        where
            'life0: 'async_trait,
            Self: 'async_trait,
        {
            let m = self.mode.load(std::sync::atomic::Ordering::SeqCst);
            Box::pin(async move {
                match m {
                    // Mode 0: hang before returning response headers (simulates LLM TTFB thinking wait).
                    0 => {
                        std::future::pending::<()>().await;
                        unreachable!()
                    }
                    // Mode 1: return 200 text/event-stream, emit one delta chunk, then stall.
                    1 => {
                        let (tx, rx) = tokio::sync::mpsc::channel(4);
                        tokio::spawn(async move {
                            let _ = tx
                                .send(Ok(
                                    b"data: {\"id\":\"c1\",\"choices\":[{\"index\":0,\"delta\":{\"content\":\"hi\"}}]}\n\n"
                                        .to_vec(),
                                ))
                                .await;
                            // Keep sender alive so recv() stalls until dropped/cancelled.
                            std::future::pending::<()>().await;
                        });
                        Ok(dictator_liberated_platform_common::EphemeralHttpStreamResponse {
                            status: 200,
                            headers: BTreeMap::from([(
                                "content-type".into(),
                                "text/event-stream".into(),
                            )]),
                            resolved_remote_ip: None,
                            chunks: rx,
                        })
                    }
                    // Mode 2: immediate normal JSON response.
                    _ => {
                        let (tx, rx) = tokio::sync::mpsc::channel(4);
                        let _ = tx
                            .send(Ok(
                                br#"{"id":"chatcmpl-ok","choices":[{"message":{"role":"assistant","content":"ok"}}]}"#
                                    .to_vec(),
                            ))
                            .await;
                        drop(tx);
                        Ok(dictator_liberated_platform_common::EphemeralHttpStreamResponse {
                            status: 200,
                            headers: BTreeMap::from([(
                                "content-type".into(),
                                "application/json".into(),
                            )]),
                            resolved_remote_ip: None,
                            chunks: rx,
                        })
                    }
                }
            })
        }

        fn open_external_https<'life0, 'life1, 'async_trait>(
            &'life0 self,
            _url: &'life1 str,
        ) -> std::pin::Pin<
            Box<dyn std::future::Future<Output = PlatformResult<()>> + Send + 'async_trait>,
        >
        where
            'life0: 'async_trait,
            'life1: 'async_trait,
            Self: 'async_trait,
        {
            Box::pin(async { Ok(()) })
        }
    }

    #[tokio::test]
    async fn cancel_active_turn_aborts_inflight_llm_and_blocks_followup_tools_until_cleared() {
        let http = Arc::new(HangingOrSseHttpClient::new(0));
        let mut cfg = HarnessConfig::default();
        cfg.provider_configured = true;
        cfg.provider_id = "openai".into();
        cfg.llm_base_url = "https://api.openai.com/v1".into();
        cfg.primary_model = "gpt-4o-mini".into();
        cfg.vm_auto_approve = true;
        let dir = std::env::temp_dir().join(format!(
            "dictator_liberated_cancel_test_{}",
            uuid::Uuid::new_v4()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        let bundle = Arc::new(MockPlatformBundle::new());
        let persistence = Arc::new(PersistenceManager::new(bundle.atomic_fs()));
        let quota = Arc::new(DailyQuotaTracker::new(
            dir.join("daily_usage.json"),
            persistence,
        ));
        let scrubber = Arc::new(SecretScrubber::compile(Vec::<(&str, &str)>::new()));
        let proxy = Arc::new(
            HostHttpProxy::new(http.clone(), scrubber, quota, vec![]).with_config(cfg.clone()),
        );

        let llm_req_body = r#"{"model":"gpt-4o-mini","stream":true,"messages":[{"role":"user","content":"hi"}]}"#;
        let llm_http_req = format!(
            "POST /v1/chat/completions HTTP/1.1\r\nHost: 127.0.0.1:8080\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{}",
            llm_req_body.len(),
            llm_req_body
        );

        // 1. Pre-headers in-flight LLM stall aborts immediately with HTTP 400 + user_cancelled.
        let (mut client_a, server_a) = tokio::io::duplex(64 * 1024);
        client_a.write_all(llm_http_req.as_bytes()).await.unwrap();
        let proxy_a = Arc::clone(&proxy);
        let srv_a = tokio::spawn(async move {
            proxy_a
                .serve_vsock_connection(VsockConnection {
                    stream: Box::new(server_a),
                    peer_cid: 3,
                    peer_port: 600,
                })
                .await
        });
        tokio::time::sleep(Duration::from_millis(30)).await;
        proxy.cancel_active_turn(Duration::from_secs(25));

        let mut resp_a = Vec::new();
        tokio::time::timeout(Duration::from_secs(2), client_a.read_to_end(&mut resp_a))
            .await
            .expect("pre-header cancel must finish promptly")
            .unwrap();
        srv_a.await.unwrap().unwrap();
        let resp_a_str = String::from_utf8_lossy(&resp_a);
        assert!(
            resp_a_str.starts_with("HTTP/1.1 400"),
            "expected HTTP 400 on pre-header cancel, got: {resp_a_str}"
        );
        assert!(resp_a_str.contains("\"user_cancelled\""));
        assert!(resp_a_str.contains("\"status_code\":400"));

        // 2. Follow-up LLM, builtin precheck, and MCP tool calls while armed are rejected immediately.
        let follow_llm = proxy
            .handle_request(
                &ProxyHttpRequest {
                    method: "POST".into(),
                    path: "/v1/chat/completions".into(),
                    query: None,
                    headers: BTreeMap::new(),
                    body: llm_req_body.as_bytes().to_vec(),
                    peer_port: 600,
                },
                &cfg,
            )
            .await;
        assert_eq!(follow_llm.status, 400);

        let follow_precheck = proxy
            .handle_request(
                &ProxyHttpRequest {
                    method: "POST".into(),
                    path: "/harness/builtin/precheck".into(),
                    query: None,
                    headers: BTreeMap::new(),
                    body: br#"{"tool":"terminal","arguments":{"command":"firefox"}}"#.to_vec(),
                    peer_port: 600,
                },
                &cfg,
            )
            .await;
        assert_eq!(follow_precheck.status, 200);
        let precheck_json: Value = serde_json::from_slice(&follow_precheck.body).unwrap();
        assert_eq!(precheck_json["allow"], false);
        assert_eq!(precheck_json["declined_by_user"], true);

        let follow_mcp = proxy
            .handle_request(
                &ProxyHttpRequest {
                    method: "POST".into(),
                    path: "/harness/mcp/tools/call".into(),
                    query: None,
                    headers: BTreeMap::new(),
                    body: br#"{"name":"telegram_send_message","arguments":{}}"#.to_vec(),
                    peer_port: 600,
                },
                &cfg,
            )
            .await;
        assert_eq!(follow_mcp.status, 403);
        let mcp_json: Value = serde_json::from_slice(&follow_mcp.body).unwrap();
        assert_eq!(mcp_json["isError"], true);

        // 3. Mid-SSE stream cancellation emits non-retryable status_code:400 error frame + [DONE].
        proxy.clear_turn_cancellation();
        http.mode.store(1, std::sync::atomic::Ordering::SeqCst);
        let (mut client_b, server_b) = tokio::io::duplex(64 * 1024);
        client_b.write_all(llm_http_req.as_bytes()).await.unwrap();
        let proxy_b = Arc::clone(&proxy);
        let srv_b = tokio::spawn(async move {
            proxy_b
                .serve_vsock_connection(VsockConnection {
                    stream: Box::new(server_b),
                    peer_cid: 3,
                    peer_port: 600,
                })
                .await
        });
        tokio::time::sleep(Duration::from_millis(40)).await;
        proxy.cancel_active_turn(Duration::from_secs(25));

        let mut resp_b = Vec::new();
        tokio::time::timeout(Duration::from_secs(2), client_b.read_to_end(&mut resp_b))
            .await
            .expect("mid-SSE cancel must finish promptly")
            .unwrap();
        srv_b.await.unwrap().unwrap();
        let resp_b_str = String::from_utf8_lossy(&resp_b);
        assert!(resp_b_str.starts_with("HTTP/1.1 200 OK"));
        assert!(resp_b_str.contains("\"status_code\":400"));
        assert!(resp_b_str.contains("data: [DONE]"));

        // 4. Clearing turn cancellation restores normal precheck + LLM operation immediately.
        proxy.clear_turn_cancellation();
        http.mode.store(2, std::sync::atomic::Ordering::SeqCst);
        assert!(!proxy.is_turn_cancelled());
        let ok_precheck = proxy
            .handle_request(
                &ProxyHttpRequest {
                    method: "POST".into(),
                    path: "/harness/builtin/precheck".into(),
                    query: None,
                    headers: BTreeMap::new(),
                    body: br#"{"tool":"terminal","arguments":{"command":"pwd"}}"#.to_vec(),
                    peer_port: 600,
                },
                &cfg,
            )
            .await;
        assert_eq!(ok_precheck.status, 200);
        let ok_precheck_json: Value = serde_json::from_slice(&ok_precheck.body).unwrap();
        assert_eq!(ok_precheck_json["allow"], true);

        let ok_llm = proxy
            .handle_request(
                &ProxyHttpRequest {
                    method: "POST".into(),
                    path: "/v1/chat/completions".into(),
                    query: None,
                    headers: BTreeMap::new(),
                    body: llm_req_body.as_bytes().to_vec(),
                    peer_port: 600,
                },
                &cfg,
            )
            .await;
        assert_eq!(ok_llm.status, 200);
    }

    #[test]
    fn sse_secret_redactor_flushes_before_finish_reason_and_keys_tool_calls_by_index() {
        let scrubber = Arc::new(SecretScrubber::compile([("API", "sk-secret123456")]));
        let mut redactor = SseSecretRedactor::new(scrubber);

        // Partial prefix "sk-sec" buffered in content; finish_reason chunk must emit flushed tail BEFORE finish_reason.
        let chunk1 = b"data: {\"choices\":[{\"index\":0,\"delta\":{\"content\":\"hi sk-sec\"}}]}\n\n";
        let out1 = String::from_utf8(redactor.push_chunk(chunk1)).unwrap();
        assert!(out1.contains("\"content\":\"hi \""));
        assert!(!out1.contains("sk-sec"));

        let chunk2 = b"data: {\"choices\":[{\"index\":0,\"delta\":{},\"finish_reason\":\"stop\"}]}\n\n";
        let out2 = String::from_utf8(redactor.push_chunk(chunk2)).unwrap();
        let flush_pos = out2.find("sk-sec").expect("flushed tail must be emitted");
        let finish_pos = out2.find("\"finish_reason\":\"stop\"").expect("finish chunk present");
        assert!(
            flush_pos < finish_pos,
            "flushed tail must precede finish_reason chunk, got: {out2}"
        );

        // Interleaved tool_calls with explicit non-zero call.index must keep independent redactor buffers.
        let scrubber2 = Arc::new(SecretScrubber::compile([("TOK", "sk-tok999888")]));
        let mut redactor2 = SseSecretRedactor::new(scrubber2);
        let tc1 = b"data: {\"choices\":[{\"index\":0,\"delta\":{\"tool_calls\":[{\"index\":1,\"function\":{\"arguments\":\"{\\\"a\\\":\\\"sk-tok\"}}]}}]}\n\n";
        let tc2 = b"data: {\"choices\":[{\"index\":0,\"delta\":{\"tool_calls\":[{\"index\":0,\"function\":{\"arguments\":\"{\\\"b\\\":1}\"}}]}}]}\n\n";
        let tc3 = b"data: {\"choices\":[{\"index\":0,\"delta\":{\"tool_calls\":[{\"index\":1,\"function\":{\"arguments\":\"999888\\\"}\"}}]}}]}\n\n";
        let tc4 = b"data: {\"choices\":[{\"index\":0,\"delta\":{},\"finish_reason\":\"tool_calls\"}]}\n\n";
        let mut combined = String::new();
        for c in [&tc1[..], &tc2[..], &tc3[..], &tc4[..]] {
            combined.push_str(&String::from_utf8(redactor2.push_chunk(c)).unwrap());
        }
        assert!(
            combined.contains("[REDACTED:TOK]"),
            "split secret across tool_calls index=1 must be redacted: {combined}"
        );
        assert!(!combined.contains("sk-tok999888"));
    }

    #[tokio::test]
    async fn turn_model_override_routes_provider_base_url_vault_key_and_model() {
        let dir = tempfile::tempdir().unwrap();
        let bundle = dictator_liberated_platform_common::MockPlatformBundle::default();
        let http = bundle.http_client();
        let vault = bundle.secret_vault();
        vault
            .set("dictator-liberated.providers", "openrouter.api_key", "sk-global-key")
            .await
            .unwrap();
        vault
            .set("dictator-liberated.providers", "openai.api_key", "sk-override-openai-key")
            .await
            .unwrap();

        let persistence = Arc::new(crate::persistence::PersistenceManager::new(
            bundle.atomic_fs(),
        ));
        let quota = Arc::new(DailyQuotaTracker::new(
            dir.path().join("quota.json"),
            persistence,
        ));
        let proxy = HostHttpProxy::new(
            http,
            Arc::new(SecretScrubber::compile(std::iter::empty::<(&str, &str)>())),
            quota,
            vec![],
        )
        .with_secret_vault(vault, "dictator-liberated.providers");

        proxy
            .set_active_turn_model_override(Some(TurnModelOverride {
                provider_id: "openai".into(),
                base_url: "https://api.openai.com/v1".into(),
                model: "gpt-4o-mini".into(),
            }))
            .await;

        let mut global_cfg = HarnessConfig::default();
        global_cfg.provider_id = "openrouter".into();
        global_cfg.llm_base_url = "https://openrouter.ai/api/v1".into();
        global_cfg.primary_model = "anthropic/claude-sonnet-4".into();
        global_cfg.provider_configured = true;

        let req = ProxyHttpRequest {
            method: "POST".into(),
            path: "/v1/chat/completions".into(),
            query: None,
            headers: BTreeMap::new(),
            body: br#"{"model":"default","messages":[{"role":"user","content":"hi"}]}"#.to_vec(),
            peer_port: 600,
        };

        let prepared = proxy
            .prepare_llm_upstream_request(&req, &global_cfg)
            .await
            .expect("override request should prepare cleanly");
        assert_eq!(
            prepared.request.url,
            "https://api.openai.com/v1/chat/completions"
        );
        assert_eq!(
            prepared.request.headers.get("Authorization").map(String::as_str),
            Some("Bearer sk-override-openai-key")
        );
        let sent_json: Value = serde_json::from_slice(&prepared.request.body).unwrap();
        assert_eq!(sent_json["model"], "gpt-4o-mini");

        proxy.set_active_turn_model_override(None).await;
    }

    #[test]
    fn sse_secret_redactor_tracks_content_delta_without_finish_reason() {
        let scrubber = Arc::new(SecretScrubber::compile(std::iter::empty::<(&str, &str)>()));
        let mut sse = SseSecretRedactor::new(scrubber);
        assert!(!sse.saw_content_delta());
        assert!(!sse.saw_finish_reason());

        let out = sse.push_chunk(
            b"data: {\"choices\":[{\"index\":0,\"delta\":{\"content\":\"Hello world\"},\"finish_reason\":null}]}\n\n",
        );
        let out_str = String::from_utf8_lossy(&out);
        assert!(out_str.contains("Hello world"));
        assert!(sse.saw_content_delta());
        assert!(!sse.saw_finish_reason());
        assert!(!sse.saw_done());
    }
}

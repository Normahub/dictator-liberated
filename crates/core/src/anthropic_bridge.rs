//! Transparent OpenAI Chat Completions <-> Anthropic Messages API translation bridge.
//!
//! Enables Hermes (and any OpenAI-compatible client inside the VM) to talk seamlessly
//! to Claude models via NormaHub's Anthropic Messages API (`https://api.normahub.cc/v1/messages`)
//! or Anthropic's native `/v1/messages` endpoint, including tools, multi-turn tool results,
//! images, thinking/reasoning blocks, real token usage, and SSE streaming.

use std::collections::HashMap;

use serde_json::{json, Map, Value};

use crate::agent_link::SseUsageStats;
use crate::error::{CoreError, CoreResult};

/// Converts an OpenAI Chat Completions JSON payload into an Anthropic Messages API JSON payload.
pub fn openai_chat_to_anthropic_messages(
    openai_json: &[u8],
    strip_anthropic_prefix: bool,
    default_max_tokens: u32,
) -> CoreResult<Vec<u8>> {
    let root: Value = serde_json::from_slice(openai_json)
        .map_err(|e| CoreError::Proxy(format!("invalid OpenAI chat JSON: {e}")))?;
    let obj = root
        .as_object()
        .ok_or_else(|| CoreError::Proxy("OpenAI chat body must be a JSON object".into()))?;

    let raw_model = obj.get("model").and_then(Value::as_str).unwrap_or("").trim();
    if raw_model.is_empty() {
        return Err(CoreError::InvalidInput("missing model in chat request".into()));
    }
    let model = if strip_anthropic_prefix {
        raw_model.strip_prefix("anthropic/").unwrap_or(raw_model)
    } else {
        raw_model
    };

    let max_tokens = obj
        .get("max_completion_tokens")
        .or_else(|| obj.get("max_tokens"))
        .and_then(Value::as_u64)
        .map(|v| v.max(1))
        .unwrap_or_else(|| u64::from(default_max_tokens.max(1024)));

    let mut system_parts: Vec<String> = Vec::new();
    let mut anthropic_messages: Vec<(String, Vec<Value>)> = Vec::new();

    if let Some(messages) = obj.get("messages").and_then(Value::as_array) {
        for msg in messages {
            let role = msg.get("role").and_then(Value::as_str).unwrap_or("");
            match role {
                "system" | "developer" => {
                    let text = extract_text_from_content(msg.get("content"));
                    if !text.trim().is_empty() {
                        system_parts.push(text);
                    }
                }
                "user" => {
                    let blocks = convert_user_content_to_blocks(msg.get("content"));
                    push_merged_message(&mut anthropic_messages, "user", blocks);
                }
                "assistant" => {
                    let mut blocks = convert_assistant_content_to_blocks(msg.get("content"));
                    if let Some(tool_calls) = msg.get("tool_calls").and_then(Value::as_array) {
                        for (idx, tc) in tool_calls.iter().enumerate() {
                            let id = tc
                                .get("id")
                                .and_then(Value::as_str)
                                .filter(|s| !s.is_empty())
                                .map(ToString::to_string)
                                .unwrap_or_else(|| format!("toolu_{idx}"));
                            let func = tc.get("function");
                            let name = func
                                .and_then(|f| f.get("name"))
                                .and_then(Value::as_str)
                                .unwrap_or("tool");
                            let raw_args = func
                                .and_then(|f| f.get("arguments"))
                                .and_then(Value::as_str)
                                .unwrap_or("{}");
                            let input_val = serde_json::from_str::<Value>(raw_args)
                                .ok()
                                .filter(Value::is_object)
                                .unwrap_or_else(|| Value::Object(Map::new()));
                            blocks.push(json!({
                                "type": "tool_use",
                                "id": id,
                                "name": name,
                                "input": input_val,
                            }));
                        }
                    }
                    if blocks.is_empty() {
                        blocks.push(json!({"type": "text", "text": " "}));
                    }
                    push_merged_message(&mut anthropic_messages, "assistant", blocks);
                }
                "tool" => {
                    let tool_use_id = msg
                        .get("tool_call_id")
                        .and_then(Value::as_str)
                        .unwrap_or("toolu_unknown");
                    let content_text = extract_text_from_content(msg.get("content"));
                    let block = json!({
                        "type": "tool_result",
                        "tool_use_id": tool_use_id,
                        "content": content_text,
                    });
                    push_merged_message(&mut anthropic_messages, "user", vec![block]);
                }
                _ => {}
            }
        }
    }

    if anthropic_messages.is_empty() {
        anthropic_messages.push((
            "user".to_string(),
            vec![json!({"type": "text", "text": " "})],
        ));
    }

    let formatted_messages: Vec<Value> = anthropic_messages
        .into_iter()
        .map(|(role, blocks)| {
            json!({
                "role": role,
                "content": blocks,
            })
        })
        .collect();

    let mut out = Map::new();
    out.insert("model".into(), Value::String(model.to_string()));
    out.insert("max_tokens".into(), Value::Number(max_tokens.into()));
    out.insert("messages".into(), Value::Array(formatted_messages));

    if !system_parts.is_empty() {
        out.insert("system".into(), Value::String(system_parts.join("\n\n")));
    }
    if let Some(stream) = obj.get("stream").and_then(Value::as_bool) {
        out.insert("stream".into(), Value::Bool(stream));
    }
    let has_thinking = obj.get("thinking").is_some();
    if let Some(thinking) = obj.get("thinking") {
        out.insert("thinking".into(), thinking.clone());
    }
    if let Some(output_config) = obj.get("output_config") {
        out.insert("output_config".into(), output_config.clone());
    }
    if !has_thinking {
        if let Some(temp) = obj.get("temperature") {
            if temp.is_number() {
                out.insert("temperature".into(), temp.clone());
            }
        }
    }
    if let Some(top_p) = obj.get("top_p") {
        if top_p.is_number() {
            out.insert("top_p".into(), top_p.clone());
        }
    }
    if let Some(stop) = obj.get("stop") {
        match stop {
            Value::String(s) if !s.is_empty() => {
                out.insert("stop_sequences".into(), json!([s]));
            }
            Value::Array(arr) if !arr.is_empty() => {
                let seqs: Vec<Value> = arr
                    .iter()
                    .filter(|v| v.as_str().is_some_and(|s| !s.is_empty()))
                    .cloned()
                    .collect();
                if !seqs.is_empty() {
                    out.insert("stop_sequences".into(), Value::Array(seqs));
                }
            }
            _ => {}
        }
    }

    // Tools & tool_choice
    let tool_choice_none = obj
        .get("tool_choice")
        .and_then(Value::as_str)
        .is_some_and(|s| s == "none");
    if !tool_choice_none {
        if let Some(tools) = obj.get("tools").and_then(Value::as_array) {
            let mut anthropic_tools = Vec::new();
            for tool in tools {
                let func = tool.get("function").unwrap_or(tool);
                let Some(name) = func.get("name").and_then(Value::as_str) else {
                    continue;
                };
                let mut t = Map::new();
                t.insert("name".into(), Value::String(name.to_string()));
                if let Some(desc) = func.get("description").and_then(Value::as_str) {
                    t.insert("description".into(), Value::String(desc.to_string()));
                }
                let schema = func
                    .get("parameters")
                    .or_else(|| func.get("input_schema"))
                    .cloned()
                    .filter(Value::is_object)
                    .unwrap_or_else(|| json!({"type": "object", "properties": {}}));
                t.insert("input_schema".into(), schema);
                anthropic_tools.push(Value::Object(t));
            }
            if !anthropic_tools.is_empty() {
                out.insert("tools".into(), Value::Array(anthropic_tools));
                if let Some(tc) = obj.get("tool_choice") {
                    if let Some(mapped) = map_tool_choice(tc) {
                        out.insert("tool_choice".into(), mapped);
                    }
                }
            }
        }
    }

    serde_json::to_vec(&Value::Object(out))
        .map_err(|e| CoreError::Proxy(format!("failed to serialize Anthropic messages body: {e}")))
}

fn push_merged_message(out: &mut Vec<(String, Vec<Value>)>, role: &str, mut blocks: Vec<Value>) {
    if blocks.is_empty() {
        return;
    }
    if let Some((last_role, last_blocks)) = out.last_mut() {
        if last_role == role {
            last_blocks.append(&mut blocks);
            return;
        }
    }
    out.push((role.to_string(), blocks));
}

fn extract_text_from_content(content: Option<&Value>) -> String {
    match content {
        Some(Value::String(s)) => s.clone(),
        Some(Value::Array(arr)) => arr
            .iter()
            .filter_map(|part| {
                if let Some(s) = part.as_str() {
                    return Some(s.to_string());
                }
                if part.get("type").and_then(Value::as_str) == Some("text") {
                    return part.get("text").and_then(Value::as_str).map(ToString::to_string);
                }
                None
            })
            .collect::<Vec<_>>()
            .join("\n"),
        Some(Value::Null) | None => String::new(),
        Some(other) => other.to_string(),
    }
}

fn convert_user_content_to_blocks(content: Option<&Value>) -> Vec<Value> {
    match content {
        Some(Value::String(s)) => {
            if s.is_empty() {
                vec![json!({"type": "text", "text": " "})]
            } else {
                vec![json!({"type": "text", "text": s})]
            }
        }
        Some(Value::Array(arr)) => {
            let mut blocks = Vec::new();
            for part in arr {
                match part.get("type").and_then(Value::as_str) {
                    Some("text") => {
                        if let Some(t) = part.get("text").and_then(Value::as_str) {
                            if !t.is_empty() {
                                blocks.push(json!({"type": "text", "text": t}));
                            }
                        }
                    }
                    Some("image_url") => {
                        let url = part
                            .get("image_url")
                            .and_then(|iu| iu.get("url").or(Some(iu)))
                            .and_then(Value::as_str)
                            .unwrap_or("");
                        if let Some(rest) = url.strip_prefix("data:") {
                            if let Some((meta, data)) = rest.split_once(',') {
                                let media_type = meta
                                    .split(';')
                                    .next()
                                    .filter(|m| !m.is_empty())
                                    .unwrap_or("image/png");
                                blocks.push(json!({
                                    "type": "image",
                                    "source": {
                                        "type": "base64",
                                        "media_type": media_type,
                                        "data": data,
                                    }
                                }));
                            }
                        } else if url.starts_with("https://") || url.starts_with("http://") {
                            blocks.push(json!({
                                "type": "image",
                                "source": {
                                    "type": "url",
                                    "url": url,
                                }
                            }));
                        }
                    }
                    _ => {
                        if let Some(t) = part.get("text").and_then(Value::as_str) {
                            if !t.is_empty() {
                                blocks.push(json!({"type": "text", "text": t}));
                            }
                        }
                    }
                }
            }
            if blocks.is_empty() {
                blocks.push(json!({"type": "text", "text": " "}));
            }
            blocks
        }
        _ => vec![json!({"type": "text", "text": " "})],
    }
}

fn convert_assistant_content_to_blocks(content: Option<&Value>) -> Vec<Value> {
    match content {
        Some(Value::String(s)) if !s.is_empty() => vec![json!({"type": "text", "text": s})],
        Some(Value::Array(arr)) => arr
            .iter()
            .filter_map(|part| {
                if part.get("type").and_then(Value::as_str) == Some("text") {
                    part.get("text")
                        .and_then(Value::as_str)
                        .filter(|t| !t.is_empty())
                        .map(|t| json!({"type": "text", "text": t}))
                } else {
                    None
                }
            })
            .collect(),
        _ => Vec::new(),
    }
}

fn map_tool_choice(tc: &Value) -> Option<Value> {
    if let Some(s) = tc.as_str() {
        return match s {
            "auto" => Some(json!({"type": "auto"})),
            "required" => Some(json!({"type": "any"})),
            _ => None,
        };
    }
    if let Some(obj) = tc.as_object() {
        if obj.get("type").and_then(Value::as_str) == Some("function") {
            if let Some(name) = obj
                .get("function")
                .and_then(|f| f.get("name"))
                .and_then(Value::as_str)
            {
                return Some(json!({"type": "tool", "name": name}));
            }
        }
    }
    None
}

fn map_stop_reason(reason: Option<&str>) -> &'static str {
    match reason {
        Some("tool_use") => "tool_calls",
        Some("max_tokens") => "length",
        _ => "stop",
    }
}

fn extract_anthropic_usage(usage_obj: &Map<String, Value>) -> SseUsageStats {
    let input = usage_obj
        .get("input_tokens")
        .and_then(Value::as_u64)
        .unwrap_or(0);
    let cache_create = usage_obj
        .get("cache_creation_input_tokens")
        .and_then(Value::as_u64)
        .unwrap_or(0);
    let cache_read = usage_obj
        .get("cache_read_input_tokens")
        .and_then(Value::as_u64)
        .unwrap_or(0);
    let prompt_tokens = input
        .saturating_add(cache_create)
        .saturating_add(cache_read) as u32;
    let completion_tokens = usage_obj
        .get("output_tokens")
        .and_then(Value::as_u64)
        .unwrap_or(0) as u32;
    SseUsageStats {
        prompt_tokens,
        completion_tokens,
        total_tokens: prompt_tokens.saturating_add(completion_tokens),
        estimated: false,
    }
}

/// Converts a non-streaming Anthropic Messages API JSON response into an OpenAI Chat Completion JSON response.
pub fn anthropic_messages_to_openai_chat(
    anthropic_json: &[u8],
    fallback_model: &str,
) -> CoreResult<(Vec<u8>, Option<SseUsageStats>)> {
    let root: Value = serde_json::from_slice(anthropic_json)
        .map_err(|e| CoreError::Proxy(format!("invalid Anthropic response JSON: {e}")))?;

    if root.get("type").and_then(Value::as_str) == Some("error") {
        let err = root.get("error").cloned().unwrap_or_else(|| json!({"message": "upstream error"}));
        let wrapped = json!({ "error": err });
        return Ok((
            serde_json::to_vec(&wrapped).unwrap_or_else(|_| anthropic_json.to_vec()),
            None,
        ));
    }

    let id = root
        .get("id")
        .and_then(Value::as_str)
        .unwrap_or("chatcmpl-anthropic");
    let model = root
        .get("model")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .unwrap_or(fallback_model);
    let finish_reason = map_stop_reason(root.get("stop_reason").and_then(Value::as_str));

    let mut text_parts: Vec<String> = Vec::new();
    let mut thinking_parts: Vec<String> = Vec::new();
    let mut tool_calls: Vec<Value> = Vec::new();

    if let Some(content) = root.get("content").and_then(Value::as_array) {
        for block in content {
            match block.get("type").and_then(Value::as_str) {
                Some("text") => {
                    if let Some(t) = block.get("text").and_then(Value::as_str) {
                        text_parts.push(t.to_string());
                    }
                }
                Some("thinking") => {
                    if let Some(t) = block.get("thinking").and_then(Value::as_str) {
                        thinking_parts.push(t.to_string());
                    }
                }
                Some("tool_use") => {
                    let call_id = block
                        .get("id")
                        .and_then(Value::as_str)
                        .unwrap_or("call_0");
                    let name = block
                        .get("name")
                        .and_then(Value::as_str)
                        .unwrap_or("tool");
                    let args = block
                        .get("input")
                        .map(|v| serde_json::to_string(v).unwrap_or_else(|_| "{}".into()))
                        .unwrap_or_else(|| "{}".into());
                    tool_calls.push(json!({
                        "id": call_id,
                        "type": "function",
                        "function": {
                            "name": name,
                            "arguments": args,
                        }
                    }));
                }
                _ => {}
            }
        }
    }

    let mut message = Map::new();
    message.insert("role".into(), Value::String("assistant".into()));
    let joined_text = text_parts.join("");
    if joined_text.is_empty() && !tool_calls.is_empty() {
        message.insert("content".into(), Value::Null);
    } else {
        message.insert("content".into(), Value::String(joined_text));
    }
    if !thinking_parts.is_empty() {
        message.insert(
            "reasoning_content".into(),
            Value::String(thinking_parts.join("")),
        );
    }
    if !tool_calls.is_empty() {
        message.insert("tool_calls".into(), Value::Array(tool_calls));
    }

    let usage_stats = root
        .get("usage")
        .and_then(Value::as_object)
        .map(extract_anthropic_usage)
        .filter(|u| u.total_tokens > 0 || u.prompt_tokens > 0 || u.completion_tokens > 0);

    let created = chrono::Utc::now().timestamp();
    let mut response = json!({
        "id": id,
        "object": "chat.completion",
        "created": created,
        "model": model,
        "choices": [{
            "index": 0,
            "message": Value::Object(message),
            "finish_reason": finish_reason,
        }],
    });
    if let Some(u) = usage_stats {
        response["usage"] = json!({
            "prompt_tokens": u.prompt_tokens,
            "completion_tokens": u.completion_tokens,
            "total_tokens": u.total_tokens,
        });
    }

    let bytes = serde_json::to_vec(&response)
        .map_err(|e| CoreError::Proxy(format!("failed to serialize OpenAI chat response: {e}")))?;
    Ok((bytes, usage_stats))
}

/// Stateful streaming translator converting Anthropic Messages SSE events into OpenAI Chat Completions SSE chunks.
pub struct AnthropicToOpenAiSseTranslator {
    line_buf: Vec<u8>,
    id: String,
    model: String,
    created: i64,
    prompt_tokens: u32,
    completion_tokens: u32,
    block_to_tool_index: HashMap<u64, u64>,
    next_tool_index: u64,
    sent_role: bool,
    sent_finish: bool,
    sent_done: bool,
}

impl AnthropicToOpenAiSseTranslator {
    #[must_use]
    pub fn new(fallback_model: impl Into<String>) -> Self {
        Self {
            line_buf: Vec::new(),
            id: "chatcmpl-anthropic".to_string(),
            model: fallback_model.into(),
            created: chrono::Utc::now().timestamp(),
            prompt_tokens: 0,
            completion_tokens: 0,
            block_to_tool_index: HashMap::new(),
            next_tool_index: 0,
            sent_role: false,
            sent_finish: false,
            sent_done: false,
        }
    }

    #[must_use]
    pub fn saw_done(&self) -> bool {
        self.sent_done
    }

    #[must_use]
    pub fn latest_usage(&self) -> Option<SseUsageStats> {
        let total = self.prompt_tokens.saturating_add(self.completion_tokens);
        if total == 0 {
            None
        } else {
            Some(SseUsageStats {
                prompt_tokens: self.prompt_tokens,
                completion_tokens: self.completion_tokens,
                total_tokens: total,
                estimated: false,
            })
        }
    }

    pub fn push_chunk(&mut self, bytes: &[u8]) -> Vec<u8> {
        self.line_buf.extend_from_slice(bytes);
        let mut out = Vec::new();
        while let Some(pos) = self.line_buf.iter().position(|&b| b == b'\n') {
            let line_bytes: Vec<u8> = self.line_buf.drain(..=pos).collect();
            self.process_line(&line_bytes, &mut out);
        }
        out
    }

    pub fn finish(&mut self) -> Vec<u8> {
        let mut out = Vec::new();
        if !self.line_buf.is_empty() {
            let tail = std::mem::take(&mut self.line_buf);
            self.process_line(&tail, &mut out);
        }
        if !self.sent_done {
            self.sent_done = true;
            out.extend_from_slice(b"data: [DONE]\n\n");
        }
        out
    }

    fn emit_chunk(&self, delta: Value, finish_reason: Option<&str>, usage: Option<SseUsageStats>, out: &mut Vec<u8>) {
        let mut chunk = json!({
            "id": self.id,
            "object": "chat.completion.chunk",
            "created": self.created,
            "model": self.model,
            "choices": [{
                "index": 0,
                "delta": delta,
                "finish_reason": finish_reason,
            }],
        });
        if let Some(u) = usage {
            chunk["usage"] = json!({
                "prompt_tokens": u.prompt_tokens,
                "completion_tokens": u.completion_tokens,
                "total_tokens": u.total_tokens,
            });
        }
        if let Ok(line) = serde_json::to_string(&chunk) {
            out.extend_from_slice(b"data: ");
            out.extend_from_slice(line.as_bytes());
            out.extend_from_slice(b"\n\n");
        }
    }

    fn process_line(&mut self, line_bytes: &[u8], out: &mut Vec<u8>) {
        let line = String::from_utf8_lossy(line_bytes);
        let trimmed = line.trim();
        let Some(data) = trimmed.strip_prefix("data:") else {
            return;
        };
        let payload = data.trim();
        if payload.is_empty() || payload == "[DONE]" {
            return;
        }
        let Ok(ev) = serde_json::from_str::<Value>(payload) else {
            return;
        };
        match ev.get("type").and_then(Value::as_str).unwrap_or("") {
            "message_start" => {
                if let Some(msg) = ev.get("message") {
                    if let Some(id) = msg.get("id").and_then(Value::as_str) {
                        self.id = id.to_string();
                    }
                    if let Some(model) = msg.get("model").and_then(Value::as_str) {
                        if !model.is_empty() {
                            self.model = model.to_string();
                        }
                    }
                    if let Some(usage) = msg.get("usage").and_then(Value::as_object) {
                        let u = extract_anthropic_usage(usage);
                        self.prompt_tokens = u.prompt_tokens;
                        if u.completion_tokens > 0 {
                            self.completion_tokens = u.completion_tokens;
                        }
                    }
                }
                if !self.sent_role {
                    self.sent_role = true;
                    self.emit_chunk(json!({"role": "assistant", "content": ""}), None, None, out);
                }
            }
            "content_block_start" => {
                let block_index = ev.get("index").and_then(Value::as_u64).unwrap_or(0);
                if let Some(cb) = ev.get("content_block") {
                    if cb.get("type").and_then(Value::as_str) == Some("tool_use") {
                        let tc_idx = self.next_tool_index;
                        self.next_tool_index += 1;
                        self.block_to_tool_index.insert(block_index, tc_idx);
                        let id = cb.get("id").and_then(Value::as_str).unwrap_or("call_0");
                        let name = cb.get("name").and_then(Value::as_str).unwrap_or("tool");
                        self.emit_chunk(
                            json!({
                                "tool_calls": [{
                                    "index": tc_idx,
                                    "id": id,
                                    "type": "function",
                                    "function": {
                                        "name": name,
                                        "arguments": "",
                                    }
                                }]
                            }),
                            None,
                            None,
                            out,
                        );
                    }
                }
            }
            "content_block_delta" => {
                let block_index = ev.get("index").and_then(Value::as_u64).unwrap_or(0);
                let Some(delta) = ev.get("delta") else {
                    return;
                };
                match delta.get("type").and_then(Value::as_str).unwrap_or("") {
                    "text_delta" => {
                        if let Some(text) = delta.get("text").and_then(Value::as_str) {
                            if !text.is_empty() {
                                self.emit_chunk(json!({"content": text}), None, None, out);
                            }
                        }
                    }
                    "thinking_delta" => {
                        if let Some(thinking) = delta.get("thinking").and_then(Value::as_str) {
                            if !thinking.is_empty() {
                                self.emit_chunk(
                                    json!({"reasoning_content": thinking}),
                                    None,
                                    None,
                                    out,
                                );
                            }
                        }
                    }
                    "input_json_delta" => {
                        if let Some(partial) = delta.get("partial_json").and_then(Value::as_str) {
                            if !partial.is_empty() {
                                let tc_idx = self
                                    .block_to_tool_index
                                    .get(&block_index)
                                    .copied()
                                    .unwrap_or(0);
                                self.emit_chunk(
                                    json!({
                                        "tool_calls": [{
                                            "index": tc_idx,
                                            "function": {
                                                "arguments": partial,
                                            }
                                        }]
                                    }),
                                    None,
                                    None,
                                    out,
                                );
                            }
                        }
                    }
                    _ => {}
                }
            }
            "message_delta" => {
                if let Some(usage) = ev.get("usage").and_then(Value::as_object) {
                    if let Some(out_toks) = usage.get("output_tokens").and_then(Value::as_u64) {
                        self.completion_tokens = out_toks as u32;
                    }
                    if let Some(in_toks) = usage.get("input_tokens").and_then(Value::as_u64) {
                        if in_toks > 0 {
                            self.prompt_tokens = in_toks as u32;
                        }
                    }
                }
                let stop_reason = ev
                    .get("delta")
                    .and_then(|d| d.get("stop_reason"))
                    .and_then(Value::as_str);
                let finish_reason = map_stop_reason(stop_reason);
                self.sent_finish = true;
                self.emit_chunk(json!({}), Some(finish_reason), self.latest_usage(), out);
            }
            "message_stop" => {
                if !self.sent_finish {
                    self.sent_finish = true;
                    self.emit_chunk(json!({}), Some("stop"), self.latest_usage(), out);
                }
                if !self.sent_done {
                    self.sent_done = true;
                    out.extend_from_slice(b"data: [DONE]\n\n");
                }
            }
            "error" => {
                let err = ev
                    .get("error")
                    .cloned()
                    .unwrap_or_else(|| json!({"message": "upstream stream error"}));
                if let Ok(line) = serde_json::to_string(&json!({"error": err})) {
                    out.extend_from_slice(b"data: ");
                    out.extend_from_slice(line.as_bytes());
                    out.extend_from_slice(b"\n\n");
                }
            }
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn openai_chat_to_anthropic_messages_merges_consecutive_tool_results_and_maps_tools() {
        let openai_req = json!({
            "model": "anthropic/claude-sonnet-4-5",
            "max_tokens": 2048,
            "stream": false,
            "messages": [
                {"role": "system", "content": "You are Dictator."},
                {"role": "user", "content": "Check files and time."},
                {
                    "role": "assistant",
                    "content": "Checking now.",
                    "tool_calls": [
                        {"id": "call_1", "type": "function", "function": {"name": "list_files", "arguments": "{\"path\":\".\"}"}},
                        {"id": "call_2", "type": "function", "function": {"name": "get_time", "arguments": "{}"}}
                    ]
                },
                {"role": "tool", "tool_call_id": "call_1", "content": "a.txt\nb.txt"},
                {"role": "tool", "tool_call_id": "call_2", "content": "12:00"}
            ],
            "tools": [{
                "type": "function",
                "function": {
                    "name": "list_files",
                    "description": "List files",
                    "parameters": {"type": "object", "properties": {"path": {"type": "string"}}}
                }
            }],
            "tool_choice": "auto"
        });

        let translated = openai_chat_to_anthropic_messages(
            openai_req.to_string().as_bytes(),
            true,
            4096,
        )
        .expect("translation should succeed");
        let parsed: Value = serde_json::from_slice(&translated).unwrap();
        assert_eq!(parsed["model"], "claude-sonnet-4-5");
        assert_eq!(parsed["system"], "You are Dictator.");
        assert_eq!(parsed["max_tokens"], 2048);
        assert_eq!(parsed["tools"][0]["name"], "list_files");
        assert_eq!(parsed["tool_choice"]["type"], "auto");

        let msgs = parsed["messages"].as_array().unwrap();
        // user -> assistant -> single merged user message with 2 tool_result blocks
        assert_eq!(msgs.len(), 3);
        assert_eq!(msgs[1]["role"], "assistant");
        assert_eq!(msgs[1]["content"].as_array().unwrap().len(), 3);
        assert_eq!(msgs[2]["role"], "user");
        let tool_results = msgs[2]["content"].as_array().unwrap();
        assert_eq!(tool_results.len(), 2);
        assert_eq!(tool_results[0]["type"], "tool_result");
        assert_eq!(tool_results[0]["tool_use_id"], "call_1");
        assert_eq!(tool_results[1]["tool_use_id"], "call_2");
    }

    #[test]
    fn anthropic_messages_to_openai_chat_translates_text_thinking_tools_and_usage() {
        let anthropic_resp = json!({
            "id": "msg_123",
            "type": "message",
            "role": "assistant",
            "model": "claude-sonnet-4-5",
            "content": [
                {"type": "thinking", "thinking": "Let me think."},
                {"type": "text", "text": "Hello!"},
                {"type": "tool_use", "id": "toolu_1", "name": "ping", "input": {"host": "1.1.1.1"}}
            ],
            "stop_reason": "tool_use",
            "usage": {
                "input_tokens": 100,
                "cache_read_input_tokens": 50,
                "output_tokens": 25
            }
        });
        let (bytes, usage) = anthropic_messages_to_openai_chat(
            anthropic_resp.to_string().as_bytes(),
            "claude-sonnet-4-5",
        )
        .expect("response translation should succeed");
        let parsed: Value = serde_json::from_slice(&bytes).unwrap();
        assert_eq!(parsed["choices"][0]["finish_reason"], "tool_calls");
        assert_eq!(parsed["choices"][0]["message"]["content"], "Hello!");
        assert_eq!(parsed["choices"][0]["message"]["reasoning_content"], "Let me think.");
        assert_eq!(parsed["choices"][0]["message"]["tool_calls"][0]["id"], "toolu_1");
        assert_eq!(parsed["choices"][0]["message"]["tool_calls"][0]["function"]["name"], "ping");
        let u = usage.expect("usage expected");
        assert_eq!(u.prompt_tokens, 150);
        assert_eq!(u.completion_tokens, 25);
        assert_eq!(u.total_tokens, 175);
    }

    #[test]
    fn anthropic_sse_translator_emits_openai_chunks_tools_usage_and_done() {
        let sse_input = concat!(
            "event: message_start\n",
            "data: {\"type\":\"message_start\",\"message\":{\"id\":\"msg_sse_1\",\"model\":\"claude-sonnet-4-5\",\"usage\":{\"input_tokens\":120,\"output_tokens\":1}}}\n\n",
            "event: content_block_delta\n",
            "data: {\"type\":\"content_block_delta\",\"index\":0,\"delta\":{\"type\":\"thinking_delta\",\"thinking\":\"Plan...\"}}\n\n",
            "event: content_block_delta\n",
            "data: {\"type\":\"content_block_delta\",\"index\":1,\"delta\":{\"type\":\"text_delta\",\"text\":\"Hi there\"}}\n\n",
            "event: content_block_start\n",
            "data: {\"type\":\"content_block_start\",\"index\":2,\"content_block\":{\"type\":\"tool_use\",\"id\":\"toolu_9\",\"name\":\"read_file\",\"input\":{}}}\n\n",
            "event: content_block_delta\n",
            "data: {\"type\":\"content_block_delta\",\"index\":2,\"delta\":{\"type\":\"input_json_delta\",\"partial_json\":\"{\\\"path\\\":\\\"a.rs\\\"}\"}}\n\n",
            "event: message_delta\n",
            "data: {\"type\":\"message_delta\",\"delta\":{\"stop_reason\":\"tool_use\"},\"usage\":{\"output_tokens\":40}}\n\n",
            "event: message_stop\n",
            "data: {\"type\":\"message_stop\"}\n\n"
        );
        let mut tr = AnthropicToOpenAiSseTranslator::new("claude-sonnet-4-5");
        let mut out = tr.push_chunk(sse_input.as_bytes());
        out.extend_from_slice(&tr.finish());
        let text = String::from_utf8(out).unwrap();

        assert!(text.contains("\"reasoning_content\":\"Plan...\""));
        assert!(text.contains("\"content\":\"Hi there\""));
        assert!(text.contains("\"name\":\"read_file\""));
        assert!(text.contains("\"finish_reason\":\"tool_calls\""));
        assert!(text.contains("\"total_tokens\":160"));
        assert!(text.contains("data: [DONE]"));
        assert!(tr.saw_done());
        let u = tr.latest_usage().expect("usage recorded");
        assert_eq!(u.prompt_tokens, 120);
        assert_eq!(u.completion_tokens, 40);
        assert_eq!(u.total_tokens, 160);
    }
}

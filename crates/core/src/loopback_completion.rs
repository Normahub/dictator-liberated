use std::collections::BTreeMap;
use std::time::Duration;

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::config::{HarnessConfig, ReasoningEffort};
use crate::error::{CoreError, CoreResult};
use crate::proxy::{HostHttpProxy, ProxyHttpRequest};

pub const DEFAULT_LOOPBACK_MAX_TOKENS: u32 = 60;
pub const DEFAULT_LOOPBACK_TIMEOUT_SECS: u64 = 25;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LoopbackCompletionRequest {
    pub system_prompt: String,
    pub user_prompt: String,
    pub max_tokens: u32,
    pub timeout_secs: u64,
    pub reasoning_effort: ReasoningEffort,
    pub model_override: Option<String>,
    pub prompt_cache_key: Option<String>,
}

impl Default for LoopbackCompletionRequest {
    fn default() -> Self {
        Self {
            system_prompt: String::new(),
            user_prompt: String::new(),
            max_tokens: DEFAULT_LOOPBACK_MAX_TOKENS,
            timeout_secs: DEFAULT_LOOPBACK_TIMEOUT_SECS,
            reasoning_effort: ReasoningEffort::Low,
            model_override: None,
            prompt_cache_key: None,
        }
    }
}

/// Internal fast-completion loopback endpoint invoking `HostHttpProxy` directly over an anonymous local duplex channel.
pub async fn run_loopback_completion(
    proxy: &HostHttpProxy,
    config: &HarnessConfig,
    req: &LoopbackCompletionRequest,
    mut on_delta: Option<&mut (dyn FnMut(&str) + Send)>,
) -> CoreResult<String> {
    let model = req
        .model_override
        .clone()
        .unwrap_or_else(|| "fast".to_string());

    let mut messages = Vec::new();
    if !req.system_prompt.is_empty() {
        messages.push(serde_json::json!({"role": "system", "content": req.system_prompt}));
    }
    messages.push(serde_json::json!({"role": "user", "content": req.user_prompt}));

    let mut payload = serde_json::json!({
        "model": model,
        "messages": messages,
        "max_tokens": req.max_tokens,
        "reasoning_effort": req.reasoning_effort.as_str(),
    });
    if let Some(key) = &req.prompt_cache_key {
        if let Some(obj) = payload.as_object_mut() {
            obj.insert("prompt_cache_key".into(), Value::String(key.clone()));
        }
    }

    let proxy_req = ProxyHttpRequest {
        method: "POST".into(),
        path: "/v1/chat/completions".into(),
        query: None,
        headers: BTreeMap::from([("Content-Type".into(), "application/json".into())]),
        body: serde_json::to_vec(&payload)?,
        peer_port: 800,
    };

    let timeout = Duration::from_secs(req.timeout_secs.max(1));
    let resp = tokio::time::timeout(timeout, proxy.handle_request(&proxy_req, config))
        .await
        .map_err(|_| CoreError::Timeout("loopback completion timed out".into()))?;

    if resp.status >= 500 {
        return Err(CoreError::Proxy(format!(
            "retryable upstream HTTP {}",
            resp.status
        )));
    }
    if resp.status >= 400 {
        return Err(CoreError::Proxy(format!(
            "loopback completion rejected with HTTP {}: {}",
            resp.status,
            String::from_utf8_lossy(&resp.body)
        )));
    }

    let raw_str = String::from_utf8_lossy(&resp.body);
    let reply = parse_sse_or_json_completion(&raw_str, &mut on_delta)?;
    if reply.trim().is_empty() {
        return Err(CoreError::Proxy("retryable empty completion reply".into()));
    }
    Ok(reply)
}

pub fn parse_sse_or_json_completion(
    raw: &str,
    on_delta: &mut Option<&mut (dyn FnMut(&str) + Send)>,
) -> CoreResult<String> {
    if raw.contains("data:") {
        let mut combined = String::new();
        for line in raw.lines() {
            let Some(data) = line.strip_prefix("data:") else {
                continue;
            };
            let trimmed = data.trim();
            if trimmed.is_empty() || trimmed == "[DONE]" {
                continue;
            }
            let val: Value = serde_json::from_str(trimmed)
                .map_err(|e| CoreError::Proxy(format!("SSE JSON error: {e}")))?;
            if val.get("error").is_some() {
                return Err(CoreError::Proxy("SSE stream returned error payload".into()));
            }
            if let Some(delta) = val
                .get("choices")
                .and_then(Value::as_array)
                .and_then(|c| c.first())
                .and_then(|c| c.get("delta"))
                .and_then(|d| d.get("content"))
                .and_then(Value::as_str)
            {
                combined.push_str(delta);
                if let Some(cb) = on_delta.as_deref_mut() {
                    cb(delta);
                }
            }
        }
        return Ok(combined);
    }

    let val: Value = serde_json::from_str(raw)?;
    if let Some(text) = val
        .get("choices")
        .and_then(Value::as_array)
        .and_then(|c| c.first())
        .and_then(|c| c.get("message"))
        .and_then(|m| m.get("content"))
        .and_then(Value::as_str)
    {
        if let Some(cb) = on_delta.as_deref_mut() {
            cb(text);
        }
        return Ok(text.to_string());
    }
    Err(CoreError::Proxy(
        "missing choices[0].message.content".into(),
    ))
}

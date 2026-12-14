use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;
use std::time::Instant;

use async_trait::async_trait;
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use tokio::sync::Mutex;

use crate::config::{HarnessConfig, TelegramPolicy};
use crate::error::{CoreError, CoreResult};
use crate::injection_guard::{
    fence_untrusted_content, generate_fence_nonce_12hex, PromptInjectionGuard,
};
use crate::permissions_v2::{evaluate_telegram_action, ActionVerdict, SingleWinnerLock};
use crate::tool_catalog::{ToolServiceKind, V1SupportStatus};

pub const RESERVED_HOST_PARAM_KEYS: [&str; 9] = [
    "__host_meta",
    "__host_taint",
    "__host_attribution",
    "__host_redirect_gate",
    "__trusted_caller",
    "__bypass_guard",
    "confirm_token",
    "host_override",
    "bypass_policy",
];

pub const TELEGRAM_PREFIXES_TO_STRIP: [&str; 4] = ["tg_", "telegram_", "bot_", "client_"];
pub const BATCH_NAME_SYNONYMS: [&str; 4] = ["tool", "name", "tool_name", "action"];
pub const BATCH_ARGS_SYNONYMS: [&str; 4] = ["args", "arguments", "params", "input"];

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct SchemaCoercionRules {
    pub numeric_bounds: BTreeMap<String, (f64, f64)>,
    pub max_items: BTreeMap<String, usize>,
    pub count_or_flag_fields: BTreeSet<String>,
    pub strip_telegram_prefix_on_fields: BTreeSet<String>,
    pub batch_array_fields: BTreeSet<String>,
}

/// Recursively relaxes strict JSON Schema constraints for permissive model tool-calling APIs (Ch 11.1.2).
#[must_use]
pub fn relax_json_schema(schema: &Value, rules: &SchemaCoercionRules) -> Value {
    relax_value(schema, None, rules)
}

fn relax_value(val: &Value, prop_name: Option<&str>, rules: &SchemaCoercionRules) -> Value {
    let Some(obj) = val.as_object() else {
        return val.clone();
    };
    let mut out = Map::new();
    let mut notes = Vec::new();

    if let Some(min) = obj.get("minimum") {
        notes.push(format!("min {min}"));
    }
    if let Some(max) = obj.get("maximum") {
        notes.push(format!("max {max}"));
    }
    if let Some(max_items) = obj.get("maxItems") {
        notes.push(format!("max {max_items} items"));
    }

    for (k, v) in obj {
        if matches!(k.as_str(), "minimum" | "maximum" | "maxItems") {
            continue;
        }
        if k == "properties" {
            if let Some(props) = v.as_object() {
                let mut new_props = Map::new();
                for (pk, pv) in props {
                    let mut relaxed_prop = relax_value(pv, Some(pk), rules);
                    if rules.count_or_flag_fields.contains(pk) {
                        if let Some(pobj) = relaxed_prop.as_object_mut() {
                            pobj.insert("type".into(), serde_json::json!(["integer", "boolean"]));
                        }
                    }
                    new_props.insert(pk.clone(), relaxed_prop);
                }
                out.insert(k.clone(), Value::Object(new_props));
                continue;
            }
        }
        if k == "items" && prop_name.is_some_and(|p| rules.batch_array_fields.contains(p)) {
            let mut item_relaxed = relax_value(v, None, rules);
            if let Some(iobj) = item_relaxed.as_object_mut() {
                iobj.remove("required");
            }
            out.insert(k.clone(), item_relaxed);
            continue;
        }
        out.insert(k.clone(), relax_value(v, None, rules));
    }

    if !notes.is_empty() {
        let note_str = format!("({})", notes.join(", "));
        let updated_desc = match out.get("description").and_then(Value::as_str) {
            Some(prev) if !prev.is_empty() => format!("{prev} {note_str}"),
            _ => note_str,
        };
        out.insert("description".into(), Value::String(updated_desc));
    }
    Value::Object(out)
}

/// Normalizes and coerces tool arguments before dispatch (Ch 11.1.2).
#[must_use]
pub fn coerce_tool_arguments(args: &Value, rules: &SchemaCoercionRules) -> Value {
    let Some(obj) = args.as_object() else {
        return args.clone();
    };
    let mut out = Map::new();
    for (k, v) in obj {
        if rules.count_or_flag_fields.contains(k) && v == &Value::Bool(true) {
            // Strip boolean `true` on count-or-flag fields so server applies count default cleanly.
            continue;
        }
        let coerced = if rules.batch_array_fields.contains(k) {
            if let Some(arr) = v.as_array() {
                let capped = rules.max_items.get(k).copied().unwrap_or(arr.len());
                Value::Array(
                    arr.iter()
                        .take(capped)
                        .map(|item| normalize_batch_item(item, rules))
                        .collect(),
                )
            } else {
                v.clone()
            }
        } else if let Some(arr) = v.as_array() {
            let capped = rules.max_items.get(k).copied().unwrap_or(arr.len());
            Value::Array(
                arr.iter()
                    .take(capped)
                    .map(|item| coerce_tool_arguments(item, rules))
                    .collect(),
            )
        } else if let Some((min, max)) = rules.numeric_bounds.get(k) {
            clamp_numeric_value(v, *min, *max)
        } else if rules.strip_telegram_prefix_on_fields.contains(k) {
            if let Some(s) = v.as_str() {
                Value::String(strip_telegram_tool_prefix(s).to_string())
            } else {
                v.clone()
            }
        } else if v.is_object() {
            coerce_tool_arguments(v, rules)
        } else {
            v.clone()
        };
        out.insert(k.clone(), coerced);
    }
    Value::Object(out)
}

fn clamp_numeric_value(v: &Value, min: f64, max: f64) -> Value {
    if v.is_boolean() {
        return v.clone();
    }
    let parsed = match v {
        Value::Number(n) => n.as_f64(),
        Value::String(s) => s.trim().parse::<f64>().ok(),
        _ => None,
    };
    let Some(num) = parsed.filter(|f| f.is_finite()) else {
        return v.clone();
    };
    let clamped = num.clamp(min, max);
    if min.fract() == 0.0 && max.fract() == 0.0 && clamped.fract() == 0.0 {
        Value::Number((clamped as i64).into())
    } else if let Some(n) = serde_json::Number::from_f64(clamped) {
        Value::Number(n)
    } else {
        v.clone()
    }
}

fn normalize_batch_item(item: &Value, rules: &SchemaCoercionRules) -> Value {
    let Some(obj) = item.as_object() else {
        return item.clone();
    };
    let mut out = Map::new();
    let mut canonical_tool: Option<String> = None;
    let mut canonical_args: Option<Value> = None;

    for key in BATCH_NAME_SYNONYMS {
        if let Some(val) = obj.get(key).and_then(Value::as_str) {
            canonical_tool = Some(strip_telegram_tool_prefix(val).to_string());
            break;
        }
    }
    for key in BATCH_ARGS_SYNONYMS {
        if let Some(val) = obj.get(key) {
            canonical_args = Some(coerce_tool_arguments(val, rules));
            break;
        }
    }
    if let Some(t) = canonical_tool {
        out.insert("tool".into(), Value::String(t));
    }
    if let Some(a) = canonical_args {
        out.insert("args".into(), a);
    }
    for (k, v) in obj {
        if BATCH_NAME_SYNONYMS.contains(&k.as_str()) || BATCH_ARGS_SYNONYMS.contains(&k.as_str()) {
            continue;
        }
        out.insert(k.clone(), coerce_tool_arguments(v, rules));
    }
    Value::Object(out)
}

#[must_use]
pub fn strip_telegram_tool_prefix(name: &str) -> &str {
    let trimmed = name.trim();
    for prefix in TELEGRAM_PREFIXES_TO_STRIP {
        if let Some(stripped) = trimmed.strip_prefix(prefix) {
            return stripped;
        }
    }
    trimmed
}

pub fn strip_reserved_host_params(args: &mut Value) {
    match args {
        Value::Object(obj) => {
            for key in RESERVED_HOST_PARAM_KEYS {
                obj.remove(key);
            }
            for val in obj.values_mut() {
                strip_reserved_host_params(val);
            }
        }
        Value::Array(arr) => {
            for item in arr.iter_mut() {
                strip_reserved_host_params(item);
            }
        }
        _ => {}
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum InvocationKind {
    DirectUser,
    Agent {
        session_key: String,
        chat_id: String,
        is_secret_chat: bool,
        from_background_hook: bool,
    },
}

#[derive(Debug, Clone)]
pub struct ToolExecutionRequest {
    pub service: ToolServiceKind,
    pub tool_name: String,
    pub arguments: Value,
    pub invocation: InvocationKind,
    pub is_durable_state_mutation: bool,
    pub marks_private_data: bool,
    pub marks_outside_data: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ToolExecutionResponse {
    pub output: Value,
    pub duration_ms: u64,
    pub fenced: bool,
    pub redirect_gate_token: Option<String>,
    pub extracted_urls: Vec<String>,
}

#[async_trait]
pub trait ToolServiceHandler: Send + Sync {
    async fn execute(&self, tool_name: &str, args: Value) -> CoreResult<Value>;
}

pub trait ScopedCallFilter: Send + Sync {
    fn filter_call(
        &self,
        service: ToolServiceKind,
        tool_name: &str,
        args: Value,
    ) -> CoreResult<Value>;
    fn filter_reply(
        &self,
        service: ToolServiceKind,
        tool_name: &str,
        output: Value,
    ) -> CoreResult<Value>;
}

/// Central tool router enforcing v1 exclusions, Schema v2 permissions,
/// schema coercion, and Prompt-Injection Guard taint/fencing/redirect-gate cleanup (Ch 11.1.3).
pub struct ToolRouter {
    handlers: BTreeMap<ToolServiceKind, Arc<dyn ToolServiceHandler>>,
    retired_tools: BTreeSet<String>,
    v1_statuses: BTreeMap<String, V1SupportStatus>,
    schema_rules: BTreeMap<String, SchemaCoercionRules>,
    injection_guard: Option<Arc<PromptInjectionGuard>>,
    confirmation_lock: Option<Arc<SingleWinnerLock>>,
    scoped_filter: Option<Arc<dyn ScopedCallFilter>>,
    active_redirect_gates: Arc<Mutex<BTreeSet<String>>>,
    persistence_dirty_tx: Arc<Mutex<Vec<String>>>,
}

impl Default for ToolRouter {
    fn default() -> Self {
        Self::new()
    }
}

impl ToolRouter {
    #[must_use]
    pub fn new() -> Self {
        Self {
            handlers: BTreeMap::new(),
            retired_tools: BTreeSet::new(),
            v1_statuses: BTreeMap::new(),
            schema_rules: BTreeMap::new(),
            injection_guard: None,
            confirmation_lock: None,
            scoped_filter: None,
            active_redirect_gates: Arc::new(Mutex::new(BTreeSet::new())),
            persistence_dirty_tx: Arc::new(Mutex::new(Vec::new())),
        }
    }

    pub fn with_injection_guard(mut self, guard: Arc<PromptInjectionGuard>) -> Self {
        self.injection_guard = Some(guard);
        self
    }

    pub fn with_confirmation_lock(mut self, lock: Arc<SingleWinnerLock>) -> Self {
        self.confirmation_lock = Some(lock);
        self
    }

    pub fn with_scoped_filter(mut self, filter: Arc<dyn ScopedCallFilter>) -> Self {
        self.scoped_filter = Some(filter);
        self
    }

    pub fn register_handler(
        &mut self,
        service: ToolServiceKind,
        handler: Arc<dyn ToolServiceHandler>,
    ) {
        self.handlers.insert(service, handler);
    }

    pub fn retire_tool(&mut self, tool_name: impl Into<String>) {
        self.retired_tools.insert(tool_name.into());
    }

    pub fn set_v1_status(&mut self, tool_name: impl Into<String>, status: V1SupportStatus) {
        self.v1_statuses.insert(tool_name.into(), status);
    }

    pub fn set_schema_rules(&mut self, tool_name: impl Into<String>, rules: SchemaCoercionRules) {
        self.schema_rules.insert(tool_name.into(), rules);
    }

    pub async fn active_redirect_gate_count(&self) -> usize {
        self.active_redirect_gates.lock().await.len()
    }

    pub async fn dirty_persistence_tools(&self) -> Vec<String> {
        self.persistence_dirty_tx.lock().await.clone()
    }

    /// Routes a tool call through all 9 steps. Returns `Ok(None)` if target service has no registered handler.
    pub async fn dispatch(
        &self,
        mut req: ToolExecutionRequest,
        config: &HarnessConfig,
        telegram_policy: &TelegramPolicy,
        pre_confirmed_token: Option<&str>,
        now: DateTime<Utc>,
    ) -> CoreResult<Option<ToolExecutionResponse>> {
        let start = Instant::now();

        // Step 1: Validate target service exists (unknown/unregistered returns Ok(None))
        let Some(handler) = self.handlers.get(&req.service).cloned() else {
            return Ok(None);
        };

        // Step 2: Reject retired tool names immediately
        if self.retired_tools.contains(&req.tool_name) {
            return Err(CoreError::InvalidInput(format!(
                "tool '{}' is retired and deprecated",
                req.tool_name
            )));
        }

        // Check v1 unsupported routes cleanly
        if let Some(V1SupportStatus::UnsupportedInV1 { reason }) =
            self.v1_statuses.get(&req.tool_name)
        {
            return Err(CoreError::Telegram(
                dictator_liberated_telegram::TelegramError::UnsupportedInV1(reason.clone()),
            ));
        }

        // Step 4: Retrieved registered service handler above
        let rules = self
            .schema_rules
            .get(&req.tool_name)
            .cloned()
            .unwrap_or_default();

        // Step 5: Direct user invocation fast path
        if matches!(req.invocation, InvocationKind::DirectUser) {
            let mut coerced = coerce_tool_arguments(&req.arguments, &rules);
            strip_reserved_host_params(&mut coerced);
            let output = handler.execute(&req.tool_name, coerced).await?;
            return Ok(Some(ToolExecutionResponse {
                output,
                duration_ms: start.elapsed().as_millis() as u64,
                fenced: false,
                redirect_gate_token: None,
                extracted_urls: Vec::new(),
            }));
        }

        // Step 6: Agent call attribution, Schema v2 check, Injection Guard pre-checks
        let (session_key, chat_id, is_secret_chat, from_background_hook) = match &req.invocation {
            InvocationKind::Agent {
                session_key,
                chat_id,
                is_secret_chat,
                from_background_hook,
            } => (
                session_key.clone(),
                chat_id.clone(),
                *is_secret_chat,
                *from_background_hook,
            ),
            InvocationKind::DirectUser => unreachable!(),
        };

        if req.service == ToolServiceKind::TelegramUserAppActions {
            let action_key = strip_telegram_tool_prefix(&req.tool_name);
            match evaluate_telegram_action(
                config,
                telegram_policy,
                action_key,
                &chat_id,
                is_secret_chat,
                from_background_hook,
            ) {
                ActionVerdict::Allow => {}
                ActionVerdict::Deny(reason) => {
                    return Err(CoreError::Security(format!(
                        "telegram action '{action_key}' denied: {reason}"
                    )));
                }
                ActionVerdict::PromptUser => {
                    let Some(lock) = &self.confirmation_lock else {
                        return Err(CoreError::Security(format!(
                            "telegram action '{action_key}' requires interactive confirmation"
                        )));
                    };
                    let token = pre_confirmed_token.ok_or_else(|| {
                        CoreError::Security(format!(
                            "telegram action '{action_key}' requires confirmation token"
                        ))
                    })?;
                    lock.verify_approved(token, action_key, now).await?;
                }
            }
        }

        let mut session_tainted = false;
        if let Some(guard) = &self.injection_guard {
            let state = match guard.get_session(&session_key, now).await {
                Some(s) => s,
                None => guard.record_user_turn(&session_key, "", now).await,
            };
            session_tainted = state.tainted;
            if guard.is_silenced(&session_key, now).await {
                return Err(CoreError::Security(format!(
                    "session '{session_key}' is in 10m silence cooldown after decline/timeout"
                )));
            }
            if req.service == ToolServiceKind::WebAccessAndImageGen {
                if let Some(url) = req.arguments.get("url").and_then(Value::as_str) {
                    if state.restricted_mode
                        && guard.url_requires_prompt(&session_key, url, now).await
                        && pre_confirmed_token.is_none()
                    {
                        return Err(CoreError::Security(format!(
                            "restricted session '{session_key}' requires approval to fetch '{url}'"
                        )));
                    }
                }
            }
        }

        // Step 7: Strip caller-supplied reserved host params and inject trusted host metadata
        strip_reserved_host_params(&mut req.arguments);
        let mut redirect_gate_token = None;
        if let Some(obj) = req.arguments.as_object_mut() {
            obj.insert(
                "__host_attribution".into(),
                serde_json::json!({"session_key": &session_key, "tainted": session_tainted}),
            );
            if req.service == ToolServiceKind::LongTermUserMemory {
                obj.insert("__host_meta".into(), serde_json::json!({"source": "agent"}));
            }
            if req.service == ToolServiceKind::WebAccessAndImageGen && session_tainted {
                let token = format!(
                    "gate-{}-{}",
                    now.timestamp_millis(),
                    self.active_redirect_gates.lock().await.len()
                );
                self.active_redirect_gates
                    .lock()
                    .await
                    .insert(token.clone());
                obj.insert("__host_redirect_gate".into(), Value::String(token.clone()));
                redirect_gate_token = Some(token);
            }
        }

        // Step 8: Coerce arguments, apply optional scoped call/reply filters, execute handler
        let mut coerced = coerce_tool_arguments(&req.arguments, &rules);
        if let Some(filter) = &self.scoped_filter {
            coerced = filter.filter_call(req.service, &req.tool_name, coerced)?;
        }
        let exec_res = handler.execute(&req.tool_name, coerced).await;

        // Guaranteed cleanup of redirect gate token even on failure
        if let Some(ref gate) = redirect_gate_token {
            self.active_redirect_gates.lock().await.remove(gate);
        }

        let mut output = exec_res?;
        if let Some(filter) = &self.scoped_filter {
            output = filter.filter_reply(req.service, &req.tool_name, output)?;
        }

        // Step 9: Post-call Prompt-Injection Guard update & reply fencing
        let mut fenced = false;
        let mut extracted_urls = Vec::new();
        if let Some(guard) = &self.injection_guard {
            if req.service == ToolServiceKind::WebAccessAndImageGen {
                if let Some(urls) = output.get("urls").and_then(Value::as_array) {
                    let collected: Vec<String> = urls
                        .iter()
                        .filter_map(Value::as_str)
                        .take(80)
                        .map(ToString::to_string)
                        .collect();
                    if !collected.is_empty() {
                        extracted_urls = collected;
                    }
                }
            }
            if req.marks_private_data {
                let _ = guard.mark_private_read(&session_key, now).await;
            }
            if req.marks_outside_data {
                let _ = guard.mark_outside_read(&session_key, now).await;
            }
            let updated = guard.get_session(&session_key, now).await;
            if updated.is_some_and(|s| s.tainted) {
                if let Some(text) = output.get("text").and_then(Value::as_str) {
                    let nonce = generate_fence_nonce_12hex();
                    let wrapped = fence_untrusted_content(&req.tool_name, text, &nonce);
                    if let Some(obj) = output.as_object_mut() {
                        obj.insert("text".into(), Value::String(wrapped));
                        fenced = true;
                    }
                }
            }
        }

        if req.is_durable_state_mutation {
            self.persistence_dirty_tx
                .lock()
                .await
                .push(req.tool_name.clone());
        }

        Ok(Some(ToolExecutionResponse {
            output,
            duration_ms: start.elapsed().as_millis() as u64,
            fenced,
            redirect_gate_token,
            extracted_urls,
        }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn strip_reserved_host_params_removes_all_reserved_keys_recursively() {
        let mut payload = serde_json::json!({
            "chat_id": 42,
            "confirm_token": "forged",
            "host_override": "http://169.254.169.254",
            "bypass_policy": true,
            "__host_meta": {"role": "system"},
            "nested": {
                "text": "hello",
                "__bypass_guard": true,
                "confirm_token": "nested-forged",
                "deep": [
                    {
                        "ok": 1,
                        "__trusted_caller": true,
                        "host_override": "evil",
                        "bypass_policy": true
                    },
                    "plain"
                ]
            },
            "items": [
                {"__host_taint": false, "keep": "yes"}
            ]
        });

        strip_reserved_host_params(&mut payload);

        assert_eq!(payload["chat_id"], 42);
        assert_eq!(payload["nested"]["text"], "hello");
        assert_eq!(payload["nested"]["deep"][0]["ok"], 1);
        assert_eq!(payload["nested"]["deep"][1], "plain");
        assert_eq!(payload["items"][0]["keep"], "yes");

        let serialized = payload.to_string();
        for key in RESERVED_HOST_PARAM_KEYS {
            assert!(
                !serialized.contains(key),
                "reserved key '{key}' leaked in {serialized}"
            );
        }
    }
}

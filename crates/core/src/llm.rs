use std::collections::{BTreeMap, BTreeSet, HashMap};

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

use crate::config::{sort_json_value, HarnessConfig, ReasoningEffort};
use crate::error::{CoreError, CoreResult};

/// Allowed upstream LLM subpath families (Section 6.2.1 + OpenAI Responses API + Anthropic Messages API).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum LlmSubpathFamily {
    ChatCompletions,
    Responses,
    Messages,
    Embeddings,
    Models,
    Generation,
    Key,
}

pub const NORMAHUB_OPENAI_BASE_URL: &str = "https://api.normahub.cc/v1";
pub const NORMAHUB_ANTHROPIC_BASE_URL: &str = "https://api.normahub.cc";

/// Returns true if `model_id` refers to an Anthropic Claude model (e.g. `claude-sonnet-4-5`, `anthropic/claude-opus-4-6`).
#[must_use]
pub fn is_claude_model(model_id: &str) -> bool {
    let lower = model_id.trim().to_ascii_lowercase();
    if lower.is_empty() {
        return false;
    }
    let short = lower.rsplit('/').next().unwrap_or(&lower);
    lower.starts_with("anthropic/") || short.starts_with("claude-") || short == "claude"
}

/// Resolves the canonical NormaHub base URL for a given model ID:
/// - `https://api.normahub.cc` (without `/v1`) for Claude models (Anthropic Messages API)
/// - `https://api.normahub.cc/v1` for OpenAI-compatible models
#[must_use]
pub fn normahub_base_url_for_model(model_id: &str) -> &'static str {
    if is_claude_model(model_id) {
        NORMAHUB_ANTHROPIC_BASE_URL
    } else {
        NORMAHUB_OPENAI_BASE_URL
    }
}

/// Model routing lanes.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum LaneKind {
    Default,
    Fast,
    Design,
    Agent(String),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum ProviderKind {
    #[serde(rename = "normahub")]
    NormaHub,
    OpenRouter,
    Anthropic,
    OpenAi,
    ChatGpt,
    Xai,
    OllamaCloud,
    OllamaLocal,
    LmStudio,
    OmniRoute,
    Custom,
}

impl ProviderKind {
    #[must_use]
    pub fn from_id(id: &str) -> Self {
        match id.trim().to_ascii_lowercase().as_str() {
            "normahub" | "normahub.cc" | "norma-hub" | "norma" => Self::NormaHub,
            "openrouter" => Self::OpenRouter,
            "anthropic" => Self::Anthropic,
            "openai" => Self::OpenAi,
            "chatgpt" => Self::ChatGpt,
            "xai" => Self::Xai,
            "ollama-cloud" | "ollama_cloud" => Self::OllamaCloud,
            "ollama" | "ollama-local" => Self::OllamaLocal,
            "lmstudio" | "lm-studio" => Self::LmStudio,
            "omniroute" => Self::OmniRoute,
            _ => Self::Custom,
        }
    }

    #[must_use]
    pub fn is_local_or_private_default(self) -> bool {
        matches!(self, Self::OllamaLocal | Self::LmStudio | Self::OmniRoute)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ModelEffortCapabilities {
    pub supported_levels: Vec<ReasoningEffort>,
    pub default_level: Option<ReasoningEffort>,
    pub supports_disable: bool,
    pub anthropic_thinking_budget_only: bool,
}

impl ModelEffortCapabilities {
    #[must_use]
    pub fn unsupported() -> Self {
        Self {
            supported_levels: Vec::new(),
            default_level: None,
            supports_disable: true,
            anthropic_thinking_budget_only: false,
        }
    }
}

/// Classifies an upstream LLM subpath, rejecting `..` parent traversal and enforcing ChatGPT restrictions.
pub fn classify_llm_subpath(subpath: &str, provider: ProviderKind) -> CoreResult<LlmSubpathFamily> {
    let trimmed = subpath.trim().trim_start_matches('/');
    if trimmed.is_empty()
        || trimmed.split('/').any(|seg| seg == ".." || seg.is_empty())
        || trimmed.contains('\\')
    {
        return Err(CoreError::Proxy(format!(
            "invalid or traversing LLM subpath '{subpath}'"
        )));
    }

    // Strip optional version prefix like v1/
    let normalized = trimmed
        .strip_prefix("v1/")
        .or_else(|| trimmed.strip_prefix("v1beta/"))
        .unwrap_or(trimmed);

    let family = if normalized == "chat/completions" || normalized.starts_with("chat/completions/")
    {
        LlmSubpathFamily::ChatCompletions
    } else if normalized == "responses" || normalized.starts_with("responses/") {
        LlmSubpathFamily::Responses
    } else if normalized == "messages" || normalized.starts_with("messages/") {
        LlmSubpathFamily::Messages
    } else if normalized == "embeddings" || normalized.starts_with("embeddings/") {
        LlmSubpathFamily::Embeddings
    } else if normalized == "models" || normalized.starts_with("models/") {
        LlmSubpathFamily::Models
    } else if normalized == "generation" || normalized.starts_with("generation/") {
        LlmSubpathFamily::Generation
    } else if normalized == "key" || normalized.starts_with("key/") || normalized == "auth/key" {
        LlmSubpathFamily::Key
    } else {
        return Err(CoreError::Proxy(format!(
            "subpath '{subpath}' not in allowed LLM families"
        )));
    };

    if provider == ProviderKind::ChatGpt
        && !matches!(
            family,
            LlmSubpathFamily::ChatCompletions
                | LlmSubpathFamily::Responses
                | LlmSubpathFamily::Models
        )
    {
        return Err(CoreError::Proxy(format!(
            "subpath family {family:?} forbidden under ChatGPT plan sign-in"
        )));
    }

    Ok(family)
}

/// Static fallback capabilities for reasoning effort across Anthropic, OpenAI, xAI, OpenRouter, ChatGPT, and local/custom.
#[must_use]
pub fn model_effort_capabilities(
    provider: ProviderKind,
    model_id: &str,
) -> ModelEffortCapabilities {
    if matches!(
        provider,
        ProviderKind::OllamaLocal
            | ProviderKind::LmStudio
            | ProviderKind::OmniRoute
            | ProviderKind::Custom
    ) {
        return ModelEffortCapabilities::unsupported();
    }

    let lower = model_id.trim().to_ascii_lowercase();
    let short = lower.rsplit('/').next().unwrap_or(&lower);

    // Anthropic families (Claude 4.5 .. 5)
    if short.starts_with("claude-") {
        if short.contains("4-5") || short.contains("4.5") {
            return ModelEffortCapabilities {
                supported_levels: vec![
                    ReasoningEffort::Low,
                    ReasoningEffort::Medium,
                    ReasoningEffort::High,
                ],
                default_level: Some(ReasoningEffort::High),
                supports_disable: true,
                anthropic_thinking_budget_only: true,
            };
        }
        if short.contains("5-5") || short.contains("5.5") {
            let def = if short.contains("opus") || short.contains("haiku") {
                ReasoningEffort::Medium
            } else {
                ReasoningEffort::High
            };
            return ModelEffortCapabilities {
                supported_levels: vec![
                    ReasoningEffort::Low,
                    ReasoningEffort::Medium,
                    ReasoningEffort::High,
                    ReasoningEffort::Max,
                ],
                default_level: Some(def),
                supports_disable: true,
                anthropic_thinking_budget_only: false,
            };
        }
        if short.contains("claude-4")
            || short.contains("claude-5")
            || short.contains("sonnet-4")
            || short.contains("opus-4")
            || short.contains("haiku-4")
        {
            return ModelEffortCapabilities {
                supported_levels: vec![
                    ReasoningEffort::Low,
                    ReasoningEffort::Medium,
                    ReasoningEffort::High,
                    ReasoningEffort::ExtraHigh,
                    ReasoningEffort::Max,
                ],
                default_level: Some(ReasoningEffort::High),
                supports_disable: true,
                anthropic_thinking_budget_only: false,
            };
        }
        return ModelEffortCapabilities::unsupported();
    }

    // OpenAI / ChatGPT families
    if short.starts_with("gpt-4") {
        return ModelEffortCapabilities::unsupported();
    }
    if short.starts_with("gpt-5.1") || short.starts_with("gpt-5-1") {
        return ModelEffortCapabilities {
            supported_levels: vec![
                ReasoningEffort::None,
                ReasoningEffort::Low,
                ReasoningEffort::Medium,
                ReasoningEffort::High,
            ],
            default_level: Some(ReasoningEffort::Medium),
            supports_disable: true,
            anthropic_thinking_budget_only: false,
        };
    }
    if short.starts_with("gpt-5") || short.starts_with("gpt-6") {
        return ModelEffortCapabilities {
            supported_levels: vec![
                ReasoningEffort::Minimal,
                ReasoningEffort::Low,
                ReasoningEffort::Medium,
                ReasoningEffort::High,
                ReasoningEffort::ExtraHigh,
            ],
            default_level: Some(ReasoningEffort::Medium),
            supports_disable: false,
            anthropic_thinking_budget_only: false,
        };
    }
    if short.starts_with("o1") || short.starts_with("o3") || short.starts_with("o4") {
        return ModelEffortCapabilities {
            supported_levels: vec![
                ReasoningEffort::Low,
                ReasoningEffort::Medium,
                ReasoningEffort::High,
            ],
            default_level: Some(ReasoningEffort::Medium),
            supports_disable: false,
            anthropic_thinking_budget_only: false,
        };
    }

    // xAI
    if short.contains("grok-3-mini") {
        return ModelEffortCapabilities {
            supported_levels: vec![ReasoningEffort::Low, ReasoningEffort::High],
            default_level: Some(ReasoningEffort::Low),
            supports_disable: false,
            anthropic_thinking_budget_only: false,
        };
    }
    if provider == ProviderKind::Xai {
        return ModelEffortCapabilities::unsupported();
    }

    // NormaHub / OpenRouter / ChatGPT generic reasoning models
    if matches!(
        provider,
        ProviderKind::NormaHub | ProviderKind::OpenRouter | ProviderKind::ChatGpt
    ) {
        return ModelEffortCapabilities {
            supported_levels: ReasoningEffort::ALL.to_vec(),
            default_level: Some(ReasoningEffort::Medium),
            supports_disable: true,
            anthropic_thinking_budget_only: false,
        };
    }

    ModelEffortCapabilities::unsupported()
}

/// Infers reasoning effort capabilities for a dynamically discovered model ID
/// using protocol-family rules and generic capability markers (no static model catalog).
#[must_use]
pub fn infer_model_capabilities(model_id: &str) -> ModelEffortCapabilities {
    let lower = model_id.trim().to_ascii_lowercase();
    if lower.is_empty() {
        return ModelEffortCapabilities::unsupported();
    }
    let short = lower.rsplit('/').next().unwrap_or(&lower);
    if short.starts_with("claude-") {
        return model_effort_capabilities(ProviderKind::Anthropic, short);
    }
    if is_modern_openai_reasoning_model(short) {
        return model_effort_capabilities(ProviderKind::OpenAi, short);
    }
    if short.contains("grok-3-mini") {
        return model_effort_capabilities(ProviderKind::Xai, short);
    }
    if short.contains("reason")
        || short.contains("think")
        || short.contains("qwq")
        || short.ends_with("-r1")
        || short.ends_with(":r1")
        || short.ends_with("_r1")
        || short.contains("-r1-")
        || short.contains("-r1:")
    {
        return ModelEffortCapabilities {
            supported_levels: vec![
                ReasoningEffort::Low,
                ReasoningEffort::Medium,
                ReasoningEffort::High,
            ],
            default_level: Some(ReasoningEffort::Medium),
            supports_disable: true,
            anthropic_thinking_budget_only: false,
        };
    }
    ModelEffortCapabilities::unsupported()
}

/// Infers default context window size (in tokens) for a model ID when upstream discovery omits `context_length`.
#[must_use]
pub fn infer_model_context_window(model_id: &str) -> u32 {
    let lower = model_id.trim().to_ascii_lowercase();
    let short = lower.rsplit('/').next().unwrap_or(&lower);
    if short.is_empty() {
        return 128_000;
    }
    if short.starts_with("gemini-") {
        return 1_048_576;
    }
    if short.starts_with("gpt-4.1") || short.starts_with("gpt-4-1") {
        return 1_047_576;
    }
    if short.starts_with("claude-") {
        return 200_000;
    }
    if short.starts_with("gpt-5") || short.starts_with("gpt-6") {
        return 272_000;
    }
    if short.starts_with("o1") || short.starts_with("o3") || short.starts_with("o4") {
        return 200_000;
    }
    if short.starts_with("grok-") {
        return 131_072;
    }
    if short.starts_with("qwen") || short.starts_with("qwq") {
        return 131_072;
    }
    128_000
}

/// Resolves nearest supported effort using canonical index distance, breaking ties toward lower effort.
#[must_use]
pub fn resolve_nearest_effort(
    requested: Option<ReasoningEffort>,
    caps: &ModelEffortCapabilities,
) -> Option<ReasoningEffort> {
    if caps.supported_levels.is_empty() {
        return None;
    }
    let Some(req) = requested else {
        return caps.default_level;
    };
    if caps.supported_levels.contains(&req) {
        return Some(req);
    }
    caps.supported_levels
        .iter()
        .copied()
        .min_by_key(|cand| {
            let dist = cand.index().abs_diff(req.index());
            (dist, cand.index())
        })
        .or(caps.default_level)
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct NormalizationReport {
    pub lane: Option<LaneKind>,
    pub target_model: String,
    pub model_rewritten: bool,
    pub retired_tools_removed: usize,
    pub resolved_effort: Option<ReasoningEffort>,
    pub folded_spans: usize,
    pub deduplicated_tool_outputs: usize,
}

/// Normalizes a POST `/responses` JSON request by resolving lane/primary model routing.
pub fn normalize_responses_request(
    body: &Value,
    config: &HarnessConfig,
) -> CoreResult<String> {
    let mut obj = body
        .as_object()
        .cloned()
        .ok_or_else(|| CoreError::Proxy("responses body must be a JSON object".into()))?;

    let requested_model = obj
        .get("model")
        .and_then(|m| m.as_str())
        .unwrap_or("")
        .to_string();
    let lane = classify_lane(&requested_model);

    let resolved_model = match &lane {
        LaneKind::Design => config
            .design_model
            .clone()
            .filter(|m| !m.trim().is_empty())
            .or_else(|| config.fast_lane_model.clone().filter(|m| !m.trim().is_empty()))
            .unwrap_or_else(|| config.primary_model.clone()),
        LaneKind::Fast => config
            .fast_lane_model
            .clone()
            .filter(|m| !m.trim().is_empty())
            .unwrap_or_else(|| config.primary_model.clone()),
        LaneKind::Agent(name) => config
            .agent_lane_models
            .get(name)
            .cloned()
            .filter(|m| !m.trim().is_empty())
            .unwrap_or_else(|| config.primary_model.clone()),
        LaneKind::Default => {
            if is_model_allowed(&requested_model, config) {
                requested_model.clone()
            } else {
                config.primary_model.clone()
            }
        }
    };
    let resolved_model = resolved_model.trim().to_string();
    if !resolved_model.is_empty() {
        obj.insert("model".into(), Value::String(resolved_model));
    }

    serde_json::to_string(&Value::Object(obj))
        .map_err(|e| CoreError::Proxy(format!("failed to serialize responses payload: {e}")))
}

/// Normalizes a POST `/chat/completions` JSON request per Section 6.2.1.
pub fn normalize_chat_completions_request(
    body: &Value,
    config: &HarnessConfig,
    retired_tool_names: &BTreeSet<String>,
) -> CoreResult<(String, NormalizationReport)> {
    let mut obj = body
        .as_object()
        .cloned()
        .ok_or_else(|| CoreError::Proxy("chat completions body must be a JSON object".into()))?;

    let provider = ProviderKind::from_id(&config.provider_id);
    let mut report = NormalizationReport::default();

    // 1. Retired tool removal
    if let Some(tools_val) = obj.get_mut("tools") {
        if let Some(arr) = tools_val.as_array_mut() {
            let before = arr.len();
            arr.retain(|tool| {
                let name = tool
                    .get("function")
                    .and_then(|f| f.get("name"))
                    .or_else(|| tool.get("name"))
                    .and_then(|n| n.as_str())
                    .unwrap_or("");
                !retired_tool_names.contains(name)
            });
            report.retired_tools_removed = before - arr.len();
        }
        if obj
            .get("tools")
            .and_then(|v| v.as_array())
            .is_some_and(Vec::is_empty)
        {
            obj.remove("tools");
        }
    }

    // 2. Model routing & lane selection
    let requested_model = obj
        .get("model")
        .and_then(|m| m.as_str())
        .unwrap_or("")
        .to_string();
    let lane = classify_lane(&requested_model);
    report.lane = Some(lane.clone());

    let resolved_model = match &lane {
        LaneKind::Design => config
            .design_model
            .clone()
            .filter(|m| !m.trim().is_empty())
            .or_else(|| config.fast_lane_model.clone().filter(|m| !m.trim().is_empty()))
            .unwrap_or_else(|| config.primary_model.clone()),
        LaneKind::Fast => config
            .fast_lane_model
            .clone()
            .filter(|m| !m.trim().is_empty())
            .unwrap_or_else(|| config.primary_model.clone()),
        LaneKind::Agent(name) => config
            .agent_lane_models
            .get(name)
            .cloned()
            .filter(|m| !m.trim().is_empty())
            .unwrap_or_else(|| config.primary_model.clone()),
        LaneKind::Default => {
            if is_model_allowed(&requested_model, config) {
                requested_model.clone()
            } else {
                report.model_rewritten = true;
                config.primary_model.clone()
            }
        }
    };
    let resolved_model = resolved_model.trim().to_string();
    if resolved_model.is_empty() {
        return Err(CoreError::InvalidInput(
            "no model selected; configure a provider and select a model first".into(),
        ));
    }
    obj.insert("model".into(), Value::String(resolved_model.clone()));
    report.target_model = resolved_model.clone();

    // 3. Token cap clamping & OpenAI GPT-5/6/o1/o3/o4 field migration
    let max_cap = i64::from(config.max_output_tokens.max(1));
    let needs_completion_tokens = matches!(
        provider,
        ProviderKind::OpenAi | ProviderKind::NormaHub | ProviderKind::Custom
    ) && is_modern_openai_reasoning_model(&resolved_model);

    let mut legacy_max = obj.get("max_tokens").and_then(Value::as_i64);
    let mut comp_max = obj.get("max_completion_tokens").and_then(Value::as_i64);
    if obj.get("max_tokens").is_some_and(|v| v.as_i64().is_none()) {
        obj.remove("max_tokens");
    }
    if obj
        .get("max_completion_tokens")
        .is_some_and(|v| v.as_i64().is_none())
    {
        obj.remove("max_completion_tokens");
    }

    if let Some(v) = legacy_max {
        legacy_max = Some(v.clamp(1, max_cap));
    }
    if let Some(v) = comp_max {
        comp_max = Some(v.clamp(1, max_cap));
    }

    let effective_max_tokens = comp_max.or(legacy_max).unwrap_or(max_cap);
    if needs_completion_tokens {
        obj.remove("max_tokens");
        obj.insert(
            "max_completion_tokens".into(),
            Value::Number(effective_max_tokens.into()),
        );
    } else if comp_max.is_some() {
        obj.insert(
            "max_completion_tokens".into(),
            Value::Number(effective_max_tokens.into()),
        );
        if legacy_max.is_some() {
            obj.insert(
                "max_tokens".into(),
                Value::Number(effective_max_tokens.into()),
            );
        }
    } else {
        obj.insert(
            "max_tokens".into(),
            Value::Number(effective_max_tokens.into()),
        );
    }

    // 4. Reasoning effort resolution & provider syntax encoding
    let caps = model_effort_capabilities(provider, &resolved_model);
    let client_disabled_reasoning = detect_client_disabled_reasoning(&obj);
    let client_req_effort = extract_requested_effort(&obj);

    let desired_effort = match lane {
        LaneKind::Design => caps.supported_levels.first().copied(),
        LaneKind::Fast | LaneKind::Agent(_) => client_req_effort
            .or(config.reasoning_effort)
            .or(caps.default_level),
        LaneKind::Default => client_req_effort.or(config.reasoning_effort),
    };

    let mut resolved_effort = resolve_nearest_effort(desired_effort, &caps);
    if matches!(provider, ProviderKind::OpenRouter | ProviderKind::ChatGpt)
        && !caps.supports_disable
        && (client_disabled_reasoning
            || matches!(
                resolved_effort,
                Some(ReasoningEffort::None | ReasoningEffort::Minimal)
            ))
    {
        resolved_effort = caps.supported_levels.first().copied();
    }
    report.resolved_effort = resolved_effort;

    apply_provider_effort_syntax(
        &mut obj,
        provider,
        &resolved_model,
        &caps,
        resolved_effort,
        effective_max_tokens,
    );

    // 5. History projection: fold-batches + duplicate tool output back-reference
    let folds_opt = obj
        .remove("_dictator_liberated_fold_batches")
        .and_then(|v| v.as_array().cloned());
    let has_expansion_tools = obj
        .get("tools")
        .and_then(Value::as_array)
        .is_some_and(|tools| {
            tools.iter().any(|t| {
                let name = t
                    .get("function")
                    .and_then(|f| f.get("name"))
                    .and_then(Value::as_str)
                    .unwrap_or("");
                name == "tool_search" || name == "history_expand"
            })
        });

    if let Some(msgs_val) = obj.get_mut("messages").and_then(Value::as_array_mut) {
        if let Some(folds) = folds_opt {
            report.folded_spans = apply_fold_batches(msgs_val, &folds);
        }

        if !has_expansion_tools {
            report.deduplicated_tool_outputs = deduplicate_tool_outputs(msgs_val);
        }
    }

    // Canonical prompt-caching ordering: tools first, instructions second, remaining sorted, messages/input last
    let canonical = serialize_canonical_llm_payload(&obj)?;
    Ok((canonical, report))
}

fn classify_lane(model: &str) -> LaneKind {
    let lower = model.trim().to_ascii_lowercase();
    if lower == "design" || lower == "dictator-liberated/design" {
        LaneKind::Design
    } else if lower == "fast" || lower == "dictator-liberated/fast" {
        LaneKind::Fast
    } else if let Some(agent_name) = lower.strip_prefix("agent:") {
        LaneKind::Agent(agent_name.to_string())
    } else if let Some(agent_name) = lower.strip_prefix("dictator-liberated/agent/") {
        LaneKind::Agent(agent_name.to_string())
    } else {
        LaneKind::Default
    }
}

fn is_model_allowed(model: &str, config: &HarnessConfig) -> bool {
    if model.is_empty() {
        return false;
    }
    if model == config.primary_model
        || config.fast_lane_model.as_deref() == Some(model)
        || config.design_model.as_deref() == Some(model)
        || config.agent_lane_models.values().any(|m| m == model)
    {
        return true;
    }
    config.allowed_models.iter().any(|m| m == model)
}

fn is_modern_openai_reasoning_model(model: &str) -> bool {
    let short = model
        .rsplit('/')
        .next()
        .unwrap_or(model)
        .to_ascii_lowercase();
    short.starts_with("gpt-5")
        || short.starts_with("gpt-6")
        || short.starts_with("o1")
        || short.starts_with("o3")
        || short.starts_with("o4")
}

fn detect_client_disabled_reasoning(obj: &Map<String, Value>) -> bool {
    if obj
        .get("reasoning_effort")
        .and_then(Value::as_str)
        .is_some_and(|s| matches!(s, "none" | "minimal"))
    {
        return true;
    }
    if let Some(r) = obj.get("reasoning").and_then(Value::as_object) {
        if r.get("enabled").and_then(Value::as_bool) == Some(false)
            || r.get("disabled").and_then(Value::as_bool) == Some(true)
            || (r.get("exclude").and_then(Value::as_bool) == Some(true)
                && !r.contains_key("effort"))
            || r.get("max_tokens").and_then(Value::as_u64) == Some(0)
            || r.get("effort")
                .and_then(Value::as_str)
                .is_some_and(|s| matches!(s, "none" | "minimal"))
        {
            return true;
        }
    }
    false
}

fn extract_requested_effort(obj: &Map<String, Value>) -> Option<ReasoningEffort> {
    obj.get("reasoning_effort")
        .and_then(Value::as_str)
        .and_then(ReasoningEffort::parse)
        .or_else(|| {
            obj.get("reasoning")
                .and_then(Value::as_object)
                .and_then(|r| r.get("effort"))
                .and_then(Value::as_str)
                .and_then(ReasoningEffort::parse)
        })
}

fn apply_provider_effort_syntax(
    obj: &mut Map<String, Value>,
    provider: ProviderKind,
    resolved_model: &str,
    caps: &ModelEffortCapabilities,
    effort: Option<ReasoningEffort>,
    max_tokens: i64,
) {
    obj.remove("reasoning_effort");
    obj.remove("reasoning");
    obj.remove("output_config");
    obj.remove("thinking");

    let Some(eff) = effort else {
        return;
    };

    let effective_provider = if provider == ProviderKind::NormaHub {
        if is_claude_model(resolved_model) {
            ProviderKind::Anthropic
        } else {
            ProviderKind::OpenAi
        }
    } else {
        provider
    };

    match effective_provider {
        ProviderKind::OpenRouter => {
            let mut r = Map::new();
            r.insert("effort".into(), Value::String(eff.as_str().into()));
            obj.insert("reasoning".into(), Value::Object(r));
        }
        ProviderKind::OpenAi | ProviderKind::Xai | ProviderKind::ChatGpt | ProviderKind::NormaHub => {
            obj.insert(
                "reasoning_effort".into(),
                Value::String(eff.as_str().into()),
            );
        }
        ProviderKind::Anthropic => {
            if caps.anthropic_thinking_budget_only {
                if eff <= ReasoningEffort::Low {
                    return;
                }
                let raw_budget = match eff {
                    ReasoningEffort::Medium => 4_000_i64,
                    _ => 12_000_i64,
                };
                let capped = raw_budget.min(max_tokens - 1_024);
                if capped >= 1_024 {
                    let mut t = Map::new();
                    t.insert("type".into(), Value::String("enabled".into()));
                    t.insert("budget_tokens".into(), Value::Number(capped.into()));
                    obj.insert("thinking".into(), Value::Object(t));
                    obj.remove("temperature");
                }
            } else {
                let mut oc = Map::new();
                oc.insert("effort".into(), Value::String(eff.as_str().into()));
                obj.insert("output_config".into(), Value::Object(oc));
            }
        }
        ProviderKind::OllamaCloud
        | ProviderKind::OllamaLocal
        | ProviderKind::LmStudio
        | ProviderKind::OmniRoute
        | ProviderKind::Custom => {}
    }
}

fn apply_fold_batches(messages: &mut Vec<Value>, folds: &[Value]) -> usize {
    let mut applied = 0;
    for fold in folds.iter().rev() {
        let Some(start) = fold
            .get("start_index")
            .and_then(Value::as_u64)
            .map(|u| u as usize)
        else {
            continue;
        };
        let Some(end) = fold
            .get("end_index")
            .and_then(Value::as_u64)
            .map(|u| u as usize)
        else {
            continue;
        };
        let Some(summary) = fold.get("summary").and_then(Value::as_str) else {
            continue;
        };
        if summary.len() > 512 || start >= end || end >= messages.len() {
            continue;
        }
        if messages[start].get("role").and_then(Value::as_str) != Some("assistant") {
            continue;
        }
        let expected_ids: BTreeSet<String> = messages[start]
            .get("tool_calls")
            .and_then(Value::as_array)
            .map(|calls| {
                calls
                    .iter()
                    .filter_map(|c| c.get("id").and_then(Value::as_str).map(ToString::to_string))
                    .collect()
            })
            .unwrap_or_default();
        let actual_ids: BTreeSet<String> = messages[start + 1..=end]
            .iter()
            .filter_map(|m| {
                (m.get("role").and_then(Value::as_str) == Some("tool"))
                    .then(|| {
                        m.get("tool_call_id")
                            .and_then(Value::as_str)
                            .map(ToString::to_string)
                    })
                    .flatten()
            })
            .collect();

        if expected_ids.is_empty() || expected_ids != actual_ids {
            continue;
        }
        let stub = serde_json::json!({
            "role": "assistant",
            "content": summary,
        });
        messages.splice(start..=end, std::iter::once(stub));
        applied += 1;
    }
    applied
}

fn deduplicate_tool_outputs(messages: &mut [Value]) -> usize {
    let last_assistant = messages
        .iter()
        .rposition(|m| m.get("role").and_then(Value::as_str) == Some("assistant"))
        .unwrap_or(messages.len());

    let mut seen: HashMap<String, String> = HashMap::new();
    let mut replaced = 0;

    for msg in messages.iter_mut().take(last_assistant) {
        if msg.get("role").and_then(Value::as_str) != Some("tool") {
            continue;
        }
        let Some(call_id) = msg
            .get("tool_call_id")
            .and_then(Value::as_str)
            .map(ToString::to_string)
        else {
            continue;
        };
        if !is_valid_call_id(&call_id) {
            continue;
        }
        let Some(content) = msg.get("content").and_then(Value::as_str) else {
            continue;
        };
        if content.len() <= 2_048 {
            continue;
        }
        if let Some(first_id) = seen.get(content) {
            msg.as_object_mut().map(|o| {
                o.insert(
                    "content".into(),
                    Value::String(format!(
                        "[duplicate output identical to prior tool_call_id={first_id}]"
                    )),
                )
            });
            replaced += 1;
        } else {
            seen.insert(content.to_string(), call_id);
        }
    }
    replaced
}

fn is_valid_call_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 128
        && id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
}

/// Normalizes a native Anthropic Messages API (`POST /v1/messages`) request body:
/// resolves Dictator lane aliases (`default`, `fast`, `dictator-liberated/fast`) and clamps `max_tokens`.
pub fn normalize_anthropic_messages_request(
    body: &Value,
    config: &HarnessConfig,
) -> CoreResult<String> {
    let mut obj = body
        .as_object()
        .cloned()
        .ok_or_else(|| CoreError::Proxy("messages body must be a JSON object".into()))?;

    let requested_model = obj
        .get("model")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string();
    let lane = classify_lane(&requested_model);
    let resolved_model = match &lane {
        LaneKind::Design => config
            .design_model
            .clone()
            .filter(|m| !m.trim().is_empty())
            .or_else(|| config.fast_lane_model.clone().filter(|m| !m.trim().is_empty()))
            .unwrap_or_else(|| config.primary_model.clone()),
        LaneKind::Fast => config
            .fast_lane_model
            .clone()
            .filter(|m| !m.trim().is_empty())
            .unwrap_or_else(|| config.primary_model.clone()),
        LaneKind::Agent(name) => config
            .agent_lane_models
            .get(name)
            .cloned()
            .filter(|m| !m.trim().is_empty())
            .unwrap_or_else(|| config.primary_model.clone()),
        LaneKind::Default => {
            if is_model_allowed(&requested_model, config) {
                requested_model
            } else {
                config.primary_model.clone()
            }
        }
    };
    let resolved_model = resolved_model.trim();
    if resolved_model.is_empty() {
        return Err(CoreError::InvalidInput(
            "no model selected; configure a provider and select a model first".into(),
        ));
    }
    let clean_model = resolved_model
        .strip_prefix("anthropic/")
        .unwrap_or(resolved_model);
    obj.insert("model".into(), Value::String(clean_model.to_string()));

    let max_cap = i64::from(config.max_output_tokens.max(1));
    let req_max = obj
        .get("max_tokens")
        .and_then(Value::as_i64)
        .unwrap_or(max_cap)
        .clamp(1, max_cap);
    obj.insert("max_tokens".into(), Value::Number(req_max.into()));

    serialize_canonical_llm_payload(&obj)
}

/// Serializes JSON with deterministic top-level ordering (`tools`, `instructions`, sorted others, `messages`/`input` last)
/// and sorted nested keys without escaped slashes.
pub fn serialize_canonical_llm_payload(obj: &Map<String, Value>) -> CoreResult<String> {
    let mut parts: Vec<String> = Vec::new();
    let mut middle: BTreeMap<String, Value> = BTreeMap::new();

    for (k, v) in obj {
        if k != "tools" && k != "instructions" && k != "messages" && k != "input" {
            middle.insert(k.clone(), sort_json_value(v));
        }
    }

    if let Some(tools) = obj.get("tools") {
        let k = serde_json::to_string("tools")?;
        let v = serde_json::to_string(&sort_json_value(tools))?;
        parts.push(format!("{k}:{v}"));
    }
    if let Some(inst) = obj.get("instructions") {
        let k = serde_json::to_string("instructions")?;
        let v = serde_json::to_string(&sort_json_value(inst))?;
        parts.push(format!("{k}:{v}"));
    }
    for (key, val) in middle {
        let k = serde_json::to_string(&key)?;
        let v = serde_json::to_string(&val)?;
        parts.push(format!("{k}:{v}"));
    }
    if let Some(msgs) = obj.get("messages") {
        let k = serde_json::to_string("messages")?;
        let v = serde_json::to_string(&sort_json_value(msgs))?;
        parts.push(format!("{k}:{v}"));
    }
    if let Some(input) = obj.get("input") {
        let k = serde_json::to_string("input")?;
        let v = serde_json::to_string(&sort_json_value(input))?;
        parts.push(format!("{k}:{v}"));
    }

    Ok(format!("{{{}}}", parts.join(",")))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn empty_resolved_model_returns_explicit_error() {
        let cfg = HarnessConfig::default();
        assert!(cfg.primary_model.is_empty());

        let body = serde_json::json!({
            "model": "",
            "messages": [{"role": "user", "content": "hi"}]
        });
        let err = normalize_chat_completions_request(&body, &cfg, &BTreeSet::new())
            .expect_err("empty resolved model must error");
        assert!(matches!(err, CoreError::InvalidInput(_)));
        assert!(err.to_string().contains("no model selected"));

        let fast_body = serde_json::json!({
            "model": "fast",
            "messages": [{"role": "user", "content": "hi"}]
        });
        let fast_err = normalize_chat_completions_request(&fast_body, &cfg, &BTreeSet::new())
            .expect_err("fast lane without fast_lane_model or primary_model must error");
        assert!(matches!(fast_err, CoreError::InvalidInput(_)));
    }

    #[test]
    fn infer_model_capabilities_detects_generic_reasoning_and_plain_models() {
        assert!(infer_model_capabilities("").supported_levels.is_empty());
        assert!(infer_model_capabilities("custom-chat-8b")
            .supported_levels
            .is_empty());
        assert!(!infer_model_capabilities("custom-reasoning-32b")
            .supported_levels
            .is_empty());
        assert!(!infer_model_capabilities("local-thinking:latest")
            .supported_levels
            .is_empty());
        assert!(!infer_model_capabilities("deepseek-r1:14b")
            .supported_levels
            .is_empty());
        assert!(!infer_model_capabilities("openai/o3-mini")
            .supported_levels
            .is_empty());
    }

    #[test]
    fn infer_model_context_window_maps_known_families_and_defaults_safely() {
        assert_eq!(infer_model_context_window("anthropic/claude-sonnet-4"), 200_000);
        assert_eq!(infer_model_context_window("gpt-5.4"), 272_000);
        assert_eq!(infer_model_context_window("google/gemini-2.5-pro"), 1_048_576);
        assert_eq!(infer_model_context_window("deepseek-v3"), 128_000);
        assert_eq!(infer_model_context_window(""), 128_000);
    }
}

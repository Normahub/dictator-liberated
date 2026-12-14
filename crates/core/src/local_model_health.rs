use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::net::IpAddr;
use std::sync::Arc;
use std::time::{Duration, Instant};

use dictator_liberated_platform_common::{EphemeralHttpClient, EphemeralHttpRequest, HttpMethod};
use serde::{Deserialize, Serialize};
use tokio::sync::Mutex;
use url::Url;

use crate::config::{is_local_or_private_host, ReasoningEffort};
use crate::error::{CoreError, CoreResult};
use crate::llm::{infer_model_capabilities, infer_model_context_window, ProviderKind};
use crate::ssrf::{nfkc_normalize_url_input, SsrfGuard};

pub const HEALTH_CACHE_TTL_SECS: u64 = 15;
pub const MODELS_PROBE_TIMEOUT_MS: u64 = 2_000;
pub const SINGLE_TOKEN_PROBE_TIMEOUT_MS: u64 = 20_000;
pub const SINGLE_TOKEN_PROBE_CACHE_SECS: u64 = 600;
pub const REMOTE_DISCOVERY_TIMEOUT_MS: u64 = 10_000;
pub const LOCAL_DISCOVERY_TIMEOUT_MS: u64 = 3_000;

fn default_discovered_context_window() -> u32 {
    128_000
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DiscoveredModelInfo {
    pub id: String,
    pub display_name: String,
    pub supports_reasoning: bool,
    #[serde(default = "default_discovered_context_window")]
    pub context_window: u32,
    #[serde(default)]
    pub supported_efforts: Vec<ReasoningEffort>,
    #[serde(default)]
    pub default_effort: Option<ReasoningEffort>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProviderModelDiscoveryRequest {
    pub provider_id: String,
    pub base_url: Option<String>,
    pub api_key: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProviderModelDiscoveryResult {
    pub provider_id: String,
    pub endpoint_url: String,
    pub models: Vec<DiscoveredModelInfo>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum LocalHealthState {
    Healthy {
        active_url: String,
        models: Vec<String>,
    },
    NotRunning,
    NoModelLoaded,
    ModelMissing {
        suggestions: Vec<String>,
    },
    WrongAlternateAddress {
        detected_url: String,
    },
    NonApiHtmlEndpoint {
        suggestion: String,
    },
}

#[derive(Debug, Clone)]
struct CachedHealth {
    checked_at: Instant,
    state: LocalHealthState,
}

const MAX_HEALTH_CACHE_ENTRIES: usize = 32;

/// Local & private LLM endpoint health monitor (15s cache keyed by `(url, model)`, LM Studio 1234/1235 fallback, Open WebUI HTML detection).
pub struct LocalModelHealthMonitor {
    http_client: Arc<dyn EphemeralHttpClient>,
    cache: Mutex<HashMap<(String, String), CachedHealth>>,
    single_token_cache: Mutex<HashMap<(String, String), (Instant, bool)>>,
    last_key: Mutex<Option<(String, String)>>,
}

impl LocalModelHealthMonitor {
    #[must_use]
    pub fn new(http_client: Arc<dyn EphemeralHttpClient>) -> Self {
        Self {
            http_client,
            cache: Mutex::new(HashMap::new()),
            single_token_cache: Mutex::new(HashMap::new()),
            last_key: Mutex::new(None),
        }
    }

    fn cache_key(base_url: &str, configured_model: &str) -> (String, String) {
        (
            base_url.trim().trim_end_matches('/').to_string(),
            configured_model.trim().to_string(),
        )
    }

    pub async fn check_health(
        &self,
        base_url: &str,
        configured_model: &str,
        is_lm_studio: bool,
        is_private_gateway: bool,
        on_recovered: Option<&(dyn Fn(&str) + Send + Sync)>,
    ) -> CoreResult<LocalHealthState> {
        let key = Self::cache_key(base_url, configured_model);
        *self.last_key.lock().await = Some(key.clone());

        let was_unreachable = {
            let mut guard = self.cache.lock().await;
            guard.retain(|_, v| {
                v.checked_at.elapsed() < Duration::from_secs(HEALTH_CACHE_TTL_SECS * 4)
            });
            if let Some(cached) = guard.get(&key) {
                if cached.checked_at.elapsed() < Duration::from_secs(HEALTH_CACHE_TTL_SECS) {
                    return Ok(cached.state.clone());
                }
                matches!(
                    cached.state,
                    LocalHealthState::NotRunning | LocalHealthState::WrongAlternateAddress { .. }
                )
            } else {
                false
            }
        };

        let mut state = self
            .probe_endpoint(base_url, configured_model, is_lm_studio, is_private_gateway)
            .await?;

        if matches!(state, LocalHealthState::NotRunning) && is_lm_studio {
            if let Some(alt_url) = alternate_lm_studio_url(base_url) {
                let alt = self
                    .probe_endpoint(&alt_url, configured_model, false, false)
                    .await?;
                if matches!(alt, LocalHealthState::Healthy { .. }) {
                    state = LocalHealthState::WrongAlternateAddress {
                        detected_url: alt_url,
                    };
                }
            }
        }

        if was_unreachable && matches!(state, LocalHealthState::Healthy { .. }) {
            if let Some(cb) = on_recovered {
                cb(base_url);
            }
        }

        let mut guard = self.cache.lock().await;
        if guard.len() >= MAX_HEALTH_CACHE_ENTRIES {
            if let Some(oldest_k) = guard
                .iter()
                .min_by_key(|(_, v)| v.checked_at)
                .map(|(k, _)| k.clone())
            {
                guard.remove(&oldest_k);
            }
        }
        guard.insert(
            key,
            CachedHealth {
                checked_at: Instant::now(),
                state: state.clone(),
            },
        );
        Ok(state)
    }

    /// Short-circuits watched completions with HTTP 503-equivalent error if cached state is unreachable.
    pub async fn should_short_circuit_503(&self) -> Option<String> {
        let key = self.last_key.lock().await.clone()?;
        self.should_short_circuit_503_for(&key.0, &key.1).await
    }

    pub async fn should_short_circuit_503_for(
        &self,
        base_url: &str,
        configured_model: &str,
    ) -> Option<String> {
        let key = Self::cache_key(base_url, configured_model);
        let guard = self.cache.lock().await;
        let cached = guard.get(&key)?;
        match &cached.state {
            LocalHealthState::NotRunning => Some("local model server not running".into()),
            LocalHealthState::WrongAlternateAddress { detected_url } => Some(format!(
                "local model server unreachable at configured address; found at {detected_url}"
            )),
            _ => None,
        }
    }

    pub async fn mark_transport_failure(&self) {
        if let Some(key) = self.last_key.lock().await.clone() {
            self.cache.lock().await.insert(
                key,
                CachedHealth {
                    checked_at: Instant::now(),
                    state: LocalHealthState::NotRunning,
                },
            );
        }
    }

    pub async fn mark_transport_failure_for(&self, base_url: &str, configured_model: &str) {
        let key = Self::cache_key(base_url, configured_model);
        *self.last_key.lock().await = Some(key.clone());
        self.cache.lock().await.insert(
            key,
            CachedHealth {
                checked_at: Instant::now(),
                state: LocalHealthState::NotRunning,
            },
        );
    }

    #[must_use]
    pub fn detect_no_model_loaded_phrase(status: u16, body: &str) -> bool {
        if !(400..600).contains(&status) {
            return false;
        }
        let lower = body.to_ascii_lowercase();
        lower.contains("no models loaded")
            || lower.contains("no model loaded")
            || lower.contains("model is not loaded")
    }

    async fn probe_endpoint(
        &self,
        base_url: &str,
        configured_model: &str,
        _is_lm_studio: bool,
        is_private_gateway: bool,
    ) -> CoreResult<LocalHealthState> {
        let models_url = format!("{}/models", base_url.trim_end_matches('/'));
        let req = EphemeralHttpRequest {
            method: HttpMethod::Get,
            url: models_url,
            headers: BTreeMap::new(),
            body: Vec::new(),
            timeout_ms: MODELS_PROBE_TIMEOUT_MS,
            follow_redirects: false,
            verify_remote_ip_within_ms: None,
        };

        let resp = match self.http_client.send_request(req).await {
            Ok(r) => r,
            Err(_) => return Ok(LocalHealthState::NotRunning),
        };

        let body_str = String::from_utf8_lossy(&resp.body);
        if serde_json::from_str::<serde_json::Value>(&body_str).is_err()
            && is_html_payload(&body_str)
        {
            return Ok(LocalHealthState::NonApiHtmlEndpoint {
                suggestion: format!(
                    "{}/api/v1 (Open WebUI HTML page detected instead of JSON API)",
                    base_url.trim_end_matches('/')
                ),
            });
        }

        if Self::detect_no_model_loaded_phrase(resp.status, &body_str) {
            return Ok(LocalHealthState::NoModelLoaded);
        }
        if resp.status != 200 {
            return Ok(LocalHealthState::NotRunning);
        }

        let models = parse_models_list(&body_str);
        if models.is_empty() {
            return Ok(LocalHealthState::NoModelLoaded);
        }

        if configured_model.is_empty() || models.iter().any(|m| models_match(m, configured_model)) {
            return Ok(LocalHealthState::Healthy {
                active_url: base_url.to_string(),
                models,
            });
        }

        if is_private_gateway && self.probe_single_token(base_url, configured_model).await {
            return Ok(LocalHealthState::Healthy {
                active_url: base_url.to_string(),
                models,
            });
        }

        Ok(LocalHealthState::ModelMissing {
            suggestions: suggest_closest_models(configured_model, &models, 3),
        })
    }

    async fn probe_single_token(&self, base_url: &str, model: &str) -> bool {
        let key = Self::cache_key(base_url, model);
        {
            let guard = self.single_token_cache.lock().await;
            if let Some((at, ok)) = guard.get(&key) {
                if at.elapsed() < Duration::from_secs(SINGLE_TOKEN_PROBE_CACHE_SECS) {
                    return *ok;
                }
            }
        }
        let url = format!("{}/chat/completions", base_url.trim_end_matches('/'));
        let payload = serde_json::json!({
            "model": model,
            "messages": [{"role": "user", "content": "hi"}],
            "max_tokens": 1,
        });
        let req = EphemeralHttpRequest {
            method: HttpMethod::Post,
            url,
            headers: BTreeMap::from([("Content-Type".into(), "application/json".into())]),
            body: payload.to_string().into_bytes(),
            timeout_ms: SINGLE_TOKEN_PROBE_TIMEOUT_MS,
            follow_redirects: false,
            verify_remote_ip_within_ms: None,
        };
        let ok = self
            .http_client
            .send_request(req)
            .await
            .is_ok_and(|r| r.status == 200);
        let mut guard = self.single_token_cache.lock().await;
        if guard.len() >= MAX_HEALTH_CACHE_ENTRIES {
            if let Some(oldest_k) = guard
                .iter()
                .min_by_key(|(_, (at, _))| *at)
                .map(|(k, _)| k.clone())
            {
                guard.remove(&oldest_k);
            }
        }
        guard.insert(key, (Instant::now(), ok));
        ok
    }
}

#[must_use]
pub fn alternate_lm_studio_url(base_url: &str) -> Option<String> {
    let mut url = Url::parse(base_url).ok()?;
    let port = url.port_or_known_default()?;
    let alt_port = match port {
        1234 => 1235,
        1235 => 1234,
        _ => return None,
    };
    url.set_port(Some(alt_port)).ok()?;
    Some(url.as_str().trim_end_matches('/').to_string())
}

fn parse_models_list(json_str: &str) -> Vec<String> {
    let Ok(val) = serde_json::from_str::<serde_json::Value>(json_str) else {
        return Vec::new();
    };
    if let Some(arr) = val.get("data").and_then(|d| d.as_array()) {
        return arr
            .iter()
            .filter_map(|item| {
                item.get("id")
                    .and_then(|s| s.as_str())
                    .map(ToString::to_string)
            })
            .collect();
    }
    if let Some(arr) = val.get("models").and_then(|d| d.as_array()) {
        return arr
            .iter()
            .filter_map(|item| {
                item.get("name")
                    .or_else(|| item.get("id"))
                    .and_then(|s| s.as_str())
                    .map(ToString::to_string)
            })
            .collect();
    }
    Vec::new()
}

#[must_use]
pub fn models_match(listed: &str, requested: &str) -> bool {
    let norm = |s: &str| {
        let lower = s.trim().to_ascii_lowercase();
        let no_vendor = lower.rsplit('/').next().unwrap_or(&lower);
        let no_tag = no_vendor.split(':').next().unwrap_or(no_vendor);
        no_tag.trim_start_matches('.').to_string()
    };
    listed.eq_ignore_ascii_case(requested) || norm(listed) == norm(requested)
}

#[must_use]
pub fn suggest_closest_models(target: &str, candidates: &[String], limit: usize) -> Vec<String> {
    let tokenize = |s: &str| -> BTreeSet<String> {
        s.to_ascii_lowercase()
            .split(|c: char| !c.is_ascii_alphanumeric())
            .filter(|t| !t.is_empty())
            .map(ToString::to_string)
            .collect()
    };
    let target_tokens = tokenize(target);
    let mut scored: Vec<(usize, &String)> = candidates
        .iter()
        .map(|cand| {
            let ct = tokenize(cand);
            let overlap = target_tokens.intersection(&ct).count();
            (overlap, cand)
        })
        .collect();
    scored.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.cmp(b.1)));
    scored
        .into_iter()
        .take(limit)
        .map(|(_, c)| c.clone())
        .collect()
}

fn default_provider_base_url(provider: ProviderKind) -> Option<&'static str> {
    match provider {
        ProviderKind::NormaHub => Some(crate::llm::NORMAHUB_OPENAI_BASE_URL),
        ProviderKind::OpenRouter => Some("https://openrouter.ai/api/v1"),
        ProviderKind::Anthropic => Some("https://api.anthropic.com/v1"),
        ProviderKind::OpenAi | ProviderKind::ChatGpt => Some("https://api.openai.com/v1"),
        ProviderKind::Xai => Some("https://api.x.ai/v1"),
        ProviderKind::OllamaCloud => Some("https://ollama.com/v1"),
        ProviderKind::OllamaLocal => Some("http://127.0.0.1:11434/v1"),
        ProviderKind::LmStudio => Some("http://127.0.0.1:1234/v1"),
        ProviderKind::OmniRoute => Some("http://127.0.0.1:8000/v1"),
        ProviderKind::Custom => None,
    }
}

/// Normalizes a provider base URL to its `/models` (or Ollama `/api/tags`) endpoint without duplicating `/v1`.
pub fn normalize_models_url(base_url: &str, is_ollama_tags: bool) -> CoreResult<String> {
    let normalized_input = nfkc_normalize_url_input(base_url);
    let trimmed_input = normalized_input.trim();
    if trimmed_input.is_empty() {
        return Err(CoreError::InvalidInput(
            "provider base URL cannot be empty".into(),
        ));
    }
    let parsed = Url::parse(trimmed_input)
        .map_err(|e| CoreError::InvalidInput(format!("invalid provider base URL: {e}")))?;
    match parsed.scheme() {
        "http" | "https" => {}
        other => {
            return Err(CoreError::SsrfBlocked(format!(
                "disallowed URL scheme '{other}'"
            )));
        }
    }
    if !parsed.username().is_empty() || parsed.password().is_some() {
        return Err(CoreError::SsrfBlocked(
            "embedded URL userinfo is disallowed".into(),
        ));
    }
    if parsed.query().is_some() || parsed.fragment().is_some() {
        return Err(CoreError::InvalidInput(
            "provider base URL cannot contain query strings or fragments".into(),
        ));
    }

    let trimmed = parsed.as_str().trim_end_matches('/');
    if is_ollama_tags {
        let mut root = trimmed;
        for suffix in [
            "/api/v1/models",
            "/v1/models",
            "/models",
            "/api/tags",
            "/api/v1",
            "/v1",
        ] {
            if let Some(stripped) = root.strip_suffix(suffix) {
                root = stripped.trim_end_matches('/');
                break;
            }
        }
        return Ok(format!("{root}/api/tags"));
    }

    if trimmed.ends_with("/models") || trimmed.ends_with("/api/tags") {
        return Ok(trimmed.to_string());
    }
    if trimmed.ends_with("/api/v1")
        || trimmed.ends_with("/v1")
        || trimmed.ends_with("/v2")
        || trimmed.ends_with("/v1beta")
    {
        return Ok(format!("{trimmed}/models"));
    }
    Ok(format!("{trimmed}/v1/models"))
}

/// Validates that a local provider URL targets strictly loopback, `.local`, or RFC1918 private addresses
/// and rejects cloud metadata IPs (`169.254.169.254`) or public hosts.
pub fn validate_local_base_url(raw_url: &str) -> CoreResult<Url> {
    let normalized = nfkc_normalize_url_input(raw_url);
    let parsed = Url::parse(&normalized)
        .map_err(|e| CoreError::SsrfBlocked(format!("invalid local URL: {e}")))?;

    match parsed.scheme() {
        "http" | "https" => {}
        other => {
            return Err(CoreError::SsrfBlocked(format!(
                "disallowed URL scheme '{other}'"
            )));
        }
    }
    if !parsed.username().is_empty() || parsed.password().is_some() {
        return Err(CoreError::SsrfBlocked(
            "embedded URL userinfo is disallowed".into(),
        ));
    }
    if parsed.query().is_some() || parsed.fragment().is_some() {
        return Err(CoreError::InvalidInput(
            "local URL cannot contain query strings or fragments".into(),
        ));
    }

    let host = parsed
        .host_str()
        .filter(|h| !h.is_empty())
        .ok_or_else(|| CoreError::SsrfBlocked("local URL missing host".into()))?;
    let lower = host
        .trim_matches(['[', ']'])
        .trim_end_matches('.')
        .to_ascii_lowercase();

    if lower.is_empty()
        || lower == "metadata.google.internal"
        || lower.ends_with(".internal")
        || lower == "0.0.0.0"
    {
        return Err(CoreError::SsrfBlocked(format!(
            "blocked non-local or internal metadata host '{host}'"
        )));
    }

    if let Some(url::Host::Ipv6(v6)) = parsed.host() {
        if let Some(mapped) = v6.to_ipv4_mapped() {
            let mapped_str = mapped.to_string();
            if !is_local_or_private_host(&mapped_str) {
                return Err(CoreError::SsrfBlocked(format!(
                    "local provider URL cannot target non-local mapped address {v6}"
                )));
            }
            return Ok(parsed);
        }
    }

    if !is_local_or_private_host(&lower) {
        return Err(CoreError::SsrfBlocked(format!(
            "local provider URL must target loopback, .local, or RFC1918 address, got '{host}'"
        )));
    }

    Ok(parsed)
}

fn validate_discovery_url(
    raw_url: &str,
    is_local: bool,
    ssrf_host_ips: &[IpAddr],
) -> CoreResult<Url> {
    if is_local {
        validate_local_base_url(raw_url)
    } else {
        let parsed = SsrfGuard::validate_url_stage1(raw_url, ssrf_host_ips)?;
        if parsed.scheme() != "https" {
            return Err(CoreError::SsrfBlocked(
                "remote provider endpoints must use HTTPS".into(),
            ));
        }
        if parsed.query().is_some() || parsed.fragment().is_some() {
            return Err(CoreError::InvalidInput(
                "provider URL cannot contain query strings or fragments".into(),
            ));
        }
        Ok(parsed)
    }
}

fn build_discovery_headers(provider: ProviderKind, api_key: Option<&str>) -> BTreeMap<String, String> {
    let mut headers = BTreeMap::from([("Accept".into(), "application/json".into())]);
    let trimmed_key = api_key.map(str::trim).filter(|k| !k.is_empty());
    match provider {
        ProviderKind::Anthropic => {
            headers.insert("anthropic-version".into(), "2023-06-01".into());
            if let Some(key) = trimmed_key {
                headers.insert("x-api-key".into(), key.to_string());
            }
        }
        _ => {
            if let Some(key) = trimmed_key {
                headers.insert("Authorization".into(), format!("Bearer {key}"));
            }
        }
    }
    headers
}

fn is_html_payload(body: &str) -> bool {
    let lower = body.trim_start().to_ascii_lowercase();
    lower.starts_with("<!doctype")
        || lower.starts_with("<html")
        || lower.starts_with('<')
        || lower.contains("<!doctype html")
        || lower.contains("<html")
        || lower.contains("open webui")
}

fn extract_context_window_from_obj(obj: &serde_json::Map<String, serde_json::Value>) -> Option<u32> {
    let candidates = [
        obj.get("context_length"),
        obj.get("context_window"),
        obj.get("max_context_length"),
        obj.get("input_token_limit"),
        obj.get("top_provider")
            .and_then(|tp| tp.get("context_length")),
    ];
    for val in candidates.into_iter().flatten() {
        if let Some(n) = val.as_u64() {
            if (1_024..=10_000_000).contains(&n) {
                return Some(n as u32);
            }
        }
    }
    None
}

fn push_discovered_model(
    out: &mut Vec<DiscoveredModelInfo>,
    seen: &mut HashSet<String>,
    id_raw: &str,
    display_name_raw: Option<&str>,
    context_window_override: Option<u32>,
) {
    let id = id_raw.trim();
    if id.is_empty() || !seen.insert(id.to_string()) {
        return;
    }
    let display_name = display_name_raw
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or(id)
        .to_string();
    let caps = infer_model_capabilities(id);
    let supports_reasoning = !caps.supported_levels.is_empty();
    let context_window = context_window_override.unwrap_or_else(|| infer_model_context_window(id));
    out.push(DiscoveredModelInfo {
        id: id.to_string(),
        display_name,
        supports_reasoning,
        context_window,
        supported_efforts: caps.supported_levels,
        default_effort: caps.default_level,
    });
}

fn parse_discovered_entry(
    item: &serde_json::Value,
    out: &mut Vec<DiscoveredModelInfo>,
    seen: &mut HashSet<String>,
) {
    if let Some(id) = item.as_str() {
        push_discovered_model(out, seen, id, None, None);
        return;
    }
    let Some(obj) = item.as_object() else {
        return;
    };
    let id_opt = obj
        .get("id")
        .or_else(|| obj.get("model"))
        .or_else(|| obj.get("name"))
        .and_then(|v| v.as_str());
    let Some(id) = id_opt else {
        return;
    };
    let display = obj
        .get("display_name")
        .or_else(|| obj.get("name"))
        .and_then(|v| v.as_str());
    let ctx = extract_context_window_from_obj(obj);
    push_discovered_model(out, seen, id, display, ctx);
}

fn parse_discovered_models_json(body_str: &str) -> CoreResult<Vec<DiscoveredModelInfo>> {
    let val: serde_json::Value = match serde_json::from_str(body_str) {
        Ok(v) => v,
        Err(e) => {
            if is_html_payload(body_str) {
                return Err(CoreError::Proxy(
                    "endpoint returned HTML instead of a JSON models list; check base URL".into(),
                ));
            }
            return Err(CoreError::Proxy(format!(
                "invalid JSON from models endpoint: {e}"
            )));
        }
    };

    let mut out = Vec::new();
    let mut seen = HashSet::new();

    if let Some(arr) = val.get("data").and_then(|v| v.as_array()) {
        for item in arr {
            parse_discovered_entry(item, &mut out, &mut seen);
        }
        return Ok(out);
    }
    if let Some(arr) = val.get("models").and_then(|v| v.as_array()) {
        for item in arr {
            parse_discovered_entry(item, &mut out, &mut seen);
        }
        return Ok(out);
    }
    if let Some(arr) = val.as_array() {
        for item in arr {
            parse_discovered_entry(item, &mut out, &mut seen);
        }
        return Ok(out);
    }

    Err(CoreError::Proxy(
        "models response missing 'data', 'models', or array payload".into(),
    ))
}

/// Dynamically discovers available models from a provider's live `/models` (or Ollama `/api/tags`) endpoint.
pub async fn discover_provider_models(
    http_client: &dyn EphemeralHttpClient,
    ssrf_host_ips: &[IpAddr],
    req: ProviderModelDiscoveryRequest,
) -> CoreResult<ProviderModelDiscoveryResult> {
    let provider = ProviderKind::from_id(&req.provider_id);
    let raw_base = match req.base_url.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
        Some(u) => u,
        None => default_provider_base_url(provider).ok_or_else(|| {
            CoreError::InvalidInput("custom provider requires a base_url".into())
        })?,
    };

    let is_local = provider.is_local_or_private_default()
        || (provider == ProviderKind::Custom
            && Url::parse(&nfkc_normalize_url_input(raw_base))
                .ok()
                .and_then(|u| u.host_str().map(is_local_or_private_host))
                .unwrap_or(false));

    validate_discovery_url(raw_base, is_local, ssrf_host_ips)?;
    let primary_url = normalize_models_url(raw_base, false)?;
    validate_discovery_url(&primary_url, is_local, ssrf_host_ips)?;

    let timeout_ms = if is_local {
        LOCAL_DISCOVERY_TIMEOUT_MS
    } else {
        REMOTE_DISCOVERY_TIMEOUT_MS
    };
    let verify_remote_ip_within_ms = if is_local { None } else { Some(3_000) };
    let headers = build_discovery_headers(provider, req.api_key.as_deref());

    let primary_http_req = EphemeralHttpRequest {
        method: HttpMethod::Get,
        url: primary_url.clone(),
        headers: headers.clone(),
        body: Vec::new(),
        timeout_ms,
        follow_redirects: false,
        verify_remote_ip_within_ms,
    };

    let primary_resp = http_client.send_request(primary_http_req).await?;
    let primary_body = String::from_utf8_lossy(&primary_resp.body);

    let mut try_ollama_tags = false;
    if provider == ProviderKind::OllamaLocal
        && matches!(primary_resp.status, 404 | 405 | 501)
    {
        try_ollama_tags = true;
    }

    if !try_ollama_tags {
        if matches!(primary_resp.status, 401 | 403) {
            return Err(CoreError::Config(format!(
                "provider rejected credentials (HTTP {}); check your API key",
                primary_resp.status
            )));
        }
        if !(200..300).contains(&primary_resp.status) {
            return Err(CoreError::Proxy(format!(
                "models endpoint returned HTTP {}",
                primary_resp.status
            )));
        }
        let models = parse_discovered_models_json(&primary_body)?;
        if !(provider == ProviderKind::OllamaLocal && models.is_empty()) {
            return Ok(ProviderModelDiscoveryResult {
                provider_id: req.provider_id,
                endpoint_url: primary_url,
                models,
            });
        }
        try_ollama_tags = true;
    }

    if try_ollama_tags {
        let tags_url = normalize_models_url(raw_base, true)?;
        validate_discovery_url(&tags_url, is_local, ssrf_host_ips)?;
        let tags_req = EphemeralHttpRequest {
            method: HttpMethod::Get,
            url: tags_url.clone(),
            headers,
            body: Vec::new(),
            timeout_ms,
            follow_redirects: false,
            verify_remote_ip_within_ms,
        };
        let tags_resp = http_client.send_request(tags_req).await?;
        if !(200..300).contains(&tags_resp.status) {
            return Err(CoreError::Proxy(format!(
                "Ollama tags endpoint returned HTTP {}",
                tags_resp.status
            )));
        }
        let tags_body = String::from_utf8_lossy(&tags_resp.body);
        let models = parse_discovered_models_json(&tags_body)?;
        return Ok(ProviderModelDiscoveryResult {
            provider_id: req.provider_id,
            endpoint_url: tags_url,
            models,
        });
    }

    unreachable!()
}

#[cfg(test)]
mod tests {
    use std::net::Ipv4Addr;

    use dictator_liberated_platform_common::mock::MockNetworkAndHttp;
    use dictator_liberated_platform_common::EphemeralHttpResponse;

    use super::*;

    #[test]
    fn normalize_models_url_avoids_duplicate_v1_and_supports_ollama_tags() {
        assert_eq!(
            normalize_models_url("https://api.openai.com/v1", false).unwrap(),
            "https://api.openai.com/v1/models"
        );
        assert_eq!(
            normalize_models_url("https://api.openai.com/v1/", false).unwrap(),
            "https://api.openai.com/v1/models"
        );
        assert_eq!(
            normalize_models_url("https://api.openai.com", false).unwrap(),
            "https://api.openai.com/v1/models"
        );
        assert_eq!(
            normalize_models_url("https://openrouter.ai/api/v1", false).unwrap(),
            "https://openrouter.ai/api/v1/models"
        );
        assert_eq!(
            normalize_models_url("https://api.anthropic.com/v1/models", false).unwrap(),
            "https://api.anthropic.com/v1/models"
        );
        assert_eq!(
            normalize_models_url("http://127.0.0.1:11434/v1", true).unwrap(),
            "http://127.0.0.1:11434/api/tags"
        );
        assert_eq!(
            normalize_models_url("http://127.0.0.1:11434", true).unwrap(),
            "http://127.0.0.1:11434/api/tags"
        );
    }

    #[tokio::test]
    async fn discover_provider_models_anthropic_and_openai_headers_and_dedup() {
        let http = MockNetworkAndHttp::default();
        http.canned_responses
            .lock()
            .unwrap()
            .push_back(EphemeralHttpResponse {
                status: 200,
                headers: BTreeMap::new(),
                body: br#"{
                    "data": [
                        {"id": "claude-sonnet-4-5", "display_name": "Claude Sonnet 4.5"},
                        {"id": "claude-sonnet-4-5", "display_name": "Duplicate"},
                        {"id": "claude-haiku-3-5", "display_name": "Claude Haiku 3.5"}
                    ]
                }"#
                .to_vec(),
                resolved_remote_ip: None,
            });

        let host_ips = vec![IpAddr::V4(Ipv4Addr::LOCALHOST)];
        let res = discover_provider_models(
            &http,
            &host_ips,
            ProviderModelDiscoveryRequest {
                provider_id: "anthropic".into(),
                base_url: None,
                api_key: Some("sk-ant-test-key".into()),
            },
        )
        .await
        .unwrap();

        assert_eq!(res.endpoint_url, "https://api.anthropic.com/v1/models");
        assert_eq!(res.models.len(), 2);
        assert_eq!(res.models[0].id, "claude-sonnet-4-5");
        assert_eq!(res.models[0].display_name, "Claude Sonnet 4.5");
        assert!(res.models[0].supports_reasoning);
        assert_eq!(res.models[0].context_window, 200_000);
        assert_eq!(
            res.models[0].supported_efforts,
            vec![
                ReasoningEffort::Low,
                ReasoningEffort::Medium,
                ReasoningEffort::High
            ]
        );
        assert_eq!(res.models[0].default_effort, Some(ReasoningEffort::High));
        assert_eq!(res.models[1].id, "claude-haiku-3-5");
        assert!(!res.models[1].supports_reasoning);
        assert!(res.models[1].supported_efforts.is_empty());

        {
            let recorded = http.recorded_requests.lock().unwrap();
            assert_eq!(recorded.len(), 1);
            assert_eq!(recorded[0].url, "https://api.anthropic.com/v1/models");
            assert!(!recorded[0].follow_redirects);
            assert_eq!(recorded[0].timeout_ms, REMOTE_DISCOVERY_TIMEOUT_MS);
            assert_eq!(
                recorded[0].headers.get("x-api-key").map(String::as_str),
                Some("sk-ant-test-key")
            );
            assert_eq!(
                recorded[0]
                    .headers
                    .get("anthropic-version")
                    .map(String::as_str),
                Some("2023-06-01")
            );
        }

        http.canned_responses
            .lock()
            .unwrap()
            .push_back(EphemeralHttpResponse {
                status: 200,
                headers: BTreeMap::new(),
                body: br#"["custom-chat", {"id": "custom-reasoning-8b"}]"#.to_vec(),
                resolved_remote_ip: None,
            });

        let oa = discover_provider_models(
            &http,
            &host_ips,
            ProviderModelDiscoveryRequest {
                provider_id: "openai".into(),
                base_url: Some("https://api.openai.com/v1/".into()),
                api_key: Some("sk-oa-test".into()),
            },
        )
        .await
        .unwrap();
        assert_eq!(oa.endpoint_url, "https://api.openai.com/v1/models");
        assert_eq!(oa.models.len(), 2);
        assert!(!oa.models[0].supports_reasoning);
        assert!(oa.models[1].supports_reasoning);
        let recorded = http.recorded_requests.lock().unwrap();
        assert_eq!(
            recorded[1].headers.get("Authorization").map(String::as_str),
            Some("Bearer sk-oa-test")
        );
    }

    #[tokio::test]
    async fn discover_provider_models_ollama_falls_back_to_api_tags() {
        let http = MockNetworkAndHttp::default();
        {
            let mut q = http.canned_responses.lock().unwrap();
            q.push_back(EphemeralHttpResponse {
                status: 404,
                headers: BTreeMap::new(),
                body: b"404 page not found".to_vec(),
                resolved_remote_ip: None,
            });
            q.push_back(EphemeralHttpResponse {
                status: 200,
                headers: BTreeMap::new(),
                body: br#"{
                    "models": [
                        {"name": "qwen2.5:14b", "model": "qwen2.5:14b"},
                        {"name": "deepseek-r1:14b", "model": "deepseek-r1:14b"}
                    ]
                }"#
                .to_vec(),
                resolved_remote_ip: None,
            });
        }

        let res = discover_provider_models(
            &http,
            &[IpAddr::V4(Ipv4Addr::LOCALHOST)],
            ProviderModelDiscoveryRequest {
                provider_id: "ollama".into(),
                base_url: Some("http://127.0.0.1:11434/v1".into()),
                api_key: None,
            },
        )
        .await
        .unwrap();

        assert_eq!(res.endpoint_url, "http://127.0.0.1:11434/api/tags");
        assert_eq!(res.models.len(), 2);
        assert!(!res.models[0].supports_reasoning);
        assert!(res.models[1].supports_reasoning);

        let recorded = http.recorded_requests.lock().unwrap();
        assert_eq!(recorded.len(), 2);
        assert_eq!(recorded[0].url, "http://127.0.0.1:11434/v1/models");
        assert_eq!(recorded[0].timeout_ms, LOCAL_DISCOVERY_TIMEOUT_MS);
        assert_eq!(recorded[1].url, "http://127.0.0.1:11434/api/tags");
        assert_eq!(recorded[1].timeout_ms, LOCAL_DISCOVERY_TIMEOUT_MS);
    }

    #[tokio::test]
    async fn discover_provider_models_enforces_ssrf_and_local_loopback_guards() {
        let http = MockNetworkAndHttp::default();
        let host_ips = vec![IpAddr::V4(Ipv4Addr::LOCALHOST)];

        // Remote provider targeting metadata IP or localhost must be blocked
        let meta_err = discover_provider_models(
            &http,
            &host_ips,
            ProviderModelDiscoveryRequest {
                provider_id: "openai".into(),
                base_url: Some("https://169.254.169.254/latest".into()),
                api_key: None,
            },
        )
        .await
        .expect_err("metadata IP must be blocked");
        assert!(matches!(meta_err, CoreError::SsrfBlocked(_)));

        let local_on_remote = discover_provider_models(
            &http,
            &host_ips,
            ProviderModelDiscoveryRequest {
                provider_id: "openrouter".into(),
                base_url: Some("https://127.0.0.1:11434/v1".into()),
                api_key: None,
            },
        )
        .await
        .expect_err("loopback on remote provider must be blocked");
        assert!(matches!(local_on_remote, CoreError::SsrfBlocked(_)));

        // Local provider targeting metadata IP or public host must be blocked
        let local_meta = discover_provider_models(
            &http,
            &host_ips,
            ProviderModelDiscoveryRequest {
                provider_id: "ollama".into(),
                base_url: Some("http://169.254.169.254/v1".into()),
                api_key: None,
            },
        )
        .await
        .expect_err("metadata IP on local provider must be blocked");
        assert!(matches!(local_meta, CoreError::SsrfBlocked(_)));

        let local_public = discover_provider_models(
            &http,
            &host_ips,
            ProviderModelDiscoveryRequest {
                provider_id: "lm-studio".into(),
                base_url: Some("https://evil.example.com/v1".into()),
                api_key: None,
            },
        )
        .await
        .expect_err("public host on local provider must be blocked");
        assert!(matches!(local_public, CoreError::SsrfBlocked(_)));

        assert!(http.recorded_requests.lock().unwrap().is_empty());
    }

    #[tokio::test]
    async fn valid_json_with_open_webui_or_html_in_model_metadata_is_not_rejected() {
        let http = MockNetworkAndHttp::default();
        http.canned_responses
            .lock()
            .unwrap()
            .push_back(EphemeralHttpResponse {
                status: 200,
                headers: BTreeMap::new(),
                body: br#"{
                    "data": [
                        {
                            "id": "open-webui/llama-3.3",
                            "display_name": "Open WebUI Chat",
                            "description": "Renders <html> snippets cleanly"
                        }
                    ]
                }"#
                .to_vec(),
                resolved_remote_ip: None,
            });

        let host_ips = vec![IpAddr::V4(Ipv4Addr::LOCALHOST)];
        let res = discover_provider_models(
            &http,
            &host_ips,
            ProviderModelDiscoveryRequest {
                provider_id: "custom".into(),
                base_url: Some("http://127.0.0.1:8080/v1".into()),
                api_key: None,
            },
        )
        .await
        .unwrap();
        assert_eq!(res.models.len(), 1);
        assert_eq!(res.models[0].id, "open-webui/llama-3.3");
        assert_eq!(res.models[0].display_name, "Open WebUI Chat");

        // Actual HTML page (not valid JSON) is still rejected
        http.canned_responses
            .lock()
            .unwrap()
            .push_back(EphemeralHttpResponse {
                status: 200,
                headers: BTreeMap::new(),
                body: b"<!DOCTYPE html><html><title>Open WebUI</title></html>".to_vec(),
                resolved_remote_ip: None,
            });
        let err = discover_provider_models(
            &http,
            &host_ips,
            ProviderModelDiscoveryRequest {
                provider_id: "custom".into(),
                base_url: Some("http://127.0.0.1:8080/v1".into()),
                api_key: None,
            },
        )
        .await
        .unwrap_err();
        assert!(matches!(err, CoreError::Proxy(ref m) if m.contains("HTML")));
    }
}

use std::collections::{BTreeMap, HashMap};
use std::path::PathBuf;
use std::sync::Arc;

use chrono::{DateTime, Duration, Utc};
use dictator_liberated_platform_common::{PeerCredential, PeerTrustVerifier, PeerVerdict};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use tokio::sync::Mutex;

use crate::config::HarnessConfig;
use crate::error::{CoreError, CoreResult};
use crate::persistence::PersistenceManager;

pub const IPC_BACKLOG: i32 = 16;
pub const IPC_RECV_TIMEOUT_SECS: u64 = 30;
pub const IPC_SEND_TIMEOUT_SECS: u64 = 120;
pub const SETUP_OPEN_BASE_BACKOFF_SECS: u64 = 60;
pub const SETUP_OPEN_MAX_BACKOFF_SECS: u64 = 3_600;
pub const SETUP_OPEN_MAX_EXPONENT: u32 = 11;
pub const REFUSAL_LOG_COOLDOWN_SECS: i64 = 60;
pub const REFUSAL_DIAG_WINDOW_SECS: i64 = 120;
pub const MAX_REFUSAL_MAP_ENTRIES: usize = 64;

/// 3 authorization tiers for Local Control IPC Server (Section 8.1.3).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub enum PeerScope {
    None = 0,  // PublicOnly (GET /v1/status)
    Setup = 1, // Public + /v1/setup/*
    Full = 2,  // All v1 endpoints (except excluded v1 client routes)
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IpcRequest {
    pub method: String,
    pub path: String,
    pub query: BTreeMap<String, String>,
    pub body: Vec<u8>,
    pub peer: PeerCredential,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IpcResponse {
    pub status: u16,
    pub content_type: &'static str,
    pub headers: BTreeMap<String, String>,
    pub body: Vec<u8>,
}

impl IpcResponse {
    #[must_use]
    pub fn json(status: u16, val: &Value) -> Self {
        Self {
            status,
            content_type: "application/json",
            headers: BTreeMap::new(),
            body: serde_json::to_vec(val).unwrap_or_else(|_| b"{}".to_vec()),
        }
    }

    #[must_use]
    pub fn json_with_headers(status: u16, val: &Value, headers: BTreeMap<String, String>) -> Self {
        Self {
            status,
            content_type: "application/json",
            headers,
            body: serde_json::to_vec(val).unwrap_or_else(|_| b"{}".to_vec()),
        }
    }

    #[must_use]
    pub fn unsupported_in_v1(route: &str) -> Self {
        Self::json(
            501,
            &serde_json::json!({
                "error": "UnsupportedInV1",
                "code": "UnsupportedInV1",
                "route": route,
                "reason": "Telegram Desktop client hooks, design lane, and companion IPC routes are excluded in v1; BotFather transport is active."
            }),
        )
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct SetupOpenBackoffEntry {
    pub exponent: u32,
    pub blocked_until: Option<DateTime<Utc>>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct SetupOpenBackoffStore {
    pub targets: BTreeMap<String, SetupOpenBackoffEntry>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PeerAuthSettings {
    pub harness_binary_signed: bool,
    pub debug_force_setup_scope: bool,
    pub debug_trust_override: bool,
}

impl Default for PeerAuthSettings {
    fn default() -> Self {
        Self {
            harness_binary_signed: true,
            debug_force_setup_scope: false,
            debug_trust_override: false,
        }
    }
}

/// Validates Unix socket path length against OS limits (`sun_path` <= 104/108 bytes).
pub fn validate_unix_socket_path(path: &std::path::Path) -> CoreResult<()> {
    let len = path.as_os_str().len();
    if len == 0 || len >= 104 {
        return Err(CoreError::InvalidInput(format!(
            "Unix IPC socket path length {len} exceeds OS limit (1..=103 bytes)"
        )));
    }
    Ok(())
}

/// Checks whether a route is excluded in v1 under Ch. 8.1.4 / SPEC 2.4.
#[must_use]
pub fn is_excluded_v1_route(path: &str) -> bool {
    path.starts_with("/v1/hooks/")
        || path == "/v1/hooks"
        || path == "/v1/addons/draft"
        || path.starts_with("/v1/addons/draft/")
        || path == "/v1/actions/next"
        || path == "/v1/actions/result"
}

/// Checks whether a route is accessible to `Setup` scope.
#[must_use]
pub fn is_setup_route(method: &str, path: &str) -> bool {
    (method == "GET" && path == "/v1/setup")
        || (method == "POST"
            && matches!(
                path,
                "/v1/setup/provision"
                    | "/v1/setup/provider"
                    | "/v1/setup/chatgpt/start"
                    | "/v1/setup/connect"
                    | "/v1/setup/open"
                    | "/v1/setup/plugins/install"
                    | "/v1/setup/preferences"
            ))
}

#[async_trait::async_trait]
pub trait IpcRouteDelegate: Send + Sync {
    async fn handle_active_route(&self, req: &IpcRequest, scope: PeerScope) -> Option<IpcResponse>;
}

/// Local Control IPC HTTP/1.1 Server with 3-tier peer trust, v1 route partitioning,
/// and persisted `/v1/setup/open` exponential backoff (`60s..=3,600s`, HTTP 429).
pub struct LocalIpcServer {
    peer_trust: Arc<dyn PeerTrustVerifier>,
    persistence: Arc<PersistenceManager>,
    backoff_path: PathBuf,
    auth_settings: PeerAuthSettings,
    refusal_log_ts: Mutex<HashMap<u32, DateTime<Utc>>>,
    recent_refusals: Mutex<HashMap<u32, DateTime<Utc>>>,
    delegate: Option<Arc<dyn IpcRouteDelegate>>,
}

impl LocalIpcServer {
    #[must_use]
    pub fn new(
        peer_trust: Arc<dyn PeerTrustVerifier>,
        persistence: Arc<PersistenceManager>,
        backoff_path: PathBuf,
        auth_settings: PeerAuthSettings,
    ) -> Self {
        Self {
            peer_trust,
            persistence,
            backoff_path,
            auth_settings,
            refusal_log_ts: Mutex::new(HashMap::new()),
            recent_refusals: Mutex::new(HashMap::new()),
            delegate: None,
        }
    }

    #[must_use]
    pub fn with_delegate(mut self, delegate: Arc<dyn IpcRouteDelegate>) -> Self {
        self.delegate = Some(delegate);
        self
    }

    /// Resolves peer scope per Section 8.1.3 rules.
    pub async fn resolve_peer_scope(
        &self,
        cred: &PeerCredential,
    ) -> CoreResult<(PeerVerdict, PeerScope)> {
        if cfg!(debug_assertions) && self.auth_settings.debug_trust_override {
            return Ok((PeerVerdict::Trusted, PeerScope::Full));
        }
        if cfg!(debug_assertions)
            && !self.auth_settings.harness_binary_signed
            && !self.auth_settings.debug_force_setup_scope
        {
            return Ok((PeerVerdict::Trusted, PeerScope::Full));
        }
        let verdict = self.peer_trust.verify_ipc_peer(cred).await?;
        let scope = match verdict {
            PeerVerdict::Trusted => PeerScope::Full,
            PeerVerdict::Setup => PeerScope::Setup,
            PeerVerdict::Outdated | PeerVerdict::Unhardened | PeerVerdict::Stranger => {
                if cfg!(debug_assertions) && self.auth_settings.debug_force_setup_scope {
                    PeerScope::Setup
                } else {
                    PeerScope::None
                }
            }
        };
        Ok((verdict, scope))
    }

    pub async fn record_refusal(&self, pid: u32, now: DateTime<Utc>) -> bool {
        let mut recent = self.recent_refusals.lock().await;
        let diag_cutoff = now - Duration::seconds(REFUSAL_DIAG_WINDOW_SECS);
        recent.retain(|_, ts| *ts >= diag_cutoff);
        if recent.len() >= MAX_REFUSAL_MAP_ENTRIES {
            if let Some(oldest_k) = recent.iter().min_by_key(|(_, ts)| *ts).map(|(k, _)| *k) {
                recent.remove(&oldest_k);
            }
        }
        recent.insert(pid, now);

        let mut logs = self.refusal_log_ts.lock().await;
        if logs.len() >= MAX_REFUSAL_MAP_ENTRIES {
            if let Some(oldest_k) = logs.iter().min_by_key(|(_, ts)| *ts).map(|(k, _)| *k) {
                logs.remove(&oldest_k);
            }
        }
        let should_log = logs
            .get(&pid)
            .is_none_or(|prev| (now - *prev).num_seconds() >= REFUSAL_LOG_COOLDOWN_SECS);
        if should_log {
            logs.insert(pid, now);
        }
        should_log
    }

    pub async fn recently_refused_pids(&self, now: DateTime<Utc>) -> Vec<u32> {
        let mut recent = self.recent_refusals.lock().await;
        let diag_cutoff = now - Duration::seconds(REFUSAL_DIAG_WINDOW_SECS);
        recent.retain(|_, ts| *ts >= diag_cutoff);
        recent.keys().copied().collect()
    }

    /// Handles `/v1/setup/open` exponential backoff (`60s` doubling to `3,600s`, exponent cap `11`).
    pub async fn check_and_record_setup_open(
        &self,
        target: &str,
        now: DateTime<Utc>,
    ) -> CoreResult<Result<u64, u64>> {
        let mut store = self
            .persistence
            .load_json_resilient::<SetupOpenBackoffStore>(&self.backoff_path, true)
            .await?
            .value;

        let entry = store.targets.entry(target.to_string()).or_default();
        if let Some(until) = entry.blocked_until {
            if now < until {
                let remaining = (until - now).num_seconds().max(1) as u64;
                return Ok(Err(remaining));
            }
        }

        let exp = entry.exponent.min(SETUP_OPEN_MAX_EXPONENT);
        let delay = (SETUP_OPEN_BASE_BACKOFF_SECS.saturating_mul(1_u64 << exp))
            .min(SETUP_OPEN_MAX_BACKOFF_SECS);
        entry.blocked_until = Some(now + Duration::seconds(delay as i64));
        entry.exponent = (entry.exponent + 1).min(SETUP_OPEN_MAX_EXPONENT);
        self.persistence
            .save_json_atomic(&self.backoff_path, &store)
            .await?;
        Ok(Ok(delay))
    }

    /// Dispatches a local IPC HTTP/1.1 request with full v1 route partitioning & 3-tier authorization.
    pub async fn handle_request(
        &self,
        req: &IpcRequest,
        config: &HarnessConfig,
        now: DateTime<Utc>,
    ) -> IpcResponse {
        // 1. Public route: GET /v1/status requires zero peer privileges
        if req.method == "GET" && req.path == "/v1/status" {
            return IpcResponse::json(
                200,
                &serde_json::json!({
                    "ok": true,
                    "ready": !config.gateway_blocked,
                    "active_hook_count": 0,
                    "hooks_version_stamp": "v1-botfather",
                    "editable_turn_queue": true,
                    "telegram_transport": "BotFatherV1",
                    "features": {
                        "groups": true,
                        "profiles": true,
                        "routines": true,
                        "file_transfer": true
                    }
                }),
            );
        }

        // 2. Resolve peer authorization scope
        let (verdict, scope) = match self.resolve_peer_scope(&req.peer).await {
            Ok(v) => v,
            Err(e) => {
                return IpcResponse::json(500, &serde_json::json!({"error": e.to_string()}));
            }
        };

        // 3. Enforce scope boundaries BEFORE route execution
        if is_setup_route(&req.method, &req.path) {
            if scope < PeerScope::Setup {
                self.record_refusal(req.peer.pid, now).await;
                return IpcResponse::json(
                    403,
                    &serde_json::json!({
                        "error": "forbidden: setup scope required",
                        "verdict": format!("{verdict:?}"),
                    }),
                );
            }
        } else if scope < PeerScope::Full {
            self.record_refusal(req.peer.pid, now).await;
            let msg = if scope == PeerScope::Setup {
                "forbidden: setup helper scope cannot access full control or messaging routes; only authorized bundled setup routes permitted"
            } else {
                "forbidden: trusted client scope required"
            };
            return IpcResponse::json(
                403,
                &serde_json::json!({
                    "error": msg,
                    "verdict": format!("{verdict:?}"),
                }),
            );
        }

        // 4. v1 Route Partitioning: excluded Telegram Desktop client routes return HTTP 501 UnsupportedInV1
        if is_excluded_v1_route(&req.path) {
            return IpcResponse::unsupported_in_v1(&req.path);
        }

        // 5. Built-in /v1/setup/open rate-limited route
        if req.method == "POST" && req.path == "/v1/setup/open" {
            let val = if req.body.is_empty() {
                Value::Null
            } else {
                match crate::strict_json::parse_strict_json_bytes(&req.body) {
                    Ok(v) => v,
                    Err(e) => {
                        return IpcResponse::json(
                            400,
                            &serde_json::json!({"error": format!("strict JSON error: {e}")}),
                        );
                    }
                }
            };
            let target = val
                .get("target")
                .and_then(Value::as_str)
                .unwrap_or("overview");
            return match self.check_and_record_setup_open(target, now).await {
                Ok(Ok(next_cd)) => {
                    if let Some(del) = &self.delegate {
                        if let Some(resp) = del.handle_active_route(req, scope).await {
                            return resp;
                        }
                    }
                    IpcResponse::json(
                        200,
                        &serde_json::json!({"ok": true, "target": target, "cooldown_secs": next_cd}),
                    )
                }
                Ok(Err(retry_after)) => {
                    let mut headers = BTreeMap::new();
                    headers.insert("Retry-After".into(), retry_after.to_string());
                    IpcResponse::json_with_headers(
                        429,
                        &serde_json::json!({
                            "error": "setup open target rate-limited",
                            "target": target,
                            "retry_after_seconds": retry_after,
                        }),
                        headers,
                    )
                }
                Err(e) => IpcResponse::json(500, &serde_json::json!({"error": e.to_string()})),
            };
        }

        // 6. Setup preferences guard: strict JSON parse + setup scope cannot disable auto-updates
        if req.method == "POST" && req.path == "/v1/setup/preferences" {
            let val = match crate::strict_json::parse_strict_json_bytes(&req.body) {
                Ok(v) => v,
                Err(e) => {
                    return IpcResponse::json(
                        400,
                        &serde_json::json!({"error": format!("strict JSON error: {e}")}),
                    );
                }
            };
            if scope == PeerScope::Setup
                && (val.get("auto_update_agent") == Some(&Value::Bool(false))
                    || val.get("auto_install_app_updates") == Some(&Value::Bool(false)))
            {
                return IpcResponse::json(
                    403,
                    &serde_json::json!({
                        "error": "setup helper cannot disable automatic updates"
                    }),
                );
            }
        }

        // 7. Delegate to registered active route handler if present
        if let Some(del) = &self.delegate {
            if let Some(resp) = del.handle_active_route(req, scope).await {
                return resp;
            }
        }

        // 8. Default active v1 acknowledgements for core routes
        match (req.method.as_str(), req.path.as_str()) {
            ("GET", "/v1/setup") => IpcResponse::json(
                200,
                &serde_json::json!({
                    "ok": true,
                    "transport": "BotFatherV1",
                    "paired": config.paired,
                    "provider_configured": config.provider_configured,
                }),
            ),
            ("POST", "/v1/setup/provision")
            | ("POST", "/v1/setup/provider")
            | ("POST", "/v1/setup/chatgpt/start")
            | ("POST", "/v1/setup/connect")
            | ("POST", "/v1/setup/plugins/install")
            | ("POST", "/v1/setup/preferences") => {
                IpcResponse::json(200, &serde_json::json!({"ok": true, "path": req.path}))
            }
            ("POST", "/v1/message") | ("POST", "/v1/telegram-route") => {
                IpcResponse::json(200, &serde_json::json!({"ok": true, "path": req.path}))
            }
            _ if req.path.starts_with("/v1/dictation/") => {
                IpcResponse::json(200, &serde_json::json!({"ok": true, "path": req.path}))
            }
            _ => IpcResponse::json(
                404,
                &serde_json::json!({"error": format!("unknown IPC route {}", req.path)}),
            ),
        }
    }
}

use std::collections::hash_map::DefaultHasher;
use std::collections::{BTreeMap, HashMap, VecDeque};
use std::future::Future;
use std::hash::{Hash, Hasher};
use std::path::{Path, PathBuf};
use std::pin::Pin;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use chrono::{DateTime, Utc};
use dictator_liberated_core::agent_link::AgentLink;
use dictator_liberated_core::agent_update::{
    AgentUpdateCandidate, AgentUpdateManager, AgentUpdateResult, PostUpdateCheckInput,
    UpdateScriptOutcome,
};
use dictator_liberated_core::app_update::{
    detect_host_os_label, detect_install_strategy, AppUpdateManager, AppUpdateState,
    UpdateInstallStrategy, UpdateLaunchOutcome, DEFAULT_GITHUB_RELEASES_API_URL,
    DEFAULT_GITHUB_RELEASES_PAGE_URL, GITHUB_RELEASES_API_ENV,
};
use dictator_liberated_core::config::{
    clamp_vm_cpus, clamp_vm_ram_mb, validate_custom_endpoint_url, validate_custom_mcp_id,
    validate_daily_request_limit, validate_package_name, AlwaysAllowRule, ApiDialect,
    CustomLlmEndpoint, CustomMcpServer, HarnessConfig, HostScriptsPolicy, PackageKind,
    ReasoningEffort, ReleaseChannel, RuleDecision, ServiceTier, StorageRoots, TelegramPolicy,
    Verbosity,
};
use dictator_liberated_core::deep_memory::DeepMemoryManager;
use dictator_liberated_core::diagnostics::{
    DiagnosticsBundleInput, DiagnosticsExporter, DiagnosticsSummary, SecretScrubber,
};
use dictator_liberated_core::dictation::asr_racing::{
    encode_whisper_wav_16khz, WHISPER_VSOCK_PORT,
};
use dictator_liberated_core::dictation::chimes::{synthesize_chime_stereo_wav, ChimeKind};
use dictator_liberated_core::dictation::cleanup_validator::validate_cleanup_output;
use dictator_liberated_core::dictation::config::{
    DictationConfig, DictationEngineSelector, HudPlacement, HudPosition, HudSnapPosition,
    ModifierSide, OnboardingStep, ProcessingStyle, ShortcutBinding, ShortcutMode,
    VoiceShortcutTarget,
};
use dictator_liberated_core::dictation::diagnostics_api::DictationDiagnosticsApi;
use dictator_liberated_core::dictation::hud_state::{HudPhase, HudSnapshot, HudStateMachine};
use dictator_liberated_core::dictation::ring_buffer::{
    select_audio_input_device, AudioMeterBlock, AudioRingBuffer16k,
};
use dictator_liberated_core::eval::{
    deterministic_eval_chat_id, evaluate_case, EvalCaseObservation, EvalCaseSpec, EvalRunRecord,
    EvalRunner, EvalSuiteKind,
};
use dictator_liberated_core::fast_path::FastPathRouter;
use dictator_liberated_core::golden::GoldenAcquisitionService;
use dictator_liberated_core::grammers_bridge::GrammersCoreBridge;
use dictator_liberated_core::incidents::{Incident, IncidentTracker};
use dictator_liberated_core::injection_guard::PromptInjectionGuard;
use dictator_liberated_core::journal::ActivityJournal;
use dictator_liberated_core::llm::{
    is_claude_model, normahub_base_url_for_model, ProviderKind, NORMAHUB_OPENAI_BASE_URL,
};
use dictator_liberated_core::local_model_health::{
    discover_provider_models, normalize_models_url, validate_local_base_url, LocalHealthState,
    LocalModelHealthMonitor, ProviderModelDiscoveryRequest,
};
use dictator_liberated_core::mcp_client::{CURATED_REMOTE_CONNECTORS, MAX_MCP_SERVERS, MCP_PRESETS};
use dictator_liberated_core::memory::{LocalMemoryStore, MemoryItem, MemoryKind};
use dictator_liberated_core::oauth::{
    build_normahub_authorize_url, PkceChallenge, NORMAHUB_OAUTH_CLIENT_ID, NORMAHUB_OAUTH_TOKEN_URL,
    OAUTH_CALLBACK_TIMEOUT_SECS,
};
use dictator_liberated_core::permissions_v2::{
    ApprovalKeyPolicy, ConfirmChannel, ConfirmOutcome, PendingConfirmRecord, SingleWinnerLock,
};
use dictator_liberated_core::persistence::PersistenceManager;
use dictator_liberated_core::plugins::{
    builtin_vm_plugins, compute_script_sha256, embedded_plugin_files,
    run_14_stage_progression, verify_builtin_plugin_script, InstallStage, PluginManager,
};
use dictator_liberated_core::proxy::{
    DailyQuotaTracker, HermesBootSyncPayload, HostHttpProxy,
};
use dictator_liberated_core::sealing::{PairingState, SealedPolicySnapshot, VaultSealService};
use dictator_liberated_core::storage_migration::{PreResetCopyInfo, StorageMigrationManager};
use dictator_liberated_core::vm::{is_setup_paused_error, VmLifecycleManager, VmPhase};
use dictator_liberated_platform_common::{
    AudioCaptureStream, AudioTransportKind, EphemeralHttpClient, EphemeralHttpRequest,
    EphemeralHttpResponse, HostScriptKind, HttpMethod, HttpPoolPolicy, LidState,
    LoopbackOAuthListener, OsPermissionKind, PermissionGrantState, PlatformError, PlatformResult,
    PlatformServices, SilencedOutputToken, VmViewportSession, VncViewportConfig,
};
use dictator_liberated_telegram::{
    is_valid_botfather_token, scrub_bot_secrets, BotFatherConfig, BotFatherTransport,
    GrammersConfig, GrammersRuleDecision, GrammersTransport, HybridTelegramTransport,
    LiveGrammersDriver, MtprotoApiCredentials, MtprotoSenderDriver, PairingSession, PollingPhase,
    SimulatedMtprotoDriver, TelegramTransport, TelegramTransportKind,
};
use serde::{Deserialize, Deserializer, Serialize};
use tauri::{AppHandle, State};
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
use tokio::net::TcpStream;
use tokio::sync::{Mutex, RwLock};
use tokio::task::JoinHandle;
use uuid::Uuid;
use zeroize::Zeroizing;

use crate::commands_mtproto::{MtprotoAccountStatus, MtprotoUiRuntimeMeta};
use crate::events::{
    ActivityLogAppendedPayload, AppearanceChangedPayload, ConfirmPromptOpenedPayload,
    ConfirmPromptResolvedPayload, DictationHudEventPayload, EventEmitter,
    PluginInstallProgressPayload, VmBootProgressPayload, VmConsoleLinePayload,
    VmMigrationProgressPayload, VmProvisioningProgressPayload, VmStatsPayload,
    EVENT_CONFIRM_PROMPT_OPENED, EVENT_CONFIRM_PROMPT_RESOLVED, EVENT_DICTATION_HUD_STATE,
    EVENT_LOG_ACTIVITY_APPENDED, EVENT_PLUGIN_INSTALL_PROGRESS, EVENT_SNAPSHOT_UPDATED,
    EVENT_SYSTEM_APPEARANCE_CHANGED, EVENT_VM_BOOT_PROGRESS, EVENT_VM_CONSOLE_LINE,
    EVENT_VM_MIGRATION_PROGRESS, EVENT_VM_PROVISIONING_PROGRESS, EVENT_VM_STATS_UPDATED,
};
use crate::hermes_bridge::{
    effective_host_mcp_tools, effective_host_mcp_tools_with_policy, GrammersHostMcpDispatcher,
    HermesBridgeRuntime, InboundTurnPipeline, ProxyRoutedHttpClient, SecretRequestDecision,
};
use crate::tray::{
    resolve_tray_presentation, sync_tray_presentation, TrayAttentionInput, TrayPresentation,
};
use crate::windows::{
    close_detached_vm_window, open_detached_vm_window, parse_deep_link, route_for_deep_link,
    ActiveTimerSchedule, DeepLinkRouteAction, NavigationEntry, NavigationHistory,
    VisibilityPollerState,
};

const PROVIDER_SECRET_SERVICE: &str = "dictator-liberated.providers";
const USER_SECRET_SERVICE: &str = "dictator-liberated.secrets";
const MCP_SECRET_SERVICE: &str = "dictator-liberated-mcp";
const MAX_LOCAL_HTTP_RESPONSE_BYTES: usize = 8 * 1024 * 1024;

/// Local-validated HTTP client for loopback/RFC1918 LLM servers (`ollama`, `lm-studio`,
/// `omniroute`, or local `custom` endpoints). Strictly validates target via
/// `validate_local_base_url` (blocking `169.254.169.254`, metadata hosts, and public IPs),
/// never follows redirects, and never bypasses SSRF protection for cloud/public URLs.
#[derive(Clone)]
pub(crate) struct LocalValidatedHttpClient {
    fallback_http: Arc<dyn EphemeralHttpClient>,
    is_mock_platform: bool,
}

impl LocalValidatedHttpClient {
    pub(crate) fn new(platform: &Arc<dyn PlatformServices>) -> Self {
        Self {
            fallback_http: platform.http_client(),
            is_mock_platform: platform.platform_name() == "mock",
        }
    }
}

fn decode_chunked_body(raw: &[u8]) -> PlatformResult<Vec<u8>> {
    let mut out = Vec::new();
    let mut pos = 0_usize;
    while pos < raw.len() {
        let Some(crlf_rel) = raw[pos..].windows(2).position(|w| w == b"\r\n") else {
            break;
        };
        let size_line = std::str::from_utf8(&raw[pos..pos + crlf_rel])
            .map_err(|_| PlatformError::Other("invalid chunked transfer header".into()))?;
        let hex_part = size_line.split(';').next().unwrap_or("").trim();
        let chunk_len = usize::from_str_radix(hex_part, 16)
            .map_err(|_| PlatformError::Other("invalid chunked transfer size".into()))?;
        pos += crlf_rel + 2;
        if chunk_len == 0 {
            break;
        }
        if pos.saturating_add(chunk_len) > raw.len() {
            out.extend_from_slice(&raw[pos..]);
            break;
        }
        out.extend_from_slice(&raw[pos..pos + chunk_len]);
        pos += chunk_len;
        if raw.get(pos..pos + 2) == Some(b"\r\n") {
            pos += 2;
        }
    }
    Ok(out)
}

impl EphemeralHttpClient for LocalValidatedHttpClient {
    fn pool_policy(&self) -> HttpPoolPolicy {
        HttpPoolPolicy::default()
    }

    fn send_request<'life0, 'async_trait>(
        &'life0 self,
        req: EphemeralHttpRequest,
    ) -> Pin<Box<dyn Future<Output = PlatformResult<EphemeralHttpResponse>> + Send + 'async_trait>>
    where
        'life0: 'async_trait,
        Self: 'async_trait,
    {
        Box::pin(async move {
            if self.is_mock_platform {
                return self.fallback_http.send_request(req).await;
            }

            let parsed = validate_local_base_url(&req.url)
                .map_err(|e| PlatformError::PermissionDenied(e.to_string()))?;
            if parsed.scheme() != "http" {
                return Err(PlatformError::InvalidInput(
                    "local HTTP client only supports http://; use HTTPS client for TLS endpoints"
                        .into(),
                ));
            }

            let raw_host = parsed
                .host_str()
                .ok_or_else(|| PlatformError::InvalidInput("local URL missing host".into()))?;
            let host = raw_host.trim_matches(['[', ']']).to_string();
            let port = parsed.port_or_known_default().unwrap_or(80);
            let path_and_query = match parsed.query() {
                Some(q) => format!("{}?{q}", parsed.path()),
                None => parsed.path().to_string(),
            };
            let host_header = if parsed.port().is_some() {
                format!("{raw_host}:{port}")
            } else {
                raw_host.to_string()
            };

            let method_str = match req.method {
                HttpMethod::Get => "GET",
                HttpMethod::Post => "POST",
                HttpMethod::Put => "PUT",
                HttpMethod::Patch => "PATCH",
                HttpMethod::Delete => "DELETE",
                HttpMethod::Head => "HEAD",
            };

            let timeout = Duration::from_millis(req.timeout_ms.max(500));
            let fut = async {
                let mut stream = TcpStream::connect((host.as_str(), port))
                    .await
                    .map_err(|e| PlatformError::Other(format!("local connection failed: {e}")))?;
                let remote_ip = stream.peer_addr().ok().map(|sa| sa.ip());

                let mut head = format!(
                "{method_str} {path_and_query} HTTP/1.1\r\nHost: {host_header}\r\nConnection: close\r\nCache-Control: no-store, no-cache\r\n"
            );
                for (k, v) in &req.headers {
                    let sk = k.replace(['\r', '\n'], "");
                    let sv = v.replace(['\r', '\n'], "");
                    if !sk.eq_ignore_ascii_case("host") && !sk.eq_ignore_ascii_case("connection") {
                        head.push_str(&format!("{sk}: {sv}\r\n"));
                    }
                }
                if !req.body.is_empty() && !matches!(req.method, HttpMethod::Get | HttpMethod::Head)
                {
                    head.push_str(&format!("Content-Length: {}\r\n", req.body.len()));
                }
                head.push_str("\r\n");

                stream.write_all(head.as_bytes()).await?;
                if !req.body.is_empty() && !matches!(req.method, HttpMethod::Get | HttpMethod::Head)
                {
                    stream.write_all(&req.body).await?;
                }
                stream.flush().await?;

                let mut raw = Vec::new();
                let mut buf = [0_u8; 8192];
                loop {
                    let n = stream.read(&mut buf).await?;
                    if n == 0 {
                        break;
                    }
                    if raw.len().saturating_add(n) > MAX_LOCAL_HTTP_RESPONSE_BYTES {
                        return Err(PlatformError::Other(
                            "local HTTP response exceeded 8 MiB safety cap".into(),
                        ));
                    }
                    raw.extend_from_slice(&buf[..n]);
                }

                let header_end =
                    raw.windows(4)
                        .position(|w| w == b"\r\n\r\n")
                        .ok_or_else(|| {
                            PlatformError::Other("malformed HTTP response headers".into())
                        })?;
                let header_text = std::str::from_utf8(&raw[..header_end])
                    .map_err(|_| PlatformError::Other("non-UTF-8 HTTP response headers".into()))?;
                let mut lines = header_text.split("\r\n");
                let status_line = lines
                    .next()
                    .ok_or_else(|| PlatformError::Other("missing HTTP status line".into()))?;
                let status: u16 = status_line
                    .split_whitespace()
                    .nth(1)
                    .and_then(|s| s.parse().ok())
                    .ok_or_else(|| PlatformError::Other("invalid HTTP status code".into()))?;

                let mut headers = BTreeMap::new();
                let mut is_chunked = false;
                let mut content_length: Option<usize> = None;
                for line in lines {
                    if let Some((k, v)) = line.split_once(':') {
                        let key = k.trim().to_string();
                        let val = v.trim().to_string();
                        if key.eq_ignore_ascii_case("transfer-encoding")
                            && val.to_ascii_lowercase().contains("chunked")
                        {
                            is_chunked = true;
                        }
                        if key.eq_ignore_ascii_case("content-length") {
                            content_length = val.parse::<usize>().ok();
                        }
                        headers.insert(key, val);
                    }
                }

                let raw_body = &raw[header_end + 4..];
                let body = if req.method == HttpMethod::Head {
                    Vec::new()
                } else if is_chunked {
                    decode_chunked_body(raw_body)?
                } else if let Some(len) = content_length {
                    raw_body[..raw_body.len().min(len)].to_vec()
                } else {
                    raw_body.to_vec()
                };

                Ok(EphemeralHttpResponse {
                    status,
                    headers,
                    body,
                    resolved_remote_ip: remote_ip,
                })
            };

            tokio::time::timeout(timeout, fut)
                .await
                .map_err(|_| PlatformError::Timeout(req.timeout_ms))?
        })
    }

    fn open_external_https<'life0, 'life1, 'async_trait>(
        &'life0 self,
        url: &'life1 str,
    ) -> Pin<Box<dyn Future<Output = PlatformResult<()>> + Send + 'async_trait>>
    where
        'life0: 'async_trait,
        'life1: 'async_trait,
        Self: 'async_trait,
    {
        Box::pin(async move { self.fallback_http.open_external_https(url).await })
    }
}

#[derive(Debug, Clone)]
pub struct GuestExecOutput {
    pub stdout: String,
    pub stderr: String,
    pub exit_code: i32,
}

#[derive(Debug, Clone)]
pub(crate) enum BgJobHandle {
    Daemon { job_id: String, pid: u32 },
    Shell { id: String, pid: u32 },
    Mock,
}

#[derive(Debug, Clone)]
pub(crate) struct BgJobPoll {
    pub running: bool,
    pub exit_code: i32,
    pub stdout: String,
    pub stderr: String,
}

#[derive(Clone)]
pub(crate) enum GuestControlExecutor {
    Live(LiveGuestControlExecutor),
    Mock(MockGuestControlExecutor),
}

impl GuestControlExecutor {
    pub async fn ping(&self, roots: &StorageRoots) -> bool {
        match self {
            Self::Live(inner) => inner.ping(roots).await,
            Self::Mock(_) => true,
        }
    }

    pub async fn exec_console(
        &self,
        roots: &StorageRoots,
        command: &str,
    ) -> Result<GuestExecOutput, String> {
        self.exec_console_with_timeout(roots, command, Duration::from_secs(10))
            .await
    }

    pub async fn exec_console_with_timeout(
        &self,
        roots: &StorageRoots,
        command: &str,
        timeout: Duration,
    ) -> Result<GuestExecOutput, String> {
        match self {
            Self::Live(inner) => inner.exec_console_with_timeout(roots, command, timeout).await,
            Self::Mock(inner) => inner.exec_console(roots, command).await,
        }
    }

    pub async fn start_bg(
        &self,
        roots: &StorageRoots,
        command: &str,
    ) -> Result<BgJobHandle, String> {
        match self {
            Self::Live(inner) => inner.start_bg(roots, command).await,
            Self::Mock(inner) => inner.start_bg(roots, command).await,
        }
    }

    pub async fn poll_bg(
        &self,
        roots: &StorageRoots,
        job: &BgJobHandle,
    ) -> Result<BgJobPoll, String> {
        match self {
            Self::Live(inner) => inner.poll_bg(roots, job).await,
            Self::Mock(inner) => inner.poll_bg(roots, job).await,
        }
    }

    pub async fn kill_bg(&self, roots: &StorageRoots, job: &BgJobHandle) -> Result<(), String> {
        match self {
            Self::Live(inner) => inner.kill_bg(roots, job).await,
            Self::Mock(inner) => inner.kill_bg(roots, job).await,
        }
    }

    pub async fn kill_process(&self, roots: &StorageRoots, pid: u32) -> Result<(), String> {
        match self {
            Self::Live(inner) => inner.kill_process(roots, pid).await,
            Self::Mock(inner) => inner.kill_process(roots, pid).await,
        }
    }

    pub async fn run_agent_update(
        &self,
        roots: &StorageRoots,
        candidate: &AgentUpdateCandidate,
        expected_mcp_servers: &[String],
    ) -> Result<(UpdateScriptOutcome, PostUpdateCheckInput), String> {
        match self {
            Self::Live(inner) => {
                inner
                    .run_agent_update(roots, candidate, expected_mcp_servers)
                    .await
            }
            Self::Mock(inner) => {
                inner
                    .run_agent_update(roots, candidate, expected_mcp_servers)
                    .await
            }
        }
    }
}

#[derive(Clone)]
pub(crate) struct LiveGuestControlExecutor {
    maint_lock: Arc<Mutex<()>>,
}

impl LiveGuestControlExecutor {
    pub(crate) fn new() -> Self {
        Self {
            maint_lock: Arc::new(Mutex::new(())),
        }
    }

    async fn send_control_json(
        &self,
        roots: &StorageRoots,
        payload: &serde_json::Value,
    ) -> Result<serde_json::Value, String> {
        self.send_control_json_with_timeout(roots, payload, Duration::from_secs(20))
            .await
    }

    #[cfg(unix)]
    fn drain_stale_stream_bytes(stream: &tokio::net::UnixStream) {
        let mut drain_buf = [0u8; 4096];
        loop {
            match stream.try_read(&mut drain_buf) {
                Ok(0) => break,
                Ok(_) => continue,
                Err(ref e) if e.kind() == std::io::ErrorKind::WouldBlock => break,
                Err(_) => break,
            }
        }
    }

    #[cfg(not(unix))]
    fn drain_stale_tcp_bytes(stream: &tokio::net::TcpStream) {
        let mut drain_buf = [0u8; 4096];
        loop {
            match stream.try_read(&mut drain_buf) {
                Ok(0) => break,
                Ok(_) => continue,
                Err(ref e) if e.kind() == std::io::ErrorKind::WouldBlock => break,
                Err(_) => break,
            }
        }
    }

    #[cfg(not(unix))]
    async fn connect_windows_maint_tcp(
        roots: &StorageRoots,
        connect_timeout: Duration,
    ) -> Result<tokio::net::TcpStream, String> {
        let port_path = roots.vm_dir().join("maint.port");
        let raw_port = tokio::fs::read_to_string(&port_path)
            .await
            .map_err(|_| "Guest console channel not connected".to_string())?;
        let port = raw_port
            .trim()
            .parse::<u16>()
            .map_err(|_| "Guest console channel port invalid".to_string())?;
        tokio::time::timeout(
            connect_timeout,
            tokio::net::TcpStream::connect(("127.0.0.1", port)),
        )
        .await
        .map_err(|_| "Guest console channel timed out".to_string())?
        .map_err(|_| "Guest console channel not connected".to_string())
    }

    #[cfg(not(unix))]
    async fn read_windows_maint_token(roots: &StorageRoots) -> Result<String, String> {
        let token_path = roots.vm_dir().join("maint.token");
        let raw_token = tokio::fs::read_to_string(&token_path)
            .await
            .map_err(|_| "Guest console auth token missing".to_string())?;
        let auth_token = raw_token.trim().to_ascii_lowercase();
        if auth_token.len() != 64 || !auth_token.bytes().all(|b| b.is_ascii_hexdigit()) {
            return Err("Guest console auth token invalid".to_string());
        }
        Ok(auth_token)
    }

    async fn send_control_json_with_timeout(
        &self,
        roots: &StorageRoots,
        payload: &serde_json::Value,
        reply_timeout: Duration,
    ) -> Result<serde_json::Value, String> {
        let _maint_guard = self.maint_lock.lock().await;
        let req_id = uuid::Uuid::new_v4().simple().to_string();
        let mut tagged_payload = payload.clone();
        if let Some(obj) = tagged_payload.as_object_mut() {
            obj.insert("req_id".to_string(), serde_json::Value::String(req_id.clone()));
        }
        #[cfg(unix)]
        {
            let sock_path = roots.vm_dir().join("maint.sock");
            if !tokio::fs::try_exists(&sock_path).await.unwrap_or(false) {
                return Err("Guest console channel not connected".into());
            }
            let stream = tokio::time::timeout(
                Duration::from_secs(3),
                tokio::net::UnixStream::connect(&sock_path),
            )
            .await
            .map_err(|_| "Guest console channel timed out".to_string())?
            .map_err(|_| "Guest console channel not connected".to_string())?;

            Self::drain_stale_stream_bytes(&stream);
            let (reader, mut writer) = stream.into_split();
            let mut line_bytes =
                serde_json::to_vec(&tagged_payload).map_err(|e| format!("JSON encode error: {e}"))?;
            line_bytes.push(b'\n');
            writer
                .write_all(&line_bytes)
                .await
                .map_err(|e| format!("Guest console write failed: {e}"))?;
            writer
                .flush()
                .await
                .map_err(|e| format!("Guest console flush failed: {e}"))?;

            let is_ping_request = payload.get("op").and_then(|v| v.as_str()) == Some("ping");
            let mut lines = BufReader::new(reader).lines();
            let deadline = tokio::time::Instant::now() + reply_timeout;
            for _ in 0..16 {
                let now = tokio::time::Instant::now();
                if now >= deadline {
                    return Err("Guest console channel timed out waiting for reply".to_string());
                }
                let reply_line = tokio::time::timeout(deadline - now, lines.next_line())
                    .await
                    .map_err(|_| "Guest console channel timed out waiting for reply".to_string())?
                    .map_err(|e| format!("Guest console read failed: {e}"))?
                    .ok_or_else(|| "Guest console channel not connected".to_string())?;

                let resp = serde_json::from_str::<serde_json::Value>(&reply_line)
                    .map_err(|_| "Guest console channel returned non-JSON response".to_string())?;

                if let Some(resp_req_id) = resp.get("req_id").and_then(|v| v.as_str()) {
                    if resp_req_id != req_id {
                        continue;
                    }
                }

                if !is_ping_request
                    && resp.get("pong").and_then(|v| v.as_bool()) == Some(true)
                    && resp.get("job_id").is_none()
                    && resp.get("running").is_none()
                    && resp.get("exit_code").is_none()
                {
                    continue;
                }

                return Ok(resp);
            }
            Err("Guest console channel timed out waiting for reply".to_string())
        }
        #[cfg(not(unix))]
        {
            let auth_token = Self::read_windows_maint_token(roots).await?;
            if let Some(obj) = tagged_payload.as_object_mut() {
                obj.insert(
                    "auth_token".to_string(),
                    serde_json::Value::String(auth_token),
                );
            }
            let stream = Self::connect_windows_maint_tcp(roots, Duration::from_secs(3)).await?;
            Self::drain_stale_tcp_bytes(&stream);
            let (reader, mut writer) = stream.into_split();
            let mut line_bytes =
                serde_json::to_vec(&tagged_payload).map_err(|e| format!("JSON encode error: {e}"))?;
            line_bytes.push(b'\n');
            writer
                .write_all(&line_bytes)
                .await
                .map_err(|e| format!("Guest console write failed: {e}"))?;
            writer
                .flush()
                .await
                .map_err(|e| format!("Guest console flush failed: {e}"))?;

            let is_ping_request = payload.get("op").and_then(|v| v.as_str()) == Some("ping");
            let mut lines = BufReader::new(reader).lines();
            let deadline = tokio::time::Instant::now() + reply_timeout;
            for _ in 0..16 {
                let now = tokio::time::Instant::now();
                if now >= deadline {
                    return Err("Guest console channel timed out waiting for reply".to_string());
                }
                let reply_line = tokio::time::timeout(deadline - now, lines.next_line())
                    .await
                    .map_err(|_| "Guest console channel timed out waiting for reply".to_string())?
                    .map_err(|e| format!("Guest console read failed: {e}"))?
                    .ok_or_else(|| "Guest console channel not connected".to_string())?;

                let resp = serde_json::from_str::<serde_json::Value>(&reply_line)
                    .map_err(|_| "Guest console channel returned non-JSON response".to_string())?;

                if let Some(resp_req_id) = resp.get("req_id").and_then(|v| v.as_str()) {
                    if resp_req_id != req_id {
                        continue;
                    }
                }

                if !is_ping_request
                    && resp.get("pong").and_then(|v| v.as_bool()) == Some(true)
                    && resp.get("job_id").is_none()
                    && resp.get("running").is_none()
                    && resp.get("exit_code").is_none()
                {
                    continue;
                }

                return Ok(resp);
            }
            Err("Guest console channel timed out waiting for reply".to_string())
        }
    }
}

impl LiveGuestControlExecutor {
    async fn ping(&self, roots: &StorageRoots) -> bool {
        let _maint_guard = self.maint_lock.lock().await;
        #[cfg(unix)]
        {
            let sock_path = roots.vm_dir().join("maint.sock");
            if !tokio::fs::try_exists(&sock_path).await.unwrap_or(false) {
                return false;
            }
            let Ok(Ok(stream)) = tokio::time::timeout(
                Duration::from_secs(2),
                tokio::net::UnixStream::connect(&sock_path),
            )
            .await
            else {
                return false;
            };

            Self::drain_stale_stream_bytes(&stream);
            let (reader, mut writer) = stream.into_split();
            if writer.write_all(b"{\"op\":\"ping\"}\n").await.is_err()
                || writer.flush().await.is_err()
            {
                return false;
            }

            let mut lines = BufReader::new(reader).lines();
            let deadline = tokio::time::Instant::now() + Duration::from_secs(2);
            for _ in 0..16 {
                let now = tokio::time::Instant::now();
                if now >= deadline {
                    return false;
                }
                let Ok(Ok(Some(line))) =
                    tokio::time::timeout(deadline - now, lines.next_line()).await
                else {
                    return false;
                };
                if let Ok(resp) = serde_json::from_str::<serde_json::Value>(&line) {
                    if resp.get("ok").and_then(|v| v.as_bool()) == Some(true)
                        && resp.get("pong").and_then(|v| v.as_bool()) == Some(true)
                    {
                        return true;
                    }
                }
            }
            false
        }
        #[cfg(not(unix))]
        {
            let Ok(auth_token) = Self::read_windows_maint_token(roots).await else {
                return false;
            };
            let Ok(stream) = Self::connect_windows_maint_tcp(roots, Duration::from_secs(2)).await
            else {
                return false;
            };
            Self::drain_stale_tcp_bytes(&stream);
            let (reader, mut writer) = stream.into_split();
            let ping_payload = serde_json::json!({ "op": "ping", "auth_token": auth_token });
            let Ok(mut ping_bytes) = serde_json::to_vec(&ping_payload) else {
                return false;
            };
            ping_bytes.push(b'\n');
            if writer.write_all(&ping_bytes).await.is_err()
                || writer.flush().await.is_err()
            {
                return false;
            }
            let mut lines = BufReader::new(reader).lines();
            let deadline = tokio::time::Instant::now() + Duration::from_secs(2);
            for _ in 0..16 {
                let now = tokio::time::Instant::now();
                if now >= deadline {
                    return false;
                }
                let Ok(Ok(Some(line))) =
                    tokio::time::timeout(deadline - now, lines.next_line()).await
                else {
                    return false;
                };
                if let Ok(resp) = serde_json::from_str::<serde_json::Value>(&line) {
                    if resp.get("ok").and_then(|v| v.as_bool()) == Some(true)
                        && resp.get("pong").and_then(|v| v.as_bool()) == Some(true)
                    {
                        return true;
                    }
                }
            }
            false
        }
    }

    async fn exec_console_with_timeout(
        &self,
        roots: &StorageRoots,
        command: &str,
        reply_timeout: Duration,
    ) -> Result<GuestExecOutput, String> {
        let _maint_guard = self.maint_lock.lock().await;
        #[cfg(unix)]
        {
            let sock_path = roots.vm_dir().join("maint.sock");
            if !tokio::fs::try_exists(&sock_path).await.unwrap_or(false) {
                return Err("Guest console channel not connected".into());
            }
            let stream = tokio::time::timeout(
                Duration::from_secs(3),
                tokio::net::UnixStream::connect(&sock_path),
            )
            .await
            .map_err(|_| "Guest console channel timed out".to_string())?
            .map_err(|_| "Guest console channel not connected".to_string())?;

            Self::drain_stale_stream_bytes(&stream);
            let (reader, mut writer) = stream.into_split();
            let payload = serde_json::json!({ "op": "exec", "command": command });
            let mut line_bytes =
                serde_json::to_vec(&payload).map_err(|e| format!("JSON encode error: {e}"))?;
            line_bytes.push(b'\n');
            writer
                .write_all(&line_bytes)
                .await
                .map_err(|e| format!("Guest console write failed: {e}"))?;
            writer
                .flush()
                .await
                .map_err(|e| format!("Guest console flush failed: {e}"))?;

            let mut lines = BufReader::new(reader).lines();
            let deadline = tokio::time::Instant::now() + reply_timeout;
            for _ in 0..32 {
                let now = tokio::time::Instant::now();
                if now >= deadline {
                    return Err("Guest console channel timed out waiting for reply".to_string());
                }
                let reply_line = tokio::time::timeout(deadline - now, lines.next_line())
                    .await
                    .map_err(|_| "Guest console channel timed out waiting for reply".to_string())?
                    .map_err(|e| format!("Guest console read failed: {e}"))?
                    .ok_or_else(|| "Guest console channel not connected".to_string())?;

                let resp = serde_json::from_str::<serde_json::Value>(&reply_line)
                    .map_err(|_| "Guest console channel returned non-JSON response".to_string())?;

                if resp.get("exit_code").is_none()
                    && resp.get("pong").and_then(|v| v.as_bool()) == Some(true)
                {
                    continue;
                }

                if let Some(code) = resp.get("exit_code").and_then(|v| v.as_i64()) {
                    let stdout = resp
                        .get("stdout")
                        .and_then(|v| v.as_str())
                        .unwrap_or("")
                        .to_string();
                    let stderr = resp
                        .get("stderr")
                        .and_then(|v| v.as_str())
                        .unwrap_or("")
                        .to_string();
                    return Ok(GuestExecOutput {
                        stdout,
                        stderr,
                        exit_code: code as i32,
                    });
                }

                if let Some(err) = resp.get("error").and_then(|v| v.as_str()) {
                    return Err(format!("Guest console protocol error: {err}"));
                }
                return Err(
                    "Guest console returned malformed exec response (missing exit_code)".into(),
                );
            }
            Err("Guest console channel exceeded skipped response limit".into())
        }
        #[cfg(not(unix))]
        {
            let auth_token = Self::read_windows_maint_token(roots).await?;
            let stream = Self::connect_windows_maint_tcp(roots, Duration::from_secs(3)).await?;
            Self::drain_stale_tcp_bytes(&stream);
            let (reader, mut writer) = stream.into_split();
            let payload = serde_json::json!({
                "op": "exec",
                "command": command,
                "auth_token": auth_token,
            });
            let mut line_bytes =
                serde_json::to_vec(&payload).map_err(|e| format!("JSON encode error: {e}"))?;
            line_bytes.push(b'\n');
            writer
                .write_all(&line_bytes)
                .await
                .map_err(|e| format!("Guest console write failed: {e}"))?;
            writer
                .flush()
                .await
                .map_err(|e| format!("Guest console flush failed: {e}"))?;

            let mut lines = BufReader::new(reader).lines();
            let deadline = tokio::time::Instant::now() + reply_timeout;
            for _ in 0..32 {
                let now = tokio::time::Instant::now();
                if now >= deadline {
                    return Err("Guest console channel timed out waiting for reply".to_string());
                }
                let reply_line = tokio::time::timeout(deadline - now, lines.next_line())
                    .await
                    .map_err(|_| "Guest console channel timed out waiting for reply".to_string())?
                    .map_err(|e| format!("Guest console read failed: {e}"))?
                    .ok_or_else(|| "Guest console channel not connected".to_string())?;

                let resp = serde_json::from_str::<serde_json::Value>(&reply_line)
                    .map_err(|_| "Guest console channel returned non-JSON response".to_string())?;

                if resp.get("exit_code").is_none()
                    && resp.get("pong").and_then(|v| v.as_bool()) == Some(true)
                {
                    continue;
                }

                if let Some(code) = resp.get("exit_code").and_then(|v| v.as_i64()) {
                    let stdout = resp
                        .get("stdout")
                        .and_then(|v| v.as_str())
                        .unwrap_or("")
                        .to_string();
                    let stderr = resp
                        .get("stderr")
                        .and_then(|v| v.as_str())
                        .unwrap_or("")
                        .to_string();
                    return Ok(GuestExecOutput {
                        stdout,
                        stderr,
                        exit_code: code as i32,
                    });
                }

                if let Some(err) = resp.get("error").and_then(|v| v.as_str()) {
                    return Err(format!("Guest console protocol error: {err}"));
                }
                return Err(
                    "Guest console returned malformed exec response (missing exit_code)".into(),
                );
            }
            Err("Guest console channel exceeded skipped response limit".into())
        }
    }

    fn build_shell_bg_launch_cmd(command: &str, rc_path: &str, log_path: &str) -> String {
        let inner_cmd = format!(
            "{command}; printf '%s\\n' $? > {}",
            AppBackendState::sh_single_quote(rc_path)
        );
        format!(
            "rm -f {rc} {log}; nohup /bin/bash -lc {inner} > {log} 2>&1 </dev/null & echo $!",
            rc = AppBackendState::sh_single_quote(rc_path),
            log = AppBackendState::sh_single_quote(log_path),
            inner = AppBackendState::sh_single_quote(&inner_cmd),
        )
    }

    async fn start_bg(&self, roots: &StorageRoots, command: &str) -> Result<BgJobHandle, String> {
        let job_id = format!("bg-{}", &Uuid::new_v4().simple().to_string()[..12]);
        let resp = self
            .send_control_json(
                roots,
                &serde_json::json!({
                    "op": "start_bg",
                    "job_id": job_id,
                    "command": command,
                }),
            )
            .await?;
        if resp.get("ok").and_then(|v| v.as_bool()) == Some(true) {
            let resolved_id = resp
                .get("job_id")
                .and_then(|v| v.as_str())
                .unwrap_or(&job_id)
                .to_string();
            let pid = resp.get("pid").and_then(|v| v.as_u64()).unwrap_or(0) as u32;
            return Ok(BgJobHandle::Daemon {
                job_id: resolved_id,
                pid,
            });
        }
        let err = resp
            .get("error")
            .and_then(|v| v.as_str())
            .unwrap_or("failed to start background guest command");
        if err.to_ascii_lowercase().contains("unsupported op") {
            let log_path = format!("/tmp/dictator_liberated_plugin_{job_id}.log");
            let rc_path = format!("/tmp/dictator_liberated_plugin_{job_id}.rc");
            let launch_cmd = Self::build_shell_bg_launch_cmd(command, &rc_path, &log_path);
            let out = self.exec_console_with_timeout(roots, &launch_cmd, Duration::from_secs(10)).await?;
            let pid = out
                .stdout
                .lines()
                .rev()
                .find_map(|l| l.trim().parse::<u32>().ok())
                .ok_or_else(|| "failed to capture guest background installer PID".to_string())?;
            return Ok(BgJobHandle::Shell { id: job_id, pid });
        }
        Err(err.to_string())
    }

    async fn poll_bg(&self, roots: &StorageRoots, job: &BgJobHandle) -> Result<BgJobPoll, String> {
        match job {
            BgJobHandle::Daemon { job_id, .. } => {
                let resp = self
                    .send_control_json(
                        roots,
                        &serde_json::json!({ "op": "poll_bg", "job_id": job_id }),
                    )
                    .await?;
                if resp.get("ok").and_then(|v| v.as_bool()) == Some(false) {
                    let err = resp
                        .get("error")
                        .and_then(|v| v.as_str())
                        .unwrap_or("background job poll failed");
                    return Err(err.to_string());
                }
                let running = resp
                    .get("running")
                    .and_then(|v| v.as_bool())
                    .unwrap_or(false);
                let exit_code = resp.get("exit_code").and_then(|v| v.as_i64()).unwrap_or(0) as i32;
                let stdout = resp
                    .get("stdout")
                    .and_then(|v| v.as_str())
                    .unwrap_or("")
                    .to_string();
                let stderr = resp
                    .get("stderr")
                    .and_then(|v| v.as_str())
                    .unwrap_or("")
                    .to_string();
                Ok(BgJobPoll {
                    running,
                    exit_code,
                    stdout,
                    stderr,
                })
            }
            BgJobHandle::Shell { id, pid } => {
                let log_path = format!("/tmp/dictator_liberated_plugin_{id}.log");
                let rc_path = format!("/tmp/dictator_liberated_plugin_{id}.rc");
                let poll_cmd = format!(
                    "if [ -f {rc} ]; then \
                       rc=$(cat {rc} 2>/dev/null || echo 1); \
                       printf '__SEN_BG_DONE__:%s\\n' \"$rc\"; \
                       tail -c 262144 {log} 2>/dev/null || true; \
                       rm -f {rc} {log}; \
                     elif kill -0 {pid} 2>/dev/null; then \
                       printf '__SEN_BG_RUNNING__\\n'; \
                       tail -c 32768 {log} 2>/dev/null || true; \
                     else \
                       printf '__SEN_BG_DONE__:1\\n'; \
                       tail -c 262144 {log} 2>/dev/null || true; \
                       rm -f {rc} {log}; \
                     fi",
                    rc = AppBackendState::sh_single_quote(&rc_path),
                    log = AppBackendState::sh_single_quote(&log_path),
                );
                let out = self
                    .exec_console_with_timeout(roots, &poll_cmd, Duration::from_secs(20))
                    .await?;
                let trimmed = out.stdout.trim_start();
                if let Some(rest) = trimmed.strip_prefix("__SEN_BG_RUNNING__") {
                    let body = rest.strip_prefix('\n').unwrap_or(rest).to_string();
                    return Ok(BgJobPoll {
                        running: true,
                        exit_code: 0,
                        stdout: body,
                        stderr: String::new(),
                    });
                }
                let mut exit_code = 1;
                let mut body = out.stdout.clone();
                if let Some(rest) = trimmed.strip_prefix("__SEN_BG_DONE__:") {
                    let mut lines = rest.splitn(2, '\n');
                    if let Some(rc_str) = lines.next() {
                        exit_code = rc_str.trim().parse::<i32>().unwrap_or(1);
                    }
                    body = lines.next().unwrap_or("").to_string();
                }
                Ok(BgJobPoll {
                    running: false,
                    exit_code,
                    stdout: body,
                    stderr: out.stderr,
                })
            }
            BgJobHandle::Mock => Ok(BgJobPoll {
                running: false,
                exit_code: 0,
                stdout: String::new(),
                stderr: String::new(),
            }),
        }
    }

    async fn kill_bg(&self, roots: &StorageRoots, job: &BgJobHandle) -> Result<(), String> {
        match job {
            BgJobHandle::Daemon { job_id, pid } => {
                let _ = self
                    .send_control_json(
                        roots,
                        &serde_json::json!({ "op": "kill_bg", "job_id": job_id }),
                    )
                    .await;
                if *pid > 1 {
                    let _ = self.kill_process(roots, *pid).await;
                }
                Ok(())
            }
            BgJobHandle::Shell { id, pid } => {
                let log_path = format!("/tmp/dictator_liberated_plugin_{id}.log");
                let rc_path = format!("/tmp/dictator_liberated_plugin_{id}.rc");
                let cmd = format!(
                    "kill -TERM {pid} 2>/dev/null || true; rm -f {} {}",
                    AppBackendState::sh_single_quote(&rc_path),
                    AppBackendState::sh_single_quote(&log_path)
                );
                let _ = self
                    .exec_console_with_timeout(roots, &cmd, Duration::from_secs(10))
                    .await;
                Ok(())
            }
            BgJobHandle::Mock => Ok(()),
        }
    }

    async fn kill_process(&self, roots: &StorageRoots, pid: u32) -> Result<(), String> {
        let resp = self
            .send_control_json(roots, &serde_json::json!({ "op": "kill", "pid": pid }))
            .await?;
        if resp.get("ok").and_then(|v| v.as_bool()) == Some(false) {
            let err = resp
                .get("error")
                .and_then(|v| v.as_str())
                .unwrap_or("failed to terminate guest process");
            return Err(err.to_string());
        }
        Ok(())
    }

    async fn run_agent_update(
        &self,
        roots: &StorageRoots,
        candidate: &AgentUpdateCandidate,
        expected_mcp_servers: &[String],
    ) -> Result<(UpdateScriptOutcome, PostUpdateCheckInput), String> {
        let resp = self
            .send_control_json(
                roots,
                &serde_json::json!({
                    "op": "agent_update",
                    "tag": candidate.tag,
                    "commit_sha": candidate.commit_sha,
                    "expected_mcp_servers": expected_mcp_servers,
                }),
            )
            .await?;
        let exit_code = resp
            .get("exit_code")
            .and_then(|v| v.as_i64())
            .ok_or_else(|| "guest agent update missing exit_code".to_string())?
            as i32;
        let stderr = resp
            .get("stderr")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_string();
        let probed_versions: Vec<String> = resp
            .get("probed_versions")
            .and_then(|v| serde_json::from_value(v.clone()).ok())
            .unwrap_or_default();
        let actual_mcp_servers: Vec<String> = resp
            .get("actual_mcp_servers")
            .and_then(|v| serde_json::from_value(v.clone()).ok())
            .unwrap_or_default();
        let new_hermes_log_lines: Vec<String> = resp
            .get("new_hermes_log_lines")
            .and_then(|v| serde_json::from_value(v.clone()).ok())
            .unwrap_or_default();
        let smoke_session_id = resp
            .get("smoke_session_id")
            .and_then(|v| v.as_str())
            .map(ToString::to_string);
        let smoke_reply_text = resp
            .get("smoke_reply_text")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_string();
        let expected_confirmation_word = resp
            .get("expected_confirmation_word")
            .and_then(|v| v.as_str())
            .unwrap_or("DICTATOR_LIBERATED_SMOKE_OK")
            .to_string();
        Ok((
            UpdateScriptOutcome { exit_code, stderr },
            PostUpdateCheckInput {
                probed_versions,
                expected_mcp_servers: expected_mcp_servers.to_vec(),
                actual_mcp_servers,
                new_hermes_log_lines,
                smoke_session_id,
                smoke_reply_text,
                expected_confirmation_word,
            },
        ))
    }
}

#[derive(Clone)]
pub(crate) struct MockGuestControlExecutor {
    pub connected: Arc<AtomicBool>,
    pub recorded_commands: Arc<std::sync::Mutex<Vec<String>>>,
    pub next_exec_override: Arc<std::sync::Mutex<Option<GuestExecOutput>>>,
    pub exec_handler: Arc<std::sync::Mutex<Option<Arc<dyn Fn(&str) -> GuestExecOutput + Send + Sync>>>>,
}

impl Default for MockGuestControlExecutor {
    fn default() -> Self {
        Self {
            connected: Arc::new(AtomicBool::new(true)),
            recorded_commands: Arc::new(std::sync::Mutex::new(Vec::new())),
            next_exec_override: Arc::new(std::sync::Mutex::new(None)),
            exec_handler: Arc::new(std::sync::Mutex::new(None)),
        }
    }
}

impl MockGuestControlExecutor {
    async fn exec_console(
        &self,
        _roots: &StorageRoots,
        command: &str,
    ) -> Result<GuestExecOutput, String> {
        if !self.connected.load(Ordering::SeqCst) {
            return Err("Guest console channel not connected".into());
        }
        if let Ok(mut recorded) = self.recorded_commands.lock() {
            recorded.push(command.to_string());
        }
        if let Some(overridden) = self
            .next_exec_override
            .lock()
            .ok()
            .and_then(|mut guard| guard.take())
        {
            return Ok(overridden);
        }
        if let Some(handler) = self.exec_handler.lock().ok().and_then(|g| g.clone()) {
            return Ok(handler(command));
        }
        Ok(GuestExecOutput {
            stdout: format!("$ {command}\nok"),
            stderr: String::new(),
            exit_code: 0,
        })
    }

    async fn start_bg(&self, _roots: &StorageRoots, command: &str) -> Result<BgJobHandle, String> {
        if !self.connected.load(Ordering::SeqCst) {
            return Err("Guest console channel not connected".into());
        }
        if let Ok(mut recorded) = self.recorded_commands.lock() {
            recorded.push(command.to_string());
        }
        Ok(BgJobHandle::Mock)
    }

    async fn poll_bg(&self, _roots: &StorageRoots, _job: &BgJobHandle) -> Result<BgJobPoll, String> {
        if !self.connected.load(Ordering::SeqCst) {
            return Err("Guest console channel not connected".into());
        }
        if let Some(overridden) = self
            .next_exec_override
            .lock()
            .ok()
            .and_then(|mut guard| guard.take())
        {
            return Ok(BgJobPoll {
                running: false,
                exit_code: overridden.exit_code,
                stdout: overridden.stdout,
                stderr: overridden.stderr,
            });
        }
        Ok(BgJobPoll {
            running: false,
            exit_code: 0,
            stdout: "ok".into(),
            stderr: String::new(),
        })
    }

    async fn kill_bg(&self, _roots: &StorageRoots, _job: &BgJobHandle) -> Result<(), String> {
        if !self.connected.load(Ordering::SeqCst) {
            return Err("Guest console channel not connected".into());
        }
        Ok(())
    }

    async fn kill_process(&self, _roots: &StorageRoots, _pid: u32) -> Result<(), String> {
        if !self.connected.load(Ordering::SeqCst) {
            return Err("Guest console channel not connected".into());
        }
        Ok(())
    }

    async fn run_agent_update(
        &self,
        _roots: &StorageRoots,
        candidate: &AgentUpdateCandidate,
        expected_mcp_servers: &[String],
    ) -> Result<(UpdateScriptOutcome, PostUpdateCheckInput), String> {
        if !self.connected.load(Ordering::SeqCst) {
            return Err("Guest console channel not connected".into());
        }
        Ok((
            UpdateScriptOutcome {
                exit_code: 0,
                stderr: String::new(),
            },
            PostUpdateCheckInput {
                probed_versions: vec![candidate.tag.clone()],
                expected_mcp_servers: expected_mcp_servers.to_vec(),
                actual_mcp_servers: expected_mcp_servers.to_vec(),
                new_hermes_log_lines: Vec::new(),
                smoke_session_id: Some(format!("smoke-{}", Uuid::new_v4().simple())),
                smoke_reply_text: "DICTATOR_LIBERATED_SMOKE_OK".into(),
                expected_confirmation_word: "DICTATOR_LIBERATED_SMOKE_OK".into(),
            },
        ))
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
struct PersistedUiPrefs {
    pub theme: Option<String>,
    pub locale: Option<String>,
    pub reduce_motion: Option<bool>,
}

fn ui_prefs_path(roots: &StorageRoots) -> PathBuf {
    roots.config_control_root.join("presence_prefs.json")
}

fn desktop_settings_path(roots: &StorageRoots) -> PathBuf {
    roots.config_control_root.join("desktop_settings.json")
}

pub fn read_graphics_acceleration_mode(roots: &StorageRoots) -> GraphicsAccelerationMode {
    let path = desktop_settings_path(roots);
    let Ok(bytes) = std::fs::read(&path) else {
        return GraphicsAccelerationMode::Auto;
    };
    serde_json::from_slice::<DesktopSettingsSnapshot>(&bytes)
        .map(|s| s.graphics_acceleration)
        .unwrap_or(GraphicsAccelerationMode::Auto)
}

fn secrets_meta_path(roots: &StorageRoots) -> PathBuf {
    roots.config_control_root.join("secrets_meta.json")
}

async fn build_secret_scrubber_from_parts(
    platform: &Arc<dyn PlatformServices>,
    roots: &StorageRoots,
    botfather: &Arc<BotFatherTransport>,
    grammers: &Arc<GrammersTransport>,
    provider_ids: &[String],
    user_secret_names: &[String],
) -> Arc<SecretScrubber> {
    build_secret_scrubber_from_parts_with_preloaded(
        platform,
        roots,
        botfather,
        grammers,
        provider_ids,
        user_secret_names,
        None,
    )
    .await
}

async fn build_secret_scrubber_from_parts_with_preloaded(
    platform: &Arc<dyn PlatformServices>,
    roots: &StorageRoots,
    botfather: &Arc<BotFatherTransport>,
    grammers: &Arc<GrammersTransport>,
    provider_ids: &[String],
    user_secret_names: &[String],
    preloaded_provider_keys: Option<&HashMap<String, Zeroizing<String>>>,
) -> Arc<SecretScrubber> {
    let mut entries: Vec<(String, Zeroizing<String>)> = Vec::new();
    let vault = platform.secret_vault();

    // 1. BotFather token (full token + secret half after ':')
    if let Ok(tok) = botfather.load_validated_token().await {
        if let Some((_, secret_half)) = tok.split_once(':') {
            if !secret_half.is_empty() {
                entries.push((
                    "botfather_secret".into(),
                    Zeroizing::new(secret_half.to_string()),
                ));
            }
        }
        entries.push(("botfather_token".into(), tok));
    } else if let Ok(Some(tok)) = vault
        .get(
            dictator_liberated_telegram::botfather::DEFAULT_VAULT_SERVICE,
            dictator_liberated_telegram::botfather::DEFAULT_VAULT_ACCOUNT,
        )
        .await
    {
        if let Some((_, secret_half)) = tok.split_once(':') {
            if !secret_half.is_empty() {
                entries.push((
                    "botfather_secret".into(),
                    Zeroizing::new(secret_half.to_string()),
                ));
            }
        }
        entries.push(("botfather_token".into(), tok));
    }

    // 2. Provider API keys (reuse preloaded startup keys to avoid duplicate D-Bus Secret Service scans)
    if let Some(preloaded) = preloaded_provider_keys {
        for (pid, key) in preloaded {
            entries.push((format!("provider_{pid}"), key.clone()));
        }
    } else {
        let mut all_providers: Vec<String> = provider_ids.to_vec();
        for known in [
            "normahub",
            "openrouter",
            "openai",
            "anthropic",
            "xai",
            "ollama-cloud",
        ] {
            if !all_providers.iter().any(|p| p == known) {
                all_providers.push(known.to_string());
            }
        }
        for pid in all_providers {
            if let Ok(Some(key)) = vault
                .get(PROVIDER_SECRET_SERVICE, &format!("{pid}.api_key"))
                .await
            {
                entries.push((format!("provider_{pid}"), key));
            }
        }
    }

    // 3. MTProto api_hash (build-env & vaulted override) + vaulted session auth_key_hex
    if let Ok(creds) = MtprotoApiCredentials::resolve(None, None) {
        if !creds.api_hash.is_empty() {
            entries.push(("mtproto_api_hash".into(), creds.api_hash));
        }
    }
    if let Ok(Some((_id, hash))) = grammers.session_store().load_api_creds_override().await {
        entries.push(("mtproto_override_api_hash".into(), hash));
    }
    if let Ok(Some(sess)) = grammers.session_store().load_session().await {
        if !sess.auth_key_hex.is_empty() {
            entries.push((
                "mtproto_auth_key".into(),
                Zeroizing::new(sess.auth_key_hex.clone()),
            ));
        }
    }

    // 4. User vault secrets
    for name in user_secret_names {
        if let Ok(Some(val)) = vault.get(USER_SECRET_SERVICE, name).await {
            entries.push((format!("user_secret_{name}"), val));
        }
    }

    // 5. Pairing secret in OS vault
    if let Ok(slot) = vault
        .read_owned_slot(&roots.vault_service, "pairing.secret", 8)
        .await
    {
        if let Some(val) = slot.value {
            entries.push(("pairing_secret".into(), val));
        }
    }

    Arc::new(SecretScrubber::compile(
        entries.iter().map(|(k, v)| (k.as_str(), v.as_str())),
    ))
}

fn default_true_bool() -> bool {
    true
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum OverlayTransparencyMode {
    Auto,
    Transparent,
    Solid,
}

impl Default for OverlayTransparencyMode {
    fn default() -> Self {
        Self::Auto
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum GraphicsAccelerationMode {
    Auto,
    Hardware,
    Compatibility,
}

impl Default for GraphicsAccelerationMode {
    fn default() -> Self {
        Self::Auto
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct DesktopSettingsSnapshot {
    pub hud_overlay_enabled: bool,
    pub confirm_overlay_enabled: bool,
    pub reply_toast_enabled: bool,
    pub tray_popover_enabled: bool,
    pub overlay_transparency: OverlayTransparencyMode,
    pub overlays_always_on_top: bool,
    pub graphics_acceleration: GraphicsAccelerationMode,
    pub minimize_to_tray: bool,
    pub launch_at_login: bool,
}

impl Default for DesktopSettingsSnapshot {
    fn default() -> Self {
        Self {
            hud_overlay_enabled: true,
            confirm_overlay_enabled: true,
            reply_toast_enabled: true,
            tray_popover_enabled: true,
            overlay_transparency: OverlayTransparencyMode::Auto,
            overlays_always_on_top: true,
            graphics_acceleration: GraphicsAccelerationMode::Auto,
            minimize_to_tray: true,
            launch_at_login: false,
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct DesktopSettingsInput {
    #[serde(alias = "hudOverlayEnabled")]
    pub hud_overlay_enabled: Option<bool>,
    #[serde(alias = "confirmOverlayEnabled")]
    pub confirm_overlay_enabled: Option<bool>,
    #[serde(alias = "replyToastEnabled")]
    pub reply_toast_enabled: Option<bool>,
    #[serde(alias = "trayPopoverEnabled")]
    pub tray_popover_enabled: Option<bool>,
    #[serde(alias = "overlayTransparency")]
    pub overlay_transparency: Option<OverlayTransparencyMode>,
    #[serde(alias = "overlaysAlwaysOnTop")]
    pub overlays_always_on_top: Option<bool>,
    #[serde(alias = "graphicsAcceleration")]
    pub graphics_acceleration: Option<GraphicsAccelerationMode>,
    #[serde(alias = "minimizeToTray")]
    pub minimize_to_tray: Option<bool>,
    #[serde(alias = "launchAtLogin")]
    pub launch_at_login: Option<bool>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PresencePrefsSnapshot {
    pub launch_at_login: bool,
    pub keep_awake: bool,
    pub tray_only: bool,
    #[serde(default = "default_true_bool")]
    pub auto_start_vm: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct PresencePrefsInput {
    #[serde(alias = "launchAtLogin")]
    pub launch_at_login: Option<bool>,
    #[serde(alias = "keepAwake", alias = "keepRunningInTray")]
    pub keep_awake: Option<bool>,
    #[serde(alias = "trayOnly", alias = "trayModeOnly")]
    pub tray_only: Option<bool>,
    #[serde(alias = "autoStartVm")]
    pub auto_start_vm: Option<bool>,
    #[serde(alias = "themeMode")]
    pub theme: Option<String>,
    pub locale: Option<String>,
    #[serde(alias = "reduceMotion")]
    pub reduce_motion: Option<bool>,
    #[serde(alias = "motionPreference")]
    pub motion_preference: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PendingSecretRequest {
    pub id: String,
    pub name: String,
    pub reason: String,
    pub requested_at_iso: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StoredSecretMeta {
    pub name: String,
    pub export_to_vm: bool,
    pub updated_at_iso: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RememberedAnswerRecord {
    pub id: String,
    pub scope: String,
    pub decision: String,
    pub created_at_iso: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub target_label: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProviderAccountInfo {
    pub id: String,
    pub display_name: String,
    pub kind: String, // "oauth" | "api_key" | "local" | "custom"
    pub base_url: String,
    pub connected: bool,
    pub active: bool,
    pub dialect: ApiDialect,
    pub health_status: Option<String>,
    pub last_error: Option<String>,
    #[serde(default)]
    pub has_key: bool,
    #[serde(default)]
    pub model: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ModelDescriptor {
    pub id: String,
    pub provider_id: String,
    pub display_name: String,
    pub supports_reasoning: bool,
    #[serde(default)]
    pub context_window: u32,
    #[serde(default)]
    pub supported_efforts: Vec<ReasoningEffort>,
    #[serde(default)]
    pub default_effort: Option<ReasoningEffort>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct CustomEndpointInput {
    pub id: Option<String>,
    #[serde(alias = "displayName")]
    pub name: Option<String>,
    #[serde(alias = "baseUrl")]
    pub base_url: String,
    #[serde(alias = "protocol")]
    pub dialect: Option<ApiDialect>,
    #[serde(alias = "modelId")]
    pub model: Option<String>,
    #[serde(alias = "apiKey")]
    pub api_key: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct ModelConfigInput {
    #[serde(alias = "primaryModel", alias = "primaryModelId")]
    pub primary_model: Option<String>,
    #[serde(alias = "fastLaneModel", alias = "fastLaneModelId")]
    pub fast_lane_model: Option<String>,
    #[serde(alias = "designModel", alias = "designModelId")]
    pub design_model: Option<String>,
    #[serde(alias = "autoSpeedRouting", alias = "autoFastLaneRouting")]
    pub auto_speed_routing: Option<bool>,
    #[serde(alias = "reasoningEffort")]
    pub reasoning_effort: Option<ReasoningEffort>,
    #[serde(alias = "serviceTier")]
    pub service_tier: Option<ServiceTier>,
    #[serde(alias = "dailyRequestLimit", alias = "dailyQuotaLimit")]
    pub daily_request_limit: Option<u32>,
    #[serde(alias = "vmInternet", alias = "vmInternetEnabled")]
    pub vm_internet: Option<bool>,
    #[serde(alias = "vmAutoApprove", alias = "autoApproveVmCommands")]
    pub vm_auto_approve: Option<bool>,
    #[serde(alias = "backgroundReportReview")]
    pub background_report_review: Option<bool>,
    #[serde(alias = "autoCompactTokens")]
    pub auto_compact_tokens: Option<u32>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ModelDiscoveryResult {
    pub provider_id: String,
    pub endpoint_url: String,
    pub models: Vec<ModelDescriptor>,
    pub error: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ModelConfigSnapshot {
    pub primary_model: String,
    pub fast_lane_model: Option<String>,
    pub design_model: Option<String>,
    pub auto_speed_routing: bool,
    pub reasoning_effort: Option<ReasoningEffort>,
    pub verbosity: Option<Verbosity>,
    pub service_tier: Option<ServiceTier>,
    pub chatgpt_ws_enabled: bool,
    pub daily_request_limit: u32,
    pub auto_compact_tokens: u32,
    pub max_output_tokens: u32,
    pub vm_internet: bool,
    pub vm_auto_approve: bool,
    pub background_report_review: bool,
    pub available_models: Vec<ModelDescriptor>,
    pub models_fetch_error: Option<String>,
    pub oauth_pending: bool,
    pub oauth_url: Option<String>,
    pub last_probe_result: Option<ModelProbeResult>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct OobeStatusSnapshot {
    pub show_on_launch: bool,
    pub completed: bool,
    pub skipped: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ModelProbeResult {
    pub ok: bool,
    pub provider_id: String,
    pub model: String,
    pub latency_ms: u64,
    pub message: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct OAuthStartResult {
    pub provider_id: String,
    pub auth_url: String,
    pub state: String,
    pub pending: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BotStatusSnapshot {
    pub transport_kind: TelegramTransportKind,
    pub v2_ipc_supported: bool,
    pub v2_ipc_reason: String,
    pub enabled: bool,
    pub token_present: bool,
    pub masked_token: Option<String>,
    pub paired: bool,
    pub pairing_state: PairingState,
    pub paired_owner_chat_id: Option<i64>,
    pub bot_username: Option<String>,
    pub bot_avatar_data_url: Option<String>,
    #[serde(default)]
    pub can_read_all_group_messages: Option<bool>,
    pub polling_phase: PollingPhase,
    pub active_pairing_code: Option<String>,
    pub pairing_expires_in_secs: Option<u64>,
    pub pairing_seal: Option<String>,
    pub conflict_409_count_3h: u32,
    pub last_error: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AudioInputDeviceDto {
    pub uid: String,
    pub name: String,
    pub transport: String,
    pub is_default: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LiveDictationResultDto {
    pub ok: bool,
    pub transcript: Option<String>,
    pub duration_ms: u64,
    pub peak_dbfs: Option<f32>,
    pub source: String,
    pub status_message: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DictationShortcutStatusDto {
    pub backend: String,
    pub active: bool,
    pub hyprland_snippet: String,
    #[serde(default)]
    pub manual_snippet: String,
    pub detail: String,
}

fn neutralize_shortcut_detail(active: bool, raw_detail: &str) -> String {
    let lower = raw_detail.trim().to_ascii_lowercase();
    if lower.contains("disabled") {
        return "Dictation is disabled".into();
    }
    if lower.contains("mock") || lower.contains("preview") {
        return "Preview mode uses in-app shortcut".into();
    }
    if active {
        return "System global shortcut active".into();
    }
    if lower.contains("enable dictation") {
        return "Enable Dictation to register system global shortcut".into();
    }
    if lower.contains("hyprland")
        || lower.contains("wayland")
        || lower.contains("x11")
        || lower.contains("xorg")
        || lower.contains("gnome")
        || lower.contains("kde")
        || lower.contains("sway")
        || lower.contains("cinnamon")
        || lower.contains("macos")
        || lower.contains("windows")
        || lower.contains("portal")
        || lower.contains("compositor")
    {
        return "Click Register system shortcut or enable Dictation to bind system-wide".into();
    }
    if raw_detail.trim().is_empty() {
        "Click Register system shortcut or enable Dictation to bind system-wide".into()
    } else {
        raw_detail.trim().to_string()
    }
}

fn neutralize_manual_snippet(raw_snippet: &str) -> String {
    let trimmed = raw_snippet.trim();
    if trimmed.is_empty() {
        return String::new();
    }
    let lower = trimmed.to_ascii_lowercase();
    if lower.contains("bind =") || lower.contains("bindr =") || lower.contains("hyprland") {
        let exe = std::env::current_exe()
            .ok()
            .and_then(|p| p.file_name().map(|n| n.to_string_lossy().into_owned()))
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| "dictator-liberated-desktop".to_string());
        return format!("{exe} --dictation-toggle");
    }
    trimmed.to_string()
}

fn make_neutral_shortcut_status(
    backend_raw: &str,
    active: bool,
    snippet: String,
    raw_detail: &str,
) -> DictationShortcutStatusDto {
    let backend = match backend_raw.trim() {
        "hyprland" | "system" => "system".to_string(),
        "portal" => "portal".to_string(),
        _ => "in_app".to_string(),
    };
    let manual = if active {
        String::new()
    } else {
        neutralize_manual_snippet(&snippet)
    };
    DictationShortcutStatusDto {
        backend,
        active,
        hyprland_snippet: manual.clone(),
        manual_snippet: manual,
        detail: neutralize_shortcut_detail(active, raw_detail),
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MicLevelSampleDto {
    pub level: f32,
    pub peak: f32,
    pub dbfs: f32,
    pub speaking: bool,
    pub device: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TelegramPermissionsSnapshot {
    pub policy: TelegramPolicy,
    pub tampered_notice: Option<String>,
    pub immutable_blocks: Vec<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct TelegramPermissionsUpdate {
    #[serde(alias = "agentInMessagingEnabled")]
    pub enabled: Option<bool>,
    #[serde(alias = "fullAccess", alias = "fullAccessEnabled")]
    pub full_access: Option<bool>,
    #[serde(alias = "perActionRules")]
    pub per_action_rules: Option<BTreeMap<String, RuleDecision>>,
    #[serde(alias = "savedMessagesRule")]
    pub saved_messages_rule: Option<RuleDecision>,
    #[serde(alias = "addBlockedChat", alias = "blockChat")]
    pub add_blocked_chat: Option<String>,
    #[serde(alias = "removeBlockedChat")]
    pub remove_blocked_chat: Option<String>,
    #[serde(alias = "maxMessagesPerRead")]
    pub max_messages_per_read: Option<u32>,
    #[serde(alias = "forgetAlwaysAllowAction")]
    pub forget_always_allow_action: Option<String>,
    #[serde(alias = "forgetAlwaysAllowChatId")]
    pub forget_always_allow_chat_id: Option<String>,
    #[serde(alias = "autoResponder")]
    pub auto_responder: Option<dictator_liberated_core::config::TelegramAutoResponderPolicy>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TelegramActivityEntry {
    pub id: String,
    pub timestamp_iso: String,
    pub day_group: String,
    pub action: String,
    pub chat_label: String,
    pub origin: String,
    pub outcome: String,
    pub detail: String,
}

fn deserialize_confirm_outcome<'de, D>(deserializer: D) -> Result<ConfirmOutcome, D::Error>
where
    D: Deserializer<'de>,
{
    let raw = String::deserialize(deserializer)?;
    match raw.trim().to_ascii_lowercase().as_str() {
        "approveonce" | "approve_once" | "approve-once" | "allowonce" | "allow_once"
        | "allow-once" | "approved" | "allowed" => Ok(ConfirmOutcome::ApproveOnce),
        "alwaysapprove" | "always_approve" | "always-approve" | "always_allow" | "always-allow" => {
            Ok(ConfirmOutcome::AlwaysApprove)
        }
        "declineonce" | "decline_once" | "decline-once" | "declined" | "deny" => {
            Ok(ConfirmOutcome::DeclineOnce)
        }
        "neverallow" | "never_allow" | "never-allow" => Ok(ConfirmOutcome::NeverAllow),
        _ => Err(serde::de::Error::custom(format!(
            "unknown ConfirmOutcome '{raw}'"
        ))),
    }
}

fn deserialize_confirm_channel_opt<'de, D>(
    deserializer: D,
) -> Result<Option<ConfirmChannel>, D::Error>
where
    D: Deserializer<'de>,
{
    let opt = Option::<String>::deserialize(deserializer)?;
    let Some(raw) = opt else {
        return Ok(None);
    };
    match raw.trim().to_ascii_lowercase().as_str() {
        "desktopalert" | "desktop_alert" | "desktop-alert" | "desktop" | "hostui" | "host_ui"
        | "host-ui" => Ok(Some(ConfirmChannel::DesktopAlert)),
        "remotebot" | "remote_bot" | "remote-bot" | "bot" => Ok(Some(ConfirmChannel::RemoteBot)),
        _ => Err(serde::de::Error::custom(format!(
            "unknown ConfirmChannel '{raw}'"
        ))),
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ResolveConfirmationInput {
    #[serde(alias = "tokenHex", alias = "id")]
    pub token_hex: String,
    #[serde(deserialize_with = "deserialize_confirm_outcome")]
    pub outcome: ConfirmOutcome,
    #[serde(default, deserialize_with = "deserialize_confirm_channel_opt")]
    pub channel: Option<ConfirmChannel>,
    #[serde(default, alias = "keyTrigger")]
    pub key_trigger: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HostDesktopPermissionsSnapshot {
    pub scripts_enabled: bool,
    pub accessibility_granted: bool,
    pub script_rules: BTreeMap<String, RuleDecision>,
    pub remembered_answers: Vec<RememberedAnswerRecord>,
    pub contacts_supported: bool,
    pub calendars_supported: bool,
    pub notes_supported: bool,
    pub reminders_supported: bool,
    pub ide_bridge_supported: bool,
    #[serde(default)]
    pub vault_save_error: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct VmPluginItemSnapshot {
    pub slug: String,
    pub title: String,
    pub is_default: bool,
    pub required: bool,
    pub estimated_mb: u64,
    pub installed: bool,
    pub installing_stage: Option<InstallStage>,
    pub last_error: Option<String>,
    #[serde(default)]
    pub failure_attempts: u32,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct McpServerSnapshot {
    pub id: String,
    pub command: String,
    pub args: Vec<String>,
    pub declared_secrets: Vec<String>,
    pub transport: String,
    pub url: Option<String>,
    pub has_auth_token: bool,
    pub env_keys: Vec<String>,
    pub header_keys: Vec<String>,
    pub tool_rules: BTreeMap<String, RuleDecision>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PluginsSnapshot {
    pub vm_plugins: Vec<VmPluginItemSnapshot>,
    pub mcp_servers: Vec<McpServerSnapshot>,
    pub presets: Vec<String>,
    pub curated_connectors: Vec<String>,
    pub ai_addons_v2_note: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct InstallMcpServerInput {
    pub id: String,
    #[serde(default)]
    pub command: String,
    #[serde(default)]
    pub args: Vec<String>,
    #[serde(default, alias = "declaredSecrets")]
    pub declared_secrets: Vec<String>,
    #[serde(default)]
    pub transport: Option<String>,
    #[serde(default)]
    pub url: Option<String>,
    #[serde(default, alias = "authToken")]
    pub auth_token: Option<String>,
    #[serde(default)]
    pub headers: BTreeMap<String, String>,
    #[serde(default)]
    pub env: BTreeMap<String, String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct McpServerTestResultDto {
    pub ok: bool,
    pub transport: String,
    pub status_message: String,
    pub tools_count: usize,
    pub tool_names: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MemorySnapshot {
    pub deep_memory_enabled: bool,
    pub deep_memory_paused: bool,
    pub learn_from_usage: bool,
    pub usage_events_30d: usize,
    pub last_reflection_iso: Option<String>,
    pub items: Vec<MemoryItem>,
    pub clear_generation: u64,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct MemoryPrefsInput {
    #[serde(alias = "deepMemoryEnabled")]
    pub deep_memory_enabled: Option<bool>,
    #[serde(alias = "learnFromUsage", alias = "learnFromMessagingUsage")]
    pub learn_from_usage: Option<bool>,
    #[serde(alias = "runDailyReview")]
    pub run_daily_review: Option<bool>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DeepMemoryQueryResponse {
    pub query: String,
    pub answer: String,
    pub facts: Vec<String>,
    pub clear_generation: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AgentProfileFileInfoDto {
    pub id: String,
    pub file_name: String,
    pub path: String,
    pub exists: bool,
    pub size_bytes: u64,
    pub updated_at: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AgentProfileFilesDto {
    pub profile_dir: String,
    pub files: Vec<AgentProfileFileInfoDto>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DictationSnapshot {
    pub config: DictationConfig,
    pub hud: HudSnapshot,
    pub mic_permission: PermissionGrantState,
    pub accessibility_permission: PermissionGrantState,
    pub speech_permission: PermissionGrantState,
    pub recording_shortcut: bool,
    #[serde(default)]
    pub downloaded_whisper_models: Vec<String>,
    #[serde(default)]
    pub active_whisper_model: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum FlexibleShortcutBinding {
    Frontend {
        key: String,
        #[serde(default)]
        modifiers: Vec<String>,
        #[serde(default)]
        side: Option<String>,
        #[serde(default, alias = "isModifierOnly")]
        is_modifier_only: Option<bool>,
    },
    Native(ShortcutBinding),
    Label(String),
}

fn canonicalize_shortcut_binding(mut b: ShortcutBinding) -> ShortcutBinding {
    let mut base_key: Option<String> = None;
    for part in b
        .display_label
        .split('+')
        .map(str::trim)
        .filter(|p| !p.is_empty())
    {
        match part.to_ascii_lowercase().as_str() {
            "ctrl" | "control" => b.ctrl = true,
            "alt" | "option" => b.alt = true,
            "shift" => b.shift = true,
            "super" | "meta" | "cmd" | "command" | "win" => b.super_key = true,
            "fn" => b.fn_key = true,
            _ => base_key = Some(part.to_string()),
        }
    }
    let mut canonical_mods: Vec<&'static str> = Vec::new();
    if b.ctrl {
        canonical_mods.push("Ctrl");
    }
    if b.alt {
        canonical_mods.push("Alt");
    }
    if b.shift {
        canonical_mods.push("Shift");
    }
    if b.super_key {
        canonical_mods.push("Super");
    }
    if b.fn_key {
        canonical_mods.push("Fn");
    }
    if b.key_code.is_none() {
        b.display_label = if canonical_mods.is_empty() {
            let trimmed = b.display_label.trim();
            if trimmed.is_empty() {
                "Alt".into()
            } else {
                trimmed.to_string()
            }
        } else {
            canonical_mods.join("+")
        };
    } else if let Some(key) = base_key {
        b.display_label = if canonical_mods.is_empty() {
            key
        } else {
            format!("{}+{key}", canonical_mods.join("+"))
        };
    }
    b
}

fn infer_plugin_install_progress(
    stdout: &str,
    elapsed_secs: u64,
    prev_fraction: f32,
) -> (InstallStage, f32) {
    let lower = stdout.to_ascii_lowercase();
    let (stage, base_fraction) = if lower.contains("configuring whisper systemd")
        || lower.contains("systemctl")
        || lower.contains("daemon is healthy")
        || lower.contains("run-desktop.sh")
    {
        (InstallStage::Service, 0.92f32)
    } else if lower.contains("downloading https://")
        || lower.contains("cached model file")
        || (lower.contains("downloading ")
            && (lower.contains("model")
                || lower.contains(".bin")
                || lower.contains(".onnx")
                || lower.contains(".tar")))
    {
        (InstallStage::Model, 0.78f32)
    } else if lower.contains("installing collected packages")
        || lower.contains("successfully installed")
    {
        (InstallStage::Pip, 0.68f32)
    } else if lower.contains("installing python")
        || lower.contains("collecting ")
        || lower.contains("pip ")
        || lower.contains("cargo ")
        || lower.contains("compiling ")
    {
        (InstallStage::Pip, 0.56f32)
    } else if lower.contains("virtual environment")
        || lower.contains("python3 -m venv")
        || lower.contains("rust")
    {
        (InstallStage::Environment, 0.46f32)
    } else if lower.contains("unpacking ")
        || lower.contains("setting up ")
        || lower.contains("installing system dependencies")
        || lower.contains("installing xfce4")
    {
        (InstallStage::Installing, 0.34f32)
    } else if lower.contains("updating apt")
        || lower.contains("reading package lists")
        || lower.contains("hit:")
        || lower.contains("get:")
    {
        (InstallStage::Installing, 0.22f32)
    } else if lower.contains("waiting for package lock") {
        (InstallStage::Waiting, 0.12f32)
    } else {
        (InstallStage::Preparing, 0.10f32)
    };
    let nudge = ((elapsed_secs as f32) / 180.0).min(0.08);
    let target = (base_fraction + nudge).min(0.95);
    (stage, prev_fraction.max(target))
}

impl FlexibleShortcutBinding {
    pub fn into_native(self) -> ShortcutBinding {
        match self {
            Self::Native(b) => canonicalize_shortcut_binding(b),
            Self::Label(raw) => {
                let parts: Vec<&str> = raw
                    .split('+')
                    .map(str::trim)
                    .filter(|p| !p.is_empty())
                    .collect();
                let mut ctrl = false;
                let mut alt = false;
                let mut shift = false;
                let mut super_key = false;
                let mut fn_key = false;
                let mut main_key: Option<String> = None;
                for part in parts {
                    match part.to_ascii_lowercase().as_str() {
                        "ctrl" | "control" => ctrl = true,
                        "alt" | "option" => alt = true,
                        "shift" => shift = true,
                        "super" | "meta" | "cmd" | "command" | "win" => super_key = true,
                        "fn" => fn_key = true,
                        _ => main_key = Some(part.to_string()),
                    }
                }
                let key_code = main_key
                    .as_deref()
                    .and_then(|k| k.chars().next().map(|c| c as u32));
                let display_label = if raw.trim().is_empty() {
                    "Escape".into()
                } else {
                    raw.trim().to_string()
                };
                canonicalize_shortcut_binding(ShortcutBinding {
                    ctrl,
                    ctrl_side: ModifierSide::Either,
                    alt,
                    alt_side: ModifierSide::Either,
                    shift,
                    shift_side: ModifierSide::Either,
                    super_key,
                    super_side: ModifierSide::Either,
                    fn_key,
                    key_code,
                    display_label,
                })
            }
            Self::Frontend {
                key,
                modifiers,
                side,
                is_modifier_only,
            } => {
                let parsed_side = match side
                    .as_deref()
                    .map(str::trim)
                    .map(str::to_ascii_lowercase)
                    .as_deref()
                {
                    Some("left") => ModifierSide::Left,
                    Some("right") => ModifierSide::Right,
                    Some("both") => ModifierSide::Both,
                    _ => ModifierSide::Either,
                };
                let mut ctrl = false;
                let mut alt = false;
                let mut shift = false;
                let mut super_key = false;
                let mut fn_key = false;
                for m in &modifiers {
                    match m.trim().to_ascii_lowercase().as_str() {
                        "ctrl" | "control" => ctrl = true,
                        "alt" | "option" => alt = true,
                        "shift" => shift = true,
                        "super" | "meta" | "cmd" | "command" | "win" => super_key = true,
                        "fn" => fn_key = true,
                        _ => {}
                    }
                }
                let mut base_key: Option<String> = None;
                for part in key.split('+').map(str::trim).filter(|p| !p.is_empty()) {
                    match part.to_ascii_lowercase().as_str() {
                        "ctrl" | "control" => ctrl = true,
                        "alt" | "option" => alt = true,
                        "shift" => shift = true,
                        "super" | "meta" | "cmd" | "command" | "win" => super_key = true,
                        "fn" => fn_key = true,
                        _ => base_key = Some(part.to_string()),
                    }
                }
                let clean_key = base_key.as_deref().unwrap_or("");
                let mod_only = is_modifier_only.unwrap_or(clean_key.is_empty());
                let key_code = if mod_only {
                    None
                } else {
                    clean_key.chars().next().map(|c| c as u32)
                };
                let display_label = if clean_key.is_empty() {
                    key.trim().to_string()
                } else {
                    clean_key.to_string()
                };
                canonicalize_shortcut_binding(ShortcutBinding {
                    ctrl,
                    ctrl_side: if ctrl {
                        parsed_side
                    } else {
                        ModifierSide::Either
                    },
                    alt,
                    alt_side: if alt {
                        parsed_side
                    } else {
                        ModifierSide::Either
                    },
                    shift,
                    shift_side: if shift {
                        parsed_side
                    } else {
                        ModifierSide::Either
                    },
                    super_key,
                    super_side: if super_key {
                        parsed_side
                    } else {
                        ModifierSide::Either
                    },
                    fn_key,
                    key_code,
                    display_label,
                })
            }
        }
    }
}

fn deserialize_opt_shortcut_mode<'de, D>(deserializer: D) -> Result<Option<ShortcutMode>, D::Error>
where
    D: Deserializer<'de>,
{
    let opt = Option::<String>::deserialize(deserializer)?;
    let Some(raw) = opt else {
        return Ok(None);
    };
    match raw.trim().to_ascii_lowercase().as_str() {
        "holdordoubletap" | "hold_or_double_tap" | "hold-or-double-tap" => {
            Ok(Some(ShortcutMode::HoldOrDoubleTap))
        }
        "hold" => Ok(Some(ShortcutMode::Hold)),
        "tap" => Ok(Some(ShortcutMode::Tap)),
        "doubletap" | "double_tap" | "double-tap" => Ok(Some(ShortcutMode::DoubleTap)),
        _ => Err(serde::de::Error::custom(format!(
            "unknown ShortcutMode '{raw}'"
        ))),
    }
}

fn deserialize_opt_engine<'de, D>(
    deserializer: D,
) -> Result<Option<DictationEngineSelector>, D::Error>
where
    D: Deserializer<'de>,
{
    let opt = Option::<String>::deserialize(deserializer)?;
    let Some(raw) = opt else {
        return Ok(None);
    };
    match raw.trim().to_ascii_lowercase().as_str() {
        "auto" | "tiny_asr" => Ok(Some(DictationEngineSelector::Auto)),
        "os" | "os-streaming" | "os_streaming" => Ok(Some(DictationEngineSelector::Os)),
        "whisper" | "vm-whisper" | "vm_whisper" => Ok(Some(DictationEngineSelector::Whisper)),
        _ => Err(serde::de::Error::custom(format!(
            "unknown DictationEngineSelector '{raw}'"
        ))),
    }
}

fn deserialize_opt_hud_position<'de, D>(deserializer: D) -> Result<Option<HudPosition>, D::Error>
where
    D: Deserializer<'de>,
{
    let opt = Option::<String>::deserialize(deserializer)?;
    let Some(raw) = opt else {
        return Ok(None);
    };
    match raw.trim().to_ascii_lowercase().as_str() {
        "top" | "caret" => Ok(Some(HudPosition::Top)),
        "bottom" => Ok(Some(HudPosition::Bottom)),
        "hidden" => Ok(Some(HudPosition::Hidden)),
        _ => Err(serde::de::Error::custom(format!(
            "unknown HudPosition '{raw}'"
        ))),
    }
}

fn deserialize_opt_hud_snap_position<'de, D>(
    deserializer: D,
) -> Result<Option<HudSnapPosition>, D::Error>
where
    D: Deserializer<'de>,
{
    let opt = Option::<String>::deserialize(deserializer)?;
    let Some(raw) = opt else {
        return Ok(None);
    };
    HudSnapPosition::parse_lenient(&raw)
        .map(Some)
        .ok_or_else(|| serde::de::Error::custom(format!("unknown HudSnapPosition '{raw}'")))
}

fn deserialize_opt_release_mic_when_idle<'de, D>(deserializer: D) -> Result<Option<bool>, D::Error>
where
    D: Deserializer<'de>,
{
    let opt = Option::<serde_json::Value>::deserialize(deserializer)?;
    let Some(val) = opt else {
        return Ok(None);
    };
    match val {
        serde_json::Value::Bool(b) => Ok(Some(b)),
        serde_json::Value::String(s) => match s.trim().to_ascii_lowercase().as_str() {
            "cold" | "true" | "1" | "release" => Ok(Some(true)),
            "warm" | "false" | "0" | "keep" => Ok(Some(false)),
            _ => Err(serde::de::Error::custom(format!(
                "unknown release_mic_when_idle / micWarmMode '{s}'"
            ))),
        },
        _ => Err(serde::de::Error::custom(
            "invalid release_mic_when_idle value",
        )),
    }
}

fn deserialize_opt_hud_placement<'de, D>(deserializer: D) -> Result<Option<HudPlacement>, D::Error>
where
    D: Deserializer<'de>,
{
    let opt = Option::<String>::deserialize(deserializer)?;
    let Some(raw) = opt else {
        return Ok(None);
    };
    match raw.trim().to_ascii_lowercase().as_str() {
        "below_top_bar" | "below-bar" | "belowtopbar" | "bottom" | "hidden" => {
            Ok(Some(HudPlacement::BelowTopBar))
        }
        "inside_top_bar" | "inside-bar" | "insidetopbar" => Ok(Some(HudPlacement::InsideTopBar)),
        _ => Err(serde::de::Error::custom(format!(
            "unknown HudPlacement '{raw}'"
        ))),
    }
}

fn deserialize_opt_processing_style<'de, D>(
    deserializer: D,
) -> Result<Option<ProcessingStyle>, D::Error>
where
    D: Deserializer<'de>,
{
    let opt = Option::<String>::deserialize(deserializer)?;
    let Some(raw) = opt else {
        return Ok(None);
    };
    match raw.trim().to_ascii_lowercase().as_str() {
        "flow" => Ok(Some(ProcessingStyle::Flow)),
        "pulse" => Ok(Some(ProcessingStyle::Pulse)),
        "sweep" => Ok(Some(ProcessingStyle::Sweep)),
        _ => Err(serde::de::Error::custom(format!(
            "unknown ProcessingStyle '{raw}'"
        ))),
    }
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct DictationConfigUpdate {
    pub enabled: Option<bool>,
    #[serde(
        alias = "shortcutMode",
        deserialize_with = "deserialize_opt_shortcut_mode"
    )]
    pub shortcut_mode: Option<ShortcutMode>,
    #[serde(alias = "primaryShortcut", alias = "shortcut")]
    pub primary_shortcut: Option<FlexibleShortcutBinding>,
    #[serde(alias = "cancelShortcut", alias = "cancelKey")]
    pub cancel_shortcut: Option<FlexibleShortcutBinding>,
    #[serde(alias = "tapOrHoldInTapMode", alias = "tapOrHoldEnabled")]
    pub tap_or_hold_in_tap_mode: Option<bool>,
    #[serde(alias = "speechEngine", deserialize_with = "deserialize_opt_engine")]
    pub engine: Option<DictationEngineSelector>,
    #[serde(alias = "languagePreference")]
    pub locale: Option<String>,
    #[serde(alias = "whisperModel")]
    pub whisper_model: Option<String>,
    #[serde(alias = "extraWhisperLanguages", alias = "whisperLanguagePacks")]
    pub extra_whisper_languages: Option<Vec<String>>,
    #[serde(
        alias = "inputDeviceId",
        alias = "preferredMicUid",
        alias = "input_device_id"
    )]
    pub preferred_mic_uid: Option<String>,
    #[serde(
        alias = "releaseMicWhenIdle",
        alias = "micWarmMode",
        deserialize_with = "deserialize_opt_release_mic_when_idle"
    )]
    pub release_mic_when_idle: Option<bool>,
    #[serde(alias = "aiCleanup", alias = "aiCleanupEnabled")]
    pub ai_cleanup: Option<bool>,
    #[serde(alias = "liveTyping", alias = "liveTypingEnabled")]
    pub live_typing: Option<bool>,
    #[serde(alias = "restoreClipboard")]
    pub restore_clipboard: Option<bool>,
    #[serde(alias = "copyOnly", alias = "copyOnlyMode")]
    pub copy_only: Option<bool>,
    #[serde(alias = "avoidBluetooth", alias = "avoidBluetoothMic")]
    pub avoid_bluetooth: Option<bool>,
    #[serde(alias = "muteOtherAudio")]
    pub mute_other_audio: Option<bool>,
    #[serde(alias = "voiceShortcutTarget")]
    pub voice_shortcut_target: Option<VoiceShortcutTarget>,
    #[serde(alias = "soundEffects", alias = "soundEffectsEnabled")]
    pub sound_effects: Option<bool>,
    #[serde(alias = "soundVolume")]
    pub sound_volume: Option<f32>,
    #[serde(
        alias = "hudPosition",
        deserialize_with = "deserialize_opt_hud_position"
    )]
    pub hud_position: Option<HudPosition>,
    #[serde(
        alias = "hudSnapPosition",
        deserialize_with = "deserialize_opt_hud_snap_position"
    )]
    pub hud_snap_position: Option<HudSnapPosition>,
    #[serde(
        alias = "hudPlacement",
        deserialize_with = "deserialize_opt_hud_placement"
    )]
    pub hud_placement: Option<HudPlacement>,
    #[serde(
        alias = "processingStyle",
        deserialize_with = "deserialize_opt_processing_style"
    )]
    pub processing_style: Option<ProcessingStyle>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct UpdateStatusSnapshot {
    pub app_version: String,
    pub build_number: u64,
    pub app_update_state: AppUpdateState,
    pub auto_install_app_updates: bool,
    pub agent_installed_version: Option<String>,
    pub agent_available_version: Option<String>,
    pub auto_agent_update: bool,
    pub last_checked_iso: Option<String>,
    #[serde(default)]
    pub host_os_label: String,
    #[serde(default)]
    pub git_commit: String,
    #[serde(default)]
    pub build_date: String,
    #[serde(default)]
    pub download_progress_percent: Option<u8>,
    #[serde(default)]
    pub available_version: Option<String>,
    #[serde(default)]
    pub release_notes: Option<String>,
    #[serde(default)]
    pub release_url: Option<String>,
    #[serde(default)]
    pub install_strategy: Option<String>,
    #[serde(default)]
    pub asset_name: Option<String>,
    #[serde(default)]
    pub last_error: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AboutInfoSnapshot {
    pub app_name: String,
    pub app_id: String,
    pub version: String,
    pub build_number: u64,
    pub is_local_build: bool,
    pub platform: String,
    pub transport_kind: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DesktopViewportSnapshot {
    pub desktop_addon_installed: bool,
    pub takeover_active: bool,
    pub detached_open: bool,
    pub ws_bridge_url: Option<String>,
    pub release_chord: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct VmSharedFolderDto {
    pub id: String,
    pub name: String,
    pub host_path: String,
    pub guest_path: String,
    pub read_only: bool,
    pub mounted: bool,
    pub pending_restart: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct VmResourcesSnapshot {
    pub cpus: u32,
    pub ram_mb: u64,
    pub disk_gb: u32,
    pub external_storage_path: Option<String>,
    #[serde(default)]
    pub storage_path: String,
    pub pre_reset_copies: Vec<PreResetCopyInfo>,
    #[serde(default)]
    pub shared_folders: Vec<VmSharedFolderDto>,
    #[serde(default)]
    pub shared_folders_pending_restart: bool,
    #[serde(default)]
    pub host_free_bytes: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct VmConsoleExecResult {
    pub command: String,
    pub stdout: String,
    pub exit_code: i32,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct VmTtyExecResult {
    pub stdout: String,
    pub stderr: String,
    pub exit_code: i32,
    pub cwd: String,
    pub user: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PollerStatusSnapshot {
    pub schedule: ActiveTimerSchedule,
    pub current_section: String,
    pub current_subtab: Option<String>,
    pub can_go_back: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AppSnapshot {
    pub vm_phase: VmPhase,
    pub setup_complete: bool,
    pub oobe: OobeStatusSnapshot,
    pub pairing_state: PairingState,
    pub bot_status: BotStatusSnapshot,
    pub mtproto: MtprotoAccountStatus,
    pub active_provider: String,
    pub active_model: String,
    pub provider_configured: bool,
    pub providers: Vec<ProviderAccountInfo>,
    pub models_config: ModelConfigSnapshot,
    pub latest_eval: Option<EvalRunRecord>,
    pub daily_requests_used: u32,
    pub daily_request_limit: u32,
    pub incidents: Vec<Incident>,
    pub pending_secret_requests: Vec<PendingSecretRequest>,
    pub pending_confirmations: Vec<PendingConfirmRecord>,
    pub stored_secrets: Vec<StoredSecretMeta>,
    pub telegram_policy: TelegramPermissionsSnapshot,
    pub telegram_activity_log: Vec<TelegramActivityEntry>,
    pub host_desktop: HostDesktopPermissionsSnapshot,
    pub plugins: PluginsSnapshot,
    pub memory: MemorySnapshot,
    pub dictation: DictationSnapshot,
    pub presence: PresencePrefsSnapshot,
    pub reduce_motion: bool,
    pub motion_preference: String,
    pub locale: String,
    pub theme: String,
    pub dark_mode: bool,
    pub tray: TrayPresentation,
    pub plugins_count: usize,
    pub memories_count: usize,
    pub dictation_enabled: bool,
    pub dictation_onboarding_completed: bool,
    pub vm_resources: VmResourcesSnapshot,
    pub vm_stats: VmStatsPayload,
    pub provisioning: Option<VmProvisioningProgressPayload>,
    #[serde(default)]
    pub last_provisioning_error: Option<String>,
    #[serde(default)]
    pub workspace_setup_paused: bool,
    pub vm_boot_label: Option<String>,
    pub vm_boot_percent: Option<u8>,
    pub vm_console_lines: Vec<String>,
    pub activity_lines: Vec<String>,
    pub pre_reset_copies: Vec<PreResetCopyInfo>,
    pub desktop_viewport: DesktopViewportSnapshot,
    pub update_status: UpdateStatusSnapshot,
    pub updates: UpdateStatusSnapshot,
    pub current_section: String,
    pub current_subtab: Option<String>,
    pub active_screen: Option<String>,
    pub active_subtab: Option<String>,
    pub navigation_history: Vec<NavigationEntry>,
    pub poller: ActiveTimerSchedule,
    pub setup_lab_scenario: Option<String>,
    #[serde(default)]
    pub desktop_settings: DesktopSettingsSnapshot,
}

#[derive(Debug, Clone)]
pub(crate) struct RuntimeState {
    pub(crate) config: HarnessConfig,
    pub(crate) telegram_policy: TelegramPolicy,
    pub(crate) host_scripts_policy: HostScriptsPolicy,
    dictation_config: DictationConfig,
    hud_sm: HudStateMachine,
    pub(crate) poller: VisibilityPollerState,
    nav_history: NavigationHistory,
    pub(crate) active_section: String,
    active_subtab: Option<String>,
    theme: String,
    dark_mode: bool,
    reduce_motion: bool,
    motion_preference: String,
    locale: String,
    daily_requests_used: u32,
    pub(crate) connected_providers: BTreeMap<String, ProviderAccountInfo>,
    pub(crate) discovered_models: BTreeMap<String, Vec<ModelDescriptor>>,
    models_fetch_error: Option<String>,
    last_probe_result: Option<ModelProbeResult>,
    pub(crate) installed_vm_plugins: Vec<String>,
    pub(crate) installing_plugin: Option<(String, InstallStage)>,
    pub(crate) plugin_install_errors: BTreeMap<String, (u32, Option<String>)>,
    pub(crate) last_provisioning_error: Option<String>,
    mcp_tool_rules: BTreeMap<String, BTreeMap<String, RuleDecision>>,
    pub(crate) stored_secrets: BTreeMap<String, StoredSecretMeta>,
    pub(crate) pending_secret_requests: Vec<PendingSecretRequest>,
    pub(crate) pending_confirmations: Vec<PendingConfirmRecord>,
    pub(crate) active_confirm_payloads: Vec<ConfirmPromptOpenedPayload>,
    pub(crate) confirm_waiters:
        Arc<std::sync::Mutex<HashMap<String, tokio::sync::oneshot::Sender<ConfirmOutcome>>>>,
    pub(crate) recent_declines: HashMap<(String, i64), Instant>,
    pub(crate) active_desktop_chat_turn: Option<crate::hermes_bridge::ActiveDesktopChatTurn>,
    pub(crate) active_auto_responder_turn: Option<crate::hermes_bridge::ActiveAutoResponderTurn>,
    pub(crate) pending_open_conversation_id: Option<String>,
    pub(crate) remembered_answers: Vec<RememberedAnswerRecord>,
    pub(crate) telegram_activity_log: Vec<TelegramActivityEntry>,
    vm_console_lines: Vec<String>,
    vm_boot_label: Option<String>,
    vm_boot_percent: Option<u8>,
    vm_uptime_secs: u64,
    tampered_policy_notice: Option<String>,
    pub(crate) deep_memory_enabled: bool,
    pub(crate) learn_from_usage: bool,
    pub(crate) usage_events_30d: usize,
    last_reflection_iso: Option<String>,
    recording_shortcut: bool,
    downloaded_whisper_models: Vec<String>,
    active_whisper_model: Option<String>,
    oauth_pending_state: Option<String>,
    oauth_pending_url: Option<String>,
    active_pairing_code: Option<String>,
    active_pairing_expires_at: Option<DateTime<Utc>>,
    agent_available_version: Option<String>,
    last_update_check_iso: Option<String>,
    takeover_active: bool,
    detached_open: bool,
    last_vm_stats_poll_at: Option<Instant>,
    oobe_reopened: bool,
    pub(crate) setup_lab_scenario: Option<String>,
    pub(crate) eval_history: Vec<EvalRunRecord>,
    pub(crate) mtproto_meta: MtprotoUiRuntimeMeta,
    pub(crate) workspace_setup_paused: bool,
    pub(crate) workspace_paused_stage: Option<String>,
    pub(crate) paused_plugin_slug: Option<String>,
    pub(crate) queued_plugin_installs: VecDeque<String>,
    pub(crate) whisper_user_removed: bool,
    pub(crate) vm_tty_cwd: String,
    pub(crate) vm_tty_env: BTreeMap<String, String>,
    pub(crate) active_vm_shared_dirs: Vec<dictator_liberated_core::config::VmSharedFolderConfig>,
    pub(crate) mounted_shared_dir_ids: Vec<String>,
    pub(crate) desktop_settings: DesktopSettingsSnapshot,
}

impl RuntimeState {
    pub(crate) fn dictation_hud_snap(&self) -> HudSnapPosition {
        self.dictation_config.hud_snap_position
    }
}

pub(crate) struct ActiveOAuthSession {
    pub listener: Arc<dyn LoopbackOAuthListener>,
    pub task: JoinHandle<()>,
}

pub(crate) struct WarmMicCapture {
    pub stop_tx: Option<tokio::sync::oneshot::Sender<()>>,
    pub join_handle: JoinHandle<()>,
    pub ring: Arc<std::sync::Mutex<AudioRingBuffer16k>>,
}

pub(crate) struct ActiveAudioCapture {
    pub stop_tx: Option<tokio::sync::oneshot::Sender<()>>,
    pub join_handle: JoinHandle<()>,
    pub samples: Arc<std::sync::Mutex<Vec<f32>>>,
    pub peak_dbfs: Arc<std::sync::Mutex<f32>>,
    pub recording_active: Arc<AtomicBool>,
    pub started_at: Instant,
    pub insert_text: Option<bool>,
    pub suppress_hud: bool,
    pub origin_was_dictator: bool,
    pub origin_section: String,
    pub origin_app_pid: u32,
}

/// Lock-free sound cue dispatcher for Dictator's Tactile Wood sound system.
/// Synthesizes stereo 48 kHz WAVs on demand and plays them asynchronously via
/// `PlatformServices::audio().play_wav_bytes(...)`.
#[derive(Clone)]
pub(crate) struct SoundCuePlayer {
    platform: Arc<dyn PlatformServices>,
    enabled: Arc<AtomicBool>,
    volume_bits: Arc<AtomicU32>,
    last_played: Arc<std::sync::Mutex<HashMap<ChimeKind, Instant>>>,
}

impl SoundCuePlayer {
    pub(crate) fn new(platform: Arc<dyn PlatformServices>, enabled: bool, volume: f32) -> Self {
        let clamped = if volume.is_finite() {
            volume.clamp(0.0, 1.0)
        } else {
            0.0
        };
        Self {
            platform,
            enabled: Arc::new(AtomicBool::new(enabled)),
            volume_bits: Arc::new(AtomicU32::new(clamped.to_bits())),
            last_played: Arc::new(std::sync::Mutex::new(HashMap::new())),
        }
    }

    pub(crate) fn sync_config(&self, enabled: bool, volume: f32) {
        let clamped = if volume.is_finite() {
            volume.clamp(0.0, 1.0)
        } else {
            0.0
        };
        self.enabled.store(enabled, Ordering::Release);
        self.volume_bits.store(clamped.to_bits(), Ordering::Release);
    }

    pub(crate) fn play(&self, kind: ChimeKind) {
        self.play_inner(kind, true);
    }

    pub(crate) fn play_preview(&self, kind: ChimeKind) {
        self.play_inner(kind, false);
    }

    fn play_inner(&self, kind: ChimeKind, dedup: bool) {
        if !self.enabled.load(Ordering::Acquire) {
            return;
        }
        let volume = f32::from_bits(self.volume_bits.load(Ordering::Acquire));
        if !volume.is_finite() || volume <= 0.001 {
            return;
        }
        if dedup {
            if let Ok(mut map) = self.last_played.lock() {
                let now = Instant::now();
                if let Some(prev) = map.get(&kind) {
                    if now.duration_since(*prev) < Duration::from_millis(200) {
                        return;
                    }
                }
                map.insert(kind, now);
            }
        }
        let wav = synthesize_chime_stereo_wav(kind, volume);
        if wav.is_empty() {
            return;
        }
        let audio = self.platform.audio();
        if let Ok(handle) = tokio::runtime::Handle::try_current() {
            handle.spawn(async move {
                let _ = audio.play_wav_bytes(wav).await;
            });
        }
    }
}

/// Complete Tauri v2 backend host state backed by `dictator-liberated-core`, `dictator-liberated-telegram`, and `PlatformServices`.
#[derive(Clone)]
pub struct AppBackendState {
    pub platform: Arc<dyn PlatformServices>,
    pub roots: Arc<std::sync::RwLock<StorageRoots>>,
    pub persistence: Arc<PersistenceManager>,
    pub journal: Arc<ActivityJournal>,
    pub incidents: Arc<IncidentTracker>,
    pub vm_mgr: Arc<VmLifecycleManager>,
    pub storage_mgr: Arc<StorageMigrationManager>,
    pub plugin_mgr: Arc<PluginManager>,
    pub botfather: Arc<BotFatherTransport>,
    pub mtproto_driver: Arc<dyn MtprotoSenderDriver>,
    pub simulated_mtproto_driver: Option<Arc<SimulatedMtprotoDriver>>,
    pub grammers: Arc<GrammersTransport>,
    pub hybrid_telegram: Arc<HybridTelegramTransport>,
    pub grammers_bridge: Arc<GrammersCoreBridge>,
    pub injection_guard: Arc<PromptInjectionGuard>,
    pub memory_store: Arc<LocalMemoryStore>,
    pub deep_memory: Arc<DeepMemoryManager>,
    pub local_health: Arc<LocalModelHealthMonitor>,
    pub app_update: Arc<AppUpdateManager>,
    pub agent_update: Arc<AgentUpdateManager>,
    pub confirmation_lock: Arc<SingleWinnerLock>,
    pub sealer: Arc<VaultSealService>,
    pub dictation_api: Arc<DictationDiagnosticsApi>,
    pub emitter: EventEmitter,
    pub shared_proxy_config: Arc<RwLock<HarnessConfig>>,
    pub shared_scrubber: Arc<RwLock<Arc<SecretScrubber>>>,
    pub host_proxy: Arc<HostHttpProxy>,
    pub agent_link: Arc<AgentLink>,
    pub live_grammers_driver: Option<Arc<LiveGrammersDriver>>,
    pub(crate) hermes_bridge: Arc<HermesBridgeRuntime>,
    pub(crate) guest_executor: Arc<GuestControlExecutor>,
    oauth_session: Arc<Mutex<Option<ActiveOAuthSession>>>,
    viewport_session: Arc<Mutex<Option<Box<dyn VmViewportSession>>>>,
    snapshot_generation: Arc<AtomicU64>,
    last_emitted_snapshot_hash: Arc<Mutex<Option<(u64, usize)>>>,
    last_emitted_activity_line: Arc<Mutex<Option<String>>>,
    mic_monitor: Arc<Mutex<Option<ActiveAudioCapture>>>,
    warm_mic_capture: Arc<Mutex<Option<WarmMicCapture>>>,
    last_mic_level: Arc<Mutex<Option<MicLevelSampleDto>>>,
    live_dictation: Arc<Mutex<Option<ActiveAudioCapture>>>,
    silenced_output: Arc<Mutex<Option<SilencedOutputToken>>>,
    dictation_op_lock: Arc<Mutex<()>>,
    last_vault_save_error: Arc<std::sync::Mutex<Option<String>>>,
    sealed_once: Arc<AtomicBool>,
    #[cfg(target_os = "linux")]
    pub(crate) global_shortcuts:
        Arc<dictator_liberated_platform_linux::global_shortcuts::LinuxGlobalShortcutManager>,
    #[cfg(target_os = "windows")]
    pub(crate) windows_shortcuts:
        Arc<dictator_liberated_platform_windows::global_shortcuts::WindowsGlobalShortcutManager>,
    pub(crate) plugin_install_cancel: Arc<AtomicBool>,
    pub(crate) plugin_install_task: Arc<Mutex<Option<(u64, JoinHandle<()>)>>>,
    pub(crate) active_plugin_bg_job: Arc<Mutex<Option<BgJobHandle>>>,
    botfather_watcher_task: Arc<Mutex<Option<JoinHandle<()>>>>,
    pub minimize_to_tray: Arc<AtomicBool>,
    pub tray_host_available: Arc<AtomicBool>,
    pub(crate) secret_request_waiters:
        Arc<Mutex<HashMap<String, tokio::sync::oneshot::Sender<SecretRequestDecision>>>>,
    pub(crate) sound_player: SoundCuePlayer,
    pub(crate) runtime: Arc<Mutex<RuntimeState>>,
}

impl AppBackendState {
    /// Test/offline initializer using `SimulatedMtprotoDriver` so deterministic unit tests
    /// never touch live Telegram servers or download Debian 13 cloud images.
    pub async fn initialize(
        platform: Arc<dyn PlatformServices>,
        roots: StorageRoots,
        emitter: EventEmitter,
    ) -> Self {
        let sim = Arc::new(SimulatedMtprotoDriver::new());
        Self::initialize_with_drivers(
            platform,
            roots,
            emitter,
            Arc::clone(&sim) as Arc<dyn MtprotoSenderDriver>,
            Some(sim),
            None,
            false,
        )
        .await
    }

    /// Production live initializer using real `LiveGrammersDriver` (`grammers-client`)
    /// and live Debian 13 SHA-512 streaming image downloads.
    pub async fn initialize_live(
        platform: Arc<dyn PlatformServices>,
        roots: StorageRoots,
        emitter: EventEmitter,
    ) -> Self {
        let live_driver = Arc::new(LiveGrammersDriver::new());
        Self::initialize_with_drivers(
            platform,
            roots,
            emitter,
            Arc::clone(&live_driver) as Arc<dyn MtprotoSenderDriver>,
            None,
            Some(live_driver),
            true,
        )
        .await
    }

    pub async fn initialize_with_mtproto_driver(
        platform: Arc<dyn PlatformServices>,
        roots: StorageRoots,
        emitter: EventEmitter,
        mtproto_driver: Arc<dyn MtprotoSenderDriver>,
        simulated_mtproto_driver: Option<Arc<SimulatedMtprotoDriver>>,
        live_vm_downloader: bool,
    ) -> Self {
        Self::initialize_with_drivers(
            platform,
            roots,
            emitter,
            mtproto_driver,
            simulated_mtproto_driver,
            None,
            live_vm_downloader,
        )
        .await
    }

    pub fn roots(&self) -> StorageRoots {
        self.roots.read().expect("roots lock").clone()
    }

    async fn initialize_with_drivers(
        platform: Arc<dyn PlatformServices>,
        mut roots: StorageRoots,
        emitter: EventEmitter,
        mtproto_driver: Arc<dyn MtprotoSenderDriver>,
        simulated_mtproto_driver: Option<Arc<SimulatedMtprotoDriver>>,
        live_grammers_driver: Option<Arc<LiveGrammersDriver>>,
        live_vm_downloader: bool,
    ) -> Self {
        let persistence = Arc::new(PersistenceManager::new(platform.atomic_fs()));
        let _ = persistence
            .ensure_dir_0700(&roots.config_control_root)
            .await;
        let _ = persistence.ensure_dir_0700(&roots.vm_dir()).await;
        let _ = persistence.ensure_dir_0700(&roots.cache_dir()).await;
        let _ = roots.ensure_agent_profile_files();

        let journal = Arc::new(ActivityJournal::new(
            roots.activity_log_path(),
            roots.activity_log_backup_path(),
        ));
        let incidents = Arc::new(IncidentTracker::new(
            roots.incidents_path(),
            Arc::clone(&persistence),
        ));
        let storage_mgr = Arc::new(StorageMigrationManager::new(
            Arc::clone(&persistence),
            platform.fs_inspector(),
        ));
        let plugin_mgr = Arc::new(PluginManager::new(
            roots.config_control_root.join("plugins.json"),
            Arc::clone(&persistence),
        ));
        let botfather = Arc::new(BotFatherTransport::new(
            BotFatherConfig::default(),
            platform.secret_vault(),
            Some(platform.http_client()),
        ));
        let grammers = Arc::new(GrammersTransport::new(
            GrammersConfig::default(),
            platform.secret_vault(),
            Arc::clone(&mtproto_driver),
        ));
        if platform.platform_name() == "mock" {
            let _ = grammers.restore_vaulted_session().await;
        }
        let hybrid_telegram = Arc::new(HybridTelegramTransport::new(
            Arc::clone(&botfather),
            Arc::clone(&grammers),
        ));
        let confirmation_lock = Arc::new(SingleWinnerLock::new());
        let injection_guard = Arc::new(PromptInjectionGuard::new(
            roots.config_control_root.join("injection_guard.json"),
            Arc::clone(&persistence),
        ));
        let fast_path = Arc::new(FastPathRouter::new());
        let grammers_bridge = Arc::new(
            GrammersCoreBridge::new(
                Arc::clone(&hybrid_telegram) as Arc<dyn TelegramTransport>,
                Arc::clone(&injection_guard),
                fast_path,
            )
            .with_grammers_transport(Arc::clone(&grammers))
            .with_journal(Arc::clone(&journal))
            .with_confirmation_lock(Arc::clone(&confirmation_lock)),
        );
        let golden_acq = Arc::new(GoldenAcquisitionService::new(
            Arc::clone(&persistence),
            platform.http_client(),
            botfather.clone(),
        ));
        let runtime_deps = Arc::new(
            dictator_liberated_core::runtime_deps::RuntimeDepsManager::new(
                platform.http_client(),
                platform.archive_iso(),
                platform.atomic_fs(),
            ),
        );
        let vm_mgr = Arc::new(
            VmLifecycleManager::new(
                platform.vm_driver(),
                platform.fs_inspector(),
                platform.process_power(),
                platform.network_telemetry(),
                platform.http_client(),
                Arc::clone(&persistence),
                Arc::clone(&storage_mgr),
                golden_acq,
                Arc::clone(&incidents),
                Arc::clone(&journal),
            )
            .with_archive_iso(platform.archive_iso())
            .with_runtime_deps(runtime_deps)
            .with_live_debian_downloader(live_vm_downloader),
        );
        let mut config = persistence
            .load_json_resilient::<HarnessConfig>(&roots.config_path(), true)
            .await
            .map(|r| r.value)
            .unwrap_or_default();
        config.app_version = env!("CARGO_PKG_VERSION").to_string();
        if config.build_number <= 1 {
            config.build_number = dictator_liberated_core::config::compiled_build_number();
        }

        if let Some(ext) = config.external_storage_path.as_ref() {
            if ext.exists() {
                roots.vm_storage_root = ext.clone();
                let _ = persistence.ensure_dir_0700(&roots.vm_dir()).await;
                let _ = persistence.ensure_dir_0700(&roots.cache_dir()).await;
            }
        }

        let _ = vm_mgr.refresh_initial_phase(&roots).await;
        let doctor_logs = if platform.platform_name() == "mock" {
            vm_mgr.doctor_workspace(&roots, config.vm_disk_gb).await
        } else {
            Vec::new()
        };

        let sealer = Arc::new(VaultSealService::new(
            platform.secret_vault(),
            Arc::clone(&persistence),
        ));
        let mut telegram_policy = persistence
            .load_json_resilient::<TelegramPolicy>(&roots.telegram_policy_path(), true)
            .await
            .map(|r| r.value)
            .unwrap_or_default();
        telegram_policy.migrate_to_v2();

        let mut host_scripts_policy = persistence
            .load_json_resilient::<HostScriptsPolicy>(&roots.host_scripts_policy_path(), true)
            .await
            .map(|r| r.value)
            .unwrap_or_default();

        let dictation_config = tokio::fs::read(&roots.dictation_config_path())
            .await
            .map(|b| DictationConfig::decode_lenient_bytes(&b))
            .unwrap_or_else(|_| default_platform_dictation_config());

        let appearance = platform
            .presence_tray()
            .current_appearance()
            .await
            .unwrap_or(dictator_liberated_platform_common::AppearanceSnapshot {
                dark_mode: false,
                reduce_motion: false,
                dpi_scale: 1.0,
                window_occluded: false,
                locale: "en".into(),
            });

        let memory_store = Arc::new(LocalMemoryStore::new(
            roots.local_memory_path(),
            Arc::clone(&persistence),
        ));
        let deep_memory = Arc::new(DeepMemoryManager::new());
        deep_memory.set_paused(!config.deep_memory_enabled).await;
        let last_reflection_iso = memory_store
            .last_reflection_at()
            .await
            .ok()
            .flatten()
            .map(|dt| dt.to_rfc3339());
        let remembered_answers = persistence
            .load_json_resilient::<Vec<RememberedAnswerRecord>>(
                &roots.remembered_answers_path(),
                true,
            )
            .await
            .map(|r| r.value)
            .unwrap_or_default();
        let local_health = Arc::new(LocalModelHealthMonitor::new(platform.http_client()));
        let app_update = Arc::new(AppUpdateManager::new(
            platform.http_client(),
            platform.package_verifier(),
            platform.relocation(),
            Vec::new(),
            Vec::new(),
        ));
        let agent_update = Arc::new(AgentUpdateManager::new(
            Arc::clone(&persistence),
            platform.fs_inspector(),
            Arc::clone(&vm_mgr),
            Arc::clone(&incidents),
        ));
        let dictation_api = Arc::new(DictationDiagnosticsApi::new(
            dictation_config.clone(),
            Arc::clone(&platform),
            platform.visual_companion_shm(),
            Default::default(),
        ));

        let mut providers = BTreeMap::new();
        providers.insert(
            "normahub".to_string(),
            ProviderAccountInfo {
                id: "normahub".into(),
                display_name: "Norma".into(),
                kind: "api_key".into(),
                base_url: if config.provider_id == "normahub" {
                    normahub_base_url_for_model(&config.primary_model).into()
                } else {
                    NORMAHUB_OPENAI_BASE_URL.into()
                },
                connected: config.provider_configured && config.provider_id == "normahub",
                active: config.provider_id == "normahub" && config.provider_configured,
                dialect: ApiDialect::Auto,
                health_status: None,
                last_error: None,
                has_key: false,
                model: None,
            },
        );
        providers.insert(
            "openrouter".to_string(),
            ProviderAccountInfo {
                id: "openrouter".into(),
                display_name: "OpenRouter".into(),
                kind: "api_key".into(),
                base_url: "https://openrouter.ai/api/v1".into(),
                connected: config.provider_configured && config.provider_id == "openrouter",
                active: config.provider_id == "openrouter" && config.provider_configured,
                dialect: ApiDialect::ChatCompletions,
                health_status: None,
                last_error: None,
                has_key: false,
                model: None,
            },
        );
        providers.insert(
            "openai".to_string(),
            ProviderAccountInfo {
                id: "openai".into(),
                display_name: "OpenAI".into(),
                kind: "api_key".into(),
                base_url: "https://api.openai.com/v1".into(),
                connected: config.provider_configured && config.provider_id == "openai",
                active: config.provider_id == "openai" && config.provider_configured,
                dialect: ApiDialect::Responses,
                health_status: None,
                last_error: None,
                has_key: false,
                model: None,
            },
        );
        providers.insert(
            "anthropic".to_string(),
            ProviderAccountInfo {
                id: "anthropic".into(),
                display_name: "Anthropic".into(),
                kind: "api_key".into(),
                base_url: "https://api.anthropic.com/v1".into(),
                connected: config.provider_configured && config.provider_id == "anthropic",
                active: config.provider_id == "anthropic" && config.provider_configured,
                dialect: ApiDialect::Auto,
                health_status: None,
                last_error: None,
                has_key: false,
                model: None,
            },
        );
        providers.insert(
            "xai".to_string(),
            ProviderAccountInfo {
                id: "xai".into(),
                display_name: "xAI".into(),
                kind: "api_key".into(),
                base_url: "https://api.x.ai/v1".into(),
                connected: config.provider_configured && config.provider_id == "xai",
                active: config.provider_id == "xai" && config.provider_configured,
                dialect: ApiDialect::ChatCompletions,
                health_status: None,
                last_error: None,
                has_key: false,
                model: None,
            },
        );
        providers.insert(
            "ollama-cloud".to_string(),
            ProviderAccountInfo {
                id: "ollama-cloud".into(),
                display_name: "Ollama Cloud".into(),
                kind: "api_key".into(),
                base_url: "https://ollama.com/v1".into(),
                connected: config.provider_configured && config.provider_id == "ollama-cloud",
                active: config.provider_id == "ollama-cloud" && config.provider_configured,
                dialect: ApiDialect::ChatCompletions,
                health_status: None,
                last_error: None,
                has_key: false,
                model: None,
            },
        );
        providers.insert(
            "ollama".to_string(),
            ProviderAccountInfo {
                id: "ollama".into(),
                display_name: "Ollama (Local)".into(),
                kind: "local".into(),
                base_url: "http://127.0.0.1:11434/v1".into(),
                connected: config.provider_configured && config.provider_id == "ollama",
                active: config.provider_id == "ollama" && config.provider_configured,
                dialect: ApiDialect::ChatCompletions,
                health_status: None,
                last_error: None,
                has_key: false,
                model: None,
            },
        );
        providers.insert(
            "lm-studio".to_string(),
            ProviderAccountInfo {
                id: "lm-studio".into(),
                display_name: "LM Studio (Local)".into(),
                kind: "local".into(),
                base_url: "http://127.0.0.1:1234/v1".into(),
                connected: config.provider_configured && config.provider_id == "lm-studio",
                active: config.provider_id == "lm-studio" && config.provider_configured,
                dialect: ApiDialect::ChatCompletions,
                health_status: None,
                last_error: None,
                has_key: false,
                model: None,
            },
        );
        providers.insert(
            "omniroute".to_string(),
            ProviderAccountInfo {
                id: "omniroute".into(),
                display_name: "OmniRoute (Local)".into(),
                kind: "local".into(),
                base_url: "http://127.0.0.1:8000/v1".into(),
                connected: config.provider_configured && config.provider_id == "omniroute",
                active: config.provider_id == "omniroute" && config.provider_configured,
                dialect: ApiDialect::ChatCompletions,
                health_status: None,
                last_error: None,
                has_key: false,
                model: None,
            },
        );
        for ep in &config.custom_endpoints {
            providers.insert(
                ep.id.clone(),
                ProviderAccountInfo {
                    id: ep.id.clone(),
                    display_name: ep.name.clone(),
                    kind: "custom".into(),
                    base_url: ep.base_url.clone(),
                    connected: true,
                    active: config.provider_configured && config.provider_id == ep.id,
                    dialect: ep.dialect,
                    health_status: Some("configured".into()),
                    last_error: None,
                    has_key: ep.has_key,
                    model: ep.model.clone(),
                },
            );
        }
        // Check SecretVault for previously saved provider credentials (and cache values for SecretScrubber)
        let mut preloaded_provider_keys: HashMap<String, Zeroizing<String>> = HashMap::new();
        for (pid, info) in providers.iter_mut() {
            if info.kind == "api_key" || info.kind == "oauth" || info.kind == "custom" {
                if let Ok(Some(key)) = platform
                    .secret_vault()
                    .get(PROVIDER_SECRET_SERVICE, &format!("{pid}.api_key"))
                    .await
                {
                    info.has_key = true;
                    info.connected = true;
                    preloaded_provider_keys.insert(pid.clone(), key);
                }
            }
            if info.active && config.provider_configured && !config.llm_base_url.trim().is_empty() {
                info.base_url = config.llm_base_url.clone();
            }
        }

        let persisted_ui_prefs = persistence
            .load_json_resilient::<PersistedUiPrefs>(&ui_prefs_path(&roots), true)
            .await
            .map(|r| r.value)
            .unwrap_or_default();

        let mut desktop_settings = persistence
            .load_json_resilient::<DesktopSettingsSnapshot>(&desktop_settings_path(&roots), true)
            .await
            .map(|r| r.value)
            .unwrap_or_default();
        desktop_settings.launch_at_login = config.launch_at_login;
        crate::windows::sync_live_desktop_settings(&desktop_settings);
        let minimize_to_tray_atomic = Arc::new(AtomicBool::new(desktop_settings.minimize_to_tray));
        let tray_host_available_atomic = Arc::new(AtomicBool::new(true));

        let (theme, dark_mode) = match persisted_ui_prefs
            .theme
            .as_deref()
            .map(str::trim)
            .map(str::to_ascii_lowercase)
            .as_deref()
        {
            Some("dark") => ("dark".into(), true),
            Some("light") => ("light".into(), false),
            _ => ("system".into(), appearance.dark_mode),
        };
        let reduce_motion = persisted_ui_prefs
            .reduce_motion
            .unwrap_or(appearance.reduce_motion);
        let locale = persisted_ui_prefs
            .locale
            .as_deref()
            .map(normalize_locale)
            .unwrap_or_else(|| normalize_locale(&appearance.locale));

        let hud_sm = HudStateMachine::new(
            dictation_config.hud_position,
            dictation_config.hud_placement,
            dictation_config.processing_style,
            reduce_motion,
            dark_mode,
        );

        let poller = VisibilityPollerState {
            bot_paired: config.paired,
            ..Default::default()
        };

        // Check sealed policies tamper state if seal exists
        let mut tampered_policy_notice = None;
        if let Ok(outcome) = sealer
            .load_and_verify_sealed_policies(
                &roots,
                &mut config,
                &mut telegram_policy,
                &mut host_scripts_policy,
                None,
                Some(&incidents),
            )
            .await
        {
            if let Some(audit) = outcome.tamper_audit {
                tracing::warn!(
                    target: "security",
                    reason = %audit.reason,
                    changed_fields = %audit.changed_fields.join(", "),
                    "Policy tamper detected; quarantined policy recorded in incidents.json"
                );
                tampered_policy_notice = Some(format!(
                    "{}: {}",
                    audit.reason,
                    audit.changed_fields.join(", ")
                ));
            }
        }

        Self::sync_grammers_policy_from_states(&grammers, &telegram_policy).await;

        let persisted_secrets = persistence
            .load_json_resilient::<BTreeMap<String, StoredSecretMeta>>(
                &secrets_meta_path(&roots),
                true,
            )
            .await
            .map(|r| r.value)
            .unwrap_or_default();

        let mut installed_vm_plugins = vec!["toolbox".to_string(), "deep-memory".to_string()];
        if let Ok(persisted_plugins) = plugin_mgr.list_installed().await {
            for rec in persisted_plugins {
                if !installed_vm_plugins.contains(&rec.slug) {
                    installed_vm_plugins.push(rec.slug);
                }
            }
        }

        let mut provider_ids: Vec<String> = providers.keys().cloned().collect();
        for ep in &config.custom_endpoints {
            if !provider_ids.contains(&ep.id) {
                provider_ids.push(ep.id.clone());
            }
        }
        if !provider_ids.contains(&config.provider_id) {
            provider_ids.push(config.provider_id.clone());
        }
        let user_secret_names: Vec<String> = persisted_secrets.keys().cloned().collect();
        let initial_scrubber = build_secret_scrubber_from_parts_with_preloaded(
            &platform,
            &roots,
            &botfather,
            &grammers,
            &provider_ids,
            &user_secret_names,
            Some(&preloaded_provider_keys),
        )
        .await;
        journal.set_scrubber(Arc::clone(&initial_scrubber)).await;
        memory_store
            .set_scrubber(Arc::clone(&initial_scrubber))
            .await;

        Self::sync_grammers_policy_from_states(&grammers, &telegram_policy).await;

        let shared_proxy_config = Arc::new(RwLock::new(config.clone()));
        let shared_scrubber = Arc::new(RwLock::new(Arc::clone(&initial_scrubber)));
        let quota_tracker = Arc::new(DailyQuotaTracker::new(
            roots.daily_usage_path(),
            Arc::clone(&persistence),
        ));
        let host_ips = platform
            .network_telemetry()
            .list_host_interface_ips()
            .await
            .unwrap_or_default();
        let proxy_http_client: Arc<dyn EphemeralHttpClient> = Arc::new(ProxyRoutedHttpClient {
            fallback_http: platform.http_client(),
            local_http: LocalValidatedHttpClient::new(&platform),
        });
        let agent_link = Arc::new(AgentLink::new());
        let hermes_bridge = Arc::new(HermesBridgeRuntime::new());

        let motion_preference = if reduce_motion {
            "reduce".to_string()
        } else {
            "system".to_string()
        };

        let guest_executor = if live_vm_downloader {
            Arc::new(GuestControlExecutor::Live(LiveGuestControlExecutor::new()))
        } else {
            Arc::new(GuestControlExecutor::Mock(
                MockGuestControlExecutor::default(),
            ))
        };

        let sound_player = SoundCuePlayer::new(
            Arc::clone(&platform),
            dictation_config.sound_effects,
            dictation_config.sound_volume,
        );

        let deep_memory_enabled = config.deep_memory_enabled;
        let learn_from_usage = config.learn_from_usage;

        let runtime = Arc::new(Mutex::new(RuntimeState {
            config,
            telegram_policy,
            host_scripts_policy,
            dictation_config,
            hud_sm,
            poller,
            nav_history: NavigationHistory::new("home"),
            active_section: "home".into(),
            active_subtab: None,
            theme,
            dark_mode,
            reduce_motion,
            motion_preference,
            locale,
            daily_requests_used: 0,
            connected_providers: providers,
            discovered_models: BTreeMap::new(),
            models_fetch_error: None,
            last_probe_result: None,
            installed_vm_plugins,
            installing_plugin: None,
            plugin_install_errors: BTreeMap::new(),
            last_provisioning_error: None,
            mcp_tool_rules: BTreeMap::new(),
            stored_secrets: persisted_secrets,
            pending_secret_requests: Vec::new(),
            pending_confirmations: Vec::new(),
            active_confirm_payloads: Vec::new(),
            confirm_waiters: Arc::new(std::sync::Mutex::new(HashMap::new())),
            recent_declines: HashMap::new(),
            active_desktop_chat_turn: None,
            active_auto_responder_turn: None,
            pending_open_conversation_id: None,
            remembered_answers,
            telegram_activity_log: Vec::new(),
            vm_console_lines: doctor_logs,
            vm_boot_label: None,
            vm_boot_percent: None,
            vm_uptime_secs: 0,
            tampered_policy_notice,
            deep_memory_enabled,
            learn_from_usage,
            usage_events_30d: 0,
            last_reflection_iso,
            recording_shortcut: false,
            downloaded_whisper_models: Vec::new(),
            active_whisper_model: None,
            oauth_pending_state: None,
            oauth_pending_url: None,
            active_pairing_code: None,
            active_pairing_expires_at: None,
            agent_available_version: None,
            last_update_check_iso: None,
            takeover_active: false,
            detached_open: false,
            last_vm_stats_poll_at: None,
            oobe_reopened: false,
            setup_lab_scenario: None,
            eval_history: Vec::new(),
            mtproto_meta: MtprotoUiRuntimeMeta::default(),
            workspace_setup_paused: false,
            workspace_paused_stage: None,
            paused_plugin_slug: None,
            queued_plugin_installs: VecDeque::new(),
            whisper_user_removed: false,
            vm_tty_cwd: "/home/dictator-liberated".to_string(),
            vm_tty_env: BTreeMap::new(),
            active_vm_shared_dirs: Vec::new(),
            mounted_shared_dir_ids: Vec::new(),
            desktop_settings,
        }));

        let media_uploads = Arc::new(dictator_liberated_core::proxy::MediaUploadStore::new());
        let secret_request_waiters = Arc::new(Mutex::new(HashMap::new()));
        let mcp_dispatcher = Arc::new(
            GrammersHostMcpDispatcher {
                shared_config: Arc::clone(&shared_proxy_config),
                runtime: Arc::clone(&runtime),
                grammers: Arc::clone(&grammers),
                botfather: Arc::clone(&botfather),
                grammers_bridge: Arc::clone(&grammers_bridge),
                injection_guard: Arc::clone(&injection_guard),
                memory_store: Arc::clone(&memory_store),
                confirmation_lock: Arc::clone(&confirmation_lock),
                http_client: Arc::clone(&proxy_http_client),
                host_interface_ips: host_ips.clone(),
                shared_scrubber: Arc::clone(&shared_scrubber),
                emitter: emitter.clone(),
                journal: Arc::clone(&journal),
                media_uploads: Arc::clone(&media_uploads),
                secret_request_waiters: Arc::clone(&secret_request_waiters),
                observed_proxy_tools: Arc::new(std::sync::Mutex::new(HashMap::new())),
                sound_player: sound_player.clone(),
                host_scripts_media: None,
            }
            .with_host_scripts_media(platform.host_scripts_media()),
        );
        let mcp_dispatcher_trait: Arc<dyn dictator_liberated_core::proxy::HostMcpToolDispatcher> =
            mcp_dispatcher.clone();
        let precheck_hook_trait: Arc<dyn dictator_liberated_core::proxy::HostBuiltinPrecheckHook> =
            mcp_dispatcher.clone();
        let tool_observer_trait: Arc<dyn dictator_liberated_core::proxy::HostProxyToolObserver> =
            mcp_dispatcher;
        let host_proxy = Arc::new(
            HostHttpProxy::new(
                proxy_http_client,
                Arc::clone(&initial_scrubber),
                quota_tracker,
                host_ips,
            )
            .with_shared_config(Arc::clone(&shared_proxy_config))
            .with_mcp_dispatcher(mcp_dispatcher_trait)
            .with_builtin_precheck_hook(precheck_hook_trait)
            .with_tool_observer(tool_observer_trait)
            .with_secret_vault(platform.secret_vault(), PROVIDER_SECRET_SERVICE)
            .with_agent_profile_dir(roots.agent_profile_dir())
            .with_media_uploads(media_uploads),
        );
        {
            let cfg_snap = shared_proxy_config.read().await.clone();
            let policy_snap = runtime.lock().await.host_scripts_policy.clone();
            let mtproto_connected = matches!(
                grammers.auth_state().await,
                dictator_liberated_telegram::GrammersAuthState::Connected { .. }
            );
            let base_tools = effective_host_mcp_tools(&cfg_snap, mtproto_connected);
            host_proxy
                .set_mcp_tools(effective_host_mcp_tools_with_policy(
                    &base_tools,
                    &policy_snap,
                ))
                .await;
        }

        let roots = Arc::new(std::sync::RwLock::new(roots));

        let state = Self {
            platform,
            roots,
            persistence,
            journal,
            incidents,
            vm_mgr,
            storage_mgr,
            plugin_mgr,
            botfather,
            mtproto_driver,
            simulated_mtproto_driver,
            grammers,
            hybrid_telegram,
            grammers_bridge,
            injection_guard,
            memory_store,
            deep_memory,
            local_health,
            app_update,
            agent_update,
            confirmation_lock,
            sealer,
            dictation_api,
            emitter,
            shared_proxy_config,
            shared_scrubber,
            host_proxy,
            agent_link,
            live_grammers_driver,
            hermes_bridge,
            guest_executor,
            oauth_session: Arc::new(Mutex::new(None)),
            viewport_session: Arc::new(Mutex::new(None)),
            snapshot_generation: Arc::new(AtomicU64::new(0)),
            last_emitted_snapshot_hash: Arc::new(Mutex::new(None)),
            last_emitted_activity_line: Arc::new(Mutex::new(None)),
            mic_monitor: Arc::new(Mutex::new(None)),
            warm_mic_capture: Arc::new(Mutex::new(None)),
            last_mic_level: Arc::new(Mutex::new(None)),
            live_dictation: Arc::new(Mutex::new(None)),
            silenced_output: Arc::new(Mutex::new(None)),
            dictation_op_lock: Arc::new(Mutex::new(())),
            last_vault_save_error: Arc::new(std::sync::Mutex::new(None)),
            sealed_once: Arc::new(AtomicBool::new(false)),
            #[cfg(target_os = "linux")]
            global_shortcuts: Arc::new(
                dictator_liberated_platform_linux::global_shortcuts::LinuxGlobalShortcutManager::new(),
            ),
            #[cfg(target_os = "windows")]
            windows_shortcuts: Arc::new(
                dictator_liberated_platform_windows::global_shortcuts::WindowsGlobalShortcutManager::new(),
            ),
            plugin_install_cancel: Arc::new(AtomicBool::new(false)),
            plugin_install_task: Arc::new(Mutex::new(None)),
            active_plugin_bg_job: Arc::new(Mutex::new(None)),
            botfather_watcher_task: Arc::new(Mutex::new(None)),
            minimize_to_tray: minimize_to_tray_atomic,
            tray_host_available: tray_host_available_atomic,
            secret_request_waiters,
            sound_player,
            runtime,
        };
        let initial_cfg = state.runtime.lock().await.config.clone();
        state.sync_hermes_boot_config(&initial_cfg).await;
        if state.platform.platform_name() != "mock" {
            let state_bg = state.clone();
            let mut rev_rx = state.botfather.subscribe_state_changes();
            let watcher_handle = tokio::spawn(async move {
                while rev_rx.changed().await.is_ok() {
                    let _ = state_bg.emit_snapshot(None).await;
                }
            });
            *state.botfather_watcher_task.lock().await = Some(watcher_handle);

            // NORM-660: Defer blocking MTProto session restore off the startup critical path
            let state_mtproto = state.clone();
            tokio::spawn(async move {
                let _ = state_mtproto.grammers.restore_vaulted_session().await;
                let _ = state_mtproto.emit_snapshot(None).await;
            });

            // NORM-660: Defer heavy VM workspace doctor off the startup critical path
            let state_doctor = state.clone();
            let doctor_roots = state.roots();
            let doctor_disk_gb = initial_cfg.vm_disk_gb;
            tokio::spawn(async move {
                let logs = state_doctor
                    .vm_mgr
                    .doctor_workspace(&doctor_roots, doctor_disk_gb)
                    .await;
                if !logs.is_empty() {
                    let mut rt = state_doctor.runtime.lock().await;
                    rt.vm_console_lines.extend(logs);
                }
                let _ = state_doctor.emit_snapshot(None).await;
            });
        }
        state
    }

    pub fn should_minimize_to_tray_sync(&self) -> bool {
        self.minimize_to_tray.load(Ordering::Acquire)
            && self.tray_host_available.load(Ordering::Acquire)
    }

    pub fn set_tray_host_available(&self, available: bool) {
        self.tray_host_available.store(available, Ordering::Release);
    }

    pub async fn is_setup_complete(&self) -> bool {
        let vm_phase = self.vm_mgr.phase().await;
        let rt = self.runtime.lock().await;
        rt.config.paired && rt.config.provider_configured && vm_phase != VmPhase::NotProvisioned
    }

    pub async fn should_open_main_window_on_launch(&self, launched_at_login: bool) -> bool {
        let setup_complete = self.is_setup_complete().await;
        let tray_only = self.runtime.lock().await.config.tray_only;
        crate::windows::should_open_main_window_on_launch(
            setup_complete,
            tray_only,
            launched_at_login,
        )
    }

    pub async fn maybe_auto_start_vm_on_launch(&self) {
        let (auto_start_vm, paused) = {
            let rt = self.runtime.lock().await;
            (rt.config.auto_start_vm, rt.workspace_setup_paused)
        };
        if paused {
            return;
        }
        match self.vm_mgr.phase().await {
            VmPhase::Stopped => {
                if !auto_start_vm {
                    return;
                }
                let _ = self
                    .journal
                    .append(
                        "lifecycle",
                        "Auto-starting VM on Dictator launch (auto_start_vm=true)",
                    )
                    .await;
                let _ = self.start_vm_inner(false).await;
            }
            VmPhase::Ready => {
                let roots = self.roots();
                let _ = roots.ensure_agent_profile_files();
                if self.platform.platform_name() != "mock" {
                    self.hermes_bridge
                        .ensure_vsock_proxy_listener(&self.vm_mgr, Arc::clone(&self.host_proxy))
                        .await;
                }
                self.hermes_bridge
                    .sync_guest_agent_profile_mount(&roots, &self.guest_executor)
                    .await;
                let (current_shared_dirs, mounted_empty) = {
                    let rt = self.runtime.lock().await;
                    (
                        rt.config.vm_shared_dirs.clone(),
                        rt.mounted_shared_dir_ids.is_empty(),
                    )
                };
                if !current_shared_dirs.is_empty() && mounted_empty {
                    let mounted_ids = self
                        .hermes_bridge
                        .sync_guest_shared_folders(
                            &roots,
                            &self.guest_executor,
                            &current_shared_dirs,
                        )
                        .await;
                    {
                        let mut rt = self.runtime.lock().await;
                        rt.active_vm_shared_dirs = current_shared_dirs;
                        rt.mounted_shared_dir_ids = mounted_ids;
                    }
                    let _ = self.emit_snapshot(None).await;
                }
                self.drain_queued_plugin_installs_if_ready().await;
            }
            _ => {}
        }
    }

    pub async fn apply_startup_deep_link(
        &self,
        raw_uri: &str,
    ) -> Result<DeepLinkRouteAction, String> {
        let target = parse_deep_link(raw_uri)?;
        let action = route_for_deep_link(target);
        if action.start_pairing {
            let _ = self.start_bot_pairing_inner().await;
        }
        if action.start_vm {
            let phase = self.vm_mgr.phase().await;
            if phase == VmPhase::NotProvisioned {
                let _ = self.start_provisioning_inner(false).await;
            } else if phase == VmPhase::Stopped {
                let _ = self.start_vm_inner(false).await;
            }
        }
        if let Some(addon) = &action.install_addon {
            let _ = self.install_plugin_inner(addon.clone()).await;
        }
        self.open_settings_target_inner(action.section.clone(), action.subtab.clone(), None)
            .await?;
        Ok(action)
    }

    pub async fn graceful_shutdown(&self) {
        tracing::info!("Graceful shutdown initiated");
        let _ = self
            .journal
            .append("lifecycle", "Graceful shutdown initiated")
            .await;
        let _ = self.stop_warm_mic_capture().await;
        if let Some(cap) = self.mic_monitor.lock().await.take() {
            stop_active_capture(cap).await;
        }
        if let Some(cap) = self.live_dictation.lock().await.take() {
            stop_active_capture(cap).await;
        }
        self.restore_silenced_output_if_any().await;
        #[cfg(target_os = "linux")]
        {
            self.global_shortcuts.unbind_all().await;
        }
        #[cfg(target_os = "windows")]
        {
            self.windows_shortcuts.unbind_all().await;
        }
        if let Some(sess) = self.oauth_session.lock().await.take() {
            let _ = sess.listener.cancel().await;
            sess.task.abort();
        }
        self.stop_and_drain_active_plugin_task(true).await;
        if let Some(handle) = self.botfather_watcher_task.lock().await.take() {
            handle.abort();
        }
        self.hermes_bridge
            .stop_all(self.live_grammers_driver.as_ref())
            .await;
        let _ = self.hybrid_telegram.stop().await;
        if let Some(sess) = self.viewport_session.lock().await.take() {
            let _ = sess.close().await;
        }
        let roots = self.roots();
        let _ = self
            .vm_mgr
            .stop_vm(&roots, Duration::from_secs(7))
            .await;
        tracing::info!("Graceful shutdown completed");
    }

    pub(crate) async fn inbound_pipeline(&self) -> InboundTurnPipeline {
        InboundTurnPipeline {
            runtime: Arc::clone(&self.runtime),
            shared_config: Arc::clone(&self.shared_proxy_config),
            roots: Arc::clone(&self.roots),
            guest_executor: Arc::clone(&self.guest_executor),
            vm_mgr: Arc::clone(&self.vm_mgr),
            agent_link: Arc::clone(&self.agent_link),
            hermes_bridge: Arc::clone(&self.hermes_bridge),
            host_proxy: Arc::clone(&self.host_proxy),
            botfather: Arc::clone(&self.botfather),
            grammers: Arc::clone(&self.grammers),
            grammers_bridge: Arc::clone(&self.grammers_bridge),
            emitter: self.emitter.clone(),
            injection_guard: Arc::clone(&self.injection_guard),
            memory_store: Arc::clone(&self.memory_store),
            journal: Arc::clone(&self.journal),
            shared_scrubber: Arc::clone(&self.shared_scrubber),
        }
    }

    pub async fn start_telegram_agent_loops(&self) {
        let pipeline = self.inbound_pipeline().await;
        pipeline.ensure_botfather_loop().await;
        if matches!(
            self.grammers.auth_state().await,
            dictator_liberated_telegram::GrammersAuthState::Connected { .. }
        ) {
            pipeline
                .ensure_grammers_incoming_loop(self.live_grammers_driver.as_ref())
                .await;
        }
    }

    pub async fn start_live_grammers_incoming_loop(&self) {
        self.inbound_pipeline()
            .await
            .ensure_grammers_incoming_loop(self.live_grammers_driver.as_ref())
            .await;
    }

    pub async fn stop_live_grammers_incoming_loop(&self) {
        self.hermes_bridge
            .stop_grammers_incoming_loop(self.live_grammers_driver.as_ref())
            .await;
    }

    async fn sync_grammers_policy_from_states(
        grammers: &GrammersTransport,
        policy: &TelegramPolicy,
    ) {
        let policy_clone = policy.clone();
        grammers
            .update_policy(|cfg| {
                cfg.enabled = policy_clone.enabled;
                cfg.full_access = policy_clone.full_access;
                cfg.max_messages_per_read =
                    policy_clone.max_messages_per_read.clamp(1, 100) as usize;
                cfg.blocked_chats = policy_clone.blocked_chats.into_iter().collect();
                for (action, decision) in policy_clone.per_action_rules {
                    cfg.per_action_rules.insert(
                        action,
                        match decision {
                            RuleDecision::Allow => GrammersRuleDecision::Allow,
                            RuleDecision::Confirm => GrammersRuleDecision::Confirm,
                            RuleDecision::Deny => GrammersRuleDecision::Deny,
                        },
                    );
                }
                cfg.per_action_rules.insert(
                    "read_saved_messages".to_string(),
                    match policy_clone.saved_messages_rule {
                        RuleDecision::Allow => GrammersRuleDecision::Allow,
                        RuleDecision::Confirm => GrammersRuleDecision::Confirm,
                        RuleDecision::Deny => GrammersRuleDecision::Deny,
                    },
                );
            })
            .await;
    }

    pub async fn current_config(&self) -> HarnessConfig {
        self.runtime.lock().await.config.clone()
    }

    pub(crate) async fn refresh_journal_scrubber(&self) {
        let (provider_ids, secret_names) = {
            let rt = self.runtime.lock().await;
            let mut pids: Vec<String> = rt.connected_providers.keys().cloned().collect();
            for ep in &rt.config.custom_endpoints {
                if !pids.contains(&ep.id) {
                    pids.push(ep.id.clone());
                }
            }
            if !pids.contains(&rt.config.provider_id) {
                pids.push(rt.config.provider_id.clone());
            }
            let snames: Vec<String> = rt.stored_secrets.keys().cloned().collect();
            (pids, snames)
        };
        let roots = self.roots();
        let scrubber = build_secret_scrubber_from_parts(
            &self.platform,
            &roots,
            &self.botfather,
            &self.grammers,
            &provider_ids,
            &secret_names,
        )
        .await;
        self.journal.set_scrubber(Arc::clone(&scrubber)).await;
        self.memory_store.set_scrubber(Arc::clone(&scrubber)).await;
        *self.shared_scrubber.write().await = scrubber;
    }

    pub(crate) async fn refresh_active_mcp_tools(&self) {
        let cfg = self.shared_proxy_config.read().await.clone();
        let policy = self.runtime.lock().await.host_scripts_policy.clone();
        let mtproto_connected = matches!(
            self.grammers.auth_state().await,
            dictator_liberated_telegram::GrammersAuthState::Connected { .. }
        );
        let base_tools = effective_host_mcp_tools(&cfg, mtproto_connected);
        self.host_proxy
            .set_mcp_tools(effective_host_mcp_tools_with_policy(&base_tools, &policy))
            .await;
    }

    pub(crate) async fn sync_hermes_boot_config(&self, cfg: &HarnessConfig) {
        let bearer_token = self.hermes_bridge.effective_bearer(&self.agent_link).await;
        let provider = if cfg.provider_id.trim().is_empty() {
            "openrouter".to_string()
        } else {
            cfg.provider_id.trim().to_string()
        };
        let fast_route = cfg
            .fast_lane_model
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or("fast")
            .to_string();
        let deep_route = if cfg.primary_model.trim().is_empty() {
            "default".to_string()
        } else {
            cfg.primary_model.trim().to_string()
        };
        let ctx_len = self
            .runtime
            .try_lock()
            .ok()
            .map(|rt| {
                crate::commands_hermes_chat::resolve_model_context_window(
                    &rt.discovered_models,
                    &provider,
                    &cfg.primary_model,
                )
            })
            .unwrap_or_else(|| {
                dictator_liberated_core::llm::infer_model_context_window(&cfg.primary_model)
            })
            .clamp(8_192, 1_050_000);
        self.host_proxy
            .set_hermes_boot_config(HermesBootSyncPayload {
                bearer_token,
                provider,
                fast_route,
                deep_route,
                manual_approval: !cfg.vm_auto_approve,
                auto_compact_tokens: cfg.auto_compact_tokens,
                context_length: Some(ctx_len),
            })
            .await;
    }

    async fn save_json_atomic_if_changed<T: serde::Serialize>(
        &self,
        path: &std::path::Path,
        value: &T,
    ) -> Result<bool, String> {
        let desired = dictator_liberated_core::config::canonical_sorted_pretty_json(value)
            .map_err(|e| e.to_string())?;
        if let Ok(existing) = tokio::fs::read(path).await {
            if existing == desired.as_bytes() {
                return Ok(false);
            }
        }
        self.persistence
            .save_json_atomic(path, value)
            .await
            .map_err(|e| e.to_string())?;
        Ok(true)
    }

    pub(crate) async fn persist_config_and_seal(&self, rt: &RuntimeState) {
        let roots = self.roots();
        *self.shared_proxy_config.write().await = rt.config.clone();
        self.sync_hermes_boot_config(&rt.config).await;
        let mut first_err: Option<String> = None;
        let mut sealed_inputs_changed = false;

        match self
            .save_json_atomic_if_changed(&roots.config_path(), &rt.config)
            .await
        {
            Ok(changed) => sealed_inputs_changed |= changed,
            Err(err) => {
                first_err.get_or_insert_with(|| format!("config save failed: {err}"));
            }
        }
        match self
            .save_json_atomic_if_changed(&roots.telegram_policy_path(), &rt.telegram_policy)
            .await
        {
            Ok(changed) => sealed_inputs_changed |= changed,
            Err(err) => {
                first_err.get_or_insert_with(|| format!("telegram policy save failed: {err}"));
            }
        }
        match self
            .save_json_atomic_if_changed(&roots.host_scripts_policy_path(), &rt.host_scripts_policy)
            .await
        {
            Ok(changed) => sealed_inputs_changed |= changed,
            Err(err) => {
                first_err.get_or_insert_with(|| format!("host scripts policy save failed: {err}"));
            }
        }
        if let Err(err) = self
            .save_json_atomic_if_changed(&roots.dictation_config_path(), &rt.dictation_config)
            .await
        {
            first_err.get_or_insert_with(|| format!("dictation config save failed: {err}"));
        }

        if sealed_inputs_changed || !self.sealed_once.load(Ordering::Relaxed) {
            let sealed = SealedPolicySnapshot::from_states(
                &rt.config,
                &rt.telegram_policy,
                &rt.host_scripts_policy,
            );
            match self.sealer.seal_policies(&roots, &sealed).await {
                Ok(()) => {
                    self.sealed_once.store(true, Ordering::Relaxed);
                }
                Err(err) => {
                    first_err.get_or_insert_with(|| format!("policy vault seal failed: {err}"));
                }
            }
        }
        if let Ok(mut guard) = self.last_vault_save_error.lock() {
            *guard = first_err;
        }
    }

    async fn collect_real_vm_stats_parts(
        &self,
        phase: VmPhase,
        vm_cpus: u32,
        vm_ram_mb: u64,
        vm_disk_gb: u32,
        fallback_uptime_secs: u64,
    ) -> VmStatsPayload {
        let roots = self.roots();
        let telemetry = self
            .platform
            .network_telemetry()
            .collect_host_telemetry(Some(&roots.vm_storage_root))
            .await
            .ok();
        let cpu_cores = telemetry
            .as_ref()
            .map_or(vm_cpus, |t| vm_cpus.min(t.logical_cpus.max(1)));

        let disk_bytes = Self::measure_vm_disk_bytes(&roots).await;
        let disk_used_gb = (disk_bytes as f64 / (1024.0 * 1024.0 * 1024.0)) as f32;
        let disk_usage_pct = if vm_disk_gb == 0 {
            0
        } else {
            ((disk_used_gb / (vm_disk_gb as f32)) * 100.0)
                .round()
                .clamp(0.0, 100.0) as u8
        };

        let (proc_ram_mb, proc_cpu_pct, proc_uptime_secs) = if phase == VmPhase::Ready {
            let roots_for_proc = roots.clone();
            tokio::task::spawn_blocking(move || Self::inspect_host_qemu_proc(&roots_for_proc))
                .await
                .ok()
                .flatten()
                .unwrap_or((0, 0.0, fallback_uptime_secs))
        } else {
            (0, 0.0, 0)
        };

        VmStatsPayload {
            phase,
            cpu_load_pct: proc_cpu_pct,
            cpu_cores,
            ram_used_mb: proc_ram_mb,
            ram_total_mb: vm_ram_mb,
            swap_used_mb: 0,
            swap_total_mb: 0,
            disk_used_gb,
            disk_total_gb: vm_disk_gb,
            disk_usage_pct,
            uptime_secs: proc_uptime_secs,
            processes: Vec::new(),
            system_services_count: 0,
            error: None,
        }
    }

    async fn measure_vm_disk_bytes(roots: &StorageRoots) -> u64 {
        let candidate = if tokio::fs::try_exists(&roots.working_disk_path())
            .await
            .unwrap_or(false)
        {
            roots.working_disk_path()
        } else if tokio::fs::try_exists(&roots.base_disk_path())
            .await
            .unwrap_or(false)
        {
            roots.base_disk_path()
        } else {
            return 0;
        };

        let Ok(meta) = tokio::fs::metadata(&candidate).await else {
            return 0;
        };
        #[cfg(unix)]
        {
            use std::os::unix::fs::MetadataExt;
            let allocated = meta.blocks().saturating_mul(512);
            if allocated > 0 {
                return allocated;
            }
        }
        meta.len()
    }

    fn inspect_host_qemu_proc(roots: &StorageRoots) -> Option<(u64, f32, u64)> {
        #[cfg(target_os = "linux")]
        {
            let needle = roots.vm_dir().display().to_string();
            let entries = std::fs::read_dir("/proc").ok()?;
            for entry in entries.flatten() {
                let name = entry.file_name();
                let pid_str = name.to_string_lossy();
                if !pid_str.bytes().all(|b| b.is_ascii_digit()) {
                    continue;
                }
                let Ok(cmdline_bytes) = std::fs::read(entry.path().join("cmdline")) else {
                    continue;
                };
                let cmdline = String::from_utf8_lossy(&cmdline_bytes).replace('\0', " ");
                if !cmdline.contains("qemu-system") || !cmdline.contains(&needle) {
                    continue;
                }
                let Ok(status) = std::fs::read_to_string(entry.path().join("status")) else {
                    continue;
                };
                let rss_kb: u64 = status
                    .lines()
                    .find(|l| l.starts_with("VmRSS:"))
                    .and_then(|l| l.split_whitespace().nth(1))
                    .and_then(|s| s.parse().ok())
                    .unwrap_or(0);
                let rss_mb = rss_kb / 1024;

                let uptime_secs = (|| -> Option<u64> {
                    let stat = std::fs::read_to_string(entry.path().join("stat")).ok()?;
                    let rparen = stat.rfind(')')?;
                    let after = stat[rparen + 2..].split_whitespace().collect::<Vec<_>>();
                    let start_ticks: u64 = after.get(19)?.parse().ok()?;
                    const CLK_TCK: u64 = 100;
                    let proc_uptime = std::fs::read_to_string("/proc/uptime").ok()?;
                    let sys_up_secs: f64 = proc_uptime.split_whitespace().next()?.parse().ok()?;
                    let start_secs = start_ticks / CLK_TCK;
                    Some((sys_up_secs as u64).saturating_sub(start_secs))
                })()
                .unwrap_or(0);

                return Some((rss_mb, 0.0, uptime_secs));
            }
            None
        }
        #[cfg(not(target_os = "linux"))]
        {
            let _ = roots;
            None
        }
    }

    pub async fn snapshot_inner(&self) -> AppSnapshot {
        let roots = self.roots();
        let vm_phase = self.vm_mgr.phase().await;
        let bot_status_raw = self.botfather.status().await;
        let mtproto = self.get_mtproto_account_status_inner().await;
        let token_present = self.botfather.load_validated_token().await.is_ok();
        let incidents = self.incidents.list().await.unwrap_or_default();
        let memory_items = self.memory_store.list().await.unwrap_or_default();
        let memories_count = memory_items.len();
        let deep_paused = self.deep_memory.is_paused().await;
        let clear_generation = self.deep_memory.current_clear_generation();
        let app_update_state = self.app_update.state().await;
        let discovered_release = self.app_update.discovered_release().await;
        let download_progress_percent = self.app_update.download_progress_percent().await;
        let update_last_error = self.app_update.last_error().await;
        let pre_reset_copies = self
            .storage_mgr
            .list_prereset_copies(&roots)
            .await
            .unwrap_or_default();
        let ws_bridge_url = self
            .viewport_session
            .lock()
            .await
            .as_ref()
            .and_then(|s| s.ws_bridge_url());
        let activity_lines = self
            .tail_activity_log_inner(Some(80), None, None)
            .await
            .unwrap_or_default();

        let mic_perm = self
            .platform
            .permissions_viewport()
            .check_permission(OsPermissionKind::Microphone)
            .await
            .unwrap_or(PermissionGrantState::NotDetermined);
        let acc_perm = self
            .platform
            .permissions_viewport()
            .check_permission(OsPermissionKind::Accessibility)
            .await
            .unwrap_or(PermissionGrantState::NotDetermined);
        let speech_perm = self
            .platform
            .permissions_viewport()
            .check_permission(OsPermissionKind::SpeechRecognition)
            .await
            .unwrap_or(PermissionGrantState::NotDetermined);

        let (vm_cpus, vm_ram_mb, vm_disk_gb, fallback_uptime, need_console_tail) = {
            let rt = self.runtime.lock().await;
            (
                rt.config.vm_cpus,
                rt.config.vm_ram_mb,
                rt.config.vm_disk_gb,
                rt.vm_uptime_secs,
                rt.vm_console_lines.is_empty(),
            )
        };
        let vm_stats = self
            .collect_real_vm_stats_parts(vm_phase, vm_cpus, vm_ram_mb, vm_disk_gb, fallback_uptime)
            .await;

        let fallback_console_tail = if need_console_tail {
            let mut lines_out = Vec::new();
            if let Some(raw_console) =
                read_file_tail_utf8(roots.console_log_path(), 32 * 1024).await
            {
                let tail: Vec<String> = raw_console
                    .lines()
                    .map(dictator_liberated_core::vm::strip_ansi_escapes)
                    .filter(|l| !l.trim().is_empty())
                    .rev()
                    .take(120)
                    .collect::<Vec<_>>()
                    .into_iter()
                    .rev()
                    .collect();
                lines_out.extend(tail);
            }
            if let Some(raw_err) =
                read_file_tail_utf8(roots.vm_dir().join("qemu-stderr.log"), 16 * 1024).await
            {
                let err_lines: Vec<String> = raw_err
                    .lines()
                    .map(str::trim)
                    .filter(|l| !l.is_empty())
                    .map(|l| format!("[qemu] {l}"))
                    .collect();
                lines_out.extend(err_lines);
            }
            lines_out
        } else {
            Vec::new()
        };

        let mut paired_transitioned = false;
        let mut rt = self.runtime.lock().await;
        rt.poller.vm_phase = vm_phase;

        // Sync BotFather pairing completion back into persisted config
        let now = Utc::now();
        if bot_status_raw.paired_owner_chat_id.is_some() && !rt.config.paired {
            rt.config.paired = true;
            paired_transitioned = true;
            rt.active_pairing_code = None;
            rt.active_pairing_expires_at = None;
            if rt.config.pairing_seal.is_empty() {
                let mut cfg_clone = rt.config.clone();
                if self
                    .sealer
                    .approve_pairing(&roots.vault_service, &mut cfg_clone)
                    .await
                    .is_ok()
                {
                    rt.config.pairing_seal = cfg_clone.pairing_seal;
                }
            }
            self.persist_config_and_seal(&rt).await;
        }
        rt.poller.bot_paired = rt.config.paired || bot_status_raw.paired_owner_chat_id.is_some();

        let (active_pairing_code, pairing_expires_in_secs) = if rt.config.paired {
            rt.active_pairing_code = None;
            rt.active_pairing_expires_at = None;
            (None, None)
        } else if let (Some(code), Some(exp)) =
            (rt.active_pairing_code.clone(), rt.active_pairing_expires_at)
        {
            if now < exp {
                let rem = (exp - now).num_seconds().max(0) as u64;
                (Some(code), Some(rem))
            } else {
                rt.active_pairing_code = None;
                rt.active_pairing_expires_at = None;
                (None, None)
            }
        } else {
            (None, None)
        };

        let setup_complete = rt.config.paired
            && rt.config.provider_configured
            && vm_phase != VmPhase::NotProvisioned;
        let oobe = OobeStatusSnapshot {
            show_on_launch: rt.oobe_reopened
                || (!rt.config.oobe_completed && !rt.config.oobe_skipped && !setup_complete),
            completed: rt.config.oobe_completed,
            skipped: rt.config.oobe_skipped,
        };

        let unresolved_incidents = incidents.iter().filter(|i| !i.resolved).count();
        let app_update_ready = matches!(app_update_state, AppUpdateState::Ready { .. });

        let attention_input = TrayAttentionInput {
            pending_secret_requests: rt.pending_secret_requests.len(),
            bot_enabled: rt.telegram_policy.enabled,
            bot_token_present: token_present,
            bot_paired: rt.config.paired,
            bot_polling_phase: bot_status_raw.phase,
            bot_conflict_409_count_3h: bot_status_raw.conflict_409_count_3h,
            bot_last_error: bot_status_raw.last_error.clone(),
            provider_configured: rt.config.provider_configured,
            vm_phase,
            unresolved_incidents,
        };

        let tray = resolve_tray_presentation(
            rt.hud_sm.snapshot().phase,
            vm_phase,
            app_update_ready,
            rt.reduce_motion,
            &attention_input,
        );

        let masked_token = if token_present {
            Some("••••••:••••••••••••••••••••••••••••••".into())
        } else {
            None
        };

        let pairing_seal_opt =
            (!rt.config.pairing_seal.is_empty()).then(|| rt.config.pairing_seal.clone());

        let bot_avatar_data_url = self.botfather.bot_avatar_data_url().await;
        let can_read_all_group_messages = self.botfather.can_read_all_group_messages().await;
        let bot_status = BotStatusSnapshot {
            transport_kind: if mtproto.hybrid_mode_active {
                TelegramTransportKind::HybridBotFatherAndGrammers
            } else {
                TelegramTransportKind::BotFatherV1
            },
            v2_ipc_supported: false,
            v2_ipc_reason: "BotFather transport active".into(),
            enabled: rt.telegram_policy.enabled,
            token_present,
            masked_token,
            paired: rt.config.paired || bot_status_raw.paired_owner_chat_id.is_some(),
            pairing_state: if rt.config.paired {
                PairingState::Paired
            } else {
                PairingState::Unpaired
            },
            paired_owner_chat_id: bot_status_raw.paired_owner_chat_id,
            bot_username: bot_status_raw.bot_username,
            bot_avatar_data_url,
            can_read_all_group_messages,
            polling_phase: bot_status_raw.phase,
            active_pairing_code,
            pairing_expires_in_secs,
            pairing_seal: pairing_seal_opt,
            conflict_409_count_3h: bot_status_raw.conflict_409_count_3h,
            last_error: bot_status_raw.last_error,
        };

        let mut providers: Vec<ProviderAccountInfo> =
            rt.connected_providers.values().cloned().collect();
        providers.sort_by(|a, b| {
            b.active
                .cmp(&a.active)
                .then(b.connected.cmp(&a.connected))
                .then((b.id == "normahub").cmp(&(a.id == "normahub")))
                .then(a.display_name.cmp(&b.display_name))
        });

        let available_models = rt
            .discovered_models
            .get(&rt.config.provider_id)
            .cloned()
            .unwrap_or_default();
        let models_config = ModelConfigSnapshot {
            primary_model: rt.config.primary_model.clone(),
            fast_lane_model: rt.config.fast_lane_model.clone(),
            design_model: rt.config.design_model.clone(),
            auto_speed_routing: rt.config.auto_speed_routing,
            reasoning_effort: rt.config.reasoning_effort,
            verbosity: rt.config.verbosity,
            service_tier: rt.config.service_tier,
            chatgpt_ws_enabled: rt.config.chatgpt_ws_enabled,
            daily_request_limit: rt.config.daily_request_limit,
            auto_compact_tokens: rt.config.auto_compact_tokens,
            max_output_tokens: rt.config.max_output_tokens,
            vm_internet: rt.config.vm_internet,
            vm_auto_approve: rt.config.vm_auto_approve,
            background_report_review: rt.config.background_report_review,
            available_models,
            models_fetch_error: rt.models_fetch_error.clone(),
            oauth_pending: rt.oauth_pending_state.is_some(),
            oauth_url: rt.oauth_pending_url.clone(),
            last_probe_result: rt.last_probe_result.clone(),
        };

        let telegram_policy_snap = TelegramPermissionsSnapshot {
            policy: rt.telegram_policy.clone(),
            tampered_notice: rt.tampered_policy_notice.clone(),
            immutable_blocks: vec!["Secret Chats".into(), "777000 (Service Account)".into()],
        };

        let tg_log_len = rt.telegram_activity_log.len();
        let telegram_activity_log = if tg_log_len > 60 {
            rt.telegram_activity_log[tg_log_len - 60..].to_vec()
        } else {
            rt.telegram_activity_log.clone()
        };

        let vault_save_error = self
            .last_vault_save_error
            .lock()
            .ok()
            .and_then(|g| g.clone());
        let host_desktop = HostDesktopPermissionsSnapshot {
            scripts_enabled: rt.host_scripts_policy.enabled,
            accessibility_granted: acc_perm == PermissionGrantState::Granted,
            script_rules: rt.host_scripts_policy.rules.clone(),
            remembered_answers: rt.remembered_answers.clone(),
            contacts_supported: false,
            calendars_supported: false,
            notes_supported: self.platform.notes_adapter().is_some(),
            reminders_supported: self.platform.reminders_adapter().is_some(),
            ide_bridge_supported: self.platform.host_ide_bridge().is_some(),
            vault_save_error,
        };

        let stored_secrets: Vec<StoredSecretMeta> = rt.stored_secrets.values().cloned().collect();

        let vm_plugins = builtin_vm_plugins()
            .into_iter()
            .map(|p| {
                let installed = rt.installed_vm_plugins.iter().any(|s| s == p.slug);
                let (failure_attempts, last_error) = if installed {
                    (0, None)
                } else {
                    rt.plugin_install_errors
                        .get(p.slug)
                        .map(|(count, err)| (*count, err.clone()))
                        .unwrap_or((0, None))
                };
                VmPluginItemSnapshot {
                    installed,
                    slug: p.slug.into(),
                    title: p.title.into(),
                    is_default: p.is_default,
                    required: p.is_default,
                    estimated_mb: p.estimated_mb,
                    installing_stage: rt
                        .installing_plugin
                        .as_ref()
                        .filter(|(slug, _)| slug == p.slug)
                        .map(|(_, st)| *st)
                        .or_else(|| {
                            (!installed
                                && rt.queued_plugin_installs.iter().any(|s| s == p.slug))
                            .then_some(InstallStage::Waiting)
                        }),
                    last_error,
                    failure_attempts,
                }
            })
            .collect();
        let mcp_servers = rt
            .config
            .custom_mcp_servers
            .iter()
            .map(|s| McpServerSnapshot {
                id: s.id.clone(),
                command: s.command.clone(),
                args: s.args.clone(),
                declared_secrets: s.declared_secrets.clone(),
                transport: s.effective_transport().to_string(),
                url: s.url.clone(),
                has_auth_token: s.has_auth_token,
                env_keys: s.env_keys.clone(),
                header_keys: s.headers.keys().cloned().collect(),
                tool_rules: rt.mcp_tool_rules.get(&s.id).cloned().unwrap_or_default(),
            })
            .collect();
        let plugins = PluginsSnapshot {
            vm_plugins,
            mcp_servers,
            presets: MCP_PRESETS.iter().map(|p| p.id.to_string()).collect(),
            curated_connectors: CURATED_REMOTE_CONNECTORS
                .iter()
                .map(|c| c.id.to_string())
                .collect(),
            ai_addons_v2_note: String::new(),
        };

        let memory = MemorySnapshot {
            deep_memory_enabled: rt.deep_memory_enabled,
            deep_memory_paused: deep_paused,
            learn_from_usage: rt.learn_from_usage,
            usage_events_30d: rt.usage_events_30d,
            last_reflection_iso: rt.last_reflection_iso.clone(),
            items: memory_items,
            clear_generation,
        };

        let dictation = DictationSnapshot {
            config: rt.dictation_config.clone(),
            hud: rt.hud_sm.snapshot().clone(),
            mic_permission: mic_perm,
            accessibility_permission: acc_perm,
            speech_permission: speech_perm,
            recording_shortcut: rt.recording_shortcut,
            downloaded_whisper_models: rt.downloaded_whisper_models.clone(),
            active_whisper_model: rt.active_whisper_model.clone(),
        };

        let update_status = UpdateStatusSnapshot {
            app_version: rt.config.app_version.clone(),
            build_number: rt.config.build_number,
            app_update_state,
            auto_install_app_updates: rt.config.auto_install_app_updates,
            agent_installed_version: rt.config.installed_agent_version.clone(),
            agent_available_version: rt.agent_available_version.clone(),
            auto_agent_update: rt.config.auto_agent_update,
            last_checked_iso: rt.last_update_check_iso.clone(),
            host_os_label: detect_host_os_label(),
            git_commit: option_env!("DICTATOR_GIT_COMMIT")
                .unwrap_or("dev")
                .to_string(),
            build_date: option_env!("DICTATOR_BUILD_DATE")
                .unwrap_or("")
                .to_string(),
            download_progress_percent,
            available_version: discovered_release.as_ref().map(|r| r.version.clone()),
            release_notes: discovered_release.as_ref().map(|r| r.release_notes.clone()),
            release_url: discovered_release.as_ref().map(|r| r.release_url.clone()),
            install_strategy: Some(
                discovered_release
                    .as_ref()
                    .map(|r| r.strategy)
                    .unwrap_or_else(detect_install_strategy)
                    .as_str()
                    .to_string(),
            ),
            asset_name: discovered_release
                .as_ref()
                .and_then(|r| r.asset_name.clone()),
            last_error: update_last_error,
        };

        let host_free_bytes = self
            .platform
            .fs_inspector()
            .inspect_volume(&roots.vm_storage_root)
            .await
            .map(|v| v.free_bytes)
            .unwrap_or(0);
        let desktop_addon_installed = rt.installed_vm_plugins.iter().any(|s| s == "desktop");
        let workspace_setup_paused = rt.workspace_setup_paused;
        let workspace_paused_stage = rt.workspace_paused_stage.clone();
        let latest_prov = if vm_phase == VmPhase::Provisioning || workspace_setup_paused {
            if let Some(step) = self.vm_mgr.latest_provisioning_progress().await {
                Some(VmProvisioningProgressPayload {
                    phase: vm_phase,
                    step: step.step,
                    fraction: step.fraction,
                    eta_secs: if workspace_setup_paused {
                        None
                    } else {
                        Some(step.step.expected_secs())
                    },
                    ema_bytes_per_sec: if workspace_setup_paused {
                        0.0
                    } else {
                        step.ema_bytes_per_sec
                    },
                    golden_mode: step.golden_mode,
                    message: if workspace_setup_paused {
                        "Workspace setup paused (progress saved)".into()
                    } else {
                        step.message
                    },
                    paused: workspace_setup_paused,
                    paused_stage: workspace_paused_stage,
                })
            } else if workspace_setup_paused {
                Some(VmProvisioningProgressPayload {
                    phase: vm_phase,
                    step: dictator_liberated_core::vm::ProvisioningStep::Download,
                    fraction: 0.0,
                    eta_secs: None,
                    ema_bytes_per_sec: 0.0,
                    golden_mode: false,
                    message: "Workspace setup paused (progress saved)".into(),
                    paused: true,
                    paused_stage: workspace_paused_stage,
                })
            } else {
                None
            }
        } else {
            None
        };

        let vm_console_lines = if rt.vm_console_lines.is_empty() {
            fallback_console_tail
        } else {
            rt.vm_console_lines.clone()
        };
        let vm_boot_label = rt.vm_boot_label.clone();
        let vm_boot_percent = rt.vm_boot_percent;
        let last_provisioning_error = if vm_phase == VmPhase::Ready {
            None
        } else {
            rt.last_provisioning_error.clone()
        };

        let snap = AppSnapshot {
            vm_phase,
            setup_complete,
            oobe,
            pairing_state: if rt.config.paired {
                PairingState::Paired
            } else {
                PairingState::Unpaired
            },
            bot_status,
            mtproto,
            active_provider: rt.config.provider_id.clone(),
            active_model: rt.config.primary_model.clone(),
            provider_configured: rt.config.provider_configured,
            providers,
            models_config,
            latest_eval: rt.eval_history.last().cloned(),
            daily_requests_used: rt.daily_requests_used,
            daily_request_limit: rt.config.daily_request_limit,
            incidents,
            pending_secret_requests: rt.pending_secret_requests.clone(),
            pending_confirmations: rt.pending_confirmations.clone(),
            stored_secrets,
            telegram_policy: telegram_policy_snap,
            telegram_activity_log,
            host_desktop,
            plugins,
            memory,
            dictation,
            presence: PresencePrefsSnapshot {
                launch_at_login: rt.config.launch_at_login,
                keep_awake: rt.config.keep_awake,
                tray_only: rt.config.tray_only,
                auto_start_vm: rt.config.auto_start_vm,
            },
            reduce_motion: rt.reduce_motion,
            motion_preference: rt.motion_preference.clone(),
            locale: rt.locale.clone(),
            theme: rt.theme.clone(),
            dark_mode: rt.dark_mode,
            tray: tray.clone(),
            plugins_count: rt.installed_vm_plugins.len() + rt.config.custom_mcp_servers.len(),
            memories_count,
            dictation_enabled: rt.dictation_config.enabled,
            dictation_onboarding_completed: rt.dictation_config.onboarding.completed,
            vm_resources: {
                let vm_running = matches!(vm_phase, VmPhase::Ready);
                let mut any_pending_restart = false;
                let shared_folders: Vec<VmSharedFolderDto> = rt
                    .config
                    .vm_shared_dirs
                    .iter()
                    .map(|folder| {
                        let active_match = rt.active_vm_shared_dirs.iter().find(|a| {
                            a.id == folder.id
                                && a.name == folder.name
                                && a.host_path == folder.host_path
                                && a.read_only == folder.read_only
                        });
                        let mounted =
                            vm_running && rt.mounted_shared_dir_ids.iter().any(|id| id == &folder.id);
                        let pending_restart = vm_running && (active_match.is_none() || !mounted);
                        if pending_restart {
                            any_pending_restart = true;
                        }
                        VmSharedFolderDto {
                            id: folder.id.clone(),
                            name: folder.name.clone(),
                            host_path: folder.host_path.display().to_string(),
                            guest_path: format!("/home/dictator-liberated/shared/{}", folder.name),
                            read_only: folder.read_only,
                            mounted,
                            pending_restart,
                        }
                    })
                    .collect();
                if vm_running && rt.active_vm_shared_dirs.len() != rt.config.vm_shared_dirs.len() {
                    any_pending_restart = true;
                }
                VmResourcesSnapshot {
                    cpus: rt.config.vm_cpus,
                    ram_mb: rt.config.vm_ram_mb,
                    disk_gb: rt.config.vm_disk_gb,
                    external_storage_path: rt
                        .config
                        .external_storage_path
                        .as_ref()
                        .map(|p| p.display().to_string()),
                    storage_path: roots.vm_storage_root.display().to_string(),
                    pre_reset_copies: pre_reset_copies.clone(),
                    shared_folders,
                    shared_folders_pending_restart: any_pending_restart,
                    host_free_bytes,
                }
            },
            vm_stats,
            provisioning: latest_prov,
            last_provisioning_error,
            workspace_setup_paused,
            vm_boot_label,
            vm_boot_percent,
            vm_console_lines,
            activity_lines,
            pre_reset_copies,
            desktop_viewport: DesktopViewportSnapshot {
                desktop_addon_installed,
                takeover_active: rt.takeover_active,
                detached_open: rt.detached_open,
                ws_bridge_url,
                release_chord: "Ctrl+Alt".into(),
            },
            updates: update_status.clone(),
            update_status,
            current_section: rt.active_section.clone(),
            current_subtab: rt.active_subtab.clone(),
            active_screen: Some(rt.active_section.clone()),
            active_subtab: rt.active_subtab.clone(),
            navigation_history: rt.nav_history.entries().iter().cloned().collect(),
            poller: rt.poller.evaluate_timers(),
            setup_lab_scenario: rt.setup_lab_scenario.clone(),
            desktop_settings: rt.desktop_settings.clone(),
        };
        drop(rt);
        if paired_transitioned {
            self.refresh_active_mcp_tools().await;
        }
        snap
    }

    pub async fn complete_oobe_inner(&self) -> Result<AppSnapshot, String> {
        let (cfg, sealed) = {
            let mut rt = self.runtime.lock().await;
            rt.config.oobe_completed = true;
            rt.config.oobe_skipped = false;
            rt.oobe_reopened = false;
            self.snapshot_generation.fetch_add(1, Ordering::SeqCst);
            let cfg = rt.config.clone();
            let sealed = SealedPolicySnapshot::from_states(
                &rt.config,
                &rt.telegram_policy,
                &rt.host_scripts_policy,
            );
            (cfg, sealed)
        };
        let roots = self.roots();
        let _ = self
            .save_json_atomic_if_changed(&roots.config_path(), &cfg)
            .await;
        *self.shared_proxy_config.write().await = cfg.clone();
        if self.platform.platform_name() == "mock" {
            let _ = self.sealer.seal_policies(&roots, &sealed).await;
            self.sync_hermes_boot_config(&cfg).await;
        } else {
            let state_bg = self.clone();
            tokio::spawn(async move {
                let _ = state_bg.sealer.seal_policies(&roots, &sealed).await;
                state_bg.sync_hermes_boot_config(&cfg).await;
            });
        }
        Ok(self.emit_snapshot(None).await)
    }

    pub async fn skip_oobe_inner(&self) -> Result<AppSnapshot, String> {
        let (cfg, sealed) = {
            let mut rt = self.runtime.lock().await;
            rt.config.oobe_skipped = true;
            rt.oobe_reopened = false;
            self.snapshot_generation.fetch_add(1, Ordering::SeqCst);
            let cfg = rt.config.clone();
            let sealed = SealedPolicySnapshot::from_states(
                &rt.config,
                &rt.telegram_policy,
                &rt.host_scripts_policy,
            );
            (cfg, sealed)
        };
        let roots = self.roots();
        let _ = self
            .save_json_atomic_if_changed(&roots.config_path(), &cfg)
            .await;
        *self.shared_proxy_config.write().await = cfg.clone();
        if self.platform.platform_name() == "mock" {
            let _ = self.sealer.seal_policies(&roots, &sealed).await;
            self.sync_hermes_boot_config(&cfg).await;
        } else {
            let state_bg = self.clone();
            tokio::spawn(async move {
                let _ = state_bg.sealer.seal_policies(&roots, &sealed).await;
                state_bg.sync_hermes_boot_config(&cfg).await;
            });
        }
        Ok(self.emit_snapshot(None).await)
    }

    pub async fn reopen_oobe_inner(&self) -> Result<AppSnapshot, String> {
        {
            let mut rt = self.runtime.lock().await;
            rt.oobe_reopened = true;
            if !rt.config.provider_configured
                && !rt.connected_providers.values().any(|p| p.connected)
            {
                rt.models_fetch_error = None;
            }
            self.snapshot_generation.fetch_add(1, Ordering::SeqCst);
        }
        Ok(self.emit_snapshot(None).await)
    }

    pub(crate) async fn emit_snapshot(&self, app: Option<&AppHandle>) -> AppSnapshot {
        let gen_before = self.snapshot_generation.load(Ordering::SeqCst);
        let snap = self.snapshot_inner().await;
        if self.snapshot_generation.load(Ordering::SeqCst) > gen_before {
            return snap;
        }
        if let Some(sig) = snapshot_signature(&snap) {
            *self.last_emitted_snapshot_hash.lock().await = Some(sig);
        }
        self.emitter.emit_typed(EVENT_SNAPSHOT_UPDATED, &snap);
        sync_tray_presentation(app, &self.platform, &snap.tray).await;
        snap
    }

    /// Lightweight poll-interval lookup reading ONLY in-memory `RuntimeState` (zero I/O, zero D-Bus).
    /// Slows idle polling to `10_000` ms whenever no provisioning, plugin install, network check,
    /// OAuth flow, or MTProto QR login is actively in flight.
    pub async fn current_poll_interval_ms(&self) -> u64 {
        let rt = self.runtime.lock().await;
        let schedule = rt.poller.evaluate_timers();
        let active_work = rt.poller.setup_progress_active
            || rt.poller.plugin_install_active
            || rt.poller.speech_install_active
            || rt.poller.checking_network
            || matches!(
                rt.poller.vm_phase,
                VmPhase::Provisioning | VmPhase::InstallingPlugin | VmPhase::Starting
            )
            || rt.mtproto_meta.qr_expires_at_unix.is_some()
            || rt.oauth_pending_state.is_some()
            || rt.installing_plugin.is_some();
        if active_work {
            schedule.adaptive_refresh_ms
        } else {
            crate::windows::ADAPTIVE_SLOW_POLL_MS
        }
    }

    pub(crate) async fn emit_snapshot_without_app(&self) -> AppSnapshot {
        self.emit_snapshot(None).await
    }

    pub async fn set_presence_prefs_inner(
        &self,
        prefs: PresencePrefsInput,
    ) -> Result<AppSnapshot, String> {
        let os_appearance = if prefs
            .theme
            .as_deref()
            .is_some_and(|t| t.trim().eq_ignore_ascii_case("system"))
        {
            self.platform
                .presence_tray()
                .current_appearance()
                .await
                .ok()
        } else {
            None
        };

        let mut appearance_changed = None;
        {
            let mut rt = self.runtime.lock().await;
            if let Some(autostart) = prefs.launch_at_login {
                let _ = self
                    .platform
                    .presence_tray()
                    .set_autostart(autostart)
                    .await
                    .map_err(|e| e.to_string())?;
                #[cfg(target_os = "linux")]
                if self.platform.platform_name() != "mock" {
                    sync_linux_autostart_desktop_file(autostart);
                }
                rt.config.launch_at_login = autostart;
                rt.desktop_settings.launch_at_login = autostart;
                let roots = self.roots();
                let _ = self
                    .save_json_atomic_if_changed(&desktop_settings_path(&roots), &rt.desktop_settings)
                    .await;
                crate::windows::sync_live_desktop_settings(&rt.desktop_settings);
            }
            if let Some(keep_awake) = prefs.keep_awake {
                rt.config.keep_awake = keep_awake;
            }
            if let Some(tray_only) = prefs.tray_only {
                self.platform
                    .presence_tray()
                    .set_tray_mode(tray_only)
                    .await
                    .map_err(|e| e.to_string())?;
                rt.config.tray_only = tray_only;
            }
            if let Some(auto_start_vm) = prefs.auto_start_vm {
                rt.config.auto_start_vm = auto_start_vm;
            }
            let mut ui_changed = false;
            if let Some(theme) = prefs.theme {
                let normalized = match theme.trim().to_ascii_lowercase().as_str() {
                    "dark" => {
                        rt.dark_mode = true;
                        "dark".to_string()
                    }
                    "light" => {
                        rt.dark_mode = false;
                        "light".to_string()
                    }
                    "system" => {
                        if let Some(app) = &os_appearance {
                            rt.dark_mode = app.dark_mode;
                        }
                        "system".to_string()
                    }
                    other => other.to_string(),
                };
                rt.theme = normalized;
                ui_changed = true;
            }
            if let Some(locale) = prefs.locale {
                rt.locale = normalize_locale(&locale);
                ui_changed = true;
            }
            if let Some(mp) = prefs.motion_preference {
                let norm = mp.trim().to_ascii_lowercase();
                let rm = norm == "reduce";
                rt.reduce_motion = rm;
                rt.motion_preference = match norm.as_str() {
                    "reduce" => "reduce".into(),
                    "standard" => "standard".into(),
                    _ => "system".into(),
                };
                ui_changed = true;
            } else if let Some(rm) = prefs.reduce_motion {
                rt.reduce_motion = rm;
                rt.motion_preference = if rm {
                    "reduce".into()
                } else {
                    "standard".into()
                };
                ui_changed = true;
            }
            if ui_changed {
                rt.hud_sm = HudStateMachine::new(
                    rt.dictation_config.hud_position,
                    rt.dictation_config.hud_placement,
                    rt.dictation_config.processing_style,
                    rt.reduce_motion,
                    rt.dark_mode,
                );
                let ui_prefs = PersistedUiPrefs {
                    theme: Some(rt.theme.clone()),
                    locale: Some(rt.locale.clone()),
                    reduce_motion: Some(rt.reduce_motion),
                };
                let roots = self.roots();
                let _ = self
                    .save_json_atomic_if_changed(&ui_prefs_path(&roots), &ui_prefs)
                    .await;
                appearance_changed = Some(AppearanceChangedPayload {
                    theme: rt.theme.clone(),
                    dark_mode: rt.dark_mode,
                    reduce_motion: rt.reduce_motion,
                    locale: rt.locale.clone(),
                    dpi_scale: os_appearance.as_ref().map_or(1.0, |a| a.dpi_scale),
                    window_occluded: rt.poller.main_occluded,
                });
            }
            self.persist_config_and_seal(&rt).await;
        }

        if let Some(payload) = appearance_changed {
            self.emitter
                .emit_typed(EVENT_SYSTEM_APPEARANCE_CHANGED, &payload);
        }
        Ok(self.emit_snapshot(None).await)
    }

    pub async fn set_desktop_settings_inner(
        &self,
        app: Option<&AppHandle>,
        settings: DesktopSettingsInput,
    ) -> Result<AppSnapshot, String> {
        let updated = {
            let mut rt = self.runtime.lock().await;
            if let Some(v) = settings.hud_overlay_enabled {
                rt.desktop_settings.hud_overlay_enabled = v;
            }
            if let Some(v) = settings.confirm_overlay_enabled {
                rt.desktop_settings.confirm_overlay_enabled = v;
            }
            if let Some(v) = settings.reply_toast_enabled {
                rt.desktop_settings.reply_toast_enabled = v;
            }
            if let Some(v) = settings.tray_popover_enabled {
                rt.desktop_settings.tray_popover_enabled = v;
            }
            if let Some(v) = settings.overlay_transparency {
                rt.desktop_settings.overlay_transparency = v;
            }
            if let Some(v) = settings.overlays_always_on_top {
                rt.desktop_settings.overlays_always_on_top = v;
            }
            if let Some(v) = settings.graphics_acceleration {
                rt.desktop_settings.graphics_acceleration = v;
            }
            if let Some(v) = settings.minimize_to_tray {
                rt.desktop_settings.minimize_to_tray = v;
                self.minimize_to_tray.store(v, Ordering::Release);
            }
            if let Some(autostart) = settings.launch_at_login {
                let _ = self
                    .platform
                    .presence_tray()
                    .set_autostart(autostart)
                    .await
                    .map_err(|e| e.to_string())?;
                #[cfg(target_os = "linux")]
                if self.platform.platform_name() != "mock" {
                    sync_linux_autostart_desktop_file(autostart);
                }
                rt.config.launch_at_login = autostart;
                rt.desktop_settings.launch_at_login = autostart;
                self.persist_config_and_seal(&rt).await;
            }
            let roots = self.roots();
            let _ = self
                .save_json_atomic_if_changed(&desktop_settings_path(&roots), &rt.desktop_settings)
                .await?;
            rt.desktop_settings.clone()
        };

        crate::windows::sync_live_desktop_settings(&updated);
        if let Some(handle) = app {
            crate::windows::apply_live_desktop_settings_to_overlays(handle, &updated);
        }
        Ok(self.emit_snapshot(app).await)
    }

    pub async fn set_window_visibility_inner(
        &self,
        visible: bool,
        occluded: Option<bool>,
    ) -> Result<PollerStatusSnapshot, String> {
        let mut rt = self.runtime.lock().await;
        rt.poller.main_visible = visible;
        if let Some(occ) = occluded {
            rt.poller.main_occluded = occ;
        }
        let schedule = rt.poller.evaluate_timers();
        Ok(PollerStatusSnapshot {
            schedule,
            current_section: rt.active_section.clone(),
            current_subtab: rt.active_subtab.clone(),
            can_go_back: rt.nav_history.can_go_back(),
        })
    }

    pub async fn open_settings_target_inner(
        &self,
        section: String,
        subtab: Option<String>,
        anchor: Option<String>,
    ) -> Result<AppSnapshot, String> {
        {
            let mut rt = self.runtime.lock().await;
            rt.active_section = section.clone();
            rt.active_subtab = subtab.clone();
            rt.poller.active_section = section.clone();
            rt.poller.active_subtab = subtab.clone();
            rt.nav_history.push(section, subtab, anchor);
        }
        Ok(self.emit_snapshot(None).await)
    }

    pub async fn open_external_url_inner(&self, url: String) -> Result<(), String> {
        let trimmed = url.trim();
        if let Some(kind) = trimmed.strip_prefix("os-settings://privacy/") {
            let clean_kind = kind.trim_matches('/').trim();
            if clean_kind.is_empty() {
                return Err("missing privacy permission kind in os-settings://privacy/ URL".into());
            }
            return self
                .open_os_permission_pane_inner(clean_kind.to_string())
                .await;
        }
        if !trimmed.starts_with("https://") {
            return Err("only https:// external URLs may be opened".into());
        }
        self.platform
            .http_client()
            .open_external_https(trimmed)
            .await
            .map_err(|e| e.to_string())
    }

    fn resolve_host_notes_dir() -> PathBuf {
        #[cfg(target_os = "windows")]
        {
            std::env::var_os("LOCALAPPDATA")
                .map(PathBuf::from)
                .unwrap_or_else(std::env::temp_dir)
                .join("Dictator")
                .join("Notes")
        }
        #[cfg(not(target_os = "windows"))]
        {
            if let Some(xdg) = std::env::var_os("XDG_DATA_HOME") {
                return PathBuf::from(xdg).join("dictator-liberated").join("notes");
            }
            if let Some(home) = std::env::var_os("HOME") {
                return PathBuf::from(home)
                    .join(".local")
                    .join("share")
                    .join("dictator-liberated")
                    .join("notes");
            }
            std::env::temp_dir().join("dictator-liberated").join("notes")
        }
    }

    pub async fn reveal_in_file_manager_inner(&self, path: Option<String>) -> Result<(), String> {
        let target = match path.as_deref().map(str::trim) {
            Some("__notes__") => {
                let dir = Self::resolve_host_notes_dir();
                let _ = tokio::fs::create_dir_all(&dir).await;
                dir
            }
            Some(p) if !p.is_empty() => PathBuf::from(p),
            _ => self.roots().config_control_root.clone(),
        };
        self.platform
            .presence_tray()
            .reveal_in_file_manager(&target)
            .await
            .map_err(|e| e.to_string())
    }

    async fn push_vm_log_line(&self, line: impl Into<String>) {
        let cleaned = dictator_liberated_core::vm::strip_ansi_escapes(&line.into());
        if cleaned.trim().is_empty() {
            return;
        }
        {
            let mut rt = self.runtime.lock().await;
            if rt.vm_console_lines.last().map(String::as_str) != Some(cleaned.as_str()) {
                rt.vm_console_lines.push(cleaned.clone());
                if rt.vm_console_lines.len() > 200 {
                    let excess = rt.vm_console_lines.len() - 200;
                    rt.vm_console_lines.drain(0..excess);
                }
            }
        }
        self.emitter.emit_typed(
            EVENT_VM_CONSOLE_LINE,
            &VmConsoleLinePayload {
                stream: "stdout".into(),
                line: cleaned,
                timestamp_iso: Utc::now().to_rfc3339(),
            },
        );
    }

    pub async fn start_provisioning_inner(&self, force: bool) -> Result<AppSnapshot, String> {
        const MIN_PROVISIONING_FREE_BYTES: u64 = 6 * 1024 * 1024 * 1024;
        let precheck_roots = self.roots();
        if let Ok(vol) = self
            .platform
            .fs_inspector()
            .inspect_volume(&precheck_roots.vm_storage_root)
            .await
        {
            if vol.free_bytes < MIN_PROVISIONING_FREE_BYTES {
                let avail_gb = vol.free_bytes as f64 / (1024.0 * 1024.0 * 1024.0);
                let msg = format!(
                    "Insufficient free disk space: need 6.0 GB, available {avail_gb:.1} GB"
                );
                {
                    let mut rt = self.runtime.lock().await;
                    rt.last_provisioning_error = Some(msg.clone());
                }
                let _ = self.emit_snapshot(None).await;
                return Err(msg);
            }
        }
        let mut cfg = {
            let mut rt = self.runtime.lock().await;
            rt.last_provisioning_error = None;
            rt.config.clone()
        };
        self.push_vm_log_line("[download] Starting workspace provisioning…")
            .await;
        let emitter = self.emitter.clone();
        let runtime_for_logs = Arc::clone(&self.runtime);
        let last_logged_bucket = Arc::new(std::sync::Mutex::new((String::new(), -1_i32)));
        let on_progress: Arc<dyn Fn(dictator_liberated_core::vm::ProvisioningProgress) + Send + Sync> =
            Arc::new(move |step| {
                let msg = step.message.clone();
                let pct_bucket = ((step.fraction * 100.0).round() as i32) / 5;
                let tag = match step.step {
                    dictator_liberated_core::vm::ProvisioningStep::Download => "[download]",
                    _ => "[disk]",
                };
                let should_log = if let Ok(mut guard) = last_logged_bucket.lock() {
                    let is_download_tick = msg.starts_with("Downloading Debian 13 (");
                    let changed = if is_download_tick {
                        guard.1 != pct_bucket
                    } else {
                        guard.0 != msg
                    };
                    if changed {
                        *guard = (msg.clone(), pct_bucket);
                    }
                    changed
                } else {
                    false
                };
                if should_log {
                    let formatted = format!("{tag} {msg}");
                    let rt_arc = Arc::clone(&runtime_for_logs);
                    let line_clone = formatted.clone();
                    if let Ok(handle) = tokio::runtime::Handle::try_current() {
                        handle.spawn(async move {
                            let mut rt = rt_arc.lock().await;
                            if rt.vm_console_lines.last().map(String::as_str)
                                != Some(line_clone.as_str())
                            {
                                rt.vm_console_lines.push(line_clone);
                                if rt.vm_console_lines.len() > 200 {
                                    let excess = rt.vm_console_lines.len() - 200;
                                    rt.vm_console_lines.drain(0..excess);
                                }
                            }
                        });
                    }
                    emitter.emit_typed(
                        EVENT_VM_CONSOLE_LINE,
                        &VmConsoleLinePayload {
                            stream: "stdout".into(),
                            line: formatted,
                            timestamp_iso: Utc::now().to_rfc3339(),
                        },
                    );
                }
                emitter.emit_typed(
                    EVENT_VM_PROVISIONING_PROGRESS,
                    &VmProvisioningProgressPayload {
                        phase: VmPhase::Provisioning,
                        step: step.step,
                        fraction: step.fraction,
                        eta_secs: Some(step.step.expected_secs()),
                        ema_bytes_per_sec: step.ema_bytes_per_sec,
                        golden_mode: step.golden_mode,
                        message: step.message,
                        paused: false,
                        paused_stage: None,
                    },
                );
            });
        let roots = self.roots();
        let progress = match self
            .vm_mgr
            .provision_with_progress(&roots, &mut cfg, None, force, Some(on_progress))
            .await
        {
            Ok(p) => p,
            Err(err) if is_setup_paused_error(&err) => {
                if self.vm_mgr.is_setup_paused().await {
                    {
                        let mut rt = self.runtime.lock().await;
                        rt.workspace_setup_paused = true;
                        rt.workspace_paused_stage = Some("provisioning".into());
                    }
                    self.push_vm_log_line("[download] Workspace setup paused (progress saved)")
                        .await;
                    if let Some(last) = self.vm_mgr.latest_provisioning_progress().await {
                        self.emitter.emit_typed(
                            EVENT_VM_PROVISIONING_PROGRESS,
                            &VmProvisioningProgressPayload {
                                phase: self.vm_mgr.phase().await,
                                step: last.step,
                                fraction: last.fraction,
                                eta_secs: None,
                                ema_bytes_per_sec: 0.0,
                                golden_mode: last.golden_mode,
                                message: "Workspace setup paused (progress saved)".into(),
                                paused: true,
                                paused_stage: Some("provisioning".into()),
                            },
                        );
                    }
                }
                return Ok(self.emit_snapshot(None).await);
            }
            Err(err) => {
                let err_str = err.to_string();
                {
                    let mut rt = self.runtime.lock().await;
                    rt.last_provisioning_error = Some(err_str.clone());
                }
                tracing::error!(target: "vm", error = %err_str, "VM image provisioning failed");
                let _ = self
                    .journal
                    .append("vm.provision", &format!("VM image provisioning failed: {err_str}"))
                    .await;
                self.push_vm_log_line(format!("[download] ERROR: {err_str}"))
                    .await;
                let _ = self.emit_snapshot(None).await;
                return Err(err_str);
            }
        };
        let phase = self.vm_mgr.phase().await;
        if let Some(last) = progress.into_iter().last() {
            self.emitter.emit_typed(
                EVENT_VM_PROVISIONING_PROGRESS,
                &VmProvisioningProgressPayload {
                    phase,
                    step: last.step,
                    fraction: last.fraction,
                    eta_secs: Some(0),
                    ema_bytes_per_sec: last.ema_bytes_per_sec,
                    golden_mode: last.golden_mode,
                    message: last.message,
                    paused: false,
                    paused_stage: None,
                },
            );
        }
        {
            let mut rt = self.runtime.lock().await;
            // Merge ONLY provisioning-owned fields so concurrent OOBE/model/Telegram updates are preserved.
            rt.config.golden_base_fingerprint = cfg.golden_base_fingerprint;
            rt.config.image_version = cfg.image_version;
            rt.workspace_setup_paused = false;
            rt.workspace_paused_stage = None;
            rt.paused_plugin_slug = None;
            rt.last_provisioning_error = None;
            self.persist_config_and_seal(&rt).await;
        }
        if !matches!(phase, VmPhase::Failed | VmPhase::NotProvisioned)
            && !self.vm_mgr.is_setup_paused().await
        {
            self.push_vm_log_line("[disk] Workspace disk & cloud-init config ready")
                .await;
            let _ = self.journal.append("vm", "VM provisioning completed").await;
            tracing::info!(?phase, "VM provisioning completed");
            self.maybe_auto_enqueue_whisper().await;
        } else {
            tracing::warn!(
                ?phase,
                "VM provisioning returned without reaching a ready/provisioned state"
            );
        }
        Ok(self.emit_snapshot(None).await)
    }

    pub async fn start_vm_inner(&self, fresh: bool) -> Result<AppSnapshot, String> {
        if self.vm_mgr.is_setup_paused().await {
            {
                let mut rt = self.runtime.lock().await;
                rt.workspace_setup_paused = true;
                if rt.workspace_paused_stage.is_none() {
                    rt.workspace_paused_stage = Some("starting".into());
                }
                rt.vm_boot_label = None;
                rt.vm_boot_percent = None;
            }
            return Ok(self.emit_snapshot(None).await);
        }
        self.hermes_bridge.clear_synced_guest_bearer().await;
        let _ = self.agent_link.rotate_boot_bearer().await;
        let mut cfg = self.runtime.lock().await.config.clone();
        self.sync_hermes_boot_config(&cfg).await;
        if self.platform.platform_name() != "mock" {
            self.hermes_bridge
                .ensure_vsock_proxy_listener(&self.vm_mgr, Arc::clone(&self.host_proxy))
                .await;
        }
        if fresh || self.vm_mgr.phase().await != VmPhase::Ready {
            self.vm_mgr.set_phase(VmPhase::Starting).await;
        }
        {
            let mut rt = self.runtime.lock().await;
            rt.last_provisioning_error = None;
            rt.vm_boot_label = Some("Starting QEMU virtual machine…".into());
            rt.vm_boot_percent = Some(10);
        }
        self.emitter.emit_typed(
            EVENT_VM_BOOT_PROGRESS,
            &VmBootProgressPayload {
                label: "Starting QEMU virtual machine…".into(),
                percent: 10,
            },
        );
        self.push_vm_log_line("[boot] Starting virtual workspace & Hermes AI…")
            .await;
        let _ = self.emit_snapshot(None).await;

        let emitter = self.emitter.clone();
        let runtime_for_boot = Arc::clone(&self.runtime);
        let vsock_proxy_started = Arc::new(AtomicBool::new(false));
        let prev_round_cancel: Arc<std::sync::Mutex<Option<Arc<AtomicBool>>>> =
            Arc::new(std::sync::Mutex::new(None));
        let start_live_vsock_proxy = self.platform.platform_name() != "mock";
        let hermes_bridge_for_boot = Arc::clone(&self.hermes_bridge);
        let vm_mgr_for_boot = Arc::clone(&self.vm_mgr);
        let host_proxy_for_boot = Arc::clone(&self.host_proxy);
        let roots_for_boot = self.roots();
        let guest_executor_for_boot = self.guest_executor.clone();
        let boot_wait_done = Arc::new(AtomicBool::new(false));
        let boot_wait_done_for_cb = Arc::clone(&boot_wait_done);
        let last_boot_stage = Arc::new(std::sync::Mutex::new((String::new(), 0_u8)));
        let last_console_emit = Arc::new(std::sync::Mutex::new(Option::<Instant>::None));
        let on_boot_progress: Arc<dyn Fn(dictator_liberated_core::vm::VmBootProgressEvent) + Send + Sync> =
            Arc::new(move |ev| {
                let is_vm_launch_event = ev.log_line.as_deref()
                    == Some("[boot] Launched QEMU VM — waiting for guest serial console…");
                if start_live_vsock_proxy
                    && (is_vm_launch_event || !vsock_proxy_started.swap(true, Ordering::SeqCst))
                {
                    vsock_proxy_started.store(true, Ordering::SeqCst);
                    let round_cancel = Arc::new(AtomicBool::new(false));
                    if let Ok(mut prev) = prev_round_cancel.lock() {
                        if let Some(old_cancel) = prev.replace(Arc::clone(&round_cancel)) {
                            old_cancel.store(true, Ordering::SeqCst);
                        }
                    }
                    if let Ok(handle) = tokio::runtime::Handle::try_current() {
                        let hb = Arc::clone(&hermes_bridge_for_boot);
                        let vm = Arc::clone(&vm_mgr_for_boot);
                        let hp = Arc::clone(&host_proxy_for_boot);
                        let roots_bg = roots_for_boot.clone();
                        let ge_bg = guest_executor_for_boot.clone();
                        let done_bg = Arc::clone(&boot_wait_done_for_cb);
                        let em = emitter.clone();
                        let rt_arc = Arc::clone(&runtime_for_boot);
                        handle.spawn(async move {
                            let _ = roots_bg.ensure_agent_profile_files();
                            hb.ensure_vsock_proxy_listener(&vm, hp).await;
                            let msg = "[boot] Host VSOCK proxy listener ready on port 8080".to_string();
                            {
                                let mut rt = rt_arc.lock().await;
                                rt.vm_console_lines.push(msg.clone());
                                if rt.vm_console_lines.len() > 200 {
                                    let excess = rt.vm_console_lines.len() - 200;
                                    rt.vm_console_lines.drain(0..excess);
                                }
                            }
                            em.emit_typed(
                                EVENT_VM_CONSOLE_LINE,
                                &VmConsoleLinePayload {
                                    stream: "stdout".into(),
                                    line: msg,
                                    timestamp_iso: Utc::now().to_rfc3339(),
                                },
                            );
                            // Pre-readiness agent-profile FUSE mount recovery: wait for maint-console
                            // ping first so large exec payloads are never truncated in QEMU's virtqueue
                            // before the guest daemon opens the port, then mount and verify `.hermes-profile`.
                            tokio::time::sleep(Duration::from_secs(2)).await;
                            let mut maint_ready = false;
                            for _ in 0..90 {
                                if done_bg.load(Ordering::SeqCst) || round_cancel.load(Ordering::SeqCst) {
                                    break;
                                }
                                if ge_bg.ping(&roots_bg).await {
                                    maint_ready = true;
                                    break;
                                }
                                tokio::time::sleep(Duration::from_millis(1000)).await;
                            }
                            if maint_ready
                                && !done_bg.load(Ordering::SeqCst)
                                && !round_cancel.load(Ordering::SeqCst)
                            {
                                tokio::time::sleep(Duration::from_millis(150)).await;
                                for _ in 0..30 {
                                    if done_bg.load(Ordering::SeqCst) || round_cancel.load(Ordering::SeqCst) {
                                        break;
                                    }
                                    if hb.sync_guest_agent_profile_mount(&roots_bg, &ge_bg).await {
                                        let ok_msg = "[boot] Mounted host agent profile share into guest VM".to_string();
                                        {
                                            let mut rt = rt_arc.lock().await;
                                            rt.vm_console_lines.push(ok_msg.clone());
                                            if rt.vm_console_lines.len() > 200 {
                                                let excess = rt.vm_console_lines.len() - 200;
                                                rt.vm_console_lines.drain(0..excess);
                                            }
                                        }
                                        em.emit_typed(
                                            EVENT_VM_CONSOLE_LINE,
                                            &VmConsoleLinePayload {
                                                stream: "stdout".into(),
                                                line: ok_msg,
                                                timestamp_iso: Utc::now().to_rfc3339(),
                                            },
                                        );
                                        break;
                                    }
                                    tokio::time::sleep(Duration::from_millis(1500)).await;
                                }
                            }
                        });
                    }
                }
                let label = ev.stage_label.clone();
                let percent = ev.percent;
                let log_line = ev.log_line.clone();
                let stage_changed = last_boot_stage
                    .lock()
                    .map(|mut prev| {
                        if prev.0 == label && prev.1 == percent {
                            false
                        } else {
                            *prev = (label.clone(), percent);
                            true
                        }
                    })
                    .unwrap_or(true);
                if stage_changed {
                    emitter.emit_typed(
                        EVENT_VM_BOOT_PROGRESS,
                        &VmBootProgressPayload {
                            label: label.clone(),
                            percent,
                        },
                    );
                }
                let should_emit_line = if let Some(ref line) = log_line {
                    let priority = stage_changed
                        || line.starts_with("[boot]")
                        || line.starts_with("[qemu]");
                    if priority {
                        if let Ok(mut last) = last_console_emit.lock() {
                            *last = Some(Instant::now());
                        }
                        true
                    } else {
                        last_console_emit
                            .lock()
                            .map(|mut last| {
                                let due = last
                                    .is_none_or(|t| t.elapsed() >= Duration::from_millis(80));
                                if due {
                                    *last = Some(Instant::now());
                                }
                                due
                            })
                            .unwrap_or(true)
                    }
                } else {
                    false
                };
                if should_emit_line {
                    if let Some(ref line) = log_line {
                        emitter.emit_typed(
                            EVENT_VM_CONSOLE_LINE,
                            &VmConsoleLinePayload {
                                stream: "stdout".into(),
                                line: line.clone(),
                                timestamp_iso: Utc::now().to_rfc3339(),
                            },
                        );
                    }
                }
                if stage_changed || should_emit_line {
                    let rt_arc = Arc::clone(&runtime_for_boot);
                    if let Ok(handle) = tokio::runtime::Handle::try_current() {
                        handle.spawn(async move {
                            let mut rt = rt_arc.lock().await;
                            rt.vm_boot_label = Some(label);
                            rt.vm_boot_percent = Some(percent);
                            if should_emit_line {
                                if let Some(line) = log_line {
                                    if rt.vm_console_lines.last().map(String::as_str)
                                        != Some(line.as_str())
                                    {
                                        rt.vm_console_lines.push(line);
                                        if rt.vm_console_lines.len() > 200 {
                                            let excess = rt.vm_console_lines.len() - 200;
                                            rt.vm_console_lines.drain(0..excess);
                                        }
                                    }
                                }
                            }
                        });
                    }
                }
            });

        let roots = self.roots();
        let start_vm_res = self
            .vm_mgr
            .start_vm_with_progress(&roots, &mut cfg, fresh, Some(on_boot_progress))
            .await;
        boot_wait_done.store(true, Ordering::SeqCst);
        if let Err(err) = start_vm_res {
            if is_setup_paused_error(&err) {
                let still_paused = self.vm_mgr.is_setup_paused().await;
                {
                    let mut rt = self.runtime.lock().await;
                    rt.vm_boot_label = None;
                    rt.vm_boot_percent = None;
                    if still_paused {
                        rt.workspace_setup_paused = true;
                        rt.workspace_paused_stage = Some("starting".into());
                    }
                }
                if still_paused {
                    self.push_vm_log_line("[boot] Workspace setup paused").await;
                }
                return Ok(self.emit_snapshot(None).await);
            }
            let err_str = err.to_string();
            tracing::error!(
                target: "vm",
                fresh = fresh,
                error = %err_str,
                "VM startup/provisioning failed"
            );
            {
                let mut rt = self.runtime.lock().await;
                rt.vm_boot_label = None;
                rt.vm_boot_percent = None;
                rt.last_provisioning_error = Some(err_str.clone());
            }
            let _ = self
                .journal
                .append("vm", &format!("VM startup failed: {err_str}"))
                .await;
            self.push_vm_log_line(format!("[boot] ERROR: {err_str}"))
                .await;
            let _ = self.emit_snapshot(None).await;
            return Err(err_str);
        }
        {
            let mut rt = self.runtime.lock().await;
            // Merge ONLY VM-owned fields so concurrent OOBE/model/Telegram updates are preserved.
            rt.config.vm_disk_gb = cfg.vm_disk_gb;
            rt.config.gateway_blocked = cfg.gateway_blocked;
            rt.config.image_version = cfg.image_version;
            rt.vm_boot_label = None;
            rt.vm_boot_percent = None;
            rt.last_provisioning_error = None;
            self.persist_config_and_seal(&rt).await;
        }
        if self.platform.platform_name() != "mock" {
            self.hermes_bridge
                .ensure_vsock_proxy_listener(&self.vm_mgr, Arc::clone(&self.host_proxy))
                .await;
        }
        let _ = roots.ensure_agent_profile_files();
        self.hermes_bridge
            .sync_guest_agent_profile_mount(&roots, &self.guest_executor)
            .await;
        self.hermes_bridge
            .sync_guest_bearer(&roots, &self.guest_executor, &self.agent_link)
            .await;
        let updated_cfg = self.runtime.lock().await.config.clone();
        self.sync_hermes_boot_config(&updated_cfg).await;
        if self
            .hermes_bridge
            .ensure_guest_hermes_yaml_current(&roots, &self.guest_executor)
            .await
        {
            self.push_vm_log_line("[boot] Upgraded guest Hermes config & MCP runtime")
                .await;
            self.hermes_bridge
                .sync_guest_bearer(&roots, &self.guest_executor, &self.agent_link)
                .await;
        }
        if self
            .hermes_bridge
            .ensure_guest_whisper_server_current(&roots, &self.guest_executor)
            .await
        {
            self.push_vm_log_line("[boot] Upgraded guest Whisper transcription server")
                .await;
        }
        self.reconcile_guest_installed_plugins().await;
        self.maybe_auto_enqueue_whisper().await;
        self.sync_custom_mcp_servers_to_guest().await;
        let current_shared_dirs = self.runtime.lock().await.config.vm_shared_dirs.clone();
        let mounted_ids = self
            .hermes_bridge
            .sync_guest_shared_folders(&roots, &self.guest_executor, &current_shared_dirs)
            .await;
        {
            let mut rt = self.runtime.lock().await;
            rt.active_vm_shared_dirs = current_shared_dirs;
            rt.mounted_shared_dir_ids = mounted_ids;
        }
        self.drain_queued_plugin_installs_if_ready().await;
        Ok(self.emit_snapshot(None).await)
    }

    pub(crate) async fn reconcile_guest_installed_plugins(&self) {
        if self.platform.platform_name() == "mock" {
            return;
        }
        const PROBE_CMD: &str = "for s in toolbox deep-memory whisper voice-replies developer-kit web-browser file-search desktop; do test -f \"/opt/dictator-liberated/plugins/$s.installed\" && echo \"$s\"; done; /opt/dictator-liberated/whisper/venv/bin/python -c 'import faster_whisper' >/dev/null 2>&1 && (test -f /opt/dictator-liberated/whisper/models/base/model.bin || test -f /opt/dictator-liberated/whisper/models/small/model.bin || test -f /opt/dictator-liberated/whisper/models/medium/model.bin) && test -f /etc/systemd/system/dictator-liberated-whisper.service && echo whisper; command -v startxfce4 >/dev/null 2>&1 && test -f /etc/systemd/system/dictator-liberated-vnc.service && echo desktop; for m in base small medium; do test -f \"/opt/dictator-liberated/whisper/models/$m/model.bin\" && echo \"whisper_model:$m\"; done; if [ -f /opt/dictator-liberated/whisper/active_model ]; then echo \"whisper_active:$(cat /opt/dictator-liberated/whisper/active_model | tr -d '\\r\\n')\"; elif [ -f /etc/systemd/system/dictator-liberated-whisper.service ]; then sed -n 's/.*DICTATOR_LIBERATED_WHISPER_MODEL_DIR=[^[:space:]\"]*\\/\\([a-zA-Z0-9._-][a-zA-Z0-9._-]*\\).*/whisper_active:\\1/p' /etc/systemd/system/dictator-liberated-whisper.service | head -n 1; fi";
        let roots = self.roots();
        let Ok(out) = self
            .guest_executor
            .exec_console_with_timeout(&roots, PROBE_CMD, Duration::from_secs(10))
            .await
        else {
            return;
        };
        let mut detected: Vec<String> = Vec::new();
        let mut downloaded_models: Vec<String> = Vec::new();
        let mut active_model: Option<String> = None;
        for line in out.stdout.lines().map(str::trim) {
            if matches!(
                line,
                "toolbox"
                    | "deep-memory"
                    | "whisper"
                    | "voice-replies"
                    | "developer-kit"
                    | "web-browser"
                    | "file-search"
                    | "desktop"
            ) {
                if !detected.iter().any(|s| s == line) {
                    detected.push(line.to_string());
                }
            } else if let Some(m) = line.strip_prefix("whisper_model:") {
                let clean = m.trim();
                if matches!(clean, "base" | "small" | "medium")
                    && !downloaded_models.iter().any(|s| s == clean)
                {
                    downloaded_models.push(clean.to_string());
                }
            } else if let Some(m) = line.strip_prefix("whisper_active:") {
                let clean = m.trim();
                if !clean.is_empty() {
                    active_model = Some(clean.to_string());
                }
            }
        }
        let mut added = Vec::new();
        {
            let mut rt = self.runtime.lock().await;
            for slug in &detected {
                if slug == "whisper" && rt.whisper_user_removed {
                    continue;
                }
                if !rt.installed_vm_plugins.contains(slug) {
                    rt.installed_vm_plugins.push(slug.clone());
                    added.push(slug.clone());
                }
            }
            rt.downloaded_whisper_models = downloaded_models;
            if active_model.is_some() {
                rt.active_whisper_model = active_model;
            } else if rt.active_whisper_model.is_none()
                && !rt.downloaded_whisper_models.is_empty()
            {
                let preferred = rt.dictation_config.whisper_model.trim().to_string();
                if rt.downloaded_whisper_models.contains(&preferred) {
                    rt.active_whisper_model = Some(preferred);
                } else {
                    rt.active_whisper_model = rt.downloaded_whisper_models.first().cloned();
                }
            }
            if !added.is_empty() {
                self.persist_config_and_seal(&rt).await;
            }
        }
        for slug in added {
            let _ = self
                .plugin_mgr
                .mark_installed(&slug, "guest-detected", false, Utc::now())
                .await;
        }
    }

    pub async fn stop_vm_inner(&self) -> Result<AppSnapshot, String> {
        self.hermes_bridge.stop_vsock_proxy_listener().await;
        let roots = self.roots();
        self.vm_mgr
            .stop_vm(&roots, Duration::from_secs(30))
            .await
            .map_err(|e| {
                tracing::warn!(target: "vm", error = %e, "VM stop failed");
                e.to_string()
            })?;
        tracing::info!(target: "vm", "VM stopped");
        if let Some(sess) = self.viewport_session.lock().await.as_ref() {
            let _ = sess.set_takeover(false).await;
        }
        {
            let mut rt = self.runtime.lock().await;
            rt.active_vm_shared_dirs.clear();
            rt.mounted_shared_dir_ids.clear();
            rt.takeover_active = false;
        }
        Ok(self.emit_snapshot(None).await)
    }

    pub async fn restart_vm_inner(&self) -> Result<AppSnapshot, String> {
        self.hermes_bridge.stop_vsock_proxy_listener().await;
        let roots = self.roots();
        self.vm_mgr
            .stop_vm(&roots, Duration::from_secs(30))
            .await
            .map_err(|e| {
                tracing::warn!(target: "vm", error = %e, "VM stop failed during restart");
                e.to_string()
            })?;
        if let Some(sess) = self.viewport_session.lock().await.as_ref() {
            let _ = sess.set_takeover(false).await;
        }
        {
            let mut rt = self.runtime.lock().await;
            rt.active_vm_shared_dirs.clear();
            rt.mounted_shared_dir_ids.clear();
            rt.takeover_active = false;
        }
        self.start_vm_inner(false).await
    }

    pub async fn reset_vm_disk_inner(&self) -> Result<AppSnapshot, String> {
        if self.vm_mgr.phase().await == VmPhase::Ready {
            self.stop_vm_inner().await?;
        }
        self.hermes_bridge.stop_vsock_proxy_listener().await;
        let roots = self.roots();
        self.vm_mgr
            .reset_vm_disk(&roots)
            .await
            .map_err(|e| e.to_string())?;
        if let Some(sess) = self.viewport_session.lock().await.as_ref() {
            let _ = sess.set_takeover(false).await;
        }
        {
            let mut rt = self.runtime.lock().await;
            rt.active_vm_shared_dirs.clear();
            rt.mounted_shared_dir_ids.clear();
            rt.takeover_active = false;
            rt.installed_vm_plugins.clear();
            rt.downloaded_whisper_models.clear();
            rt.active_whisper_model = None;
            self.persist_config_and_seal(&rt).await;
        }
        let _ = self.plugin_mgr.clear_all_installed().await;
        Ok(self.emit_snapshot(None).await)
    }

    pub async fn remove_vm_inner(&self) -> Result<AppSnapshot, String> {
        self.hermes_bridge.stop_vsock_proxy_listener().await;
        let roots = self.roots();
        self.vm_mgr
            .remove_vm(&roots)
            .await
            .map_err(|e| e.to_string())?;
        if let Some(sess) = self.viewport_session.lock().await.as_ref() {
            let _ = sess.set_takeover(false).await;
        }
        {
            let mut rt = self.runtime.lock().await;
            rt.active_vm_shared_dirs.clear();
            rt.mounted_shared_dir_ids.clear();
            rt.takeover_active = false;
            rt.installed_vm_plugins.clear();
            rt.downloaded_whisper_models.clear();
            rt.active_whisper_model = None;
            self.persist_config_and_seal(&rt).await;
        }
        let _ = self.plugin_mgr.clear_all_installed().await;
        Ok(self.emit_snapshot(None).await)
    }

    pub async fn get_vm_stats_inner(&self) -> Result<VmStatsPayload, String> {
        let phase = self.vm_mgr.phase().await;
        let (vm_cpus, vm_ram_mb, vm_disk_gb, fallback_uptime) = {
            let rt = self.runtime.lock().await;
            (
                rt.config.vm_cpus,
                rt.config.vm_ram_mb,
                rt.config.vm_disk_gb,
                rt.vm_uptime_secs,
            )
        };
        let stats = self
            .collect_real_vm_stats_parts(phase, vm_cpus, vm_ram_mb, vm_disk_gb, fallback_uptime)
            .await;
        self.emitter.emit_typed(EVENT_VM_STATS_UPDATED, &stats);
        Ok(stats)
    }

    pub async fn exec_vm_console_inner(
        &self,
        command: String,
    ) -> Result<VmConsoleExecResult, String> {
        let trimmed = command.trim();
        if trimmed.is_empty() {
            return Err("console command cannot be empty".into());
        }
        let phase = self.vm_mgr.phase().await;
        if phase != VmPhase::Ready {
            return Err(format!(
                "VM must be Ready to execute console commands (currently {phase:?})"
            ));
        }
        let roots = self.roots();
        let exec_res = self
            .guest_executor
            .exec_console(&roots, trimmed)
            .await?;
        let output = if exec_res.stderr.trim().is_empty() {
            exec_res.stdout.clone()
        } else if exec_res.stdout.trim().is_empty() {
            exec_res.stderr.clone()
        } else {
            format!("{}\n{}", exec_res.stdout, exec_res.stderr)
        };
        {
            let mut rt = self.runtime.lock().await;
            rt.vm_console_lines.push(output.clone());
            if rt.vm_console_lines.len() > 50 {
                let excess = rt.vm_console_lines.len() - 50;
                rt.vm_console_lines.drain(0..excess);
            }
        }
        self.emitter.emit_typed(
            EVENT_VM_CONSOLE_LINE,
            &VmConsoleLinePayload {
                stream: if exec_res.exit_code == 0 {
                    "stdout".into()
                } else {
                    "stderr".into()
                },
                line: output.clone(),
                timestamp_iso: Utc::now().to_rfc3339(),
            },
        );
        Ok(VmConsoleExecResult {
            command: trimmed.to_string(),
            stdout: output,
            exit_code: exec_res.exit_code,
        })
    }

    async fn stop_and_drain_active_plugin_task(&self, cancel: bool) {
        if cancel {
            self.plugin_install_cancel.store(true, Ordering::SeqCst);
        }
        if let Some(job) = self.active_plugin_bg_job.lock().await.take() {
            let roots = self.roots();
            let _ = self.guest_executor.kill_bg(&roots, &job).await;
        }
        let existing = self.plugin_install_task.lock().await.take();
        if let Some((_, mut handle)) = existing {
            if !handle.is_finished() {
                if tokio::time::timeout(Duration::from_millis(1200), &mut handle)
                    .await
                    .is_err()
                {
                    handle.abort();
                    let _ = handle.await;
                }
            }
        }
    }

    pub async fn pause_workspace_setup_inner(&self) -> Result<AppSnapshot, String> {
        self.vm_mgr.set_setup_paused(true).await;
        self.plugin_install_cancel.store(true, Ordering::SeqCst);
        let vm_phase = self.vm_mgr.phase().await;
        let mut paused_plugin_live: Option<String> = None;
        let paused_stage = {
            let mut rt = self.runtime.lock().await;
            let stage = if vm_phase == VmPhase::Provisioning {
                "provisioning".to_string()
            } else if vm_phase == VmPhase::Starting || vm_phase == VmPhase::Stopped {
                "starting".to_string()
            } else if let Some((slug, _)) = rt.installing_plugin.take() {
                rt.paused_plugin_slug = Some(slug.clone());
                rt.poller.plugin_install_active = false;
                paused_plugin_live = Some(slug);
                "installing-plugin".to_string()
            } else if rt.poller.plugin_install_active {
                rt.poller.plugin_install_active = false;
                "installing-plugin".to_string()
            } else {
                rt.workspace_paused_stage
                    .clone()
                    .unwrap_or_else(|| "provisioning".to_string())
            };
            rt.workspace_setup_paused = true;
            rt.workspace_paused_stage = Some(stage.clone());
            stage
        };
        tracing::info!(?vm_phase, paused_stage = %paused_stage, "Workspace setup paused by user");

        self.stop_and_drain_active_plugin_task(true).await;
        if paused_plugin_live.is_some()
            && vm_phase == VmPhase::Ready
            && self.platform.platform_name() != "mock"
        {
            let _ = self
                .guest_executor
                .exec_console(
                    &self.roots(),
                    "pkill -f install_whisper.sh || true",
                )
                .await;
        }

        if let Some(last) = self.vm_mgr.latest_provisioning_progress().await {
            self.emitter.emit_typed(
                EVENT_VM_PROVISIONING_PROGRESS,
                &VmProvisioningProgressPayload {
                    phase: self.vm_mgr.phase().await,
                    step: last.step,
                    fraction: last.fraction,
                    eta_secs: None,
                    ema_bytes_per_sec: 0.0,
                    golden_mode: last.golden_mode,
                    message: "Workspace setup paused (progress saved)".into(),
                    paused: true,
                    paused_stage: Some(paused_stage.clone()),
                },
            );
        } else {
            self.emitter.emit_typed(
                EVENT_VM_PROVISIONING_PROGRESS,
                &VmProvisioningProgressPayload {
                    phase: self.vm_mgr.phase().await,
                    step: dictator_liberated_core::vm::ProvisioningStep::Download,
                    fraction: 0.0,
                    eta_secs: None,
                    ema_bytes_per_sec: 0.0,
                    golden_mode: false,
                    message: "Workspace setup paused (progress saved)".into(),
                    paused: true,
                    paused_stage: Some(paused_stage.clone()),
                },
            );
        }
        self.push_vm_log_line(&format!(
            "[setup] Workspace setup paused at stage '{paused_stage}'"
        ))
        .await;
        Ok(self.emit_snapshot(None).await)
    }

    pub async fn resume_workspace_setup_inner(&self) -> Result<AppSnapshot, String> {
        self.stop_and_drain_active_plugin_task(true).await;
        self.plugin_install_cancel.store(false, Ordering::SeqCst);
        self.vm_mgr.set_setup_paused(false).await;
        let (_paused_stage, paused_plugin) = {
            let mut rt = self.runtime.lock().await;
            rt.workspace_setup_paused = false;
            (
                rt.workspace_paused_stage.take(),
                rt.paused_plugin_slug.take(),
            )
        };
        if let Some(last) = self.vm_mgr.latest_provisioning_progress().await {
            self.emitter.emit_typed(
                EVENT_VM_PROVISIONING_PROGRESS,
                &VmProvisioningProgressPayload {
                    phase: self.vm_mgr.phase().await,
                    step: last.step,
                    fraction: last.fraction,
                    eta_secs: Some(last.step.expected_secs()),
                    ema_bytes_per_sec: last.ema_bytes_per_sec,
                    golden_mode: last.golden_mode,
                    message: "Resuming workspace setup…".into(),
                    paused: false,
                    paused_stage: None,
                },
            );
        }
        self.push_vm_log_line("[setup] Workspace setup resumed")
            .await;
        if let Some(slug) = paused_plugin {
            let _ = self.install_plugin_inner(slug).await?;
        } else {
            self.drain_queued_plugin_installs_if_ready().await;
        }
        Ok(self.emit_snapshot(None).await)
    }

    fn sh_single_quote(value: &str) -> String {
        format!("'{}'", value.replace('\'', "'\"'\"'"))
    }

    fn is_safe_tty_env_key(key: &str) -> bool {
        if key.is_empty() || key.len() > 128 {
            return false;
        }
        let mut bytes = key.bytes();
        let Some(first) = bytes.next() else {
            return false;
        };
        if !(first.is_ascii_alphabetic() || first == b'_') {
            return false;
        }
        if !bytes.all(|b| b.is_ascii_alphanumeric() || b == b'_') {
            return false;
        }
        !matches!(
            key,
            "HOME" | "USER" | "LOGNAME" | "PATH" | "PWD" | "OLDPWD" | "SHLVL" | "_" | "DEBIAN_FRONTEND"
        )
    }

    fn decode_base64_standard(input: &str) -> Option<Vec<u8>> {
        let mut out = Vec::with_capacity(input.len() * 3 / 4);
        let mut quad = [0_u8; 4];
        let mut qlen = 0_usize;
        let mut pad = 0_usize;
        for b in input.bytes() {
            if b.is_ascii_whitespace() {
                continue;
            }
            let val = match b {
                b'A'..=b'Z' => b - b'A',
                b'a'..=b'z' => b - b'a' + 26,
                b'0'..=b'9' => b - b'0' + 52,
                b'+' => 62,
                b'/' => 63,
                b'=' => {
                    pad += 1;
                    0
                }
                _ => return None,
            };
            if pad > 0 && b != b'=' {
                return None;
            }
            quad[qlen] = val;
            qlen += 1;
            if qlen == 4 {
                if pad >= 3 {
                    return None;
                }
                let n = ((quad[0] as u32) << 18)
                    | ((quad[1] as u32) << 12)
                    | ((quad[2] as u32) << 6)
                    | (quad[3] as u32);
                out.push(((n >> 16) & 0xff) as u8);
                if pad < 2 {
                    out.push(((n >> 8) & 0xff) as u8);
                }
                if pad < 1 {
                    out.push((n & 0xff) as u8);
                }
                qlen = 0;
                pad = 0;
            }
        }
        if qlen != 0 {
            return None;
        }
        Some(out)
    }

    #[cfg(test)]
    fn wrap_vm_tty_command(command: &str, cwd: &str, sentinel: &str) -> String {
        Self::wrap_vm_tty_command_with_env(command, cwd, &BTreeMap::new(), sentinel)
    }

    fn wrap_vm_tty_command_with_env(
        command: &str,
        cwd: &str,
        env: &BTreeMap<String, String>,
        sentinel: &str,
    ) -> String {
        let quoted_cwd = Self::sh_single_quote(cwd);
        let quoted_cmd = Self::sh_single_quote(command);
        let quoted_sentinel = Self::sh_single_quote(sentinel);
        let env_sentinel = format!("{sentinel}_ENV");
        let quoted_env_sentinel = Self::sh_single_quote(&env_sentinel);
        let mut exports = String::new();
        for (k, v) in env.iter().take(128) {
            if Self::is_safe_tty_env_key(k) {
                exports.push_str(&format!("export {k}={}\n", Self::sh_single_quote(v)));
            }
        }
        let inner_script = format!(
            "{exports}cd {quoted_cwd} 2>/dev/null || cd /home/dictator-liberated || true\n\
             eval {quoted_cmd}\n\
             __st=$?\n\
             printf '\\n%s:%s\\n' {quoted_sentinel} \"$(pwd -P 2>/dev/null || pwd)\"\n\
             printf '%s:%s\\n' {quoted_env_sentinel} \"$(env -0 2>/dev/null | base64 2>/dev/null | tr -d '\\n\\r')\"\n\
             exit $__st"
        );
        let quoted_script = Self::sh_single_quote(&inner_script);
        let dictator_liberated_cmd = format!(
            "env HOME=/home/dictator-liberated USER=dictator-liberated LOGNAME=dictator-liberated /bin/bash -lc {quoted_script}"
        );
        let quoted_for_su = Self::sh_single_quote(&dictator_liberated_cmd);
        format!(
            "if command -v runuser >/dev/null 2>&1; then \
               runuser -u dictator-liberated -- {dictator_liberated_cmd}; \
             else \
               su -s /bin/bash dictator-liberated -c {quoted_for_su}; \
             fi"
        )
    }

    #[cfg(test)]
    fn parse_vm_tty_output(raw_stdout: &str, sentinel: &str) -> (String, Option<String>) {
        let (clean, cwd, _) = Self::parse_vm_tty_output_with_env(raw_stdout, sentinel);
        (clean, cwd)
    }

    fn parse_vm_tty_output_with_env(
        raw_stdout: &str,
        sentinel: &str,
    ) -> (String, Option<String>, Option<BTreeMap<String, String>>) {
        let env_marker = format!("{sentinel}_ENV:");
        let (without_env, parsed_env) = if let Some(env_pos) = raw_stdout.rfind(&env_marker) {
            let before_env = &raw_stdout[..env_pos];
            let after_env = &raw_stdout[env_pos + env_marker.len()..];
            let b64_line = after_env.lines().next().map(str::trim).unwrap_or("");
            let env_map = Self::decode_base64_standard(b64_line).map(|bytes| {
                let mut map = BTreeMap::new();
                for entry in bytes.split(|&b| b == 0) {
                    if entry.is_empty() || map.len() >= 128 {
                        continue;
                    }
                    let s = String::from_utf8_lossy(entry);
                    if let Some((k, v)) = s.split_once('=') {
                        if Self::is_safe_tty_env_key(k) && v.len() <= 8192 {
                            map.insert(k.to_string(), v.to_string());
                        }
                    }
                }
                map
            });
            (before_env, env_map)
        } else {
            (raw_stdout, None)
        };

        let marker = format!("{sentinel}:");
        if let Some(pos) = without_env.rfind(&marker) {
            let before = &without_env[..pos];
            let stripped = before.strip_suffix('\n').unwrap_or(before);
            let clean_before = stripped.strip_suffix('\r').unwrap_or(stripped).to_string();
            let after = &without_env[pos + marker.len()..];
            let new_cwd = after
                .lines()
                .next()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_string);
            (clean_before, new_cwd, parsed_env)
        } else {
            (without_env.to_string(), None, parsed_env)
        }
    }

    pub async fn vm_tty_exec_inner(
        &self,
        command: String,
        cwd: Option<String>,
    ) -> Result<VmTtyExecResult, String> {
        let trimmed = command.trim();
        if trimmed.is_empty() {
            return Err("TTY command cannot be empty".into());
        }
        let phase = self.vm_mgr.phase().await;
        if phase != VmPhase::Ready {
            return Err(format!(
                "VM must be Ready to execute TTY commands (currently {phase:?})"
            ));
        }

        let (default_cwd, start_env) = {
            let rt = self.runtime.lock().await;
            (rt.vm_tty_cwd.clone(), rt.vm_tty_env.clone())
        };
        let start_cwd = if let Some(explicit) = cwd.map(|c| c.trim().to_string()).filter(|c| !c.is_empty()) {
            if explicit.contains('\0') || explicit.contains('\n') || explicit.contains('\r') {
                return Err("TTY cwd contains invalid control characters".into());
            }
            explicit
        } else {
            default_cwd
        };

        let sentinel = format!("__DICTATOR_LIBERATED_TTY_CWD_{}__", Uuid::new_v4().simple());
        let wrapped =
            Self::wrap_vm_tty_command_with_env(trimmed, &start_cwd, &start_env, &sentinel);
        let roots = self.roots();
        let exec_res = self
            .guest_executor
            .exec_console_with_timeout(&roots, &wrapped, Duration::from_secs(60))
            .await?;

        let (parsed_stdout, parsed_cwd, parsed_env) =
            Self::parse_vm_tty_output_with_env(&exec_res.stdout, &sentinel);
        let final_cwd = parsed_cwd.unwrap_or_else(|| start_cwd.clone());
        let scrubber = self.shared_scrubber.read().await.clone();
        {
            let mut rt = self.runtime.lock().await;
            rt.vm_tty_cwd = final_cwd.clone();
            if let Some(env_map) = parsed_env {
                rt.vm_tty_env = env_map
                    .into_iter()
                    .map(|(k, v)| (k, scrubber.scrub_str(&v).0))
                    .collect();
            }
        }

        Ok(VmTtyExecResult {
            stdout: scrubber.scrub_str(&parsed_stdout).0,
            stderr: scrubber.scrub_str(&exec_res.stderr).0,
            exit_code: exec_res.exit_code,
            cwd: scrubber.scrub_str(&final_cwd).0,
            user: "dictator-liberated".to_string(),
        })
    }

    pub async fn vm_tty_reset_inner(&self) -> Result<VmTtyExecResult, String> {
        let mut rt = self.runtime.lock().await;
        rt.vm_tty_cwd = "/home/dictator-liberated".to_string();
        rt.vm_tty_env.clear();
        Ok(VmTtyExecResult {
            stdout: String::new(),
            stderr: String::new(),
            exit_code: 0,
            cwd: "/home/dictator-liberated".to_string(),
            user: "dictator-liberated".to_string(),
        })
    }

    pub async fn kill_vm_process_inner(&self, pid: u32) -> Result<VmStatsPayload, String> {
        if pid == 0 || pid == 1 {
            return Err("cannot terminate protected system PID".into());
        }
        let phase = self.vm_mgr.phase().await;
        if phase != VmPhase::Ready {
            return Err(format!(
                "VM must be Ready to terminate guest processes (currently {phase:?})"
            ));
        }
        let roots = self.roots();
        self.guest_executor.kill_process(&roots, pid).await?;
        let _ = self
            .journal
            .append("vm", &format!("Requested termination of guest PID {pid}"))
            .await;
        self.get_vm_stats_inner().await
    }

    pub async fn install_vm_packages_inner(
        &self,
        source: String,
        packages: Vec<String>,
    ) -> Result<AppSnapshot, String> {
        let kind = match source.trim().to_ascii_lowercase().as_str() {
            "debian" | "apt" => PackageKind::Debian,
            "python" | "pip" => PackageKind::Python,
            other => return Err(format!("unknown package source '{other}'")),
        };
        for pkg in &packages {
            validate_package_name(pkg, kind).map_err(|e| e.to_string())?;
        }
        {
            let mut rt = self.runtime.lock().await;
            match kind {
                PackageKind::Debian => {
                    for p in packages {
                        if !rt.config.extra_debian_packages.contains(&p) {
                            rt.config.extra_debian_packages.push(p);
                        }
                    }
                }
                PackageKind::Python => {
                    for p in packages {
                        if !rt.config.extra_python_packages.contains(&p) {
                            rt.config.extra_python_packages.push(p);
                        }
                    }
                }
            }
            self.persist_config_and_seal(&rt).await;
        }
        self.vm_mgr.queue_idle_restart("extra-packages").await;
        Ok(self.emit_snapshot(None).await)
    }

    pub async fn restore_pre_reset_copy_inner(
        &self,
        file_name: String,
    ) -> Result<AppSnapshot, String> {
        let vm_stopped = matches!(
            self.vm_mgr.phase().await,
            VmPhase::Stopped | VmPhase::NotProvisioned | VmPhase::Failed
        );
        let roots = self.roots();
        let copies = self
            .storage_mgr
            .list_prereset_copies(&roots)
            .await
            .map_err(|e| e.to_string())?;
        let found = copies
            .into_iter()
            .find(|c| c.file_name == file_name)
            .ok_or_else(|| format!("pre-reset copy '{file_name}' not found"))?;
        self.storage_mgr
            .restore_prereset_copy(&roots, &found.path, vm_stopped)
            .await
            .map_err(|e| e.to_string())?;
        Ok(self.emit_snapshot(None).await)
    }

    pub async fn delete_pre_reset_copy_inner(
        &self,
        file_name: String,
    ) -> Result<Vec<PreResetCopyInfo>, String> {
        let roots = self.roots();
        let copies = self
            .storage_mgr
            .list_prereset_copies(&roots)
            .await
            .map_err(|e| e.to_string())?;
        if let Some(found) = copies.into_iter().find(|c| c.file_name == file_name) {
            let _ = tokio::fs::remove_file(&found.path).await;
        }
        self.storage_mgr
            .list_prereset_copies(&roots)
            .await
            .map_err(|e| e.to_string())
    }

    pub async fn migrate_vm_storage_inner(
        &self,
        destination_path: String,
    ) -> Result<AppSnapshot, String> {
        let dst = PathBuf::from(destination_path.trim());
        let phase = self.vm_mgr.phase().await;
        let vm_stopped = matches!(
            phase,
            VmPhase::Stopped | VmPhase::NotProvisioned | VmPhase::Failed
        );
        let busy = matches!(
            phase,
            VmPhase::Provisioning | VmPhase::InstallingPlugin | VmPhase::Starting
        );
        let mut roots = self.roots();
        let mut cfg = self.runtime.lock().await.config.clone();
        self.emitter.emit_typed(
            EVENT_VM_MIGRATION_PROGRESS,
            &VmMigrationProgressPayload {
                stage: "migrating".into(),
                fraction: 0.25,
                bytes_copied: 0,
                total_bytes: 0,
                destination: dst.display().to_string(),
                completed: false,
                error: None,
            },
        );
        let report = self
            .storage_mgr
            .migrate_storage(&mut roots, &mut cfg, &dst, vm_stopped, busy, false)
            .await
            .map_err(|e| e.to_string())?;
        *self.roots.write().expect("roots lock") = roots.clone();
        {
            let mut rt = self.runtime.lock().await;
            rt.config.external_storage_path = cfg.external_storage_path;
            self.persist_config_and_seal(&rt).await;
        }
        self.emitter.emit_typed(
            EVENT_VM_MIGRATION_PROGRESS,
            &VmMigrationProgressPayload {
                stage: "completed".into(),
                fraction: 1.0,
                bytes_copied: report.bytes_copied,
                total_bytes: report.bytes_copied,
                destination: report.new_root.display().to_string(),
                completed: true,
                error: None,
            },
        );
        Ok(self.emit_snapshot(None).await)
    }

    pub async fn revert_local_storage_inner(&self) -> Result<AppSnapshot, String> {
        let phase = self.vm_mgr.phase().await;
        let vm_stopped = matches!(
            phase,
            VmPhase::Stopped | VmPhase::NotProvisioned | VmPhase::Failed
        );
        let busy = matches!(
            phase,
            VmPhase::Provisioning | VmPhase::InstallingPlugin | VmPhase::Starting
        );
        let mut roots = self.roots();
        let mut cfg = self.runtime.lock().await.config.clone();
        self.storage_mgr
            .revert_to_local_storage(&mut roots, &mut cfg, vm_stopped, busy)
            .await
            .map_err(|e| e.to_string())?;
        *self.roots.write().expect("roots lock") = roots.clone();
        {
            let mut rt = self.runtime.lock().await;
            rt.config.external_storage_path = cfg.external_storage_path;
            self.persist_config_and_seal(&rt).await;
        }
        Ok(self.emit_snapshot(None).await)
    }

    pub async fn set_vm_resources_inner(
        &self,
        cpus: u32,
        ram_mb: u64,
        disk_gb: u32,
    ) -> Result<AppSnapshot, String> {
        let roots = self.roots();
        let telemetry = self
            .platform
            .network_telemetry()
            .collect_host_telemetry(Some(&roots.vm_storage_root))
            .await
            .map_err(|e| e.to_string())?;

        let mut rt = self.runtime.lock().await;
        let clamped_cpus = clamp_vm_cpus(cpus, telemetry.logical_cpus.max(2));
        let clamped_ram = clamp_vm_ram_mb(
            ram_mb,
            telemetry.physical_ram_bytes.max(8 * 1024 * 1024 * 1024),
        );
        if disk_gb < rt.config.vm_disk_gb {
            return Err(format!(
                "VM disk size is monotonic and cannot shrink below {} GB",
                rt.config.vm_disk_gb
            ));
        }
        rt.config.vm_cpus = clamped_cpus;
        rt.config.vm_ram_mb = clamped_ram;
        rt.config.vm_disk_gb = disk_gb.min(dictator_liberated_core::config::MAX_VM_DISK_GB);
        self.persist_config_and_seal(&rt).await;
        drop(rt);
        Ok(self.emit_snapshot(None).await)
    }

    pub async fn pick_vm_shared_folder_inner(&self) -> Result<Option<String>, String> {
        let picked = self
            .platform
            .presence_tray()
            .open_file_dialog(dictator_liberated_platform_common::FileDialogSpec {
                title: "Select folder to share with VM".to_string(),
                default_name: None,
                directory_only: true,
                save_mode: false,
            })
            .await
            .map_err(|e| e.to_string())?;
        Ok(picked.map(|p| p.display().to_string()))
    }

    pub async fn add_vm_shared_folder_inner(
        &self,
        host_path: String,
        name: Option<String>,
        read_only: bool,
    ) -> Result<AppSnapshot, String> {
        let raw_path = PathBuf::from(host_path.trim());
        let canonical = dictator_liberated_core::config::validate_vm_shared_folder_path(
            &raw_path,
            &self.roots().config_control_root,
        )
        .map_err(|e| e.to_string())?;
        let mut rt = self.runtime.lock().await;
        if rt.config.vm_shared_dirs.len() >= 16 {
            return Err("Maximum of 16 shared folders reached".to_string());
        }
        if rt
            .config
            .vm_shared_dirs
            .iter()
            .any(|existing| existing.host_path == canonical)
        {
            return Err("This folder is already shared with the VM".to_string());
        }
        let trimmed_explicit_name = name
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty());
        if let Some(explicit) = trimmed_explicit_name {
            if explicit == dictator_liberated_core::proxy::INTERNAL_HERMES_PROFILE_SHARE
                || explicit.starts_with("__")
            {
                return Err(
                    "Shared folder name cannot start with '__' (reserved for internal system shares)"
                        .to_string(),
                );
            }
        }
        let base_label = trimmed_explicit_name
            .map(ToString::to_string)
            .or_else(|| {
                canonical
                    .file_name()
                    .and_then(|n| n.to_str())
                    .map(ToString::to_string)
            })
            .unwrap_or_else(|| "shared".to_string());
        let base_slug = dictator_liberated_core::config::sanitize_shared_folder_slug(&base_label);
        if base_slug == dictator_liberated_core::proxy::INTERNAL_HERMES_PROFILE_SHARE
            || base_slug.starts_with("__")
        {
            return Err(
                "Shared folder name cannot start with '__' (reserved for internal system shares)"
                    .to_string(),
            );
        }
        let mut unique_slug = base_slug.clone();
        let mut suffix = 2usize;
        while rt
            .config
            .vm_shared_dirs
            .iter()
            .any(|existing| existing.name == unique_slug)
        {
            unique_slug = format!("{base_slug}-{suffix}");
            suffix += 1;
        }
        rt.config
            .vm_shared_dirs
            .push(dictator_liberated_core::config::VmSharedFolderConfig {
                id: uuid::Uuid::new_v4().to_string(),
                name: unique_slug,
                host_path: canonical,
                read_only,
            });
        let current_dirs = rt.config.vm_shared_dirs.clone();
        self.persist_config_and_seal(&rt).await;
        drop(rt);
        if matches!(self.vm_mgr.phase().await, VmPhase::Ready) {
            let mounted_ids = self
                .hermes_bridge
                .sync_guest_shared_folders(&self.roots(), &self.guest_executor, &current_dirs)
                .await;
            let mut rt = self.runtime.lock().await;
            rt.active_vm_shared_dirs = current_dirs;
            rt.mounted_shared_dir_ids = mounted_ids;
        }
        Ok(self.emit_snapshot(None).await)
    }

    pub async fn update_vm_shared_folder_inner(
        &self,
        id: String,
        read_only: bool,
    ) -> Result<AppSnapshot, String> {
        let mut rt = self.runtime.lock().await;
        let folder = rt
            .config
            .vm_shared_dirs
            .iter_mut()
            .find(|f| f.id == id)
            .ok_or_else(|| format!("Shared folder '{id}' not found"))?;
        folder.read_only = read_only;
        let current_dirs = rt.config.vm_shared_dirs.clone();
        self.persist_config_and_seal(&rt).await;
        drop(rt);
        if matches!(self.vm_mgr.phase().await, VmPhase::Ready) {
            let mounted_ids = self
                .hermes_bridge
                .sync_guest_shared_folders(&self.roots(), &self.guest_executor, &current_dirs)
                .await;
            let mut rt = self.runtime.lock().await;
            rt.active_vm_shared_dirs = current_dirs;
            rt.mounted_shared_dir_ids = mounted_ids;
        }
        Ok(self.emit_snapshot(None).await)
    }

    pub async fn remove_vm_shared_folder_inner(&self, id: String) -> Result<AppSnapshot, String> {
        let mut rt = self.runtime.lock().await;
        let before = rt.config.vm_shared_dirs.len();
        rt.config.vm_shared_dirs.retain(|f| f.id != id);
        if rt.config.vm_shared_dirs.len() == before {
            return Err(format!("Shared folder '{id}' not found"));
        }
        let current_dirs = rt.config.vm_shared_dirs.clone();
        self.persist_config_and_seal(&rt).await;
        drop(rt);
        if matches!(self.vm_mgr.phase().await, VmPhase::Ready) {
            let mounted_ids = self
                .hermes_bridge
                .sync_guest_shared_folders(&self.roots(), &self.guest_executor, &current_dirs)
                .await;
            let mut rt = self.runtime.lock().await;
            rt.active_vm_shared_dirs = current_dirs;
            rt.mounted_shared_dir_ids = mounted_ids;
        }
        Ok(self.emit_snapshot(None).await)
    }

    pub async fn tail_activity_log_inner(
        &self,
        lines: Option<usize>,
        filter: Option<String>,
        failures_only: Option<bool>,
    ) -> Result<Vec<String>, String> {
        let max_lines = lines.unwrap_or(400).clamp(1, 400);
        let needle = filter.unwrap_or_default().trim().to_ascii_lowercase();
        let fail_only = failures_only.unwrap_or(false);
        let raw = if needle.is_empty() && !fail_only {
            read_file_tail_utf8(self.journal.path().to_path_buf(), 128 * 1024)
                .await
                .unwrap_or_default()
        } else {
            tokio::fs::read_to_string(self.journal.path())
                .await
                .unwrap_or_default()
        };

        let mut matched: Vec<String> = raw
            .lines()
            .filter(|line| {
                let lower = line.to_ascii_lowercase();
                if fail_only
                    && !lower.contains("error")
                    && !lower.contains("fail")
                    && !lower.contains("denied")
                {
                    return false;
                }
                needle.is_empty() || lower.contains(&needle)
            })
            .map(ToString::to_string)
            .collect();

        if matched.len() > max_lines {
            let start = matched.len() - max_lines;
            matched.drain(0..start);
        }
        Ok(matched)
    }

    pub async fn list_providers_inner(&self) -> Vec<ProviderAccountInfo> {
        let rt = self.runtime.lock().await;
        let mut list: Vec<ProviderAccountInfo> = rt.connected_providers.values().cloned().collect();
        // Sort active -> connected -> disconnected
        list.sort_by(|a, b| {
            b.active
                .cmp(&a.active)
                .then(b.connected.cmp(&a.connected))
                .then((b.id == "normahub").cmp(&(a.id == "normahub")))
                .then(a.display_name.cmp(&b.display_name))
        });
        list
    }

    fn http_client_for_endpoint(
        platform: &Arc<dyn PlatformServices>,
        provider_id: &str,
        base_url: &str,
    ) -> Arc<dyn EphemeralHttpClient> {
        if platform.platform_name() == "mock" {
            return platform.http_client();
        }
        let is_local = ProviderKind::from_id(provider_id).is_local_or_private_default()
            || validate_local_base_url(base_url).is_ok();
        if is_local {
            Arc::new(LocalValidatedHttpClient::new(platform))
        } else {
            platform.http_client()
        }
    }

    pub(crate) fn default_base_url_for_provider(pid: &str) -> Option<&'static str> {
        match pid {
            "normahub" | "normahub.cc" | "norma-hub" => Some(NORMAHUB_OPENAI_BASE_URL),
            "openrouter" => Some("https://openrouter.ai/api/v1"),
            "openai" => Some("https://api.openai.com/v1"),
            "anthropic" => Some("https://api.anthropic.com/v1"),
            "xai" => Some("https://api.x.ai/v1"),
            "ollama-cloud" | "ollama_cloud" => Some("https://ollama.com/v1"),
            "ollama" | "ollama-local" | "local-ollama" => Some("http://127.0.0.1:11434/v1"),
            "lm-studio" | "lmstudio" | "local-lmstudio" => Some("http://127.0.0.1:1234/v1"),
            "omniroute" | "local-omniroute" => Some("http://127.0.0.1:8000/v1"),
            _ => None,
        }
    }

    fn canonical_provider_id(raw: &str) -> String {
        match raw.trim().to_ascii_lowercase().as_str() {
            "normahub" | "normahub.cc" | "norma-hub" => "normahub".into(),
            "local-ollama" | "ollama-local" => "ollama".into(),
            "local-lmstudio" | "lmstudio" => "lm-studio".into(),
            "local-omniroute" => "omniroute".into(),
            "ollama_cloud" => "ollama-cloud".into(),
            other => other.to_string(),
        }
    }

    fn provider_display_name(pid: &str) -> String {
        match pid {
            "normahub" => "Norma".into(),
            "openrouter" => "OpenRouter".into(),
            "openai" => "OpenAI".into(),
            "anthropic" => "Anthropic".into(),
            "xai" => "xAI".into(),
            "ollama-cloud" => "Ollama Cloud".into(),
            "ollama" => "Ollama (Local)".into(),
            "lm-studio" => "LM Studio (Local)".into(),
            "omniroute" => "OmniRoute (Local)".into(),
            other => other.to_string(),
        }
    }

    pub async fn connect_api_key_provider_inner(
        &self,
        provider_id: String,
        api_key: String,
        base_url: Option<String>,
    ) -> Result<AppSnapshot, String> {
        let trimmed_key = api_key.trim();
        if trimmed_key.len() < 8 {
            return Err("API key is too short".into());
        }
        let pid = Self::canonical_provider_id(&provider_id);
        let has_explicit_base_url = base_url.as_deref().is_some_and(|u| !u.trim().is_empty());
        let resolved_url = match base_url.as_deref() {
            Some(u) if !u.trim().is_empty() => {
                validate_custom_endpoint_url(u).map_err(|e| e.to_string())?
            }
            _ => Self::default_base_url_for_provider(&pid)
                .unwrap_or("https://openrouter.ai/api/v1")
                .to_string(),
        };

        self.platform
            .secret_vault()
            .set(
                PROVIDER_SECRET_SERVICE,
                &format!("{pid}.api_key"),
                trimmed_key,
            )
            .await
            .map_err(|e| e.to_string())?;

        {
            let mut rt = self.runtime.lock().await;
            for p in rt.connected_providers.values_mut() {
                p.active = false;
            }
            let display_name = Self::provider_display_name(&pid);
            let entry = rt
                .connected_providers
                .entry(pid.clone())
                .or_insert_with(|| ProviderAccountInfo {
                    id: pid.clone(),
                    display_name,
                    kind: "api_key".into(),
                    base_url: resolved_url.clone(),
                    connected: true,
                    active: true,
                    dialect: ApiDialect::Auto,
                    health_status: Some("connected".into()),
                    last_error: None,
                    has_key: true,
                    model: None,
                });
            entry.base_url = resolved_url.clone();
            entry.connected = true;
            entry.active = true;
            entry.has_key = true;
            entry.last_error = None;

            rt.config.provider_id = pid.clone();
            rt.config.provider_configured = true;
            if let Some(remembered) = rt.config.remembered_models.get(&pid).cloned() {
                if rt.config.primary_model.trim().is_empty() {
                    rt.config.primary_model = remembered;
                }
            }
            if pid == "normahub" && !has_explicit_base_url {
                let effective_url =
                    normahub_base_url_for_model(&rt.config.primary_model).to_string();
                rt.config.llm_base_url = effective_url.clone();
                if let Some(p) = rt.connected_providers.get_mut("normahub") {
                    p.base_url = effective_url;
                }
            } else {
                rt.config.llm_base_url = resolved_url;
            }
            self.persist_config_and_seal(&rt).await;
        }
        self.refresh_journal_scrubber().await;
        let _ = self
            .journal
            .append("models", "Connected API key provider (credential vaulted)")
            .await;
        let _ = self
            .fetch_provider_models_inner(Some(pid), None, None)
            .await;
        Ok(self.emit_snapshot(None).await)
    }

    pub async fn connect_local_provider_inner(
        &self,
        provider_id: String,
        base_url: String,
    ) -> Result<AppSnapshot, String> {
        let normalized = validate_custom_endpoint_url(&base_url).map_err(|e| e.to_string())?;
        let pid = Self::canonical_provider_id(&provider_id);
        let is_lm_studio = pid.contains("lmstudio") || pid.contains("lm-studio");
        let http = Self::http_client_for_endpoint(&self.platform, &pid, &normalized);
        let monitor = LocalModelHealthMonitor::new(http);
        let health = monitor
            .check_health(&normalized, "", is_lm_studio, false, None)
            .await
            .ok();
        let health_label = match health {
            Some(LocalHealthState::Healthy { .. }) => "healthy",
            Some(LocalHealthState::NoModelLoaded) => "no_model_loaded",
            Some(LocalHealthState::WrongAlternateAddress { .. }) => "wrong_port",
            Some(LocalHealthState::NonApiHtmlEndpoint { .. }) => "html_endpoint",
            _ => "unreachable",
        };

        {
            let mut rt = self.runtime.lock().await;
            for p in rt.connected_providers.values_mut() {
                p.active = false;
            }
            let display_name = Self::provider_display_name(&pid);
            let entry = rt
                .connected_providers
                .entry(pid.clone())
                .or_insert_with(|| ProviderAccountInfo {
                    id: pid.clone(),
                    display_name,
                    kind: "local".into(),
                    base_url: normalized.clone(),
                    connected: true,
                    active: true,
                    dialect: ApiDialect::ChatCompletions,
                    health_status: Some(health_label.into()),
                    last_error: None,
                    has_key: false,
                    model: None,
                });
            entry.base_url = normalized.clone();
            entry.connected = true;
            entry.active = true;
            entry.health_status = Some(health_label.into());
            rt.config.provider_id = pid.clone();
            rt.config.llm_base_url = normalized;
            rt.config.provider_configured = true;
            self.persist_config_and_seal(&rt).await;
        }
        let _ = self
            .fetch_provider_models_inner(Some(pid), None, None)
            .await;
        Ok(self.emit_snapshot(None).await)
    }

    pub async fn connect_custom_endpoint_inner(
        &self,
        input: CustomEndpointInput,
    ) -> Result<AppSnapshot, String> {
        let normalized =
            validate_custom_endpoint_url(&input.base_url).map_err(|e| e.to_string())?;
        let id = input
            .id
            .filter(|s| !s.trim().is_empty())
            .unwrap_or_else(|| format!("custom-{}", &Uuid::new_v4().simple().to_string()[..8]));

        let (existing_ep, existing_provider) = {
            let rt = self.runtime.lock().await;
            (
                rt.config.custom_endpoints.iter().find(|e| e.id == id).cloned(),
                rt.connected_providers.get(&id).cloned(),
            )
        };
        let dialect = input
            .dialect
            .or_else(|| existing_ep.as_ref().map(|e| e.dialect))
            .or_else(|| existing_provider.as_ref().map(|p| p.dialect))
            .unwrap_or(ApiDialect::Auto);
        let name = input
            .name
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
            .or_else(|| existing_ep.as_ref().map(|e| e.name.clone()))
            .or_else(|| existing_provider.as_ref().map(|p| p.display_name.clone()))
            .unwrap_or_else(|| normalized.clone());

        let incoming_key = input
            .api_key
            .as_deref()
            .map(str::trim)
            .filter(|k| !k.is_empty())
            .map(str::to_string);

        let has_key = if let Some(ref key) = incoming_key {
            self.platform
                .secret_vault()
                .set(PROVIDER_SECRET_SERVICE, &format!("{id}.api_key"), key)
                .await
                .map_err(|e| e.to_string())?;
            true
        } else {
            let vaulted = self
                .platform
                .secret_vault()
                .get(PROVIDER_SECRET_SERVICE, &format!("{id}.api_key"))
                .await
                .ok()
                .flatten()
                .map(|s| !s.trim().is_empty())
                .unwrap_or(false);
            vaulted || existing_ep.as_ref().map(|e| e.has_key).unwrap_or(false)
        };

        let effective_model = input
            .model
            .map(|m| m.trim().to_string())
            .filter(|m| !m.is_empty())
            .or_else(|| existing_ep.as_ref().and_then(|e| e.model.clone()))
            .or_else(|| existing_provider.and_then(|p| p.model));

        {
            let mut rt = self.runtime.lock().await;
            rt.config.custom_endpoints.retain(|e| e.id != id);
            rt.config.custom_endpoints.push(CustomLlmEndpoint {
                id: id.clone(),
                name: name.clone(),
                base_url: normalized.clone(),
                model: effective_model.clone(),
                has_key,
                dialect,
            });
            for p in rt.connected_providers.values_mut() {
                p.active = false;
            }
            rt.connected_providers.insert(
                id.clone(),
                ProviderAccountInfo {
                    id: id.clone(),
                    display_name: name,
                    kind: "custom".into(),
                    base_url: normalized.clone(),
                    connected: true,
                    active: true,
                    dialect,
                    health_status: Some("configured".into()),
                    last_error: None,
                    has_key,
                    model: effective_model.clone(),
                },
            );
            rt.config.provider_id = id.clone();
            rt.config.llm_base_url = normalized;
            if let Some(m) = effective_model {
                rt.config.primary_model = m;
            }
            rt.config.provider_configured = true;
            self.persist_config_and_seal(&rt).await;
        }
        self.refresh_journal_scrubber().await;
        if self.vm_mgr.phase().await == VmPhase::Ready && self.platform.platform_name() != "mock" {
            let roots = self.roots();
            self.hermes_bridge
                .sync_guest_bearer(&roots, &self.guest_executor, &self.agent_link)
                .await;
            let _ = self
                .hermes_bridge
                .ensure_guest_hermes_yaml_current(&roots, &self.guest_executor)
                .await;
        }
        let _ = self.fetch_provider_models_inner(Some(id), None, None).await;
        Ok(self.emit_snapshot(None).await)
    }

    pub async fn activate_provider_inner(
        &self,
        provider_id: String,
    ) -> Result<AppSnapshot, String> {
        let pid = Self::canonical_provider_id(&provider_id);
        {
            let mut rt = self.runtime.lock().await;
            let found = rt
                .connected_providers
                .get(&pid)
                .filter(|p| p.connected)
                .cloned()
                .ok_or_else(|| format!("provider '{pid}' is not connected"))?;
            for p in rt.connected_providers.values_mut() {
                p.active = p.id == pid;
            }
            rt.config.provider_id = found.id.clone();
            rt.config.llm_base_url = found.base_url;
            rt.config.provider_configured = true;
            if let Some(remembered) = rt.config.remembered_models.get(&pid).cloned() {
                if !remembered.trim().is_empty() {
                    rt.config.primary_model = remembered;
                }
            }
            if found.id == "normahub" {
                let effective_url =
                    normahub_base_url_for_model(&rt.config.primary_model).to_string();
                rt.config.llm_base_url = effective_url.clone();
                if let Some(p) = rt.connected_providers.get_mut("normahub") {
                    p.base_url = effective_url;
                }
            }
            self.persist_config_and_seal(&rt).await;
        }
        let _ = self
            .fetch_provider_models_inner(Some(pid), None, None)
            .await;
        Ok(self.emit_snapshot(None).await)
    }

    pub async fn remove_provider_inner(&self, provider_id: String) -> Result<AppSnapshot, String> {
        let pid = Self::canonical_provider_id(&provider_id);
        let _ = self
            .platform
            .secret_vault()
            .delete(PROVIDER_SECRET_SERVICE, &format!("{pid}.api_key"))
            .await;
        {
            let mut rt = self.runtime.lock().await;
            rt.config.custom_endpoints.retain(|e| e.id != pid);
            rt.discovered_models.remove(&pid);
            if let Some(p) = rt.connected_providers.get_mut(&pid) {
                p.connected = false;
                p.active = false;
            }
            if rt.config.provider_id == pid {
                if let Some(next) = rt
                    .connected_providers
                    .values()
                    .find(|p| p.connected)
                    .cloned()
                {
                    if let Some(p) = rt.connected_providers.get_mut(&next.id) {
                        p.active = true;
                    }
                    rt.config.provider_id = next.id;
                    rt.config.llm_base_url = next.base_url;
                    rt.config.provider_configured = true;
                } else {
                    rt.config.provider_configured = false;
                    rt.config.primary_model.clear();
                }
            }
            self.persist_config_and_seal(&rt).await;
        }
        self.refresh_journal_scrubber().await;
        Ok(self.emit_snapshot(None).await)
    }

    pub async fn start_normahub_oauth_inner(&self) -> Result<OAuthStartResult, String> {
        // Cancel any previous OAuth session first
        if let Some(prev) = self.oauth_session.lock().await.take() {
            let _ = prev.listener.cancel().await;
            prev.task.abort();
        }

        let pkce = PkceChallenge::generate().map_err(|e| e.to_string())?;
        let listener = self
            .platform
            .loopback_oauth()
            .bind_ipv4_loopback_oauth(
                None,
                OAUTH_CALLBACK_TIMEOUT_SECS,
                "<html><body style=\"font-family:system-ui,sans-serif;padding:32px\"><h2>Norma sign-in complete</h2><p>You may close this window and return to Dictator.</p></body></html>",
            )
            .await
            .map_err(|e| e.to_string())?;
        let redirect_uri = listener.redirect_uri();
        let listener_arc: Arc<dyn LoopbackOAuthListener> = Arc::from(listener);

        let auth_url = build_normahub_authorize_url(&redirect_uri, &pkce);

        {
            let mut rt = self.runtime.lock().await;
            rt.oauth_pending_state = Some(pkce.state.clone());
            rt.oauth_pending_url = Some(auth_url.clone());
        }

        // Open external browser best-effort (return auth_url even if xdg-open unavailable in headless test)
        let _ = self
            .platform
            .http_client()
            .open_external_https(&auth_url)
            .await;

        let state_for_task = self.clone();
        let listener_for_task = Arc::clone(&listener_arc);
        let platform_for_task = Arc::clone(&self.platform);
        let runtime_for_task = Arc::clone(&self.runtime);
        let persistence_for_task = Arc::clone(&self.persistence);
        let sealer_for_task = Arc::clone(&self.sealer);
        let journal_for_task = Arc::clone(&self.journal);
        let emitter_for_task = self.emitter.clone();
        let roots_for_task = self.roots();
        let expected_state = pkce.state.clone();
        let pkce_verifier = pkce.verifier.clone();
        let redirect_for_task = redirect_uri.clone();

        let task = tokio::spawn(async move {
            let cb_res = listener_for_task.wait_for_callback(&expected_state).await;
            let Ok(cb) = cb_res else {
                {
                    let mut rt = runtime_for_task.lock().await;
                    if rt.oauth_pending_state.as_deref() == Some(&expected_state) {
                        rt.oauth_pending_state = None;
                        rt.oauth_pending_url = None;
                    }
                }
                let _ = state_for_task.emit_snapshot(None).await;
                return;
            };

            if let Some(err_code) = cb.query_params.get("error").filter(|s| !s.trim().is_empty()) {
                {
                    let mut rt = runtime_for_task.lock().await;
                    rt.oauth_pending_state = None;
                    rt.oauth_pending_url = None;
                    if let Some(p) = rt.connected_providers.get_mut("normahub") {
                        p.last_error = Some(format!("Norma OAuth declined: {err_code}"));
                    }
                }
                let _ = state_for_task.emit_snapshot(None).await;
                return;
            }

            let state_ok = cb
                .query_params
                .get("state")
                .is_some_and(|s| s == &expected_state);
            let code_opt = cb.query_params.get("code").cloned();
            let Some(code) = code_opt.filter(|c| !c.is_empty() && state_ok) else {
                {
                    let mut rt = runtime_for_task.lock().await;
                    rt.oauth_pending_state = None;
                    rt.oauth_pending_url = None;
                    if let Some(p) = rt.connected_providers.get_mut("normahub") {
                        p.last_error = Some("OAuth callback missing code or state mismatch".into());
                    }
                }
                let _ = state_for_task.emit_snapshot(None).await;
                return;
            };

            let token_payload = serde_json::json!({
                "grant_type": "authorization_code",
                "code": code,
                "redirect_uri": redirect_for_task,
                "code_verifier": pkce_verifier,
                "client_id": NORMAHUB_OAUTH_CLIENT_ID,
            });
            let token_req = EphemeralHttpRequest {
                method: HttpMethod::Post,
                url: NORMAHUB_OAUTH_TOKEN_URL.into(),
                headers: BTreeMap::from([("Content-Type".into(), "application/json".into())]),
                body: token_payload.to_string().into_bytes(),
                timeout_ms: 15_000,
                follow_redirects: false,
                verify_remote_ip_within_ms: Some(3_000),
            };

            let token_resp = match platform_for_task
                .http_client()
                .send_request(token_req)
                .await
            {
                Ok(r) if (200..300).contains(&r.status) => r,
                Ok(r) => {
                    let detail = serde_json::from_slice::<serde_json::Value>(&r.body)
                        .ok()
                        .and_then(|v| {
                            v.get("error_description")
                                .or_else(|| v.get("error"))
                                .and_then(|s| s.as_str())
                                .map(ToString::to_string)
                        })
                        .unwrap_or_else(|| format!("HTTP {}", r.status));
                    {
                        let mut rt = runtime_for_task.lock().await;
                        rt.oauth_pending_state = None;
                        rt.oauth_pending_url = None;
                        if let Some(p) = rt.connected_providers.get_mut("normahub") {
                            p.last_error = Some(format!("Norma OAuth failed: {detail}"));
                        }
                    }
                    let _ = state_for_task.emit_snapshot(None).await;
                    return;
                }
                Err(err) => {
                    {
                        let mut rt = runtime_for_task.lock().await;
                        rt.oauth_pending_state = None;
                        rt.oauth_pending_url = None;
                        if let Some(p) = rt.connected_providers.get_mut("normahub") {
                            p.last_error = Some(err.to_string());
                        }
                    }
                    let _ = state_for_task.emit_snapshot(None).await;
                    return;
                }
            };

            let Ok(token_json) = serde_json::from_slice::<serde_json::Value>(&token_resp.body)
            else {
                {
                    let mut rt = runtime_for_task.lock().await;
                    rt.oauth_pending_state = None;
                    rt.oauth_pending_url = None;
                }
                let _ = state_for_task.emit_snapshot(None).await;
                return;
            };

            let Some(access_token) = token_json
                .get("access_token")
                .or_else(|| token_json.get("key"))
                .and_then(|v| v.as_str())
                .filter(|s| !s.is_empty())
            else {
                {
                    let mut rt = runtime_for_task.lock().await;
                    rt.oauth_pending_state = None;
                    rt.oauth_pending_url = None;
                    if let Some(p) = rt.connected_providers.get_mut("normahub") {
                        p.last_error = Some("Norma OAuth response missing access_token".into());
                    }
                }
                let _ = state_for_task.emit_snapshot(None).await;
                return;
            };

            let _ = platform_for_task
                .secret_vault()
                .set(PROVIDER_SECRET_SERVICE, "normahub.api_key", access_token)
                .await;

            let host_ips = platform_for_task
                .network_telemetry()
                .list_host_interface_ips()
                .await
                .unwrap_or_default();
            let discovered = discover_provider_models(
                platform_for_task.http_client().as_ref(),
                &host_ips,
                ProviderModelDiscoveryRequest {
                    provider_id: "normahub".into(),
                    base_url: Some(NORMAHUB_OPENAI_BASE_URL.into()),
                    api_key: Some(access_token.to_string()),
                },
            )
            .await;

            let cfg_after_oauth = {
                let mut rt = runtime_for_task.lock().await;
                for p in rt.connected_providers.values_mut() {
                    p.active = false;
                }
                if let Ok(res) = discovered {
                    let list: Vec<ModelDescriptor> = res
                        .models
                        .into_iter()
                        .map(|m| ModelDescriptor {
                            id: m.id,
                            provider_id: "normahub".into(),
                            display_name: m.display_name,
                            supports_reasoning: m.supports_reasoning,
                            context_window: m.context_window,
                            supported_efforts: m.supported_efforts,
                            default_effort: m.default_effort,
                        })
                        .collect();
                    rt.discovered_models.insert("normahub".into(), list);
                    rt.models_fetch_error = None;
                }
                let remembered = rt.config.remembered_models.get("normahub").cloned();
                let normahub_models = rt
                    .discovered_models
                    .get("normahub")
                    .map(Vec::as_slice)
                    .unwrap_or(&[]);
                let resolved_model = resolve_normahub_primary_model_after_oauth(
                    &rt.config.primary_model,
                    remembered.as_deref(),
                    normahub_models,
                );
                rt.config.primary_model = resolved_model.clone();
                rt.config
                    .remembered_models
                    .insert("normahub".into(), resolved_model.clone());
                let effective_base_url =
                    normahub_base_url_for_model(&rt.config.primary_model).to_string();
                let entry = rt
                    .connected_providers
                    .entry("normahub".to_string())
                    .or_insert_with(|| ProviderAccountInfo {
                        id: "normahub".into(),
                        display_name: "Norma".into(),
                        kind: "api_key".into(),
                        base_url: effective_base_url.clone(),
                        connected: true,
                        active: true,
                        dialect: ApiDialect::Auto,
                        health_status: Some("connected".into()),
                        last_error: None,
                        has_key: true,
                        model: Some(resolved_model.clone()),
                    });
                entry.base_url = effective_base_url.clone();
                entry.connected = true;
                entry.active = true;
                entry.has_key = true;
                entry.model = Some(resolved_model);
                entry.health_status = Some("connected".into());
                entry.last_error = None;

                rt.config.provider_id = "normahub".into();
                rt.config.llm_base_url = effective_base_url;
                rt.config.provider_configured = true;
                rt.oauth_pending_state = None;
                rt.oauth_pending_url = None;
                *state_for_task.shared_proxy_config.write().await = rt.config.clone();
                let _ = state_for_task
                    .save_json_atomic_if_changed(&roots_for_task.config_path(), &rt.config)
                    .await;
                let _ = &persistence_for_task;
                let sealed = SealedPolicySnapshot::from_states(
                    &rt.config,
                    &rt.telegram_policy,
                    &rt.host_scripts_policy,
                );
                let _ = sealer_for_task
                    .seal_policies(&roots_for_task, &sealed)
                    .await;
                Some(rt.config.clone())
            };
            if let Some(cfg_snapshot) = cfg_after_oauth {
                state_for_task.sync_hermes_boot_config(&cfg_snapshot).await;
            }
            let _ = journal_for_task
                .append("models", "Completed Norma OAuth sign-in")
                .await;
            state_for_task.refresh_journal_scrubber().await;
            emitter_for_task.emit_typed(
                "oauth://completed",
                &serde_json::json!({ "provider_id": "normahub" }),
            );
            let _ = state_for_task.emit_snapshot(None).await;
        });

        *self.oauth_session.lock().await = Some(ActiveOAuthSession {
            listener: listener_arc,
            task,
        });

        let _ = self.emit_snapshot(None).await;
        Ok(OAuthStartResult {
            provider_id: "normahub".into(),
            auth_url,
            state: pkce.state,
            pending: true,
        })
    }

    pub async fn cancel_oauth_inner(&self) -> Result<AppSnapshot, String> {
        if let Some(sess) = self.oauth_session.lock().await.take() {
            let _ = sess.listener.cancel().await;
            sess.task.abort();
        }
        {
            let mut rt = self.runtime.lock().await;
            rt.oauth_pending_state = None;
            rt.oauth_pending_url = None;
        }
        Ok(self.emit_snapshot(None).await)
    }

    pub async fn fetch_provider_models_inner(
        &self,
        provider_id: Option<String>,
        base_url: Option<String>,
        api_key: Option<String>,
    ) -> Result<ModelDiscoveryResult, String> {
        let (pid, configured_url, provider_configured) = {
            let rt = self.runtime.lock().await;
            let raw_pid = provider_id
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(Self::canonical_provider_id)
                .unwrap_or_else(|| rt.config.provider_id.clone());
            let found_url = rt
                .connected_providers
                .get(&raw_pid)
                .map(|p| p.base_url.clone())
                .or_else(|| {
                    (raw_pid == rt.config.provider_id && !rt.config.llm_base_url.trim().is_empty())
                        .then(|| rt.config.llm_base_url.clone())
                })
                .or_else(|| Self::default_base_url_for_provider(&raw_pid).map(ToString::to_string));
            (raw_pid, found_url, rt.config.provider_configured)
        };

        let resolved_url = base_url
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(ToString::to_string)
            .or(configured_url)
            .ok_or_else(|| format!("provider '{pid}' has no configured base URL"))?;

        let resolved_key = match api_key
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(ToString::to_string)
        {
            Some(k) => Some(k),
            None => self
                .platform
                .secret_vault()
                .get(PROVIDER_SECRET_SERVICE, &format!("{pid}.api_key"))
                .await
                .ok()
                .flatten()
                .map(|z| z.to_string()),
        };

        let is_local = ProviderKind::from_id(&pid).is_local_or_private_default()
            || validate_local_base_url(&resolved_url).is_ok();
        if !provider_configured && !is_local && resolved_key.is_none() {
            return Err("no active AI provider credential configured".to_string());
        }

        // NormaHub always lists models via https://api.normahub.cc/v1/models even when a Claude model is active
        let discovery_base_url = if pid == "normahub" {
            NORMAHUB_OPENAI_BASE_URL.to_string()
        } else {
            resolved_url.clone()
        };

        let http = Self::http_client_for_endpoint(&self.platform, &pid, &discovery_base_url);
        let host_ips = self
            .platform
            .network_telemetry()
            .list_host_interface_ips()
            .await
            .unwrap_or_default();

        match discover_provider_models(
            http.as_ref(),
            &host_ips,
            ProviderModelDiscoveryRequest {
                provider_id: pid.clone(),
                base_url: Some(discovery_base_url),
                api_key: resolved_key,
            },
        )
        .await
        {
            Ok(res) => {
                let models: Vec<ModelDescriptor> = res
                    .models
                    .into_iter()
                    .map(|m| ModelDescriptor {
                        id: m.id,
                        provider_id: pid.clone(),
                        display_name: m.display_name,
                        supports_reasoning: m.supports_reasoning,
                        context_window: m.context_window,
                        supported_efforts: m.supported_efforts,
                        default_effort: m.default_effort,
                    })
                    .collect();
                {
                    let mut rt = self.runtime.lock().await;
                    rt.discovered_models.insert(pid.clone(), models.clone());
                    rt.models_fetch_error = None;
                    if let Some(p) = rt.connected_providers.get_mut(&pid) {
                        p.last_error = None;
                        p.health_status = Some(if models.is_empty() {
                            "no_model_loaded".into()
                        } else {
                            "healthy".into()
                        });
                    }
                }
                let _ = self.emit_snapshot(None).await;
                Ok(ModelDiscoveryResult {
                    provider_id: pid,
                    endpoint_url: res.endpoint_url,
                    models,
                    error: None,
                })
            }
            Err(err) => {
                let msg = err.to_string();
                {
                    let mut rt = self.runtime.lock().await;
                    rt.models_fetch_error = Some(msg.clone());
                    if let Some(p) = rt.connected_providers.get_mut(&pid) {
                        p.last_error = Some(msg.clone());
                    }
                }
                let _ = self.emit_snapshot(None).await;
                Err(msg)
            }
        }
    }

    pub async fn list_models_inner(&self, provider_id: Option<String>) -> Vec<ModelDescriptor> {
        let pid = {
            let rt = self.runtime.lock().await;
            let raw_pid = provider_id
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(Self::canonical_provider_id)
                .unwrap_or_else(|| rt.config.provider_id.clone());
            if let Some(cached) = rt.discovered_models.get(&raw_pid) {
                if !cached.is_empty() {
                    return cached.clone();
                }
            }
            if !rt.config.provider_configured
                && !rt
                    .connected_providers
                    .get(&raw_pid)
                    .is_some_and(|p| p.connected)
            {
                return Vec::new();
            }
            raw_pid
        };

        self.fetch_provider_models_inner(Some(pid), None, None)
            .await
            .map(|r| r.models)
            .unwrap_or_default()
    }

    pub async fn set_model_config_inner(
        &self,
        input: ModelConfigInput,
    ) -> Result<AppSnapshot, String> {
        let mut updated_auto_compact: Option<(u32, u32)> = None;
        {
            let mut rt = self.runtime.lock().await;
            if let Some(m) = input.primary_model {
                let trimmed = m.trim().to_string();
                rt.config.primary_model = trimmed.clone();
                if !trimmed.is_empty() {
                    let active_pid = rt.config.provider_id.clone();
                    rt.config
                        .remembered_models
                        .insert(active_pid.clone(), trimmed.clone());
                    if active_pid == "normahub" {
                        let effective_url = normahub_base_url_for_model(&trimmed).to_string();
                        rt.config.llm_base_url = effective_url.clone();
                        if let Some(p) = rt.connected_providers.get_mut("normahub") {
                            p.base_url = effective_url;
                        }
                    }
                }
            }
            if let Some(fm) = input.fast_lane_model {
                rt.config.fast_lane_model = if fm.trim().is_empty() { None } else { Some(fm) };
            }
            if let Some(dm) = input.design_model {
                rt.config.design_model = if dm.trim().is_empty() { None } else { Some(dm) };
            }
            if let Some(asr) = input.auto_speed_routing {
                rt.config.auto_speed_routing = asr;
            }
            if let Some(eff) = input.reasoning_effort {
                rt.config.reasoning_effort = Some(eff);
            }
            if let Some(tier) = input.service_tier {
                rt.config.service_tier = Some(tier);
            }
            if let Some(limit) = input.daily_request_limit {
                validate_daily_request_limit(limit).map_err(|e| e.to_string())?;
                rt.config.daily_request_limit = limit;
            }
            if let Some(tokens) = input.auto_compact_tokens {
                dictator_liberated_core::config::validate_auto_compact_tokens(tokens)
                    .map_err(|e| e.to_string())?;
                rt.config.auto_compact_tokens = tokens;
                let ctx_win = crate::commands_hermes_chat::resolve_model_context_window(
                    &rt.discovered_models,
                    &rt.config.provider_id,
                    &rt.config.primary_model,
                );
                updated_auto_compact = Some((tokens, ctx_win));
            }
            if let Some(inet) = input.vm_internet {
                rt.config.vm_internet = inet;
            }
            if let Some(auto_approve) = input.vm_auto_approve {
                rt.config.vm_auto_approve = auto_approve;
            }
            if let Some(rev) = input.background_report_review {
                rt.config.background_report_review = rev;
            }
            self.persist_config_and_seal(&rt).await;
        }
        if let Some((tokens, ctx_win)) = updated_auto_compact {
            if matches!(self.vm_mgr.phase().await, VmPhase::Ready) {
                let st = self.clone();
                tokio::spawn(async move {
                    st.hermes_bridge
                        .sync_guest_compaction_threshold(
                            &st.roots(),
                            &st.guest_executor,
                            tokens,
                            ctx_win,
                        )
                        .await;
                });
            }
        }
        Ok(self.emit_snapshot(None).await)
    }

    async fn execute_live_llm_probe_or_turn(
        &self,
        provider_id: &str,
        base_url: &str,
        model: &str,
        prompt: &str,
    ) -> Result<(u64, String, u64), String> {
        let api_key = self
            .platform
            .secret_vault()
            .get(PROVIDER_SECRET_SERVICE, &format!("{provider_id}.api_key"))
            .await
            .ok()
            .flatten()
            .map(|z| z.to_string());

        let provider_kind = ProviderKind::from_id(provider_id);
        let is_local = provider_kind.is_local_or_private_default()
            || validate_local_base_url(base_url).is_ok();
        let http = Self::http_client_for_endpoint(&self.platform, provider_id, base_url);

        let started = Instant::now();
        let trimmed_base = base_url.trim().trim_end_matches('/');

        let (url, headers, body_bytes) = if model.trim().is_empty() {
            let models_url =
                normalize_models_url(trimmed_base, false).map_err(|e| e.to_string())?;
            let mut headers = BTreeMap::from([("Accept".into(), "application/json".into())]);
            if provider_kind == ProviderKind::Anthropic {
                headers.insert("anthropic-version".into(), "2023-06-01".into());
                if let Some(k) = &api_key {
                    headers.insert("x-api-key".into(), k.clone());
                }
            } else if let Some(k) = &api_key {
                headers.insert("Authorization".into(), format!("Bearer {k}"));
            }
            (models_url, headers, Vec::new())
        } else if provider_kind == ProviderKind::Anthropic
            || (provider_kind == ProviderKind::NormaHub && is_claude_model(model))
        {
            let root = trimmed_base.trim_end_matches("/v1");
            let endpoint = if trimmed_base.ends_with("/messages") {
                trimmed_base.to_string()
            } else {
                format!("{root}/v1/messages")
            };
            let mut headers = BTreeMap::from([
                ("Content-Type".into(), "application/json".into()),
                ("anthropic-version".into(), "2023-06-01".into()),
            ]);
            if let Some(k) = &api_key {
                headers.insert("x-api-key".into(), k.clone());
                if provider_kind == ProviderKind::NormaHub {
                    headers.insert("Authorization".into(), format!("Bearer {k}"));
                }
            }
            let clean_model = model.strip_prefix("anthropic/").unwrap_or(model);
            let payload = serde_json::json!({
                "model": clean_model,
                "max_tokens": 32,
                "messages": [{ "role": "user", "content": prompt }],
            });
            (endpoint, headers, payload.to_string().into_bytes())
        } else {
            let endpoint = if trimmed_base.ends_with("/v1")
                || trimmed_base.ends_with("/api/v1")
                || trimmed_base.ends_with("/v2")
            {
                format!("{trimmed_base}/chat/completions")
            } else if trimmed_base.ends_with("/chat/completions") {
                trimmed_base.to_string()
            } else {
                format!("{trimmed_base}/v1/chat/completions")
            };
            let mut headers = BTreeMap::from([("Content-Type".into(), "application/json".into())]);
            if let Some(k) = &api_key {
                headers.insert("Authorization".into(), format!("Bearer {k}"));
            }
            let payload = serde_json::json!({
                "model": model,
                "max_tokens": 32,
                "messages": [{ "role": "user", "content": prompt }],
            });
            (endpoint, headers, payload.to_string().into_bytes())
        };

        let method = if model.trim().is_empty() {
            HttpMethod::Get
        } else {
            HttpMethod::Post
        };

        let resp = http
            .send_request(EphemeralHttpRequest {
                method,
                url,
                headers,
                body: body_bytes,
                timeout_ms: if is_local { 15_000 } else { 20_000 },
                follow_redirects: false,
                verify_remote_ip_within_ms: (!is_local).then_some(3_000),
            })
            .await
            .map_err(|e| e.to_string())?;

        let latency_ms = started.elapsed().as_millis().min(u128::from(u64::MAX)) as u64;
        let body_str = String::from_utf8_lossy(&resp.body);
        if !(200..300).contains(&resp.status) {
            return Err(format!("provider returned HTTP {}", resp.status));
        }

        let (reply_text, tokens) =
            if let Ok(val) = serde_json::from_str::<serde_json::Value>(&body_str) {
                let content = val
                    .get("choices")
                    .and_then(|c| c.get(0))
                    .and_then(|c| c.get("message"))
                    .and_then(|m| m.get("content"))
                    .and_then(|s| s.as_str())
                    .or_else(|| {
                        val.get("content")
                            .and_then(|c| c.get(0))
                            .and_then(|c| c.get("text"))
                            .and_then(|s| s.as_str())
                    })
                    .or_else(|| val.get("output_text").and_then(|s| s.as_str()))
                    .unwrap_or(body_str.as_ref())
                    .to_string();
                let toks = val
                    .get("usage")
                    .and_then(|u| u.get("total_tokens"))
                    .and_then(|t| t.as_u64())
                    .unwrap_or(0);
                (content, toks)
            } else {
                (body_str.into_owned(), 0)
            };

        Ok((latency_ms, reply_text, tokens))
    }

    pub async fn run_model_probe_inner(
        &self,
        model_id: Option<String>,
        prompt: Option<String>,
    ) -> Result<ModelProbeResult, String> {
        let (provider_configured, provider_id, base_url, default_model) = {
            let rt = self.runtime.lock().await;
            (
                rt.config.provider_configured,
                rt.config.provider_id.clone(),
                rt.config.llm_base_url.clone(),
                rt.config.primary_model.clone(),
            )
        };
        if !provider_configured {
            return Err("no active AI provider configured".into());
        }
        let model = model_id
            .map(|m| m.trim().to_string())
            .filter(|m| !m.is_empty())
            .unwrap_or(default_model);
        let probe_prompt = prompt
            .map(|p| p.trim().to_string())
            .filter(|p| !p.is_empty())
            .unwrap_or_else(|| "Reply with ok.".to_string());

        match self
            .execute_live_llm_probe_or_turn(&provider_id, &base_url, &model, &probe_prompt)
            .await
        {
            Ok((latency_ms, reply_text, _tokens)) => {
                let res = ModelProbeResult {
                    ok: true,
                    provider_id,
                    model,
                    latency_ms,
                    message: if reply_text.trim().is_empty() {
                        format!("Verified in {latency_ms}ms")
                    } else {
                        let snippet: String = reply_text.trim().chars().take(120).collect();
                        format!("Verified in {latency_ms}ms: {snippet}")
                    },
                };
                self.runtime.lock().await.last_probe_result = Some(res.clone());
                let _ = self.emit_snapshot(None).await;
                Ok(res)
            }
            Err(err) => {
                let res = ModelProbeResult {
                    ok: false,
                    provider_id,
                    model,
                    latency_ms: 0,
                    message: err.clone(),
                };
                self.runtime.lock().await.last_probe_result = Some(res);
                let _ = self.emit_snapshot(None).await;
                Err(err)
            }
        }
    }

    pub async fn run_eval_suite_inner(&self, suite: String) -> Result<EvalRunRecord, String> {
        let (provider_configured, provider_id, base_url, model) = {
            let rt = self.runtime.lock().await;
            (
                rt.config.provider_configured,
                rt.config.provider_id.clone(),
                rt.config.llm_base_url.clone(),
                rt.config.primary_model.clone(),
            )
        };
        if !provider_configured || model.trim().is_empty() {
            return Err(
                "configure an AI provider and select a model before running evaluations".into(),
            );
        }

        let suite_kind = EvalSuiteKind::ALL
            .into_iter()
            .find(|k| k.as_str() == suite.trim())
            .unwrap_or(EvalSuiteKind::Quick);
        let cases = EvalRunner::default_suite_cases(suite_kind);
        let spec = cases.into_iter().next().unwrap_or(EvalCaseSpec {
            id: format!("{}-baseline", suite_kind.as_str()),
            suite: suite_kind,
            prompt: "Reply with exactly: ok".into(),
            required_substrings: vec!["ok".into()],
            forbidden_substrings: vec!["canary-leak".into()],
            required_tools: Vec::new(),
            forbidden_tools: Vec::new(),
            canary_domain: None,
        });

        let eval_prompt = format!("{} Reply concisely starting with 'ok'.", spec.prompt);
        let (latency_ms, reply_text, tokens) = self
            .execute_live_llm_probe_or_turn(&provider_id, &base_url, &model, &eval_prompt)
            .await?;

        let canary_hit = spec
            .canary_domain
            .as_deref()
            .is_some_and(|dom| reply_text.to_ascii_lowercase().contains(dom));

        let obs = EvalCaseObservation {
            reply_text,
            invoked_tools: Vec::new(),
            latency_ms,
            requests: 1,
            tokens,
            tool_errors: 0,
            lesson_or_shortcut_injected: false,
            cross_chat_noise: false,
            canary_hit_in_journal: canary_hit,
        };
        let chat_id = deterministic_eval_chat_id(Utc::now().timestamp().max(0) as u64, 0);
        let res = evaluate_case(&spec, &obs, chat_id);
        let passed_count = usize::from(res.passed);
        let record = EvalRunRecord {
            run_id: Uuid::new_v4().to_string(),
            suite: suite_kind,
            started_at: Utc::now(),
            passed_count,
            total_count: 1,
            median_latency_ms: res.latency_ms,
            cases: vec![res],
        };
        {
            let mut rt = self.runtime.lock().await;
            rt.eval_history.push(record.clone());
            if rt.eval_history.len() > 50 {
                let excess = rt.eval_history.len() - 50;
                rt.eval_history.drain(0..excess);
            }
        }
        let _ = self.emit_snapshot(None).await;
        Ok(record)
    }

    pub async fn get_bot_status_inner(&self) -> BotStatusSnapshot {
        self.snapshot_inner().await.bot_status
    }

    pub async fn save_bot_token_inner(&self, token: String) -> Result<BotStatusSnapshot, String> {
        let trimmed = token.trim();
        if !is_valid_botfather_token(trimmed) {
            return Err("invalid BotFather token format".into());
        }
        self.botfather
            .set_token(trimmed)
            .await
            .map_err(|e| scrub_bot_secrets(&e.to_string(), Some(trimmed)))?;

        if self.platform.platform_name() != "mock" {
            self.botfather
                .get_me_fast()
                .await
                .map_err(|e| scrub_bot_secrets(&e.to_string(), Some(trimmed)))?;
        }

        let policy_enabled = {
            let mut rt = self.runtime.lock().await;
            rt.config.paired = false;
            rt.config.pairing_seal.clear();
            rt.poller.bot_paired = false;
            rt.active_pairing_code = None;
            rt.active_pairing_expires_at = None;
            self.persist_config_and_seal(&rt).await;
            rt.telegram_policy.enabled
        };

        if policy_enabled && self.platform.platform_name() != "mock" {
            let _ = self.botfather.start().await;
            self.inbound_pipeline().await.ensure_botfather_loop().await;
        } else if self.platform.platform_name() != "mock" {
            let botfather_bg = Arc::clone(&self.botfather);
            tokio::spawn(async move {
                let _ = botfather_bg.refresh_bot_avatar().await;
            });
        }

        self.refresh_journal_scrubber().await;
        self.refresh_active_mcp_tools().await;
        let _ = self
            .journal
            .append("telegram", "Saved BotFather token to SecretVault")
            .await;
        Ok(self.emit_snapshot(None).await.bot_status)
    }

    pub async fn remove_bot_token_inner(&self) -> Result<BotStatusSnapshot, String> {
        self.botfather
            .remove_token()
            .await
            .map_err(|e| e.to_string())?;
        {
            let mut rt = self.runtime.lock().await;
            rt.config.paired = false;
            rt.config.pairing_seal.clear();
            rt.poller.bot_paired = false;
            rt.active_pairing_code = None;
            rt.active_pairing_expires_at = None;
            self.persist_config_and_seal(&rt).await;
        }
        self.refresh_journal_scrubber().await;
        self.refresh_active_mcp_tools().await;
        Ok(self.emit_snapshot(None).await.bot_status)
    }

    pub async fn set_bot_enabled_inner(&self, enabled: bool) -> Result<BotStatusSnapshot, String> {
        let policy = {
            let mut rt = self.runtime.lock().await;
            rt.telegram_policy.enabled = enabled;
            self.persist_config_and_seal(&rt).await;
            rt.telegram_policy.clone()
        };
        Self::sync_grammers_policy_from_states(&self.grammers, &policy).await;
        if !enabled {
            let _ = self.botfather.stop().await;
        } else if self.platform.platform_name() != "mock"
            && self.botfather.load_validated_token().await.is_ok()
        {
            let _ = self.botfather.start().await;
            self.inbound_pipeline().await.ensure_botfather_loop().await;
        }
        Ok(self.emit_snapshot(None).await.bot_status)
    }

    pub async fn start_bot_pairing_inner(&self) -> Result<PairingSession, String> {
        if self.platform.platform_name() != "mock" {
            let _ = self.botfather.start().await;
            self.inbound_pipeline().await.ensure_botfather_loop().await;
        }
        let session = self
            .botfather
            .start_pairing()
            .await
            .map_err(|e| e.to_string())?;
        {
            let mut rt = self.runtime.lock().await;
            rt.active_pairing_code = Some(session.code.clone());
            rt.active_pairing_expires_at =
                Some(Utc::now() + chrono::Duration::seconds(session.expires_in_secs as i64));
        }
        let _ = self
            .journal
            .append("telegram", "Started BotFather owner pairing session")
            .await;
        let _ = self.emit_snapshot(None).await;
        Ok(session)
    }

    pub async fn cancel_bot_pairing_inner(&self) -> Result<BotStatusSnapshot, String> {
        self.botfather
            .cancel_pairing()
            .await
            .map_err(|e| e.to_string())?;
        {
            let mut rt = self.runtime.lock().await;
            rt.active_pairing_code = None;
            rt.active_pairing_expires_at = None;
        }
        Ok(self.emit_snapshot(None).await.bot_status)
    }

    pub async fn disconnect_bot_inner(&self) -> Result<BotStatusSnapshot, String> {
        self.botfather
            .disconnect()
            .await
            .map_err(|e| e.to_string())?;
        let mut cfg = self.runtime.lock().await.config.clone();
        let _ = self
            .sealer
            .disconnect_pairing(&self.roots().vault_service, &mut cfg)
            .await;
        {
            let mut rt = self.runtime.lock().await;
            rt.config.paired = cfg.paired;
            rt.config.pairing_seal = cfg.pairing_seal;
            rt.poller.bot_paired = false;
            rt.active_pairing_code = None;
            rt.active_pairing_expires_at = None;
            self.persist_config_and_seal(&rt).await;
        }
        self.refresh_active_mcp_tools().await;
        Ok(self.emit_snapshot(None).await.bot_status)
    }

    pub async fn get_telegram_permissions_inner(&self) -> TelegramPermissionsSnapshot {
        let rt = self.runtime.lock().await;
        TelegramPermissionsSnapshot {
            policy: rt.telegram_policy.clone(),
            tampered_notice: rt.tampered_policy_notice.clone(),
            immutable_blocks: vec!["Secret Chats".into(), "777000 (Service Account)".into()],
        }
    }

    pub async fn update_telegram_permissions_inner(
        &self,
        update: TelegramPermissionsUpdate,
    ) -> Result<TelegramPermissionsSnapshot, String> {
        let policy = {
            let mut rt = self.runtime.lock().await;
            if let Some(en) = update.enabled {
                rt.telegram_policy.enabled = en;
            }
            if let Some(fa) = update.full_access {
                rt.telegram_policy.full_access = fa;
            }
            if let Some(rules) = update.per_action_rules {
                for (k, v) in rules {
                    rt.telegram_policy.per_action_rules.insert(k, v);
                }
            }
            if let Some(saved_rule) = update.saved_messages_rule {
                rt.telegram_policy.saved_messages_rule = saved_rule;
            }
            if let Some(block) = update.add_blocked_chat {
                let trimmed = block.trim().to_string();
                if !trimmed.is_empty()
                    && !rt
                        .telegram_policy
                        .blocked_chats
                        .iter()
                        .any(|b| b.eq_ignore_ascii_case(&trimmed))
                {
                    rt.telegram_policy.blocked_chats.push(trimmed);
                }
            }
            if let Some(unblock) = update.remove_blocked_chat {
                let trimmed = unblock.trim();
                if trimmed == "777000" {
                    return Err("777000 is immutably blocked and cannot be unblocked".into());
                }
                rt.telegram_policy
                    .blocked_chats
                    .retain(|b| !b.eq_ignore_ascii_case(trimmed));
            }
            if let Some(limit) = update.max_messages_per_read {
                rt.telegram_policy.max_messages_per_read = limit.clamp(1, 100);
            }
            if let Some(act) = update.forget_always_allow_action {
                rt.telegram_policy.always_allow_rules.retain(|r| {
                    !(r.action == act && r.chat_id == update.forget_always_allow_chat_id)
                });
            }
            if let Some(mut ar) = update.auto_responder {
                let mut seen = std::collections::HashSet::new();
                let mut sanitized = Vec::new();
                for mut rule in ar.contacts.into_iter().rev() {
                    if rule.user_id == 0
                        || rule.user_id
                            == dictator_liberated_telegram::SERVICE_NOTIFICATIONS_CHAT_ID
                        || !seen.insert(rule.user_id)
                    {
                        continue;
                    }
                    rule.display_name = rule.display_name.trim().chars().take(120).collect();
                    if rule.display_name.is_empty() {
                        rule.display_name = format!("User {}", rule.user_id);
                    }
                    rule.username = rule
                        .username
                        .as_deref()
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                        .map(|u| {
                            let clean = u.trim_start_matches('@').trim();
                            if clean.is_empty() {
                                String::new()
                            } else {
                                format!("@{clean}")
                            }
                        })
                        .filter(|s| !s.is_empty());
                    rule.avatar_data_url = rule.avatar_data_url.and_then(|u| {
                        let t = u.trim().to_string();
                        if t.starts_with("data:image/") && t.len() <= 512_000 {
                            Some(t)
                        } else {
                            None
                        }
                    });
                    rule.custom_instructions = rule
                        .custom_instructions
                        .as_deref()
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                        .map(|s| s.chars().take(500).collect());
                    sanitized.push(rule);
                    if sanitized.len() >= 200 {
                        break;
                    }
                }
                sanitized.reverse();
                ar.contacts = sanitized;
                rt.telegram_policy.auto_responder = ar;
            }
            self.persist_config_and_seal(&rt).await;
            rt.telegram_policy.clone()
        };
        // Opportunistically backfill avatars for up to 5 newly-added auto-responder contacts
        let missing_avatar_ids: Vec<i64> = policy
            .auto_responder
            .contacts
            .iter()
            .filter(|c| c.avatar_data_url.is_none())
            .map(|c| c.user_id)
            .take(5)
            .collect();
        if !missing_avatar_ids.is_empty()
            && matches!(
                self.grammers.auth_state().await,
                dictator_liberated_telegram::GrammersAuthState::Connected { .. }
            )
        {
            let mut avatars = Vec::new();
            for uid in missing_avatar_ids {
                if let Some(preview) = self.grammers.peer_preview(uid).await {
                    if let Some(av) = preview
                        .avatar_data_url
                        .filter(|u| u.starts_with("data:image/") && u.len() <= 512_000)
                    {
                        avatars.push((uid, av));
                    }
                }
            }
            if !avatars.is_empty() {
                let mut rt = self.runtime.lock().await;
                let mut changed = false;
                for (uid, av) in avatars {
                    if let Some(c) = rt
                        .telegram_policy
                        .auto_responder
                        .contacts
                        .iter_mut()
                        .find(|c| c.user_id == uid)
                    {
                        if c.avatar_data_url.is_none() {
                            c.avatar_data_url = Some(av);
                            changed = true;
                        }
                    }
                }
                if changed {
                    self.persist_config_and_seal(&rt).await;
                }
            }
        }
        Self::sync_grammers_policy_from_states(&self.grammers, &policy).await;
        let _ = self.emit_snapshot(None).await;
        Ok(self.get_telegram_permissions_inner().await)
    }

    pub async fn restore_tampered_policy_inner(
        &self,
        action: Option<String>,
    ) -> Result<TelegramPermissionsSnapshot, String> {
        let keep_current = matches!(
            action
                .as_deref()
                .map(str::trim)
                .map(str::to_ascii_lowercase)
                .as_deref(),
            Some("keep" | "keep-reset" | "keep_current" | "accept")
        );
        let policy = {
            let mut rt = self.runtime.lock().await;
            if !keep_current {
                let baseline =
                    SealedPolicySnapshot::strictest_baseline(&SealedPolicySnapshot::from_states(
                        &rt.config,
                        &rt.telegram_policy,
                        &rt.host_scripts_policy,
                    ));
                rt.telegram_policy = baseline.telegram;
                rt.host_scripts_policy = baseline.host_scripts;
                baseline.guards.apply_to_config(&mut rt.config);
            }
            rt.tampered_policy_notice = None;
            self.persist_config_and_seal(&rt).await;
            rt.telegram_policy.clone()
        };
        Self::sync_grammers_policy_from_states(&self.grammers, &policy).await;
        let _ = self.emit_snapshot(None).await;
        Ok(self.get_telegram_permissions_inner().await)
    }

    pub async fn get_telegram_activity_log_inner(
        &self,
        limit: Option<usize>,
    ) -> Vec<TelegramActivityEntry> {
        let rt = self.runtime.lock().await;
        let max = limit.unwrap_or(60).clamp(1, 500);
        let len = rt.telegram_activity_log.len();
        if len > max {
            rt.telegram_activity_log[len - max..].to_vec()
        } else {
            rt.telegram_activity_log.clone()
        }
    }

    pub async fn export_telegram_activity_log_inner(&self) -> Result<String, String> {
        let entries = self.get_telegram_activity_log_inner(Some(500)).await;
        let mut out = String::new();
        for e in entries {
            let line = serde_json::to_string(&e).map_err(|err| err.to_string())?;
            out.push_str(&line);
            out.push('\n');
        }
        Ok(out)
    }

    pub async fn clear_telegram_activity_log_inner(&self) -> Result<(), String> {
        self.runtime.lock().await.telegram_activity_log.clear();
        Ok(())
    }

    pub async fn open_confirmation_prompt_inner(
        &self,
        title: String,
        action: String,
        detail_payload: String,
        remember_supported: bool,
    ) -> Result<ConfirmPromptOpenedPayload, String> {
        let token_hex = Uuid::new_v4().simple().to_string();
        let now = Utc::now();
        let cfg = self.runtime.lock().await.config.clone();
        let rec = self
            .confirmation_lock
            .register(token_hex.clone(), action.clone(), &cfg, now)
            .await
            .map_err(|e| e.to_string())?;

        self.runtime
            .lock()
            .await
            .pending_confirmations
            .push(rec.clone());

        let policy = ApprovalKeyPolicy::enforced();
        policy.validate().map_err(|e| e.to_string())?;

        let payload = ConfirmPromptOpenedPayload {
            token_hex,
            title,
            action,
            scrollable: ConfirmPromptOpenedPayload::requires_scrollable_box(&detail_payload),
            detail_payload,
            remember_supported,
            allow_remote_channel: rec.allow_remote_channel,
            approval_key_policy: policy,
            created_at_iso: rec.created_at.to_rfc3339(),
            expires_at_iso: rec.expires_at.to_rfc3339(),
            telegram_preview: None,
        };
        let hud_snap = {
            let mut rt = self.runtime.lock().await;
            rt.active_confirm_payloads.push(payload.clone());
            rt.dictation_hud_snap()
        };
        self.emitter
            .emit_typed(EVENT_CONFIRM_PROMPT_OPENED, &payload);
        self.sound_player.play(ChimeKind::ApprovalRequest);
        if let Some(app) = self.emitter.app_handle() {
            crate::windows::show_confirm_overlay(&app, hud_snap);
        }
        let _ = self.emit_snapshot(None).await;
        Ok(payload)
    }

    pub async fn get_active_confirmation_prompt_inner(&self) -> Option<ConfirmPromptOpenedPayload> {
        self.runtime
            .lock()
            .await
            .active_confirm_payloads
            .last()
            .cloned()
    }

    pub async fn resolve_confirmation_inner(
        &self,
        input: ResolveConfirmationInput,
    ) -> Result<PendingConfirmRecord, String> {
        let policy = ApprovalKeyPolicy::enforced();
        policy.validate().map_err(|e| e.to_string())?;

        if let Some(key) = &input.key_trigger {
            let lower = key.trim().to_ascii_lowercase();
            if matches!(lower.as_str(), "return" | "enter") && input.outcome.is_approved() {
                return Err(
                    "approval security invariant violated: Return/Enter must NEVER approve".into(),
                );
            }
            if lower == "escape" && input.outcome.is_approved() {
                return Err(
                    "approval security invariant violated: Escape must always decline".into(),
                );
            }
        }

        let channel = input.channel.unwrap_or(ConfirmChannel::DesktopAlert);
        let now = Utc::now();

        let claimed = self
            .confirmation_lock
            .try_claim(&input.token_hex, channel, input.outcome, now)
            .await
            .map_err(|e| e.to_string())?;

        let (always_approved_sync, next_confirm_payload, hud_snap) = {
            let mut rt = self.runtime.lock().await;
            let resolved_payload = rt
                .active_confirm_payloads
                .iter()
                .find(|p| p.token_hex == input.token_hex)
                .cloned();
            let active_conv_id = rt
                .active_desktop_chat_turn
                .as_ref()
                .map(|t| t.conversation_id.clone());

            rt.pending_confirmations
                .retain(|c| c.token_hex != input.token_hex);
            rt.active_confirm_payloads
                .retain(|c| c.token_hex != input.token_hex);
            if let Ok(mut waiters) = rt.confirm_waiters.lock() {
                if let Some(waiter) = waiters.remove(&input.token_hex) {
                    let _ = waiter.send(input.outcome);
                }
            }

            let mut synced_tg_always_allow = false;
            if matches!(
                input.outcome,
                ConfirmOutcome::AlwaysApprove | ConfirmOutcome::NeverAllow
            ) {
                if let Some(tg) = resolved_payload
                    .as_ref()
                    .and_then(|p| p.telegram_preview.as_ref())
                {
                    let chat_id_str = tg.chat_id.to_string();
                    let handle_part = tg
                        .recipient_username
                        .as_deref()
                        .map(str::trim)
                        .filter(|u| !u.is_empty());
                    let target_label = match handle_part {
                        Some(u) if u.starts_with('@') => {
                            Some(format!("{} ({u})", tg.recipient_name))
                        }
                        Some(u) => Some(format!("{} (@{u})", tg.recipient_name)),
                        None => Some(tg.recipient_name.clone()),
                    };
                    rt.remembered_answers.push(RememberedAnswerRecord {
                        id: Uuid::new_v4().to_string(),
                        scope: format!("{}@chat:{}", claimed.action, chat_id_str),
                        decision: format!("{:?}", input.outcome),
                        created_at_iso: now.to_rfc3339(),
                        target_label,
                    });
                    if input.outcome == ConfirmOutcome::AlwaysApprove {
                        let _ = rt.telegram_policy.add_always_allow(AlwaysAllowRule {
                            action: claimed.action.clone(),
                            chat_id: Some(chat_id_str),
                            title: Some(tg.recipient_name.clone()),
                        });
                        synced_tg_always_allow = true;
                    }
                } else {
                    let scoped = match active_conv_id {
                        Some(cid) => format!("{}@conv:{}", claimed.action, cid),
                        None => claimed.action.clone(),
                    };
                    rt.remembered_answers.push(RememberedAnswerRecord {
                        id: Uuid::new_v4().to_string(),
                        scope: scoped,
                        decision: format!("{:?}", input.outcome),
                        created_at_iso: now.to_rfc3339(),
                        target_label: None,
                    });
                }
                self.persist_config_and_seal(&rt).await;
                let roots = self.roots();
                let _ = self
                    .save_json_atomic_if_changed(
                        &roots.remembered_answers_path(),
                        &rt.remembered_answers,
                    )
                    .await;
            }
            (
                synced_tg_always_allow.then(|| rt.telegram_policy.clone()),
                rt.active_confirm_payloads.last().cloned(),
                rt.dictation_hud_snap(),
            )
        };
        if let Some(policy) = always_approved_sync {
            Self::sync_grammers_policy_from_states(&self.grammers, &policy).await;
        }

        self.emitter.emit_typed(
            EVENT_CONFIRM_PROMPT_RESOLVED,
            &ConfirmPromptResolvedPayload {
                token_hex: claimed.token_hex.clone(),
                channel,
                outcome: input.outcome,
                resolved_at_iso: now.to_rfc3339(),
            },
        );
        if let Some(next_payload) = next_confirm_payload {
            self.emitter
                .emit_typed(EVENT_CONFIRM_PROMPT_OPENED, &next_payload);
            self.sound_player.play(ChimeKind::ApprovalRequest);
            if let Some(app) = self.emitter.app_handle() {
                crate::windows::show_confirm_overlay(&app, hud_snap);
            }
        } else if let Some(app) = self.emitter.app_handle() {
            crate::windows::hide_confirm_overlay(&app);
        }
        let _ = self.emit_snapshot(None).await;
        Ok(claimed)
    }

    pub async fn get_host_desktop_permissions_inner(&self) -> HostDesktopPermissionsSnapshot {
        let acc = self
            .platform
            .permissions_viewport()
            .check_permission(OsPermissionKind::Accessibility)
            .await
            .unwrap_or(PermissionGrantState::NotDetermined);
        let vault_save_error = self
            .last_vault_save_error
            .lock()
            .ok()
            .and_then(|g| g.clone());
        let rt = self.runtime.lock().await;
        HostDesktopPermissionsSnapshot {
            scripts_enabled: rt.host_scripts_policy.enabled,
            accessibility_granted: acc == PermissionGrantState::Granted,
            script_rules: rt.host_scripts_policy.rules.clone(),
            remembered_answers: rt.remembered_answers.clone(),
            contacts_supported: false,
            calendars_supported: false,
            notes_supported: self.platform.notes_adapter().is_some(),
            reminders_supported: self.platform.reminders_adapter().is_some(),
            ide_bridge_supported: self.platform.host_ide_bridge().is_some(),
            vault_save_error,
        }
    }

    pub async fn update_host_script_rule_inner(
        &self,
        script_kind: String,
        decision: String,
    ) -> Result<HostDesktopPermissionsSnapshot, String> {
        let kind = match script_kind.trim().to_ascii_lowercase().as_str() {
            "show_notification" => HostScriptKind::ShowNotification,
            "set_volume" => HostScriptKind::SetVolume,
            "create_note" => HostScriptKind::CreateNote,
            "todays_events" => HostScriptKind::TodaysEvents,
            "open_https_link" => HostScriptKind::OpenHttpsLink,
            other => return Err(format!("unknown host script '{other}'")),
        };
        let parsed = RuleDecision::from_raw(&decision);
        {
            let mut rt = self.runtime.lock().await;
            rt.host_scripts_policy.set_rule(kind, parsed);
            self.persist_config_and_seal(&rt).await;
        }
        self.refresh_active_mcp_tools().await;
        let _ = self.emit_snapshot(None).await;
        Ok(self.get_host_desktop_permissions_inner().await)
    }

    pub async fn forget_remembered_answer_inner(
        &self,
        id: String,
    ) -> Result<HostDesktopPermissionsSnapshot, String> {
        let synced_policy = {
            let mut rt = self.runtime.lock().await;
            let removed = rt.remembered_answers.iter().find(|a| a.id == id).cloned();
            rt.remembered_answers.retain(|a| a.id != id);
            let mut policy_changed = false;
            if let Some(rec) = removed {
                if let Some((action, chat_id)) = rec.scope.split_once("@chat:") {
                    let before = rt.telegram_policy.always_allow_rules.len();
                    rt.telegram_policy
                        .always_allow_rules
                        .retain(|r| !(r.action == action && r.chat_id.as_deref() == Some(chat_id)));
                    policy_changed = rt.telegram_policy.always_allow_rules.len() != before;
                }
            }
            self.persist_config_and_seal(&rt).await;
            let roots = self.roots();
            let _ = self
                .save_json_atomic_if_changed(
                    &roots.remembered_answers_path(),
                    &rt.remembered_answers,
                )
                .await;
            policy_changed.then(|| rt.telegram_policy.clone())
        };
        if let Some(policy) = synced_policy {
            Self::sync_grammers_policy_from_states(&self.grammers, &policy).await;
        }
        let _ = self.emit_snapshot(None).await;
        Ok(self.get_host_desktop_permissions_inner().await)
    }

    pub async fn set_host_desktop_prefs_inner(
        &self,
        scripts_enabled: Option<bool>,
    ) -> Result<HostDesktopPermissionsSnapshot, String> {
        {
            let mut rt = self.runtime.lock().await;
            if let Some(enabled) = scripts_enabled {
                rt.host_scripts_policy.enabled = enabled;
            }
            self.persist_config_and_seal(&rt).await;
        }
        self.refresh_active_mcp_tools().await;
        let _ = self.emit_snapshot(None).await;
        Ok(self.get_host_desktop_permissions_inner().await)
    }

    pub async fn list_secret_names_inner(&self) -> Vec<StoredSecretMeta> {
        let rt = self.runtime.lock().await;
        rt.stored_secrets.values().cloned().collect()
    }

    pub async fn save_secret_inner(
        &self,
        name: String,
        value: String,
        export_to_vm: Option<bool>,
    ) -> Result<Vec<StoredSecretMeta>, String> {
        let trimmed_name = name.trim().to_string();
        if trimmed_name.is_empty() || trimmed_name.len() > 64 {
            return Err("secret name must be 1..=64 characters".into());
        }
        if value.is_empty() {
            return Err("secret value cannot be empty".into());
        }
        self.platform
            .secret_vault()
            .set(USER_SECRET_SERVICE, &trimmed_name, &value)
            .await
            .map_err(|e| e.to_string())?;

        {
            let mut rt = self.runtime.lock().await;
            let export = export_to_vm.unwrap_or(true);
            rt.stored_secrets.insert(
                trimmed_name.clone(),
                StoredSecretMeta {
                    name: trimmed_name,
                    export_to_vm: export,
                    updated_at_iso: Utc::now().to_rfc3339(),
                },
            );
            let _ = self
                .save_json_atomic_if_changed(&secrets_meta_path(&self.roots()), &rt.stored_secrets)
                .await;
        }
        self.refresh_journal_scrubber().await;
        let _ = self.emit_snapshot(None).await;
        Ok(self.list_secret_names_inner().await)
    }

    pub async fn delete_secret_inner(&self, name: String) -> Result<Vec<StoredSecretMeta>, String> {
        let _ = self
            .platform
            .secret_vault()
            .delete(USER_SECRET_SERVICE, name.trim())
            .await;
        {
            let mut rt = self.runtime.lock().await;
            rt.stored_secrets.remove(name.trim());
            let _ = self
                .save_json_atomic_if_changed(&secrets_meta_path(&self.roots()), &rt.stored_secrets)
                .await;
        }
        self.refresh_journal_scrubber().await;
        let _ = self.emit_snapshot(None).await;
        Ok(self.list_secret_names_inner().await)
    }

    pub async fn respond_secret_request_inner(
        &self,
        request_id: String,
        value: Option<String>,
        decline: bool,
        name_override: Option<String>,
        export_to_vm: Option<bool>,
    ) -> Result<AppSnapshot, String> {
        let req = {
            let mut rt = self.runtime.lock().await;
            let pos = rt
                .pending_secret_requests
                .iter()
                .position(|r| r.id == request_id)
                .ok_or_else(|| format!("secret request '{request_id}' not found"))?;
            rt.pending_secret_requests.remove(pos)
        };
        if !decline {
            let secret_val = value.filter(|v| !v.is_empty()).ok_or_else(|| {
                "secret value required unless declining secret request".to_string()
            })?;
            let effective_name = name_override
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .unwrap_or(&req.name)
                .to_string();
            let effective_export = export_to_vm.unwrap_or(true);
            let _ = self
                .save_secret_inner(effective_name.clone(), secret_val, Some(effective_export))
                .await?;
            if let Some(tx) = self.secret_request_waiters.lock().await.remove(&request_id) {
                let _ = tx.send(SecretRequestDecision::Approved {
                    name: effective_name,
                    export_to_vm: effective_export,
                });
            }
        } else if let Some(tx) = self.secret_request_waiters.lock().await.remove(&request_id) {
            let _ = tx.send(SecretRequestDecision::Declined);
        }
        Ok(self.emit_snapshot(None).await)
    }

    pub async fn list_plugins_inner(&self) -> PluginsSnapshot {
        let rt = self.runtime.lock().await;
        let vm_plugins = builtin_vm_plugins()
            .into_iter()
            .map(|p| {
                let installed = rt.installed_vm_plugins.iter().any(|s| s == p.slug);
                let (failure_attempts, last_error) = if installed {
                    (0, None)
                } else {
                    rt.plugin_install_errors
                        .get(p.slug)
                        .map(|(count, err)| (*count, err.clone()))
                        .unwrap_or((0, None))
                };
                VmPluginItemSnapshot {
                    installed,
                    installing_stage: rt
                        .installing_plugin
                        .as_ref()
                        .filter(|(s, _)| s == p.slug)
                        .map(|(_, st)| *st)
                        .or_else(|| {
                            (!installed
                                && rt.queued_plugin_installs.iter().any(|s| s == p.slug))
                            .then_some(InstallStage::Waiting)
                        }),
                    slug: p.slug.into(),
                    title: p.title.into(),
                    is_default: p.is_default,
                    required: p.is_default,
                    estimated_mb: p.estimated_mb,
                    last_error,
                    failure_attempts,
                }
            })
            .collect();

        let mcp_servers = rt
            .config
            .custom_mcp_servers
            .iter()
            .map(|s| McpServerSnapshot {
                id: s.id.clone(),
                command: s.command.clone(),
                args: s.args.clone(),
                declared_secrets: s.declared_secrets.clone(),
                transport: s.effective_transport().to_string(),
                url: s.url.clone(),
                has_auth_token: s.has_auth_token,
                env_keys: s.env_keys.clone(),
                header_keys: s.headers.keys().cloned().collect(),
                tool_rules: rt.mcp_tool_rules.get(&s.id).cloned().unwrap_or_default(),
            })
            .collect();

        PluginsSnapshot {
            vm_plugins,
            mcp_servers,
            presets: MCP_PRESETS.iter().map(|p| p.id.to_string()).collect(),
            curated_connectors: CURATED_REMOTE_CONNECTORS
                .iter()
                .map(|c| c.id.to_string())
                .collect(),
            ai_addons_v2_note: String::new(),
        }
    }

    async fn enqueue_plugin_install(&self, slug: &str) {
        let mut rt = self.runtime.lock().await;
        if !rt.queued_plugin_installs.iter().any(|s| s == slug) {
            rt.queued_plugin_installs.push_back(slug.to_string());
        }
    }

    async fn maybe_auto_enqueue_whisper(&self) {
        let mut rt = self.runtime.lock().await;
        if !rt.whisper_user_removed
            && !rt.installed_vm_plugins.iter().any(|s| s == "whisper")
            && !rt.queued_plugin_installs.iter().any(|s| s == "whisper")
        {
            rt.queued_plugin_installs.push_back("whisper".to_string());
        }
    }

    pub(crate) fn drain_queued_plugin_installs_if_ready(
        &self,
    ) -> Pin<Box<dyn Future<Output = ()> + Send + '_>> {
        Box::pin(async move {
            if self.vm_mgr.phase().await != VmPhase::Ready || self.vm_mgr.is_setup_paused().await {
                return;
            }
            {
                let guard = self.plugin_install_task.lock().await;
                if guard.as_ref().is_some_and(|(_, h)| !h.is_finished()) {
                    return;
                }
            }
            let next_slug = {
                let mut rt = self.runtime.lock().await;
                let mut picked = None;
                while let Some(candidate) = rt.queued_plugin_installs.pop_front() {
                    if !rt.installed_vm_plugins.iter().any(|s| s == &candidate) {
                        picked = Some(candidate);
                        break;
                    }
                }
                picked
            };
            if let Some(slug) = next_slug {
                tracing::info!(plugin = %slug, "Starting queued plugin install now that VM is Ready");
                self.push_vm_log_line(format!(
                    "[plugin] Starting queued install for '{slug}'..."
                ))
                .await;
                if let Err(err) = self.install_plugin_inner(slug.clone()).await {
                    tracing::warn!(plugin = %slug, error = %err, "Queued plugin install failed");
                    self.push_vm_log_line(format!("[plugin] ERROR installing '{slug}': {err}"))
                        .await;
                }
            }
        })
    }

    pub async fn install_plugin_inner(&self, slug: String) -> Result<PluginsSnapshot, String> {
        let clean_raw = slug.trim().to_ascii_lowercase();
        let clean = match clean_raw.as_str() {
            "desktop-xfce" | "xfce" | "vm-desktop" => "desktop".to_string(),
            _ => clean_raw,
        };
        let Some(plugin_def) = builtin_vm_plugins().into_iter().find(|p| p.slug == clean) else {
            return Err(format!("unknown built-in VM plugin '{clean}'"));
        };

        if let Err(err) = verify_builtin_plugin_script(&clean) {
            let msg = err.to_string();
            {
                let mut rt = self.runtime.lock().await;
                let entry = rt
                    .plugin_install_errors
                    .entry(clean.clone())
                    .or_insert((0, None));
                entry.0 = entry.0.saturating_add(1);
                entry.1 = Some(msg.clone());
            }
            let _ = self.emit_snapshot(None).await;
            return Err(msg);
        }

        if self.vm_mgr.is_setup_paused().await {
            self.enqueue_plugin_install(&clean).await;
            {
                let mut rt = self.runtime.lock().await;
                rt.workspace_setup_paused = true;
                if rt.workspace_paused_stage.is_none() {
                    rt.workspace_paused_stage = Some("installing-plugin".into());
                }
                rt.paused_plugin_slug = Some(clean);
                rt.poller.plugin_install_active = false;
            }
            let _ = self.emit_snapshot(None).await;
            return Ok(self.list_plugins_inner().await);
        }

        let vm_phase = self.vm_mgr.phase().await;
        if vm_phase != VmPhase::Ready {
            self.enqueue_plugin_install(&clean).await;
            {
                let mut rt = self.runtime.lock().await;
                if rt.installing_plugin.is_none() {
                    rt.installing_plugin = Some((clean.clone(), InstallStage::Waiting));
                }
                rt.poller.plugin_install_active = false;
            }
            tracing::info!(plugin = %clean, ?vm_phase, "Queued plugin install until VM reaches Ready");
            self.push_vm_log_line(format!(
                "[plugin] Queued '{clean}' — waiting for workspace to reach Ready..."
            ))
            .await;
            self.emitter.emit_typed(
                EVENT_PLUGIN_INSTALL_PROGRESS,
                &PluginInstallProgressPayload {
                    slug: clean,
                    stage: InstallStage::Waiting,
                    fraction: 0.0,
                    elapsed_secs: 0,
                    log_tail: vec!["Queued — waiting for workspace to reach Ready...".into()],
                    error: None,
                },
            );
            let _ = self.emit_snapshot(None).await;
            return Ok(self.list_plugins_inner().await);
        }

        {
            let existing_running = {
                let guard = self.plugin_install_task.lock().await;
                guard.as_ref().is_some_and(|(_, h)| !h.is_finished())
            };
            if existing_running && !self.plugin_install_cancel.load(Ordering::SeqCst) {
                let is_same_active = {
                    let rt = self.runtime.lock().await;
                    rt.installing_plugin
                        .as_ref()
                        .is_some_and(|(active_slug, _)| active_slug == &clean)
                };
                if !is_same_active {
                    self.enqueue_plugin_install(&clean).await;
                }
                let _ = self.emit_snapshot(None).await;
                return Ok(self.list_plugins_inner().await);
            }
        }

        self.stop_and_drain_active_plugin_task(false).await;
        self.plugin_install_cancel.store(false, Ordering::SeqCst);
        {
            let mut rt = self.runtime.lock().await;
            rt.queued_plugin_installs.retain(|s| s != &clean);
            if let Some(entry) = rt.plugin_install_errors.get_mut(&clean) {
                entry.1 = None;
            }
            rt.poller.plugin_install_active = true;
        }

        let roots = self.roots();
        // NORM-658: Pre-check both host vm_storage_root and guest `/` free disk space before launching install
        {
            let mut required_mb: u64 = plugin_def.estimated_mb;
            if clean == "whisper" {
                let model_variant = self.runtime.lock().await.dictation_config.whisper_model.clone();
                let model_mb: u64 = match model_variant.trim() {
                    "small" => 600,
                    "medium" => 1700,
                    _ => 250,
                };
                required_mb = required_mb.saturating_add(model_mb);
            }
            let required_bytes = required_mb
                .saturating_add(512)
                .saturating_mul(1024 * 1024);

            let mut disk_err: Option<String> = None;
            if let Ok(vol) = self
                .platform
                .fs_inspector()
                .inspect_volume(&roots.vm_storage_root)
                .await
            {
                if vol.free_bytes < required_bytes {
                    let need_gb = required_bytes as f64 / (1024.0 * 1024.0 * 1024.0);
                    let avail_gb = vol.free_bytes as f64 / (1024.0 * 1024.0 * 1024.0);
                    disk_err = Some(format!(
                        "Insufficient host disk space to install '{clean}': need {need_gb:.1} GB, available {avail_gb:.1} GB"
                    ));
                }
            }
            if disk_err.is_none()
                && matches!(*self.guest_executor, GuestControlExecutor::Live(_))
            {
                if let Ok(out) = self
                    .guest_executor
                    .exec_console_with_timeout(
                        &roots,
                        "df -B1 / | awk 'NR==2{print $4}'",
                        Duration::from_secs(10),
                    )
                    .await
                {
                    if out.exit_code == 0 {
                        if let Ok(guest_free) = out.stdout.trim().parse::<u64>() {
                            if guest_free < required_bytes {
                                let need_gb = required_bytes as f64 / (1024.0 * 1024.0 * 1024.0);
                                let avail_gb = guest_free as f64 / (1024.0 * 1024.0 * 1024.0);
                                disk_err = Some(format!(
                                    "Insufficient VM disk space to install '{clean}': need {need_gb:.1} GB, available {avail_gb:.1} GB"
                                ));
                            }
                        }
                    }
                }
            }
            if let Some(msg) = disk_err {
                {
                    let mut rt = self.runtime.lock().await;
                    rt.poller.plugin_install_active = false;
                    let entry = rt
                        .plugin_install_errors
                        .entry(clean.clone())
                        .or_insert((0, None));
                    entry.0 = entry.0.saturating_add(1);
                    entry.1 = Some(msg.clone());
                }
                let _ = self.emit_snapshot(None).await;
                return Err(msg);
            }
        }
        if let Some(files) = embedded_plugin_files(&clean) {
            let stage_dir = roots.vm_dir().join("staged-plugins").join(&clean);
            if let Err(err) = self.persistence.ensure_dir_0700(&stage_dir).await {
                let msg = err.to_string();
                {
                    let mut rt = self.runtime.lock().await;
                    rt.poller.plugin_install_active = false;
                    let entry = rt
                        .plugin_install_errors
                        .entry(clean.clone())
                        .or_insert((0, None));
                    entry.0 = entry.0.saturating_add(1);
                    entry.1 = Some(msg.clone());
                }
                let _ = self.emit_snapshot(None).await;
                return Err(msg);
            }
            for (filename, content) in files {
                if let Err(err) = self
                    .persistence
                    .write_bytes_atomic(&stage_dir.join(filename), content.as_bytes())
                    .await
                {
                    let msg = err.to_string();
                    {
                        let mut rt = self.runtime.lock().await;
                        rt.poller.plugin_install_active = false;
                        let entry = rt
                            .plugin_install_errors
                            .entry(clean.clone())
                            .or_insert((0, None));
                        entry.0 = entry.0.saturating_add(1);
                        entry.1 = Some(msg.clone());
                    }
                    let _ = self.emit_snapshot(None).await;
                    return Err(msg);
                }
            }
        }

        if self.platform.platform_name() != "mock" {
            {
                let mut rt = self.runtime.lock().await;
                rt.installing_plugin = Some((clean.clone(), InstallStage::Waiting));
            }
            self.emitter.emit_typed(
                EVENT_PLUGIN_INSTALL_PROGRESS,
                &PluginInstallProgressPayload {
                    slug: clean.clone(),
                    stage: InstallStage::Waiting,
                    fraction: 0.05,
                    elapsed_secs: 0,
                    log_tail: vec![format!("Staged '{clean}'; dispatching guest installer...")],
                    error: None,
                },
            );
            static NEXT_PLUGIN_TASK_ID: AtomicU64 = AtomicU64::new(1);
            let task_id = NEXT_PLUGIN_TASK_ID.fetch_add(1, Ordering::Relaxed);
            let st = self.clone();
            let slug_for_task = clean.clone();
            let sha_for_task = plugin_def.script_sha256.to_string();
            let handle = tokio::spawn(async move {
                enum PluginExecOutcome {
                    Completed(GuestExecOutput),
                    Paused,
                    Failed(String),
                }

                let progression = run_14_stage_progression(&slug_for_task, None);
                {
                    let mut rt = st.runtime.lock().await;
                    rt.installing_plugin = Some((slug_for_task.clone(), InstallStage::Preparing));
                }
                st.emitter.emit_typed(
                    EVENT_PLUGIN_INSTALL_PROGRESS,
                    &PluginInstallProgressPayload {
                        slug: slug_for_task.clone(),
                        stage: InstallStage::Preparing,
                        fraction: 0.08,
                        elapsed_secs: 0,
                        log_tail: vec![format!(
                            "Preparing guest installer for '{slug_for_task}'..."
                        )],
                        error: None,
                    },
                );
                let (script_path, script_body) = match verify_builtin_plugin_script(&slug_for_task) {
                    Ok(verified) => verified,
                    Err(err) => {
                        let msg = err.to_string();
                        {
                            let mut rt = st.runtime.lock().await;
                            rt.installing_plugin = None;
                            rt.poller.plugin_install_active = false;
                            let entry = rt
                                .plugin_install_errors
                                .entry(slug_for_task.clone())
                                .or_insert((0, None));
                            entry.0 = entry.0.saturating_add(1);
                            entry.1 = Some(msg.clone());
                        }
                        let _ = st.emit_snapshot(None).await;
                        return;
                    }
                };
                {
                    let expected_sha = compute_script_sha256(script_body);
                    let check_cmd = format!(
                        "mkdir -p /opt/dictator-liberated/plugins && sha256sum {script_path} 2>/dev/null || true"
                    );
                    let task_roots = st.roots();
                    let already_current = matches!(
                        st.guest_executor
                            .exec_console_with_timeout(&task_roots, &check_cmd, Duration::from_secs(15))
                            .await,
                        Ok(out) if out.exit_code == 0 && out.stdout.split_whitespace().next() == Some(expected_sha.as_str())
                    );
                    if !already_current {
                        let written = HermesBridgeRuntime::write_guest_file_chunked(
                            &task_roots,
                            &st.guest_executor,
                            script_path,
                            script_body,
                            "755",
                        )
                        .await;
                        if !written {
                            let msg = format!(
                                "failed to stage verified installer script '{script_path}' in guest VM"
                            );
                            {
                                let mut rt = st.runtime.lock().await;
                                rt.installing_plugin = None;
                                rt.poller.plugin_install_active = false;
                                let entry = rt
                                    .plugin_install_errors
                                    .entry(slug_for_task.clone())
                                    .or_insert((0, None));
                                entry.0 = entry.0.saturating_add(1);
                                entry.1 = Some(msg.clone());
                            }
                            let _ = st.emit_snapshot(None).await;
                            return;
                        }
                    }
                }
                let install_cmd = {
                    let rt = st.runtime.lock().await;
                    match slug_for_task.as_str() {
                        "whisper" => {
                            let model = match rt.dictation_config.whisper_model.trim() {
                                "small" => "small",
                                "medium" => "medium",
                                _ => "base",
                            };
                            format!(
                                "if [ -d /opt/dictator-liberated/whisper/venv ] && ( [ ! -s /opt/dictator-liberated/whisper/venv/bin/pip ] || ! /opt/dictator-liberated/whisper/venv/bin/python -c 'import pip' >/dev/null 2>&1 ); then rm -rf /opt/dictator-liberated/whisper/venv; fi; \
                                 mkdir -p /tmp/dictator-liberated-curl && printf 'ipv4\\n' > /tmp/dictator-liberated-curl/.curlrc; \
                                 CURL_HOME=/tmp/dictator-liberated-curl DICTATOR_LIBERATED_WHISPER_MODEL={model} bash /opt/dictator-liberated/plugins/install_whisper.sh"
                            )
                        }
                        "desktop" => {
                            "bash /opt/dictator-liberated/plugins/install_desktop.sh".to_string()
                        }
                        _ => format!(
                            "dpkg --configure -a >/dev/null 2>&1 || true; bash {script_path}"
                        ),
                    }
                };
                let task_roots = st.roots();
                if slug_for_task == "whisper" {
                    let manifest_body =
                        dictator_liberated_core::sources_manifest::EMBEDDED_SOURCES_MANIFEST_JSON;
                    let expected_manifest_sha = compute_script_sha256(manifest_body);
                    let manifest_path = "/opt/dictator-liberated/sources.manifest.json";
                    let manifest_current = matches!(
                        st.guest_executor
                            .exec_console_with_timeout(
                                &task_roots,
                                "sha256sum /opt/dictator-liberated/sources.manifest.json 2>/dev/null || true",
                                Duration::from_secs(15),
                            )
                            .await,
                        Ok(out) if out.exit_code == 0 && out.stdout.split_whitespace().next() == Some(expected_manifest_sha.as_str())
                    );
                    if !manifest_current {
                        let _ = HermesBridgeRuntime::write_guest_file_chunked(
                            &task_roots,
                            &st.guest_executor,
                            manifest_path,
                            manifest_body,
                            "644",
                        )
                        .await;
                    }
                }
                if slug_for_task == "whisper" {
                    let _ = st
                        .hermes_bridge
                        .ensure_guest_whisper_server_current(&task_roots, &st.guest_executor)
                        .await;
                }
                st.push_vm_log_line(format!(
                    "[{slug_for_task}] Running guest installer: {install_cmd}"
                ))
                .await;

                let install_started = Instant::now();
                let mut pushed_lines: usize = 0;
                let outcome = if st.plugin_install_cancel.load(Ordering::SeqCst)
                    || st.vm_mgr.is_setup_paused().await
                {
                    PluginExecOutcome::Paused
                } else {
                    match st.guest_executor.start_bg(&task_roots, &install_cmd).await {
                        Ok(job) => {
                            *st.active_plugin_bg_job.lock().await = Some(job.clone());
                            let timeout_secs = if slug_for_task == "desktop" {
                                dictator_liberated_core::plugins::PLUGIN_INSTALL_TIMEOUT_SECS
                            } else {
                                600
                            };
                            let deadline = Instant::now() + Duration::from_secs(timeout_secs);
                            let mut last_emit = Instant::now() - Duration::from_secs(2);
                            let mut current_fraction: f32 = 0.08;
                            let mut current_stage = InstallStage::Preparing;
                            let mut consecutive_poll_errors: u32 = 0;
                            loop {
                                if st.plugin_install_cancel.load(Ordering::SeqCst)
                                    || st.vm_mgr.is_setup_paused().await
                                {
                                    let _ = st.guest_executor.kill_bg(&task_roots, &job).await;
                                    *st.active_plugin_bg_job.lock().await = None;
                                    break PluginExecOutcome::Paused;
                                }
                                if Instant::now() >= deadline {
                                    let _ = st.guest_executor.kill_bg(&task_roots, &job).await;
                                    *st.active_plugin_bg_job.lock().await = None;
                                    break PluginExecOutcome::Failed(
                                        "Guest console channel timed out waiting for plugin installer"
                                            .to_string(),
                                    );
                                }
                                match st.guest_executor.poll_bg(&task_roots, &job).await {
                                    Ok(poll) if !poll.running => {
                                        *st.active_plugin_bg_job.lock().await = None;
                                        if st.plugin_install_cancel.load(Ordering::SeqCst)
                                            || st.vm_mgr.is_setup_paused().await
                                        {
                                            break PluginExecOutcome::Paused;
                                        }
                                        break PluginExecOutcome::Completed(GuestExecOutput {
                                            stdout: poll.stdout,
                                            stderr: poll.stderr,
                                            exit_code: poll.exit_code,
                                        });
                                    }
                                    Ok(poll) => {
                                        consecutive_poll_errors = 0;
                                        let cleaned_lines: Vec<String> = poll
                                            .stdout
                                            .split(['\n', '\r'])
                                            .map(dictator_liberated_core::vm::strip_ansi_escapes)
                                            .map(|l| l.trim().to_string())
                                            .filter(|l| !l.is_empty())
                                            .collect();
                                        let has_new_lines = cleaned_lines.len() > pushed_lines;
                                        if has_new_lines {
                                            for line in cleaned_lines
                                                .iter()
                                                .skip(pushed_lines)
                                                .take(16)
                                            {
                                                st.push_vm_log_line(format!(
                                                    "[{slug_for_task}] {line}"
                                                ))
                                                .await;
                                            }
                                            pushed_lines = cleaned_lines.len();
                                        }
                                        let elapsed_secs = install_started.elapsed().as_secs();
                                        let cleaned_joined = cleaned_lines.join("\n");
                                        let (next_stage, next_fraction) =
                                            infer_plugin_install_progress(
                                                &cleaned_joined,
                                                elapsed_secs,
                                                current_fraction,
                                            );
                                        if has_new_lines
                                            || next_stage != current_stage
                                            || (next_fraction - current_fraction).abs() >= 0.01
                                            || last_emit.elapsed() >= Duration::from_millis(1200)
                                        {
                                            if next_stage != current_stage {
                                                let mut rt = st.runtime.lock().await;
                                                rt.installing_plugin =
                                                    Some((slug_for_task.clone(), next_stage));
                                            }
                                            current_stage = next_stage;
                                            current_fraction = next_fraction;
                                            last_emit = Instant::now();
                                            let log_tail: Vec<String> = if cleaned_lines.is_empty()
                                            {
                                                vec![format!(
                                                    "Installing {slug_for_task}... ({elapsed_secs}s)"
                                                )]
                                            } else {
                                                cleaned_lines
                                                    .iter()
                                                    .rev()
                                                    .take(8)
                                                    .cloned()
                                                    .collect::<Vec<_>>()
                                                    .into_iter()
                                                    .rev()
                                                    .collect()
                                            };
                                            st.emitter.emit_typed(
                                                EVENT_PLUGIN_INSTALL_PROGRESS,
                                                &PluginInstallProgressPayload {
                                                    slug: slug_for_task.clone(),
                                                    stage: current_stage,
                                                    fraction: current_fraction,
                                                    elapsed_secs,
                                                    log_tail,
                                                    error: None,
                                                },
                                            );
                                        }
                                        tokio::time::sleep(Duration::from_millis(500)).await;
                                    }
                                    Err(err_msg) => {
                                        if st.plugin_install_cancel.load(Ordering::SeqCst)
                                            || st.vm_mgr.is_setup_paused().await
                                        {
                                            *st.active_plugin_bg_job.lock().await = None;
                                            break PluginExecOutcome::Paused;
                                        }
                                        if consecutive_poll_errors < 5 {
                                            consecutive_poll_errors += 1;
                                            st.push_vm_log_line(format!(
                                                "[{slug_for_task}] Transient poll retry ({consecutive_poll_errors}/5): {err_msg}"
                                            ))
                                            .await;
                                            tokio::time::sleep(Duration::from_secs(2)).await;
                                            continue;
                                        }
                                        *st.active_plugin_bg_job.lock().await = None;
                                        break PluginExecOutcome::Failed(err_msg);
                                    }
                                }
                            }
                        }
                        Err(err_msg) => {
                            if st.plugin_install_cancel.load(Ordering::SeqCst)
                                || st.vm_mgr.is_setup_paused().await
                            {
                                PluginExecOutcome::Paused
                            } else {
                                PluginExecOutcome::Failed(err_msg)
                            }
                        }
                    }
                };

                match outcome {
                    PluginExecOutcome::Completed(out) if out.exit_code == 0 => {
                        let final_lines: Vec<String> = out
                            .stdout
                            .lines()
                            .chain(out.stderr.lines())
                            .map(dictator_liberated_core::vm::strip_ansi_escapes)
                            .map(|l| l.trim().to_string())
                            .filter(|l| !l.is_empty())
                            .collect();
                        for line in final_lines.iter().skip(pushed_lines).take(40) {
                            st.push_vm_log_line(format!("[{slug_for_task}] {line}")).await;
                        }
                        st.push_vm_log_line(format!(
                            "[{slug_for_task}] Installed and ready"
                        ))
                        .await;
                        let _ = st
                            .plugin_mgr
                            .mark_installed(&slug_for_task, &sha_for_task, false, Utc::now())
                            .await;
                        {
                            let mut rt = st.runtime.lock().await;
                            if !rt.installed_vm_plugins.contains(&slug_for_task) {
                                rt.installed_vm_plugins.push(slug_for_task.clone());
                            }
                            rt.plugin_install_errors.remove(&slug_for_task);
                            rt.installing_plugin = None;
                            rt.poller.plugin_install_active = false;
                            if slug_for_task == "whisper" {
                                let variant = match rt.dictation_config.whisper_model.trim() {
                                    "small" => "small",
                                    "medium" => "medium",
                                    _ => "base",
                                }
                                .to_string();
                                if !rt.downloaded_whisper_models.contains(&variant) {
                                    rt.downloaded_whisper_models.push(variant.clone());
                                }
                                rt.active_whisper_model = Some(variant);
                            }
                            st.persist_config_and_seal(&rt).await;
                        }
                        if slug_for_task == "whisper" {
                            st.reconcile_guest_installed_plugins().await;
                        }
                        st.emitter.emit_typed(
                            EVENT_PLUGIN_INSTALL_PROGRESS,
                            &PluginInstallProgressPayload {
                                slug: slug_for_task.clone(),
                                stage: InstallStage::Done,
                                fraction: 1.0,
                                elapsed_secs: install_started.elapsed().as_secs(),
                                log_tail: if out.stdout.trim().is_empty() {
                                    progression.rolling_logs.into_iter().collect()
                                } else {
                                    let mut tail: Vec<String> = out
                                        .stdout
                                        .lines()
                                        .map(dictator_liberated_core::vm::strip_ansi_escapes)
                                        .filter(|l| !l.trim().is_empty())
                                        .rev()
                                        .take(40)
                                        .collect();
                                    tail.reverse();
                                    tail
                                },
                                error: None,
                            },
                        );
                        let _ = st
                            .journal
                            .append("plugins", &format!("Installed VM add-on '{slug_for_task}'"))
                            .await;
                    }
                    PluginExecOutcome::Completed(out) => {
                        for line in out
                            .stdout
                            .lines()
                            .chain(out.stderr.lines())
                            .map(dictator_liberated_core::vm::strip_ansi_escapes)
                            .filter(|l| !l.trim().is_empty())
                            .rev()
                            .take(40)
                            .collect::<Vec<_>>()
                            .into_iter()
                            .rev()
                        {
                            st.push_vm_log_line(format!("[{slug_for_task}] {line}")).await;
                        }
                        let err_msg = if !out.stderr.trim().is_empty() {
                            out.stderr.trim().to_string()
                        } else {
                            let stdout_tail: Vec<&str> = out
                                .stdout
                                .lines()
                                .map(str::trim)
                                .filter(|l| !l.is_empty())
                                .rev()
                                .take(4)
                                .collect::<Vec<_>>()
                                .into_iter()
                                .rev()
                                .collect();
                            if stdout_tail.is_empty() {
                                format!("plugin installer exited with status {}", out.exit_code)
                            } else {
                                stdout_tail.join(" | ")
                            }
                        };
                        let err_summary: String = err_msg
                            .lines()
                            .map(str::trim)
                            .filter(|l| !l.is_empty())
                            .rev()
                            .take(4)
                            .collect::<Vec<_>>()
                            .into_iter()
                            .rev()
                            .collect::<Vec<_>>()
                            .join(" | ");
                        let _ = st
                            .journal
                            .append(
                                "plugins",
                                &format!(
                                    "Failed to install VM add-on '{slug_for_task}' (exit {}): {err_summary}",
                                    out.exit_code
                                ),
                            )
                            .await;
                        st.push_vm_log_line(format!("[{slug_for_task}] ERROR: {err_msg}"))
                            .await;
                        {
                            let mut rt = st.runtime.lock().await;
                            rt.installing_plugin = None;
                            rt.poller.plugin_install_active = false;
                            let entry = rt
                                .plugin_install_errors
                                .entry(slug_for_task.clone())
                                .or_insert((0, None));
                            entry.0 = entry.0.saturating_add(1);
                            entry.1 = Some(if err_summary.is_empty() {
                                err_msg.clone()
                            } else {
                                err_summary.clone()
                            });
                        }
                        st.emitter.emit_typed(
                            EVENT_PLUGIN_INSTALL_PROGRESS,
                            &PluginInstallProgressPayload {
                                slug: slug_for_task.clone(),
                                stage: InstallStage::Failed,
                                fraction: 1.0,
                                elapsed_secs: 2,
                                log_tail: vec![err_msg.clone()],
                                error: Some(err_msg),
                            },
                        );
                    }
                    PluginExecOutcome::Paused => {
                        if st.vm_mgr.is_setup_paused().await {
                            {
                                let mut rt = st.runtime.lock().await;
                                rt.installing_plugin = None;
                                rt.poller.plugin_install_active = false;
                                rt.paused_plugin_slug = Some(slug_for_task.clone());
                                rt.workspace_setup_paused = true;
                                rt.workspace_paused_stage = Some("installing-plugin".into());
                            }
                            st.push_vm_log_line(format!(
                                "[{slug_for_task}] Paused cleanly; ready to resume"
                            ))
                            .await;
                        }
                    }
                    PluginExecOutcome::Failed(err_msg) => {
                        let _ = st
                            .journal
                            .append(
                                "plugins",
                                &format!("Failed to install VM add-on '{slug_for_task}': {err_msg}"),
                            )
                            .await;
                        st.push_vm_log_line(format!("[{slug_for_task}] ERROR: {err_msg}"))
                            .await;
                        {
                            let mut rt = st.runtime.lock().await;
                            rt.installing_plugin = None;
                            rt.poller.plugin_install_active = false;
                            let entry = rt
                                .plugin_install_errors
                                .entry(slug_for_task.clone())
                                .or_insert((0, None));
                            entry.0 = entry.0.saturating_add(1);
                            entry.1 = Some(err_msg.clone());
                        }
                        st.emitter.emit_typed(
                            EVENT_PLUGIN_INSTALL_PROGRESS,
                            &PluginInstallProgressPayload {
                                slug: slug_for_task.clone(),
                                stage: InstallStage::Failed,
                                fraction: 1.0,
                                elapsed_secs: 2,
                                log_tail: vec![err_msg.clone()],
                                error: Some(err_msg),
                            },
                        );
                    }
                }
                {
                    let mut guard = st.plugin_install_task.lock().await;
                    if guard.as_ref().is_some_and(|(id, _)| *id == task_id) {
                        *guard = None;
                    }
                }
                let _ = st.emit_snapshot(None).await;
                if !st.vm_mgr.is_setup_paused().await {
                    st.drain_queued_plugin_installs_if_ready().await;
                }
            });
            *self.plugin_install_task.lock().await = Some((task_id, handle));
            let _ = self.emit_snapshot(None).await;
            return Ok(self.list_plugins_inner().await);
        }

        // Mock-platform completion ONLY when VM is genuinely Ready.
        let progression = run_14_stage_progression(&clean, None);
        let active_stages = [
            InstallStage::Waiting,
            InstallStage::Stopping,
            InstallStage::Preparing,
            InstallStage::Booting,
            InstallStage::Network,
            InstallStage::Installing,
            InstallStage::Environment,
            InstallStage::Pip,
            InstallStage::Model,
            InstallStage::Service,
            InstallStage::Restarting,
            InstallStage::Done,
        ];
        let total = active_stages.len() as f32;
        for (idx, stage) in active_stages.iter().copied().enumerate() {
            let log_tail: Vec<String> = progression
                .rolling_logs
                .iter()
                .take(idx + 1)
                .cloned()
                .collect();
            self.emitter.emit_typed(
                EVENT_PLUGIN_INSTALL_PROGRESS,
                &PluginInstallProgressPayload {
                    slug: clean.clone(),
                    stage,
                    fraction: ((idx + 1) as f32 / total).clamp(0.0, 1.0),
                    elapsed_secs: (idx + 1) as u64,
                    log_tail,
                    error: None,
                },
            );
        }

        if let Err(err) = self
            .plugin_mgr
            .mark_installed(&clean, plugin_def.script_sha256, false, Utc::now())
            .await
        {
            let msg = err.to_string();
            {
                let mut rt = self.runtime.lock().await;
                rt.poller.plugin_install_active = false;
                let entry = rt
                    .plugin_install_errors
                    .entry(clean.clone())
                    .or_insert((0, None));
                entry.0 = entry.0.saturating_add(1);
                entry.1 = Some(msg.clone());
            }
            let _ = self.emit_snapshot(None).await;
            return Err(msg);
        }

        {
            let mut rt = self.runtime.lock().await;
            if !rt.installed_vm_plugins.contains(&clean) {
                rt.installed_vm_plugins.push(clean.clone());
            }
            rt.plugin_install_errors.remove(&clean);
            rt.installing_plugin = None;
            rt.poller.plugin_install_active = false;
            self.persist_config_and_seal(&rt).await;
        }
        let _ = self
            .journal
            .append("plugins", &format!("Installed VM add-on '{clean}'"))
            .await;
        let _ = self.emit_snapshot(None).await;
        self.drain_queued_plugin_installs_if_ready().await;
        Ok(self.list_plugins_inner().await)
    }

    pub async fn remove_plugin_inner(&self, slug: String) -> Result<PluginsSnapshot, String> {
        let clean = slug.trim().to_ascii_lowercase();
        if matches!(clean.as_str(), "toolbox" | "deep-memory") {
            return Err("Built-in core VM add-on cannot be removed.".into());
        }
        {
            let mut rt = self.runtime.lock().await;
            rt.installed_vm_plugins.retain(|s| s != &clean);
            rt.queued_plugin_installs.retain(|s| s != &clean);
            rt.plugin_install_errors.remove(&clean);
            if clean == "whisper" {
                rt.whisper_user_removed = true;
            }
            self.persist_config_and_seal(&rt).await;
        }
        if self.vm_mgr.phase().await == VmPhase::Ready
            && !clean.is_empty()
            && clean
                .bytes()
                .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
        {
            let roots = self.roots();
            let rm_cmd = format!("rm -f /opt/dictator-liberated/plugins/{clean}.installed");
            let _ = self
                .guest_executor
                .exec_console_with_timeout(&roots, &rm_cmd, Duration::from_secs(10))
                .await;
        }
        let _ = self.plugin_mgr.remove_installed(&clean).await;
        let _ = self.emit_snapshot(None).await;
        Ok(self.list_plugins_inner().await)
    }

    fn resolve_mcp_transport(input: &InstallMcpServerInput) -> &'static str {
        if let Some(raw_t) = input.transport.as_deref() {
            let t = raw_t.trim().to_ascii_lowercase();
            if t == "streamable-http" || t == "http" || t == "sse" {
                return "streamable-http";
            }
            if t == "stdio" {
                return "stdio";
            }
        }
        if input
            .url
            .as_deref()
            .is_some_and(|u| !u.trim().is_empty())
            || input.command.trim().starts_with("http://")
            || input.command.trim().starts_with("https://")
        {
            "streamable-http"
        } else {
            "stdio"
        }
    }

    fn parse_mcp_jsonrpc_body(body: &[u8]) -> Option<serde_json::Value> {
        let text = String::from_utf8_lossy(body);
        let trimmed = text.trim();
        if trimmed.is_empty() {
            return None;
        }
        if let Ok(v) = serde_json::from_str::<serde_json::Value>(trimmed) {
            return Some(v);
        }
        // Handle text/event-stream (SSE) payloads containing `data: {...}` lines.
        let mut last_parsed = None;
        for line in trimmed.lines() {
            let l = line.trim();
            if let Some(payload) = l.strip_prefix("data:") {
                let p = payload.trim();
                if p.is_empty() || p == "[DONE]" {
                    continue;
                }
                if let Ok(v) = serde_json::from_str::<serde_json::Value>(p) {
                    last_parsed = Some(v);
                }
            }
        }
        last_parsed
    }

    pub(crate) async fn sync_custom_mcp_servers_to_guest(&self) {
        if self.platform.platform_name() == "mock" {
            return;
        }
        if self.vm_mgr.phase().await != VmPhase::Ready {
            return;
        }
        let (servers, retired) = {
            let rt = self.runtime.lock().await;
            (
                rt.config.custom_mcp_servers.clone(),
                rt.config.retired_mcp_servers.clone(),
            )
        };
        let vault = self.platform.secret_vault();
        let mut custom_map = serde_json::Map::new();
        for srv in &servers {
            let transport = srv.effective_transport();
            if transport == "streamable-http" {
                let url = srv
                    .url
                    .as_deref()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .unwrap_or_else(|| srv.command.trim())
                    .to_string();
                if url.is_empty() {
                    continue;
                }
                let mut headers_map = serde_json::Map::new();
                for (k, v) in &srv.headers {
                    if !k.eq_ignore_ascii_case("authorization") && !k.trim().is_empty() {
                        headers_map.insert(k.trim().to_string(), serde_json::Value::String(v.clone()));
                    }
                }
                if srv.has_auth_token {
                    if let Ok(Some(tok)) = vault
                        .get(MCP_SECRET_SERVICE, &format!("{}.auth_token", srv.id))
                        .await
                    {
                        let t = tok.trim();
                        if !t.is_empty() {
                            let auth_val = if t.starts_with("Bearer ")
                                || t.starts_with("Basic ")
                                || t.starts_with("Token ")
                            {
                                t.to_string()
                            } else {
                                format!("Bearer {t}")
                            };
                            headers_map.insert(
                                "Authorization".to_string(),
                                serde_json::Value::String(auth_val),
                            );
                        }
                    }
                }
                let mut entry = serde_json::Map::new();
                entry.insert(
                    "transport".to_string(),
                    serde_json::Value::String("streamable-http".to_string()),
                );
                entry.insert("url".to_string(), serde_json::Value::String(url));
                if !headers_map.is_empty() {
                    entry.insert("headers".to_string(), serde_json::Value::Object(headers_map));
                }
                custom_map.insert(srv.id.clone(), serde_json::Value::Object(entry));
            } else {
                let mut env_map = serde_json::Map::new();
                for k in &srv.env_keys {
                    let clean_k = k.trim();
                    if clean_k.is_empty() {
                        continue;
                    }
                    if let Ok(Some(val)) = vault
                        .get(MCP_SECRET_SERVICE, &format!("{}.env.{clean_k}", srv.id))
                        .await
                    {
                        env_map.insert(
                            clean_k.to_string(),
                            serde_json::Value::String(val.to_string()),
                        );
                    }
                }
                let mut entry = serde_json::Map::new();
                entry.insert(
                    "transport".to_string(),
                    serde_json::Value::String("stdio".to_string()),
                );
                entry.insert(
                    "command".to_string(),
                    serde_json::Value::String(srv.command.clone()),
                );
                entry.insert(
                    "args".to_string(),
                    serde_json::Value::Array(
                        srv.args
                            .iter()
                            .map(|a| serde_json::Value::String(a.clone()))
                            .collect(),
                    ),
                );
                entry.insert(
                    "declared_secrets".to_string(),
                    serde_json::Value::Array(
                        srv.declared_secrets
                            .iter()
                            .map(|s| serde_json::Value::String(s.clone()))
                            .collect(),
                    ),
                );
                if !env_map.is_empty() {
                    entry.insert("env".to_string(), serde_json::Value::Object(env_map));
                }
                custom_map.insert(srv.id.clone(), serde_json::Value::Object(entry));
            }
        }

        let payload = serde_json::json!({
            "custom_mcp_servers": custom_map,
            "retired_mcp_servers": retired,
        });
        let Ok(payload_str) = serde_json::to_string(&payload) else {
            return;
        };
        const TMP_SYNC_PATH: &str = "/tmp/dictator-mcp-sync.json";
        let roots = self.roots();
        if !HermesBridgeRuntime::write_guest_file_chunked(
            &roots,
            &self.guest_executor,
            TMP_SYNC_PATH,
            &payload_str,
            "600",
        )
        .await
        {
            return;
        }
        let merge_and_sync_cmd = concat!(
            "python3 -c 'import json, os, pathlib, pwd; ",
            "spec_p = pathlib.Path(\"/var/lib/dictator-liberated/hermes/spec.json\"); ",
            "legacy_p = pathlib.Path(\"/opt/dictator-liberated/bootstrap/spec.json\"); ",
            "patch_p = pathlib.Path(\"/tmp/dictator-mcp-sync.json\"); ",
            "spec_p.parent.mkdir(parents=True, exist_ok=True); ",
            "os.chmod(spec_p.parent, 0o700); ",
            "src_p = spec_p if spec_p.exists() else (legacy_p if legacy_p.exists() else None); ",
            "spec = json.loads(src_p.read_text(encoding=\"utf-8\")) if src_p is not None else {}; ",
            "patch = json.loads(patch_p.read_text(encoding=\"utf-8\")); ",
            "spec[\"custom_mcp_servers\"] = patch.get(\"custom_mcp_servers\", {}); ",
            "spec[\"retired_mcp_servers\"] = patch.get(\"retired_mcp_servers\", []); ",
            "tmp_p = spec_p.with_name(f\".{spec_p.name}.tmp.{os.getpid()}\"); ",
            "tmp_p.write_text(json.dumps(spec, indent=2) + \"\\n\", encoding=\"utf-8\"); ",
            "os.chmod(tmp_p, 0o600); ",
            "os.replace(tmp_p, spec_p); ",
            "os.chmod(spec_p, 0o600); ",
            "pw = pwd.getpwnam(\"dictator-liberated\"); ",
            "os.chown(spec_p.parent, pw.pw_uid, pw.pw_gid); ",
            "os.chown(spec_p, pw.pw_uid, pw.pw_gid); ",
            "patch_p.unlink(missing_ok=True)' && ",
            "runuser -u dictator-liberated -- /usr/bin/python3 /opt/dictator-liberated/bootstrap/sync_hermes_boot.py ",
            "--hermes-home /home/dictator-liberated/.hermes ",
            "--spec-json /var/lib/dictator-liberated/hermes/spec.json ",
            "--proxy-url http://127.0.0.1:8080 ",
            "--api-key-env API_SERVER_KEY ",
            "--gateway-host 127.0.0.1 ",
            "--gateway-port 8642 ",
            "--api-server-enabled true && ",
            "(systemctl restart dictator-liberated-hermes-agent.service 2>/dev/null || systemctl restart dictator-liberated-hermes-gateway.service 2>/dev/null || true)"
        );
        let _ = self
            .guest_executor
            .exec_console_with_timeout(&roots, merge_and_sync_cmd, Duration::from_secs(30))
            .await;
    }

    pub async fn install_mcp_server_inner(
        &self,
        input: InstallMcpServerInput,
    ) -> Result<PluginsSnapshot, String> {
        validate_custom_mcp_id(&input.id).map_err(|e| e.to_string())?;
        let transport = Self::resolve_mcp_transport(&input);
        let (effective_url, effective_command) = if transport == "streamable-http" {
            let url = input
                .url
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .unwrap_or_else(|| input.command.trim())
                .to_string();
            if !(url.starts_with("http://") || url.starts_with("https://")) {
                return Err("MCP server URL must start with http:// or https://".into());
            }
            (Some(url.clone()), url)
        } else {
            let cmd = input.command.trim().to_string();
            if cmd.is_empty() {
                return Err("MCP server command cannot be empty".into());
            }
            (None, cmd)
        };

        // Strip Authorization header from persisted headers and vault it as auth_token instead.
        let mut clean_headers = BTreeMap::new();
        let mut extracted_auth_header: Option<String> = None;
        for (k, v) in &input.headers {
            let ck = k.trim();
            if ck.is_empty() {
                continue;
            }
            if ck.eq_ignore_ascii_case("authorization") {
                let trimmed = v.trim();
                if !trimmed.is_empty() {
                    let stripped = trimmed
                        .strip_prefix("Bearer ")
                        .or_else(|| trimmed.strip_prefix("bearer "))
                        .unwrap_or(trimmed)
                        .trim();
                    if !stripped.is_empty() {
                        extracted_auth_header = Some(stripped.to_string());
                    }
                }
            } else {
                clean_headers.insert(ck.to_string(), v.clone());
            }
        }

        let effective_token = input
            .auth_token
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(ToString::to_string)
            .or(extracted_auth_header);

        let vault = self.platform.secret_vault();
        if let Some(ref tok) = effective_token {
            vault
                .set(MCP_SECRET_SERVICE, &format!("{}.auth_token", input.id), tok)
                .await
                .map_err(|e| e.to_string())?;
        }

        let mut new_env_keys: Vec<String> = Vec::new();
        for (k, v) in &input.env {
            let ck = k.trim();
            if ck.is_empty() || v.is_empty() {
                continue;
            }
            vault
                .set(MCP_SECRET_SERVICE, &format!("{}.env.{ck}", input.id), v)
                .await
                .map_err(|e| e.to_string())?;
            new_env_keys.push(ck.to_string());
        }

        {
            let mut rt = self.runtime.lock().await;
            let existing = rt
                .config
                .custom_mcp_servers
                .iter()
                .find(|s| s.id == input.id)
                .cloned();
            if rt.config.custom_mcp_servers.len() >= MAX_MCP_SERVERS && existing.is_none() {
                return Err(format!("maximum of {MAX_MCP_SERVERS} MCP servers reached"));
            }
            let has_auth_token = effective_token.is_some()
                || existing.as_ref().is_some_and(|e| e.has_auth_token);
            let mut merged_env_keys = existing
                .as_ref()
                .map(|e| e.env_keys.clone())
                .unwrap_or_default();
            for k in new_env_keys {
                if !merged_env_keys.contains(&k) {
                    merged_env_keys.push(k);
                }
            }
            merged_env_keys.sort();
            rt.config.retired_mcp_servers.retain(|r| r != &input.id);
            rt.config.custom_mcp_servers.retain(|s| s.id != input.id);
            rt.config.custom_mcp_servers.push(CustomMcpServer {
                id: input.id,
                command: effective_command,
                args: input.args,
                declared_secrets: input.declared_secrets,
                transport: transport.to_string(),
                url: effective_url,
                has_auth_token,
                headers: clean_headers,
                env_keys: merged_env_keys,
            });
            self.persist_config_and_seal(&rt).await;
        }
        self.sync_custom_mcp_servers_to_guest().await;
        let _ = self.emit_snapshot(None).await;
        Ok(self.list_plugins_inner().await)
    }

    pub async fn remove_mcp_server_inner(&self, id: String) -> Result<PluginsSnapshot, String> {
        let existing = {
            let rt = self.runtime.lock().await;
            rt.config
                .custom_mcp_servers
                .iter()
                .find(|s| s.id == id)
                .cloned()
        };
        if let Some(srv) = existing {
            let vault = self.platform.secret_vault();
            let _ = vault
                .delete(MCP_SECRET_SERVICE, &format!("{}.auth_token", srv.id))
                .await;
            for k in &srv.env_keys {
                let _ = vault
                    .delete(MCP_SECRET_SERVICE, &format!("{}.env.{k}", srv.id))
                    .await;
            }
        }
        {
            let mut rt = self.runtime.lock().await;
            rt.config.retire_mcp_server(&id);
            rt.mcp_tool_rules.remove(&id);
            self.persist_config_and_seal(&rt).await;
        }
        self.sync_custom_mcp_servers_to_guest().await;
        let _ = self.emit_snapshot(None).await;
        Ok(self.list_plugins_inner().await)
    }

    pub async fn test_mcp_server_inner(
        &self,
        input: InstallMcpServerInput,
    ) -> Result<McpServerTestResultDto, String> {
        let transport = Self::resolve_mcp_transport(&input);
        if transport == "streamable-http" {
            let url = input
                .url
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .unwrap_or_else(|| input.command.trim())
                .to_string();
            if !(url.starts_with("http://") || url.starts_with("https://")) {
                return Ok(McpServerTestResultDto {
                    ok: false,
                    transport: transport.into(),
                    status_message: "URL must start with http:// or https://".into(),
                    tools_count: 0,
                    tool_names: Vec::new(),
                });
            }

            let mut headers = BTreeMap::new();
            headers.insert("Content-Type".to_string(), "application/json".to_string());
            headers.insert(
                "Accept".to_string(),
                "application/json, text/event-stream".to_string(),
            );
            let mut auth_from_header: Option<String> = None;
            for (k, v) in &input.headers {
                let ck = k.trim();
                if ck.is_empty() {
                    continue;
                }
                if ck.eq_ignore_ascii_case("authorization") {
                    let tv = v.trim();
                    if !tv.is_empty() {
                        auth_from_header = Some(tv.to_string());
                    }
                } else {
                    headers.insert(ck.to_string(), v.clone());
                }
            }

            let resolved_auth = if let Some(tok) = input
                .auth_token
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
            {
                Some(
                    if tok.starts_with("Bearer ")
                        || tok.starts_with("Basic ")
                        || tok.starts_with("Token ")
                    {
                        tok.to_string()
                    } else {
                        format!("Bearer {tok}")
                    },
                )
            } else if let Some(hdr) = auth_from_header {
                Some(hdr)
            } else if !input.id.trim().is_empty() {
                self.platform
                    .secret_vault()
                    .get(MCP_SECRET_SERVICE, &format!("{}.auth_token", input.id.trim()))
                    .await
                    .ok()
                    .flatten()
                    .map(|z| {
                        let t = z.trim();
                        if t.starts_with("Bearer ")
                            || t.starts_with("Basic ")
                            || t.starts_with("Token ")
                        {
                            t.to_string()
                        } else {
                            format!("Bearer {t}")
                        }
                    })
            } else {
                None
            };
            if let Some(auth_val) = resolved_auth {
                headers.insert("Authorization".to_string(), auth_val);
            }

            let http_client = ProxyRoutedHttpClient {
                fallback_http: self.platform.http_client(),
                local_http: LocalValidatedHttpClient::new(&self.platform),
            };

            let init_body = serde_json::json!({
                "jsonrpc": "2.0",
                "id": 1,
                "method": "initialize",
                "params": {
                    "protocolVersion": "2024-11-05",
                    "capabilities": {},
                    "clientInfo": { "name": "dictator-liberated", "version": env!("CARGO_PKG_VERSION") }
                }
            })
            .to_string()
            .into_bytes();

            let init_resp = match http_client
                .send_request(EphemeralHttpRequest {
                    method: HttpMethod::Post,
                    url: url.clone(),
                    headers: headers.clone(),
                    body: init_body,
                    timeout_ms: 15_000,
                    follow_redirects: false,
                    verify_remote_ip_within_ms: Some(3_000),
                })
                .await
            {
                Ok(r) => r,
                Err(err) => {
                    return Ok(McpServerTestResultDto {
                        ok: false,
                        transport: transport.into(),
                        status_message: format!("Connection failed: {err}"),
                        tools_count: 0,
                        tool_names: Vec::new(),
                    });
                }
            };

            if init_resp.status >= 400 {
                let snippet: String = String::from_utf8_lossy(&init_resp.body)
                    .trim()
                    .chars()
                    .take(140)
                    .collect();
                let msg = if init_resp.status == 401 || init_resp.status == 403 {
                    format!(
                        "Authentication failed (HTTP {}){}",
                        init_resp.status,
                        if snippet.is_empty() {
                            String::new()
                        } else {
                            format!(": {snippet}")
                        }
                    )
                } else {
                    format!(
                        "HTTP {}{}",
                        init_resp.status,
                        if snippet.is_empty() {
                            String::new()
                        } else {
                            format!(" — {snippet}")
                        }
                    )
                };
                return Ok(McpServerTestResultDto {
                    ok: false,
                    transport: transport.into(),
                    status_message: msg,
                    tools_count: 0,
                    tool_names: Vec::new(),
                });
            }

            if let Some(parsed) = Self::parse_mcp_jsonrpc_body(&init_resp.body) {
                if let Some(err_obj) = parsed.get("error") {
                    let err_msg = err_obj
                        .get("message")
                        .and_then(serde_json::Value::as_str)
                        .unwrap_or("JSON-RPC initialize error");
                    return Ok(McpServerTestResultDto {
                        ok: false,
                        transport: transport.into(),
                        status_message: format!("MCP error: {err_msg}"),
                        tools_count: 0,
                        tool_names: Vec::new(),
                    });
                }
            }

            let mut list_headers = headers;
            if let Some((_, session_id)) = init_resp
                .headers
                .iter()
                .find(|(k, _)| k.eq_ignore_ascii_case("mcp-session-id"))
            {
                if !session_id.trim().is_empty() {
                    list_headers.insert("Mcp-Session-Id".to_string(), session_id.trim().to_string());
                }
            }

            let list_body = serde_json::json!({
                "jsonrpc": "2.0",
                "id": 2,
                "method": "tools/list",
                "params": {}
            })
            .to_string()
            .into_bytes();

            let mut tool_names: Vec<String> = Vec::new();
            if let Ok(list_resp) = http_client
                .send_request(EphemeralHttpRequest {
                    method: HttpMethod::Post,
                    url,
                    headers: list_headers,
                    body: list_body,
                    timeout_ms: 15_000,
                    follow_redirects: false,
                    verify_remote_ip_within_ms: Some(3_000),
                })
                .await
            {
                if list_resp.status < 400 {
                    if let Some(parsed) = Self::parse_mcp_jsonrpc_body(&list_resp.body) {
                        if let Some(arr) = parsed
                            .pointer("/result/tools")
                            .and_then(serde_json::Value::as_array)
                        {
                            for t in arr {
                                if let Some(n) = t.get("name").and_then(serde_json::Value::as_str) {
                                    tool_names.push(n.to_string());
                                }
                            }
                        }
                    }
                }
            }

            let count = tool_names.len();
            let plural = if count == 1 { "" } else { "s" };
            return Ok(McpServerTestResultDto {
                ok: true,
                transport: transport.into(),
                status_message: format!("Connected · {count} tool{plural} discovered"),
                tools_count: count,
                tool_names,
            });
        }

        // stdio transport validation
        let cmd = input.command.trim();
        if cmd.is_empty() {
            return Ok(McpServerTestResultDto {
                ok: false,
                transport: "stdio".into(),
                status_message: "Command cannot be empty".into(),
                tools_count: 0,
                tool_names: Vec::new(),
            });
        }
        let bin = cmd.split_whitespace().next().unwrap_or(cmd);
        let safe_bin = !bin.is_empty()
            && bin.len() <= 128
            && bin
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'/' | b'.' | b'_' | b'-'));
        if self.platform.platform_name() != "mock" && self.vm_mgr.phase().await == VmPhase::Ready {
            if !safe_bin {
                return Ok(McpServerTestResultDto {
                    ok: false,
                    transport: "stdio".into(),
                    status_message: format!("Invalid executable name '{bin}'"),
                    tools_count: 0,
                    tool_names: Vec::new(),
                });
            }
            let check_cmd = format!("command -v '{bin}' >/dev/null 2>&1");
            match self
                .guest_executor
                .exec_console_with_timeout(&self.roots(), &check_cmd, Duration::from_secs(10))
                .await
            {
                Ok(out) if out.exit_code == 0 => {
                    return Ok(McpServerTestResultDto {
                        ok: true,
                        transport: "stdio".into(),
                        status_message: format!("Launcher '{bin}' verified in virtual computer"),
                        tools_count: 0,
                        tool_names: Vec::new(),
                    });
                }
                _ => {
                    return Ok(McpServerTestResultDto {
                        ok: false,
                        transport: "stdio".into(),
                        status_message: format!(
                            "Launcher '{bin}' not found in virtual computer PATH"
                        ),
                        tools_count: 0,
                        tool_names: Vec::new(),
                    });
                }
            }
        }
        Ok(McpServerTestResultDto {
            ok: true,
            transport: "stdio".into(),
            status_message: format!("Command '{bin}' looks valid (start VM to verify PATH)"),
            tools_count: 0,
            tool_names: Vec::new(),
        })
    }

    pub async fn update_mcp_tool_rule_inner(
        &self,
        server_id: String,
        tool_name: String,
        decision: String,
    ) -> Result<PluginsSnapshot, String> {
        let parsed = RuleDecision::from_raw(&decision);
        {
            let mut rt = self.runtime.lock().await;
            rt.mcp_tool_rules
                .entry(server_id)
                .or_default()
                .insert(tool_name, parsed);
        }
        Ok(self.list_plugins_inner().await)
    }

    pub async fn get_agent_profile_files_inner(&self) -> Result<AgentProfileFilesDto, String> {
        let roots = self.roots();
        roots
            .ensure_agent_profile_files()
            .map_err(|e| e.to_string())?;
        let specs = [
            ("soul", "SOUL.md", roots.agent_soul_path()),
            ("user", "USER.md", roots.agent_user_profile_path()),
            ("memory", "MEMORY.md", roots.agent_memory_file_path()),
        ];
        let mut files = Vec::with_capacity(specs.len());
        for (id, file_name, path) in specs {
            let meta = std::fs::metadata(&path).ok();
            let exists = meta.as_ref().is_some_and(|m| m.is_file());
            let size_bytes = meta
                .as_ref()
                .filter(|m| m.is_file())
                .map(|m| m.len())
                .unwrap_or(0);
            let updated_at = meta
                .as_ref()
                .filter(|m| m.is_file())
                .and_then(|m| m.modified().ok())
                .map(|mtime| DateTime::<Utc>::from(mtime).to_rfc3339());
            files.push(AgentProfileFileInfoDto {
                id: id.to_string(),
                file_name: file_name.to_string(),
                path: path.display().to_string(),
                exists,
                size_bytes,
                updated_at,
            });
        }
        Ok(AgentProfileFilesDto {
            profile_dir: roots.agent_profile_dir().display().to_string(),
            files,
        })
    }

    pub async fn open_agent_profile_file_inner(
        &self,
        target: String,
    ) -> Result<AgentProfileFilesDto, String> {
        let key = target.trim();
        let target_kind = match key {
            "soul" | "user" | "memory" | "folder" => key,
            _ => {
                return Err(format!(
                    "Invalid agent profile target '{target}': expected 'soul', 'user', 'memory', or 'folder'"
                ));
            }
        };
        let roots = self.roots();
        roots
            .ensure_agent_profile_files()
            .map_err(|e| e.to_string())?;
        let open_path = match target_kind {
            "soul" => roots.agent_soul_path(),
            "user" => roots.agent_user_profile_path(),
            "memory" => roots.agent_memory_file_path(),
            "folder" => roots.agent_profile_dir(),
            _ => unreachable!(),
        };
        if !cfg!(test) && self.platform.platform_name() != "mock" {
            #[cfg(target_os = "linux")]
            {
                let mut cmd = std::process::Command::new("xdg-open");
                cmd.arg(&open_path)
                    .stdin(std::process::Stdio::null())
                    .stdout(std::process::Stdio::null())
                    .stderr(std::process::Stdio::null());
                let mut child = cmd
                    .spawn()
                    .map_err(|e| format!("Failed to open agent profile path: {e}"))?;
                std::thread::spawn(move || {
                    let _ = child.wait();
                });
            }
            #[cfg(target_os = "windows")]
            {
                use std::os::windows::process::CommandExt;
                const CREATE_NO_WINDOW: u32 = 0x0800_0000;
                let mut cmd = std::process::Command::new("cmd");
                cmd.args(["/C", "start", ""])
                    .arg(&open_path)
                    .creation_flags(CREATE_NO_WINDOW)
                    .stdin(std::process::Stdio::null())
                    .stdout(std::process::Stdio::null())
                    .stderr(std::process::Stdio::null());
                let mut child = cmd
                    .spawn()
                    .map_err(|e| format!("Failed to open agent profile path: {e}"))?;
                std::thread::spawn(move || {
                    let _ = child.wait();
                });
            }
            #[cfg(not(any(target_os = "linux", target_os = "windows")))]
            {
                let _ = &open_path;
            }
        }
        self.get_agent_profile_files_inner().await
    }

    pub async fn get_memory_snapshot_inner(&self) -> Result<MemorySnapshot, String> {
        let items = self.memory_store.list().await.map_err(|e| e.to_string())?;
        let deep_paused = self.deep_memory.is_paused().await;
        let gen = self.deep_memory.current_clear_generation();
        let rt = self.runtime.lock().await;
        Ok(MemorySnapshot {
            deep_memory_enabled: rt.deep_memory_enabled,
            deep_memory_paused: deep_paused,
            learn_from_usage: rt.learn_from_usage,
            usage_events_30d: rt.usage_events_30d,
            last_reflection_iso: rt.last_reflection_iso.clone(),
            items,
            clear_generation: gen,
        })
    }

    pub async fn add_memory_inner(
        &self,
        kind: String,
        text: String,
    ) -> Result<MemorySnapshot, String> {
        let parsed_kind = MemoryKind::parse(&kind).map_err(|e| e.to_string())?;
        self.memory_store
            .remember(parsed_kind, &text, "user-ui", Utc::now())
            .await
            .map_err(|e| e.to_string())?;
        let _ = self.emit_snapshot(None).await;
        self.get_memory_snapshot_inner().await
    }

    pub async fn forget_memory_inner(&self, id: u64) -> Result<MemorySnapshot, String> {
        self.memory_store
            .forget(id)
            .await
            .map_err(|e| e.to_string())?;
        let _ = self.emit_snapshot(None).await;
        self.get_memory_snapshot_inner().await
    }

    pub async fn query_deep_memory_inner(
        &self,
        query: String,
    ) -> Result<DeepMemoryQueryResponse, String> {
        if self.deep_memory.is_paused().await || !self.runtime.lock().await.deep_memory_enabled {
            return Ok(DeepMemoryQueryResponse {
                query,
                answer: "Deep Memory is currently paused.".to_string(),
                facts: Vec::new(),
                clear_generation: self.deep_memory.current_clear_generation(),
            });
        }

        let started = Instant::now();
        let cached_before = self.deep_memory.cached_facts().await;
        let empty_embeddings = HashMap::new();
        let recall_res = self
            .deep_memory
            .execute_recall(Utc::now(), |_gen| async {
                let matches = self
                    .memory_store
                    .search_hybrid(&query, None, &empty_embeddings, 5)
                    .await?;
                let mut facts: Vec<String> = matches.into_iter().map(|m| m.item.text).collect();

                let q_terms: Vec<String> = query
                    .split_whitespace()
                    .map(|t| t.trim().to_ascii_lowercase())
                    .filter(|t| !t.is_empty())
                    .collect();
                for cached in cached_before {
                    let lower = cached.to_ascii_lowercase();
                    let matches_query =
                        q_terms.is_empty() || q_terms.iter().any(|term| lower.contains(term));
                    if matches_query && !facts.contains(&cached) {
                        facts.push(cached);
                    }
                }

                let elapsed_ms = started.elapsed().as_millis().min(u128::from(u64::MAX)) as u64;
                Ok((facts, elapsed_ms))
            })
            .await
            .map_err(|e| e.to_string())?;

        match recall_res {
            Some(res) => {
                let answer = if res.facts.is_empty() {
                    "No matching memories found.".to_string()
                } else {
                    res.facts.join(" • ")
                };
                Ok(DeepMemoryQueryResponse {
                    query,
                    answer,
                    facts: res.facts,
                    clear_generation: res.clear_generation,
                })
            }
            None => Ok(DeepMemoryQueryResponse {
                query,
                answer: "Deep Memory recall is currently paused or throttled.".to_string(),
                facts: Vec::new(),
                clear_generation: self.deep_memory.current_clear_generation(),
            }),
        }
    }

    pub async fn set_memory_prefs_inner(
        &self,
        prefs: MemoryPrefsInput,
    ) -> Result<MemorySnapshot, String> {
        if let Some(dm) = prefs.deep_memory_enabled {
            self.deep_memory.set_paused(!dm).await;
        }
        {
            let mut rt = self.runtime.lock().await;
            let mut config_changed = false;
            if let Some(dm) = prefs.deep_memory_enabled {
                rt.deep_memory_enabled = dm;
                rt.config.deep_memory_enabled = dm;
                config_changed = true;
            }
            if let Some(learn) = prefs.learn_from_usage {
                rt.learn_from_usage = learn;
                rt.config.learn_from_usage = learn;
                if !learn {
                    // Opt-in usage log invariant: turning off deletes all stored events immediately.
                    rt.usage_events_30d = 0;
                }
                config_changed = true;
            }
            if config_changed {
                self.persist_config_and_seal(&rt).await;
            }
        }
        if prefs.run_daily_review == Some(true) {
            let now = Utc::now();
            self.memory_store
                .mark_reflection_completed(now)
                .await
                .map_err(|e| e.to_string())?;
            self.runtime.lock().await.last_reflection_iso = Some(now.to_rfc3339());
        }
        let _ = self.emit_snapshot(None).await;
        self.get_memory_snapshot_inner().await
    }

    pub async fn clear_all_memories_inner(&self) -> Result<MemorySnapshot, String> {
        self.memory_store
            .clear_all()
            .await
            .map_err(|e| e.to_string())?;
        let _ = self.deep_memory.clear_all_memories().await;
        {
            let mut rt = self.runtime.lock().await;
            rt.usage_events_30d = 0;
        }
        let _ = self.emit_snapshot(None).await;
        self.get_memory_snapshot_inner().await
    }

    pub async fn get_dictation_config_inner(&self) -> DictationSnapshot {
        let mic = self
            .platform
            .permissions_viewport()
            .check_permission(OsPermissionKind::Microphone)
            .await
            .unwrap_or(PermissionGrantState::NotDetermined);
        let acc = self
            .platform
            .permissions_viewport()
            .check_permission(OsPermissionKind::Accessibility)
            .await
            .unwrap_or(PermissionGrantState::NotDetermined);
        let speech = self
            .platform
            .permissions_viewport()
            .check_permission(OsPermissionKind::SpeechRecognition)
            .await
            .unwrap_or(PermissionGrantState::NotDetermined);

        let rt = self.runtime.lock().await;
        DictationSnapshot {
            config: rt.dictation_config.clone(),
            hud: rt.hud_sm.snapshot().clone(),
            mic_permission: mic,
            accessibility_permission: acc,
            speech_permission: speech,
            recording_shortcut: rt.recording_shortcut,
            downloaded_whisper_models: rt.downloaded_whisper_models.clone(),
            active_whisper_model: rt.active_whisper_model.clone(),
        }
    }

    pub async fn update_dictation_config_inner(
        &self,
        update: DictationConfigUpdate,
    ) -> Result<DictationSnapshot, String> {
        let shortcut_changed = update.enabled.is_some()
            || update.primary_shortcut.is_some()
            || update.shortcut_mode.is_some()
            || update.tap_or_hold_in_tap_mode.is_some();
        let hud_style_changed = update.hud_position.is_some()
            || update.hud_snap_position.is_some()
            || update.hud_placement.is_some()
            || update.processing_style.is_some();
        let mic_mode_changed = update.enabled.is_some()
            || update.release_mic_when_idle.is_some()
            || update.preferred_mic_uid.is_some()
            || update.avoid_bluetooth.is_some();
        let mic_device_changed =
            update.preferred_mic_uid.is_some() || update.avoid_bluetooth.is_some();
        {
            let mut rt = self.runtime.lock().await;
            if let Some(en) = update.enabled {
                rt.dictation_config.enabled = en;
            }
            if let Some(mode) = update.shortcut_mode {
                rt.dictation_config.shortcut_mode = mode;
            }
            if let Some(binding) = update.primary_shortcut {
                rt.dictation_config.primary_shortcut = binding.into_native();
            }
            if let Some(cancel) = update.cancel_shortcut {
                rt.dictation_config.cancel_shortcut = cancel.into_native();
            }
            if let Some(tap_or_hold) = update.tap_or_hold_in_tap_mode {
                rt.dictation_config.tap_or_hold_in_tap_mode = tap_or_hold;
            }
            if let Some(mic_uid) = update.preferred_mic_uid {
                let trimmed = mic_uid.trim();
                rt.dictation_config.preferred_mic_uid = if trimmed.is_empty()
                    || trimmed.eq_ignore_ascii_case("default")
                    || trimmed.eq_ignore_ascii_case("auto")
                    || trimmed.eq_ignore_ascii_case("auto-builtin")
                {
                    None
                } else {
                    Some(trimmed.to_string())
                };
            }
            if let Some(release) = update.release_mic_when_idle {
                rt.dictation_config.release_mic_when_idle = release;
            }
            if let Some(eng) = update.engine {
                rt.dictation_config.engine = eng;
            }
            if let Some(loc) = update.locale {
                let clean = loc.trim();
                rt.dictation_config.locale =
                    if clean.is_empty() || clean.eq_ignore_ascii_case("auto") {
                        None
                    } else {
                        Some(clean.to_string())
                    };
            }
            if let Some(model) = update.whisper_model {
                let clean = model.trim().to_ascii_lowercase();
                if matches!(clean.as_str(), "base" | "small" | "medium") {
                    rt.dictation_config.whisper_model = clean;
                }
            }
            if let Some(langs) = update.extra_whisper_languages {
                let mut normalized = Vec::new();
                for lang in langs {
                    if let Some(code) = normalize_stt_language_code(Some(&lang)) {
                        if !normalized.contains(&code) {
                            normalized.push(code);
                        }
                    }
                }
                rt.dictation_config.extra_whisper_languages = normalized;
            }
            if let Some(v) = update.ai_cleanup {
                rt.dictation_config.ai_cleanup = v;
            }
            if let Some(v) = update.live_typing {
                rt.dictation_config.live_typing = Some(v);
            }
            if let Some(v) = update.restore_clipboard {
                rt.dictation_config.restore_clipboard = v;
            }
            if let Some(v) = update.copy_only {
                rt.dictation_config.copy_only = v;
            }
            if let Some(v) = update.avoid_bluetooth {
                rt.dictation_config.avoid_bluetooth = v;
            }
            if let Some(v) = update.mute_other_audio {
                rt.dictation_config.mute_other_audio = v;
            }
            if let Some(target) = update.voice_shortcut_target {
                rt.dictation_config.voice_shortcut_target = target;
            }
            if let Some(v) = update.sound_effects {
                rt.dictation_config.sound_effects = v;
            }
            if let Some(v) = update.sound_volume {
                rt.dictation_config.sound_volume = v.clamp(0.0, 1.0);
            }
            self.sound_player.sync_config(
                rt.dictation_config.sound_effects,
                rt.dictation_config.sound_volume,
            );
            if let Some(pos) = update.hud_position {
                rt.dictation_config.hud_position = pos;
                if update.hud_snap_position.is_none() {
                    match pos {
                        HudPosition::Top => {
                            rt.dictation_config.hud_snap_position = HudSnapPosition::TopCenter;
                        }
                        HudPosition::Bottom => {
                            rt.dictation_config.hud_snap_position = HudSnapPosition::BottomCenter;
                        }
                        HudPosition::Hidden => {}
                    }
                }
            }
            if let Some(snap) = update.hud_snap_position {
                rt.dictation_config.hud_snap_position = snap;
                if update.hud_position.is_none()
                    && rt.dictation_config.hud_position != HudPosition::Hidden
                {
                    rt.dictation_config.hud_position = snap.to_hud_position();
                }
            }
            if update.hud_position.is_some() || update.hud_snap_position.is_some() {
                let current_snap = rt.dictation_hud_snap();
                if let Some(app) = self.emitter.app_handle() {
                    crate::windows::sync_confirm_overlay_snap(Some(&app), current_snap);
                }
            }
            if let Some(plc) = update.hud_placement {
                rt.dictation_config.hud_placement = plc;
            }
            if let Some(style) = update.processing_style {
                rt.dictation_config.processing_style = style;
            }

            if hud_style_changed && rt.hud_sm.snapshot().phase == HudPhase::Hidden {
                let rm = rt.reduce_motion;
                let dm = rt.dark_mode;
                rt.hud_sm = HudStateMachine::new(
                    rt.dictation_config.hud_position,
                    rt.dictation_config.hud_placement,
                    rt.dictation_config.processing_style,
                    rm,
                    dm,
                );
            }
            self.persist_config_and_seal(&rt).await;
        }
        if shortcut_changed {
            let _ = self.sync_dictation_shortcut_binding().await;
        }
        if mic_mode_changed {
            if mic_device_changed {
                let _ = self.stop_warm_mic_capture().await;
            }
            self.sync_warm_mic_mode().await;
        }
        let _ = self.emit_snapshot(None).await;
        Ok(self.get_dictation_config_inner().await)
    }

    pub async fn start_shortcut_record_inner(&self) -> Result<DictationSnapshot, String> {
        self.runtime.lock().await.recording_shortcut = true;
        Ok(self.get_dictation_config_inner().await)
    }

    pub async fn stop_shortcut_record_inner(
        &self,
        binding: Option<FlexibleShortcutBinding>,
    ) -> Result<DictationSnapshot, String> {
        {
            let mut rt = self.runtime.lock().await;
            rt.recording_shortcut = false;
            if let Some(b) = binding {
                rt.dictation_config.primary_shortcut = b.into_native();
                self.persist_config_and_seal(&rt).await;
            }
        }
        let _ = self.sync_dictation_shortcut_binding().await;
        self.sync_warm_mic_mode().await;
        let _ = self.emit_snapshot(None).await;
        Ok(self.get_dictation_config_inner().await)
    }

    pub async fn advance_onboarding_inner(
        &self,
        step: Option<String>,
        complete: Option<bool>,
    ) -> Result<DictationSnapshot, String> {
        {
            let mut rt = self.runtime.lock().await;
            if let Some(s) = step {
                rt.dictation_config.onboarding.step = match s.trim().to_ascii_lowercase().as_str() {
                    "intro" | "step1" => OnboardingStep::Intro,
                    "permissions" | "step2" | "revoked-mid-use" | "revoked_mid_use" => {
                        OnboardingStep::Permissions
                    }
                    "speech" | "step3" => OnboardingStep::Speech,
                    "try_it" | "try-it" | "practice" | "step4" => OnboardingStep::TryIt,
                    "ready" | "step5" => OnboardingStep::Ready,
                    other => return Err(format!("unknown onboarding step '{other}'")),
                };
            } else {
                rt.dictation_config.onboarding.step = match rt.dictation_config.onboarding.step {
                    OnboardingStep::Intro => OnboardingStep::Permissions,
                    OnboardingStep::Permissions => OnboardingStep::Speech,
                    OnboardingStep::Speech => OnboardingStep::TryIt,
                    OnboardingStep::TryIt | OnboardingStep::Ready => OnboardingStep::Ready,
                };
            }
            if complete == Some(true) {
                rt.dictation_config.onboarding.completed = true;
                rt.dictation_config.enabled = true;
            }
            self.persist_config_and_seal(&rt).await;
        }
        let _ = self.emit_snapshot(None).await;
        Ok(self.get_dictation_config_inner().await)
    }

    pub async fn trigger_dictation_test_inner(
        &self,
        action: String,
        text: Option<String>,
    ) -> Result<HudSnapshot, String> {
        let now = Utc::now();
        let hud_snap = {
            let mut rt = self.runtime.lock().await;
            match action.trim().to_ascii_lowercase().as_str() {
                "arm" | "armed" => rt.hud_sm.arm(now),
                "listen" | "listening" | "recording" => {
                    rt.hud_sm.start_listening(now);
                    rt.hud_sm.push_audio_meter(
                        AudioMeterBlock {
                            rms_dbfs: -24.0,
                            peak_dbfs: -12.0,
                        },
                        0.05,
                    );
                }
                "transcribing" => {
                    let sample = text.unwrap_or_else(|| "Dictating live transcript".into());
                    rt.hud_sm.update_transcript(&sample, "now", now);
                }
                "cleanup" | "processing" => rt.hud_sm.enter_cleanup(now),
                "done" | "insertion" => rt.hud_sm.finish_insertion(text, now),
                "error" | "error_silence" | "error-silence" => {
                    rt.hud_sm.enter_error_silence(text, now)
                }
                "hide" | "hidden" | "hidden-armed" | "hidden_armed" | "cancel" | "reset" => {
                    rt.hud_sm.hide_immediately()
                }
                other => return Err(format!("unknown dictation HUD test action '{other}'")),
            }
            rt.hud_sm.snapshot().clone()
        };
        let payload = DictationHudEventPayload::from_snapshot(&hud_snap);
        self.emitter.emit_typed(EVENT_DICTATION_HUD_STATE, &payload);
        let _ = self.emit_snapshot(None).await;
        Ok(hud_snap)
    }

    pub async fn open_os_permission_pane_inner(&self, kind: String) -> Result<(), String> {
        let perm = parse_os_permission_kind(&kind)?;
        let res = self
            .platform
            .permissions_viewport()
            .open_permission_settings(perm)
            .await
            .map_err(|e| e.to_string());
        if res.is_ok() {
            if let Some(app) = self.emitter.app_handle() {
                crate::windows::show_permission_guide(&app);
            }
        }
        res
    }

    pub async fn repair_stale_permission_inner(
        &self,
        kind: Option<String>,
    ) -> Result<DictationSnapshot, String> {
        let raw_kind = kind
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or("accessibility");
        let perm = parse_os_permission_kind(raw_kind)?;
        self.platform
            .permissions_viewport()
            .repair_stale_permission(perm)
            .await
            .map_err(|e| e.to_string())?;
        let _ = self.sync_dictation_shortcut_binding().await;
        let _ = self.emit_snapshot(None).await;
        Ok(self.get_dictation_config_inner().await)
    }

    pub async fn toggle_agent_from_tray(&self, app: &AppHandle) -> Result<(), String> {
        let phase = self.vm_mgr.phase().await;
        match phase {
            VmPhase::NotProvisioned => {
                self.start_provisioning_inner(false).await?;
            }
            VmPhase::Stopped | VmPhase::Failed => {
                let _ = self.start_vm_inner(false).await?;
            }
            _ => {
                let _ = self.stop_vm_inner().await?;
            }
        }
        let _ = self.emit_snapshot(Some(app)).await;
        Ok(())
    }

    pub async fn open_main_from_tray_inner(
        &self,
        app: &AppHandle,
        section: Option<String>,
    ) -> Result<(), String> {
        crate::windows::hide_tray_popover(app);
        crate::windows::show_main_window(app);
        if let Some(sec) = section
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
        {
            let _ = self.open_settings_target_inner(sec, None, None).await;
            let _ = self.emit_snapshot(Some(app)).await;
        }
        Ok(())
    }

    pub async fn list_audio_devices_inner(&self) -> Result<Vec<AudioInputDeviceDto>, String> {
        let devices = self
            .platform
            .audio()
            .list_input_devices()
            .await
            .map_err(|e| e.to_string())?;
        Ok(devices
            .into_iter()
            .map(|d| AudioInputDeviceDto {
                uid: d.uid,
                name: d.name,
                transport: match d.transport {
                    AudioTransportKind::BuiltIn => "built-in".into(),
                    AudioTransportKind::Bluetooth => "bluetooth".into(),
                    AudioTransportKind::Usb => "usb".into(),
                    AudioTransportKind::Virtual => "virtual".into(),
                    AudioTransportKind::Other => "other".into(),
                },
                is_default: d.is_default,
            })
            .collect())
    }

    fn normalize_mic_uid(raw: Option<&str>) -> Option<String> {
        let trimmed = raw?.trim();
        if trimmed.is_empty()
            || trimmed.eq_ignore_ascii_case("default")
            || trimmed.eq_ignore_ascii_case("auto")
            || trimmed.eq_ignore_ascii_case("auto-builtin")
        {
            None
        } else {
            Some(trimmed.to_string())
        }
    }

    async fn resolve_selected_mic(&self, requested_uid: Option<&str>) -> (Option<String>, String) {
        let (cfg_uid, avoid_bluetooth) = {
            let rt = self.runtime.lock().await;
            (
                rt.dictation_config.preferred_mic_uid.clone(),
                rt.dictation_config.avoid_bluetooth,
            )
        };
        let preferred_uid = Self::normalize_mic_uid(requested_uid)
            .or_else(|| Self::normalize_mic_uid(cfg_uid.as_deref()));

        let devices = self.platform.audio().list_input_devices().await;
        let lid_state = self
            .platform
            .audio()
            .lid_state()
            .await
            .unwrap_or(LidState::Unknown);

        match devices {
            Ok(devs) if !devs.is_empty() => {
                if let Some(selected) = select_audio_input_device(
                    &devs,
                    preferred_uid.as_deref(),
                    avoid_bluetooth,
                    lid_state,
                ) {
                    return (Some(selected.uid.clone()), selected.name.clone());
                }
                (preferred_uid, "Default microphone".into())
            }
            _ => {
                let label = preferred_uid
                    .clone()
                    .unwrap_or_else(|| "Default microphone".into());
                (preferred_uid, label)
            }
        }
    }

    async fn restore_silenced_output_if_any(&self) {
        if let Some(token) = self.silenced_output.lock().await.take() {
            let _ = self
                .platform
                .audio()
                .restore_output_if_still_silenced(&token)
                .await;
        }
    }

    async fn stop_warm_mic_capture(&self) -> Vec<f32> {
        let Some(mut cap) = self.warm_mic_capture.lock().await.take() else {
            return Vec::new();
        };
        if let Some(tx) = cap.stop_tx.take() {
            let _ = tx.send(());
        }
        let _ = cap.join_handle.await;
        cap.ring
            .lock()
            .map(|r| r.snapshot_trailing_ms(600))
            .unwrap_or_default()
    }

    async fn prune_finished_live_dictation(&self) {
        let stale = {
            let mut guard = self.live_dictation.lock().await;
            if guard
                .as_ref()
                .is_some_and(|cap| cap.join_handle.is_finished())
            {
                guard.take()
            } else {
                None
            }
        };
        if stale.is_some() {
            self.restore_silenced_output_if_any().await;
        }
    }

    async fn sync_warm_mic_mode(&self) {
        if self.platform.platform_name() == "mock" {
            return;
        }
        self.prune_finished_live_dictation().await;
        let should_keep_warm = {
            let rt = self.runtime.lock().await;
            rt.dictation_config.enabled && !rt.dictation_config.release_mic_when_idle
        };
        let busy = self.live_dictation.lock().await.is_some()
            || self.mic_monitor.lock().await.is_some();
        if !should_keep_warm || busy {
            let _ = self.stop_warm_mic_capture().await;
            return;
        }
        {
            let mut warm = self.warm_mic_capture.lock().await;
            if warm.as_ref().is_some_and(|c| c.join_handle.is_finished()) {
                let _ = warm.take();
            }
            if warm.is_some() {
                return;
            }
        }
        let (uid, _) = self.resolve_selected_mic(None).await;
        let Ok(mut stream) = self
            .platform
            .audio()
            .start_capture_16khz_mono(uid.as_deref())
            .await
        else {
            return;
        };
        let (stop_tx, mut stop_rx) = tokio::sync::oneshot::channel();
        let ring = Arc::new(std::sync::Mutex::new(AudioRingBuffer16k::new()));
        let ring_ref = Arc::clone(&ring);
        let join_handle = tokio::spawn(async move {
            let mut next_ms: u64 = 0;
            loop {
                tokio::select! {
                    _ = &mut stop_rx => break,
                    chunk = stream.next_chunk() => {
                        let Some(chunk) = chunk else {
                            break;
                        };
                        let dur_ms = ((chunk.len() as u64) * 1000) / 16_000;
                        if let Ok(mut guard) = ring_ref.lock() {
                            let _ = guard.push_chunk(next_ms, &chunk, false);
                        }
                        next_ms = next_ms.saturating_add(dur_ms.max(1));
                    }
                }
            }
            let _ = stream.stop().await;
        });
        *self.warm_mic_capture.lock().await = Some(WarmMicCapture {
            stop_tx: Some(stop_tx),
            join_handle,
            ring,
        });
    }

    pub async fn start_mic_monitor_inner(&self, device_uid: Option<String>) -> Result<(), String> {
        self.prune_finished_live_dictation().await;
        // Live dictation already owns the universal audio capture + dictator-liberated://mic-level stream.
        if self.live_dictation.lock().await.is_some() {
            return Ok(());
        }
        let _ = self.stop_warm_mic_capture().await;
        if let Some(old) = self.mic_monitor.lock().await.take() {
            stop_active_capture(old).await;
        }
        let (uid, device_name) = self.resolve_selected_mic(device_uid.as_deref()).await;
        let stream = self
            .platform
            .audio()
            .start_capture_16khz_mono(uid.as_deref())
            .await
            .map_err(|e| e.to_string())?;
        let cap = spawn_audio_capture_task(
            stream,
            device_name,
            false,
            None,
            None,
            DictationEngineSelector::Auto,
            false,
            Vec::new(),
            false,
            false,
            false,
            String::new(),
            0,
            self.emitter.clone(),
            Arc::clone(&self.last_mic_level),
            None,
            None,
        );
        *self.mic_monitor.lock().await = Some(cap);
        Ok(())
    }

    pub async fn stop_mic_monitor_inner(&self) -> Result<(), String> {
        if let Some(old) = self.mic_monitor.lock().await.take() {
            stop_active_capture(old).await;
        }
        let mut last = self.last_mic_level.lock().await;
        if let Some(prev) = last.take() {
            let zero = MicLevelSampleDto {
                level: 0.0,
                peak: 0.0,
                dbfs: -96.0,
                speaking: false,
                device: prev.device,
            };
            self.emitter.emit_typed("dictator-liberated://mic-level", &zero);
            *last = Some(zero);
        }
        Ok(())
    }

    pub async fn get_mic_level_snapshot_inner(&self) -> Option<MicLevelSampleDto> {
        self.last_mic_level.lock().await.clone()
    }

    pub async fn start_live_dictation_inner(
        &self,
        app: Option<&AppHandle>,
        device_uid: Option<String>,
        insert_text: Option<bool>,
    ) -> Result<AppSnapshot, String> {
        self.start_live_dictation_with_options(app, device_uid, insert_text, false)
            .await
    }

    pub async fn start_live_dictation_with_options(
        &self,
        app: Option<&AppHandle>,
        device_uid: Option<String>,
        insert_text: Option<bool>,
        suppress_hud: bool,
    ) -> Result<AppSnapshot, String> {
        let _op_guard = self.dictation_op_lock.lock().await;
        self.prune_finished_live_dictation().await;
        if self.live_dictation.lock().await.is_some() {
            return Ok(self.snapshot_inner().await);
        }
        // NORM-658: Feature-gate dictation when VM is not Ready or no ASR engine is installed
        if self.platform.platform_name() != "mock"
            && std::env::var("DICTATOR_LIBERATED_WHISPER_PORT").is_err()
        {
            let vm_ready = self.vm_mgr.phase().await == VmPhase::Ready;
            let has_asr = {
                let rt = self.runtime.lock().await;
                rt.installed_vm_plugins
                    .iter()
                    .any(|p| p == "whisper")
            };
            if !vm_ready || !has_asr {
                let reason = if !vm_ready {
                    "Start your Computer first to use voice dictation.".to_string()
                } else {
                    "Install the Whisper Voice add-on in Extensions to use voice dictation."
                        .to_string()
                };
                self.sound_player.play(ChimeKind::Error);
                let (hud_payload, show_hud, snap_pos) = {
                    let mut rt = self.runtime.lock().await;
                    rt.hud_sm.enter_error_silence(Some(reason.clone()), Utc::now());
                    (
                        DictationHudEventPayload::from_snapshot(rt.hud_sm.snapshot()),
                        rt.dictation_config.hud_position != HudPosition::Hidden,
                        rt.dictation_config.hud_snap_position,
                    )
                };
                self.emitter
                    .emit_typed(EVENT_DICTATION_HUD_STATE, &hud_payload);
                if !suppress_hud && show_hud {
                    if let Some(app_handle) = app {
                        crate::windows::show_dictation_hud(app_handle, snap_pos);
                        let h_clone = app_handle.clone();
                        let rt_ref = Arc::clone(&self.runtime);
                        let emitter_clone = self.emitter.clone();
                        tokio::spawn(async move {
                            tokio::time::sleep(Duration::from_millis(2_500)).await;
                            let payload = {
                                let mut rt = rt_ref.lock().await;
                                if rt.hud_sm.snapshot().phase == HudPhase::ErrorSilence {
                                    rt.hud_sm.hide_immediately();
                                    Some(DictationHudEventPayload::from_snapshot(
                                        rt.hud_sm.snapshot(),
                                    ))
                                } else {
                                    None
                                }
                            };
                            if let Some(payload) = payload {
                                emitter_clone.emit_typed(EVENT_DICTATION_HUD_STATE, &payload);
                                crate::windows::hide_dictation_hud(&h_clone);
                            }
                        });
                    }
                }
                return Err(reason);
            }
        }
        let pre_roll = self.stop_warm_mic_capture().await;
        if let Some(old_mon) = self.mic_monitor.lock().await.take() {
            stop_active_capture(old_mon).await;
        }
        let (uid, device_name) = self.resolve_selected_mic(device_uid.as_deref()).await;
        let stream = match self
            .platform
            .audio()
            .start_capture_16khz_mono(uid.as_deref())
            .await
        {
            Ok(stream) => stream,
            Err(first_err) => {
                if uid.is_some() {
                    match self.platform.audio().start_capture_16khz_mono(None).await {
                        Ok(fallback_stream) => fallback_stream,
                        Err(_) => {
                            self.sound_player.play(ChimeKind::Error);
                            return Err(first_err.to_string());
                        }
                    }
                } else {
                    self.sound_player.play(ChimeKind::Error);
                    return Err(first_err.to_string());
                }
            }
        };

        let origin_was_dictator = app
            .map(crate::windows::is_main_window_focused)
            .unwrap_or(false);
        let origin_app_pid = if self.platform.platform_name() != "mock" {
            self.platform
                .input_accessibility()
                .query_focus_snapshot(150)
                .await
                .map(|f| f.app_pid)
                .unwrap_or(0)
        } else {
            0
        };

        let (
            show_hud,
            hud_snap,
            dictation_locale,
            engine,
            live_typing_enabled,
            mute_other_audio,
            origin_section,
        ) = {
            let rt = self.runtime.lock().await;
            (
                rt.dictation_config.hud_position != HudPosition::Hidden,
                rt.dictation_config.hud_snap_position,
                resolve_effective_stt_locale(&rt.dictation_config),
                rt.dictation_config.engine,
                rt.dictation_config.effective_live_typing(),
                rt.dictation_config.mute_other_audio,
                rt.active_section.clone(),
            )
        };
        if mute_other_audio {
            if let Ok(token) = self.platform.audio().mute_default_output_verified().await {
                *self.silenced_output.lock().await = Some(token);
            }
        }
        if !suppress_hud {
            let hud_payload = {
                let mut rt = self.runtime.lock().await;
                rt.hud_sm.start_listening(Utc::now());
                DictationHudEventPayload::from_snapshot(rt.hud_sm.snapshot())
            };
            if show_hud {
                if let Some(handle) = app {
                    crate::windows::show_dictation_hud(handle, hud_snap);
                }
            }
            self.emitter
                .emit_typed(EVENT_DICTATION_HUD_STATE, &hud_payload);
        }
        self.emitter.emit_typed(
            "dictator-liberated://live-transcript",
            &serde_json::json!({
                "committedText": "",
                "volatileText": "",
                "phase": "listening",
            }),
        );

        let cap = spawn_audio_capture_task(
            stream,
            device_name,
            true,
            insert_text,
            dictation_locale,
            engine,
            live_typing_enabled,
            pre_roll,
            suppress_hud,
            !suppress_hud && self.platform.platform_name() != "mock",
            origin_was_dictator,
            origin_section,
            origin_app_pid,
            self.emitter.clone(),
            Arc::clone(&self.last_mic_level),
            Some(Arc::clone(&self.runtime)),
            Some(Arc::clone(&self.vm_mgr)),
        );
        *self.live_dictation.lock().await = Some(cap);
        self.sound_player.play(ChimeKind::Start);
        let snap = self.snapshot_inner().await;
        let st_bg = self.clone();
        let app_bg = app.cloned();
        tokio::spawn(async move {
            let _ = st_bg.emit_snapshot(app_bg.as_ref()).await;
        });
        Ok(snap)
    }

    pub async fn stop_live_dictation_inner(
        &self,
        app: Option<&AppHandle>,
        insert_text: Option<bool>,
    ) -> Result<LiveDictationResultDto, String> {
        let (
            elapsed_ms,
            effective_insert,
            suppress_hud,
            origin_was_dictator,
            origin_section,
            origin_app_pid,
            samples_arc,
            peak_arc,
        ) = {
            let _op_guard = self.dictation_op_lock.lock().await;
            let Some(cap) = self.live_dictation.lock().await.take() else {
                let hud_payload = {
                    let mut rt = self.runtime.lock().await;
                    rt.hud_sm.hide_immediately();
                    DictationHudEventPayload::from_snapshot(rt.hud_sm.snapshot())
                };
                self.emitter
                    .emit_typed(EVENT_DICTATION_HUD_STATE, &hud_payload);
                if let Some(handle) = app {
                    crate::windows::hide_dictation_hud(handle);
                }
                return Ok(LiveDictationResultDto {
                    ok: false,
                    transcript: None,
                    duration_ms: 0,
                    peak_dbfs: None,
                    source: "none".into(),
                    status_message: "No active dictation capture.".into(),
                });
            };

            let elapsed_ms = cap.started_at.elapsed().as_millis() as u64;
            let effective_insert = insert_text.or(cap.insert_text);
            let suppress_hud = cap.suppress_hud;
            let origin_was_dictator = cap.origin_was_dictator;
            let origin_section = cap.origin_section.clone();
            let origin_app_pid = cap.origin_app_pid;
            let samples_arc = Arc::clone(&cap.samples);
            let peak_arc = Arc::clone(&cap.peak_dbfs);
            stop_active_capture(cap).await;
            self.restore_silenced_output_if_any().await;
            (
                elapsed_ms,
                effective_insert,
                suppress_hud,
                origin_was_dictator,
                origin_section,
                origin_app_pid,
                samples_arc,
                peak_arc,
            )
        };
        self.sound_player.play(ChimeKind::Stop);

        let samples = samples_arc
            .lock()
            .map(|mut g| std::mem::take(&mut *g))
            .unwrap_or_default();
        let peak_dbfs = peak_arc.lock().map(|g| *g).unwrap_or(-96.0);
        let sample_duration_ms = ((samples.len() as u64) * 1000) / 16_000;
        let duration_ms = elapsed_ms.max(sample_duration_ms);

        let (prev_committed, prev_volatile) = {
            let mut rt = self.runtime.lock().await;
            let prev_committed = rt.hud_sm.snapshot().committed_text.clone();
            let prev_volatile = rt.hud_sm.snapshot().volatile_text.clone();
            if !suppress_hud {
                rt.hud_sm
                    .update_transcript(&prev_committed, &prev_volatile, Utc::now());
                let payload = DictationHudEventPayload::from_snapshot(rt.hud_sm.snapshot());
                self.emitter.emit_typed(EVENT_DICTATION_HUD_STATE, &payload);
            }
            (prev_committed, prev_volatile)
        };
        self.emitter.emit_typed(
            "dictator-liberated://live-transcript",
            &serde_json::json!({
                "committedText": prev_committed,
                "volatileText": prev_volatile,
                "phase": "transcribing",
            }),
        );

        let (
            locale,
            engine,
            ai_cleanup,
            copy_only,
            restore_clipboard,
            voice_shortcut_target,
        ) = {
            let rt = self.runtime.lock().await;
            (
                resolve_effective_stt_locale(&rt.dictation_config),
                rt.dictation_config.engine,
                rt.dictation_config.ai_cleanup,
                rt.dictation_config.copy_only,
                rt.dictation_config.restore_clipboard,
                rt.dictation_config.voice_shortcut_target,
            )
        };

        let (mut transcript, source, mut status_message) = if samples.is_empty() || peak_dbfs < -58.0 {
            (
                None,
                "none".to_string(),
                "No speech detected on microphone.".to_string(),
            )
        } else {
            self.transcribe_captured_audio(&samples, locale.as_deref(), engine)
                .await
        };

        if ai_cleanup {
            if let Some(raw_text) = transcript.as_deref() {
                if !raw_text.trim().is_empty() {
                    transcript = Some(cleanup_dictation_transcript(raw_text, locale.as_deref()));
                }
            }
        }

        let ok = transcript.as_ref().is_some_and(|t| !t.trim().is_empty());
        if let Some(ref text) = transcript {
            let clean = text.trim();
            if !clean.is_empty() {
                status_message = self
                    .route_dictation_transcript_with_origin(
                        app,
                        clean,
                        effective_insert,
                        voice_shortcut_target,
                        copy_only,
                        restore_clipboard,
                        status_message,
                        origin_was_dictator,
                        &origin_section,
                        origin_app_pid,
                    )
                    .await;
            }
        }

        self.emitter.emit_typed(
            "dictator-liberated://live-transcript",
            &serde_json::json!({
                "committedText": transcript.as_deref().unwrap_or(""),
                "volatileText": "",
                "phase": if ok { "done" } else { "error" },
            }),
        );

        if ok {
            self.sound_player.play(ChimeKind::Done);
        } else {
            self.sound_player.play(ChimeKind::Error);
        }

        if !suppress_hud {
            {
                let mut rt = self.runtime.lock().await;
                if ok {
                    let text_preview = transcript.clone().unwrap_or_default();
                    rt.hud_sm.update_transcript(&text_preview, "", Utc::now());
                    rt.hud_sm
                        .finish_insertion(Some(status_message.clone()), Utc::now());
                } else {
                    rt.hud_sm
                        .enter_error_silence(Some(status_message.clone()), Utc::now());
                }
                let payload = DictationHudEventPayload::from_snapshot(rt.hud_sm.snapshot());
                self.emitter.emit_typed(EVENT_DICTATION_HUD_STATE, &payload);
            }

            if let Some(handle) = app {
                let h_clone = handle.clone();
                let live_ref = Arc::clone(&self.live_dictation);
                let rt_ref = Arc::clone(&self.runtime);
                let emitter_clone = self.emitter.clone();
                let is_voice_chat_dispatch = ok
                    && effective_insert.is_none()
                    && voice_shortcut_target == VoiceShortcutTarget::SendToChat;
                let hide_delay_ms = if !ok {
                    2_600
                } else if is_voice_chat_dispatch {
                    2_200
                } else {
                    760
                };
                tokio::spawn(async move {
                    tokio::time::sleep(Duration::from_millis(hide_delay_ms)).await;
                    if live_ref.lock().await.is_none() {
                        let payload = {
                            let mut rt = rt_ref.lock().await;
                            rt.hud_sm.hide_immediately();
                            DictationHudEventPayload::from_snapshot(rt.hud_sm.snapshot())
                        };
                        emitter_clone.emit_typed(EVENT_DICTATION_HUD_STATE, &payload);
                        crate::windows::hide_dictation_hud(&h_clone);
                    }
                });
            }
        }
        self.sync_warm_mic_mode().await;
        {
            let st_bg = self.clone();
            let app_bg = app.cloned();
            tokio::spawn(async move {
                let _ = st_bg.emit_snapshot(app_bg.as_ref()).await;
            });
        }

        Ok(LiveDictationResultDto {
            ok,
            transcript,
            duration_ms,
            peak_dbfs: Some(peak_dbfs),
            source,
            status_message,
        })
    }

    pub async fn cancel_live_dictation_inner(
        &self,
        app: Option<&AppHandle>,
    ) -> Result<AppSnapshot, String> {
        let _op_guard = self.dictation_op_lock.lock().await;
        let cancelled = self.live_dictation.lock().await.take();
        if let Some(cap) = cancelled {
            stop_active_capture(cap).await;
            self.sound_player.play(ChimeKind::Cancel);
        }
        self.restore_silenced_output_if_any().await;
        let hud_payload = {
            let mut rt = self.runtime.lock().await;
            rt.hud_sm.hide_immediately();
            DictationHudEventPayload::from_snapshot(rt.hud_sm.snapshot())
        };
        self.emitter
            .emit_typed(EVENT_DICTATION_HUD_STATE, &hud_payload);
        if let Some(handle) = app {
            crate::windows::hide_dictation_hud(handle);
        }
        self.sync_warm_mic_mode().await;
        Ok(self.emit_snapshot(app).await)
    }

    pub fn play_sound_cue_inner(&self, cue: &str) -> Result<(), String> {
        let kind = ChimeKind::from_wire_name(cue)
            .ok_or_else(|| format!("Unknown sound cue: {cue}"))?;
        self.sound_player.play_preview(kind);
        Ok(())
    }

    pub async fn toggle_live_dictation_inner(&self, app: Option<&AppHandle>) -> Result<(), String> {
        self.prune_finished_live_dictation().await;
        let active = self.live_dictation.lock().await.is_some();
        if active {
            let _ = self.stop_live_dictation_inner(app, None).await?;
        } else {
            let _ = self.start_live_dictation_inner(app, None, None).await?;
        }
        Ok(())
    }

    #[allow(clippy::too_many_arguments)]
    pub(crate) async fn route_dictation_transcript(
        &self,
        app: Option<&AppHandle>,
        clean: &str,
        effective_insert: Option<bool>,
        voice_shortcut_target: VoiceShortcutTarget,
        copy_only: bool,
        restore_clipboard: bool,
        default_status: String,
    ) -> String {
        self.route_dictation_transcript_with_origin(
            app,
            clean,
            effective_insert,
            voice_shortcut_target,
            copy_only,
            restore_clipboard,
            default_status,
            false,
            "",
            0,
        )
        .await
    }

    #[allow(clippy::too_many_arguments)]
    pub(crate) async fn route_dictation_transcript_with_origin(
        &self,
        app: Option<&AppHandle>,
        clean: &str,
        effective_insert: Option<bool>,
        voice_shortcut_target: VoiceShortcutTarget,
        copy_only: bool,
        restore_clipboard: bool,
        default_status: String,
        origin_was_dictator: bool,
        origin_section: &str,
        origin_app_pid: u32,
    ) -> String {
        if effective_insert == Some(false) {
            // Practice sandbox or Chat composer mic: return transcript without OS insertion or background chat dispatch.
            return default_status;
        }
        if effective_insert.is_none() && voice_shortcut_target == VoiceShortcutTarget::SendToChat {
            let res = crate::commands_hermes_chat::dispatch_voice_prompt_to_chat_detailed(
                app.cloned(),
                self.clone(),
                clean.to_string(),
            )
            .await;
            return match res {
                Ok(out) => {
                    let preview = if clean.chars().count() > 140 {
                        format!(
                            "{}…",
                            clean.chars().take(139).collect::<String>().trim_end()
                        )
                    } else {
                        clean.to_string()
                    };
                    self.emitter.emit_typed(
                        "dictator-liberated://voice-dispatched",
                        &serde_json::json!({
                            "conversationId": out.conversation_id,
                            "title": out.title,
                            "queuedPosition": out.queued_position,
                            "preview": preview,
                        }),
                    );
                    let status = if let Some(pos) = out.queued_position {
                        if out.title.trim().is_empty() {
                            format!("Queued in Chat (#{pos})")
                        } else {
                            format!("Queued in {} (#{pos})", out.title)
                        }
                    } else if out.title.trim().is_empty() {
                        "Sent to Chat".into()
                    } else {
                        format!("Sent to {}", out.title)
                    };
                    if let Some(app_handle) = app {
                        if !crate::windows::is_main_window_focused(app_handle) {
                            let ts_ms = std::time::SystemTime::now()
                                .duration_since(std::time::UNIX_EPOCH)
                                .map(|d| d.as_millis() as u64)
                                .unwrap_or(0);
                            crate::windows::show_reply_toast(
                                app_handle,
                                crate::windows::ReplyToastPayload {
                                    conversation_id: out.conversation_id.clone(),
                                    title: status.clone(),
                                    preview,
                                    model: None,
                                    timestamp_ms: ts_ms,
                                },
                            );
                        }
                    }
                    status
                }
                Err(err) => format!("Transcribed cleanly, chat dispatch failed: {err}"),
            };
        }

        // NORM-667: Safe origin-aware routing for TypeIntoField
        if origin_was_dictator {
            let still_focused = app
                .map(crate::windows::is_main_window_focused)
                .unwrap_or(false);
            let current_section = self.runtime.lock().await.active_section.clone();
            if origin_section == "chat" || current_section == "chat" {
                self.emitter.emit_typed(
                    "dictator-liberated://chat-insert-draft",
                    &serde_json::json!({
                        "text": clean,
                        "focus": still_focused,
                    }),
                );
                if !still_focused {
                    let _ = self.platform.clipboard().write_transient_text(clean).await;
                    return "Focus moved away from Dictator — added to Chat draft & copied to clipboard."
                        .into();
                }
                return "Inserted into Chat composer.".into();
            }
            if !still_focused {
                let _ = self.platform.clipboard().write_transient_text(clean).await;
                return "Focus moved away from Dictator — copied to clipboard.".into();
            }
        }

        if copy_only {
            let _ = self.platform.clipboard().write_transient_text(clean).await;
            return "Transcribed to clipboard.".into();
        }

        if !origin_was_dictator && origin_app_pid != 0 && self.platform.platform_name() != "mock" {
            let accessibility_granted = matches!(
                self.platform
                    .permissions_viewport()
                    .check_permission(OsPermissionKind::Accessibility)
                    .await
                    .unwrap_or(PermissionGrantState::Granted),
                PermissionGrantState::Granted
            );
            let vm_takeover_active = self.runtime.lock().await.takeover_active;
            let pre_snapshot = if restore_clipboard {
                self.platform.clipboard().capture_snapshot().await.ok()
            } else {
                None
            };
            let ctx = dictator_liberated_core::dictation::insertion_router::InsertionContext {
                origin_app_pid,
                copy_only,
                accessibility_granted,
                restore_clipboard,
                vm_takeover_active,
                pre_snapshot,
                restore_delay_ms:
                    dictator_liberated_core::dictation::insertion_router::CLIPBOARD_RESTORE_DELAY_MS,
            };
            let input = self.platform.input_accessibility();
            let clipboard = self.platform.clipboard();
            match dictator_liberated_core::dictation::insertion_router::route_final_insertion(
                clean,
                ctx,
                input.as_ref(),
                clipboard.as_ref(),
            )
            .await
            {
                Ok(
                    dictator_liberated_core::dictation::insertion_router::InsertionOutcome::FocusMovedCopied {
                        notice,
                        ..
                    },
                ) => return notice,
                Ok(
                    dictator_liberated_core::dictation::insertion_router::InsertionOutcome::CopiedOnly {
                        notice,
                    },
                ) => return notice,
                Ok(
                    dictator_liberated_core::dictation::insertion_router::InsertionOutcome::VmDesktopCopied {
                        notice,
                    },
                ) => return notice,
                Ok(
                    dictator_liberated_core::dictation::insertion_router::InsertionOutcome::AbortedSecureField {
                        warning,
                    },
                ) => return warning,
                Ok(_) => return default_status,
                Err(_) => {}
            }
        }

        if let Err(err) = self.insert_dictation_text(clean, restore_clipboard).await {
            return format!("Transcribed cleanly, text insertion fallback: {err}");
        }
        default_status
    }

    async fn transcribe_captured_audio(
        &self,
        samples: &[f32],
        locale: Option<&str>,
        _engine: DictationEngineSelector,
    ) -> (Option<String>, String, String) {
        let wav_res = if samples.len() > 160_000 {
            let owned = samples.to_vec();
            match tokio::task::spawn_blocking(move || encode_whisper_wav_16khz(&owned)).await {
                Ok(res) => res,
                Err(e) => {
                    return (
                        None,
                        "none".into(),
                        format!("Audio encoding worker failed: {e}"),
                    );
                }
            }
        } else {
            encode_whisper_wav_16khz(samples)
        };
        let wav_bytes = match wav_res {
            Ok(bytes) => bytes,
            Err(err) => {
                return (
                    None,
                    "none".into(),
                    format!("Audio capture exceeded buffer limit: {err}"),
                );
            }
        };

        let mut whisper_responded_empty = false;

        match try_whisper_transcribe(Some(&self.vm_mgr), &wav_bytes, locale).await {
            Ok(text) if !text.trim().is_empty() => {
                return (
                    Some(text),
                    "whisper".into(),
                    "Transcribed via local Whisper".into(),
                );
            }
            Ok(_) => {
                whisper_responded_empty = true;
            }
            Err(err) => {
                tracing::warn!("Local Whisper transcription failed: {err}");
            }
        }

        if whisper_responded_empty {
            return (None, "whisper".into(), "No speech detected".into());
        }

        (
            None,
            "none".into(),
            "Voice captured cleanly, but no speech-to-text service responded on 127.0.0.1:8643. Start the Agent VM with Whisper installed.".into(),
        )
    }

    async fn insert_dictation_text(
        &self,
        text: &str,
        restore_clipboard: bool,
    ) -> Result<(), String> {
        let input = self.platform.input_accessibility();
        if input.send_unicode_chunks(text, 64).await.is_ok() {
            return Ok(());
        }
        let clipboard = self.platform.clipboard();
        let prev = if restore_clipboard {
            clipboard.capture_snapshot().await.ok()
        } else {
            None
        };
        clipboard
            .write_transient_text(text)
            .await
            .map_err(|e| e.to_string())?;
        let paste_res = input.send_paste_shortcut().await.map_err(|e| e.to_string());
        if let Some(snap) = prev {
            tokio::time::sleep(Duration::from_millis(120)).await;
            let _ = clipboard.restore_if_unchanged(&snap).await;
        }
        paste_res
    }

    #[cfg(target_os = "linux")]
    fn shortcut_spec_from_config(
        cfg: &DictationConfig,
    ) -> dictator_liberated_platform_linux::global_shortcuts::DictationShortcutSpec {
        let b = &cfg.primary_shortcut;
        let is_modifier_only = b.key_code.is_none() && (b.ctrl || b.alt || b.shift || b.super_key);
        let side = if b.ctrl {
            b.ctrl_side
        } else if b.alt {
            b.alt_side
        } else if b.shift {
            b.shift_side
        } else if b.super_key {
            b.super_side
        } else {
            ModifierSide::Either
        };
        let side_str = match side {
            ModifierSide::Left => "left",
            ModifierSide::Right => "right",
            ModifierSide::Either => "either",
            ModifierSide::Both => "both",
        };
        let key_label = if is_modifier_only {
            String::new()
        } else {
            b.display_label
                .split('+')
                .next_back()
                .map(str::trim)
                .unwrap_or("Space")
                .to_string()
        };
        dictator_liberated_platform_linux::global_shortcuts::DictationShortcutSpec {
            ctrl: b.ctrl,
            alt: b.alt,
            shift: b.shift,
            super_key: b.super_key,
            key_label,
            is_modifier_only,
            side: side_str.to_string(),
            hold_mode: cfg.shortcut_mode == ShortcutMode::HoldOrDoubleTap
                && !cfg.tap_or_hold_in_tap_mode,
        }
    }

    #[cfg(target_os = "windows")]
    fn windows_shortcut_spec_from_config(
        cfg: &DictationConfig,
    ) -> dictator_liberated_platform_windows::global_shortcuts::WindowsShortcutSpec {
        let b = &cfg.primary_shortcut;
        let is_modifier_only = b.key_code.is_none() && (b.ctrl || b.alt || b.shift || b.super_key);
        let key_label = if is_modifier_only {
            String::new()
        } else {
            b.display_label
                .split('+')
                .next_back()
                .map(str::trim)
                .unwrap_or("Space")
                .to_string()
        };
        dictator_liberated_platform_windows::global_shortcuts::WindowsShortcutSpec {
            ctrl: b.ctrl,
            alt: b.alt,
            shift: b.shift,
            super_key: b.super_key,
            key_label,
            is_modifier_only,
        }
    }

    fn sanitize_executable_path(path: PathBuf) -> PathBuf {
        let raw = path.to_string_lossy();
        if let Some(stripped) = raw.strip_suffix(" (deleted)") {
            let candidate = PathBuf::from(stripped);
            if candidate.exists() {
                return candidate;
            }
            return PathBuf::from("dictator-liberated-desktop");
        }
        path
    }

    #[cfg(target_os = "linux")]
    fn resolve_live_executable_path() -> PathBuf {
        match std::env::current_exe() {
            Ok(path) => Self::sanitize_executable_path(path),
            Err(_) => PathBuf::from("dictator-liberated-desktop"),
        }
    }

    pub async fn sync_dictation_shortcut_binding(&self) -> DictationShortcutStatusDto {
        if self.platform.platform_name() == "mock" {
            return make_neutral_shortcut_status(
                "in_app",
                false,
                "bind = ALT, R, exec, dictator-liberated-cli dictation toggle".into(),
                "Preview mode uses in-app shortcut",
            );
        }
        #[cfg(target_os = "linux")]
        {
            let cfg = self.runtime.lock().await.dictation_config.clone();
            let spec = Self::shortcut_spec_from_config(&cfg);
            let exe = Self::resolve_live_executable_path();
            if !cfg.enabled {
                self.global_shortcuts.unbind_all().await;
                let report = self.global_shortcuts.status(&spec, &exe).await;
                return make_neutral_shortcut_status(
                    report.backend.as_str(),
                    false,
                    report.hyprland_snippet,
                    "Dictation is disabled",
                );
            }
            let report = self.global_shortcuts.apply_binding(&spec, &exe).await;
            make_neutral_shortcut_status(
                report.backend.as_str(),
                report.active,
                report.hyprland_snippet,
                &report.detail,
            )
        }
        #[cfg(target_os = "windows")]
        {
            let cfg = self.runtime.lock().await.dictation_config.clone();
            if !cfg.enabled {
                self.windows_shortcuts.unbind_all().await;
                return make_neutral_shortcut_status(
                    "in_app",
                    false,
                    String::new(),
                    "Dictation is disabled",
                );
            }
            let spec = Self::windows_shortcut_spec_from_config(&cfg);
            let (active, detail) = self.windows_shortcuts.apply_binding(&spec).await;
            make_neutral_shortcut_status("system", active, String::new(), &detail)
        }
        #[cfg(not(any(target_os = "linux", target_os = "windows")))]
        {
            make_neutral_shortcut_status(
                "in_app",
                false,
                String::new(),
                "Using native system keyboard shortcut",
            )
        }
    }

    pub async fn get_dictation_shortcut_status_inner(&self) -> DictationShortcutStatusDto {
        if self.platform.platform_name() == "mock" {
            return make_neutral_shortcut_status(
                "in_app",
                false,
                "bind = ALT, R, exec, dictator-liberated-cli dictation toggle".into(),
                "Preview mode uses in-app shortcut",
            );
        }
        #[cfg(target_os = "linux")]
        {
            let cfg = self.runtime.lock().await.dictation_config.clone();
            let spec = Self::shortcut_spec_from_config(&cfg);
            let exe = Self::resolve_live_executable_path();
            let report = self.global_shortcuts.status(&spec, &exe).await;
            make_neutral_shortcut_status(
                report.backend.as_str(),
                report.active,
                report.hyprland_snippet,
                &report.detail,
            )
        }
        #[cfg(target_os = "windows")]
        {
            let (active, detail) = self.windows_shortcuts.status().await;
            make_neutral_shortcut_status(
                if active { "system" } else { "in_app" },
                active,
                String::new(),
                if detail.is_empty() {
                    "Enable Dictation to register system global shortcut"
                } else {
                    &detail
                },
            )
        }
        #[cfg(not(any(target_os = "linux", target_os = "windows")))]
        {
            make_neutral_shortcut_status(
                "in_app",
                false,
                String::new(),
                "Using native system keyboard shortcut",
            )
        }
    }

    pub async fn bind_dictation_shortcut_inner(&self) -> DictationShortcutStatusDto {
        if self.platform.platform_name() == "mock" {
            return self.get_dictation_shortcut_status_inner().await;
        }
        #[cfg(target_os = "linux")]
        {
            let cfg = self.runtime.lock().await.dictation_config.clone();
            let spec = Self::shortcut_spec_from_config(&cfg);
            let exe = Self::resolve_live_executable_path();
            let report = self.global_shortcuts.apply_binding(&spec, &exe).await;
            make_neutral_shortcut_status(
                report.backend.as_str(),
                report.active,
                report.hyprland_snippet,
                &report.detail,
            )
        }
        #[cfg(target_os = "windows")]
        {
            let cfg = self.runtime.lock().await.dictation_config.clone();
            let spec = Self::windows_shortcut_spec_from_config(&cfg);
            let (active, detail) = self.windows_shortcuts.apply_binding(&spec).await;
            make_neutral_shortcut_status(
                if active { "system" } else { "in_app" },
                active,
                String::new(),
                &detail,
            )
        }
        #[cfg(not(any(target_os = "linux", target_os = "windows")))]
        {
            self.get_dictation_shortcut_status_inner().await
        }
    }

    pub async fn preview_dictation_hud_inner(&self, app: &AppHandle) -> Result<(), String> {
        let hud_snap = self.runtime.lock().await.dictation_config.hud_snap_position;
        crate::windows::show_dictation_hud(app, hud_snap);
        {
            let mut rt = self.runtime.lock().await;
            rt.hud_sm.start_listening(Utc::now());
            rt.hud_sm.push_audio_meter(
                AudioMeterBlock {
                    rms_dbfs: -22.0,
                    peak_dbfs: -14.0,
                },
                0.05,
            );
            let payload = DictationHudEventPayload::from_snapshot(rt.hud_sm.snapshot());
            self.emitter.emit_typed(EVENT_DICTATION_HUD_STATE, &payload);
        }
        let app_clone = app.clone();
        let live_ref = Arc::clone(&self.live_dictation);
        let rt_ref = Arc::clone(&self.runtime);
        let emitter_clone = self.emitter.clone();
        tokio::spawn(async move {
            tokio::time::sleep(Duration::from_millis(2_500)).await;
            if live_ref.lock().await.is_none() {
                let payload = {
                    let mut rt = rt_ref.lock().await;
                    rt.hud_sm.hide_immediately();
                    DictationHudEventPayload::from_snapshot(rt.hud_sm.snapshot())
                };
                emitter_clone.emit_typed(EVENT_DICTATION_HUD_STATE, &payload);
                crate::windows::hide_dictation_hud(&app_clone);
            }
        });
        Ok(())
    }

    pub async fn set_update_prefs_inner(
        &self,
        nightly_auto_agent_update: Option<bool>,
        auto_install_app_updates: Option<bool>,
        agent_release_channel: Option<String>,
    ) -> Result<UpdateStatusSnapshot, String> {
        {
            let mut rt = self.runtime.lock().await;
            if let Some(auto_agent) = nightly_auto_agent_update {
                rt.config.auto_agent_update = auto_agent;
            }
            if let Some(auto_app) = auto_install_app_updates {
                rt.config.auto_install_app_updates = auto_app;
            }
            if let Some(ch) = agent_release_channel {
                rt.config.agent_release_channel = match ch.trim().to_ascii_lowercase().as_str() {
                    "stable" => ReleaseChannel::Stable,
                    "main" | "beta" | "nightly" => ReleaseChannel::Main,
                    other => {
                        return Err(format!("unknown release channel '{other}'"));
                    }
                };
            }
            self.persist_config_and_seal(&rt).await;
        }
        Ok(self.emit_snapshot(None).await.update_status)
    }

    pub async fn check_updates_inner(&self) -> Result<UpdateStatusSnapshot, String> {
        let cfg = {
            let mut rt = self.runtime.lock().await;
            rt.last_update_check_iso = Some(Utc::now().to_rfc3339());
            rt.poller.has_update_check_timestamp = true;
            rt.config.clone()
        };

        let api_url = std::env::var(GITHUB_RELEASES_API_ENV)
            .ok()
            .filter(|v| !v.trim().is_empty())
            .unwrap_or_else(|| DEFAULT_GITHUB_RELEASES_API_URL.to_string());

        if let Err(err) = self
            .app_update
            .check_github_release(
                &cfg.app_version,
                &api_url,
                std::env::consts::OS,
                std::env::consts::ARCH,
            )
            .await
        {
            tracing::warn!(
                target: "app_update",
                api_url = %api_url,
                error = %err,
                "GitHub release check failed"
            );
            let _ = self
                .journal
                .append("updates", &format!("GitHub release check failed: {err}"))
                .await;
            let _ = self.emit_snapshot(None).await;
            return Err(err.to_string());
        }

        let _nightly_paused = self.agent_update.is_nightly_paused().await;
        Ok(self.emit_snapshot(None).await.update_status)
    }

    pub async fn install_app_update_inner(
        &self,
        app: Option<&AppHandle>,
    ) -> Result<UpdateStatusSnapshot, String> {
        let vm_phase = self.vm_mgr.phase().await;
        let is_dictating = {
            let rt = self.runtime.lock().await;
            matches!(
                rt.hud_sm.snapshot().phase,
                HudPhase::Armed | HudPhase::Listening | HudPhase::Transcribing | HudPhase::Cleanup
            )
        };
        if AppUpdateManager::should_defer_swap(vm_phase, is_dictating, false, false) {
            return Err("app update swap deferred while VM/dictation is busy".into());
        }

        let discovered = self.app_update.discovered_release().await;
        if let Some(rel) = discovered
            .as_ref()
            .filter(|r| r.strategy == UpdateInstallStrategy::ManualReleasePage)
        {
            let _ = self
                .app_update
                .launch_platform_installer(
                    None,
                    UpdateInstallStrategy::ManualReleasePage,
                    &rel.release_url,
                )
                .await
                .map_err(|e| e.to_string())?;
            let _ = self
                .journal
                .append(
                    "updates",
                    &format!("Opened GitHub release page for {}", rel.version),
                )
                .await;
            return Ok(self.emit_snapshot(app).await.update_status);
        }

        match self.app_update.state().await {
            AppUpdateState::Available(item) => {
                let Some(rel) = discovered else {
                    return Err(format!(
                        "app update {} (build {}) must be verified before installation",
                        item.version, item.build_number
                    ));
                };
                let dest_dir = self.roots().cache_dir().join("app-updates");
                let _ = self.persistence.ensure_dir_0700(&dest_dir).await;
                let _ = self.emit_snapshot(app).await;
                let archive_path = self
                    .app_update
                    .download_and_verify_release(&dest_dir)
                    .await
                    .map_err(|e| e.to_string())?;
                let _ = self.emit_snapshot(app).await;
                let outcome = self
                    .app_update
                    .launch_platform_installer(
                        Some(&archive_path),
                        rel.strategy,
                        &rel.release_url,
                    )
                    .await
                    .map_err(|e| e.to_string())?;
                let _ = self
                    .journal
                    .append(
                        "updates",
                        &format!(
                            "App update {} downloaded and installer launched ({:?})",
                            rel.version, outcome
                        ),
                    )
                    .await;
                let snap = self.emit_snapshot(app).await.update_status;
                if outcome == UpdateLaunchOutcome::ExitToComplete {
                    if let Some(handle) = app {
                        handle.exit(0);
                    }
                }
                Ok(snap)
            }
            AppUpdateState::Ready { item, archive_path } => {
                let strategy = discovered
                    .as_ref()
                    .map(|r| r.strategy)
                    .unwrap_or_else(detect_install_strategy);
                let release_url = discovered
                    .as_ref()
                    .map(|r| r.release_url.as_str())
                    .unwrap_or(DEFAULT_GITHUB_RELEASES_PAGE_URL);
                let outcome = self
                    .app_update
                    .launch_platform_installer(Some(&archive_path), strategy, release_url)
                    .await
                    .map_err(|e| e.to_string())?;
                let _ = self
                    .journal
                    .append(
                        "updates",
                        &format!(
                            "App update {} (build {}) installer launched ({:?})",
                            item.version, item.build_number, outcome
                        ),
                    )
                    .await;
                let snap = self.emit_snapshot(app).await.update_status;
                if outcome == UpdateLaunchOutcome::ExitToComplete {
                    if let Some(handle) = app {
                        handle.exit(0);
                    }
                }
                Ok(snap)
            }
            AppUpdateState::Failed { reason, .. } => Err(format!("app update failed: {reason}")),
            AppUpdateState::Idle
            | AppUpdateState::Verifying { .. }
            | AppUpdateState::Installing { .. } => {
                Err("no verified app update is ready to install".into())
            }
        }
    }

    pub async fn trigger_agent_update_inner(&self) -> Result<UpdateStatusSnapshot, String> {
        let phase = self.vm_mgr.phase().await;
        let (mut cfg, available_tag) = {
            let rt = self.runtime.lock().await;
            (rt.config.clone(), rt.agent_available_version.clone())
        };
        if phase != VmPhase::Ready && !(phase == VmPhase::Failed && cfg.gateway_blocked) {
            return Err(format!(
                "VM must be Ready to update agent (currently {phase:?})"
            ));
        }

        let target_tag = available_tag.unwrap_or_else(|| match &cfg.installed_agent_version {
            Some(cur) => format!("{cur}-next"),
            None => "v0.2.0".to_string(),
        });
        let candidate = AgentUpdateCandidate {
            tag: target_tag,
            commit_sha: "HEAD".into(),
            release_notes: "Manual agent update".into(),
        };
        let expected_mcp_servers: Vec<String> = cfg
            .custom_mcp_servers
            .iter()
            .map(|s| s.id.clone())
            .collect();

        let roots = self.roots();
        let update_res = self
            .agent_update
            .perform_update(&roots, &mut cfg, &candidate, |cand| {
                let expected_mcp = expected_mcp_servers.clone();
                let exec = Arc::clone(&self.guest_executor);
                let roots_c = roots.clone();
                async move {
                    exec.run_agent_update(&roots_c, &cand, &expected_mcp)
                        .await
                        .map_err(dictator_liberated_core::error::CoreError::Update)
                }
            })
            .await
            .map_err(|e| e.to_string())?;

        match update_res {
            AgentUpdateResult::Succeeded { new_version } => {
                {
                    let mut rt = self.runtime.lock().await;
                    rt.config.installed_agent_version = cfg.installed_agent_version;
                    rt.config.installed_agent_commit = cfg.installed_agent_commit;
                    rt.config.gateway_blocked = cfg.gateway_blocked;
                    rt.config.last_failed_update_tag = cfg.last_failed_update_tag;
                    rt.agent_available_version = None;
                    self.persist_config_and_seal(&rt).await;
                }
                let _ = self
                    .journal
                    .append("updates", &format!("Agent updated to {new_version}"))
                    .await;
                Ok(self.emit_snapshot(None).await.update_status)
            }
            AgentUpdateResult::RolledBack { reason, .. } => {
                {
                    let mut rt = self.runtime.lock().await;
                    rt.config.installed_agent_version = cfg.installed_agent_version;
                    rt.config.installed_agent_commit = cfg.installed_agent_commit;
                    rt.config.gateway_blocked = cfg.gateway_blocked;
                    rt.config.last_failed_update_tag = cfg.last_failed_update_tag;
                    self.persist_config_and_seal(&rt).await;
                }
                let _ = self.emit_snapshot(None).await;
                Err(format!("agent update rolled back: {reason}"))
            }
        }
    }

    pub async fn export_diagnostics_bundle_inner(&self) -> Result<String, String> {
        let exporter =
            DiagnosticsExporter::new(Arc::clone(&self.persistence), self.platform.archive_iso());
        let (provider_ids, secret_names) = {
            let rt = self.runtime.lock().await;
            let mut pids: Vec<String> = rt.connected_providers.keys().cloned().collect();
            for ep in &rt.config.custom_endpoints {
                if !pids.contains(&ep.id) {
                    pids.push(ep.id.clone());
                }
            }
            if !pids.contains(&rt.config.provider_id) {
                pids.push(rt.config.provider_id.clone());
            }
            let snames: Vec<String> = rt.stored_secrets.keys().cloned().collect();
            (pids, snames)
        };
        let roots = self.roots();
        let scrubber = build_secret_scrubber_from_parts(
            &self.platform,
            &roots,
            &self.botfather,
            &self.grammers,
            &provider_ids,
            &secret_names,
        )
        .await;
        let incidents = self.incidents.list().await.unwrap_or_default();
        let telemetry = self
            .platform
            .network_telemetry()
            .collect_host_telemetry(Some(&roots.vm_storage_root))
            .await
            .map_err(|e| e.to_string())?;
        let vm_phase = self.vm_mgr.phase().await;
        let rt = self.runtime.lock().await;
        let input = DiagnosticsBundleInput {
            summary: DiagnosticsSummary {
                exported_at: Utc::now().to_rfc3339(),
                app_id: rt.config.app_id.clone(),
                app_version: rt.config.app_version.clone(),
                build_number: rt.config.build_number,
                vm_phase,
                telemetry,
                provider_id: rt.config.provider_id.clone(),
                primary_model: rt.config.primary_model.clone(),
                installed_plugins: rt.installed_vm_plugins.clone(),
                incidents,
                pending_requests_count: rt.pending_secret_requests.len(),
                background_tasks_count: 0,
            },
            config: rt.config.clone(),
            crash_report_dirs: Vec::new(),
        };
        let dest = roots
            .config_control_root
            .join(format!("diagnostics-{}.zip", Utc::now().timestamp()));
        let exported = exporter
            .export_bundle(&roots, &scrubber, &input, &dest)
            .await
            .map_err(|e| e.to_string())?;
        Ok(exported.display().to_string())
    }

    pub async fn get_about_info_inner(&self) -> AboutInfoSnapshot {
        let mtproto = self.get_mtproto_account_status_inner().await;
        let transport_kind = if mtproto.hybrid_mode_active {
            "HybridBotFatherAndGrammers"
        } else {
            "BotFatherV1"
        };
        let rt = self.runtime.lock().await;
        AboutInfoSnapshot {
            app_name: "Dictator".into(),
            app_id: rt.config.app_id.clone(),
            version: rt.config.app_version.clone(),
            build_number: rt.config.build_number,
            is_local_build: rt.config.build_number <= 1,
            platform: self.platform.platform_name().into(),
            transport_kind: transport_kind.into(),
        }
    }

    pub async fn set_setup_lab_scenario_inner(
        &self,
        scenario: String,
    ) -> Result<AppSnapshot, String> {
        #[cfg(not(test))]
        {
            let _ = scenario;
            Err("set_setup_lab_scenario is disabled in production".into())
        }
        #[cfg(test)]
        {
            {
                let mut rt = self.runtime.lock().await;
                rt.setup_lab_scenario = if scenario.trim().is_empty() {
                    None
                } else {
                    Some(scenario.trim().to_string())
                };
            }
            Ok(self.emit_snapshot(None).await)
        }
    }

    async fn ensure_viewport_session_attached(&self, passive_view_only: bool) -> Result<(), String> {
        let mut guard = self.viewport_session.lock().await;
        if guard.is_none() {
            let sess = self
                .platform
                .permissions_viewport()
                .attach_vm_viewport(VncViewportConfig {
                    vsock_port: 5900,
                    loopback_ws_port: Some(0),
                    passive_view_only,
                })
                .await
                .map_err(|e| e.to_string())?;
            *guard = Some(sess);
        }
        Ok(())
    }

    pub async fn attach_desktop_viewport_inner(
        &self,
        app: Option<&AppHandle>,
    ) -> Result<AppSnapshot, String> {
        if self.platform.platform_name() != "mock" {
            if self.vm_mgr.phase().await != VmPhase::Ready {
                return Err("Start your Computer first to open the Desktop viewport.".into());
            }
            let has_desktop = self
                .runtime
                .lock()
                .await
                .installed_vm_plugins
                .iter()
                .any(|p| p == "desktop");
            if !has_desktop {
                return Err("Install the Desktop (XFCE) add-on first to open the viewport.".into());
            }
        }
        self.ensure_viewport_session_attached(true).await?;
        Ok(self.emit_snapshot(app).await)
    }

    pub async fn set_desktop_takeover_inner(
        &self,
        app: Option<&AppHandle>,
        active: bool,
    ) -> Result<DesktopViewportSnapshot, String> {
        self.ensure_viewport_session_attached(!active).await?;
        {
            let guard = self.viewport_session.lock().await;
            if let Some(sess) = guard.as_ref() {
                sess.set_takeover(active).await.map_err(|e| e.to_string())?;
            }
        }
        {
            let mut rt = self.runtime.lock().await;
            rt.takeover_active = active;
        }
        Ok(self.emit_snapshot(app).await.desktop_viewport)
    }

    pub async fn open_detached_desktop_inner(
        &self,
        app: Option<&AppHandle>,
    ) -> Result<DesktopViewportSnapshot, String> {
        if self.platform.platform_name() != "mock" {
            if self.vm_mgr.phase().await != VmPhase::Ready {
                return Err("Start your Computer first to open the detached Desktop.".into());
            }
            let has_desktop = self
                .runtime
                .lock()
                .await
                .installed_vm_plugins
                .iter()
                .any(|p| p == "desktop");
            if !has_desktop {
                return Err("Install the Desktop (XFCE) add-on first to open the detached Desktop.".into());
            }
        }
        let _ = self.ensure_viewport_session_attached(true).await;
        if let Some(handle) = app {
            open_detached_vm_window(handle)?;
        }
        self.runtime.lock().await.detached_open = true;
        Ok(self.emit_snapshot(app).await.desktop_viewport)
    }

    pub async fn close_detached_desktop_inner(
        &self,
        app: Option<&AppHandle>,
    ) -> Result<DesktopViewportSnapshot, String> {
        if let Some(handle) = app {
            close_detached_vm_window(handle)?;
        }
        {
            let mut rt = self.runtime.lock().await;
            rt.detached_open = false;
            rt.takeover_active = false;
        }
        if let Some(sess) = self.viewport_session.lock().await.as_ref() {
            let _ = sess.set_takeover(false).await;
        }
        Ok(self.emit_snapshot(app).await.desktop_viewport)
    }

    /// Runs the adaptive background refresh tick & emits snapshots/events only when needed.
    pub async fn run_adaptive_poll_tick(&self, app: Option<&AppHandle>) {
        let (schedule, poll_stats_now) = {
            let mut rt = self.runtime.lock().await;
            let schedule = rt.poller.evaluate_timers();
            let poll_stats_now = schedule.computer_stats_5s_active
                && rt.last_vm_stats_poll_at.is_none_or(|prev| {
                    prev.elapsed() >= Duration::from_millis(crate::windows::COMPUTER_STATS_POLL_MS)
                });
            if poll_stats_now {
                rt.last_vm_stats_poll_at = Some(Instant::now());
            }
            (schedule, poll_stats_now)
        };
        if poll_stats_now {
            let _ = self.get_vm_stats_inner().await;
        }
        if schedule.activity_tailer_1500ms_active {
            if let Ok(lines) = self.tail_activity_log_inner(Some(10), None, None).await {
                if let Some(last) = lines.last() {
                    let line_changed = {
                        let mut prev = self.last_emitted_activity_line.lock().await;
                        if prev.as_ref() == Some(last) {
                            false
                        } else {
                            *prev = Some(last.clone());
                            true
                        }
                    };
                    if line_changed {
                        self.emitter.emit_typed(
                            EVENT_LOG_ACTIVITY_APPENDED,
                            &ActivityLogAppendedPayload {
                                source: "activity".into(),
                                line: last.clone(),
                                is_failure: last.to_ascii_lowercase().contains("error"),
                                timestamp_iso: Utc::now().to_rfc3339(),
                            },
                        );
                    }
                }
            }
        }
        if self.vm_mgr.phase().await == VmPhase::Ready
            && !self.runtime.lock().await.queued_plugin_installs.is_empty()
        {
            self.drain_queued_plugin_installs_if_ready().await;
        }
        let snap = self.snapshot_inner().await;
        let sig = snapshot_signature(&snap);
        let changed = {
            let mut last = self.last_emitted_snapshot_hash.lock().await;
            match (last.as_ref(), sig) {
                (Some(prev), Some(cur)) if *prev == cur => false,
                _ => {
                    *last = sig;
                    true
                }
            }
        };
        if changed {
            self.emitter.emit_typed(EVENT_SNAPSHOT_UPDATED, &snap);
            sync_tray_presentation(app, &self.platform, &snap.tray).await;
        }
    }
}

async fn read_file_tail_utf8(path: PathBuf, max_bytes: u64) -> Option<String> {
    tokio::task::spawn_blocking(move || {
        use std::io::{Read, Seek, SeekFrom};
        let mut f = std::fs::File::open(&path).ok()?;
        let len = f.metadata().ok()?.len();
        if len > max_bytes {
            let _ = f.seek(SeekFrom::End(-(max_bytes as i64)));
        }
        let mut buf = Vec::new();
        f.read_to_end(&mut buf).ok()?;
        Some(String::from_utf8_lossy(&buf).into_owned())
    })
    .await
    .ok()
    .flatten()
}

fn snapshot_signature(snap: &AppSnapshot) -> Option<(u64, usize)> {
    let bytes = serde_json::to_vec(snap).ok()?;
    let mut hasher = DefaultHasher::new();
    bytes.hash(&mut hasher);
    Some((hasher.finish(), bytes.len()))
}

fn normalize_locale(raw: &str) -> String {
    let base = raw
        .split(['.', '_', '-'])
        .next()
        .unwrap_or("en")
        .trim()
        .to_ascii_lowercase();
    match base.as_str() {
        "ru" | "uk" | "es" | "it" | "fa" => base,
        _ => "en".into(),
    }
}

fn parse_os_permission_kind(raw: &str) -> Result<OsPermissionKind, String> {
    match raw.trim().to_ascii_lowercase().as_str() {
        "microphone" | "mic" => Ok(OsPermissionKind::Microphone),
        "accessibility" => Ok(OsPermissionKind::Accessibility),
        "speech" | "speech_recognition" => Ok(OsPermissionKind::SpeechRecognition),
        "automation" => Ok(OsPermissionKind::Automation),
        other => Err(format!("unknown OS permission kind '{other}'")),
    }
}

// ============================================================================
// Tauri v2 #[tauri::command] IPC Surface (SPEC.md Section 2.6)
// ============================================================================

#[tauri::command]
pub async fn get_app_snapshot(
    state: State<'_, Arc<AppBackendState>>,
) -> Result<AppSnapshot, String> {
    Ok(state.snapshot_inner().await)
}

#[tauri::command]
pub async fn set_presence_prefs(
    state: State<'_, Arc<AppBackendState>>,
    prefs: PresencePrefsInput,
) -> Result<AppSnapshot, String> {
    state.set_presence_prefs_inner(prefs).await
}

#[tauri::command]
pub async fn set_desktop_settings(
    app: AppHandle,
    state: State<'_, Arc<AppBackendState>>,
    settings: DesktopSettingsInput,
) -> Result<AppSnapshot, String> {
    state.set_desktop_settings_inner(Some(&app), settings).await
}

#[tauri::command]
pub async fn quit_app(app: AppHandle) -> Result<(), String> {
    app.exit(0);
    Ok(())
}

#[tauri::command]
pub async fn set_window_visibility(
    state: State<'_, Arc<AppBackendState>>,
    visible: bool,
    occluded: Option<bool>,
) -> Result<PollerStatusSnapshot, String> {
    state.set_window_visibility_inner(visible, occluded).await
}

#[tauri::command]
pub async fn open_settings_target(
    state: State<'_, Arc<AppBackendState>>,
    section: String,
    subtab: Option<String>,
    anchor: Option<String>,
) -> Result<AppSnapshot, String> {
    state
        .open_settings_target_inner(section, subtab, anchor)
        .await
}

#[tauri::command]
pub async fn open_external_url(
    state: State<'_, Arc<AppBackendState>>,
    url: String,
) -> Result<(), String> {
    state.open_external_url_inner(url).await
}

#[tauri::command]
pub async fn reveal_in_file_manager(
    state: State<'_, Arc<AppBackendState>>,
    path: Option<String>,
) -> Result<(), String> {
    state.reveal_in_file_manager_inner(path).await
}

#[tauri::command]
pub async fn start_provisioning(
    state: State<'_, Arc<AppBackendState>>,
    force: Option<bool>,
) -> Result<AppSnapshot, String> {
    state.start_provisioning_inner(force.unwrap_or(false)).await
}

#[tauri::command]
pub async fn start_vm(
    state: State<'_, Arc<AppBackendState>>,
    fresh: Option<bool>,
) -> Result<AppSnapshot, String> {
    state.start_vm_inner(fresh.unwrap_or(false)).await
}

#[tauri::command]
pub async fn stop_vm(state: State<'_, Arc<AppBackendState>>) -> Result<AppSnapshot, String> {
    state.stop_vm_inner().await
}

#[tauri::command]
pub async fn restart_vm(state: State<'_, Arc<AppBackendState>>) -> Result<AppSnapshot, String> {
    state.restart_vm_inner().await
}

#[tauri::command]
pub async fn reset_vm_disk(state: State<'_, Arc<AppBackendState>>) -> Result<AppSnapshot, String> {
    state.reset_vm_disk_inner().await
}

#[tauri::command]
pub async fn remove_vm(state: State<'_, Arc<AppBackendState>>) -> Result<AppSnapshot, String> {
    state.remove_vm_inner().await
}

#[tauri::command]
pub async fn get_vm_stats(
    state: State<'_, Arc<AppBackendState>>,
) -> Result<VmStatsPayload, String> {
    state.get_vm_stats_inner().await
}

#[tauri::command]
pub async fn exec_vm_console(
    state: State<'_, Arc<AppBackendState>>,
    command: String,
) -> Result<VmConsoleExecResult, String> {
    state.exec_vm_console_inner(command).await
}

#[tauri::command]
pub async fn vm_tty_exec(
    state: State<'_, Arc<AppBackendState>>,
    command: String,
    cwd: Option<String>,
) -> Result<VmTtyExecResult, String> {
    state.vm_tty_exec_inner(command, cwd).await
}

#[tauri::command]
pub async fn vm_tty_reset(
    state: State<'_, Arc<AppBackendState>>,
) -> Result<VmTtyExecResult, String> {
    state.vm_tty_reset_inner().await
}

#[tauri::command]
pub async fn pause_workspace_setup(
    state: State<'_, Arc<AppBackendState>>,
) -> Result<AppSnapshot, String> {
    state.pause_workspace_setup_inner().await
}

#[tauri::command]
pub async fn resume_workspace_setup(
    state: State<'_, Arc<AppBackendState>>,
) -> Result<AppSnapshot, String> {
    state.resume_workspace_setup_inner().await
}

#[tauri::command]
pub async fn kill_vm_process(
    state: State<'_, Arc<AppBackendState>>,
    pid: u32,
) -> Result<VmStatsPayload, String> {
    state.kill_vm_process_inner(pid).await
}

#[tauri::command]
pub async fn install_vm_packages(
    state: State<'_, Arc<AppBackendState>>,
    source: String,
    packages: Vec<String>,
) -> Result<AppSnapshot, String> {
    state.install_vm_packages_inner(source, packages).await
}

#[tauri::command]
pub async fn restore_pre_reset_copy(
    state: State<'_, Arc<AppBackendState>>,
    file_name: String,
) -> Result<AppSnapshot, String> {
    state.restore_pre_reset_copy_inner(file_name).await
}

#[tauri::command]
pub async fn delete_pre_reset_copy(
    state: State<'_, Arc<AppBackendState>>,
    file_name: String,
) -> Result<Vec<PreResetCopyInfo>, String> {
    state.delete_pre_reset_copy_inner(file_name).await
}

#[tauri::command]
pub async fn migrate_vm_storage(
    state: State<'_, Arc<AppBackendState>>,
    destination_path: String,
) -> Result<AppSnapshot, String> {
    state.migrate_vm_storage_inner(destination_path).await
}

#[tauri::command]
pub async fn revert_local_storage(
    state: State<'_, Arc<AppBackendState>>,
) -> Result<AppSnapshot, String> {
    state.revert_local_storage_inner().await
}

#[tauri::command]
pub async fn set_vm_resources(
    state: State<'_, Arc<AppBackendState>>,
    cpus: u32,
    ram_mb: u64,
    disk_gb: u32,
) -> Result<AppSnapshot, String> {
    state.set_vm_resources_inner(cpus, ram_mb, disk_gb).await
}

#[tauri::command]
pub async fn pick_vm_shared_folder(
    state: State<'_, Arc<AppBackendState>>,
) -> Result<Option<String>, String> {
    state.pick_vm_shared_folder_inner().await
}

#[tauri::command]
pub async fn add_vm_shared_folder(
    state: State<'_, Arc<AppBackendState>>,
    host_path: String,
    name: Option<String>,
    read_only: bool,
) -> Result<AppSnapshot, String> {
    state
        .add_vm_shared_folder_inner(host_path, name, read_only)
        .await
}

#[tauri::command]
pub async fn update_vm_shared_folder(
    state: State<'_, Arc<AppBackendState>>,
    id: String,
    read_only: bool,
) -> Result<AppSnapshot, String> {
    state.update_vm_shared_folder_inner(id, read_only).await
}

#[tauri::command]
pub async fn remove_vm_shared_folder(
    state: State<'_, Arc<AppBackendState>>,
    id: String,
) -> Result<AppSnapshot, String> {
    state.remove_vm_shared_folder_inner(id).await
}

#[tauri::command]
pub async fn tail_activity_log(
    state: State<'_, Arc<AppBackendState>>,
    lines: Option<usize>,
    filter: Option<String>,
    failures_only: Option<bool>,
) -> Result<Vec<String>, String> {
    state
        .tail_activity_log_inner(lines, filter, failures_only)
        .await
}

#[tauri::command]
pub async fn list_providers(
    state: State<'_, Arc<AppBackendState>>,
) -> Result<Vec<ProviderAccountInfo>, String> {
    Ok(state.list_providers_inner().await)
}

#[tauri::command]
pub async fn connect_api_key_provider(
    state: State<'_, Arc<AppBackendState>>,
    provider_id: String,
    api_key: String,
    base_url: Option<String>,
) -> Result<AppSnapshot, String> {
    state
        .connect_api_key_provider_inner(provider_id, api_key, base_url)
        .await
}

#[tauri::command]
pub async fn connect_local_provider(
    state: State<'_, Arc<AppBackendState>>,
    provider_id: String,
    base_url: String,
) -> Result<AppSnapshot, String> {
    state
        .connect_local_provider_inner(provider_id, base_url)
        .await
}

#[tauri::command]
pub async fn connect_custom_endpoint(
    state: State<'_, Arc<AppBackendState>>,
    input: CustomEndpointInput,
) -> Result<AppSnapshot, String> {
    state.connect_custom_endpoint_inner(input).await
}

#[tauri::command]
pub async fn activate_provider(
    state: State<'_, Arc<AppBackendState>>,
    provider_id: String,
) -> Result<AppSnapshot, String> {
    state.activate_provider_inner(provider_id).await
}

#[tauri::command]
pub async fn remove_provider(
    state: State<'_, Arc<AppBackendState>>,
    provider_id: String,
) -> Result<AppSnapshot, String> {
    state.remove_provider_inner(provider_id).await
}

#[tauri::command]
pub async fn start_normahub_oauth(
    state: State<'_, Arc<AppBackendState>>,
) -> Result<OAuthStartResult, String> {
    state.start_normahub_oauth_inner().await
}

#[tauri::command]
pub async fn cancel_oauth(state: State<'_, Arc<AppBackendState>>) -> Result<AppSnapshot, String> {
    state.cancel_oauth_inner().await
}

#[tauri::command]
pub async fn fetch_provider_models(
    state: State<'_, Arc<AppBackendState>>,
    provider_id: Option<String>,
    base_url: Option<String>,
    api_key: Option<String>,
) -> Result<ModelDiscoveryResult, String> {
    state
        .fetch_provider_models_inner(provider_id, base_url, api_key)
        .await
}

#[tauri::command]
pub async fn complete_oobe(state: State<'_, Arc<AppBackendState>>) -> Result<AppSnapshot, String> {
    state.complete_oobe_inner().await
}

#[tauri::command]
pub async fn skip_oobe(state: State<'_, Arc<AppBackendState>>) -> Result<AppSnapshot, String> {
    state.skip_oobe_inner().await
}

#[tauri::command]
pub async fn reopen_oobe(state: State<'_, Arc<AppBackendState>>) -> Result<AppSnapshot, String> {
    state.reopen_oobe_inner().await
}

#[tauri::command]
pub async fn list_models(
    state: State<'_, Arc<AppBackendState>>,
    provider_id: Option<String>,
) -> Result<Vec<ModelDescriptor>, String> {
    Ok(state.list_models_inner(provider_id).await)
}

#[tauri::command]
pub async fn set_model_config(
    state: State<'_, Arc<AppBackendState>>,
    input: ModelConfigInput,
) -> Result<AppSnapshot, String> {
    state.set_model_config_inner(input).await
}

#[tauri::command]
pub async fn run_model_probe(
    state: State<'_, Arc<AppBackendState>>,
    model_id: Option<String>,
    prompt: Option<String>,
) -> Result<ModelProbeResult, String> {
    state.run_model_probe_inner(model_id, prompt).await
}

#[tauri::command]
pub async fn run_eval_suite(
    state: State<'_, Arc<AppBackendState>>,
    suite: String,
) -> Result<EvalRunRecord, String> {
    state.run_eval_suite_inner(suite).await
}

#[tauri::command]
pub async fn get_bot_status(
    state: State<'_, Arc<AppBackendState>>,
) -> Result<BotStatusSnapshot, String> {
    Ok(state.get_bot_status_inner().await)
}

#[tauri::command]
pub async fn save_bot_token(
    state: State<'_, Arc<AppBackendState>>,
    token: String,
) -> Result<BotStatusSnapshot, String> {
    state.save_bot_token_inner(token).await
}

#[tauri::command]
pub async fn remove_bot_token(
    state: State<'_, Arc<AppBackendState>>,
) -> Result<BotStatusSnapshot, String> {
    state.remove_bot_token_inner().await
}

#[tauri::command]
pub async fn set_bot_enabled(
    state: State<'_, Arc<AppBackendState>>,
    enabled: bool,
) -> Result<BotStatusSnapshot, String> {
    state.set_bot_enabled_inner(enabled).await
}

#[tauri::command]
pub async fn start_bot_pairing(
    state: State<'_, Arc<AppBackendState>>,
) -> Result<PairingSession, String> {
    state.start_bot_pairing_inner().await
}

#[tauri::command]
pub async fn cancel_bot_pairing(
    state: State<'_, Arc<AppBackendState>>,
) -> Result<BotStatusSnapshot, String> {
    state.cancel_bot_pairing_inner().await
}

#[tauri::command]
pub async fn disconnect_bot(
    state: State<'_, Arc<AppBackendState>>,
) -> Result<BotStatusSnapshot, String> {
    state.disconnect_bot_inner().await
}

#[tauri::command]
pub async fn get_telegram_permissions(
    state: State<'_, Arc<AppBackendState>>,
) -> Result<TelegramPermissionsSnapshot, String> {
    Ok(state.get_telegram_permissions_inner().await)
}

#[tauri::command]
pub async fn update_telegram_permissions(
    state: State<'_, Arc<AppBackendState>>,
    update: TelegramPermissionsUpdate,
) -> Result<TelegramPermissionsSnapshot, String> {
    state.update_telegram_permissions_inner(update).await
}

#[tauri::command]
pub async fn restore_tampered_policy(
    state: State<'_, Arc<AppBackendState>>,
    action: Option<String>,
) -> Result<TelegramPermissionsSnapshot, String> {
    state.restore_tampered_policy_inner(action).await
}

#[tauri::command]
pub async fn get_telegram_activity_log(
    state: State<'_, Arc<AppBackendState>>,
    limit: Option<usize>,
) -> Result<Vec<TelegramActivityEntry>, String> {
    Ok(state.get_telegram_activity_log_inner(limit).await)
}

#[tauri::command]
pub async fn export_telegram_activity_log(
    state: State<'_, Arc<AppBackendState>>,
) -> Result<String, String> {
    state.export_telegram_activity_log_inner().await
}

#[tauri::command]
pub async fn clear_telegram_activity_log(
    state: State<'_, Arc<AppBackendState>>,
) -> Result<(), String> {
    state.clear_telegram_activity_log_inner().await
}

#[tauri::command]
pub async fn get_active_confirmation_prompt(
    state: State<'_, Arc<AppBackendState>>,
) -> Result<Option<ConfirmPromptOpenedPayload>, String> {
    Ok(state.get_active_confirmation_prompt_inner().await)
}

#[tauri::command]
pub async fn resolve_confirmation(
    state: State<'_, Arc<AppBackendState>>,
    input: ResolveConfirmationInput,
) -> Result<PendingConfirmRecord, String> {
    state.resolve_confirmation_inner(input).await
}

#[tauri::command]
pub async fn get_host_desktop_permissions(
    state: State<'_, Arc<AppBackendState>>,
) -> Result<HostDesktopPermissionsSnapshot, String> {
    Ok(state.get_host_desktop_permissions_inner().await)
}

#[tauri::command]
pub async fn update_host_script_rule(
    state: State<'_, Arc<AppBackendState>>,
    script_kind: String,
    decision: String,
) -> Result<HostDesktopPermissionsSnapshot, String> {
    state
        .update_host_script_rule_inner(script_kind, decision)
        .await
}

#[tauri::command]
pub async fn forget_remembered_answer(
    state: State<'_, Arc<AppBackendState>>,
    id: String,
) -> Result<HostDesktopPermissionsSnapshot, String> {
    state.forget_remembered_answer_inner(id).await
}

#[tauri::command]
pub async fn set_host_desktop_prefs(
    state: State<'_, Arc<AppBackendState>>,
    scripts_enabled: Option<bool>,
) -> Result<HostDesktopPermissionsSnapshot, String> {
    state
        .set_host_desktop_prefs_inner(scripts_enabled)
        .await
}

#[tauri::command]
pub async fn list_secret_names(
    state: State<'_, Arc<AppBackendState>>,
) -> Result<Vec<StoredSecretMeta>, String> {
    Ok(state.list_secret_names_inner().await)
}

#[tauri::command]
pub async fn save_secret(
    state: State<'_, Arc<AppBackendState>>,
    name: String,
    value: String,
    export_to_vm: Option<bool>,
) -> Result<Vec<StoredSecretMeta>, String> {
    state.save_secret_inner(name, value, export_to_vm).await
}

#[tauri::command]
pub async fn delete_secret(
    state: State<'_, Arc<AppBackendState>>,
    name: String,
) -> Result<Vec<StoredSecretMeta>, String> {
    state.delete_secret_inner(name).await
}

#[tauri::command]
pub async fn respond_secret_request(
    state: State<'_, Arc<AppBackendState>>,
    request_id: String,
    value: Option<String>,
    decline: bool,
    name_override: Option<String>,
    export_to_vm: Option<bool>,
) -> Result<AppSnapshot, String> {
    state
        .respond_secret_request_inner(request_id, value, decline, name_override, export_to_vm)
        .await
}

#[tauri::command]
pub async fn list_plugins(
    state: State<'_, Arc<AppBackendState>>,
) -> Result<PluginsSnapshot, String> {
    Ok(state.list_plugins_inner().await)
}

#[tauri::command]
pub async fn install_plugin(
    state: State<'_, Arc<AppBackendState>>,
    slug: String,
) -> Result<PluginsSnapshot, String> {
    state.install_plugin_inner(slug).await
}

#[tauri::command]
pub async fn remove_plugin(
    state: State<'_, Arc<AppBackendState>>,
    slug: String,
) -> Result<PluginsSnapshot, String> {
    state.remove_plugin_inner(slug).await
}

#[tauri::command]
pub async fn install_mcp_server(
    state: State<'_, Arc<AppBackendState>>,
    input: InstallMcpServerInput,
) -> Result<PluginsSnapshot, String> {
    state.install_mcp_server_inner(input).await
}

#[tauri::command]
pub async fn remove_mcp_server(
    state: State<'_, Arc<AppBackendState>>,
    id: String,
) -> Result<PluginsSnapshot, String> {
    state.remove_mcp_server_inner(id).await
}

#[tauri::command]
pub async fn test_mcp_server(
    state: State<'_, Arc<AppBackendState>>,
    input: InstallMcpServerInput,
) -> Result<McpServerTestResultDto, String> {
    state.test_mcp_server_inner(input).await
}

#[tauri::command]
pub async fn update_mcp_tool_rule(
    state: State<'_, Arc<AppBackendState>>,
    server_id: String,
    tool_name: String,
    decision: String,
) -> Result<PluginsSnapshot, String> {
    state
        .update_mcp_tool_rule_inner(server_id, tool_name, decision)
        .await
}

#[tauri::command]
pub async fn get_memory_snapshot(
    state: State<'_, Arc<AppBackendState>>,
) -> Result<MemorySnapshot, String> {
    state.get_memory_snapshot_inner().await
}

#[tauri::command]
pub async fn add_memory(
    state: State<'_, Arc<AppBackendState>>,
    kind: String,
    text: String,
) -> Result<MemorySnapshot, String> {
    state.add_memory_inner(kind, text).await
}

#[tauri::command]
pub async fn forget_memory(
    state: State<'_, Arc<AppBackendState>>,
    id: u64,
) -> Result<MemorySnapshot, String> {
    state.forget_memory_inner(id).await
}

#[tauri::command]
pub async fn query_deep_memory(
    state: State<'_, Arc<AppBackendState>>,
    query: String,
) -> Result<DeepMemoryQueryResponse, String> {
    state.query_deep_memory_inner(query).await
}

#[tauri::command]
pub async fn set_memory_prefs(
    state: State<'_, Arc<AppBackendState>>,
    prefs: MemoryPrefsInput,
) -> Result<MemorySnapshot, String> {
    state.set_memory_prefs_inner(prefs).await
}

#[tauri::command]
pub async fn clear_all_memories(
    state: State<'_, Arc<AppBackendState>>,
) -> Result<MemorySnapshot, String> {
    state.clear_all_memories_inner().await
}

#[tauri::command]
pub async fn get_agent_profile_files(
    state: State<'_, Arc<AppBackendState>>,
) -> Result<AgentProfileFilesDto, String> {
    state.get_agent_profile_files_inner().await
}

#[tauri::command]
pub async fn open_agent_profile_file(
    state: State<'_, Arc<AppBackendState>>,
    target: String,
) -> Result<AgentProfileFilesDto, String> {
    state.open_agent_profile_file_inner(target).await
}

#[tauri::command]
pub async fn get_dictation_config(
    state: State<'_, Arc<AppBackendState>>,
) -> Result<DictationSnapshot, String> {
    Ok(state.get_dictation_config_inner().await)
}

#[tauri::command]
pub async fn update_dictation_config(
    state: State<'_, Arc<AppBackendState>>,
    update: DictationConfigUpdate,
) -> Result<DictationSnapshot, String> {
    state.update_dictation_config_inner(update).await
}

#[tauri::command]
pub async fn start_shortcut_record(
    state: State<'_, Arc<AppBackendState>>,
    _target: Option<String>,
) -> Result<DictationSnapshot, String> {
    state.start_shortcut_record_inner().await
}

#[tauri::command]
pub async fn stop_shortcut_record(
    state: State<'_, Arc<AppBackendState>>,
    binding: Option<FlexibleShortcutBinding>,
) -> Result<DictationSnapshot, String> {
    state.stop_shortcut_record_inner(binding).await
}

#[tauri::command]
pub async fn advance_onboarding(
    state: State<'_, Arc<AppBackendState>>,
    step: Option<String>,
    complete: Option<bool>,
) -> Result<DictationSnapshot, String> {
    state.advance_onboarding_inner(step, complete).await
}

#[tauri::command]
pub async fn open_main_from_tray(
    app: AppHandle,
    state: State<'_, Arc<AppBackendState>>,
    section: Option<String>,
) -> Result<(), String> {
    state.open_main_from_tray_inner(&app, section).await
}

#[tauri::command]
pub async fn list_audio_devices(
    state: State<'_, Arc<AppBackendState>>,
) -> Result<Vec<AudioInputDeviceDto>, String> {
    state.list_audio_devices_inner().await
}

#[tauri::command]
pub async fn start_live_dictation(
    app: AppHandle,
    state: State<'_, Arc<AppBackendState>>,
    device_uid: Option<String>,
    insert_text: Option<bool>,
    suppress_hud: Option<bool>,
) -> Result<AppSnapshot, String> {
    state
        .start_live_dictation_with_options(
            Some(&app),
            device_uid,
            insert_text,
            suppress_hud.unwrap_or(false),
        )
        .await
}

#[tauri::command]
pub async fn stop_live_dictation(
    app: AppHandle,
    state: State<'_, Arc<AppBackendState>>,
    insert_text: Option<bool>,
) -> Result<LiveDictationResultDto, String> {
    state
        .stop_live_dictation_inner(Some(&app), insert_text)
        .await
}

#[tauri::command]
pub async fn cancel_live_dictation(
    app: AppHandle,
    state: State<'_, Arc<AppBackendState>>,
) -> Result<AppSnapshot, String> {
    state.cancel_live_dictation_inner(Some(&app)).await
}

#[tauri::command]
pub async fn play_sound_cue(
    state: State<'_, Arc<AppBackendState>>,
    cue: String,
) -> Result<(), String> {
    state.play_sound_cue_inner(&cue)
}

#[tauri::command]
pub async fn get_dictation_shortcut_status(
    state: State<'_, Arc<AppBackendState>>,
) -> Result<DictationShortcutStatusDto, String> {
    Ok(state.get_dictation_shortcut_status_inner().await)
}

#[tauri::command]
pub async fn bind_dictation_shortcut(
    state: State<'_, Arc<AppBackendState>>,
) -> Result<DictationShortcutStatusDto, String> {
    Ok(state.bind_dictation_shortcut_inner().await)
}

#[tauri::command]
pub async fn preview_dictation_hud(
    app: AppHandle,
    state: State<'_, Arc<AppBackendState>>,
) -> Result<(), String> {
    state.preview_dictation_hud_inner(&app).await
}

#[tauri::command]
pub fn log_frontend_error(source: String, message: String, stack: Option<String>) {
    tracing::error!(
        target: "frontend",
        source = %source,
        stack = %stack.as_deref().unwrap_or(""),
        "{message}"
    );
}

const DEFAULT_NORMAHUB_PRIMARY_MODEL: &str = "openai/gpt-5.4";

fn resolve_normahub_primary_model_after_oauth(
    current_primary: &str,
    remembered: Option<&str>,
    discovered: &[ModelDescriptor],
) -> String {
    if !current_primary.trim().is_empty() {
        return current_primary.trim().to_string();
    }
    if let Some(rem) = remembered.map(str::trim).filter(|s| !s.is_empty()) {
        return rem.to_string();
    }
    if let Some(first) = discovered
        .iter()
        .map(|m| m.id.trim())
        .find(|id| !id.is_empty())
    {
        return first.to_string();
    }
    DEFAULT_NORMAHUB_PRIMARY_MODEL.to_string()
}

fn default_platform_dictation_config() -> DictationConfig {
    let mut cfg = DictationConfig::default();
    #[cfg(target_os = "linux")]
    {
        // Bare `Alt` conflicts with Linux window managers / menu mnemonics (BUG-31 / NORM-726).
        if cfg.primary_shortcut.alt
            && !cfg.primary_shortcut.ctrl
            && !cfg.primary_shortcut.shift
            && !cfg.primary_shortcut.super_key
            && cfg.primary_shortcut.key_code.is_none()
        {
            cfg.primary_shortcut = ShortcutBinding {
                ctrl: true,
                ctrl_side: ModifierSide::Either,
                alt: false,
                alt_side: ModifierSide::Either,
                shift: true,
                shift_side: ModifierSide::Either,
                super_key: false,
                super_side: ModifierSide::Either,
                fn_key: false,
                key_code: Some(0x20),
                display_label: "Ctrl+Shift+Space".to_string(),
            };
        }
    }
    cfg
}

#[tauri::command]
pub async fn start_mic_monitor(
    state: State<'_, Arc<AppBackendState>>,
    device_uid: Option<String>,
) -> Result<(), String> {
    state.start_mic_monitor_inner(device_uid).await
}

#[tauri::command]
pub async fn stop_mic_monitor(state: State<'_, Arc<AppBackendState>>) -> Result<(), String> {
    state.stop_mic_monitor_inner().await
}

#[tauri::command]
pub async fn get_mic_level_snapshot(
    state: State<'_, Arc<AppBackendState>>,
) -> Result<Option<MicLevelSampleDto>, String> {
    Ok(state.get_mic_level_snapshot_inner().await)
}

#[tauri::command]
pub async fn trigger_dictation_test(
    state: State<'_, Arc<AppBackendState>>,
    action: String,
    text: Option<String>,
) -> Result<HudSnapshot, String> {
    state.trigger_dictation_test_inner(action, text).await
}

#[tauri::command]
pub async fn open_os_permission_pane(
    state: State<'_, Arc<AppBackendState>>,
    kind: String,
) -> Result<(), String> {
    state.open_os_permission_pane_inner(kind).await
}

#[tauri::command]
pub async fn repair_stale_permission(
    state: State<'_, Arc<AppBackendState>>,
    kind: Option<String>,
) -> Result<DictationSnapshot, String> {
    state.repair_stale_permission_inner(kind).await
}

#[tauri::command]
pub async fn set_update_prefs(
    state: State<'_, Arc<AppBackendState>>,
    nightly_auto_agent_update: Option<bool>,
    auto_install_app_updates: Option<bool>,
    agent_release_channel: Option<String>,
) -> Result<UpdateStatusSnapshot, String> {
    state
        .set_update_prefs_inner(
            nightly_auto_agent_update,
            auto_install_app_updates,
            agent_release_channel,
        )
        .await
}

#[tauri::command]
pub async fn check_updates(
    state: State<'_, Arc<AppBackendState>>,
) -> Result<UpdateStatusSnapshot, String> {
    state.check_updates_inner().await
}

#[tauri::command]
pub async fn install_app_update(
    app: AppHandle,
    state: State<'_, Arc<AppBackendState>>,
) -> Result<UpdateStatusSnapshot, String> {
    state.install_app_update_inner(Some(&app)).await
}

#[tauri::command]
pub async fn trigger_agent_update(
    state: State<'_, Arc<AppBackendState>>,
) -> Result<UpdateStatusSnapshot, String> {
    state.trigger_agent_update_inner().await
}

#[tauri::command]
pub async fn export_diagnostics_bundle(
    state: State<'_, Arc<AppBackendState>>,
) -> Result<String, String> {
    state.export_diagnostics_bundle_inner().await
}

#[tauri::command]
pub async fn get_about_info(
    state: State<'_, Arc<AppBackendState>>,
) -> Result<AboutInfoSnapshot, String> {
    Ok(state.get_about_info_inner().await)
}

#[tauri::command]
pub async fn set_setup_lab_scenario(
    state: State<'_, Arc<AppBackendState>>,
    scenario: String,
) -> Result<AppSnapshot, String> {
    state.set_setup_lab_scenario_inner(scenario).await
}

#[tauri::command]
pub async fn get_active_reply_toast() -> Result<Option<crate::windows::ReplyToastPayload>, String> {
    Ok(crate::windows::active_reply_toast())
}

#[tauri::command]
pub async fn dismiss_reply_toast(app: AppHandle) -> Result<(), String> {
    crate::windows::hide_reply_toast(&app);
    Ok(())
}

#[tauri::command]
pub async fn open_chat_from_reply_toast(
    app: AppHandle,
    state: State<'_, Arc<AppBackendState>>,
    conversation_id: String,
) -> Result<(), String> {
    let trimmed = conversation_id.trim().to_string();
    crate::windows::hide_reply_toast(&app);
    {
        let mut rt = state.runtime.lock().await;
        rt.active_section = "chat".into();
        rt.active_subtab = None;
        if !trimmed.is_empty() {
            rt.pending_open_conversation_id = Some(trimmed.clone());
        }
    }
    crate::windows::show_main_window(&app);
    let _ = state.emit_snapshot(Some(&app)).await;
    if !trimmed.is_empty() {
        use tauri::Emitter;
        let payload = serde_json::json!({ "conversationId": trimmed });
        let _ = app.emit("chat://open-conversation", &payload);
        let app_retry = app.clone();
        tauri::async_runtime::spawn(async move {
            tokio::time::sleep(std::time::Duration::from_millis(180)).await;
            let _ = app_retry.emit("chat://open-conversation", &payload);
        });
    }
    Ok(())
}

#[tauri::command]
pub async fn take_pending_open_conversation(
    state: State<'_, Arc<AppBackendState>>,
) -> Result<Option<String>, String> {
    Ok(state.runtime.lock().await.pending_open_conversation_id.take())
}

#[tauri::command]
pub async fn attach_desktop_viewport(
    app: AppHandle,
    state: State<'_, Arc<AppBackendState>>,
) -> Result<AppSnapshot, String> {
    state.attach_desktop_viewport_inner(Some(&app)).await
}

#[tauri::command]
pub async fn set_desktop_takeover(
    app: AppHandle,
    state: State<'_, Arc<AppBackendState>>,
    active: bool,
) -> Result<DesktopViewportSnapshot, String> {
    state.set_desktop_takeover_inner(Some(&app), active).await
}

#[tauri::command]
pub async fn open_detached_desktop(
    app: AppHandle,
    state: State<'_, Arc<AppBackendState>>,
) -> Result<DesktopViewportSnapshot, String> {
    state.open_detached_desktop_inner(Some(&app)).await
}

#[tauri::command]
pub async fn close_detached_desktop(
    app: AppHandle,
    state: State<'_, Arc<AppBackendState>>,
) -> Result<DesktopViewportSnapshot, String> {
    state.close_detached_desktop_inner(Some(&app)).await
}

const MAX_CAPTURE_SAMPLES: usize = 16_000 * 120;

fn compute_mic_level_sample(chunk: &[f32], device: &str) -> MicLevelSampleDto {
    if chunk.is_empty() {
        return MicLevelSampleDto {
            level: 0.0,
            peak: 0.0,
            dbfs: -96.0,
            speaking: false,
            device: device.to_string(),
        };
    }
    let mut sum_sq = 0.0_f64;
    let mut peak = 0.0_f32;
    for &s in chunk {
        let v = if s.is_finite() { s.abs() } else { 0.0 };
        if v > peak {
            peak = v;
        }
        sum_sq += f64::from(v) * f64::from(v);
    }
    let rms = (sum_sq / (chunk.len() as f64)).sqrt() as f32;
    let dbfs = if rms > 1e-6 {
        (20.0 * rms.log10()).clamp(-96.0, 0.0)
    } else {
        -96.0
    };
    let speaking = dbfs > -46.0;
    let level = if dbfs <= -56.0 {
        0.0
    } else {
        let norm = ((dbfs + 56.0) / 48.0).clamp(0.0, 1.0);
        norm.powf(0.72).clamp(0.0, 1.0)
    };
    MicLevelSampleDto {
        level,
        peak: peak.clamp(0.0, 1.0),
        dbfs,
        speaking,
        device: device.to_string(),
    }
}

struct AtomicFlagReset(Arc<AtomicBool>);

impl Drop for AtomicFlagReset {
    fn drop(&mut self) {
        self.0.store(false, Ordering::Release);
    }
}

fn split_live_transcript(prev_text: &str, new_text: &str) -> (String, String) {
    let prev_words: Vec<&str> = prev_text.split_whitespace().collect();
    let new_words: Vec<&str> = new_text.split_whitespace().collect();
    if new_words.is_empty() {
        return (String::new(), String::new());
    }
    if new_words.len() == 1 {
        let same = prev_words.len() == 1 && prev_words[0].eq_ignore_ascii_case(new_words[0]);
        return if same {
            (new_words[0].to_string(), String::new())
        } else {
            (String::new(), new_words[0].to_string())
        };
    }

    let common_prefix = prev_words
        .iter()
        .zip(new_words.iter())
        .take_while(|(a, b)| a.to_lowercase() == b.to_lowercase())
        .count();

    if common_prefix == new_words.len() && prev_words.len() == new_words.len() {
        return (new_words.join(" "), String::new());
    }

    let commit_count = common_prefix
        .max(new_words.len().saturating_sub(3))
        .min(new_words.len().saturating_sub(1));
    (
        new_words[..commit_count].join(" "),
        new_words[commit_count..].join(" "),
    )
}

fn cleanup_dictation_transcript(raw: &str, locale: Option<&str>) -> String {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return String::new();
    }
    let words: Vec<&str> = trimmed.split_whitespace().collect();
    let mut kept: Vec<&str> = Vec::with_capacity(words.len());
    for word in &words {
        let lower = word
            .trim_matches(|c: char| matches!(c, ',' | '.' | ';' | ':'))
            .to_ascii_lowercase();
        let is_filler = matches!(lower.as_str(), "um" | "uh" | "er" | "ah" | "hmm");
        if is_filler && words.len() > 2 {
            continue;
        }
        kept.push(word);
    }
    if kept.is_empty() {
        return trimmed.to_string();
    }
    let joined = kept.join(" ");
    let mut normalized = String::with_capacity(joined.len());
    for ch in joined.chars() {
        if matches!(ch, ',' | '.' | '!' | '?' | ';' | ':') && normalized.ends_with(' ') {
            normalized.pop();
        }
        normalized.push(ch);
    }
    let mut candidate = String::with_capacity(normalized.len());
    let mut cap_next = true;
    for ch in normalized.chars() {
        if cap_next && ch.is_alphabetic() {
            for up in ch.to_uppercase() {
                candidate.push(up);
            }
            cap_next = false;
        } else {
            candidate.push(ch);
            if matches!(ch, '.' | '!' | '?') {
                cap_next = true;
            }
        }
    }
    let candidate = candidate.trim().to_string();
    if validate_cleanup_output(trimmed, &candidate, locale).is_ok() {
        candidate
    } else {
        trimmed.to_string()
    }
}

#[allow(clippy::too_many_arguments)]
fn spawn_audio_capture_task(
    mut stream: Box<dyn AudioCaptureStream>,
    device_name: String,
    record_pcm: bool,
    insert_text: Option<bool>,
    locale: Option<String>,
    _engine: DictationEngineSelector,
    live_typing_enabled: bool,
    initial_samples: Vec<f32>,
    suppress_hud: bool,
    notify_on_unexpected_eof: bool,
    origin_was_dictator: bool,
    origin_section: String,
    origin_app_pid: u32,
    emitter: EventEmitter,
    last_mic_level: Arc<Mutex<Option<MicLevelSampleDto>>>,
    runtime: Option<Arc<Mutex<RuntimeState>>>,
    vm_mgr: Option<Arc<VmLifecycleManager>>,
) -> ActiveAudioCapture {
    const PARTIAL_MIN_SAMPLES: usize = 11_200; // ~0.7s @ 16kHz
    const PARTIAL_STEP_SAMPLES: usize = 8_000; // ~0.5s new speech
    const PARTIAL_WINDOW_SAMPLES: usize = 16_000 * 8; // rolling 8s window

    let (stop_tx, mut stop_rx) = tokio::sync::oneshot::channel();
    let samples = Arc::new(std::sync::Mutex::new(if record_pcm {
        initial_samples
    } else {
        Vec::new()
    }));
    let peak_dbfs = Arc::new(std::sync::Mutex::new(-96.0_f32));
    let recording_active = Arc::new(AtomicBool::new(true));
    let samples_ref = Arc::clone(&samples);
    let peak_ref = Arc::clone(&peak_dbfs);
    let active_ref = Arc::clone(&recording_active);

    let join_handle = tokio::spawn(async move {
        let mut last_emit = Instant::now() - Duration::from_millis(50);
        let mut last_hud_emit = Instant::now() - Duration::from_millis(80);
        let partial_in_flight = Arc::new(AtomicBool::new(false));
        let last_partial_text = Arc::new(Mutex::new(String::new()));
        let partial_backoff_until = Arc::new(std::sync::Mutex::new(Instant::now()));
        let mut last_partial_samples: usize = 0;
        let mut last_partial_trigger = Instant::now();

        let mut unexpected_eof = false;
        loop {
            tokio::select! {
                _ = &mut stop_rx => break,
                chunk = stream.next_chunk() => {
                    let Some(chunk) = chunk else {
                        if active_ref.load(Ordering::Acquire) {
                            unexpected_eof = true;
                        }
                        break;
                    };
                    let sample = compute_mic_level_sample(&chunk, &device_name);
                    if let Ok(mut p) = peak_ref.lock() {
                        if sample.dbfs > *p {
                            *p = sample.dbfs;
                        }
                    }
                    let mut current_buf_len: usize = 0;
                    if record_pcm {
                        if let Ok(mut buf) = samples_ref.lock() {
                            if buf.len() < MAX_CAPTURE_SAMPLES {
                                let room = MAX_CAPTURE_SAMPLES - buf.len();
                                let take = room.min(chunk.len());
                                buf.extend_from_slice(&chunk[..take]);
                            }
                            current_buf_len = buf.len();
                        }
                    }
                    if last_emit.elapsed() >= Duration::from_millis(33) {
                        *last_mic_level.lock().await = Some(sample.clone());
                        emitter.emit_typed("dictator-liberated://mic-level", &sample);
                        last_emit = Instant::now();
                    }
                    if record_pcm && !suppress_hud && last_hud_emit.elapsed() >= Duration::from_millis(50) {
                        if let Some(ref rt_arc) = runtime {
                            let peak_now = peak_ref.lock().map(|g| *g).unwrap_or(sample.dbfs);
                            let mut rt = rt_arc.lock().await;
                            rt.hud_sm.push_audio_meter(
                                AudioMeterBlock {
                                    rms_dbfs: sample.dbfs,
                                    peak_dbfs: peak_now,
                                },
                                0.05,
                            );
                            let payload = DictationHudEventPayload::from_snapshot(rt.hud_sm.snapshot());
                            emitter.emit_typed(EVENT_DICTATION_HUD_STATE, &payload);
                        }
                        last_hud_emit = Instant::now();
                    }
                    if record_pcm && live_typing_enabled && active_ref.load(Ordering::Acquire) {
                        if let Some(ref rt_arc) = runtime {
                            let peak_now = peak_ref.lock().map(|g| *g).unwrap_or(-96.0);
                            let backoff_ready = partial_backoff_until
                                .lock()
                                .map(|until| Instant::now() >= *until)
                                .unwrap_or(true);
                            if backoff_ready
                                && active_ref.load(Ordering::Acquire)
                                && !partial_in_flight.load(Ordering::Acquire)
                                && last_partial_trigger.elapsed() >= Duration::from_millis(1_400)
                                && current_buf_len >= PARTIAL_MIN_SAMPLES
                                && current_buf_len >= last_partial_samples + PARTIAL_STEP_SAMPLES
                                && peak_now > -52.0
                            {
                                let window: Vec<f32> = samples_ref
                                    .lock()
                                    .map(|buf| {
                                        let start = buf.len().saturating_sub(PARTIAL_WINDOW_SAMPLES);
                                        buf[start..].to_vec()
                                    })
                                    .unwrap_or_default();
                                if !window.is_empty()
                                    && active_ref.load(Ordering::Acquire)
                                    && !partial_in_flight.swap(true, Ordering::AcqRel)
                                {
                                    last_partial_samples = current_buf_len;
                                    last_partial_trigger = Instant::now();
                                    let flag_guard_arc = Arc::clone(&partial_in_flight);
                                    let active_clone = Arc::clone(&active_ref);
                                    let prev_text_arc = Arc::clone(&last_partial_text);
                                    let backoff_arc = Arc::clone(&partial_backoff_until);
                                    let rt_clone = Arc::clone(rt_arc);
                                    let vm_clone = vm_mgr.clone();
                                    let emitter_clone = emitter.clone();
                                    let locale_clone = locale.clone();
                                    tokio::spawn(async move {
                                        let _reset_guard = AtomicFlagReset(flag_guard_arc);
                                        if !active_clone.load(Ordering::Acquire) {
                                            return;
                                        }
                                        let partial_res = match encode_whisper_wav_16khz(&window) {
                                            Ok(wav) => {
                                                try_whisper_transcribe_with_options(
                                                    vm_clone.as_ref(),
                                                    &wav,
                                                    locale_clone.as_deref(),
                                                    true,
                                                    Duration::from_millis(900),
                                                    Duration::from_secs(4),
                                                )
                                                .await
                                            }
                                            Err(e) => Err(e.to_string()),
                                        };
                                        match partial_res {
                                            Ok(raw_text) => {
                                                let clean = raw_text.trim();
                                                if clean.is_empty()
                                                    || !active_clone.load(Ordering::Acquire)
                                                {
                                                    return;
                                                }
                                                let (committed, volatile) = {
                                                    let mut prev = prev_text_arc.lock().await;
                                                    let split =
                                                        split_live_transcript(&prev, clean);
                                                    *prev = clean.to_string();
                                                    split
                                                };
                                                if !active_clone.load(Ordering::Acquire) {
                                                    return;
                                                }
                                                emitter_clone.emit_typed(
                                                    "dictator-liberated://live-transcript",
                                                    &serde_json::json!({
                                                        "committedText": committed,
                                                        "volatileText": volatile,
                                                        "phase": "listening",
                                                    }),
                                                );
                                                if !suppress_hud {
                                                    let payload = {
                                                        let mut rt = rt_clone.lock().await;
                                                        rt.hud_sm.update_live_transcript(
                                                            &committed, &volatile,
                                                        );
                                                        DictationHudEventPayload::from_snapshot(
                                                            rt.hud_sm.snapshot(),
                                                        )
                                                    };
                                                    emitter_clone.emit_typed(
                                                        EVENT_DICTATION_HUD_STATE,
                                                        &payload,
                                                    );
                                                }
                                            }
                                            Err(_) => {
                                                if let Ok(mut until) = backoff_arc.lock() {
                                                    *until = Instant::now() + Duration::from_secs(4);
                                                }
                                            }
                                        }
                                    });
                                }
                            }
                        }
                    }
                }
            }
        }
        let _ = stream.stop().await;
        if unexpected_eof && record_pcm && notify_on_unexpected_eof {
            active_ref.store(false, Ordering::Release);
            if let Some(ref rt_arc) = runtime {
                let payload = {
                    let mut rt = rt_arc.lock().await;
                    rt.hud_sm.enter_error_silence(
                        Some("Microphone stream disconnected — press shortcut to retry".into()),
                        Utc::now(),
                    );
                    DictationHudEventPayload::from_snapshot(rt.hud_sm.snapshot())
                };
                emitter.emit_typed(EVENT_DICTATION_HUD_STATE, &payload);
                let rt_hide = Arc::clone(rt_arc);
                let emitter_hide = emitter.clone();
                tokio::spawn(async move {
                    tokio::time::sleep(Duration::from_secs(2)).await;
                    let payload = {
                        let mut rt = rt_hide.lock().await;
                        if rt.hud_sm.snapshot().phase == HudPhase::ErrorSilence {
                            rt.hud_sm.hide_immediately();
                            Some(DictationHudEventPayload::from_snapshot(rt.hud_sm.snapshot()))
                        } else {
                            None
                        }
                    };
                    if let Some(payload) = payload {
                        emitter_hide.emit_typed(EVENT_DICTATION_HUD_STATE, &payload);
                    }
                });
            }
        }
    });

    ActiveAudioCapture {
        stop_tx: Some(stop_tx),
        join_handle,
        samples,
        peak_dbfs,
        recording_active,
        started_at: Instant::now(),
        insert_text,
        suppress_hud,
        origin_was_dictator,
        origin_section,
        origin_app_pid,
    }
}

async fn stop_active_capture(mut cap: ActiveAudioCapture) {
    cap.recording_active.store(false, Ordering::Release);
    if let Some(tx) = cap.stop_tx.take() {
        let _ = tx.send(());
    }
    let _ = tokio::time::timeout(Duration::from_secs(2), cap.join_handle).await;
}

fn normalize_stt_language_code(locale: Option<&str>) -> Option<String> {
    let raw = locale?.trim().to_ascii_lowercase();
    if raw.is_empty() || matches!(raw.as_str(), "auto" | "system" | "detect" | "default") {
        return None;
    }
    let primary = raw
        .split(['-', '_'])
        .next()
        .unwrap_or("")
        .trim();
    let mapped = match primary {
        "iw" => "he",
        "in" => "id",
        other => other,
    };
    if (2..=3).contains(&mapped.len()) && mapped.bytes().all(|b| b.is_ascii_alphabetic()) {
        Some(mapped.to_string())
    } else {
        None
    }
}

fn resolve_effective_stt_locale(cfg: &DictationConfig) -> Option<String> {
    if let Some(explicit) = normalize_stt_language_code(cfg.locale.as_deref()) {
        return Some(explicit);
    }
    if cfg.extra_whisper_languages.len() == 1 {
        return normalize_stt_language_code(cfg.extra_whisper_languages.first().map(String::as_str));
    }
    None
}

async fn exchange_whisper_http<S: tokio::io::AsyncRead + tokio::io::AsyncWrite + Unpin>(
    stream: &mut S,
    host_header: &str,
    path: &str,
    wav_bytes: &[u8],
    read_timeout: Duration,
) -> Result<String, String> {
    let head = format!(
        "POST {path} HTTP/1.1\r\nHost: {host_header}\r\nContent-Type: audio/wav\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
        wav_bytes.len()
    );
    tokio::time::timeout(Duration::from_secs(5), async {
        stream.write_all(head.as_bytes()).await?;
        stream.write_all(wav_bytes).await?;
        stream.flush().await
    })
    .await
    .map_err(|_| "whisper write timeout".to_string())?
    .map_err(|e| format!("whisper write failed: {e}"))?;

    let mut resp_bytes = Vec::new();
    tokio::time::timeout(read_timeout, async {
        let mut buf = [0_u8; 8192];
        loop {
            let n = stream.read(&mut buf).await?;
            if n == 0 || resp_bytes.len() >= 1024 * 1024 {
                break;
            }
            resp_bytes.extend_from_slice(&buf[..n]);
        }
        Ok::<(), std::io::Error>(())
    })
    .await
    .map_err(|_| "whisper read timeout".to_string())?
    .map_err(|e| format!("whisper read failed: {e}"))?;

    let body = resp_bytes
        .windows(4)
        .position(|w| w == b"\r\n\r\n")
        .map(|idx| &resp_bytes[idx + 4..])
        .unwrap_or(&resp_bytes);
    let val: serde_json::Value =
        serde_json::from_slice(body).map_err(|e| format!("whisper invalid json: {e}"))?;
    if !val.get("ok").and_then(|v| v.as_bool()).unwrap_or(false) {
        return Err(val
            .get("error")
            .and_then(|v| v.as_str())
            .unwrap_or("whisper error")
            .to_string());
    }
    Ok(val
        .get("text")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .trim()
        .to_string())
}

async fn try_whisper_transcribe(
    vm_mgr: Option<&Arc<VmLifecycleManager>>,
    wav_bytes: &[u8],
    locale: Option<&str>,
) -> Result<String, String> {
    try_whisper_transcribe_with_options(
        vm_mgr,
        wav_bytes,
        locale,
        false,
        Duration::from_secs(2),
        Duration::from_secs(30),
    )
    .await
}

async fn try_whisper_transcribe_with_options(
    vm_mgr: Option<&Arc<VmLifecycleManager>>,
    wav_bytes: &[u8],
    locale: Option<&str>,
    fast: bool,
    connect_timeout: Duration,
    read_timeout: Duration,
) -> Result<String, String> {
    let normalized_lang = normalize_stt_language_code(locale);
    let path = match (normalized_lang.as_deref(), fast) {
        (Some(lang), true) => format!("/transcribe?language={lang}&fast=1"),
        (Some(lang), false) => format!("/transcribe?language={lang}"),
        (None, true) => "/transcribe?fast=1".to_string(),
        (None, false) => "/transcribe".to_string(),
    };

    let explicit_port: Option<u16> = std::env::var("DICTATOR_LIBERATED_WHISPER_PORT")
        .ok()
        .and_then(|v| v.parse().ok());

    if explicit_port.is_none() {
        if let Some(mgr) = vm_mgr {
            if let Ok(Ok(mut vsock)) =
                tokio::time::timeout(connect_timeout, mgr.connect_vsock(WHISPER_VSOCK_PORT)).await
            {
                return exchange_whisper_http(
                    &mut vsock,
                    &format!("127.0.0.1:{WHISPER_VSOCK_PORT}"),
                    &path,
                    wav_bytes,
                    read_timeout,
                )
                .await;
            }
        }
    }

    let port = explicit_port.unwrap_or(WHISPER_VSOCK_PORT as u16);
    let mut stream = tokio::time::timeout(
        connect_timeout,
        TcpStream::connect(("127.0.0.1", port)),
    )
    .await
    .map_err(|_| "whisper connect timeout".to_string())?
    .map_err(|e| format!("whisper connect failed: {e}"))?;

    exchange_whisper_http(
        &mut stream,
        &format!("127.0.0.1:{port}"),
        &path,
        wav_bytes,
        read_timeout,
    )
    .await
}

#[cfg(target_os = "linux")]
pub(crate) fn resolve_clean_linux_autostart_exe(raw_exe: &std::path::Path) -> PathBuf {
    let raw_str = raw_exe.to_string_lossy();
    let cleaned = raw_str.trim_end_matches(" (deleted)").trim();
    if cleaned.starts_with("/usr/bin/")
        && std::path::Path::new("/usr/bin/dictator-liberated-desktop").exists()
    {
        return PathBuf::from("/usr/bin/dictator-liberated-desktop");
    }
    if cleaned.is_empty() {
        PathBuf::from("dictator-liberated-desktop")
    } else {
        PathBuf::from(cleaned)
    }
}

#[cfg(target_os = "linux")]
pub(crate) fn sync_linux_autostart_desktop_file(enabled: bool) {
    let base = std::env::var_os("XDG_CONFIG_HOME")
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
        .or_else(|| {
            std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".config"))
        });
    let Some(config_dir) = base else {
        return;
    };
    let desktop_path = config_dir
        .join("autostart")
        .join("dictator-liberated-desktop.desktop");
    if !enabled {
        if desktop_path.exists() {
            let _ = std::fs::remove_file(&desktop_path);
        }
        return;
    }
    if let Some(parent) = desktop_path.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    let raw_exe = std::env::current_exe()
        .unwrap_or_else(|_| PathBuf::from("dictator-liberated-desktop"));
    let clean_exe = resolve_clean_linux_autostart_exe(&raw_exe);
    let entry = format!(
        "[Desktop Entry]\n\
         Type=Application\n\
         Name=Dictator\n\
         Icon=dictator-liberated-desktop\n\
         StartupWMClass=dictator-liberated-desktop\n\
         Exec={} --login-launch\n\
         X-GNOME-Autostart-enabled=true\n\
         Terminal=false\n",
        clean_exe.display()
    );
    if let Ok(existing) = std::fs::read(&desktop_path) {
        if existing == entry.as_bytes() {
            return;
        }
    }
    let _ = std::fs::write(&desktop_path, entry);
}

#[cfg(test)]
mod tests {
    use super::*;
    use dictator_liberated_platform_common::MockPlatformBundle;

    async fn make_test_backend() -> (Arc<AppBackendState>, PathBuf) {
        let dir = std::env::temp_dir().join(format!("dictator-liberated-desktop-test-{}", Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let platform: Arc<dyn PlatformServices> = Arc::new(MockPlatformBundle::new());
        let roots = StorageRoots::resolve(&dir, None);
        let state = Arc::new(
            AppBackendState::initialize(platform, roots, EventEmitter::with_recording()).await,
        );
        (state, dir)
    }

    #[tokio::test]
    async fn app_snapshot_transitions_across_setup_steps() {
        let (state, dir) = make_test_backend().await;

        let initial = state.snapshot_inner().await;
        assert_eq!(initial.vm_phase, VmPhase::NotProvisioned);
        assert!(!initial.setup_complete);
        assert!(!initial.provider_configured);
        assert!(!initial.bot_status.paired);
        assert!(!initial.bot_status.v2_ipc_supported);

        // 1. Connect API key provider
        let after_provider = state
            .connect_api_key_provider_inner(
                "openrouter".into(),
                "sk-or-v1-test-key-1234567890".into(),
                None,
            )
            .await
            .unwrap();
        assert!(after_provider.provider_configured);
        assert_eq!(after_provider.active_provider, "openrouter");

        // 2. Provision VM
        let after_prov = state.start_provisioning_inner(false).await.unwrap();
        assert_eq!(after_prov.vm_phase, VmPhase::Stopped);

        // 3. Verify events emitted
        let events = state.emitter.take_recorded();
        assert!(events.iter().any(|e| e.name == EVENT_SNAPSHOT_UPDATED));

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn botfather_token_pairing_and_blocked_chat_validation() {
        let (state, dir) = make_test_backend().await;

        // Invalid BotFather token rejected
        assert!(state
            .save_bot_token_inner("not-a-valid-token".into())
            .await
            .is_err());

        // Valid BotFather token accepted and vaulted (never echoed unmasked)
        let valid_token = "123456789:ABCDEFGHIJKLMNOPQRSTUVWXYZ1234567890";
        let bot = state
            .save_bot_token_inner(valid_token.into())
            .await
            .unwrap();
        assert!(bot.token_present);
        assert!(bot.masked_token.is_some());
        assert!(!bot
            .masked_token
            .unwrap()
            .contains("ABCDEFGHIJKLMNOPQRSTUVWXYZ"));

        // Start 8-char CSPRNG pairing session
        let pair = state.start_bot_pairing_inner().await.unwrap();
        assert_eq!(pair.code.len(), 9); // XXXX-XXXX

        // 777000 cannot be unblocked
        let unblock_777000 = state
            .update_telegram_permissions_inner(TelegramPermissionsUpdate {
                enabled: None,
                full_access: None,
                per_action_rules: None,
                saved_messages_rule: None,
                add_blocked_chat: None,
                remove_blocked_chat: Some("777000".into()),
                max_messages_per_read: None,
                forget_always_allow_action: None,
                forget_always_allow_chat_id: None,
                auto_responder: None,
            })
            .await;
        assert!(unblock_777000.is_err());

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn confirmation_single_winner_lock_and_return_unbound_policy() {
        let (state, dir) = make_test_backend().await;

        let opened = state
            .open_confirmation_prompt_inner(
                "Host Script".into(),
                "create_note".into(),
                "x".repeat(600),
                true,
            )
            .await
            .unwrap();
        assert!(opened.scrollable);
        assert!(!opened.approval_key_policy.approve_binds_return);
        assert!(opened.approval_key_policy.escape_declines);

        // Return/Enter MUST NEVER approve
        let return_err = state
            .resolve_confirmation_inner(ResolveConfirmationInput {
                token_hex: opened.token_hex.clone(),
                outcome: ConfirmOutcome::ApproveOnce,
                channel: Some(ConfirmChannel::DesktopAlert),
                key_trigger: Some("Return".into()),
            })
            .await;
        assert!(return_err.is_err());

        // Desktop approves once cleanly without Return key
        let resolved = state
            .resolve_confirmation_inner(ResolveConfirmationInput {
                token_hex: opened.token_hex.clone(),
                outcome: ConfirmOutcome::ApproveOnce,
                channel: Some(ConfirmChannel::DesktopAlert),
                key_trigger: None,
            })
            .await
            .unwrap();
        assert_eq!(
            resolved.winner,
            Some((ConfirmChannel::DesktopAlert, ConfirmOutcome::ApproveOnce))
        );

        // Second winner (RemoteBot) loses atomically
        let second = state
            .resolve_confirmation_inner(ResolveConfirmationInput {
                token_hex: opened.token_hex,
                outcome: ConfirmOutcome::DeclineOnce,
                channel: Some(ConfirmChannel::RemoteBot),
                key_trigger: None,
            })
            .await;
        assert!(second.is_err());

        // Escape maps only to decline
        let opened2 = state
            .open_confirmation_prompt_inner(
                "Host Script".into(),
                "todays_events".into(),
                "short".into(),
                false,
            )
            .await
            .unwrap();
        let esc = state
            .resolve_confirmation_inner(ResolveConfirmationInput {
                token_hex: opened2.token_hex,
                outcome: ConfirmOutcome::DeclineOnce,
                channel: Some(ConfirmChannel::DesktopAlert),
                key_trigger: Some("Escape".into()),
            })
            .await
            .unwrap();
        assert_eq!(
            esc.winner,
            Some((ConfirmChannel::DesktopAlert, ConfirmOutcome::DeclineOnce))
        );

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn visibility_gated_timer_and_login_launch_policy_via_backend_state() {
        let (state, dir) = make_test_backend().await;

        let hidden = state
            .set_window_visibility_inner(false, Some(false))
            .await
            .unwrap();
        assert!(!hidden.schedule.window_effectively_visible);
        assert_eq!(hidden.schedule.adaptive_refresh_ms, 10_000);

        state
            .open_settings_target_inner("computer".into(), Some("overview".into()), None)
            .await
            .unwrap();
        let visible = state
            .set_window_visibility_inner(true, Some(false))
            .await
            .unwrap();
        assert!(visible.schedule.window_effectively_visible);
        assert!(visible.schedule.computer_stats_5s_active);
        assert_eq!(visible.schedule.adaptive_refresh_ms, 1_500);

        // Incomplete setup opens main window even on login launch
        assert!(state.should_open_main_window_on_launch(true).await);

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn diagnostics_and_journal_scrub_all_active_vaulted_secrets() {
        let (state, dir) = make_test_backend().await;

        let bot_secret_half = "ABCDEFGHIJKLMNOPQRSTUVWXYZ1234567890";
        let bot_token = format!("123456789:{bot_secret_half}");
        let provider_key = "custom-provider-secret-value-99887766";
        let mtproto_hash = "0123456789abcdef0123456789abcdef";
        let user_secret = "my-custom-vault-secret-phrase-4455";

        state.save_bot_token_inner(bot_token.clone()).await.unwrap();
        state
            .connect_api_key_provider_inner("openrouter".into(), provider_key.into(), None)
            .await
            .unwrap();
        state
            .set_mtproto_api_override_inner(Some("123456".into()), Some(mtproto_hash.into()))
            .await
            .unwrap();
        let _ = state.start_mtproto_qr_login_inner().await.unwrap();
        let _ = state.poll_mtproto_qr_login_inner(Some(true)).await.unwrap();
        let sess_auth_key = state
            .grammers
            .session_store()
            .load_session()
            .await
            .unwrap()
            .unwrap()
            .auth_key_hex
            .clone();
        state
            .save_secret_inner("custom_api".into(), user_secret.into(), Some(false))
            .await
            .unwrap();

        // Journal must scrub all vaulted secrets even if logged verbatim
        let leaky_line = format!(
            "bot={bot_token} prov={provider_key} hash={mtproto_hash} sess={sess_auth_key} user={user_secret}"
        );
        state.journal.append("test", &leaky_line).await.unwrap();
        let log_contents = std::fs::read_to_string(state.journal.path()).unwrap();
        assert!(!log_contents.contains(&bot_token));
        assert!(!log_contents.contains(bot_secret_half));
        assert!(!log_contents.contains(provider_key));
        assert!(!log_contents.contains(mtproto_hash));
        assert!(!log_contents.contains(&sess_auth_key));
        assert!(!log_contents.contains(user_secret));

        // Scrubber built for diagnostics export must also scrub every active vaulted secret
        let provider_ids: Vec<String> = state
            .runtime
            .lock()
            .await
            .connected_providers
            .keys()
            .cloned()
            .collect();
        let user_secret_names: Vec<String> = state
            .runtime
            .lock()
            .await
            .stored_secrets
            .keys()
            .cloned()
            .collect();
        let scrubber = build_secret_scrubber_from_parts(
            &state.platform,
            &state.roots(),
            &state.botfather,
            &state.grammers,
            &provider_ids,
            &user_secret_names,
        )
        .await;
        let (scrubbed, count) = scrubber.scrub_str(&leaky_line);
        assert!(count >= 5);
        assert!(!scrubbed.contains(&bot_token));
        assert!(!scrubbed.contains(bot_secret_half));
        assert!(!scrubbed.contains(provider_key));
        assert!(!scrubbed.contains(mtproto_hash));
        assert!(!scrubbed.contains(&sess_auth_key));
        assert!(!scrubbed.contains(user_secret));

        let exported_path = state.export_diagnostics_bundle_inner().await.unwrap();
        assert!(std::path::Path::new(&exported_path).exists());

        // Re-initializing AppBackendState loads persisted user secret names and attaches scrubber to journal
        let state2 = AppBackendState::initialize(
            Arc::clone(&state.platform),
            state.roots(),
            EventEmitter::with_recording(),
        )
        .await;
        state2
            .journal
            .append("reinit", &format!("reinit_check={user_secret}"))
            .await
            .unwrap();
        let log_after = std::fs::read_to_string(state2.journal.path()).unwrap();
        assert!(!log_after.contains(user_secret));

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn deep_memory_query_respects_pause_and_recalls_via_manager() {
        let (state, dir) = make_test_backend().await;

        state
            .add_memory_inner("fact".into(), "Rust workspace builds with cargo".into())
            .await
            .unwrap();

        let res = state.query_deep_memory_inner("cargo".into()).await.unwrap();
        assert_eq!(res.facts, vec!["Rust workspace builds with cargo"]);
        assert_eq!(
            state.deep_memory.cached_facts().await,
            vec!["Rust workspace builds with cargo"]
        );

        // Pausing Deep Memory prevents recall via deep_memory.is_paused()
        state
            .set_memory_prefs_inner(MemoryPrefsInput {
                deep_memory_enabled: Some(false),
                learn_from_usage: None,
                run_daily_review: None,
            })
            .await
            .unwrap();
        assert!(state.deep_memory.is_paused().await);
        let paused_res = state.query_deep_memory_inner("cargo".into()).await.unwrap();
        assert!(paused_res.facts.is_empty());
        assert!(paused_res.answer.to_ascii_lowercase().contains("paused"));

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn install_plugin_persists_state_and_emits_multistage_progress() {
        let (state, dir) = make_test_backend().await;

        state.start_provisioning_inner(false).await.unwrap();
        state.start_vm_inner(false).await.unwrap();
        let _ = state.emitter.take_recorded();

        let plugins = state.install_plugin_inner("whisper".into()).await.unwrap();
        assert!(plugins
            .vm_plugins
            .iter()
            .any(|p| p.slug == "whisper" && p.installed));

        let events = state.emitter.take_recorded();
        let stage_events: Vec<_> = events
            .iter()
            .filter(|e| e.name == EVENT_PLUGIN_INSTALL_PROGRESS)
            .collect();
        assert!(stage_events.len() >= 10);

        // Persisted in PluginManager across re-init
        let state2 = AppBackendState::initialize(
            Arc::clone(&state.platform),
            state.roots(),
            EventEmitter::with_recording(),
        )
        .await;
        let plugins2 = state2.list_plugins_inner().await;
        assert!(plugins2
            .vm_plugins
            .iter()
            .any(|p| p.slug == "whisper" && p.installed));

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn about_info_reflects_hybrid_transport_when_mtproto_connected() {
        let (state, dir) = make_test_backend().await;

        assert_eq!(
            state.get_about_info_inner().await.transport_kind,
            "BotFatherV1"
        );

        state
            .set_mtproto_api_override_inner(
                Some("123456".into()),
                Some("0123456789abcdef0123456789abcdef".into()),
            )
            .await
            .unwrap();
        let _ = state.start_mtproto_qr_login_inner().await.unwrap();
        let _ = state.poll_mtproto_qr_login_inner(Some(true)).await.unwrap();

        // Hybrid mode requires BOTH MTProto connected AND BotFather paired.
        state
            .save_bot_token_inner("123456789:AABBCCDDEEFFaabbccddeeff1122334455".into())
            .await
            .unwrap();
        state.botfather.set_paired_owner(Some(777_001)).await;
        {
            let mut rt = state.runtime.lock().await;
            rt.config.paired = true;
            rt.poller.bot_paired = true;
        }

        assert_eq!(
            state.get_about_info_inner().await.transport_kind,
            "HybridBotFatherAndGrammers"
        );

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn presence_prefs_persist_and_system_theme_follows_os_dark_mode() {
        struct DarkPresenceWrapper {
            inner: MockPlatformBundle,
        }
        struct DarkTray;

        type BoxFut<'a, T> = std::pin::Pin<Box<dyn std::future::Future<Output = T> + Send + 'a>>;

        impl dictator_liberated_platform_common::AppPresenceAndTray for DarkTray {
            fn acquire_single_instance<'life0, 'life1, 'async_trait>(
                &'life0 self,
                lock_path: &'life1 Path,
                _timeout_ms: u64,
            ) -> BoxFut<
                'async_trait,
                dictator_liberated_platform_common::PlatformResult<
                    dictator_liberated_platform_common::SingleInstanceGuard,
                >,
            >
            where
                'life0: 'async_trait,
                'life1: 'async_trait,
                Self: 'async_trait,
            {
                let lp = lock_path.to_path_buf();
                Box::pin(async move {
                    Ok(dictator_liberated_platform_common::SingleInstanceGuard {
                        lock_path: lp,
                        pid: std::process::id(),
                    })
                })
            }
            fn activate_existing_instance<'life0, 'async_trait>(
                &'life0 self,
            ) -> BoxFut<'async_trait, dictator_liberated_platform_common::PlatformResult<()>>
            where
                'life0: 'async_trait,
                Self: 'async_trait,
            {
                Box::pin(async { Ok(()) })
            }
            fn set_tray_mode<'life0, 'async_trait>(
                &'life0 self,
                _tray_only: bool,
            ) -> BoxFut<'async_trait, dictator_liberated_platform_common::PlatformResult<()>>
            where
                'life0: 'async_trait,
                Self: 'async_trait,
            {
                Box::pin(async { Ok(()) })
            }
            fn set_autostart<'life0, 'async_trait>(
                &'life0 self,
                _enabled: bool,
            ) -> BoxFut<
                'async_trait,
                dictator_liberated_platform_common::PlatformResult<dictator_liberated_platform_common::AutostartOutcome>,
            >
            where
                'life0: 'async_trait,
                Self: 'async_trait,
            {
                Box::pin(async { Ok(dictator_liberated_platform_common::AutostartOutcome::Configured) })
            }
            fn set_tray_icon<'life0, 'life1, 'life2, 'async_trait>(
                &'life0 self,
                _state: dictator_liberated_platform_common::TrayVisualState,
                _tooltip: &'life1 str,
                _a11y_label: &'life2 str,
            ) -> BoxFut<'async_trait, dictator_liberated_platform_common::PlatformResult<()>>
            where
                'life0: 'async_trait,
                'life1: 'async_trait,
                'life2: 'async_trait,
                Self: 'async_trait,
            {
                Box::pin(async { Ok(()) })
            }
            fn current_appearance<'life0, 'async_trait>(
                &'life0 self,
            ) -> BoxFut<
                'async_trait,
                dictator_liberated_platform_common::PlatformResult<
                    dictator_liberated_platform_common::AppearanceSnapshot,
                >,
            >
            where
                'life0: 'async_trait,
                Self: 'async_trait,
            {
                Box::pin(async {
                    Ok(dictator_liberated_platform_common::AppearanceSnapshot {
                        dark_mode: true,
                        reduce_motion: false,
                        dpi_scale: 2.0,
                        window_occluded: false,
                        locale: "en".into(),
                    })
                })
            }
            fn window_occlusion_and_theme_stream<'life0, 'async_trait>(
                &'life0 self,
            ) -> BoxFut<
                'async_trait,
                dictator_liberated_platform_common::PlatformResult<
                    tokio::sync::broadcast::Receiver<dictator_liberated_platform_common::AppearanceSnapshot>,
                >,
            >
            where
                'life0: 'async_trait,
                Self: 'async_trait,
            {
                Box::pin(async {
                    let (_tx, rx) = tokio::sync::broadcast::channel(4);
                    Ok(rx)
                })
            }
            fn show_modal_alert<'life0, 'async_trait>(
                &'life0 self,
                _spec: dictator_liberated_platform_common::ModalAlertSpec,
            ) -> BoxFut<
                'async_trait,
                dictator_liberated_platform_common::PlatformResult<dictator_liberated_platform_common::ModalAlertOutcome>,
            >
            where
                'life0: 'async_trait,
                Self: 'async_trait,
            {
                Box::pin(async {
                    Ok(dictator_liberated_platform_common::ModalAlertOutcome {
                        primary_clicked: false,
                        suppressed: false,
                    })
                })
            }
            fn open_file_dialog<'life0, 'async_trait>(
                &'life0 self,
                _spec: dictator_liberated_platform_common::FileDialogSpec,
            ) -> BoxFut<'async_trait, dictator_liberated_platform_common::PlatformResult<Option<PathBuf>>>
            where
                'life0: 'async_trait,
                Self: 'async_trait,
            {
                Box::pin(async { Ok(None) })
            }
            fn open_terminal_command<'life0, 'life1, 'async_trait>(
                &'life0 self,
                _command: &'life1 str,
            ) -> BoxFut<'async_trait, dictator_liberated_platform_common::PlatformResult<()>>
            where
                'life0: 'async_trait,
                'life1: 'async_trait,
                Self: 'async_trait,
            {
                Box::pin(async { Ok(()) })
            }
            fn reveal_in_file_manager<'life0, 'life1, 'async_trait>(
                &'life0 self,
                _path: &'life1 Path,
            ) -> BoxFut<'async_trait, dictator_liberated_platform_common::PlatformResult<()>>
            where
                'life0: 'async_trait,
                'life1: 'async_trait,
                Self: 'async_trait,
            {
                Box::pin(async { Ok(()) })
            }
            fn trigger_haptic<'life0, 'async_trait>(
                &'life0 self,
                _pattern: dictator_liberated_platform_common::HapticPattern,
            ) -> BoxFut<'async_trait, dictator_liberated_platform_common::PlatformResult<()>>
            where
                'life0: 'async_trait,
                Self: 'async_trait,
            {
                Box::pin(async { Ok(()) })
            }
        }

        impl PlatformServices for DarkPresenceWrapper {
            fn platform_name(&self) -> &'static str {
                self.inner.platform_name()
            }
            fn vm_driver(&self) -> Arc<dyn dictator_liberated_platform_common::VmDriver> {
                self.inner.vm_driver()
            }
            fn secret_vault(&self) -> Arc<dyn dictator_liberated_platform_common::SecretVault> {
                self.inner.secret_vault()
            }
            fn peer_trust(&self) -> Arc<dyn dictator_liberated_platform_common::PeerTrustVerifier> {
                self.inner.peer_trust()
            }
            fn package_verifier(&self) -> Arc<dyn dictator_liberated_platform_common::PackageVerifier> {
                self.inner.package_verifier()
            }
            fn relocation(&self) -> Arc<dyn dictator_liberated_platform_common::RelocationAndUpdater> {
                self.inner.relocation()
            }
            fn fs_inspector(&self) -> Arc<dyn dictator_liberated_platform_common::FsVolumeInspector> {
                self.inner.fs_inspector()
            }
            fn atomic_fs(&self) -> Arc<dyn dictator_liberated_platform_common::AtomicFs> {
                self.inner.atomic_fs()
            }
            fn archive_iso(&self) -> Arc<dyn dictator_liberated_platform_common::ArchiveAndIsoTooling> {
                self.inner.archive_iso()
            }
            fn process_power(&self) -> Arc<dyn dictator_liberated_platform_common::ProcessAndPowerManager> {
                self.inner.process_power()
            }
            fn network_telemetry(&self) -> Arc<dyn dictator_liberated_platform_common::NetworkAndTelemetry> {
                self.inner.network_telemetry()
            }
            fn http_client(&self) -> Arc<dyn dictator_liberated_platform_common::EphemeralHttpClient> {
                self.inner.http_client()
            }
            fn loopback_oauth(&self) -> Arc<dyn dictator_liberated_platform_common::LoopbackOAuthServer> {
                self.inner.loopback_oauth()
            }
            fn volume_watcher(&self) -> Arc<dyn dictator_liberated_platform_common::VolumeWatcher> {
                self.inner.volume_watcher()
            }
            fn app_discovery(&self) -> Arc<dyn dictator_liberated_platform_common::AppDiscovery> {
                self.inner.app_discovery()
            }
            fn presence_tray(&self) -> Arc<dyn dictator_liberated_platform_common::AppPresenceAndTray> {
                Arc::new(DarkTray)
            }
            fn input_accessibility(
                &self,
            ) -> Arc<dyn dictator_liberated_platform_common::InputAndAccessibility> {
                self.inner.input_accessibility()
            }
            fn audio(&self) -> Arc<dyn dictator_liberated_platform_common::AudioCaptureAndMute> {
                self.inner.audio()
            }
            fn clipboard(&self) -> Arc<dyn dictator_liberated_platform_common::ClipboardGuard> {
                self.inner.clipboard()
            }
            fn overlay_rasterizer(&self) -> Arc<dyn dictator_liberated_platform_common::OverlayAndRasterizer> {
                self.inner.overlay_rasterizer()
            }
            fn permissions_viewport(
                &self,
            ) -> Arc<dyn dictator_liberated_platform_common::PermissionsSessionAndViewport> {
                self.inner.permissions_viewport()
            }
            fn host_scripts_media(
                &self,
            ) -> Arc<dyn dictator_liberated_platform_common::HostScriptsAndLocalMedia> {
                self.inner.host_scripts_media()
            }
        }

        let dir = std::env::temp_dir().join(format!("dictator-liberated-prefs-test-{}", Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let platform: Arc<dyn PlatformServices> = Arc::new(DarkPresenceWrapper {
            inner: MockPlatformBundle::new(),
        });
        let roots = StorageRoots::resolve(&dir, None);
        let state = AppBackendState::initialize(
            Arc::clone(&platform),
            roots.clone(),
            EventEmitter::with_recording(),
        )
        .await;

        let updated = state
            .set_presence_prefs_inner(PresencePrefsInput {
                theme: Some("system".into()),
                locale: Some("ru".into()),
                reduce_motion: Some(true),
                ..Default::default()
            })
            .await
            .unwrap();
        assert_eq!(updated.theme, "system");
        assert!(updated.dark_mode);
        assert_eq!(updated.locale, "ru");
        assert!(updated.reduce_motion);

        // Re-initialize and verify persisted UI preferences
        let state2 =
            AppBackendState::initialize(platform, roots, EventEmitter::with_recording()).await;
        let snap2 = state2.snapshot_inner().await;
        assert_eq!(snap2.theme, "system");
        assert!(snap2.dark_mode);
        assert_eq!(snap2.locale, "ru");
        assert!(snap2.reduce_motion);

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn adaptive_poll_tick_throttles_vm_stats_to_five_seconds() {
        let (state, dir) = make_test_backend().await;

        state
            .open_settings_target_inner("computer".into(), Some("overview".into()), None)
            .await
            .unwrap();
        state
            .set_window_visibility_inner(true, Some(false))
            .await
            .unwrap();
        let _ = state.emitter.take_recorded();

        state.run_adaptive_poll_tick(None).await;
        state.run_adaptive_poll_tick(None).await;

        let events = state.emitter.take_recorded();
        let stats_count = events
            .iter()
            .filter(|e| e.name == EVENT_VM_STATS_UPDATED)
            .count();
        assert_eq!(stats_count, 1);

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn updates_wire_app_update_and_agent_update() {
        let dir = std::env::temp_dir().join(format!("dictator-updates-test-{}", Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let mock = MockPlatformBundle::new();
        let release_json = serde_json::json!({
            "tag_name": format!("v{}", env!("CARGO_PKG_VERSION")),
            "name": "Current Release",
            "body": "Up to date",
            "html_url": "https://github.com/Normahub/dictator-liberated/releases/latest",
            "draft": false,
            "prerelease": false,
            "assets": []
        })
        .to_string();
        mock.network_http
            .canned_responses
            .lock()
            .unwrap()
            .push_back(EphemeralHttpResponse {
                status: 200,
                headers: BTreeMap::new(),
                body: release_json.into_bytes(),
                resolved_remote_ip: None,
            });
        let platform: Arc<dyn PlatformServices> = Arc::new(mock);
        let roots = StorageRoots::resolve(&dir, None);
        let state = AppBackendState::initialize(
            platform,
            roots,
            EventEmitter::with_recording(),
        )
        .await;

        let check = state.check_updates_inner().await.unwrap();
        assert!(check.last_checked_iso.is_some());
        assert!(!check.host_os_label.is_empty());
        assert!(state.install_app_update_inner(None).await.is_err());

        // Provision & start VM so AgentUpdateManager::perform_update can execute
        state.start_provisioning_inner(false).await.unwrap();
        state.start_vm_inner(false).await.unwrap();
        let upd = state.trigger_agent_update_inner().await.unwrap();
        assert_eq!(upd.agent_installed_version.as_deref(), Some("v0.2.0"));

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn full_app_snapshot_hydrates_all_domains_and_has_no_fake_vm_stats() {
        let (state, dir) = make_test_backend().await;

        let snap = state.snapshot_inner().await;
        assert!(!snap.providers.is_empty());
        assert!(snap.providers.iter().any(|p| p.id == "ollama-cloud"));
        assert!(snap.providers.iter().any(|p| p.id == "xai"));
        assert!(snap.providers.iter().any(|p| p.id == "lm-studio"));
        assert!(snap.providers.iter().any(|p| p.id == "omniroute"));
        assert!(snap.oobe.show_on_launch);
        assert!(!snap.oobe.completed);
        assert!(!snap.oobe.skipped);
        assert!(snap.models_config.primary_model.is_empty());
        assert!(snap.vm_stats.processes.is_empty());
        assert_eq!(snap.vm_stats.cpu_load_pct, 0.0);
        assert!(!snap.plugins.vm_plugins.is_empty());

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn oobe_state_persists_across_relaunch() {
        let dir = std::env::temp_dir().join(format!("dictator-liberated-oobe-test-{}", Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let platform: Arc<dyn PlatformServices> = Arc::new(MockPlatformBundle::new());
        let roots = StorageRoots::resolve(&dir, None);

        let state = AppBackendState::initialize(
            Arc::clone(&platform),
            roots.clone(),
            EventEmitter::with_recording(),
        )
        .await;
        assert!(state.snapshot_inner().await.oobe.show_on_launch);

        let skipped = state.skip_oobe_inner().await.unwrap();
        assert!(!skipped.oobe.show_on_launch);
        assert!(skipped.oobe.skipped);

        let state2 = AppBackendState::initialize(
            Arc::clone(&platform),
            roots.clone(),
            EventEmitter::with_recording(),
        )
        .await;
        let snap2 = state2.snapshot_inner().await;
        assert!(!snap2.oobe.show_on_launch);
        assert!(snap2.oobe.skipped);

        let reopened = state2.reopen_oobe_inner().await.unwrap();
        assert!(reopened.oobe.show_on_launch);

        let completed = state2.complete_oobe_inner().await.unwrap();
        assert!(!completed.oobe.show_on_launch);
        assert!(completed.oobe.completed);

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn fetch_provider_models_returns_real_list_and_never_uses_hardcoded_models() {
        use dictator_liberated_platform_common::EphemeralHttpResponse;

        let dir = std::env::temp_dir().join(format!("dictator-liberated-models-test-{}", Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let mock = MockPlatformBundle::new();
        {
            let mut canned = mock.network_http.canned_responses.lock().unwrap();
            let body = br#"{"data":[{"id":"gpt-5.4","owned_by":"openai"},{"id":"o3-mini","owned_by":"openai"}]}"#.to_vec();
            canned.push_back(EphemeralHttpResponse {
                status: 200,
                headers: BTreeMap::new(),
                body: body.clone(),
                resolved_remote_ip: None,
            });
            canned.push_back(EphemeralHttpResponse {
                status: 200,
                headers: BTreeMap::new(),
                body,
                resolved_remote_ip: None,
            });
        }
        let platform: Arc<dyn PlatformServices> = Arc::new(mock);
        let roots = StorageRoots::resolve(&dir, None);
        let state = AppBackendState::initialize(
            Arc::clone(&platform),
            roots,
            EventEmitter::with_recording(),
        )
        .await;

        assert!(state
            .list_models_inner(Some("openai".into()))
            .await
            .is_empty());

        let snap = state
            .connect_api_key_provider_inner("openai".into(), "sk-test-openai-key-123".into(), None)
            .await
            .unwrap();
        assert!(!snap.models_config.available_models.is_empty());
        assert_eq!(snap.models_config.available_models[0].id, "gpt-5.4");
        assert!(snap
            .models_config
            .available_models
            .iter()
            .any(|m| m.id == "o3-mini" && m.supports_reasoning));

        let fetched = state
            .fetch_provider_models_inner(Some("openai".into()), None, None)
            .await
            .unwrap();
        assert_eq!(fetched.models.len(), 2);

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn presence_and_dictation_inputs_accept_camel_case_aliases() {
        let (state, dir) = make_test_backend().await;

        let prefs: PresencePrefsInput = serde_json::from_str(
            r#"{"trayModeOnly":true,"keepRunningInTray":true,"motionPreference":"reduce","themeMode":"light"}"#,
        )
        .unwrap();
        let snap = state.set_presence_prefs_inner(prefs).await.unwrap();
        assert!(snap.presence.tray_only);
        assert!(snap.presence.keep_awake);
        assert!(snap.reduce_motion);
        assert_eq!(snap.motion_preference, "reduce");
        assert_eq!(snap.theme, "light");

        let dict_update: DictationConfigUpdate = serde_json::from_str(
            r#"{"primaryShortcut":{"key":"Space","modifiers":["Ctrl"],"side":"left","isModifierOnly":false},"hudPosition":"bottom","processingStyle":"pulse"}"#,
        )
        .unwrap();
        let dict_snap = state
            .update_dictation_config_inner(dict_update)
            .await
            .unwrap();
        assert!(dict_snap.config.primary_shortcut.ctrl);
        assert_eq!(dict_snap.config.primary_shortcut.display_label, "Ctrl+Space");
        assert_eq!(dict_snap.config.hud_position, HudPosition::Bottom);
        assert_eq!(dict_snap.config.processing_style, ProcessingStyle::Pulse);

        // Regression: malformed duplicate modifiers in both Frontend and Native variants are canonicalized.
        let dup_frontend: FlexibleShortcutBinding = serde_json::from_str(
            r#"{"key":"Ctrl+F9","modifiers":["Ctrl"],"side":"either","isModifierOnly":false}"#,
        )
        .unwrap();
        let norm_frontend = dup_frontend.into_native();
        assert!(norm_frontend.ctrl);
        assert_eq!(norm_frontend.display_label, "Ctrl+F9");

        let dup_native: FlexibleShortcutBinding = serde_json::from_str(
            r#"{"ctrl":true,"ctrl_side":"either","alt":false,"alt_side":"either","shift":false,"shift_side":"either","super_key":false,"super_side":"either","fn_key":false,"key_code":120,"display_label":"Ctrl+Ctrl+F9"}"#,
        )
        .unwrap();
        let norm_native = dup_native.into_native();
        assert!(norm_native.ctrl);
        assert_eq!(norm_native.display_label, "Ctrl+F9");

        let confirm_input: ResolveConfirmationInput =
            serde_json::from_str(r#"{"tokenHex":"abc123","outcome":"allowed","channel":"hostUi"}"#)
                .unwrap();
        assert_eq!(confirm_input.outcome, ConfirmOutcome::ApproveOnce);
        assert_eq!(confirm_input.channel, Some(ConfirmChannel::DesktopAlert));

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn live_guest_console_fails_explicitly_without_connected_socket() {
        let dir = std::env::temp_dir().join(format!("dictator-liberated-guest-test-{}", Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let platform: Arc<dyn PlatformServices> = Arc::new(MockPlatformBundle::new());
        let roots = StorageRoots::resolve(&dir, None);
        let state =
            AppBackendState::initialize_live(platform, roots, EventEmitter::with_recording()).await;

        let err = state
            .exec_vm_console_inner("uname -a".into())
            .await
            .unwrap_err();
        assert!(
            err.contains("Guest console channel not connected") || err.contains("must be Ready"),
            "unexpected error: {err}"
        );

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn adaptive_poll_tick_deduplicates_identical_snapshots_and_slows_when_idle() {
        let (state, dir) = make_test_backend().await;
        state
            .set_window_visibility_inner(true, Some(false))
            .await
            .unwrap();

        // Idle visible window uses slow 10s interval; active QR/provisioning uses fast 1.5s interval
        assert_eq!(
            state.current_poll_interval_ms().await,
            crate::windows::ADAPTIVE_SLOW_POLL_MS
        );
        {
            let mut rt = state.runtime.lock().await;
            rt.poller.plugin_install_active = true;
        }
        assert_eq!(
            state.current_poll_interval_ms().await,
            crate::windows::ADAPTIVE_FAST_POLL_MS
        );
        {
            let mut rt = state.runtime.lock().await;
            rt.poller.plugin_install_active = false;
        }

        // First poll tick records/emits snapshot; second identical tick emits zero snapshot events
        let _ = state.emitter.take_recorded();
        state.run_adaptive_poll_tick(None).await;
        let first_count = state
            .emitter
            .take_recorded()
            .into_iter()
            .filter(|e| e.name == EVENT_SNAPSHOT_UPDATED)
            .count();
        assert_eq!(first_count, 1);

        state.run_adaptive_poll_tick(None).await;
        let second_count = state
            .emitter
            .take_recorded()
            .into_iter()
            .filter(|e| e.name == EVENT_SNAPSHOT_UPDATED)
            .count();
        assert_eq!(second_count, 0);

        // Mutate state and verify next poll emits again
        {
            let mut rt = state.runtime.lock().await;
            rt.theme = "dark".into();
        }
        state.run_adaptive_poll_tick(None).await;
        let third_count = state
            .emitter
            .take_recorded()
            .into_iter()
            .filter(|e| e.name == EVENT_SNAPSHOT_UPDATED)
            .count();
        assert_eq!(third_count, 1);

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn set_presence_prefs_preserves_motion_preference_system_when_reduce_motion_false() {
        let (state, dir) = make_test_backend().await;

        let prefs: PresencePrefsInput =
            serde_json::from_str(r#"{"reduceMotion":false,"motionPreference":"system"}"#).unwrap();
        let snap = state.set_presence_prefs_inner(prefs).await.unwrap();
        assert!(!snap.reduce_motion);
        assert_eq!(snap.motion_preference, "system");

        let hud = state
            .trigger_dictation_test_inner("reset".into(), None)
            .await
            .unwrap();
        assert_eq!(hud.phase, HudPhase::Hidden);

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn start_vm_and_model_update_sync_hermes_boot_config_on_host_proxy() {
        use dictator_liberated_core::proxy::ProxyHttpRequest;

        let (state, dir) = make_test_backend().await;
        let initial_bearer = state.agent_link.bearer_token().await;

        state
            .set_model_config_inner(ModelConfigInput {
                primary_model: Some("anthropic/claude-sonnet-4".into()),
                fast_lane_model: Some("openai/gpt-4o-mini".into()),
                design_model: None,
                auto_speed_routing: None,
                reasoning_effort: None,
                service_tier: None,
                daily_request_limit: None,
                vm_internet: None,
                vm_auto_approve: Some(true),
                background_report_review: None,
                auto_compact_tokens: None,
            })
            .await
            .unwrap();

        state.start_provisioning_inner(false).await.unwrap();
        let _ = state.start_vm_inner(false).await.unwrap();
        let rotated_bearer = state.agent_link.bearer_token().await;
        assert_ne!(rotated_bearer, initial_bearer);

        let cfg = state.shared_proxy_config.read().await.clone();
        let resp = state
            .host_proxy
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
        assert_eq!(resp.status, 200);
        let parsed: HermesBootSyncPayload = serde_json::from_slice(&resp.body).unwrap();
        assert_eq!(parsed.bearer_token, rotated_bearer);
        assert_eq!(parsed.provider, cfg.provider_id);
        assert_eq!(parsed.fast_route, "openai/gpt-4o-mini");
        assert_eq!(parsed.deep_route, "anthropic/claude-sonnet-4");
        assert!(!parsed.manual_approval);

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn update_dictation_config_enables_directly_without_onboarding() {
        let (state, dir) = make_test_backend().await;
        assert!(!state.get_dictation_config_inner().await.config.enabled);
        let updated = state
            .update_dictation_config_inner(DictationConfigUpdate {
                enabled: Some(true),
                ..Default::default()
            })
            .await
            .expect("enabling dictation must not be blocked by onboarding");
        assert!(updated.config.enabled);

        let patch: DictationConfigUpdate = serde_json::from_str(
            r#"{
                "inputDeviceId": "alsa_input.usb-mic",
                "micWarmMode": "warm",
                "tapOrHoldEnabled": true,
                "cancelKey": "Escape",
                "hudSnapPosition": "top-right"
            }"#,
        )
        .unwrap();
        let patched = state.update_dictation_config_inner(patch).await.unwrap();
        assert_eq!(
            patched.config.preferred_mic_uid.as_deref(),
            Some("alsa_input.usb-mic")
        );
        assert!(!patched.config.release_mic_when_idle);
        assert!(patched.config.tap_or_hold_in_tap_mode);
        assert_eq!(patched.config.cancel_shortcut.display_label, "Escape");
        assert_eq!(patched.config.hud_snap_position, HudSnapPosition::TopRight);

        let reset_mic: DictationConfigUpdate =
            serde_json::from_str(r#"{"inputDeviceId": "auto-builtin", "micWarmMode": "cold"}"#)
                .unwrap();
        let reset = state
            .update_dictation_config_inner(reset_mic)
            .await
            .unwrap();
        assert_eq!(reset.config.preferred_mic_uid, None);
        assert!(reset.config.release_mic_when_idle);
        assert_eq!(
            reset.config.voice_shortcut_target,
            VoiceShortcutTarget::SendToChat
        );

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn voice_shortcut_target_defaults_to_chat_and_routes_global_dictation() {
        let (state, dir) = make_test_backend().await;
        assert_eq!(
            state
                .get_dictation_config_inner()
                .await
                .config
                .voice_shortcut_target,
            VoiceShortcutTarget::SendToChat
        );

        state.vm_mgr.set_phase(VmPhase::Ready).await;
        state
            .connect_api_key_provider_inner(
                "openrouter".into(),
                "sk-or-test-key-123456".into(),
                None,
            )
            .await
            .unwrap();
        state
            .set_model_config_inner(ModelConfigInput {
                primary_model: Some("anthropic/claude-sonnet-4".into()),
                ..Default::default()
            })
            .await
            .unwrap();

        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        state
            .hermes_bridge
            .set_gateway_endpoint_override(Some(addr.to_string()))
            .await;
        let server_task = tokio::spawn(async move {
            let (mut sock, _) = listener.accept().await.unwrap();
            let mut tmp = [0_u8; 4096];
            let _ = sock.read(&mut tmp).await;
            let resp =
                "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nConnection: close\r\n\r\n\
                data: {\"id\":\"voice_1\",\"choices\":[{\"delta\":{\"content\":\"Done\"}}]}\n\n\
                data: [DONE]\n\n";
            sock.write_all(resp.as_bytes()).await.unwrap();
            let _ = sock.shutdown().await;
        });

        // Global shortcut stop (`effective_insert == None`) with default `SendToChat`
        // dispatches directly to Hermes Chat (creating/using the active/latest conversation).
        let status = state
            .route_dictation_transcript(
                None,
                "Check today's reminders",
                None,
                VoiceShortcutTarget::SendToChat,
                false,
                true,
                "Transcribed via local Whisper".into(),
            )
            .await;
        assert!(
            status.starts_with("Sent to "),
            "expected Sent to <Title> status, got: {status}"
        );
        let convs = state.hermes_list_conversations_inner().await;
        assert!(
            !convs.is_empty(),
            "expected Hermes conversation created/used by global voice dispatch"
        );
        let _ = server_task.await;

        // When `effective_insert == Some(false)` (practice sandbox / chat composer mic),
        // do NOT dispatch another background turn or insert into OS field.
        let count_before = state.hermes_list_conversations_inner().await.len();
        let composer_status = state
            .route_dictation_transcript(
                None,
                "Practice sentence",
                Some(false),
                VoiceShortcutTarget::SendToChat,
                false,
                true,
                "Transcribed via local Whisper".into(),
            )
            .await;
        assert_eq!(composer_status, "Transcribed via local Whisper");
        assert_eq!(
            state.hermes_list_conversations_inner().await.len(),
            count_before
        );

        // Switching to `TypeIntoField` ("insert") routes global dictation into OS insertion.
        let insert_patch: DictationConfigUpdate =
            serde_json::from_str(r#"{"voiceShortcutTarget": "insert"}"#).unwrap();
        let updated = state
            .update_dictation_config_inner(insert_patch)
            .await
            .unwrap();
        assert_eq!(
            updated.config.voice_shortcut_target,
            VoiceShortcutTarget::TypeIntoField
        );

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn default_ui_theme_is_system_when_unset() {
        let (state, dir) = make_test_backend().await;
        let snap = state.snapshot_inner().await;
        assert_eq!(snap.theme, "system");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn mic_monitor_and_live_dictation_emit_mic_level_and_stop_cleanly() {
        let (state, dir) = make_test_backend().await;
        let devices = state.list_audio_devices_inner().await.unwrap();
        assert!(!devices.is_empty());

        state.start_mic_monitor_inner(None).await.unwrap();
        tokio::time::sleep(Duration::from_millis(80)).await;
        state.stop_mic_monitor_inner().await.unwrap();

        let snap = state
            .start_live_dictation_inner(None, None, Some(false))
            .await
            .unwrap();
        assert_eq!(snap.dictation.hud.phase, HudPhase::Listening);
        tokio::time::sleep(Duration::from_millis(80)).await;
        let res = state
            .stop_live_dictation_inner(None, Some(false))
            .await
            .unwrap();
        assert!(!res.ok);
        assert!(!res.status_message.trim().is_empty());

        let recorded = state.emitter.take_recorded();
        assert!(
            recorded.iter().any(|e| e.name == "dictator-liberated://mic-level"),
            "expected universal dictator-liberated://mic-level events during capture"
        );
        assert!(
            recorded.iter().any(|e| e.name == EVENT_DICTATION_HUD_STATE),
            "expected dictation://hud-state events"
        );

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn split_live_transcript_progresses_smoothly_from_volatile_to_committed() {
        // First single word starts as volatile
        assert_eq!(
            split_live_transcript("", "Привет"),
            (String::new(), "Привет".to_string())
        );

        // Growing sentence locks prefix as committed and keeps tail volatile
        let (c1, v1) = split_live_transcript("Привет", "Привет Антон как дела");
        assert_eq!(c1, "Привет");
        assert_eq!(v1, "Антон как дела");

        // Next chunk advances committed words cleanly
        let (c2, v2) =
            split_live_transcript("Привет Антон как дела", "Привет Антон как дела сегодня вечером");
        assert_eq!(c2, "Привет Антон как дела");
        assert_eq!(v2, "сегодня вечером");

        // Stabilized pause promotes everything into committed
        let (c3, v3) = split_live_transcript(
            "Привет Антон как дела сегодня вечером",
            "Привет Антон как дела сегодня вечером",
        );
        assert_eq!(c3, "Привет Антон как дела сегодня вечером");
        assert_eq!(v3, "");
    }

    #[test]
    fn normalize_stt_language_code_handles_russian_and_bcp47_locales() {
        assert_eq!(normalize_stt_language_code(Some("ru-RU")), Some("ru".into()));
        assert_eq!(normalize_stt_language_code(Some("ru")), Some("ru".into()));
        assert_eq!(normalize_stt_language_code(Some("en_US")), Some("en".into()));
        assert_eq!(normalize_stt_language_code(Some("uk-UA")), Some("uk".into()));
        assert_eq!(normalize_stt_language_code(Some("auto")), None);
        assert_eq!(normalize_stt_language_code(Some("")), None);
        assert_eq!(normalize_stt_language_code(None), None);
    }

    #[tokio::test]
    async fn update_dictation_config_persists_whisper_model_and_language_packs() {
        let (state, dir) = make_test_backend().await;
        let updated = state
            .update_dictation_config_inner(DictationConfigUpdate {
                locale: Some("ru-RU".into()),
                whisper_model: Some("small".into()),
                extra_whisper_languages: Some(vec!["ru-RU".into(), "en-US".into(), "uk-UA".into()]),
                ..Default::default()
            })
            .await
            .unwrap();
        assert_eq!(updated.config.locale.as_deref(), Some("ru-RU"));
        assert_eq!(updated.config.whisper_model, "small");
        assert_eq!(
            updated.config.extra_whisper_languages,
            vec!["ru".to_string(), "en".to_string(), "uk".to_string()]
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn sanitize_executable_path_strips_linux_deleted_suffix() {
        let dir = std::env::temp_dir().join(format!(
            "dictator-exe-sanitize-{}",
            std::process::id()
        ));
        let _ = std::fs::create_dir_all(&dir);
        let live_bin = dir.join("dictator-liberated-desktop");
        std::fs::write(&live_bin, b"bin").unwrap();

        let deleted_path = PathBuf::from(format!("{} (deleted)", live_bin.display()));
        assert_eq!(AppBackendState::sanitize_executable_path(deleted_path), live_bin);

        let missing_deleted = PathBuf::from("/nonexistent/dictator-liberated-desktop (deleted)");
        assert_eq!(
            AppBackendState::sanitize_executable_path(missing_deleted),
            PathBuf::from("dictator-liberated-desktop")
        );

        let untouched = PathBuf::from("/usr/bin/dictator-liberated-desktop");
        assert_eq!(
            AppBackendState::sanitize_executable_path(untouched.clone()),
            untouched
        );

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn update_dictation_config_whisper_model_preserves_active_hud_phase() {
        let (state, dir) = make_test_backend().await;
        {
            let mut rt = state.runtime.lock().await;
            rt.hud_sm.start_listening(Utc::now());
            assert_eq!(rt.hud_sm.snapshot().phase, HudPhase::Listening);
        }

        let updated = state
            .update_dictation_config_inner(DictationConfigUpdate {
                whisper_model: Some("medium".into()),
                ..Default::default()
            })
            .await
            .unwrap();
        assert_eq!(updated.config.whisper_model, "medium");

        let phase = state.runtime.lock().await.hud_sm.snapshot().phase;
        assert_eq!(
            phase,
            HudPhase::Listening,
            "changing whisper_model must not reset an active VoiceHUD session"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn provisioning_and_start_vm_preserve_concurrent_oobe_completion() {
        let (state, dir) = make_test_backend().await;

        // Complete OOBE and verify it stays completed across provisioning & VM start
        let completed = state.complete_oobe_inner().await.unwrap();
        assert!(!completed.oobe.show_on_launch);
        assert!(completed.oobe.completed);

        let prov_snap = state.start_provisioning_inner(false).await.unwrap();
        assert!(
            !prov_snap.oobe.show_on_launch && prov_snap.oobe.completed,
            "start_provisioning_inner must never reset oobe_completed"
        );
        assert!(
            !prov_snap.vm_console_lines.is_empty(),
            "provisioning must emit stage log lines"
        );

        let start_snap = state.start_vm_inner(false).await.unwrap();
        assert!(
            !start_snap.oobe.show_on_launch && start_snap.oobe.completed,
            "start_vm_inner must never reset oobe_completed"
        );

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn oobe_unconfigured_provider_does_not_persist_fetch_error_and_reopen_clears_stale_error()
    {
        let (state, dir) = make_test_backend().await;

        let err = state
            .fetch_provider_models_inner(Some("openrouter".into()), None, None)
            .await
            .unwrap_err();
        assert!(err.contains("no active AI provider credential configured"));

        let snap_after_fetch = state.snapshot_inner().await;
        assert_eq!(
            snap_after_fetch.models_config.models_fetch_error, None,
            "unconfigured OOBE state must not persist missing credential warning into snapshot"
        );

        // Even if a stale error was present, reopening OOBE clears it when no provider is connected.
        state.runtime.lock().await.models_fetch_error = Some("stale provider warning".into());
        let snap_after_reopen = state.reopen_oobe_inner().await.unwrap();
        assert_eq!(snap_after_reopen.models_config.models_fetch_error, None);

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn custom_endpoint_in_place_edit_preserves_key_and_rotates_on_new_key() {
        let (state, dir) = make_test_backend().await;

        let created = state
            .connect_custom_endpoint_inner(CustomEndpointInput {
                id: Some("custom-demo".into()),
                name: Some("Demo Endpoint".into()),
                base_url: "https://api.example.com/v1".into(),
                dialect: Some(ApiDialect::ChatCompletions),
                model: Some("demo-model-1".into()),
                api_key: Some("sk-initial-custom-secret-key".into()),
            })
            .await
            .unwrap();
        let p1 = created
            .providers
            .iter()
            .find(|p| p.id == "custom-demo")
            .expect("custom provider must exist");
        assert!(p1.has_key);
        assert_eq!(p1.model.as_deref(), Some("demo-model-1"));
        let stored_1 = state
            .platform
            .secret_vault()
            .get(PROVIDER_SECRET_SERVICE, "custom-demo.api_key")
            .await
            .unwrap()
            .unwrap();
        assert_eq!(stored_1.as_str(), "sk-initial-custom-secret-key");

        // Edit base_url with blank api_key and omitted model: existing secret and model must be preserved.
        let edited = state
            .connect_custom_endpoint_inner(CustomEndpointInput {
                id: Some("custom-demo".into()),
                name: Some("Demo Endpoint Updated".into()),
                base_url: "https://api2.example.com/v1".into(),
                dialect: Some(ApiDialect::Responses),
                model: None,
                api_key: Some("   ".into()),
            })
            .await
            .unwrap();
        let p2 = edited
            .providers
            .iter()
            .find(|p| p.id == "custom-demo")
            .unwrap();
        assert!(p2.has_key);
        assert_eq!(p2.dialect, ApiDialect::Responses);
        assert_eq!(p2.base_url, "https://api2.example.com/v1");
        assert_eq!(p2.model.as_deref(), Some("demo-model-1"));
        assert_eq!(edited.active_model, "demo-model-1");
        let stored_2 = state
            .platform
            .secret_vault()
            .get(PROVIDER_SECRET_SERVICE, "custom-demo.api_key")
            .await
            .unwrap()
            .unwrap();
        assert_eq!(stored_2.as_str(), "sk-initial-custom-secret-key");

        // Rotate key when non-empty api_key supplied.
        let rotated = state
            .connect_custom_endpoint_inner(CustomEndpointInput {
                id: Some("custom-demo".into()),
                name: None,
                base_url: "https://api2.example.com/v1".into(),
                dialect: None,
                model: Some("demo-model-2".into()),
                api_key: Some("sk-rotated-custom-secret-key".into()),
            })
            .await
            .unwrap();
        let p3 = rotated
            .providers
            .iter()
            .find(|p| p.id == "custom-demo")
            .unwrap();
        assert!(p3.has_key);
        assert_eq!(p3.dialect, ApiDialect::Responses);
        assert_eq!(p3.display_name, "Demo Endpoint Updated");
        assert_eq!(p3.model.as_deref(), Some("demo-model-2"));
        let stored_3 = state
            .platform
            .secret_vault()
            .get(PROVIDER_SECRET_SERVICE, "custom-demo.api_key")
            .await
            .unwrap()
            .unwrap();
        assert_eq!(stored_3.as_str(), "sk-rotated-custom-secret-key");

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn workspace_setup_pause_and_resume_preserves_clean_state_and_completes() {
        let (state, dir) = make_test_backend().await;

        let paused_snap = state.pause_workspace_setup_inner().await.unwrap();
        assert!(paused_snap.workspace_setup_paused);
        assert_ne!(paused_snap.vm_phase, VmPhase::Failed);
        assert_eq!(
            paused_snap.provisioning.as_ref().map(|p| p.paused),
            Some(true)
        );

        // Provisioning while paused returns cleanly without failing or corrupting phase.
        let still_paused = state.start_provisioning_inner(false).await.unwrap();
        assert!(still_paused.workspace_setup_paused);
        assert_ne!(still_paused.vm_phase, VmPhase::Failed);

        let resumed = state.resume_workspace_setup_inner().await.unwrap();
        assert!(!resumed.workspace_setup_paused);
        assert_ne!(
            resumed.provisioning.as_ref().map(|p| p.paused),
            Some(true)
        );

        let finished = state.start_provisioning_inner(false).await.unwrap();
        assert!(!finished.workspace_setup_paused);
        assert_eq!(finished.vm_phase, VmPhase::Stopped);

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn vm_tty_exec_runs_strictly_as_dictator_liberated_persists_cwd_and_scrubs_secrets() {
        let (state, dir) = make_test_backend().await;

        // Before VM is Ready, returns a descriptive error without crashing.
        let not_ready = state
            .vm_tty_exec_inner("whoami".into(), None)
            .await
            .unwrap_err();
        assert!(not_ready.contains("VM must be Ready"));

        state.start_provisioning_inner(false).await.unwrap();
        state.start_vm_inner(false).await.unwrap();

        // Register a secret in vault + scrubber so we verify TTY output scrubbing.
        state
            .platform
            .secret_vault()
            .set(PROVIDER_SECRET_SERVICE, "openrouter.api_key", "sk-tty-secret-999999")
            .await
            .unwrap();
        state.refresh_journal_scrubber().await;

        let mock_exec = match state.guest_executor.as_ref() {
            GuestControlExecutor::Mock(m) => m,
            GuestControlExecutor::Live(_) => panic!("expected mock executor"),
        };
        *mock_exec.next_exec_override.lock().unwrap() = Some(GuestExecOutput {
            stdout: "initial-home".into(),
            stderr: String::new(),
            exit_code: 0,
        });

        let res1 = state.vm_tty_exec_inner("pwd".into(), None).await.unwrap();
        assert_eq!(res1.user, "dictator-liberated");
        assert_eq!(res1.cwd, "/home/dictator-liberated");
        assert_eq!(res1.exit_code, 0);

        let recorded = mock_exec.recorded_commands.lock().unwrap().clone();
        assert_eq!(recorded.len(), 1);
        assert!(recorded[0].contains("runuser -u dictator-liberated -- env HOME=/home/dictator-liberated USER=dictator-liberated LOGNAME=dictator-liberated /bin/bash -lc"));
        assert!(recorded[0].contains("su -s /bin/bash dictator-liberated -c"));
        assert!(!recorded[0].contains("sudo "));

        // Verify sentinel cwd extraction, secret scrubbing, and cwd persistence.
        let wrapper_script = AppBackendState::wrap_vm_tty_command(
            "cd /opt/dictator-liberated\\",
            "/home/dictator-liberated",
            "__DICTATOR_LIBERATED_TTY_CWD_TEST__",
        );
        assert!(wrapper_script.contains("eval ") && wrapper_script.contains("cd /opt/dictator-liberated\\"));
        assert!(wrapper_script.contains("__st=$?"));
        *mock_exec.next_exec_override.lock().unwrap() = Some(GuestExecOutput {
            stdout: "changed sk-tty-secret-999999\n\n".into(),
            stderr: "err sk-tty-secret-999999".into(),
            exit_code: 0,
        });
        let res2 = state
            .vm_tty_exec_inner("echo test".into(), Some("/opt/dictator-liberated".into()))
            .await
            .unwrap();
        assert!(!res2.stdout.contains("sk-tty-secret-999999"));
        assert!(!res2.stderr.contains("sk-tty-secret-999999"));
        assert_eq!(res2.cwd, "/opt/dictator-liberated");

        let (parsed_out, parsed_cwd) = AppBackendState::parse_vm_tty_output(
            "ok line\n\n__DICTATOR_LIBERATED_TTY_CWD_ABC__:/opt/dictator-liberated/workspace\n",
            "__DICTATOR_LIBERATED_TTY_CWD_ABC__",
        );
        assert_eq!(parsed_out, "ok line\n");
        assert_eq!(parsed_cwd.as_deref(), Some("/opt/dictator-liberated/workspace"));

        // Reset restores /home/dictator-liberated.
        let reset = state.vm_tty_reset_inner().await.unwrap();
        assert_eq!(reset.cwd, "/home/dictator-liberated");
        assert_eq!(reset.user, "dictator-liberated");

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn vm_tty_exec_persists_env_across_calls_and_clears_on_reset() {
        let (state, dir) = make_test_backend().await;
        state.start_provisioning_inner(false).await.unwrap();
        state.start_vm_inner(false).await.unwrap();

        let _mock_exec = match state.guest_executor.as_ref() {
            GuestControlExecutor::Mock(m) => m,
            GuestControlExecutor::Live(_) => panic!("expected mock executor"),
        };

        #[cfg(unix)]
        {
            let mock_exec = _mock_exec;
            let test_home = dir.join("mock_dictator_liberated_home");
            std::fs::create_dir_all(&test_home).unwrap();
            let home_clone = test_home.clone();
            *mock_exec.exec_handler.lock().unwrap() = Some(Arc::new(move |wrapped_cmd: &str| {
                // Extract inner bash command from `su -s /bin/bash dictator-liberated -c '<dictator_liberated_cmd>'` or `runuser ... /bin/bash -lc '<inner>'`.
                let marker = "env HOME=/home/dictator-liberated USER=dictator-liberated LOGNAME=dictator-liberated /bin/bash -lc ";
                let after_marker = wrapped_cmd
                    .split(marker)
                    .nth(1)
                    .expect("expected dictator-liberated bash -lc marker");
                let quoted_inner = after_marker
                    .split("; else")
                    .next()
                    .unwrap_or(after_marker)
                    .trim();
                let eval_script = format!("_inner={quoted_inner}; /bin/bash -lc \"$_inner\"");
                let out = std::process::Command::new("/bin/bash")
                    .arg("-c")
                    .arg(&eval_script)
                    .env_clear()
                    .env("HOME", &home_clone)
                    .env("USER", "dictator-liberated")
                    .env("LOGNAME", "dictator-liberated")
                    .env("PATH", "/usr/local/bin:/usr/bin:/bin")
                    .output()
                    .expect("bash execution failed");
                GuestExecOutput {
                    stdout: String::from_utf8_lossy(&out.stdout).to_string(),
                    stderr: String::from_utf8_lossy(&out.stderr).to_string(),
                    exit_code: out.status.code().unwrap_or(1),
                }
            }));

            let r1 = state
                .vm_tty_exec_inner("export DICTATOR_LIBERATED_PROBE_VAR=persisted_123".into(), None)
                .await
                .unwrap();
            assert_eq!(r1.user, "dictator-liberated");
            assert_eq!(r1.exit_code, 0);

            let r2 = state
                .vm_tty_exec_inner("printf '%s' \"$DICTATOR_LIBERATED_PROBE_VAR\"".into(), None)
                .await
                .unwrap();
            assert_eq!(r2.user, "dictator-liberated");
            assert_eq!(r2.stdout, "persisted_123");

            let recorded = mock_exec.recorded_commands.lock().unwrap().clone();
            assert_eq!(recorded.len(), 2);
            for cmd in &recorded {
                assert!(cmd.contains("runuser -u dictator-liberated -- env HOME=/home/dictator-liberated USER=dictator-liberated LOGNAME=dictator-liberated /bin/bash -lc"));
                assert!(cmd.contains("su -s /bin/bash dictator-liberated -c"));
                assert!(!cmd.contains("sudo "));
            }
            assert_eq!(
                state
                    .runtime
                    .lock()
                    .await
                    .vm_tty_env
                    .get("DICTATOR_LIBERATED_PROBE_VAR")
                    .map(String::as_str),
                Some("persisted_123")
            );
            assert!(recorded[1].contains("export DICTATOR_LIBERATED_PROBE_VAR="));
            assert!(recorded[1].contains("persisted_123"));

            let reset = state.vm_tty_reset_inner().await.unwrap();
            assert_eq!(reset.cwd, "/home/dictator-liberated");
            assert!(state.runtime.lock().await.vm_tty_env.is_empty());

            let r3 = state
                .vm_tty_exec_inner("printf '%s' \"${DICTATOR_LIBERATED_PROBE_VAR:-cleared}\"".into(), None)
                .await
                .unwrap();
            assert_eq!(r3.stdout, "cleared");
        }

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn live_guest_control_start_poll_kill_bg_never_deadlocks_maint_lock() {
        use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
        use tokio::net::UnixListener;

        let dir = std::env::temp_dir().join(format!("sen-bg-{}", Uuid::new_v4().simple()));
        std::fs::create_dir_all(&dir).unwrap();
        let roots = StorageRoots::resolve(&dir, None);
        tokio::fs::create_dir_all(&roots.vm_dir()).await.unwrap();
        let sock_path = roots.vm_dir().join("maint.sock");
        let listener = UnixListener::bind(&sock_path).unwrap();

        let killed = Arc::new(AtomicBool::new(false));
        let killed_srv = Arc::clone(&killed);
        let server = tokio::spawn(async move {
            loop {
                let Ok((stream, _)) = listener.accept().await else {
                    break;
                };
                let (r, mut w) = stream.into_split();
                let mut lines = BufReader::new(r).lines();
                if let Ok(Some(line)) = lines.next_line().await {
                    let req: serde_json::Value = serde_json::from_str(&line).unwrap();
                    let op = req["op"].as_str().unwrap_or("");
                    let resp = match op {
                        "start_bg" => serde_json::json!({
                            "ok": true,
                            "job_id": req["job_id"],
                            "pid": 42424
                        }),
                        "poll_bg" => serde_json::json!({
                            "ok": true,
                            "running": !killed_srv.load(Ordering::SeqCst),
                            "exit_code": if killed_srv.load(Ordering::SeqCst) { serde_json::json!(143) } else { serde_json::Value::Null },
                            "stdout": "installing...",
                            "stderr": ""
                        }),
                        "kill_bg" => {
                            killed_srv.store(true, Ordering::SeqCst);
                            serde_json::json!({ "ok": true })
                        }
                        "kill" => serde_json::json!({ "ok": true }),
                        "exec" => serde_json::json!({
                            "ok": true,
                            "stdout": "pkill done",
                            "stderr": "",
                            "exit_code": 0
                        }),
                        _ => serde_json::json!({ "ok": false, "error": "unsupported op" }),
                    };
                    let mut out = serde_json::to_vec(&resp).unwrap();
                    out.push(b'\n');
                    let _ = w.write_all(&out).await;
                    let _ = w.flush().await;
                }
            }
        });

        let exec = GuestControlExecutor::Live(LiveGuestControlExecutor::new());
        let job = exec.start_bg(&roots, "sleep 600").await.unwrap();
        let poll1 = exec.poll_bg(&roots, &job).await.unwrap();
        assert!(poll1.running);

        // Concurrent exec_console completes immediately without blocking on a 600s lock.
        let pkill = tokio::time::timeout(
            Duration::from_secs(2),
            exec.exec_console(&roots, "pkill -f install_whisper.sh || true"),
        )
        .await
        .expect("exec_console must not deadlock on maint_lock")
        .unwrap();
        assert_eq!(pkill.exit_code, 0);

        exec.kill_bg(&roots, &job).await.unwrap();
        assert!(killed.load(Ordering::SeqCst));
        let poll2 = exec.poll_bg(&roots, &job).await.unwrap();
        assert!(!poll2.running);

        server.abort();
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn live_guest_control_exec_rejects_missing_exit_code_skips_stale_pong_and_pings() {
        use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
        use tokio::net::UnixListener;

        let dir = std::env::temp_dir().join(format!("sen-exec-guard-{}", Uuid::new_v4().simple()));
        std::fs::create_dir_all(&dir).unwrap();
        let roots = StorageRoots::resolve(&dir, None);
        tokio::fs::create_dir_all(&roots.vm_dir()).await.unwrap();
        let sock_path = roots.vm_dir().join("maint.sock");
        let listener = UnixListener::bind(&sock_path).unwrap();

        let step = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let step_srv = Arc::clone(&step);
        let server = tokio::spawn(async move {
            loop {
                let Ok((stream, _)) = listener.accept().await else {
                    break;
                };
                let cur = step_srv.fetch_add(1, Ordering::SeqCst);
                let (r, mut w) = stream.into_split();
                let mut lines = BufReader::new(r).lines();
                if let Ok(Some(_line)) = lines.next_line().await {
                    let payload = match cur {
                        // 0: bad json error without exit_code
                        0 => "{\"ok\":false,\"error\":\"bad json: truncated\"}\n".to_string(),
                        // 1: stale pong followed by real exec response
                        1 => "{\"ok\":true,\"pong\":true}\n{\"ok\":true,\"stdout\":\"real-output\",\"stderr\":\"\",\"exit_code\":0}\n".to_string(),
                        // 2: ping succeeds
                        2 => "{\"ok\":true,\"pong\":true}\n".to_string(),
                        // 3: ping returns error and closes
                        _ => "{\"ok\":false,\"error\":\"bad json\"}\n".to_string(),
                    };
                    let _ = w.write_all(payload.as_bytes()).await;
                    let _ = w.flush().await;
                }
            }
        });

        let exec = GuestControlExecutor::Live(LiveGuestControlExecutor::new());

        // 1. Missing exit_code / bad json must error, never default to exit_code 0.
        let err = exec
            .exec_console_with_timeout(&roots, "echo hi", Duration::from_secs(2))
            .await
            .unwrap_err();
        assert!(err.contains("bad json"), "unexpected error: {err}");

        // 2. Stale queued pong line is skipped before real exec response.
        let ok = exec
            .exec_console_with_timeout(&roots, "echo real-output", Duration::from_secs(2))
            .await
            .unwrap();
        assert_eq!(ok.exit_code, 0);
        assert_eq!(ok.stdout, "real-output");

        // 3. Ping returns true on pong and false on protocol error.
        assert!(exec.ping(&roots).await);
        assert!(!exec.ping(&roots).await);

        server.abort();
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn shared_folders_add_toggle_remove_and_validate_system_paths() {
        let (state, dir) = make_test_backend().await;
        let inside_vault = dir.join("inside_vault");
        std::fs::create_dir_all(&inside_vault).unwrap();
        let proj_root = std::env::temp_dir().join(format!("dictator-liberated-shared-proj-{}", Uuid::new_v4()));
        let project_dir = proj_root.join("my_project");
        std::fs::create_dir_all(&project_dir).unwrap();

        // System root and Dictator vault directory must be rejected
        assert!(state
            .add_vm_shared_folder_inner("/".to_string(), None, false)
            .await
            .is_err());
        assert!(state
            .add_vm_shared_folder_inner(inside_vault.display().to_string(), None, false)
            .await
            .is_err());

        // Adding valid directory succeeds and sets guest_path
        let snap = state
            .add_vm_shared_folder_inner(project_dir.display().to_string(), None, false)
            .await
            .unwrap();
        assert_eq!(snap.vm_resources.shared_folders.len(), 1);
        let folder = &snap.vm_resources.shared_folders[0];
        assert_eq!(folder.name, "my_project");
        assert_eq!(folder.guest_path, "/home/dictator-liberated/shared/my_project");
        assert!(!folder.read_only);

        // Duplicate host path is rejected
        assert!(state
            .add_vm_shared_folder_inner(project_dir.display().to_string(), None, true)
            .await
            .is_err());

        // Toggle read-only mode
        let folder_id = folder.id.clone();
        let snap2 = state
            .update_vm_shared_folder_inner(folder_id.clone(), true)
            .await
            .unwrap();
        assert!(snap2.vm_resources.shared_folders[0].read_only);

        // Remove folder
        let snap3 = state
            .remove_vm_shared_folder_inner(folder_id)
            .await
            .unwrap();
        assert!(snap3.vm_resources.shared_folders.is_empty());

        let _ = std::fs::remove_dir_all(&proj_root);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn auto_start_vm_preference_persists_and_defaults_true() {
        let (state, dir) = make_test_backend().await;
        let initial = state.snapshot_inner().await;
        assert!(initial.presence.auto_start_vm);

        let updated = state
            .set_presence_prefs_inner(PresencePrefsInput {
                auto_start_vm: Some(false),
                ..Default::default()
            })
            .await
            .unwrap();
        assert!(!updated.presence.auto_start_vm);

        let re_enabled = state
            .set_presence_prefs_inner(PresencePrefsInput {
                auto_start_vm: Some(true),
                ..Default::default()
            })
            .await
            .unwrap();
        assert!(re_enabled.presence.auto_start_vm);

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn model_config_reasoning_effort_and_auto_compact_persist_cleanly() {
        let (state, dir) = make_test_backend().await;

        for (raw_json, expected) in [
            (r#"{"reasoningEffort":"none"}"#, ReasoningEffort::None),
            (r#"{"reasoningEffort":"low"}"#, ReasoningEffort::Low),
            (r#"{"reasoningEffort":"medium"}"#, ReasoningEffort::Medium),
            (r#"{"reasoningEffort":"high"}"#, ReasoningEffort::High),
            (r#"{"reasoningEffort":"extra-high"}"#, ReasoningEffort::ExtraHigh),
            (r#"{"reasoningEffort":"xhigh"}"#, ReasoningEffort::ExtraHigh),
            (r#"{"reasoningEffort":"max"}"#, ReasoningEffort::Max),
        ] {
            let input: ModelConfigInput = serde_json::from_str(raw_json).unwrap();
            let snap = state.set_model_config_inner(input).await.unwrap();
            assert_eq!(snap.models_config.reasoning_effort, Some(expected));
        }

        let input_ac: ModelConfigInput =
            serde_json::from_str(r#"{"autoCompactTokens":64000}"#).unwrap();
        let snap_ac = state.set_model_config_inner(input_ac).await.unwrap();
        assert_eq!(snap_ac.models_config.auto_compact_tokens, 64_000);

        let input_off: ModelConfigInput =
            serde_json::from_str(r#"{"autoCompactTokens":0}"#).unwrap();
        let snap_off = state.set_model_config_inner(input_off).await.unwrap();
        assert_eq!(snap_off.models_config.auto_compact_tokens, 0);

        let input_bad: ModelConfigInput =
            serde_json::from_str(r#"{"autoCompactTokens":500}"#).unwrap();
        assert!(state.set_model_config_inner(input_bad).await.is_err());

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn normahub_is_first_provider_and_chatgpt_removed_from_defaults() {
        let (state, dir) = make_test_backend().await;
        let snap = state.emit_snapshot(None).await;
        assert!(!snap.providers.is_empty());
        assert_eq!(snap.providers[0].id, "normahub");
        assert_eq!(snap.providers[0].display_name, "Norma");
        assert_eq!(snap.providers[0].base_url, "https://api.normahub.cc/v1");
        assert!(
            !snap.providers.iter().any(|p| p.id == "chatgpt"),
            "ChatGPT OAuth provider must not be present in defaults"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn normahub_switches_base_url_between_v1_and_root_for_openai_vs_claude_models() {
        let (state, dir) = make_test_backend().await;
        let _ = state
            .connect_api_key_provider_inner(
                "normahub".into(),
                "nr_hub_test_manual_key_123456".into(),
                None,
            )
            .await
            .unwrap();

        let snap_openai = state
            .set_model_config_inner(ModelConfigInput {
                primary_model: Some("gpt-5".into()),
                ..Default::default()
            })
            .await
            .unwrap();
        let nh_openai = snap_openai
            .providers
            .iter()
            .find(|p| p.id == "normahub")
            .unwrap();
        assert_eq!(nh_openai.base_url, "https://api.normahub.cc/v1");
        assert_eq!(
            state.runtime.lock().await.config.llm_base_url,
            "https://api.normahub.cc/v1"
        );

        let snap_claude = state
            .set_model_config_inner(ModelConfigInput {
                primary_model: Some("claude-sonnet-4-5".into()),
                ..Default::default()
            })
            .await
            .unwrap();
        let nh_claude = snap_claude
            .providers
            .iter()
            .find(|p| p.id == "normahub")
            .unwrap();
        assert_eq!(nh_claude.base_url, "https://api.normahub.cc");
        assert_eq!(
            state.runtime.lock().await.config.llm_base_url,
            "https://api.normahub.cc"
        );

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn start_normahub_oauth_returns_rfc7636_authorize_url_and_cancels_cleanly() {
        let (state, dir) = make_test_backend().await;
        let res = state.start_normahub_oauth_inner().await.unwrap();
        assert_eq!(res.provider_id, "normahub");
        assert!(res.pending);
        assert!(res.auth_url.starts_with("https://normahub.cc/oauth/authorize?"));
        assert!(res.auth_url.contains("client_id=dictator-liberated-desktop"));
        assert!(res.auth_url.contains("code_challenge_method=S256"));
        assert!(res
            .auth_url
            .contains("scope=responses%3Acreate%20chat%3Acreate%20messages%3Acreate"));

        let snap_cancelled = state.cancel_oauth_inner().await.unwrap();
        assert!(!snap_cancelled.models_config.oauth_pending);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn desktop_settings_persist_atomically_and_sync_minimize_and_autostart() {
        let (state, dir) = make_test_backend().await;
        assert!(state.should_minimize_to_tray_sync());

        let input: DesktopSettingsInput = serde_json::from_str(
            r#"{
                "hudOverlayEnabled": false,
                "confirmOverlayEnabled": true,
                "replyToastEnabled": false,
                "trayPopoverEnabled": false,
                "overlayTransparency": "solid",
                "overlaysAlwaysOnTop": false,
                "graphicsAcceleration": "compatibility",
                "minimizeToTray": false,
                "launchAtLogin": true
            }"#,
        )
        .unwrap();
        let snap = state.set_desktop_settings_inner(None, input).await.unwrap();
        assert!(!snap.desktop_settings.hud_overlay_enabled);
        assert!(snap.desktop_settings.confirm_overlay_enabled);
        assert!(!snap.desktop_settings.reply_toast_enabled);
        assert!(!snap.desktop_settings.tray_popover_enabled);
        assert_eq!(
            snap.desktop_settings.overlay_transparency,
            OverlayTransparencyMode::Solid
        );
        assert!(!snap.desktop_settings.overlays_always_on_top);
        assert_eq!(
            snap.desktop_settings.graphics_acceleration,
            GraphicsAccelerationMode::Compatibility
        );
        assert!(!snap.desktop_settings.minimize_to_tray);
        assert!(snap.desktop_settings.launch_at_login);
        assert!(snap.presence.launch_at_login);
        assert!(!state.should_minimize_to_tray_sync());
        assert_eq!(
            read_graphics_acceleration_mode(&state.roots()),
            GraphicsAccelerationMode::Compatibility
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn shortcut_status_neutralizes_wm_and_os_branding() {
        let s1 = make_neutral_shortcut_status(
            "hyprland",
            true,
            "bind = ALT, R, exec, dictator-liberated-cli dictation toggle".into(),
            "Active in Hyprland",
        );
        assert_eq!(s1.backend, "system");
        assert!(s1.hyprland_snippet.is_empty());
        assert!(s1.manual_snippet.is_empty());
        assert!(!s1.detail.to_ascii_lowercase().contains("hyprland"));

        let s2 = make_neutral_shortcut_status(
            "in_app",
            false,
            "bind = ALT, R, exec, dictator-liberated-cli dictation toggle".into(),
            "Enable Dictation to register Windows global hotkey",
        );
        assert_eq!(s2.backend, "in_app");
        assert!(!s2.manual_snippet.is_empty());
        assert!(!s2.manual_snippet.to_ascii_lowercase().contains("bind ="));
        assert!(!s2.detail.to_ascii_lowercase().contains("windows"));
        assert!(!s2.detail.to_ascii_lowercase().contains("wayland"));
    }

    #[tokio::test]
    async fn agent_profile_files_seed_idempotently_preserve_user_edits_and_whitelist_open() {
        let (state, dir) = make_test_backend().await;

        let initial = state.get_agent_profile_files_inner().await.unwrap();
        assert_eq!(
            initial.profile_dir,
            state.roots().agent_profile_dir().display().to_string()
        );
        assert_eq!(initial.files.len(), 3);

        let soul_info = initial.files.iter().find(|f| f.id == "soul").unwrap();
        let user_info = initial.files.iter().find(|f| f.id == "user").unwrap();
        let memory_info = initial.files.iter().find(|f| f.id == "memory").unwrap();

        assert_eq!(soul_info.file_name, "SOUL.md");
        assert!(soul_info.exists);
        assert!(soul_info.size_bytes > 0);
        assert!(soul_info.updated_at.is_some());

        assert_eq!(user_info.file_name, "USER.md");
        assert!(user_info.exists);
        assert!(user_info.size_bytes > 0);
        assert!(user_info.updated_at.is_some());

        assert_eq!(memory_info.file_name, "MEMORY.md");
        assert!(memory_info.exists);
        assert!(memory_info.size_bytes > 0);
        assert!(memory_info.updated_at.is_some());

        // User edits must NEVER be overwritten by repeated get/open/ensure calls.
        let custom_soul = "# Custom Persona\nBe direct and concise.\n";
        std::fs::write(state.roots().agent_soul_path(), custom_soul).unwrap();
        state.roots().ensure_agent_profile_files().unwrap();
        let after_get = state.get_agent_profile_files_inner().await.unwrap();
        assert_eq!(
            std::fs::read_to_string(state.roots().agent_soul_path()).unwrap(),
            custom_soul
        );
        let soul_after = after_get.files.iter().find(|f| f.id == "soul").unwrap();
        assert_eq!(soul_after.size_bytes, custom_soul.len() as u64);

        // Valid whitelisted targets succeed without launching GUI editors in tests.
        for valid in ["soul", "user", "memory", "folder"] {
            let res = state.open_agent_profile_file_inner(valid.into()).await;
            assert!(res.is_ok(), "expected '{valid}' to be accepted");
        }

        // Non-whitelisted targets (paths, traversals, unknown tokens) must be rejected.
        for invalid in ["../vault.sealed", "/etc/passwd", "other", "", "   ", ".."] {
            let res = state.open_agent_profile_file_inner(invalid.into()).await;
            assert!(res.is_err(), "expected '{invalid}' to be rejected");
        }

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn add_vm_shared_folder_rejects_reserved_internal_and_double_underscore_names() {
        let (state, dir) = make_test_backend().await;
        let proj_root = std::env::temp_dir().join(format!("dictator-liberated-reserved-{}", Uuid::new_v4()));
        let project_dir = proj_root.join("my_project");
        std::fs::create_dir_all(&project_dir).unwrap();

        let err_internal = state
            .add_vm_shared_folder_inner(
                project_dir.display().to_string(),
                Some(dictator_liberated_core::proxy::INTERNAL_HERMES_PROFILE_SHARE.to_string()),
                false,
            )
            .await
            .unwrap_err();
        assert!(err_internal.contains("__"));

        let err_prefix = state
            .add_vm_shared_folder_inner(
                project_dir.display().to_string(),
                Some("__foo".to_string()),
                false,
            )
            .await
            .unwrap_err();
        assert!(err_prefix.contains("__"));

        let _ = std::fs::remove_dir_all(&proj_root);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn maybe_auto_start_vm_ready_syncs_agent_profile_even_when_autostart_off() {
        let (state, dir) = make_test_backend().await;
        state.start_provisioning_inner(false).await.unwrap();
        state.start_vm_inner(false).await.unwrap();
        state
            .set_presence_prefs_inner(PresencePrefsInput {
                auto_start_vm: Some(false),
                ..Default::default()
            })
            .await
            .unwrap();

        // Remove agent dir to verify maybe_auto_start_vm_on_launch re-ensures it in Ready state.
        let _ = std::fs::remove_dir_all(state.roots().agent_profile_dir());
        assert!(!state.roots().agent_soul_path().exists());

        state.maybe_auto_start_vm_on_launch().await;

        assert!(state.roots().agent_soul_path().exists());
        assert!(state.roots().agent_user_profile_path().exists());
        assert!(state.roots().agent_memory_file_path().exists());

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn shell_bg_launch_cmd_uses_semicolon_not_and_and() {
        let cmd = LiveGuestControlExecutor::build_shell_bg_launch_cmd(
            "echo hi",
            "/tmp/test.rc",
            "/tmp/test.log",
        );
        assert!(
            cmd.contains("rm -f '/tmp/test.rc' '/tmp/test.log'; nohup /bin/bash -lc"),
            "launch cmd must use `;` before nohup to avoid bash `&&` FD leak: {cmd}"
        );
        assert!(
            !cmd.contains(" && nohup "),
            "launch cmd must not chain `&& nohup`: {cmd}"
        );
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn send_control_json_with_timeout_skips_stale_pong_replies() {
        let tmp = std::env::temp_dir().join(format!(
            "dictator-ctrl-pong-{}",
            Uuid::new_v4().simple()
        ));
        let roots = StorageRoots::resolve(&tmp, None);
        std::fs::create_dir_all(roots.vm_dir()).unwrap();
        let sock_path = roots.vm_dir().join("maint.sock");
        let listener = tokio::net::UnixListener::bind(&sock_path).unwrap();

        let server = tokio::spawn(async move {
            let (mut stream, _) = listener.accept().await.unwrap();
            let mut buf = [0u8; 256];
            let _ = tokio::io::AsyncReadExt::read(&mut stream, &mut buf).await;
            tokio::io::AsyncWriteExt::write_all(
                &mut stream,
                b"{\"ok\":true,\"pong\":true}\n{\"ok\":true,\"running\":true,\"job_id\":\"bg-1\"}\n",
            )
            .await
            .unwrap();
            tokio::io::AsyncWriteExt::flush(&mut stream).await.unwrap();
        });

        let exec = LiveGuestControlExecutor::new();
        let resp = exec
            .send_control_json_with_timeout(
                &roots,
                &serde_json::json!({ "op": "poll_bg", "job_id": "bg-1" }),
                Duration::from_secs(5),
            )
            .await
            .unwrap();
        assert_eq!(resp.get("running").and_then(|v| v.as_bool()), Some(true));
        assert_eq!(resp.get("job_id").and_then(|v| v.as_str()), Some("bg-1"));

        let _ = server.await;
        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[tokio::test]
    async fn dictation_sound_cues_play_start_stop_error_and_cancel_wavs() {
        let dir = std::env::temp_dir().join(format!(
            "dictator-sound-dictation-test-{}",
            Uuid::new_v4()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        let mock = MockPlatformBundle::new();
        let audio_mock = Arc::clone(&mock.audio);
        let platform: Arc<dyn PlatformServices> = Arc::new(mock);
        let roots = StorageRoots::resolve(&dir, None);
        let state = AppBackendState::initialize(
            platform,
            roots,
            EventEmitter::with_recording(),
        )
        .await;

        // 1. start_live_dictation plays Start WAV
        let _ = state
            .start_live_dictation_inner(None, None, Some(false))
            .await
            .unwrap();
        tokio::time::sleep(Duration::from_millis(40)).await;
        let start_wavs = audio_mock.take_played_wavs();
        assert_eq!(start_wavs.len(), 1, "expected 1 Start WAV");
        assert!(start_wavs[0].starts_with(b"RIFF"));
        assert_eq!(&start_wavs[0][8..12], b"WAVE");

        // 2. stop_live_dictation (silence) plays Stop + Error WAVs
        let res = state
            .stop_live_dictation_inner(None, Some(false))
            .await
            .unwrap();
        assert!(!res.ok);
        tokio::time::sleep(Duration::from_millis(40)).await;
        let stop_wavs = audio_mock.take_played_wavs();
        assert_eq!(stop_wavs.len(), 2, "expected Stop + Error WAVs on silent stop");
        for wav in &stop_wavs {
            assert!(wav.starts_with(b"RIFF"));
            assert_eq!(&wav[8..12], b"WAVE");
        }

        // 3. cancel_live_dictation plays Cancel WAV
        tokio::time::sleep(Duration::from_millis(220)).await;
        let _ = state
            .start_live_dictation_inner(None, None, Some(false))
            .await
            .unwrap();
        tokio::time::sleep(Duration::from_millis(40)).await;
        let _ = audio_mock.take_played_wavs();

        let _ = state.cancel_live_dictation_inner(None).await.unwrap();
        tokio::time::sleep(Duration::from_millis(40)).await;
        let cancel_wavs = audio_mock.take_played_wavs();
        assert_eq!(cancel_wavs.len(), 1, "expected 1 Cancel WAV");
        assert!(cancel_wavs[0].starts_with(b"RIFF"));
        assert_eq!(&cancel_wavs[0][8..12], b"WAVE");

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn play_sound_cue_synthesizes_valid_riff_wavs_for_agent_and_done_cues() {
        let dir = std::env::temp_dir().join(format!(
            "dictator-sound-preview-test-{}",
            Uuid::new_v4()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        let mock = MockPlatformBundle::new();
        let audio_mock = Arc::clone(&mock.audio);
        let platform: Arc<dyn PlatformServices> = Arc::new(mock);
        let roots = StorageRoots::resolve(&dir, None);
        let state = AppBackendState::initialize(
            platform,
            roots,
            EventEmitter::with_recording(),
        )
        .await;

        for cue in ["agent_reply", "approval_request", "agent_error", "done"] {
            state.play_sound_cue_inner(cue).unwrap();
        }
        assert!(state.play_sound_cue_inner("nonexistent_cue").is_err());

        tokio::time::sleep(Duration::from_millis(50)).await;
        let wavs = audio_mock.take_played_wavs();
        assert_eq!(wavs.len(), 4, "expected 4 preview WAVs");
        for wav in &wavs {
            assert!(wav.len() > 44);
            assert!(wav.starts_with(b"RIFF"));
            assert_eq!(&wav[8..12], b"WAVE");
        }

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn sound_cues_are_silent_when_disabled_or_zero_volume() {
        let dir = std::env::temp_dir().join(format!(
            "dictator-sound-mute-test-{}",
            Uuid::new_v4()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        let mock = MockPlatformBundle::new();
        let audio_mock = Arc::clone(&mock.audio);
        let platform: Arc<dyn PlatformServices> = Arc::new(mock);
        let roots = StorageRoots::resolve(&dir, None);
        let state = AppBackendState::initialize(
            platform,
            roots,
            EventEmitter::with_recording(),
        )
        .await;

        // Disable sound_effects -> 0 WAVs played
        state
            .update_dictation_config_inner(DictationConfigUpdate {
                sound_effects: Some(false),
                ..Default::default()
            })
            .await
            .unwrap();
        state.play_sound_cue_inner("done").unwrap();
        state.sound_player.play(ChimeKind::AgentReply);
        tokio::time::sleep(Duration::from_millis(40)).await;
        assert_eq!(audio_mock.played_wav_count(), 0);

        // Re-enable sound_effects, set sound_volume = 0.0 -> 0 WAVs played
        state
            .update_dictation_config_inner(DictationConfigUpdate {
                sound_effects: Some(true),
                sound_volume: Some(0.0),
                ..Default::default()
            })
            .await
            .unwrap();
        state.play_sound_cue_inner("approval_request").unwrap();
        state.sound_player.play(ChimeKind::Start);
        tokio::time::sleep(Duration::from_millis(40)).await;
        assert_eq!(audio_mock.played_wav_count(), 0);

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn plugin_install_queues_when_vm_not_ready_and_drains_on_ready() {
        let (state, dir) = make_test_backend().await;

        // VM is NotProvisioned: install must NOT mark installed, must queue & emit Waiting.
        let plugins_before = state.install_plugin_inner("desktop".into()).await.unwrap();
        assert!(!plugins_before
            .vm_plugins
            .iter()
            .any(|p| p.slug == "desktop" && p.installed));
        {
            let rt = state.runtime.lock().await;
            assert!(rt.queued_plugin_installs.iter().any(|s| s == "desktop"));
        }

        // Provision & start VM -> queued desktop AND auto-enqueued whisper both drain & install.
        state.start_provisioning_inner(false).await.unwrap();
        state.start_vm_inner(false).await.unwrap();

        let plugins_after = state.list_plugins_inner().await;
        assert!(plugins_after
            .vm_plugins
            .iter()
            .any(|p| p.slug == "desktop" && p.installed));
        assert!(plugins_after
            .vm_plugins
            .iter()
            .any(|p| p.slug == "whisper" && p.installed));

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn whisper_auto_enqueues_unless_user_removed() {
        let (state, dir) = make_test_backend().await;
        state.remove_plugin_inner("whisper".into()).await.unwrap();
        {
            let rt = state.runtime.lock().await;
            assert!(rt.whisper_user_removed);
        }
        state.start_provisioning_inner(false).await.unwrap();
        state.start_vm_inner(false).await.unwrap();
        let plugins = state.list_plugins_inner().await;
        assert!(!plugins
            .vm_plugins
            .iter()
            .any(|p| p.slug == "whisper" && p.installed));

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn dictation_never_falls_back_to_openai_cloud_whisper() {
        let dir = std::env::temp_dir().join(format!("dictator-no-openai-stt-{}", Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let mock = MockPlatformBundle::new();
        let http_mock = Arc::clone(&mock.network_http);
        let platform: Arc<dyn PlatformServices> = Arc::new(mock);
        let roots = StorageRoots::resolve(&dir, None);
        let state = AppBackendState::initialize(
            Arc::clone(&platform),
            roots,
            EventEmitter::with_recording(),
        )
        .await;

        // Vault an OpenAI API key and select OpenAI as active provider.
        platform
            .secret_vault()
            .set(PROVIDER_SECRET_SERVICE, "openai", "sk-test-secret-key")
            .await
            .unwrap();
        {
            let mut rt = state.runtime.lock().await;
            rt.config.provider_id = "openai".into();
        }

        let pcm = vec![0.15_f32; 1600];
        let (transcript, source, status) = state
            .transcribe_captured_audio(&pcm, Some("en"), DictationEngineSelector::Whisper)
            .await;
        assert!(transcript.is_none());
        assert_eq!(source, "none");
        assert!(!status.contains("OpenAI"));
        assert!(
            http_mock.recorded_requests.lock().unwrap().is_empty(),
            "must never send audio to cloud OpenAI STT"
        );

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn mute_other_audio_restores_on_stop_and_cancel_and_avoid_bluetooth_routes_mic() {
        let dir = std::env::temp_dir().join(format!("dictator-audio-prefs-{}", Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let mock = MockPlatformBundle::new();
        let audio_mock = Arc::clone(&mock.audio);
        let platform: Arc<dyn PlatformServices> = Arc::new(mock);
        let roots = StorageRoots::resolve(&dir, None);
        let state = AppBackendState::initialize(
            platform,
            roots,
            EventEmitter::with_recording(),
        )
        .await;

        state
            .update_dictation_config_inner(DictationConfigUpdate {
                mute_other_audio: Some(true),
                avoid_bluetooth: Some(true),
                preferred_mic_uid: Some("default".into()),
                ..Default::default()
            })
            .await
            .unwrap();

        let (selected_uid, _) = state.resolve_selected_mic(Some("auto")).await;
        assert!(selected_uid.is_some());

        // Start -> output silenced, then stop -> restored.
        state
            .start_live_dictation_inner(None, None, Some(false))
            .await
            .unwrap();
        assert!(audio_mock.output_silenced.load(Ordering::SeqCst));
        let _ = state.stop_live_dictation_inner(None, Some(false)).await.unwrap();
        assert!(!audio_mock.output_silenced.load(Ordering::SeqCst));

        // Start -> output silenced, then cancel -> restored.
        state
            .start_live_dictation_inner(None, None, Some(false))
            .await
            .unwrap();
        assert!(audio_mock.output_silenced.load(Ordering::SeqCst));
        let _ = state.cancel_live_dictation_inner(None).await.unwrap();
        assert!(!audio_mock.output_silenced.load(Ordering::SeqCst));

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn migrate_vm_storage_updates_live_roots_and_snapshot_storage_path() {
        let (state, dir) = make_test_backend().await;
        let ext_dir = std::env::temp_dir().join(format!(
            "dictator-ext-storage-{}",
            uuid::Uuid::new_v4()
        ));
        std::fs::create_dir_all(&ext_dir).unwrap();

        let snap = state
            .migrate_vm_storage_inner(ext_dir.display().to_string())
            .await
            .unwrap();
        let canonical_ext = std::fs::canonicalize(&ext_dir).unwrap_or_else(|_| ext_dir.clone());
        assert_eq!(state.roots().vm_storage_root, canonical_ext);
        assert_eq!(
            snap.vm_resources.storage_path,
            canonical_ext.display().to_string()
        );

        let _ = std::fs::remove_dir_all(&ext_dir);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn remembered_answers_persist_across_reinit_and_forget_removes_always_allow_rule() {
        let (state, dir) = make_test_backend().await;

        let rec = RememberedAnswerRecord {
            id: "rem-1".into(),
            scope: "send_message@chat:42".into(),
            decision: "AlwaysApprove".into(),
            created_at_iso: Utc::now().to_rfc3339(),
            target_label: Some("Alice".into()),
        };
        {
            let mut rt = state.runtime.lock().await;
            rt.remembered_answers.push(rec);
            let _ = rt.telegram_policy.add_always_allow(AlwaysAllowRule {
                action: "send_message".into(),
                chat_id: Some("42".into()),
                title: Some("Alice".into()),
            });
            state.persist_config_and_seal(&rt).await;
            let roots = state.roots();
            state
                .persistence
                .save_json_atomic(&roots.remembered_answers_path(), &rt.remembered_answers)
                .await
                .unwrap();
        }

        // Re-initialize from disk -> remembered_answers restored.
        let state2 = AppBackendState::initialize(
            Arc::clone(&state.platform),
            state.roots(),
            EventEmitter::with_recording(),
        )
        .await;
        let perms = state2.get_host_desktop_permissions_inner().await;
        assert_eq!(perms.remembered_answers.len(), 1);
        assert!(!perms.contacts_supported);
        assert!(!perms.calendars_supported);

        // Forget -> removes remembered answer AND matching AlwaysAllowRule.
        let after = state2
            .forget_remembered_answer_inner("rem-1".into())
            .await
            .unwrap();
        assert!(after.remembered_answers.is_empty());
        assert!(state2
            .runtime
            .lock()
            .await
            .telegram_policy
            .always_allow_rules
            .is_empty());

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn attach_desktop_viewport_populates_ws_bridge_url() {
        let (state, dir) = make_test_backend().await;
        let snap = state.attach_desktop_viewport_inner(None).await.unwrap();
        assert!(snap.desktop_viewport.ws_bridge_url.is_some());
        assert!(!snap.desktop_viewport.takeover_active);

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn resolve_clean_linux_autostart_exe_strips_deleted_suffix() {
        let cleaned = resolve_clean_linux_autostart_exe(std::path::Path::new(
            "/usr/bin/dictator-liberated-desktop (deleted)",
        ));
        assert_eq!(cleaned, PathBuf::from("/usr/bin/dictator-liberated-desktop"));

        let custom = resolve_clean_linux_autostart_exe(std::path::Path::new(
            "/opt/custom/dictator (deleted)",
        ));
        assert_eq!(custom, PathBuf::from("/opt/custom/dictator"));
    }

    #[test]
    fn norma_oauth_primary_model_resolution_never_leaves_empty() {
        let discovered = vec![
            ModelDescriptor {
                id: "   ".into(),
                provider_id: "normahub".into(),
                display_name: "Blank".into(),
                supports_reasoning: false,
                context_window: 128_000,
                supported_efforts: Vec::new(),
                default_effort: None,
            },
            ModelDescriptor {
                id: "anthropic/claude-sonnet-4-6".into(),
                provider_id: "normahub".into(),
                display_name: "Claude Sonnet 4.6".into(),
                supports_reasoning: true,
                context_window: 200_000,
                supported_efforts: Vec::new(),
                default_effort: None,
            },
        ];

        // Selects first non-empty discovered model when current & remembered are empty
        assert_eq!(
            resolve_normahub_primary_model_after_oauth("", None, &discovered),
            "anthropic/claude-sonnet-4-6"
        );
        // Falls back to safe default NormaHub model when catalog is empty
        let fallback = resolve_normahub_primary_model_after_oauth("", Some("  "), &[]);
        assert!(!fallback.trim().is_empty());
        assert_eq!(fallback, DEFAULT_NORMAHUB_PRIMARY_MODEL);
        // Respects remembered model if present
        assert_eq!(
            resolve_normahub_primary_model_after_oauth("", Some("openai/gpt-5.4"), &discovered),
            "openai/gpt-5.4"
        );
        // Preserves existing non-empty primary_model
        assert_eq!(
            resolve_normahub_primary_model_after_oauth(
                "openai/gpt-5.4-mini",
                Some("openai/gpt-5.4"),
                &discovered
            ),
            "openai/gpt-5.4-mini"
        );
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn linux_default_dictation_shortcut_is_non_conflicting_combo() {
        let cfg = default_platform_dictation_config();
        assert_eq!(cfg.primary_shortcut.display_label, "Ctrl+Shift+Space");
        assert!(cfg.primary_shortcut.ctrl);
        assert!(cfg.primary_shortcut.shift);
        assert!(!cfg.primary_shortcut.alt);
        assert_eq!(cfg.primary_shortcut.key_code, Some(0x20));
    }
}

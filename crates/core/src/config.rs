use std::collections::BTreeMap;
use std::net::{IpAddr, Ipv4Addr};
use std::path::{Path, PathBuf};

use dictator_liberated_platform_common::HostScriptKind;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use url::Url;

use crate::error::{CoreError, CoreResult};

pub const DEFAULT_VAULT_SERVICE: &str = "app.dictator-liberated.vault";
pub const DEFAULT_PRIMARY_MODEL: &str = "";
pub const DEFAULT_LLM_BASE_URL: &str = "https://openrouter.ai/api/v1";
pub const DEFAULT_PROVIDER_ID: &str = "openrouter";
pub const DEFAULT_MAX_OUTPUT_TOKENS: u32 = 16_384;
pub const DEFAULT_VM_CPUS: u32 = 2;
pub const DEFAULT_VM_RAM_MB: u64 = 4096;
pub const DEFAULT_VM_DISK_GB: u32 = 16;
pub const MAX_VM_DISK_GB: u32 = 512;
pub const AUTO_GROW_MAX_DISK_GB: u32 = 128;
pub const TELEGRAM_POLICY_SCHEMA_VERSION: u32 = 2;
pub const MAX_ALWAYS_ALLOW_RULES: usize = 200;
pub const MAX_RETIRED_MCP_SERVERS: usize = 50;

pub const DEFAULT_AGENT_SOUL_TEMPLATE: &str = "\
# Agent Soul & Working Instructions

Define your agent's persona, communication style, and working principles here.

- Be concise, accurate, and transparent about assumptions and trade-offs.
- Prefer direct verification before claiming a task or check succeeded.
- Ask clarifying questions only when ambiguity blocks safe progress.
";

pub const DEFAULT_AGENT_USER_TEMPLATE: &str = "\
# User Profile

Share context that helps your agent collaborate effectively with you.

- **Preferred name / role:** (optional)
- **Communication preferences:** (e.g., concise summaries, technical depth)
- **Active projects & conventions:** (add notes as needed)
";

pub const DEFAULT_AGENT_MEMORY_TEMPLATE: &str = "\
# Long-Term Memory

Persistent facts, decisions, and recurring preferences maintained by Hermes.
";

#[must_use]
pub fn starter_template_sha256(template: &str) -> String {
    hex::encode(Sha256::digest(template.as_bytes()))
}

#[must_use]
pub fn agent_profile_starter_sha256s() -> (String, String, String) {
    (
        starter_template_sha256(DEFAULT_AGENT_SOUL_TEMPLATE),
        starter_template_sha256(DEFAULT_AGENT_USER_TEMPLATE),
        starter_template_sha256(DEFAULT_AGENT_MEMORY_TEMPLATE),
    )
}

/// Two-root persistence layout (`ConfigControlRoot` + movable `VmStorageRoot`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StorageRoots {
    pub config_control_root: PathBuf,
    pub vm_storage_root: PathBuf,
    pub assets_dir: Option<PathBuf>,
    pub vault_service: String,
    pub golden_manifest_url: Option<String>,
}

impl StorageRoots {
    /// Resolves persistence roots from `default_base` and optional external VM storage root.
    ///
    /// Debug-only `DICTATOR_LIBERATED_*` environment overrides are honored strictly when `cfg!(debug_assertions)` is true.
    #[must_use]
    pub fn resolve(default_base: &Path, configured_external_vm_root: Option<&Path>) -> Self {
        Self::resolve_with_env(default_base, configured_external_vm_root, |k| {
            std::env::var(k).ok()
        })
    }

    /// Testable resolver accepting an environment lookup function.
    /// In release builds (`!cfg!(debug_assertions)`), env overrides are silently ignored.
    pub fn resolve_with_env<F>(
        default_base: &Path,
        configured_external_vm_root: Option<&Path>,
        env_fn: F,
    ) -> Self
    where
        F: Fn(&str) -> Option<String>,
    {
        let mut config_control_root = default_base.to_path_buf();
        let mut assets_dir = None;
        let mut vault_service = DEFAULT_VAULT_SERVICE.to_string();
        let mut golden_manifest_url = None;

        if cfg!(debug_assertions) {
            if let Some(home) = env_fn("DICTATOR_LIBERATED_HOME").filter(|s| !s.trim().is_empty()) {
                config_control_root = PathBuf::from(home);
            }
            if let Some(assets) = env_fn("DICTATOR_LIBERATED_ASSETS_DIR").filter(|s| !s.trim().is_empty()) {
                assets_dir = Some(PathBuf::from(assets));
            }
            if let Some(svc) = env_fn("DICTATOR_LIBERATED_VAULT_SERVICE").filter(|s| !s.trim().is_empty()) {
                vault_service = svc;
            }
            if let Some(url) =
                env_fn("DICTATOR_LIBERATED_GOLDEN_MANIFEST_URL").filter(|s| !s.trim().is_empty())
            {
                golden_manifest_url = Some(url);
            }
        }

        let vm_storage_root = configured_external_vm_root
            .map(Path::to_path_buf)
            .unwrap_or_else(|| config_control_root.clone());

        Self {
            config_control_root,
            vm_storage_root,
            assets_dir,
            vault_service,
            golden_manifest_url,
        }
    }

    // --- ConfigControlRoot files ---
    #[must_use]
    pub fn config_path(&self) -> PathBuf {
        self.config_control_root.join("config.json")
    }
    #[must_use]
    pub fn activity_log_path(&self) -> PathBuf {
        self.config_control_root.join("activity.log")
    }
    #[must_use]
    pub fn activity_log_backup_path(&self) -> PathBuf {
        self.config_control_root.join("activity.log.1")
    }
    #[must_use]
    pub fn incidents_path(&self) -> PathBuf {
        self.config_control_root.join("incidents.json")
    }
    #[must_use]
    pub fn telegram_policy_path(&self) -> PathBuf {
        self.config_control_root.join("telegram_policy.json")
    }
    #[must_use]
    pub fn host_scripts_policy_path(&self) -> PathBuf {
        self.config_control_root.join("host_scripts_policy.json")
    }
    #[must_use]
    pub fn dictation_config_path(&self) -> PathBuf {
        self.config_control_root.join("dictation.json")
    }
    #[must_use]
    pub fn vault_seal_marker_path(&self) -> PathBuf {
        self.config_control_root.join("vault_seal.marker")
    }
    #[must_use]
    pub fn agents_path(&self) -> PathBuf {
        self.config_control_root.join("agents.json")
    }
    #[must_use]
    pub fn groups_path(&self) -> PathBuf {
        self.config_control_root.join("groups.json")
    }
    #[must_use]
    pub fn goals_path(&self) -> PathBuf {
        self.config_control_root.join("goals.json")
    }
    #[must_use]
    pub fn loops_path(&self) -> PathBuf {
        self.config_control_root.join("loops.json")
    }
    #[must_use]
    pub fn timers_path(&self) -> PathBuf {
        self.config_control_root.join("timers.json")
    }
    #[must_use]
    pub fn automations_path(&self) -> PathBuf {
        self.config_control_root.join("automations.json")
    }
    #[must_use]
    pub fn tasks_path(&self) -> PathBuf {
        self.config_control_root.join("tasks.json")
    }
    #[must_use]
    pub fn missions_path(&self) -> PathBuf {
        self.config_control_root.join("missions.json")
    }
    #[must_use]
    pub fn local_memory_path(&self) -> PathBuf {
        self.config_control_root.join("local_memory.json")
    }
    #[must_use]
    pub fn remembered_answers_path(&self) -> PathBuf {
        self.config_control_root.join("remembered_answers.json")
    }
    #[must_use]
    pub fn shortcuts_path(&self) -> PathBuf {
        self.config_control_root.join("shortcuts.json")
    }
    #[must_use]
    pub fn tool_lessons_path(&self) -> PathBuf {
        self.config_control_root.join("tool_lessons.json")
    }
    #[must_use]
    pub fn app_lock_path(&self) -> PathBuf {
        self.config_control_root.join("app.lock")
    }
    #[must_use]
    pub fn daily_usage_path(&self) -> PathBuf {
        self.config_control_root.join("daily_usage.json")
    }
    #[must_use]
    pub fn eval_log_path(&self) -> PathBuf {
        self.config_control_root.join("eval.jsonl")
    }
    #[must_use]
    pub fn integrity_baseline_path(&self) -> PathBuf {
        self.config_control_root.join("integrity_baseline.json")
    }
    #[must_use]
    pub fn transfer_dir(&self) -> PathBuf {
        self.config_control_root.join("transfer")
    }
    #[must_use]
    pub fn runtimes_dir(&self) -> PathBuf {
        self.config_control_root.join("runtimes")
    }
    #[must_use]
    pub fn ipc_socket_path(&self) -> PathBuf {
        self.config_control_root.join("control.sock")
    }

    // --- VmStorageRoot paths ---
    #[must_use]
    pub fn vm_dir(&self) -> PathBuf {
        self.vm_storage_root.join("vm")
    }
    #[must_use]
    pub fn cache_dir(&self) -> PathBuf {
        self.vm_storage_root.join("cache")
    }
    #[must_use]
    pub fn base_disk_path(&self) -> PathBuf {
        self.vm_dir().join("base.img")
    }
    #[must_use]
    pub fn working_disk_path(&self) -> PathBuf {
        self.vm_dir().join("working.img")
    }
    #[must_use]
    pub fn maintenance_disk_path(&self) -> PathBuf {
        self.vm_dir().join("maint.img")
    }
    #[must_use]
    pub fn seed_iso_path(&self) -> PathBuf {
        self.vm_dir().join("seed.iso")
    }
    #[must_use]
    pub fn efi_vars_path(&self) -> PathBuf {
        self.vm_dir().join("efivars.fd")
    }
    #[must_use]
    pub fn machine_id_path(&self) -> PathBuf {
        self.vm_dir().join("machine_id")
    }
    #[must_use]
    pub fn console_log_path(&self) -> PathBuf {
        self.vm_dir().join("console.log")
    }
    #[must_use]
    pub fn prev_console_log_path(&self) -> PathBuf {
        self.vm_dir().join("console.prev.log")
    }
    #[must_use]
    pub fn boot_marker_path(&self) -> PathBuf {
        self.vm_dir().join("boot.marker")
    }
    #[must_use]
    pub fn preupdate_disk_path(&self) -> PathBuf {
        self.vm_dir().join("preupdate.img")
    }
    #[must_use]
    pub fn update_in_progress_marker_path(&self) -> PathBuf {
        self.vm_dir().join("update_in_progress.marker")
    }
    #[must_use]
    pub fn image_meta_path(&self) -> PathBuf {
        self.vm_dir().join("image_meta.json")
    }
    #[must_use]
    pub fn session_map_path(&self) -> PathBuf {
        self.config_control_root.join("session_map.json")
    }

    // --- Agent Profile & Native Hermes Memory files ---
    #[must_use]
    pub fn agent_profile_dir(&self) -> PathBuf {
        self.config_control_root.join("agent")
    }
    #[must_use]
    pub fn agent_soul_path(&self) -> PathBuf {
        self.agent_profile_dir().join("SOUL.md")
    }
    #[must_use]
    pub fn agent_memories_dir(&self) -> PathBuf {
        self.agent_profile_dir().join("memories")
    }
    #[must_use]
    pub fn agent_user_profile_path(&self) -> PathBuf {
        self.agent_memories_dir().join("USER.md")
    }
    #[must_use]
    pub fn agent_memory_file_path(&self) -> PathBuf {
        self.agent_memories_dir().join("MEMORY.md")
    }

    /// Creates `agent/` and `agent/memories/` (mode `0o700` on Unix) and seeds starter
    /// Markdown templates (`SOUL.md`, `memories/USER.md`, `memories/MEMORY.md`) ONLY if missing.
    /// Existing user files are never overwritten or truncated.
    pub fn ensure_agent_profile_files(&self) -> CoreResult<()> {
        let profile_dir = self.agent_profile_dir();
        let memories_dir = self.agent_memories_dir();
        std::fs::create_dir_all(&profile_dir)?;
        std::fs::create_dir_all(&memories_dir)?;

        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&profile_dir, std::fs::Permissions::from_mode(0o700))?;
            std::fs::set_permissions(&memories_dir, std::fs::Permissions::from_mode(0o700))?;
        }

        for (path, template) in [
            (self.agent_soul_path(), DEFAULT_AGENT_SOUL_TEMPLATE),
            (self.agent_user_profile_path(), DEFAULT_AGENT_USER_TEMPLATE),
            (self.agent_memory_file_path(), DEFAULT_AGENT_MEMORY_TEMPLATE),
        ] {
            let mut opts = std::fs::OpenOptions::new();
            opts.write(true).create_new(true);
            #[cfg(unix)]
            {
                use std::os::unix::fs::OpenOptionsExt;
                opts.mode(0o600);
            }
            match opts.open(&path) {
                Ok(mut file) => {
                    use std::io::Write;
                    #[cfg(unix)]
                    {
                        use std::os::unix::fs::PermissionsExt;
                        file.set_permissions(std::fs::Permissions::from_mode(0o600))?;
                    }
                    file.write_all(template.as_bytes())?;
                    file.sync_all()?;
                }
                Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {}
                Err(e) => return Err(e.into()),
            }
        }

        Ok(())
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum ReasoningEffort {
    None,
    Minimal,
    Low,
    Medium,
    High,
    #[serde(alias = "xhigh", alias = "extra_high")]
    ExtraHigh,
    Max,
}

impl ReasoningEffort {
    pub const ALL: [ReasoningEffort; 7] = [
        Self::None,
        Self::Minimal,
        Self::Low,
        Self::Medium,
        Self::High,
        Self::ExtraHigh,
        Self::Max,
    ];

    #[must_use]
    pub fn index(self) -> usize {
        match self {
            Self::None => 0,
            Self::Minimal => 1,
            Self::Low => 2,
            Self::Medium => 3,
            Self::High => 4,
            Self::ExtraHigh => 5,
            Self::Max => 6,
        }
    }

    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::None => "none",
            Self::Minimal => "minimal",
            Self::Low => "low",
            Self::Medium => "medium",
            Self::High => "high",
            Self::ExtraHigh => "extra-high",
            Self::Max => "max",
        }
    }

    #[must_use]
    pub fn parse(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "none" => Some(Self::None),
            "minimal" => Some(Self::Minimal),
            "low" => Some(Self::Low),
            "medium" => Some(Self::Medium),
            "high" => Some(Self::High),
            "extra-high" | "extra_high" | "xhigh" => Some(Self::ExtraHigh),
            "max" => Some(Self::Max),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Verbosity {
    Low,
    Medium,
    High,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ServiceTier {
    Auto,
    #[serde(alias = "standard")]
    Default,
    Flex,
    Priority,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ReleaseChannel {
    Stable,
    Main,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ApiDialect {
    Auto,
    #[serde(alias = "chat-completions")]
    ChatCompletions,
    Responses,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CustomLlmEndpoint {
    pub id: String,
    pub name: String,
    pub base_url: String,
    pub model: Option<String>,
    pub has_key: bool,
    pub dialect: ApiDialect,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CustomMcpServer {
    pub id: String,
    #[serde(default)]
    pub command: String,
    #[serde(default)]
    pub args: Vec<String>,
    #[serde(default)]
    pub declared_secrets: Vec<String>,
    #[serde(default)]
    pub transport: String,
    #[serde(default)]
    pub url: Option<String>,
    #[serde(default)]
    pub has_auth_token: bool,
    #[serde(default)]
    pub headers: BTreeMap<String, String>,
    #[serde(default)]
    pub env_keys: Vec<String>,
}

impl CustomMcpServer {
    #[must_use]
    pub fn effective_transport(&self) -> &'static str {
        let t = self.transport.trim().to_ascii_lowercase();
        if t == "streamable-http" || t == "http" || t == "sse" {
            return "streamable-http";
        }
        if t == "stdio" {
            return "stdio";
        }
        if self
            .url
            .as_deref()
            .is_some_and(|u| !u.trim().is_empty())
            || self.command.trim().starts_with("http://")
            || self.command.trim().starts_with("https://")
        {
            "streamable-http"
        } else {
            "stdio"
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct VmSharedFolderConfig {
    pub id: String,
    pub name: String,
    pub host_path: PathBuf,
    pub read_only: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HarnessConfig {
    pub primary_model: String,
    pub allowed_models: Vec<String>,
    pub llm_base_url: String,
    pub provider_id: String,
    pub remembered_models: BTreeMap<String, String>,
    pub fast_lane_model: Option<String>,
    pub design_model: Option<String>,
    pub agent_lane_models: BTreeMap<String, String>,
    pub auto_speed_routing: bool,
    pub reasoning_effort: Option<ReasoningEffort>,
    pub verbosity: Option<Verbosity>,
    pub service_tier: Option<ServiceTier>,
    pub chatgpt_ws_enabled: bool,
    pub embedding_model_override: Option<String>,
    pub daily_request_limit: u32,
    pub max_output_tokens: u32,
    pub custom_endpoints: Vec<CustomLlmEndpoint>,
    pub vm_cpus: u32,
    pub vm_ram_mb: u64,
    pub vm_disk_gb: u32,
    pub agent_release_channel: ReleaseChannel,
    pub external_storage_path: Option<PathBuf>,
    pub installed_agent_version: Option<String>,
    pub installed_agent_commit: Option<String>,
    pub auto_agent_update: bool,
    pub last_failed_update_tag: Option<String>,
    pub gateway_blocked: bool,
    pub enabled_toolsets: Vec<String>,
    pub vm_internet: bool,
    pub vm_auto_approve: bool,
    pub background_report_review: bool,
    pub telegram_fast_path: bool,
    pub on_device_router: bool,
    pub custom_mcp_servers: Vec<CustomMcpServer>,
    pub retired_mcp_servers: Vec<String>,
    pub paired: bool,
    pub pairing_seal: String,
    pub provider_configured: bool,
    pub extra_debian_packages: Vec<String>,
    pub extra_python_packages: Vec<String>,
    pub auto_install_app_updates: bool,
    pub tray_only: bool,
    #[serde(default = "default_true")]
    pub auto_start_vm: bool,
    pub launch_at_login: bool,
    pub keep_awake: bool,
    pub app_version: String,
    pub build_number: u64,
    pub app_id: String,
    pub golden_base_fingerprint: Option<String>,
    pub image_version: u32,
    #[serde(default)]
    pub oobe_completed: bool,
    #[serde(default)]
    pub oobe_skipped: bool,
    #[serde(default = "default_true")]
    pub mtproto_ai_tools_enabled: bool,
    #[serde(default)]
    pub vm_shared_dirs: Vec<VmSharedFolderConfig>,
    #[serde(default = "default_auto_compact_tokens")]
    pub auto_compact_tokens: u32,
    #[serde(default = "default_true")]
    pub deep_memory_enabled: bool,
    #[serde(default)]
    pub learn_from_usage: bool,
}

pub const DEFAULT_AUTO_COMPACT_TOKENS: u32 = 250_000;

/// Converts a semver string (e.g. `"0.5.3"` or `"v0.5.3-rc.1"`) into a monotonic numeric build number
/// matching `app_update::semver_to_build_number`.
#[must_use]
pub fn semver_to_build_number(version: &str) -> u64 {
    let core = version
        .trim()
        .trim_start_matches(['v', 'V'])
        .split(['-', '+'])
        .next()
        .unwrap_or("");
    let mut parts = core.split('.');
    let major = parts.next().and_then(|s| s.parse::<u64>().ok()).unwrap_or(0);
    let minor = parts.next().and_then(|s| s.parse::<u64>().ok()).unwrap_or(0);
    let patch = parts.next().and_then(|s| s.parse::<u64>().ok()).unwrap_or(0);
    major
        .saturating_mul(1_000_000)
        .saturating_add(minor.saturating_mul(1_000))
        .saturating_add(patch)
}

/// Returns the compiled build number for this binary (`DICTATOR_BUILD_NUMBER` env at compile time,
/// falling back to `semver_to_build_number(CARGO_PKG_VERSION)`).
#[must_use]
pub fn compiled_build_number() -> u64 {
    if let Some(raw) = option_env!("DICTATOR_BUILD_NUMBER") {
        if let Ok(parsed) = raw.trim().parse::<u64>() {
            if parsed > 0 {
                return parsed;
            }
        }
    }
    semver_to_build_number(env!("CARGO_PKG_VERSION")).max(2)
}

fn default_true() -> bool {
    true
}

fn default_auto_compact_tokens() -> u32 {
    DEFAULT_AUTO_COMPACT_TOKENS
}

pub fn validate_auto_compact_tokens(tokens: u32) -> crate::error::CoreResult<()> {
    if tokens == 0 || (4_000..=2_000_000).contains(&tokens) {
        Ok(())
    } else {
        Err(crate::error::CoreError::InvalidInput(
            "auto_compact_tokens must be 0 (disabled) or between 4,000 and 2,000,000".into(),
        ))
    }
}

impl Default for HarnessConfig {
    fn default() -> Self {
        Self {
            primary_model: DEFAULT_PRIMARY_MODEL.to_string(),
            allowed_models: Vec::new(),
            llm_base_url: DEFAULT_LLM_BASE_URL.to_string(),
            provider_id: DEFAULT_PROVIDER_ID.to_string(),
            remembered_models: BTreeMap::new(),
            fast_lane_model: None,
            design_model: None,
            agent_lane_models: BTreeMap::new(),
            auto_speed_routing: true,
            reasoning_effort: None,
            verbosity: None,
            service_tier: None,
            chatgpt_ws_enabled: true,
            embedding_model_override: None,
            daily_request_limit: 0,
            max_output_tokens: DEFAULT_MAX_OUTPUT_TOKENS,
            custom_endpoints: Vec::new(),
            vm_cpus: DEFAULT_VM_CPUS,
            vm_ram_mb: DEFAULT_VM_RAM_MB,
            vm_disk_gb: DEFAULT_VM_DISK_GB,
            agent_release_channel: ReleaseChannel::Stable,
            external_storage_path: None,
            installed_agent_version: None,
            installed_agent_commit: None,
            auto_agent_update: false,
            last_failed_update_tag: None,
            gateway_blocked: false,
            enabled_toolsets: vec![
                "terminal".into(),
                "file".into(),
                "skills".into(),
                "todo".into(),
                "cronjob".into(),
                "web".into(),
                "vision".into(),
                "delegation".into(),
                "code_execution".into(),
            ],
            vm_internet: true,
            vm_auto_approve: true,
            background_report_review: true,
            telegram_fast_path: true,
            on_device_router: false,
            custom_mcp_servers: Vec::new(),
            retired_mcp_servers: Vec::new(),
            paired: false,
            pairing_seal: String::new(),
            provider_configured: false,
            extra_debian_packages: Vec::new(),
            extra_python_packages: Vec::new(),
            auto_install_app_updates: true,
            tray_only: false,
            auto_start_vm: true,
            launch_at_login: false,
            keep_awake: false,
            app_version: env!("CARGO_PKG_VERSION").to_string(),
            build_number: 1,
            app_id: "app.dictator-liberated.desktop".to_string(),
            golden_base_fingerprint: None,
            image_version: 2,
            oobe_completed: false,
            oobe_skipped: false,
            mtproto_ai_tools_enabled: true,
            vm_shared_dirs: Vec::new(),
            auto_compact_tokens: DEFAULT_AUTO_COMPACT_TOKENS,
            deep_memory_enabled: true,
            learn_from_usage: false,
        }
    }
}

impl HarnessConfig {
    /// Enforces toolset invariants (built-in agent memory always excluded, web follows `vm_internet`,
    /// vision/delegation/code_execution always active).
    #[must_use]
    pub fn effective_toolsets(&self) -> Vec<String> {
        let mut out: Vec<String> = self
            .enabled_toolsets
            .iter()
            .filter(|t| t.as_str() != "memory" && (self.vm_internet || t.as_str() != "web"))
            .cloned()
            .collect();

        for required in ["vision", "delegation", "code_execution"] {
            if !out.iter().any(|t| t == required) {
                out.push(required.to_string());
            }
        }
        if self.vm_internet && !out.iter().any(|t| t == "web") {
            out.push("web".to_string());
        }
        out
    }

    pub fn retire_mcp_server(&mut self, id: &str) {
        self.custom_mcp_servers.retain(|s| s.id != id);
        self.retired_mcp_servers.retain(|s| s != id);
        self.retired_mcp_servers.push(id.to_string());
        if self.retired_mcp_servers.len() > MAX_RETIRED_MCP_SERVERS {
            let excess = self.retired_mcp_servers.len() - MAX_RETIRED_MCP_SERVERS;
            self.retired_mcp_servers.drain(0..excess);
        }
    }
}

/// Strict rule ordering: `Deny < Confirm < Allow`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum RuleDecision {
    Deny = 0,
    Confirm = 1,
    Allow = 2,
}

impl RuleDecision {
    /// Parses modern and legacy rule strings (`ask` -> `Confirm`, `never` -> `Deny`, unknown -> `Deny`).
    #[must_use]
    pub fn from_raw(raw: &str) -> Self {
        match raw.trim().to_ascii_lowercase().as_str() {
            "allow" => Self::Allow,
            "confirm" | "ask" => Self::Confirm,
            _ => Self::Deny,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AlwaysAllowRule {
    pub action: String,
    pub chat_id: Option<String>,
    pub title: Option<String>,
}

impl AlwaysAllowRule {
    pub fn validate(&self) -> CoreResult<()> {
        if self.action.trim().is_empty() {
            return Err(CoreError::InvalidInput(
                "always-allow action cannot be empty".into(),
            ));
        }
        if let Some(chat_id) = &self.chat_id {
            let digits = chat_id.strip_prefix('-').unwrap_or(chat_id);
            if digits.is_empty() || digits.len() > 24 || !digits.bytes().all(|b| b.is_ascii_digit())
            {
                return Err(CoreError::InvalidInput(format!(
                    "invalid numeric chat_id '{chat_id}'"
                )));
            }
        }
        if let Some(title) = &self.title {
            if title.chars().count() > 128 || title.contains('\n') || title.contains('\r') {
                return Err(CoreError::InvalidInput(
                    "always-allow title must be single-line and <= 128 chars".into(),
                ));
            }
        }
        Ok(())
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AutoResponderPermissions {
    #[serde(default = "default_true", alias = "allow_reply")]
    pub allow_reply: bool,
    #[serde(default, alias = "allow_send_files")]
    pub allow_send_files: bool,
    #[serde(default, alias = "allow_create_notes")]
    pub allow_create_notes: bool,
    #[serde(default, alias = "allow_read_this_chat")]
    pub allow_read_this_chat: bool,
    #[serde(default, alias = "allow_web_search")]
    pub allow_web_search: bool,
    #[serde(default, alias = "allow_code_execution")]
    pub allow_code_execution: bool,
    #[serde(default, alias = "allow_browser")]
    pub allow_browser: bool,
    #[serde(default, alias = "allow_media_tools")]
    pub allow_media_tools: bool,
    #[serde(default, alias = "allow_host_notifications")]
    pub allow_host_notifications: bool,
    #[serde(default, alias = "allow_read_calendar")]
    pub allow_read_calendar: bool,
    #[serde(default, alias = "allow_memory_read")]
    pub allow_memory_read: bool,
}

impl Default for AutoResponderPermissions {
    fn default() -> Self {
        Self {
            allow_reply: true,
            allow_send_files: false,
            allow_create_notes: true,
            allow_read_this_chat: false,
            allow_web_search: false,
            allow_code_execution: false,
            allow_browser: false,
            allow_media_tools: false,
            allow_host_notifications: false,
            allow_read_calendar: false,
            allow_memory_read: false,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AutoResponderContactRule {
    #[serde(alias = "user_id")]
    pub user_id: i64,
    #[serde(alias = "display_name")]
    pub display_name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub username: Option<String>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        alias = "avatar_data_url"
    )]
    pub avatar_data_url: Option<String>,
    #[serde(default = "default_true")]
    pub enabled: bool,
    #[serde(default)]
    pub permissions: AutoResponderPermissions,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        alias = "custom_instructions"
    )]
    pub custom_instructions: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TelegramAutoResponderPolicy {
    #[serde(default)]
    pub enabled: bool,
    #[serde(default)]
    pub contacts: Vec<AutoResponderContactRule>,
}

impl TelegramAutoResponderPolicy {
    #[must_use]
    pub fn find_active_rule(&self, user_id: i64) -> Option<&AutoResponderContactRule> {
        if !self.enabled {
            return None;
        }
        self.contacts
            .iter()
            .find(|c| c.user_id == user_id && c.enabled && c.permissions.allow_reply)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TelegramPolicy {
    pub version: u32,
    pub enabled: bool,
    pub full_access: bool,
    pub per_action_rules: BTreeMap<String, RuleDecision>,
    pub saved_messages_rule: RuleDecision,
    pub blocked_chats: Vec<String>,
    pub max_messages_per_read: u32,
    pub always_allow_rules: Vec<AlwaysAllowRule>,
    #[serde(default)]
    pub auto_responder: TelegramAutoResponderPolicy,
}

impl Default for TelegramPolicy {
    fn default() -> Self {
        Self {
            version: TELEGRAM_POLICY_SCHEMA_VERSION,
            enabled: true,
            full_access: false,
            per_action_rules: BTreeMap::new(),
            saved_messages_rule: RuleDecision::Confirm,
            blocked_chats: Vec::new(),
            max_messages_per_read: 30,
            always_allow_rules: Vec::new(),
            auto_responder: TelegramAutoResponderPolicy::default(),
        }
    }
}

impl TelegramPolicy {
    /// Applies schema v2 migration: if `version < 2`, forcibly resets `full_access = false`.
    pub fn migrate_to_v2(&mut self) -> bool {
        let mut migrated = false;
        if self.version < TELEGRAM_POLICY_SCHEMA_VERSION {
            self.full_access = false;
            self.version = TELEGRAM_POLICY_SCHEMA_VERSION;
            migrated = true;
        }
        self.max_messages_per_read = self.max_messages_per_read.clamp(1, 100);
        if self.always_allow_rules.len() > MAX_ALWAYS_ALLOW_RULES {
            let drain_count = self.always_allow_rules.len() - MAX_ALWAYS_ALLOW_RULES;
            self.always_allow_rules.drain(0..drain_count);
        }
        migrated
    }

    #[must_use]
    pub fn is_chat_immutably_blocked(&self, chat_id: &str, is_secret_chat: bool) -> bool {
        if is_secret_chat || chat_id.trim() == "777000" {
            return true;
        }
        let needle = chat_id.trim().to_ascii_lowercase();
        self.blocked_chats
            .iter()
            .any(|b| b.trim().to_ascii_lowercase() == needle)
    }

    pub fn add_always_allow(&mut self, rule: AlwaysAllowRule) -> CoreResult<()> {
        rule.validate()?;
        self.always_allow_rules
            .retain(|r| !(r.action == rule.action && r.chat_id == rule.chat_id));
        self.always_allow_rules.push(rule);
        if self.always_allow_rules.len() > MAX_ALWAYS_ALLOW_RULES {
            let excess = self.always_allow_rules.len() - MAX_ALWAYS_ALLOW_RULES;
            self.always_allow_rules.drain(0..excess);
        }
        Ok(())
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HostScriptsPolicy {
    pub enabled: bool,
    pub rules: BTreeMap<String, RuleDecision>,
}

impl Default for HostScriptsPolicy {
    fn default() -> Self {
        let mut rules = BTreeMap::new();
        rules.insert(
            script_key(HostScriptKind::ShowNotification).into(),
            RuleDecision::Allow,
        );
        rules.insert(
            script_key(HostScriptKind::SetVolume).into(),
            RuleDecision::Allow,
        );
        rules.insert(
            script_key(HostScriptKind::CreateNote).into(),
            RuleDecision::Confirm,
        );
        rules.insert(
            script_key(HostScriptKind::TodaysEvents).into(),
            RuleDecision::Confirm,
        );
        rules.insert(
            script_key(HostScriptKind::OpenHttpsLink).into(),
            RuleDecision::Confirm,
        );
        Self {
            enabled: true,
            rules,
        }
    }
}

impl HostScriptsPolicy {
    #[must_use]
    pub fn rule_for(&self, kind: HostScriptKind) -> RuleDecision {
        self.rules
            .get(script_key(kind))
            .copied()
            .unwrap_or(RuleDecision::Confirm)
    }

    pub fn set_rule(&mut self, kind: HostScriptKind, decision: RuleDecision) {
        self.rules.insert(script_key(kind).to_string(), decision);
    }
}

#[must_use]
pub fn script_key(kind: HostScriptKind) -> &'static str {
    match kind {
        HostScriptKind::ShowNotification => "show_notification",
        HostScriptKind::SetVolume => "set_volume",
        HostScriptKind::CreateNote => "create_note",
        HostScriptKind::TodaysEvents => "todays_events",
        HostScriptKind::OpenHttpsLink => "open_https_link",
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DictationConfig {
    pub enabled: bool,
    pub onboarding_completed: bool,
    pub locale: String,
    pub ai_cleanup: bool,
    pub live_typing: bool,
    pub restore_clipboard: bool,
    pub copy_only: bool,
    pub avoid_bluetooth: bool,
    pub mute_output_audio: bool,
}

impl Default for DictationConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            onboarding_completed: false,
            locale: "en-US".to_string(),
            ai_cleanup: true,
            live_typing: true,
            restore_clipboard: true,
            copy_only: false,
            avoid_bluetooth: true,
            mute_output_audio: true,
        }
    }
}

/// Clamps requested virtual CPUs to `[1, max(1, logical_cpus - 1)]`.
#[must_use]
pub fn clamp_vm_cpus(requested: u32, logical_cpus: u32) -> u32 {
    let max_cpus = logical_cpus.saturating_sub(1).max(1);
    requested.clamp(1, max_cpus)
}

/// Clamps requested VM RAM in MB between `2048` and `min(phys_mb - 4096, 75% phys_mb)`,
/// preserving a `2048` MB floor on `<= 8 GB` hosts.
#[must_use]
pub fn clamp_vm_ram_mb(requested_mb: u64, physical_ram_bytes: u64) -> u64 {
    let phys_mb = physical_ram_bytes / (1024 * 1024);
    let head = phys_mb.saturating_sub(4096);
    let pct75 = (phys_mb * 3) / 4;
    let max_mb = head.min(pct75).max(2048);
    requested_mb.clamp(2048, max_mb)
}

/// Setup resource boost: CPUs >= min(host_max_cpus, 6), RAM >= max(configured, plugin_min, min(host_max_ram, 6144)).
#[must_use]
pub fn setup_boosted_resources(
    configured_cpus: u32,
    configured_ram_mb: u64,
    logical_cpus: u32,
    physical_ram_bytes: u64,
    plugin_min_ram_mb: u64,
) -> (u32, u64) {
    let max_cpus = logical_cpus.saturating_sub(1).max(1);
    let cpus = configured_cpus.max(max_cpus.min(6)).clamp(1, max_cpus);

    let max_ram = clamp_vm_ram_mb(u64::MAX, physical_ram_bytes);
    let boost_ram = max_ram.min(6144);
    let ram = configured_ram_mb
        .max(plugin_min_ram_mb)
        .max(boost_ram)
        .clamp(2048, max_ram);
    (cpus, ram)
}

pub fn validate_daily_request_limit(limit: u32) -> CoreResult<()> {
    if limit == 0 || (10..=100_000).contains(&limit) {
        Ok(())
    } else {
        Err(CoreError::InvalidInput(format!(
            "daily_request_limit must be 0 or 10..=100000, got {limit}"
        )))
    }
}

pub fn validate_custom_mcp_id(id: &str) -> CoreResult<()> {
    if id.is_empty() || id.len() > 32 {
        return Err(CoreError::InvalidInput(
            "custom MCP server id must be 1..=32 chars".into(),
        ));
    }
    let bytes = id.as_bytes();
    if !bytes[0].is_ascii_lowercase() && !bytes[0].is_ascii_digit() {
        return Err(CoreError::InvalidInput(
            "custom MCP server id must start with lowercase alphanumeric".into(),
        ));
    }
    let mut prev_sep = false;
    for &b in bytes {
        let is_sep = b == b'-' || b == b'_';
        let is_alnum = b.is_ascii_lowercase() || b.is_ascii_digit();
        if !is_alnum && !is_sep {
            return Err(CoreError::InvalidInput(format!(
                "invalid character in custom MCP server id '{id}'"
            )));
        }
        if is_sep && prev_sep {
            return Err(CoreError::InvalidInput(format!(
                "consecutive separators in custom MCP server id '{id}'"
            )));
        }
        prev_sep = is_sep;
    }
    if prev_sep {
        return Err(CoreError::InvalidInput(
            "custom MCP server id cannot end with separator".into(),
        ));
    }
    Ok(())
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PackageKind {
    Debian,
    Python,
}

pub fn validate_package_name(name: &str, kind: PackageKind) -> CoreResult<()> {
    if name.is_empty() || name.len() > 128 {
        return Err(CoreError::InvalidInput(
            "package name must be 1..=128 chars".into(),
        ));
    }
    let valid = match kind {
        PackageKind::Debian => {
            name.as_bytes()
                .first()
                .is_some_and(u8::is_ascii_alphanumeric)
                && name
                    .bytes()
                    .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b"+-.".contains(&b))
        }
        PackageKind::Python => {
            name.as_bytes()
                .first()
                .is_some_and(u8::is_ascii_alphanumeric)
                && name
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b"._-[]".contains(&b))
        }
    };
    if !valid {
        return Err(CoreError::InvalidInput(format!(
            "invalid {kind:?} package name '{name}'"
        )));
    }
    Ok(())
}

/// Validates and normalizes a custom OpenAI-compatible endpoint URL.
/// HTTP is permitted strictly on loopback, `.local`, or RFC1918 private addresses; HTTPS required elsewhere.
pub fn validate_custom_endpoint_url(raw: &str) -> CoreResult<String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err(CoreError::InvalidInput(
            "endpoint URL cannot be empty".into(),
        ));
    }
    let parsed = Url::parse(trimmed)
        .map_err(|e| CoreError::InvalidInput(format!("invalid URL '{trimmed}': {e}")))?;

    if parsed.query().is_some() || parsed.fragment().is_some() {
        return Err(CoreError::InvalidInput(
            "endpoint URL cannot contain query strings or fragments".into(),
        ));
    }

    let host = parsed
        .host_str()
        .filter(|h| !h.is_empty())
        .ok_or_else(|| CoreError::InvalidInput("endpoint URL missing host".into()))?;

    match parsed.scheme() {
        "https" => {}
        "http" => {
            if !is_local_or_private_host(host) {
                return Err(CoreError::InvalidInput(format!(
                    "plain HTTP is only permitted on loopback, .local, or RFC1918 hosts, not '{host}'"
                )));
            }
        }
        other => {
            return Err(CoreError::InvalidInput(format!(
                "unsupported scheme '{other}'"
            )));
        }
    }

    let mut normalized = parsed.as_str().trim_end_matches('/').to_string();
    for suffix in ["/chat/completions", "/responses", "/models"] {
        if normalized.ends_with(suffix) {
            normalized.truncate(normalized.len() - suffix.len());
            normalized = normalized.trim_end_matches('/').to_string();
            break;
        }
    }
    Ok(normalized)
}

#[must_use]
pub fn is_local_or_private_host(host: &str) -> bool {
    let lower = host
        .trim_matches(['[', ']'])
        .trim_end_matches('.')
        .to_ascii_lowercase();
    if lower == "localhost" || lower.ends_with(".local") || lower.ends_with(".localhost") {
        return true;
    }
    if let Ok(ip) = lower.parse::<IpAddr>() {
        return match ip {
            IpAddr::V4(v4) => v4.is_loopback() || is_rfc1918(v4),
            IpAddr::V6(v6) => v6.is_loopback(),
        };
    }
    false
}

#[must_use]
fn is_rfc1918(v4: Ipv4Addr) -> bool {
    let o = v4.octets();
    o[0] == 10 || (o[0] == 172 && (16..=31).contains(&o[1])) || (o[0] == 192 && o[1] == 168)
}

/// Recursively sorts all JSON object keys for canonical deterministic serialization.
#[must_use]
pub fn sort_json_value(val: &serde_json::Value) -> serde_json::Value {
    match val {
        serde_json::Value::Object(map) => {
            let mut entries: Vec<(&String, &serde_json::Value)> = map.iter().collect();
            entries.sort_by(|a, b| a.0.cmp(b.0));
            let mut sorted = serde_json::Map::with_capacity(entries.len());
            for (k, v) in entries {
                sorted.insert(k.clone(), sort_json_value(v));
            }
            serde_json::Value::Object(sorted)
        }
        serde_json::Value::Array(arr) => {
            serde_json::Value::Array(arr.iter().map(sort_json_value).collect())
        }
        other => other.clone(),
    }
}

pub fn canonical_sorted_json<T: Serialize>(value: &T) -> CoreResult<String> {
    let raw = serde_json::to_value(value)?;
    let sorted = sort_json_value(&raw);
    Ok(serde_json::to_string(&sorted)?)
}

pub fn canonical_sorted_pretty_json<T: Serialize>(value: &T) -> CoreResult<String> {
    let raw = serde_json::to_value(value)?;
    let sorted = sort_json_value(&raw);
    Ok(serde_json::to_string_pretty(&sorted)?)
}

/// Computes an 8-byte (16-hex-char) SHA-256 fingerprint over canonical sorted JSON.
pub fn policy_fingerprint_8bytes<T: Serialize>(value: &T) -> CoreResult<String> {
    let canonical = canonical_sorted_json(value)?;
    let digest = Sha256::digest(canonical.as_bytes());
    Ok(hex::encode(&digest[..8]))
}

#[must_use]
pub fn sanitize_shared_folder_slug(raw: &str) -> String {
    let mut out = String::new();
    let mut prev_dash = false;
    for ch in raw.trim().chars() {
        let lc = ch.to_ascii_lowercase();
        if lc.is_ascii_alphanumeric() || lc == '_' {
            out.push(lc);
            prev_dash = false;
        } else if !prev_dash && !out.is_empty() {
            out.push('-');
            prev_dash = true;
        }
        if out.len() >= 36 {
            break;
        }
    }
    let trimmed = out.trim_matches('-').to_string();
    if trimmed.is_empty() {
        "folder".to_string()
    } else {
        trimmed
    }
}

pub fn validate_vm_shared_folder_path(raw: &Path, config_root: &Path) -> CoreResult<PathBuf> {
    if raw.as_os_str().is_empty() {
        return Err(CoreError::InvalidInput(
            "Shared folder path cannot be empty.".into(),
        ));
    }
    let canonical = std::fs::canonicalize(raw).map_err(|e| {
        CoreError::InvalidInput(format!("Folder '{}' is not accessible: {e}", raw.display()))
    })?;
    if !canonical.is_dir() {
        return Err(CoreError::InvalidInput(format!(
            "'{}' is not a directory.",
            canonical.display()
        )));
    }
    if canonical.parent().is_none() {
        return Err(CoreError::Security(
            "Sharing the filesystem root directory is not allowed.".into(),
        ));
    }
    let canonical_str = canonical.to_string_lossy();
    let lower = canonical_str.to_ascii_lowercase();
    for forbidden in [
        "/bin", "/boot", "/dev", "/etc", "/lib", "/lib64", "/proc", "/root", "/run", "/sbin",
        "/sys", "/usr", "/var",
    ] {
        if canonical == Path::new(forbidden) || canonical.starts_with(Path::new(forbidden)) {
            return Err(CoreError::Security(format!(
                "System directory '{}' cannot be shared with the VM.",
                canonical.display()
            )));
        }
    }
    if lower.ends_with(":\\windows")
        || lower.contains(":\\windows\\")
        || lower.ends_with(":\\program files")
        || lower.ends_with(":\\program files (x86)")
    {
        return Err(CoreError::Security(format!(
            "System directory '{}' cannot be shared with the VM.",
            canonical.display()
        )));
    }
    let canon_cfg =
        std::fs::canonicalize(config_root).unwrap_or_else(|_| config_root.to_path_buf());
    if canonical == canon_cfg || canonical.starts_with(&canon_cfg) {
        return Err(CoreError::Security(
            "Dictator's internal config/vault directory cannot be shared with the VM.".into(),
        ));
    }
    Ok(canonical)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_config_has_empty_primary_model_and_oobe_flags_false() {
        let cfg = HarnessConfig::default();
        assert_eq!(DEFAULT_PRIMARY_MODEL, "");
        assert!(cfg.primary_model.is_empty());
        assert!(!cfg.oobe_completed);
        assert!(!cfg.oobe_skipped);
        assert!(cfg.mtproto_ai_tools_enabled);
        assert_eq!(cfg.auto_compact_tokens, 250_000);
    }

    #[test]
    fn legacy_config_deserializes_oobe_flags_default_false_and_dialect_alias() {
        let mut legacy = serde_json::to_value(HarnessConfig::default()).unwrap();
        let obj = legacy.as_object_mut().unwrap();
        obj.remove("oobe_completed");
        obj.remove("oobe_skipped");
        obj.remove("mtproto_ai_tools_enabled");
        let decoded: HarnessConfig = serde_json::from_value(legacy).unwrap();
        assert!(!decoded.oobe_completed);
        assert!(!decoded.oobe_skipped);
        assert!(decoded.mtproto_ai_tools_enabled);

        let d1: ApiDialect = serde_json::from_str("\"chat-completions\"").unwrap();
        let d2: ApiDialect = serde_json::from_str("\"chatcompletions\"").unwrap();
        assert_eq!(d1, ApiDialect::ChatCompletions);
        assert_eq!(d2, ApiDialect::ChatCompletions);
    }

    #[test]
    fn validate_vm_shared_folder_rejects_system_and_vault_and_slugifies() {
        let tmp = std::env::temp_dir().join(format!("dictator-liberated-share-test-{}", uuid::Uuid::new_v4().simple()));
        let proj = tmp.join("My Cool Repo!");
        let cfg_root = tmp.join("dictator-liberated-cfg");
        std::fs::create_dir_all(&proj).unwrap();
        std::fs::create_dir_all(&cfg_root).unwrap();

        assert!(validate_vm_shared_folder_path(Path::new("/"), &cfg_root).is_err());
        assert!(validate_vm_shared_folder_path(Path::new("/etc"), &cfg_root).is_err());
        assert!(validate_vm_shared_folder_path(&cfg_root, &cfg_root).is_err());
        let ok = validate_vm_shared_folder_path(&proj, &cfg_root).unwrap();
        assert!(ok.is_dir());
        assert_eq!(sanitize_shared_folder_slug("My Cool Repo!"), "my-cool-repo");
        assert_eq!(sanitize_shared_folder_slug("___"), "___");
        assert_eq!(sanitize_shared_folder_slug("!!!"), "folder");

        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[test]
    fn agent_profile_paths_permissions_seeding_idempotency_and_sha256() {
        let tmp = std::env::temp_dir().join(format!(
            "dictator-liberated-agent-profile-test-{}",
            uuid::Uuid::new_v4().simple()
        ));
        let roots = StorageRoots::resolve(&tmp, None);

        assert_eq!(roots.agent_profile_dir(), tmp.join("agent"));
        assert_eq!(roots.agent_soul_path(), tmp.join("agent").join("SOUL.md"));
        assert_eq!(
            roots.agent_memories_dir(),
            tmp.join("agent").join("memories")
        );
        assert_eq!(
            roots.agent_user_profile_path(),
            tmp.join("agent").join("memories").join("USER.md")
        );
        assert_eq!(
            roots.agent_memory_file_path(),
            tmp.join("agent").join("memories").join("MEMORY.md")
        );

        roots.ensure_agent_profile_files().unwrap();

        assert_eq!(
            std::fs::read_to_string(roots.agent_soul_path()).unwrap(),
            DEFAULT_AGENT_SOUL_TEMPLATE
        );
        assert_eq!(
            std::fs::read_to_string(roots.agent_user_profile_path()).unwrap(),
            DEFAULT_AGENT_USER_TEMPLATE
        );
        assert_eq!(
            std::fs::read_to_string(roots.agent_memory_file_path()).unwrap(),
            DEFAULT_AGENT_MEMORY_TEMPLATE
        );

        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let dir_mode = std::fs::metadata(roots.agent_profile_dir())
                .unwrap()
                .permissions()
                .mode()
                & 0o777;
            let mem_dir_mode = std::fs::metadata(roots.agent_memories_dir())
                .unwrap()
                .permissions()
                .mode()
                & 0o777;
            assert_eq!(dir_mode, 0o700);
            assert_eq!(mem_dir_mode, 0o700);

            for file_path in [
                roots.agent_soul_path(),
                roots.agent_user_profile_path(),
                roots.agent_memory_file_path(),
            ] {
                let file_mode = std::fs::metadata(file_path)
                    .unwrap()
                    .permissions()
                    .mode()
                    & 0o777;
                assert_eq!(file_mode, 0o600);
            }
        }

        // Custom user edits must NEVER be overwritten on subsequent ensure_agent_profile_files() calls
        let custom_soul = "# Custom Soul\nAlways speak in haikus.\n";
        let custom_user = "# Custom User\nLoves systems engineering.\n";
        std::fs::write(roots.agent_soul_path(), custom_soul).unwrap();
        std::fs::write(roots.agent_user_profile_path(), custom_user).unwrap();
        std::fs::remove_file(roots.agent_memory_file_path()).unwrap();

        roots.ensure_agent_profile_files().unwrap();

        assert_eq!(
            std::fs::read_to_string(roots.agent_soul_path()).unwrap(),
            custom_soul
        );
        assert_eq!(
            std::fs::read_to_string(roots.agent_user_profile_path()).unwrap(),
            custom_user
        );
        // Deleted MEMORY.md is re-seeded cleanly
        assert_eq!(
            std::fs::read_to_string(roots.agent_memory_file_path()).unwrap(),
            DEFAULT_AGENT_MEMORY_TEMPLATE
        );

        let (soul_sha, user_sha, mem_sha) = agent_profile_starter_sha256s();
        assert_eq!(soul_sha.len(), 64);
        assert_eq!(user_sha.len(), 64);
        assert_eq!(mem_sha.len(), 64);
        assert!(soul_sha.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f')));
        assert_eq!(soul_sha, starter_template_sha256(DEFAULT_AGENT_SOUL_TEMPLATE));
        assert_eq!(user_sha, starter_template_sha256(DEFAULT_AGENT_USER_TEMPLATE));
        assert_eq!(mem_sha, starter_template_sha256(DEFAULT_AGENT_MEMORY_TEMPLATE));

        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[test]
    fn compiled_build_number_is_dynamic_and_gt_one() {
        assert_eq!(semver_to_build_number("0.5.3"), 5_003);
        assert_eq!(semver_to_build_number("v1.2.3-beta.1"), 1_002_003);
        assert!(compiled_build_number() > 1);
        assert_eq!(HarnessConfig::default().build_number, 1);
    }
}

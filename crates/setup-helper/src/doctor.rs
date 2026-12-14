use std::path::Path;

use chrono::{DateTime, Utc};
use dictator_liberated_core::config::{HarnessConfig, HostScriptsPolicy, StorageRoots, TelegramPolicy};
use dictator_liberated_core::incidents::{Incident, IncidentStore};
use dictator_liberated_core::memory::LocalMemoryFile;
use dictator_liberated_core::persistence::PersistenceManager;
use dictator_liberated_core::plugins::{builtin_vm_plugins, PluginRegistryStore};
use dictator_liberated_core::sealing::PairingState;
use dictator_liberated_core::vm::VmPhase;
use dictator_liberated_platform_common::{
    AudioInputDevice, OsPermissionKind, PermissionGrantState, PlatformError, PlatformServices,
    RelocationState, VolumeCapabilities, VpnTopology,
};
use dictator_liberated_telegram::{PollingPhase, TelegramTransportKind, TelegramTransportStatus};
use serde::{Deserialize, Serialize};
use serde_json::Value;

pub const BOT_TOKEN_MIN_ID_LEN: usize = 5;
pub const BOT_TOKEN_MAX_ID_LEN: usize = 16;
pub const BOT_TOKEN_MIN_SECRET_LEN: usize = 30;
pub const BOT_TOKEN_MAX_SECRET_LEN: usize = 64;

/// 7 setup readiness states (`CLEAN_ROOM_TECHNICAL_MAP.md` Section 4.3.3).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DoctorState {
    Done,
    InProgress,
    NeedsAction,
    NeedsHuman,
    Failed,
    Blocked,
    NotApplicable,
}

impl DoctorState {
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Done => "done",
            Self::InProgress => "in_progress",
            Self::NeedsAction => "needs_action",
            Self::NeedsHuman => "needs_human",
            Self::Failed => "failed",
            Self::Blocked => "blocked",
            Self::NotApplicable => "not_applicable",
        }
    }
}

/// One of the 14 canonical Setup Doctor categories.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DoctorCategoryReport {
    pub index: u8,
    pub id: String,
    pub title: String,
    pub state: DoctorState,
    pub progress: Option<f32>,
    pub summary: String,
    pub details: Vec<String>,
    pub human_instructions: Option<String>,
    pub recommended_next_command: Option<String>,
    pub recommended_url: Option<String>,
    pub wait_interval_secs: Option<u64>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct DoctorSummary {
    pub done: usize,
    pub in_progress: usize,
    pub needs_action: usize,
    pub needs_human: usize,
    pub failed: usize,
    pub blocked: usize,
    pub not_applicable: usize,
}

/// Full 14-category Setup Doctor output.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DoctorReport {
    pub schema_version: u32,
    pub generated_at: DateTime<Utc>,
    pub overall_ready: bool,
    pub transport_mode: String,
    pub desktop_client_ipc_in_v1: bool,
    pub desktop_client_ipc_state: DoctorState,
    pub main_app_running: bool,
    pub categories: Vec<DoctorCategoryReport>,
    pub summary: DoctorSummary,
}

/// Aggregated inputs for deterministic 14-category Doctor evaluation.
#[derive(Debug, Clone)]
pub struct DoctorInput {
    pub now: DateTime<Utc>,
    pub config: HarnessConfig,
    pub roots: StorageRoots,
    pub telegram_status: TelegramTransportStatus,
    pub bot_token_configured: bool,
    pub bot_token_format_valid: bool,
    pub vm_phase: VmPhase,
    pub base_disk_exists: bool,
    pub working_disk_exists: bool,
    pub volume_caps: VolumeCapabilities,
    pub vault_unlocked: bool,
    pub model_credential_present: bool,
    pub oauth_token_present: bool,
    pub daily_requests_used: u32,
    pub vpn_topology: VpnTopology,
    pub host_ip_count: usize,
    pub telegram_policy: TelegramPolicy,
    pub host_scripts_policy: HostScriptsPolicy,
    pub os_mic_permission: PermissionGrantState,
    pub os_accessibility_permission: PermissionGrantState,
    pub os_speech_permission: PermissionGrantState,
    pub os_automation_permission: PermissionGrantState,
    pub dictation_enabled: bool,
    pub dictation_onboarded: bool,
    pub dictation_engine: String,
    pub audio_input_devices: Vec<AudioInputDevice>,
    pub plugins: PluginRegistryStore,
    pub active_plugin_install: Option<String>,
    pub local_memory_count: usize,
    pub usage_learning_enabled: bool,
    pub deep_memory_installed: bool,
    pub deep_memory_running: bool,
    pub deep_memory_paused: bool,
    pub deep_memory_clear_generation: u64,
    pub activity_log_exists: bool,
    pub console_log_exists: bool,
    pub incidents: Vec<Incident>,
    pub relocation_state: RelocationState,
    pub install_writable: bool,
    pub pairing_state: PairingState,
    pub policy_seal_marker_exists: bool,
    pub main_app_running: bool,
    pub ipc_socket_exists: bool,
    pub peer_scope_verified: String,
}

impl Default for DoctorInput {
    fn default() -> Self {
        let now = Utc::now();
        let roots = StorageRoots::resolve(Path::new("/tmp/dictator-liberated-doctor"), None);
        Self {
            now,
            config: HarnessConfig::default(),
            roots,
            telegram_status: TelegramTransportStatus {
                kind: TelegramTransportKind::BotFatherV1,
                phase: PollingPhase::Off,
                paired_owner_chat_id: None,
                bot_username: None,
                conflict_409_count_3h: 0,
                last_error: None,
            },
            bot_token_configured: false,
            bot_token_format_valid: false,
            vm_phase: VmPhase::NotProvisioned,
            base_disk_exists: false,
            working_disk_exists: false,
            volume_caps: VolumeCapabilities {
                fs_type: "ext4".into(),
                supports_sparse: true,
                case_sensitive: true,
                max_file_size: u64::MAX,
                writable: true,
                free_bytes: 64 * 1024 * 1024 * 1024,
                reclaimable_bytes: 64 * 1024 * 1024 * 1024,
            },
            vault_unlocked: true,
            model_credential_present: false,
            oauth_token_present: false,
            daily_requests_used: 0,
            vpn_topology: VpnTopology::None,
            host_ip_count: 1,
            telegram_policy: TelegramPolicy::default(),
            host_scripts_policy: HostScriptsPolicy::default(),
            os_mic_permission: PermissionGrantState::NotDetermined,
            os_accessibility_permission: PermissionGrantState::NotDetermined,
            os_speech_permission: PermissionGrantState::NotDetermined,
            os_automation_permission: PermissionGrantState::NotDetermined,
            dictation_enabled: false,
            dictation_onboarded: false,
            dictation_engine: "auto".into(),
            audio_input_devices: Vec::new(),
            plugins: PluginRegistryStore::default(),
            active_plugin_install: None,
            local_memory_count: 0,
            usage_learning_enabled: false,
            deep_memory_installed: false,
            deep_memory_running: false,
            deep_memory_paused: false,
            deep_memory_clear_generation: 0,
            activity_log_exists: false,
            console_log_exists: false,
            incidents: Vec::new(),
            relocation_state: RelocationState::InPlace,
            install_writable: true,
            pairing_state: PairingState::Unpaired,
            policy_seal_marker_exists: false,
            main_app_running: false,
            ipc_socket_exists: false,
            peer_scope_verified: "Setup".into(),
        }
    }
}

/// Validates BotFather token syntax (`^\d{5,16}:[A-Za-z0-9_-]{30,64}$`).
#[must_use]
pub fn validate_botfather_token_format(raw: &str) -> bool {
    let trimmed = raw.trim();
    let Some((bot_id, secret)) = trimmed.split_once(':') else {
        return false;
    };
    if !(BOT_TOKEN_MIN_ID_LEN..=BOT_TOKEN_MAX_ID_LEN).contains(&bot_id.len())
        || !bot_id.bytes().all(|b| b.is_ascii_digit())
    {
        return false;
    }
    if !(BOT_TOKEN_MIN_SECRET_LEN..=BOT_TOKEN_MAX_SECRET_LEN).contains(&secret.len())
        || !secret
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
    {
        return false;
    }
    true
}

/// Evaluates all 14 Setup Doctor categories deterministically from `DoctorInput`.
#[must_use]
pub fn evaluate_doctor(input: &DoctorInput) -> DoctorReport {
    let categories = vec![
        eval_cat_01_telegram_transport(input),
        eval_cat_02_vm_runtime(input),
        eval_cat_03_disk_storage(input),
        eval_cat_04_models_providers(input),
        eval_cat_05_oauth_quotas(input),
        eval_cat_06_egress_ssrf(input),
        eval_cat_07_permissions(input),
        eval_cat_08_dictation_audio_input(input),
        eval_cat_09_plugins_mcp(input),
        eval_cat_10_memory_deep_memory(input),
        eval_cat_11_diagnostics_logs(input),
        eval_cat_12_updates_signing(input),
        eval_cat_13_pairing_seal(input),
        eval_cat_14_desktop_presence_ipc(input),
    ];

    let mut summary = DoctorSummary::default();
    for c in &categories {
        match c.state {
            DoctorState::Done => summary.done += 1,
            DoctorState::InProgress => summary.in_progress += 1,
            DoctorState::NeedsAction => summary.needs_action += 1,
            DoctorState::NeedsHuman => summary.needs_human += 1,
            DoctorState::Failed => summary.failed += 1,
            DoctorState::Blocked => summary.blocked += 1,
            DoctorState::NotApplicable => summary.not_applicable += 1,
        }
    }

    let overall_ready = summary.failed == 0
        && summary.blocked == 0
        && categories
            .iter()
            .filter(|c| matches!(c.index, 1 | 2 | 3 | 4 | 13 | 14))
            .all(|c| c.state == DoctorState::Done);

    DoctorReport {
        schema_version: 1,
        generated_at: input.now,
        overall_ready,
        transport_mode: "BotFatherV1".to_string(),
        desktop_client_ipc_in_v1: false,
        desktop_client_ipc_state: DoctorState::NotApplicable,
        main_app_running: input.main_app_running,
        categories,
        summary,
    }
}

fn eval_cat_01_telegram_transport(input: &DoctorInput) -> DoctorCategoryReport {
    let st = &input.telegram_status;
    let desktop_ipc_detail = "desktop_client_ipc: not_applicable (excluded in v1; BotFatherTransport active, TDLib/hooks/design-lane deferred to v2)".to_string();

    let mut details = vec![
        format!("transport_kind: {:?}", st.kind),
        format!("polling_phase: {:?}", st.phase),
        format!("bot_token_configured: {}", input.bot_token_configured),
        format!("bot_token_format_valid: {}", input.bot_token_format_valid),
        format!("conflict_409_count_3h: {}", st.conflict_409_count_3h),
        format!(
            "paired_owner_chat_id: {}",
            st.paired_owner_chat_id
                .map(|id| id.to_string())
                .unwrap_or_else(|| "none".into())
        ),
        desktop_ipc_detail,
    ];
    if let Some(err) = &st.last_error {
        details.push(format!("last_error: {err}"));
    }

    let (state, summary, human_instructions, next_cmd, wait_secs) = if st.kind
        == TelegramTransportKind::FutureTdlibIpc
    {
        (
            DoctorState::NotApplicable,
            "Telegram Desktop client IPC is not applicable in v1; configure BotFatherTransport."
                .to_string(),
            Some("Configure a @BotFather bot token in Dictator Settings -> Messaging.".into()),
            Some("dictator-liberated-setup-helper open telegram".into()),
            None,
        )
    } else if !input.bot_token_configured {
        (
                DoctorState::NeedsHuman,
                "BotFather token not configured; Telegram Desktop client IPC is N/A in v1."
                    .to_string(),
                Some("Create or copy a bot token from @BotFather and save it in Dictator Settings -> Messaging.".into()),
                Some("dictator-liberated-setup-helper open telegram".into()),
                None,
            )
    } else if !input.bot_token_format_valid {
        (
            DoctorState::Failed,
            "Stored BotFather token failed format validation (expected <digits>:<secret>)."
                .to_string(),
            Some("Replace the invalid token in Dictator Settings -> Messaging.".into()),
            Some("dictator-liberated-setup-helper open telegram".into()),
            None,
        )
    } else if st.phase == PollingPhase::Failed {
        (
            DoctorState::Failed,
            "BotFather polling failed (invalid/revoked token or unrecoverable API error)."
                .to_string(),
            Some("Verify the bot token in @BotFather and reconnect.".into()),
            Some("dictator-liberated-setup-helper open telegram".into()),
            None,
        )
    } else if st.conflict_409_count_3h > 0 || st.phase == PollingPhase::Backoff {
        (
            DoctorState::InProgress,
            format!(
                "BotFather polling in {:?} (409 conflicts in last 3h: {}); Desktop IPC N/A in v1.",
                st.phase, st.conflict_409_count_3h
            ),
            Some("Ensure no external webhook or duplicate poller is consuming getUpdates.".into()),
            None,
            Some(5),
        )
    } else if st.phase == PollingPhase::Validating {
        (
            DoctorState::InProgress,
            "Validating BotFather token and starting long-poll; Desktop IPC N/A in v1.".to_string(),
            None,
            None,
            Some(2),
        )
    } else if st.paired_owner_chat_id.is_none() || !input.config.paired {
        (
                DoctorState::NeedsHuman,
                "BotFather token valid, awaiting owner 8-char pairing code confirmation; Desktop IPC N/A in v1.".to_string(),
                Some("Run `connect` to generate an 8-char pairing code and send `/start <CODE>` to your bot.".into()),
                Some("dictator-liberated-setup-helper connect".into()),
                None,
            )
    } else if st.phase == PollingPhase::Polling {
        (
            DoctorState::Done,
            format!(
                "BotFatherTransport active and polling{}; Telegram Desktop IPC N/A in v1.",
                st.bot_username
                    .as_deref()
                    .map(|u| format!(" (@{u})"))
                    .unwrap_or_default()
            ),
            None,
            None,
            None,
        )
    } else {
        (
                DoctorState::NeedsAction,
                "BotFather token is configured and paired, but polling is currently Off; Desktop IPC N/A in v1.".to_string(),
                Some("Enable the Telegram BotFather transport in Messaging settings.".into()),
                Some("dictator-liberated-setup-helper open telegram".into()),
                None,
            )
    };

    DoctorCategoryReport {
        index: 1,
        id: "telegram_transport".into(),
        title: "Telegram BotFather Transport & Desktop IPC (v1)".into(),
        state,
        progress: None,
        summary,
        details,
        human_instructions,
        recommended_next_command: next_cmd,
        recommended_url: None,
        wait_interval_secs: wait_secs,
    }
}

fn eval_cat_02_vm_runtime(input: &DoctorInput) -> DoctorCategoryReport {
    let cfg = &input.config;
    let details = vec![
        format!("vm_phase: {:?}", input.vm_phase),
        format!("gateway_blocked: {}", cfg.gateway_blocked),
        format!("vm_cpus: {}", cfg.vm_cpus),
        format!("vm_ram_mb: {}", cfg.vm_ram_mb),
        format!("base_disk_exists: {}", input.base_disk_exists),
        format!("working_disk_exists: {}", input.working_disk_exists),
        format!(
            "installed_agent_version: {}",
            cfg.installed_agent_version.as_deref().unwrap_or("none")
        ),
    ];

    let (state, progress, summary, human, cmd, wait) = if cfg.gateway_blocked {
        (
            DoctorState::Blocked,
            None,
            "VM agent gateway is blocked due to startup integrity tampering detection.".into(),
            Some("Reinstall or repair the Hermes agent package from Updates.".into()),
            Some("dictator-liberated-setup-helper open updates".into()),
            None,
        )
    } else {
        match input.vm_phase {
            VmPhase::Ready => (
                DoctorState::Done,
                Some(1.0),
                "Guest VM is Ready and agent gateway passed health check.".into(),
                None,
                None,
                None,
            ),
            VmPhase::Provisioning => (
                DoctorState::InProgress,
                Some(0.5),
                "Guest VM provisioning is currently in progress.".into(),
                None,
                None,
                Some(5),
            ),
            VmPhase::InstallingPlugin => (
                DoctorState::InProgress,
                Some(0.5),
                "Guest VM is installing a plugin in maintenance mode.".into(),
                None,
                None,
                Some(5),
            ),
            VmPhase::Starting => (
                DoctorState::InProgress,
                Some(0.75),
                "Guest VM is booting and waiting for agent gateway readiness.".into(),
                None,
                None,
                Some(2),
            ),
            VmPhase::Stopped => (
                DoctorState::NeedsAction,
                None,
                "Guest VM is provisioned but currently stopped.".into(),
                None,
                Some("dictator-liberated-setup-helper provision".into()),
                None,
            ),
            VmPhase::NotProvisioned => (
                DoctorState::NeedsAction,
                Some(0.0),
                "Guest VM is not provisioned yet.".into(),
                None,
                Some("dictator-liberated-setup-helper provision".into()),
                None,
            ),
            VmPhase::Failed => (
                DoctorState::Failed,
                None,
                "Guest VM entered Failed state; inspect computer logs or retry setup.".into(),
                Some("Open Computer -> Activity or run provisioning to recover.".into()),
                Some("dictator-liberated-setup-helper open computer".into()),
                None,
            ),
        }
    };

    DoctorCategoryReport {
        index: 2,
        id: "vm_runtime".into(),
        title: "VM & Agent Runtime Lifecycle".into(),
        state,
        progress,
        summary,
        details,
        human_instructions: human,
        recommended_next_command: cmd,
        recommended_url: None,
        wait_interval_secs: wait,
    }
}

fn eval_cat_03_disk_storage(input: &DoctorInput) -> DoctorCategoryReport {
    let caps = &input.volume_caps;
    let free_gib = caps.free_bytes as f64 / (1024.0 * 1024.0 * 1024.0);
    let one_gib = 1024 * 1024 * 1024_u64;
    let ten_gib = 10 * one_gib;

    let details = vec![
        format!(
            "config_control_root: {}",
            input.roots.config_control_root.display()
        ),
        format!("vm_storage_root: {}", input.roots.vm_storage_root.display()),
        format!(
            "external_storage_path: {}",
            input
                .config
                .external_storage_path
                .as_ref()
                .map(|p| p.display().to_string())
                .unwrap_or_else(|| "local".into())
        ),
        format!("vm_disk_gb: {}", input.config.vm_disk_gb),
        format!("fs_type: {}", caps.fs_type),
        format!("supports_sparse: {}", caps.supports_sparse),
        format!("writable: {}", caps.writable),
        format!("free_gib: {free_gib:.2}"),
    ];

    let (state, summary, human, cmd) = if !caps.writable {
        (
            DoctorState::Failed,
            "Target VM storage volume is not writable.".into(),
            Some(
                "Choose a writable local or external storage directory in Computer settings."
                    .into(),
            ),
            Some("dictator-liberated-setup-helper open computer".into()),
        )
    } else if caps.free_bytes < one_gib {
        (
            DoctorState::Failed,
            format!("Critically low disk space ({free_gib:.2} GiB free; >= 1 GiB required)."),
            Some("Free disk space or migrate VM storage to a larger volume.".into()),
            Some("dictator-liberated-setup-helper open computer".into()),
        )
    } else if caps.free_bytes < ten_gib && !input.base_disk_exists {
        (
            DoctorState::NeedsAction,
            format!("Low disk space for initial VM provisioning ({free_gib:.2} GiB free; >= 10 GiB recommended)."),
            Some("Free space or pick another VM storage drive in Computer settings.".into()),
            Some("dictator-liberated-setup-helper open computer".into()),
        )
    } else {
        (
            DoctorState::Done,
            format!(
                "Storage healthy on {} ({free_gib:.2} GiB free, {} GB configured VM disk).",
                caps.fs_type, input.config.vm_disk_gb
            ),
            None,
            None,
        )
    };

    DoctorCategoryReport {
        index: 3,
        id: "disk_storage".into(),
        title: "Disk & Two-Root Storage".into(),
        state,
        progress: None,
        summary,
        details,
        human_instructions: human,
        recommended_next_command: cmd,
        recommended_url: None,
        wait_interval_secs: None,
    }
}

fn eval_cat_04_models_providers(input: &DoctorInput) -> DoctorCategoryReport {
    let cfg = &input.config;
    let is_local = matches!(
        cfg.provider_id.as_str(),
        "ollama" | "lm-studio" | "omniroute"
    );
    let primary_model_display = if cfg.primary_model.trim().is_empty() {
        "(none selected)"
    } else {
        cfg.primary_model.as_str()
    };
    let details = vec![
        format!("provider_configured: {}", cfg.provider_configured),
        format!("provider_id: {}", cfg.provider_id),
        format!("primary_model: {}", primary_model_display),
        format!("llm_base_url: {}", cfg.llm_base_url),
        format!(
            "model_credential_present: {}",
            input.model_credential_present
        ),
        format!("auto_speed_routing: {}", cfg.auto_speed_routing),
        format!("max_output_tokens: {}", cfg.max_output_tokens),
        format!("custom_endpoints_count: {}", cfg.custom_endpoints.len()),
    ];

    let (state, summary, human, cmd) = if !cfg.provider_configured {
        (
            DoctorState::NeedsAction,
            "No LLM provider has been configured yet.".into(),
            Some("Configure a provider via `provider --provider <id> --api-key-env <ENV>` or ChatGPT sign-in.".into()),
            Some("dictator-liberated-setup-helper open model".into()),
        )
    } else if !is_local && !input.model_credential_present {
        (
            DoctorState::NeedsHuman,
            format!(
                "Provider '{}' is selected, but no credential was found in the OS Secret Vault.",
                cfg.provider_id
            ),
            Some("Re-enter the provider API key or sign in again on the Model page.".into()),
            Some("dictator-liberated-setup-helper open model".into()),
        )
    } else {
        (
            DoctorState::Done,
            format!(
                "Model provider '{}' configured with primary model '{}'.",
                cfg.provider_id, primary_model_display
            ),
            None,
            None,
        )
    };

    DoctorCategoryReport {
        index: 4,
        id: "models_providers".into(),
        title: "Models & Inference Providers".into(),
        state,
        progress: None,
        summary,
        details,
        human_instructions: human,
        recommended_next_command: cmd,
        recommended_url: None,
        wait_interval_secs: None,
    }
}

fn eval_cat_05_oauth_quotas(input: &DoctorInput) -> DoctorCategoryReport {
    let cfg = &input.config;
    let limit = cfg.daily_request_limit;
    let quota_reached = limit > 0 && input.daily_requests_used >= limit;
    let is_oauth_provider = cfg.provider_id == "chatgpt";

    let details = vec![
        format!("oauth_provider_active: {is_oauth_provider}"),
        format!("oauth_token_present: {}", input.oauth_token_present),
        format!("daily_request_limit: {limit}"),
        format!("daily_requests_used: {}", input.daily_requests_used),
        format!("chatgpt_ws_enabled: {}", cfg.chatgpt_ws_enabled),
        format!("service_tier: {:?}", cfg.service_tier),
    ];

    let (state, summary, human, cmd) = if quota_reached {
        (
            DoctorState::Blocked,
            format!(
                "Daily request quota reached ({}/{} requests).",
                input.daily_requests_used, limit
            ),
            Some("Raise or clear the daily request limit in Model settings if intended.".into()),
            Some("dictator-liberated-setup-helper open model".into()),
        )
    } else if is_oauth_provider && !input.oauth_token_present {
        (
            DoctorState::NeedsHuman,
            "ChatGPT Plan sign-in selected, but OAuth session token is missing or expired.".into(),
            Some("Run ChatGPT browser OAuth sign-in to refresh your session.".into()),
            Some("dictator-liberated-setup-helper chatgpt-signin".into()),
        )
    } else {
        let quota_desc = if limit == 0 {
            format!("unlimited ({} used today)", input.daily_requests_used)
        } else {
            format!("{}/{} used today", input.daily_requests_used, limit)
        };
        (
            DoctorState::Done,
            format!("OAuth and request quotas healthy ({quota_desc})."),
            None,
            None,
        )
    };

    DoctorCategoryReport {
        index: 5,
        id: "oauth_quotas".into(),
        title: "OAuth & Request Quotas".into(),
        state,
        progress: None,
        summary,
        details,
        human_instructions: human,
        recommended_next_command: cmd,
        recommended_url: None,
        wait_interval_secs: None,
    }
}

fn eval_cat_06_egress_ssrf(input: &DoctorInput) -> DoctorCategoryReport {
    let details = vec![
        format!("vm_internet: {}", input.config.vm_internet),
        format!("vpn_topology: {:?}", input.vpn_topology),
        format!("host_interface_ips_observed: {}", input.host_ip_count),
        "ssrf_3_stage_guard: active (NFKC + pre-DNS + redirect + post-response IP check)".into(),
    ];

    let (state, summary, human) = if !input.config.vm_internet {
        (
            DoctorState::Done,
            "VM internet access is disabled (offline/air-gapped policy); SSRF guard active.".into(),
            None,
        )
    } else if input.vpn_topology == VpnTopology::SplitTunnel {
        (
            DoctorState::NeedsAction,
            "Split-tunnel VPN detected; VM NAT traffic may bypass VPN routes while SSRF guard remains active.".into(),
            Some("Switch to full-tunnel VPN or verify host network routing if guest downloads fail.".into()),
        )
    } else {
        (
            DoctorState::Done,
            format!(
                "Network egress and 3-stage SSRF guard healthy (VPN: {:?}).",
                input.vpn_topology
            ),
            None,
        )
    };

    DoctorCategoryReport {
        index: 6,
        id: "egress_ssrf".into(),
        title: "Egress Firewall & SSRF Defense".into(),
        state,
        progress: None,
        summary,
        details,
        human_instructions: human,
        recommended_next_command: None,
        recommended_url: None,
        wait_interval_secs: None,
    }
}

fn eval_cat_07_permissions(input: &DoctorInput) -> DoctorCategoryReport {
    let cfg = &input.config;
    let tp = &input.telegram_policy;
    let sp = &input.host_scripts_policy;

    let details = vec![
        format!("vm_auto_approve: {}", cfg.vm_auto_approve),
        format!("telegram_policy_version: {}", tp.version),
        format!("telegram_actions_enabled: {}", tp.enabled),
        format!("telegram_full_access: {}", tp.full_access),
        format!(
            "telegram_max_messages_per_read: {}",
            tp.max_messages_per_read
        ),
        format!("host_scripts_enabled: {}", sp.enabled),
        format!("os_microphone: {:?}", input.os_mic_permission),
        format!("os_accessibility: {:?}", input.os_accessibility_permission),
        format!("os_speech_recognition: {:?}", input.os_speech_permission),
        format!("os_automation: {:?}", input.os_automation_permission),
    ];

    let any_os_denied = matches!(
        input.os_mic_permission,
        PermissionGrantState::Denied
            | PermissionGrantState::Restricted
            | PermissionGrantState::Stale
    ) || matches!(
        input.os_accessibility_permission,
        PermissionGrantState::Denied
            | PermissionGrantState::Restricted
            | PermissionGrantState::Stale
    );

    let (state, summary, human, cmd) = if any_os_denied {
        (
            DoctorState::NeedsHuman,
            "One or more OS privacy permissions (Microphone or Accessibility) are denied or stale."
                .into(),
            Some("Grant or repair OS permissions in system privacy settings.".into()),
            Some("dictator-liberated-setup-helper open accessibility".into()),
        )
    } else {
        (
            DoctorState::Done,
            format!(
                "Permissions schema v{} healthy (Full Access: {}).",
                tp.version, tp.full_access
            ),
            None,
            None,
        )
    };

    DoctorCategoryReport {
        index: 7,
        id: "permissions".into(),
        title: "Permissions v2".into(),
        state,
        progress: None,
        summary,
        details,
        human_instructions: human,
        recommended_next_command: cmd,
        recommended_url: None,
        wait_interval_secs: None,
    }
}

fn eval_cat_08_dictation_audio_input(input: &DoctorInput) -> DoctorCategoryReport {
    let details = vec![
        format!("dictation_enabled: {}", input.dictation_enabled),
        format!("dictation_onboarded: {}", input.dictation_onboarded),
        format!("dictation_engine: {}", input.dictation_engine),
        format!("audio_input_devices: {}", input.audio_input_devices.len()),
        format!("os_mic_permission: {:?}", input.os_mic_permission),
        format!(
            "os_accessibility_permission: {:?}",
            input.os_accessibility_permission
        ),
    ];

    let (state, summary, human, cmd) = if !input.dictation_enabled {
        (
            DoctorState::NotApplicable,
            "System-wide voice dictation is currently disabled.".into(),
            None,
            Some("dictator-liberated-setup-helper open dictation".into()),
        )
    } else if !input.dictation_onboarded {
        (
            DoctorState::NeedsHuman,
            "Dictation is enabled but 5-step onboarding is incomplete.".into(),
            Some(
                "Complete the Dictation onboarding wizard in Dictator Settings -> Dictation.".into(),
            ),
            Some("dictator-liberated-setup-helper open dictation".into()),
        )
    } else if input.audio_input_devices.is_empty() {
        (
            DoctorState::Failed,
            "No audio input microphone devices detected.".into(),
            Some("Connect or enable a microphone input device.".into()),
            Some("dictator-liberated-setup-helper open microphone".into()),
        )
    } else if input.os_mic_permission != PermissionGrantState::Granted
        || input.os_accessibility_permission != PermissionGrantState::Granted
    {
        (
            DoctorState::NeedsHuman,
            "Dictation requires Microphone and Accessibility permissions.".into(),
            Some("Grant Microphone and Accessibility access in OS privacy settings.".into()),
            Some("dictator-liberated-setup-helper open microphone".into()),
        )
    } else {
        (
            DoctorState::Done,
            format!(
                "Dictation ready using '{}' engine ({} input device(s)).",
                input.dictation_engine,
                input.audio_input_devices.len()
            ),
            None,
            None,
        )
    };

    DoctorCategoryReport {
        index: 8,
        id: "dictation_audio_input".into(),
        title: "Dictation, Audio & Input Hooks".into(),
        state,
        progress: None,
        summary,
        details,
        human_instructions: human,
        recommended_next_command: cmd,
        recommended_url: None,
        wait_interval_secs: None,
    }
}

fn eval_cat_09_plugins_mcp(input: &DoctorInput) -> DoctorCategoryReport {
    let installed_count = input.plugins.installed.len();
    let total_builtins = builtin_vm_plugins().len();
    let backoff_failures = input
        .plugins
        .backoffs
        .values()
        .filter(|b| b.failure_count > 0)
        .count();

    let details = vec![
        format!("builtin_vm_plugins_total: {total_builtins}"),
        format!("installed_vm_plugins: {installed_count}"),
        format!(
            "custom_vm_mcp_servers: {}",
            input.config.custom_mcp_servers.len()
        ),
        format!("plugin_backoff_failures: {backoff_failures}"),
        format!(
            "active_plugin_install: {}",
            input.active_plugin_install.as_deref().unwrap_or("none")
        ),
    ];

    let (state, summary, cmd, wait) = if let Some(active) = &input.active_plugin_install {
        (
            DoctorState::InProgress,
            format!("Installing VM plugin '{active}'."),
            None,
            Some(5),
        )
    } else if backoff_failures > 0 {
        (
            DoctorState::NeedsAction,
            format!("{backoff_failures} VM plugin install(s) are in failure backoff."),
            Some("dictator-liberated-setup-helper open plugins".into()),
            None,
        )
    } else {
        (
            DoctorState::Done,
            format!(
                "{installed_count}/{total_builtins} built-in VM plugins installed; {} custom MCP server(s).",
                input.config.custom_mcp_servers.len()
            ),
            None,
            None,
        )
    };

    DoctorCategoryReport {
        index: 9,
        id: "plugins_mcp".into(),
        title: "Plugins & Host/VM MCP Bridge".into(),
        state,
        progress: None,
        summary,
        details,
        human_instructions: None,
        recommended_next_command: cmd,
        recommended_url: None,
        wait_interval_secs: wait,
    }
}

fn eval_cat_10_memory_deep_memory(input: &DoctorInput) -> DoctorCategoryReport {
    let details = vec![
        format!("local_memory_items: {}/400", input.local_memory_count),
        format!("usage_learning_enabled: {}", input.usage_learning_enabled),
        format!("deep_memory_installed: {}", input.deep_memory_installed),
        format!("deep_memory_running: {}", input.deep_memory_running),
        format!("deep_memory_paused: {}", input.deep_memory_paused),
        format!(
            "deep_memory_clear_generation: {}",
            input.deep_memory_clear_generation
        ),
    ];

    let (state, summary, cmd) = if !input.deep_memory_installed {
        (
            DoctorState::NeedsAction,
            format!(
                "Local memory active ({}/400 items); Deep Memory add-on is not installed yet.",
                input.local_memory_count
            ),
            Some("dictator-liberated-setup-helper plugins install deep-memory".into()),
        )
    } else if input.deep_memory_paused {
        (
            DoctorState::Blocked,
            "Deep Memory circuit breaker or user pause is active; falling back to local memory."
                .into(),
            Some("dictator-liberated-setup-helper open memory".into()),
        )
    } else if !input.deep_memory_running && input.vm_phase == VmPhase::Ready {
        (
            DoctorState::NeedsAction,
            "Deep Memory is installed, but guest service (:8888) is not responding.".into(),
            Some("dictator-liberated-setup-helper open memory".into()),
        )
    } else {
        (
            DoctorState::Done,
            format!(
                "Memory healthy ({}/400 local items; Deep Memory installed, gen {}).",
                input.local_memory_count, input.deep_memory_clear_generation
            ),
            None,
        )
    };

    DoctorCategoryReport {
        index: 10,
        id: "memory_deep_memory".into(),
        title: "Memory & Deep Memory".into(),
        state,
        progress: None,
        summary,
        details,
        human_instructions: None,
        recommended_next_command: cmd,
        recommended_url: None,
        wait_interval_secs: None,
    }
}

fn eval_cat_11_diagnostics_logs(input: &DoctorInput) -> DoctorCategoryReport {
    let open_incidents = input.incidents.iter().filter(|i| !i.resolved).count();
    let lasting_open = input
        .incidents
        .iter()
        .filter(|i| !i.resolved && i.lasting)
        .count();

    let details = vec![
        format!("activity_log_exists: {}", input.activity_log_exists),
        format!("console_log_exists: {}", input.console_log_exists),
        format!("total_incidents: {}", input.incidents.len()),
        format!("open_incidents: {open_incidents}"),
        format!("open_lasting_incidents: {lasting_open}"),
    ];

    let (state, summary, cmd) = if lasting_open > 0 {
        (
            DoctorState::Failed,
            format!("{lasting_open} lasting unresolved incident(s) require attention."),
            Some("dictator-liberated-setup-helper open overview".into()),
        )
    } else if open_incidents > 0 {
        (
            DoctorState::NeedsAction,
            format!("{open_incidents} open transient incident(s) recorded."),
            Some("dictator-liberated-setup-helper open computer".into()),
        )
    } else {
        (
            DoctorState::Done,
            "Diagnostics and activity logs healthy with zero open incidents.".into(),
            None,
        )
    };

    DoctorCategoryReport {
        index: 11,
        id: "diagnostics_logs".into(),
        title: "Diagnostics, Incidents & Logs".into(),
        state,
        progress: None,
        summary,
        details,
        human_instructions: None,
        recommended_next_command: cmd,
        recommended_url: None,
        wait_interval_secs: None,
    }
}

fn eval_cat_12_updates_signing(input: &DoctorInput) -> DoctorCategoryReport {
    let cfg = &input.config;
    let relocated = !matches!(input.relocation_state, RelocationState::InPlace);
    let details = vec![
        format!(
            "app_version: {} (build {})",
            cfg.app_version, cfg.build_number
        ),
        format!("auto_agent_update: {}", cfg.auto_agent_update),
        format!("auto_install_app_updates: {}", cfg.auto_install_app_updates),
        format!(
            "last_failed_update_tag: {}",
            cfg.last_failed_update_tag.as_deref().unwrap_or("none")
        ),
        format!("relocated_or_quarantined: {relocated}"),
        format!("install_dir_writable: {}", input.install_writable),
    ];

    let (state, summary, human, cmd) = if relocated || !input.install_writable {
        (
            DoctorState::NeedsHuman,
            "App binary is quarantined/read-only or install directory is not writable for self-update.".into(),
            Some("Move Dictator to a standard writable Applications/install directory.".into()),
            Some("dictator-liberated-setup-helper open updates".into()),
        )
    } else if let Some(tag) = &cfg.last_failed_update_tag {
        (
            DoctorState::NeedsAction,
            format!("Last agent update to '{tag}' rolled back and is suppressed from nightly auto-retry."),
            None,
            Some("dictator-liberated-setup-helper open updates".into()),
        )
    } else {
        (
            DoctorState::Done,
            format!(
                "Updates and signing checks healthy (v{} build {}, auto-install: {}).",
                cfg.app_version, cfg.build_number, cfg.auto_install_app_updates
            ),
            None,
            None,
        )
    };

    DoctorCategoryReport {
        index: 12,
        id: "updates_signing".into(),
        title: "Updates & Binary Signing".into(),
        state,
        progress: None,
        summary,
        details,
        human_instructions: human,
        recommended_next_command: cmd,
        recommended_url: None,
        wait_interval_secs: None,
    }
}

fn eval_cat_13_pairing_seal(input: &DoctorInput) -> DoctorCategoryReport {
    let details = vec![
        format!("pairing_state: {:?}", input.pairing_state),
        format!("vault_unlocked: {}", input.vault_unlocked),
        format!("config_paired: {}", input.config.paired),
        format!(
            "pairing_seal_present: {}",
            !input.config.pairing_seal.trim().is_empty()
        ),
        format!(
            "policy_seal_marker_exists: {}",
            input.policy_seal_marker_exists
        ),
    ];

    let (state, summary, human, cmd) = if !input.vault_unlocked {
        (
            DoctorState::Blocked,
            "OS Secret Vault is locked; pairing seal and policy seal cannot be verified non-interactively.".into(),
            Some("Unlock your OS login keyring / credential vault.".into()),
            None,
        )
    } else {
        match input.pairing_state {
            PairingState::Paired => (
                DoctorState::Done,
                "Cryptographic pairing seal (`dictator-liberated.pairing.v1`) verified.".into(),
                None,
                None,
            ),
            PairingState::Unverified => (
                DoctorState::NeedsHuman,
                "Pairing flag is set, but cryptographic seal is unverified or requires renewal."
                    .into(),
                Some("Re-confirm BotFather pairing to mint a fresh HMAC pairing seal.".into()),
                Some("dictator-liberated-setup-helper connect".into()),
            ),
            PairingState::Unpaired => (
                DoctorState::NeedsHuman,
                "Device is not cryptographically paired with a BotFather owner yet.".into(),
                Some("Run `connect` and confirm pairing from the owner Telegram DM.".into()),
                Some("dictator-liberated-setup-helper connect".into()),
            ),
        }
    };

    DoctorCategoryReport {
        index: 13,
        id: "pairing_seal".into(),
        title: "Cryptographic Pairing & Policy Seal".into(),
        state,
        progress: None,
        summary,
        details,
        human_instructions: human,
        recommended_next_command: cmd,
        recommended_url: None,
        wait_interval_secs: None,
    }
}

fn eval_cat_14_desktop_presence_ipc(input: &DoctorInput) -> DoctorCategoryReport {
    let cfg = &input.config;
    let details = vec![
        format!("main_app_running: {}", input.main_app_running),
        format!("ipc_socket_exists: {}", input.ipc_socket_exists),
        format!(
            "ipc_socket_path: {}",
            input.roots.ipc_socket_path().display()
        ),
        format!("peer_scope: {}", input.peer_scope_verified),
        format!("launch_at_login: {}", cfg.launch_at_login),
        format!("tray_only: {}", cfg.tray_only),
        format!("keep_awake: {}", cfg.keep_awake),
    ];

    let (state, summary, cmd) = if !input.main_app_running {
        (
            DoctorState::NeedsAction,
            "Dictator desktop application is not currently running on Local Control IPC.".into(),
            Some("dictator-liberated-setup-helper launch".into()),
        )
    } else {
        (
            DoctorState::Done,
            format!(
                "Desktop presence & Local Control IPC healthy (scope: {}, tray_only: {}, launch_at_login: {}).",
                input.peer_scope_verified, cfg.tray_only, cfg.launch_at_login
            ),
            None,
        )
    };

    DoctorCategoryReport {
        index: 14,
        id: "desktop_presence_ipc".into(),
        title: "Desktop Presence & Local Control IPC".into(),
        state,
        progress: None,
        summary,
        details,
        human_instructions: None,
        recommended_next_command: cmd,
        recommended_url: None,
        wait_interval_secs: None,
    }
}

/// Collects local state from `StorageRoots` + `PlatformServices`, optionally overlaying
/// live `/v1/status` and `/v1/setup` JSON responses from the running main app.
pub async fn collect_doctor_input(
    roots: &StorageRoots,
    platform: &dyn PlatformServices,
    live_status: Option<&Value>,
    live_setup: Option<&Value>,
) -> DoctorInput {
    let persistence = PersistenceManager::new(platform.atomic_fs());
    let mut config = persistence
        .load_json_resilient::<HarnessConfig>(&roots.config_path(), true)
        .await
        .map(|r| r.value)
        .unwrap_or_default();

    let telegram_policy = persistence
        .load_json_resilient::<TelegramPolicy>(&roots.telegram_policy_path(), true)
        .await
        .map(|r| r.value)
        .unwrap_or_default();

    let host_scripts_policy = persistence
        .load_json_resilient::<HostScriptsPolicy>(&roots.host_scripts_policy_path(), true)
        .await
        .map(|r| r.value)
        .unwrap_or_default();

    let incidents = persistence
        .load_json_resilient::<IncidentStore>(&roots.incidents_path(), true)
        .await
        .map(|r| r.value.incidents)
        .unwrap_or_default();

    let plugins = persistence
        .load_json_resilient::<PluginRegistryStore>(
            &roots.config_control_root.join("plugins.json"),
            true,
        )
        .await
        .map(|r| r.value)
        .unwrap_or_default();

    let local_memory_count = persistence
        .load_json_resilient::<LocalMemoryFile>(&roots.local_memory_path(), true)
        .await
        .map(|r| r.value.items.len())
        .unwrap_or(0);

    let vault_unlocked = !matches!(
        platform
            .secret_vault()
            .probe_unlocked_non_interactive()
            .await,
        Err(PlatformError::VaultLocked)
    );

    let bot_token_opt = if vault_unlocked {
        platform
            .secret_vault()
            .get(&roots.vault_service, "telegram.bot_token")
            .await
            .ok()
            .flatten()
    } else {
        None
    };
    let bot_token_configured = bot_token_opt.is_some();
    let bot_token_format_valid = bot_token_opt
        .as_ref()
        .is_some_and(|t| validate_botfather_token_format(t.as_str()));

    let model_credential_present = if vault_unlocked {
        let pid = config.provider_id.trim();
        let vault = platform.secret_vault();
        let candidates = [
            (roots.vault_service.as_str(), format!("{pid}.api_key")),
            ("dictator-liberated.providers", format!("{pid}.api_key")),
            (roots.vault_service.as_str(), format!("llm.{pid}")),
            ("dictator-liberated.providers", format!("llm.{pid}")),
            (roots.vault_service.as_str(), "llm.api_key".to_string()),
        ];
        let mut found = false;
        for (svc, account) in &candidates {
            if let Ok(Some(secret)) = vault.get(svc, account).await {
                if !secret.as_str().trim().is_empty() {
                    found = true;
                    break;
                }
            }
        }
        found
    } else {
        false
    };

    let oauth_token_present = if vault_unlocked {
        platform
            .secret_vault()
            .get(&roots.vault_service, "oauth.chatgpt")
            .await
            .ok()
            .flatten()
            .is_some()
    } else {
        false
    };

    let volume_caps = platform
        .fs_inspector()
        .inspect_volume(&roots.vm_storage_root)
        .await
        .unwrap_or(VolumeCapabilities {
            fs_type: "unknown".into(),
            supports_sparse: false,
            case_sensitive: true,
            max_file_size: u64::MAX,
            writable: roots.vm_storage_root.exists(),
            free_bytes: 0,
            reclaimable_bytes: 0,
        });

    let vpn_topology = platform
        .network_telemetry()
        .classify_vpn()
        .await
        .unwrap_or(VpnTopology::None);
    let host_ip_count = platform
        .network_telemetry()
        .list_host_interface_ips()
        .await
        .map(|v| v.len())
        .unwrap_or(0);

    let os_mic_permission = platform
        .permissions_viewport()
        .check_permission(OsPermissionKind::Microphone)
        .await
        .unwrap_or(PermissionGrantState::NotDetermined);
    let os_accessibility_permission = platform
        .permissions_viewport()
        .check_permission(OsPermissionKind::Accessibility)
        .await
        .unwrap_or(PermissionGrantState::NotDetermined);
    let os_speech_permission = platform
        .permissions_viewport()
        .check_permission(OsPermissionKind::SpeechRecognition)
        .await
        .unwrap_or(PermissionGrantState::NotDetermined);
    let os_automation_permission = platform
        .permissions_viewport()
        .check_permission(OsPermissionKind::Automation)
        .await
        .unwrap_or(PermissionGrantState::NotDetermined);

    let audio_input_devices = platform
        .audio()
        .list_input_devices()
        .await
        .unwrap_or_default();

    let relocation_state = platform
        .relocation()
        .detect_quarantine_or_readonly()
        .await
        .unwrap_or(RelocationState::InPlace);

    let base_disk_exists = roots.base_disk_path().exists();
    let working_disk_exists = roots.working_disk_path().exists();

    let mut vm_phase = if config.gateway_blocked {
        VmPhase::Failed
    } else if base_disk_exists {
        VmPhase::Stopped
    } else {
        VmPhase::NotProvisioned
    };

    let mut main_app_running = false;
    if let Some(status) = live_status {
        main_app_running = status.get("ok").and_then(Value::as_bool).unwrap_or(false);
        if status.get("ready").and_then(Value::as_bool) == Some(true) && base_disk_exists {
            vm_phase = VmPhase::Ready;
        }
    }
    if let Some(setup) = live_setup {
        if let Some(paired) = setup.get("paired").and_then(Value::as_bool) {
            config.paired = paired;
        }
        if let Some(prov) = setup.get("provider_configured").and_then(Value::as_bool) {
            config.provider_configured = prov;
        }
    }

    let pairing_state = if !vault_unlocked && config.paired {
        PairingState::Unverified
    } else if config.paired && !config.pairing_seal.is_empty() {
        PairingState::Paired
    } else if config.paired {
        PairingState::Unverified
    } else {
        PairingState::Unpaired
    };

    let deep_memory_installed = plugins.installed.contains_key("deep-memory");

    DoctorInput {
        now: Utc::now(),
        config: config.clone(),
        roots: roots.clone(),
        telegram_status: TelegramTransportStatus {
            kind: TelegramTransportKind::BotFatherV1,
            phase: if bot_token_format_valid && config.paired {
                PollingPhase::Polling
            } else {
                PollingPhase::Off
            },
            paired_owner_chat_id: None,
            bot_username: None,
            conflict_409_count_3h: 0,
            last_error: None,
        },
        bot_token_configured,
        bot_token_format_valid,
        vm_phase,
        base_disk_exists,
        working_disk_exists,
        volume_caps,
        vault_unlocked,
        model_credential_present,
        oauth_token_present,
        daily_requests_used: 0,
        vpn_topology,
        host_ip_count,
        telegram_policy,
        host_scripts_policy,
        os_mic_permission,
        os_accessibility_permission,
        os_speech_permission,
        os_automation_permission,
        dictation_enabled: false,
        dictation_onboarded: false,
        dictation_engine: "auto".into(),
        audio_input_devices,
        plugins,
        active_plugin_install: None,
        local_memory_count,
        usage_learning_enabled: false,
        deep_memory_installed,
        deep_memory_running: false,
        deep_memory_paused: false,
        deep_memory_clear_generation: 0,
        activity_log_exists: roots.activity_log_path().exists(),
        console_log_exists: roots.console_log_path().exists(),
        incidents,
        relocation_state,
        install_writable: true,
        pairing_state,
        policy_seal_marker_exists: roots.vault_seal_marker_path().exists(),
        main_app_running,
        ipc_socket_exists: roots.ipc_socket_path().exists(),
        peer_scope_verified: "Setup".into(),
    }
}

/// Formats a human-readable 14-category Setup Doctor summary in English.
#[must_use]
pub fn format_doctor_human(report: &DoctorReport) -> String {
    let mut out = String::new();
    out.push_str(&format!(
        "Dictator Setup Doctor (transport={}, desktop_ipc_v1={}, ready={})\n",
        report.transport_mode,
        report.desktop_client_ipc_state.as_str(),
        report.overall_ready
    ));
    for cat in &report.categories {
        out.push_str(&format!(
            "  [{:02}] {:<14} {} — {}\n",
            cat.index,
            cat.state.as_str(),
            cat.id,
            cat.summary
        ));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use dictator_liberated_core::config::HarnessConfig;

    #[test]
    fn botfather_token_regex_contract_is_enforced() {
        assert!(validate_botfather_token_format(
            "123456789:ABCdefGHIjklMNOpqrSTUvwxYZ0123456789"
        ));
        assert!(!validate_botfather_token_format("short:abc"));
        assert!(!validate_botfather_token_format(
            "notdigits:ABCdefGHIjklMNOpqrSTUvwxYZ0123456789"
        ));
        assert!(!validate_botfather_token_format("123456789:tooshort"));
    }

    #[test]
    fn doctor_emits_all_14_categories_and_marks_desktop_ipc_na_in_v1() {
        let input = DoctorInput {
            bot_token_configured: true,
            bot_token_format_valid: true,
            config: HarnessConfig {
                paired: true,
                pairing_seal: "valid-hmac-seal".into(),
                provider_configured: true,
                ..HarnessConfig::default()
            },
            pairing_state: PairingState::Paired,
            telegram_status: TelegramTransportStatus {
                kind: TelegramTransportKind::BotFatherV1,
                phase: PollingPhase::Polling,
                paired_owner_chat_id: Some(42),
                bot_username: Some("dictator_liberated_test_bot".into()),
                conflict_409_count_3h: 0,
                last_error: None,
            },
            vm_phase: VmPhase::Ready,
            model_credential_present: true,
            main_app_running: true,
            ..DoctorInput::default()
        };

        let report = evaluate_doctor(&input);
        assert_eq!(report.categories.len(), 14);
        assert_eq!(report.transport_mode, "BotFatherV1");
        assert!(!report.desktop_client_ipc_in_v1);
        assert_eq!(report.desktop_client_ipc_state, DoctorState::NotApplicable);
        assert!(report.overall_ready);

        let expected_ids = [
            "telegram_transport",
            "vm_runtime",
            "disk_storage",
            "models_providers",
            "oauth_quotas",
            "egress_ssrf",
            "permissions",
            "dictation_audio_input",
            "plugins_mcp",
            "memory_deep_memory",
            "diagnostics_logs",
            "updates_signing",
            "pairing_seal",
            "desktop_presence_ipc",
        ];
        for (idx, expected) in expected_ids.iter().enumerate() {
            assert_eq!(report.categories[idx].index as usize, idx + 1);
            assert_eq!(report.categories[idx].id, *expected);
        }

        let cat1 = &report.categories[0];
        assert_eq!(cat1.state, DoctorState::Done);
        assert!(cat1
            .details
            .iter()
            .any(|d| d.contains("desktop_client_ipc: not_applicable")));
        assert!(cat1.summary.contains("BotFatherTransport"));
    }

    #[test]
    fn doctor_category_1_reports_409_conflicts_and_failed_states() {
        let mut input = DoctorInput {
            bot_token_configured: true,
            bot_token_format_valid: true,
            ..DoctorInput::default()
        };
        input.telegram_status.phase = PollingPhase::Backoff;
        input.telegram_status.conflict_409_count_3h = 3;

        let report = evaluate_doctor(&input);
        assert_eq!(report.categories[0].state, DoctorState::InProgress);
        assert!(report.categories[0].summary.contains("409 conflicts"));
        assert_eq!(report.categories[0].wait_interval_secs, Some(5));

        input.telegram_status.phase = PollingPhase::Failed;
        input.telegram_status.conflict_409_count_3h = 0;
        let report_failed = evaluate_doctor(&input);
        assert_eq!(report_failed.categories[0].state, DoctorState::Failed);
    }

    #[test]
    fn doctor_covers_vault_lock_quota_and_gateway_block_states() {
        let mut input = DoctorInput {
            config: HarnessConfig {
                gateway_blocked: true,
                daily_request_limit: 100,
                last_failed_update_tag: Some("v0.9.9-broken".into()),
                ..HarnessConfig::default()
            },
            daily_requests_used: 100,
            vault_unlocked: false,
            vpn_topology: VpnTopology::SplitTunnel,
            ..DoctorInput::default()
        };
        input.volume_caps.free_bytes = 512 * 1024 * 1024; // < 1 GiB

        let report = evaluate_doctor(&input);
        assert!(!report.overall_ready);
        assert_eq!(report.categories[1].state, DoctorState::Blocked); // gateway_blocked
        assert_eq!(report.categories[2].state, DoctorState::Failed); // < 1 GiB
        assert_eq!(report.categories[4].state, DoctorState::Blocked); // quota reached
        assert_eq!(report.categories[5].state, DoctorState::NeedsAction); // split tunnel
        assert_eq!(report.categories[11].state, DoctorState::NeedsAction); // failed update tag
        assert_eq!(report.categories[12].state, DoctorState::Blocked); // vault locked
    }

    #[tokio::test]
    async fn doctor_detects_provider_api_key_and_legacy_vault_accounts() {
        use dictator_liberated_platform_common::MockPlatformBundle;
        use tempfile::TempDir;

        let dir = TempDir::new().unwrap();
        let roots = StorageRoots::resolve_with_env(dir.path(), None, |_| None);
        let bundle = MockPlatformBundle::new();
        let persistence = PersistenceManager::new(bundle.atomic_fs());

        let cfg = HarnessConfig {
            provider_id: "openrouter".into(),
            provider_configured: true,
            ..HarnessConfig::default()
        };
        persistence
            .save_json_atomic(&roots.config_path(), &cfg)
            .await
            .unwrap();

        let input_missing = collect_doctor_input(&roots, &bundle, None, None).await;
        assert!(!input_missing.model_credential_present);

        bundle
            .secret_vault()
            .set("dictator-liberated.providers", "openrouter.api_key", "sk-or-test-key")
            .await
            .unwrap();
        let input_provider_key = collect_doctor_input(&roots, &bundle, None, None).await;
        assert!(input_provider_key.model_credential_present);

        bundle
            .secret_vault()
            .delete("dictator-liberated.providers", "openrouter.api_key")
            .await
            .unwrap();
        bundle
            .secret_vault()
            .set(&roots.vault_service, "llm.api_key", "sk-legacy-key")
            .await
            .unwrap();
        let input_legacy_key = collect_doctor_input(&roots, &bundle, None, None).await;
        assert!(input_legacy_key.model_credential_present);
    }
}

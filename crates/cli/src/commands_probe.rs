use std::collections::BTreeMap;
use std::net::{IpAddr, Ipv4Addr};
use std::sync::Arc;
use std::time::{Duration, Instant};

use dictator_liberated_core::config::{HarnessConfig, ReasoningEffort, StorageRoots};
use dictator_liberated_core::diagnostics::SecretScrubber;
use dictator_liberated_core::loopback_completion::{run_loopback_completion, LoopbackCompletionRequest};
use dictator_liberated_core::persistence::PersistenceManager;
use dictator_liberated_core::proxy::{DailyQuotaTracker, HostHttpProxy, ProxyHttpRequest};
use dictator_liberated_core::{CoreError, CoreResult};
use dictator_liberated_platform_common::PlatformServices;
use dictator_liberated_telegram::TelegramTransport;

use crate::commands_vm::build_vm_manager;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ModelProbeOptions {
    pub repeat: usize,
    pub model: Option<String>,
    pub prompt: String,
    pub idle_secs: u64,
    pub ping: bool,
}

impl Default for ModelProbeOptions {
    fn default() -> Self {
        Self {
            repeat: 1,
            model: None,
            prompt: "Reply with OK.".to_string(),
            idle_secs: 0,
            ping: false,
        }
    }
}

pub fn parse_model_probe_args(args: &[String]) -> CoreResult<ModelProbeOptions> {
    let mut opts = ModelProbeOptions::default();
    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--repeat" => {
                let val = args
                    .get(i + 1)
                    .ok_or_else(|| CoreError::InvalidInput("--repeat requires integer".into()))?;
                let parsed = val
                    .parse::<usize>()
                    .map_err(|_| CoreError::InvalidInput("invalid --repeat value".into()))?;
                if !(1..=10).contains(&parsed) {
                    return Err(CoreError::InvalidInput("--repeat must be in 1..=10".into()));
                }
                opts.repeat = parsed;
                i += 2;
            }
            "--model" => {
                let val = args
                    .get(i + 1)
                    .ok_or_else(|| CoreError::InvalidInput("--model requires value".into()))?;
                opts.model = Some(val.clone());
                i += 2;
            }
            "--prompt" => {
                let val = args
                    .get(i + 1)
                    .ok_or_else(|| CoreError::InvalidInput("--prompt requires value".into()))?;
                opts.prompt = val.clone();
                i += 2;
            }
            "--idle" => {
                let val = args
                    .get(i + 1)
                    .ok_or_else(|| CoreError::InvalidInput("--idle requires seconds".into()))?;
                let secs = val
                    .parse::<u64>()
                    .map_err(|_| CoreError::InvalidInput("invalid --idle value".into()))?;
                if secs > 900 {
                    return Err(CoreError::InvalidInput(
                        "--idle must be 0..=900 seconds".into(),
                    ));
                }
                opts.idle_secs = secs;
                i += 2;
            }
            "--ping" => {
                opts.ping = true;
                i += 1;
            }
            other => {
                return Err(CoreError::InvalidInput(format!(
                    "unknown model-probe option '{other}'"
                )));
            }
        }
    }
    Ok(opts)
}

pub async fn run_model_probe(
    platform: Arc<dyn PlatformServices>,
    roots: &StorageRoots,
    opts: ModelProbeOptions,
) -> CoreResult<String> {
    let persistence = Arc::new(PersistenceManager::new(platform.atomic_fs()));
    let cfg = persistence
        .load_json_resilient::<HarnessConfig>(&roots.config_path(), true)
        .await?
        .value;

    let scrubber = Arc::new(SecretScrubber::compile(std::iter::empty::<(&str, &str)>()));
    let quota = Arc::new(DailyQuotaTracker::new(
        roots.daily_usage_path(),
        persistence.clone(),
    ));
    let proxy = HostHttpProxy::new(
        platform.http_client(),
        scrubber,
        quota,
        vec![IpAddr::V4(Ipv4Addr::LOCALHOST)],
    )
    .with_secret_vault(platform.secret_vault(), roots.vault_service.clone());

    if opts.idle_secs > 0 {
        tokio::time::sleep(Duration::from_secs(opts.idle_secs)).await;
    }

    if opts.ping {
        let ping_req = ProxyHttpRequest {
            method: "GET".into(),
            path: "/harness/ping".into(),
            query: None,
            headers: BTreeMap::new(),
            body: Vec::new(),
            peer_port: 800,
        };
        let ping_resp = proxy.handle_request(&ping_req, &cfg).await;
        if ping_resp.status != 200 {
            return Err(CoreError::Proxy(format!(
                "proxy ping failed with HTTP {}",
                ping_resp.status
            )));
        }
        let model_display = if cfg.primary_model.trim().is_empty() {
            "(none selected)"
        } else {
            cfg.primary_model.as_str()
        };
        return Ok(format!(
            "ping={} provider={} model={} configured={}",
            String::from_utf8_lossy(&ping_resp.body),
            cfg.provider_id,
            model_display,
            cfg.provider_configured
        ));
    }

    let has_target_model = opts.model.as_deref().is_some_and(|m| !m.trim().is_empty())
        || !cfg.primary_model.trim().is_empty()
        || cfg
            .fast_lane_model
            .as_deref()
            .is_some_and(|m| !m.trim().is_empty());
    if !has_target_model {
        return Err(CoreError::InvalidInput(
            "Configure a model first or pass --model <id>".into(),
        ));
    }

    let mut lines = Vec::new();
    for idx in 1..=opts.repeat {
        let start = Instant::now();
        let req = LoopbackCompletionRequest {
            system_prompt: String::new(),
            user_prompt: opts.prompt.clone(),
            max_tokens: 32,
            timeout_secs: 600,
            reasoning_effort: ReasoningEffort::Low,
            model_override: opts.model.clone(),
            prompt_cache_key: Some(format!("probe-{idx}")),
        };
        let reply = run_loopback_completion(&proxy, &cfg, &req, None).await?;
        let ms = start.elapsed().as_millis();
        lines.push(format!(
            "probe #{idx}: {ms}ms reply={}",
            reply.trim().chars().take(60).collect::<String>()
        ));
    }
    Ok(lines.join("\n"))
}

pub async fn run_status_command(
    platform: Arc<dyn PlatformServices>,
    telegram: Arc<dyn TelegramTransport>,
    roots: &StorageRoots,
) -> CoreResult<String> {
    let persistence = PersistenceManager::new(platform.atomic_fs());
    let cfg = persistence
        .load_json_resilient::<HarnessConfig>(&roots.config_path(), true)
        .await?
        .value;
    let vm_mgr = build_vm_manager(platform.clone(), telegram.clone(), roots);
    let phase = vm_mgr.refresh_initial_phase(roots).await;
    let tg_status = telegram.status().await;

    let primary_model_display = if cfg.primary_model.trim().is_empty() {
        "(none selected)"
    } else {
        cfg.primary_model.as_str()
    };
    let report = serde_json::json!({
        "harness_home": roots.config_control_root,
        "vm_storage_root": roots.vm_storage_root,
        "vm_phase": format!("{phase:?}"),
        "image_version": cfg.image_version,
        "working_disk_exists": roots.working_disk_path().exists(),
        "provider_id": cfg.provider_id,
        "provider_configured": cfg.provider_configured,
        "primary_model": primary_model_display,
        "paired": cfg.paired,
        "telegram_transport": format!("{:?}", tg_status.kind),
        "ipc_socket": roots.ipc_socket_path(),
    });
    Ok(serde_json::to_string_pretty(&report)?)
}

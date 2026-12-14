pub mod doctor;
pub mod mcp_server;

use std::path::PathBuf;
use std::process::ExitCode;
use std::sync::Arc;

use tokio::io::AsyncReadExt;

use crate::mcp_server::{
    default_setup_roots, DefaultAppLauncher, McpServer, SetupHelperError, SetupHelperExit,
    SetupHelperService, SetupPreferencesUpdate, UnixSocketIpcClient,
};
use dictator_liberated_platform_common::PlatformServices;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GlobalCliOpts {
    pub json: bool,
    pub offline: bool,
    pub socket_override: Option<PathBuf>,
    pub home_override: Option<PathBuf>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CliCommand {
    Help,
    Status,
    Doctor,
    Launch {
        timeout_secs: u64,
    },
    Guide,
    McpStdio,
    Provision {
        force: bool,
    },
    Provider {
        provider: String,
        model: Option<String>,
        base_url: Option<String>,
        api_key_env: Option<String>,
        api_key_stdin: bool,
    },
    ChatGptSignIn {
        model: Option<String>,
    },
    Connect,
    Open {
        target: String,
    },
    PluginsInstall {
        plugin_id: String,
    },
    Preferences(SetupPreferencesUpdateCli),
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SetupPreferencesUpdateCli {
    pub launch_at_login: Option<bool>,
    pub tray_only: Option<bool>,
    pub keep_awake: Option<bool>,
    pub auto_update_agent: Option<bool>,
    pub auto_install_app_updates: Option<bool>,
}

impl From<SetupPreferencesUpdateCli> for SetupPreferencesUpdate {
    fn from(v: SetupPreferencesUpdateCli) -> Self {
        Self {
            launch_at_login: v.launch_at_login,
            tray_only: v.tray_only,
            keep_awake: v.keep_awake,
            auto_update_agent: v.auto_update_agent,
            auto_install_app_updates: v.auto_install_app_updates,
        }
    }
}

pub fn usage_text() -> &'static str {
    "dictator-liberated-setup-helper (v1 BotFather transport setup CLI & stdio MCP bridge)\n\
     Usage:\n\
     \tdictator-liberated-setup-helper status [--json]\n\
     \tdictator-liberated-setup-helper doctor [--json] [--offline]\n\
     \tdictator-liberated-setup-helper launch [--timeout <1..=600>] [--json]\n\
     \tdictator-liberated-setup-helper guide [--json]\n\
     \tdictator-liberated-setup-helper mcp-stdio\n\
     \tdictator-liberated-setup-helper provision [--force] [--json]\n\
     \tdictator-liberated-setup-helper provider --provider <id> [--model <id>] [--base-url <url>] [--api-key-env <VAR> | --api-key-stdin] [--json]\n\
     \tdictator-liberated-setup-helper chatgpt-signin [--model <id>] [--json]\n\
     \tdictator-liberated-setup-helper connect [--json]\n\
     \tdictator-liberated-setup-helper open <target> [--json]\n\
     \tdictator-liberated-setup-helper plugins install <plugin_id> [--json]\n\
     \tdictator-liberated-setup-helper preferences [--launch-at-login on|off] [--tray-only on|off] [--keep-awake on|off] [--auto-update-agent on|off] [--auto-install-app-updates on|off] [--json]\n\
     Global options: [--socket <path>] [--home <path>] [--json]"
}

pub fn parse_cli(args: &[String]) -> Result<(GlobalCliOpts, CliCommand), SetupHelperError> {
    let mut global = GlobalCliOpts {
        json: false,
        offline: false,
        socket_override: None,
        home_override: None,
    };

    if args.len() <= 1 {
        return Ok((global, CliCommand::Help));
    }

    let mut positional: Vec<String> = Vec::new();
    let mut i = 1;
    while i < args.len() {
        let arg = &args[i];
        match arg.as_str() {
            "--help" | "-h" => return Ok((global, CliCommand::Help)),
            "--json" => {
                global.json = true;
                i += 1;
            }
            "--offline" => {
                global.offline = true;
                i += 1;
            }
            "--socket" => {
                let val = args.get(i + 1).ok_or_else(|| {
                    SetupHelperError::UsageError("--socket requires a path".into())
                })?;
                global.socket_override = Some(PathBuf::from(val));
                i += 2;
            }
            "--home" => {
                let val = args
                    .get(i + 1)
                    .ok_or_else(|| SetupHelperError::UsageError("--home requires a path".into()))?;
                global.home_override = Some(PathBuf::from(val));
                i += 2;
            }
            _ => {
                positional.push(arg.clone());
                i += 1;
            }
        }
    }

    let Some(sub) = positional.first().map(String::as_str) else {
        return Ok((global, CliCommand::Help));
    };
    let rest = &positional[1..];

    let cmd = match sub {
        "help" => CliCommand::Help,
        "status" => {
            if !rest.is_empty() {
                return Err(SetupHelperError::UsageError(format!(
                    "unexpected arguments for status: {}",
                    rest.join(" ")
                )));
            }
            CliCommand::Status
        }
        "doctor" => {
            if !rest.is_empty() {
                return Err(SetupHelperError::UsageError(format!(
                    "unexpected arguments for doctor: {}",
                    rest.join(" ")
                )));
            }
            CliCommand::Doctor
        }
        "guide" => {
            if !rest.is_empty() {
                return Err(SetupHelperError::UsageError(format!(
                    "unexpected arguments for guide: {}",
                    rest.join(" ")
                )));
            }
            CliCommand::Guide
        }
        "mcp-stdio" | "mcp" => {
            if !rest.is_empty() {
                return Err(SetupHelperError::UsageError(format!(
                    "unexpected arguments for {sub}: {}",
                    rest.join(" ")
                )));
            }
            CliCommand::McpStdio
        }
        "launch" => {
            let mut timeout_secs = 60_u64;
            let mut j = 0;
            while j < rest.len() {
                match rest[j].as_str() {
                    "--timeout" => {
                        let raw = rest.get(j + 1).ok_or_else(|| {
                            SetupHelperError::UsageError(
                                "--timeout requires integer seconds".into(),
                            )
                        })?;
                        let parsed = raw.parse::<u64>().map_err(|_| {
                            SetupHelperError::UsageError("invalid --timeout integer".into())
                        })?;
                        if !(1..=600).contains(&parsed) {
                            return Err(SetupHelperError::UsageError(
                                "--timeout must be between 1 and 600 seconds".into(),
                            ));
                        }
                        timeout_secs = parsed;
                        j += 2;
                    }
                    other => {
                        return Err(SetupHelperError::UsageError(format!(
                            "unknown launch option '{other}'"
                        )));
                    }
                }
            }
            CliCommand::Launch { timeout_secs }
        }
        "provision" => {
            let mut force = false;
            for flag in rest {
                if flag == "--force" {
                    force = true;
                } else {
                    return Err(SetupHelperError::UsageError(format!(
                        "unknown provision option '{flag}'"
                    )));
                }
            }
            CliCommand::Provision { force }
        }
        "provider" => parse_provider_args(rest)?,
        "chatgpt-signin" | "chatgpt" => {
            let mut model = None;
            let mut j = 0;
            while j < rest.len() {
                match rest[j].as_str() {
                    "--model" => {
                        let val = rest.get(j + 1).ok_or_else(|| {
                            SetupHelperError::UsageError("--model requires a value".into())
                        })?;
                        model = Some(val.clone());
                        j += 2;
                    }
                    other => {
                        return Err(SetupHelperError::UsageError(format!(
                            "unknown chatgpt-signin option '{other}'"
                        )));
                    }
                }
            }
            CliCommand::ChatGptSignIn { model }
        }
        "connect" => {
            if !rest.is_empty() {
                return Err(SetupHelperError::UsageError(format!(
                    "unexpected arguments for connect: {}",
                    rest.join(" ")
                )));
            }
            CliCommand::Connect
        }
        "open" => {
            if rest.len() != 1 {
                return Err(SetupHelperError::UsageError(
                    "usage: dictator-liberated-setup-helper open <target>".into(),
                ));
            }
            CliCommand::Open {
                target: rest[0].clone(),
            }
        }
        "plugins" => {
            if rest.len() != 2 || rest[0] != "install" {
                return Err(SetupHelperError::UsageError(
                    "usage: dictator-liberated-setup-helper plugins install <plugin_id>".into(),
                ));
            }
            CliCommand::PluginsInstall {
                plugin_id: rest[1].clone(),
            }
        }
        "install-plugin" => {
            if rest.len() != 1 {
                return Err(SetupHelperError::UsageError(
                    "usage: dictator-liberated-setup-helper install-plugin <plugin_id>".into(),
                ));
            }
            CliCommand::PluginsInstall {
                plugin_id: rest[0].clone(),
            }
        }
        "preferences" => parse_preferences_args(rest)?,
        other => {
            return Err(SetupHelperError::UsageError(format!(
                "unknown setup-helper subcommand: {other}"
            )));
        }
    };

    Ok((global, cmd))
}

fn parse_provider_args(rest: &[String]) -> Result<CliCommand, SetupHelperError> {
    let mut provider: Option<String> = None;
    let mut model: Option<String> = None;
    let mut base_url: Option<String> = None;
    let mut api_key_env: Option<String> = None;
    let mut api_key_stdin = false;

    let mut j = 0;
    while j < rest.len() {
        match rest[j].as_str() {
            "--provider" => {
                let val = rest.get(j + 1).ok_or_else(|| {
                    SetupHelperError::UsageError("--provider requires an identifier".into())
                })?;
                provider = Some(val.clone());
                j += 2;
            }
            "--model" => {
                let val = rest.get(j + 1).ok_or_else(|| {
                    SetupHelperError::UsageError("--model requires a value".into())
                })?;
                model = Some(val.clone());
                j += 2;
            }
            "--base-url" => {
                let val = rest.get(j + 1).ok_or_else(|| {
                    SetupHelperError::UsageError("--base-url requires a URL".into())
                })?;
                base_url = Some(val.clone());
                j += 2;
            }
            "--api-key-env" => {
                let val = rest.get(j + 1).ok_or_else(|| {
                    SetupHelperError::UsageError("--api-key-env requires an env var name".into())
                })?;
                api_key_env = Some(val.clone());
                j += 2;
            }
            "--api-key-stdin" => {
                api_key_stdin = true;
                j += 1;
            }
            "--api-key" => {
                return Err(SetupHelperError::UsageError(
                    "passing raw API keys on CLI arguments is prohibited; use --api-key-env <VAR> or --api-key-stdin".into(),
                ));
            }
            other => {
                return Err(SetupHelperError::UsageError(format!(
                    "unknown provider option '{other}'"
                )));
            }
        }
    }

    if api_key_env.is_some() && api_key_stdin {
        return Err(SetupHelperError::UsageError(
            "conflicting key inputs: specify either --api-key-env or --api-key-stdin, not both"
                .into(),
        ));
    }

    let provider = provider.ok_or_else(|| {
        SetupHelperError::UsageError(
            "usage: dictator-liberated-setup-helper provider --provider <id> [--api-key-env <VAR> | --api-key-stdin]".into(),
        )
    })?;

    Ok(CliCommand::Provider {
        provider,
        model,
        base_url,
        api_key_env,
        api_key_stdin,
    })
}

fn parse_on_off(raw: &str, flag: &str) -> Result<bool, SetupHelperError> {
    match raw.trim().to_ascii_lowercase().as_str() {
        "on" | "true" | "1" => Ok(true),
        "off" | "false" | "0" => Ok(false),
        _ => Err(SetupHelperError::UsageError(format!(
            "flag {flag} expects 'on' or 'off', got '{raw}'"
        ))),
    }
}

fn parse_preferences_args(rest: &[String]) -> Result<CliCommand, SetupHelperError> {
    let mut prefs = SetupPreferencesUpdateCli::default();
    let mut j = 0;
    while j < rest.len() {
        let flag = rest[j].as_str();
        let val = rest.get(j + 1).ok_or_else(|| {
            SetupHelperError::UsageError(format!("{flag} requires 'on' or 'off'"))
        })?;
        let parsed = parse_on_off(val, flag)?;
        match flag {
            "--launch-at-login" => prefs.launch_at_login = Some(parsed),
            "--tray-only" => prefs.tray_only = Some(parsed),
            "--keep-awake" => prefs.keep_awake = Some(parsed),
            "--auto-update-agent" => prefs.auto_update_agent = Some(parsed),
            "--auto-install-app-updates" => prefs.auto_install_app_updates = Some(parsed),
            other => {
                return Err(SetupHelperError::UsageError(format!(
                    "unknown preferences flag '{other}'"
                )));
            }
        }
        j += 2;
    }
    if SetupPreferencesUpdate::from(prefs.clone()).is_empty() {
        return Err(SetupHelperError::UsageError(
            "preferences requires at least one toggle flag (--launch-at-login, --tray-only, --keep-awake, --auto-update-agent, --auto-install-app-updates)".into(),
        ));
    }
    Ok(CliCommand::Preferences(prefs))
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CliExecutionOutput {
    pub exit: SetupHelperExit,
    pub stdout: String,
    pub stderr: String,
}

pub async fn execute_cli<F>(
    args: &[String],
    service: Arc<SetupHelperService>,
    stdin_key_override: Option<String>,
    env_fn: F,
) -> CliExecutionOutput
where
    F: Fn(&str) -> Option<String> + Send + Sync + 'static,
{
    let (global, cmd) = match parse_cli(args) {
        Ok(parsed) => parsed,
        Err(err) => {
            return format_error_output(&err, false);
        }
    };

    match cmd {
        CliCommand::Help => CliExecutionOutput {
            exit: SetupHelperExit::Success,
            stdout: format!("{}\n", usage_text()),
            stderr: String::new(),
        },
        CliCommand::Guide => {
            let val = service.guide();
            let stdout = if global.json {
                format!(
                    "{}\n",
                    serde_json::to_string_pretty(&val).unwrap_or_else(|_| "{}".into())
                )
            } else {
                format!("{}\n", val["markdown"].as_str().unwrap_or_default())
            };
            CliExecutionOutput {
                exit: SetupHelperExit::Success,
                stdout,
                stderr: String::new(),
            }
        }
        CliCommand::Status => match service.status().await {
            Ok(val) => format_value_output(&val, global.json),
            Err(err) => format_error_output(&err, global.json),
        },
        CliCommand::Doctor => match service.doctor(global.offline).await {
            Ok(report) => {
                let stdout = if global.json {
                    format!(
                        "{}\n",
                        serde_json::to_string_pretty(&report).unwrap_or_else(|_| "{}".into())
                    )
                } else {
                    SetupHelperService::format_doctor_human(&report)
                };
                CliExecutionOutput {
                    exit: SetupHelperExit::Success,
                    stdout,
                    stderr: String::new(),
                }
            }
            Err(err) => format_error_output(&err, global.json),
        },
        CliCommand::Launch { timeout_secs } => match service.launch(timeout_secs).await {
            Ok(val) => format_value_output(&val, global.json),
            Err(err) => format_error_output(&err, global.json),
        },
        CliCommand::Provision { force } => match service.provision(force).await {
            Ok(val) => format_value_output(&val, global.json),
            Err(err) => format_error_output(&err, global.json),
        },
        CliCommand::Provider {
            provider,
            model,
            base_url,
            api_key_env,
            api_key_stdin,
        } => {
            let api_key = if let Some(var) = api_key_env {
                env_fn(&var)
            } else if api_key_stdin {
                stdin_key_override
            } else {
                None
            };
            match service
                .set_provider(
                    &provider,
                    model.as_deref(),
                    base_url.as_deref(),
                    api_key.as_deref(),
                )
                .await
            {
                Ok(val) => format_value_output(&val, global.json),
                Err(err) => format_error_output(&err, global.json),
            }
        }
        CliCommand::ChatGptSignIn { model } => match service.chatgpt_signin(model.as_deref()).await
        {
            Ok(val) => format_value_output(&val, global.json),
            Err(err) => format_error_output(&err, global.json),
        },
        CliCommand::Connect => match service.connect().await {
            Ok(val) => format_value_output(&val, global.json),
            Err(err) => format_error_output(&err, global.json),
        },
        CliCommand::Open { target } => match service.open_target(&target).await {
            Ok(val) => format_value_output(&val, global.json),
            Err(err) => format_error_output(&err, global.json),
        },
        CliCommand::PluginsInstall { plugin_id } => {
            match service.install_plugin(&plugin_id).await {
                Ok(val) => format_value_output(&val, global.json),
                Err(err) => format_error_output(&err, global.json),
            }
        }
        CliCommand::Preferences(prefs_cli) => {
            let prefs = SetupPreferencesUpdate::from(prefs_cli);
            match service.set_preferences(&prefs).await {
                Ok(val) => format_value_output(&val, global.json),
                Err(err) => format_error_output(&err, global.json),
            }
        }
        CliCommand::McpStdio => {
            let mcp = McpServer::new(service).with_env_lookup(Arc::new(env_fn));
            let stdin = tokio::io::stdin();
            let stdout = tokio::io::stdout();
            match mcp.run_stdio_loop(stdin, stdout).await {
                Ok(()) => CliExecutionOutput {
                    exit: SetupHelperExit::Success,
                    stdout: String::new(),
                    stderr: String::new(),
                },
                Err(e) => format_error_output(
                    &SetupHelperError::OperationFailed(format!("stdio MCP loop error: {e}")),
                    false,
                ),
            }
        }
    }
}

fn format_value_output(val: &serde_json::Value, as_json: bool) -> CliExecutionOutput {
    let stdout = if as_json {
        format!(
            "{}\n",
            serde_json::to_string_pretty(val).unwrap_or_else(|_| "{}".into())
        )
    } else {
        format!(
            "{}\n",
            serde_json::to_string_pretty(val).unwrap_or_else(|_| "{}".into())
        )
    };
    CliExecutionOutput {
        exit: SetupHelperExit::Success,
        stdout,
        stderr: String::new(),
    }
}

fn format_error_output(err: &SetupHelperError, as_json: bool) -> CliExecutionOutput {
    let payload = serde_json::json!({
        "ok": false,
        "code": err.code_str(),
        "exit_code": err.exit_code() as u8,
        "http_status": err.http_status(),
        "error": err.to_string(),
    });
    if as_json {
        CliExecutionOutput {
            exit: err.exit_code(),
            stdout: format!(
                "{}\n",
                serde_json::to_string_pretty(&payload).unwrap_or_else(|_| "{}".into())
            ),
            stderr: String::new(),
        }
    } else {
        CliExecutionOutput {
            exit: err.exit_code(),
            stdout: String::new(),
            stderr: format!("{err}\n"),
        }
    }
}

async fn read_stdin_if_requested(cmd: &CliCommand) -> Option<String> {
    if matches!(
        cmd,
        CliCommand::Provider {
            api_key_stdin: true,
            ..
        }
    ) {
        let mut buf = String::new();
        if tokio::io::stdin().read_to_string(&mut buf).await.is_ok() {
            return Some(buf.trim().to_string());
        }
    }
    None
}

fn default_platform_services() -> Arc<dyn PlatformServices> {
    #[cfg(target_os = "linux")]
    {
        Arc::new(dictator_liberated_platform_linux::LinuxPlatformBundle::new())
    }
    #[cfg(target_os = "windows")]
    {
        Arc::new(dictator_liberated_platform_windows::WindowsPlatformBundle::new())
    }
    #[cfg(not(any(target_os = "linux", target_os = "windows")))]
    {
        compile_error!("dictator-liberated-setup-helper requires Linux or Windows platform bundle")
    }
}

#[tokio::main]
async fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().collect();
    let parsed = parse_cli(&args);
    let (global, stdin_key) = match parsed {
        Ok((g, cmd)) => {
            let key = read_stdin_if_requested(&cmd).await;
            (g, key)
        }
        Err(err) => {
            let out = format_error_output(&err, args.iter().any(|a| a == "--json"));
            if !out.stdout.is_empty() {
                print!("{}", out.stdout);
            }
            if !out.stderr.is_empty() {
                eprint!("{}", out.stderr);
            }
            return out.exit.into();
        }
    };

    let roots = default_setup_roots(global.home_override.as_deref());
    let socket_path = global
        .socket_override
        .unwrap_or_else(|| roots.ipc_socket_path());
    let service = Arc::new(SetupHelperService::new(
        Arc::new(UnixSocketIpcClient::new(socket_path)),
        Arc::new(DefaultAppLauncher::default()),
        default_platform_services(),
        roots,
    ));

    let out = execute_cli(&args, service, stdin_key, |k| std::env::var(k).ok()).await;
    if !out.stdout.is_empty() {
        print!("{}", out.stdout);
    }
    if !out.stderr.is_empty() {
        eprint!("{}", out.stderr);
    }
    out.exit.into()
}

#[cfg(test)]
mod tests {
    use super::*;
    use async_trait::async_trait;
    use dictator_liberated_core::config::{HarnessConfig, StorageRoots};
    use dictator_liberated_core::ipc_server::{LocalIpcServer, PeerAuthSettings};
    use dictator_liberated_core::persistence::PersistenceManager;
    use dictator_liberated_platform_common::{
        MockPlatformBundle, PeerCredential, PeerTrustVerifier, PeerVerdict, PlatformResult,
        PlatformServices,
    };
    use tokio::sync::Mutex;

    use crate::mcp_server::{AppLauncher, InProcessSetupIpcClient, SetupResult};

    struct TestPeerTrust;

    #[async_trait]
    impl PeerTrustVerifier for TestPeerTrust {
        async fn verify_ipc_peer(&self, cred: &PeerCredential) -> PlatformResult<PeerVerdict> {
            match cred.pid {
                100 => Ok(PeerVerdict::Setup),
                _ => Ok(PeerVerdict::Stranger),
            }
        }
    }

    struct NoopLauncher;

    #[async_trait]
    impl AppLauncher for NoopLauncher {
        async fn launch_main_app(&self) -> SetupResult<()> {
            Ok(())
        }
    }

    fn build_test_service(dir: &std::path::Path, cfg: HarnessConfig) -> Arc<SetupHelperService> {
        let platform = Arc::new(MockPlatformBundle::new());
        let persistence = Arc::new(PersistenceManager::new(platform.atomic_fs()));
        let server = Arc::new(LocalIpcServer::new(
            Arc::new(TestPeerTrust),
            persistence,
            dir.join("backoff.json"),
            PeerAuthSettings::default(),
        ));
        let ipc = Arc::new(InProcessSetupIpcClient::new(
            server,
            PeerCredential {
                pid: 100,
                uid: Some(1000),
                gid: Some(1000),
                exe_path: Some(PathBuf::from("/app/dictator-liberated-setup-helper")),
                token_bytes: vec![],
            },
            Arc::new(Mutex::new(cfg)),
        ));
        Arc::new(SetupHelperService::new(
            ipc,
            Arc::new(NoopLauncher),
            platform,
            StorageRoots::resolve(dir, None),
        ))
    }

    #[tokio::test]
    async fn all_5_exit_codes_0_to_4_and_cli_subcommands_work() {
        assert_eq!(SetupHelperExit::Success as u8, 0);
        assert_eq!(SetupHelperExit::OperationFailed as u8, 1);
        assert_eq!(SetupHelperExit::UsageError as u8, 2);
        assert_eq!(SetupHelperExit::MainAppNotRunning as u8, 3);
        assert_eq!(SetupHelperExit::SecurityRefusal as u8, 4);

        let tmp = tempfile::tempdir().unwrap();
        let svc = build_test_service(tmp.path(), HarnessConfig::default());

        // Exit 0: help, doctor --json, status --json, guide, open, preferences
        let out_help = execute_cli(
            &["dictator-liberated-setup-helper".into()],
            Arc::clone(&svc),
            None,
            |_| None,
        )
        .await;
        assert_eq!(out_help.exit, SetupHelperExit::Success);
        assert!(out_help.stdout.contains("doctor"));
        assert!(out_help.stdout.contains("mcp-stdio"));

        let out_doc = execute_cli(
            &[
                "dictator-liberated-setup-helper".into(),
                "doctor".into(),
                "--json".into(),
            ],
            Arc::clone(&svc),
            None,
            |_| None,
        )
        .await;
        assert_eq!(out_doc.exit, SetupHelperExit::Success);
        let doc_json: serde_json::Value = serde_json::from_str(&out_doc.stdout).unwrap();
        assert_eq!(doc_json["categories"].as_array().unwrap().len(), 14);
        assert_eq!(doc_json["desktop_client_ipc_state"], "not_applicable");

        let out_status = execute_cli(
            &[
                "dictator-liberated-setup-helper".into(),
                "status".into(),
                "--json".into(),
            ],
            Arc::clone(&svc),
            None,
            |_| None,
        )
        .await;
        assert_eq!(out_status.exit, SetupHelperExit::Success);

        // Exit 1: OperationFailed (e.g., provider already configured or rate-limited on second open)
        let out_open1 = execute_cli(
            &[
                "dictator-liberated-setup-helper".into(),
                "open".into(),
                "dictation".into(),
            ],
            Arc::clone(&svc),
            None,
            |_| None,
        )
        .await;
        assert_eq!(out_open1.exit, SetupHelperExit::Success);

        let out_open2 = execute_cli(
            &[
                "dictator-liberated-setup-helper".into(),
                "open".into(),
                "dictation".into(),
            ],
            Arc::clone(&svc),
            None,
            |_| None,
        )
        .await;
        assert_eq!(out_open2.exit, SetupHelperExit::OperationFailed);

        // Exit 2: UsageError (unknown subcommand, raw --api-key, invalid open target)
        let out_unknown = execute_cli(
            &["dictator-liberated-setup-helper".into(), "unknown-cmd".into()],
            Arc::clone(&svc),
            None,
            |_| None,
        )
        .await;
        assert_eq!(out_unknown.exit, SetupHelperExit::UsageError);

        let out_raw_key = execute_cli(
            &[
                "dictator-liberated-setup-helper".into(),
                "provider".into(),
                "--provider".into(),
                "openai".into(),
                "--api-key".into(),
                "sk-leak".into(),
            ],
            Arc::clone(&svc),
            None,
            |_| None,
        )
        .await;
        assert_eq!(out_raw_key.exit, SetupHelperExit::UsageError);

        // Exit 3: MainAppNotRunning (missing Unix socket)
        let offline_roots = StorageRoots::resolve(tmp.path(), None);
        let offline_svc = Arc::new(SetupHelperService::new(
            Arc::new(UnixSocketIpcClient::new(
                tmp.path().join("nonexistent.sock"),
            )),
            Arc::new(NoopLauncher),
            Arc::new(MockPlatformBundle::new()),
            offline_roots,
        ));
        let out_offline = execute_cli(
            &["dictator-liberated-setup-helper".into(), "doctor".into()],
            offline_svc,
            None,
            |_| None,
        )
        .await;
        assert_eq!(out_offline.exit, SetupHelperExit::MainAppNotRunning);

        // Exit 4: SecurityRefusal (disabling auto-updates or using custom provider)
        let out_refused_prefs = execute_cli(
            &[
                "dictator-liberated-setup-helper".into(),
                "preferences".into(),
                "--auto-install-app-updates".into(),
                "off".into(),
            ],
            Arc::clone(&svc),
            None,
            |_| None,
        )
        .await;
        assert_eq!(out_refused_prefs.exit, SetupHelperExit::SecurityRefusal);

        let out_refused_custom = execute_cli(
            &[
                "dictator-liberated-setup-helper".into(),
                "provider".into(),
                "--provider".into(),
                "custom".into(),
            ],
            Arc::clone(&svc),
            None,
            |_| None,
        )
        .await;
        assert_eq!(out_refused_custom.exit, SetupHelperExit::SecurityRefusal);
    }

    #[test]
    fn parse_cli_covers_mcp_stdio_and_provider_stdin_and_plugins_install() {
        let (g1, c1) = parse_cli(&["dictator-liberated-setup-helper".into(), "mcp-stdio".into()]).unwrap();
        assert_eq!(c1, CliCommand::McpStdio);
        assert!(!g1.json);

        let (g2, c2) = parse_cli(&[
            "dictator-liberated-setup-helper".into(),
            "provider".into(),
            "--provider".into(),
            "anthropic".into(),
            "--api-key-stdin".into(),
            "--json".into(),
        ])
        .unwrap();
        assert!(g2.json);
        assert_eq!(
            c2,
            CliCommand::Provider {
                provider: "anthropic".into(),
                model: None,
                base_url: None,
                api_key_env: None,
                api_key_stdin: true,
            }
        );

        let (_, c3) = parse_cli(&[
            "dictator-liberated-setup-helper".into(),
            "plugins".into(),
            "install".into(),
            "whisper".into(),
        ])
        .unwrap();
        assert_eq!(
            c3,
            CliCommand::PluginsInstall {
                plugin_id: "whisper".into()
            }
        );
    }
}

mod commands_ask;
mod commands_dictation;
mod commands_eval;
mod commands_memory;
mod commands_permissions;
mod commands_probe;
mod commands_secret;
mod commands_telegram;
mod commands_vm;

use std::io::Read;
use std::path::PathBuf;
use std::process::ExitCode;
use std::sync::Arc;

use async_trait::async_trait;
use dictator_liberated_core::config::StorageRoots;
use dictator_liberated_platform_common::PlatformServices;
use dictator_liberated_telegram::{
    ChatAction, EditMessageRequest, OutboundMessage, PairingSession, PollingPhase,
    RemoteConfirmationCard, SelfTestOptions, SelfTestReport, SentMessageReceipt,
    TelegramCapabilities, TelegramError, TelegramInboundEvent, TelegramTransport,
    TelegramTransportKind, TelegramTransportStatus,
};
use tokio::sync::broadcast;

use crate::commands_ask::{parse_ask_args, run_ask_command, run_slash_command_cli};
use crate::commands_dictation::{parse_dictation_subcommand, run_dictation_subcommand};
use crate::commands_eval::{parse_eval_args, run_eval_command};
use crate::commands_memory::{parse_memory_subcommand, run_memory_subcommand};
use crate::commands_permissions::{parse_permissions_subcommand, run_permissions_subcommand};
use crate::commands_probe::{parse_model_probe_args, run_model_probe, run_status_command};
use crate::commands_secret::{parse_secret_subcommand, run_secret_subcommand};
use crate::commands_telegram::{parse_telegram_subcommand, run_telegram_subcommand};
use crate::commands_vm::{
    parse_vm_subcommand, run_golden_release_command, run_vm_subcommand, VmSubcommand,
};

#[derive(Debug, Clone, PartialEq, Eq)]
enum CliDispatch {
    WorkerMedia,
    WorkerUi,
    Help,
    Vm(Vec<String>),
    Status,
    Reset,
    Secret(Vec<String>),
    ModelProbe(Vec<String>),
    GoldenRelease(Vec<String>),
    Ask(Vec<String>),
    Command(Vec<String>),
    Eval(Vec<String>),
    Memory(Vec<String>),
    Permissions(Vec<String>),
    Telegram(Vec<String>),
    Dictation(Vec<String>),
    Other(String),
}

fn parse_args<I>(args: I) -> CliDispatch
where
    I: IntoIterator<Item = String>,
{
    let mut iter = args.into_iter().skip(1);
    let Some(first) = iter.next() else {
        return CliDispatch::Help;
    };
    let rest: Vec<String> = iter.collect();
    match first.as_str() {
        "--worker-media" => CliDispatch::WorkerMedia,
        "--worker-ui" => CliDispatch::WorkerUi,
        "--help" | "-h" | "help" => CliDispatch::Help,
        "vm" => CliDispatch::Vm(rest),
        "status" => CliDispatch::Status,
        "reset" => CliDispatch::Reset,
        "secret" => CliDispatch::Secret(rest),
        "model-probe" | "probe" => CliDispatch::ModelProbe(rest),
        "golden-release" => CliDispatch::GoldenRelease(rest),
        "ask" => CliDispatch::Ask(rest),
        "command" => CliDispatch::Command(rest),
        "eval" => CliDispatch::Eval(rest),
        "memory" => CliDispatch::Memory(rest),
        "permissions" => CliDispatch::Permissions(rest),
        "telegram" => CliDispatch::Telegram(rest),
        "dictation" => CliDispatch::Dictation(rest),
        other => CliDispatch::Other(other.to_string()),
    }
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
        Arc::new(dictator_liberated_platform_common::MockPlatformBundle::new())
    }
}

fn default_roots() -> StorageRoots {
    let home = std::env::var_os("HOME")
        .or_else(|| std::env::var_os("USERPROFILE"))
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("."))
        .join(".dictator-liberated");
    StorageRoots::resolve(&home, None)
}

/// Minimal v1 BotFather transport descriptor for CLI operations when full BotFather poller is offline.
struct CliBotFatherTransport {
    tx: broadcast::Sender<TelegramInboundEvent>,
}

impl CliBotFatherTransport {
    fn new() -> Self {
        let (tx, _) = broadcast::channel(4);
        Self { tx }
    }
}

#[async_trait]
impl TelegramTransport for CliBotFatherTransport {
    fn transport_kind(&self) -> TelegramTransportKind {
        TelegramTransportKind::BotFatherV1
    }
    fn capabilities(&self) -> TelegramCapabilities {
        TelegramCapabilities {
            supported: true,
            reason: None,
            supports_bot_dm: true,
            supports_streaming_edits: true,
            supports_confirmation_cards: true,
            supports_miniapps_proxy: true,
            supports_companion_ipc: false,
            supports_client_hooks: false,
            supports_design_lane: false,
        }
    }
    async fn start(&self) -> dictator_liberated_telegram::Result<()> {
        Ok(())
    }
    async fn stop(&self) -> dictator_liberated_telegram::Result<()> {
        Ok(())
    }
    async fn status(&self) -> TelegramTransportStatus {
        TelegramTransportStatus {
            kind: TelegramTransportKind::BotFatherV1,
            phase: PollingPhase::Off,
            paired_owner_chat_id: None,
            bot_username: None,
            conflict_409_count_3h: 0,
            last_error: None,
        }
    }
    async fn start_pairing(&self) -> dictator_liberated_telegram::Result<PairingSession> {
        Err(TelegramError::Stopped)
    }
    async fn cancel_pairing(&self) -> dictator_liberated_telegram::Result<()> {
        Ok(())
    }
    async fn disconnect(&self) -> dictator_liberated_telegram::Result<()> {
        Ok(())
    }
    fn subscribe_events(&self) -> broadcast::Receiver<TelegramInboundEvent> {
        self.tx.subscribe()
    }
    async fn send_message(
        &self,
        _req: OutboundMessage,
    ) -> dictator_liberated_telegram::Result<SentMessageReceipt> {
        Err(TelegramError::Stopped)
    }
    async fn edit_message(&self, _req: EditMessageRequest) -> dictator_liberated_telegram::Result<()> {
        Err(TelegramError::Stopped)
    }
    async fn send_chat_action(
        &self,
        _chat_id: i64,
        _action: ChatAction,
    ) -> dictator_liberated_telegram::Result<()> {
        Err(TelegramError::Stopped)
    }
    async fn send_confirmation_card(
        &self,
        _card: RemoteConfirmationCard,
    ) -> dictator_liberated_telegram::Result<String> {
        Err(TelegramError::Stopped)
    }
    async fn update_confirmation_card(
        &self,
        _msg_ref: &str,
        _outcome: &str,
    ) -> dictator_liberated_telegram::Result<()> {
        Err(TelegramError::Stopped)
    }
    async fn execute_action(
        &self,
        action: &str,
        _args: serde_json::Value,
    ) -> dictator_liberated_telegram::Result<serde_json::Value> {
        Err(TelegramError::UnsupportedInV1(format!(
            "action '{action}' unavailable in offline CLI"
        )))
    }
    async fn run_self_test(
        &self,
        _opts: SelfTestOptions,
    ) -> dictator_liberated_telegram::Result<SelfTestReport> {
        Err(TelegramError::Stopped)
    }
}

fn print_usage() {
    println!(
        "dictator-liberated-cli\n\
         Usage:\n\
         \tdictator-liberated-cli --worker-media\n\
         \tdictator-liberated-cli --worker-ui\n\
         \tdictator-liberated-cli <command> [args]\n\
         Commands:\n\
         \tvm <provision [--force] | start [--fresh] [--connect] | stop | reset | remove | status>\n\
         \tstatus\n\
         \treset\n\
         \tsecret <set-model-key | remove-model-key | list | set <NAME> | remove <NAME>>\n\
         \tmodel-probe [--repeat N] [--model ID] [--prompt TEXT] [--idle SECS] [--ping]\n\
         \tgolden-release <recipes|provision|seal|pack> <out_dir>\n\
         \task <chat_id> <text> [--temp]\n\
         \tcommand </slash_command [args]>\n\
         \teval [--suite NAME] [--case ID] [--json]\n\
         \tmemory <list | remember <kind> <text> | forget <id> | recall <query> | clear --confirm>\n\
         \tpermissions <status | enable | disable | full <on|off> | action <name> <rule> | block <chat> | unblock <chat> | limit <1..=100> | script <kind> <rule> | reset>\n\
         \ttelegram <catalog | status | pair | disconnect | self-test | permissions <...> | route <text> | <action> [json]>\n\
         \tdictation <toggle | start | stop | status>"
    );
}

#[tokio::main]
async fn main() -> ExitCode {
    let dispatch = parse_args(std::env::args());
    let platform = default_platform_services();
    let telegram: Arc<dyn TelegramTransport> = Arc::new(CliBotFatherTransport::new());
    let roots = default_roots();

    let result: dictator_liberated_core::CoreResult<String> = match dispatch {
        CliDispatch::WorkerMedia => return ExitCode::SUCCESS,
        CliDispatch::WorkerUi => return ExitCode::SUCCESS,
        CliDispatch::Help => {
            print_usage();
            return ExitCode::SUCCESS;
        }
        CliDispatch::Vm(rest) => match parse_vm_subcommand(&rest) {
            Ok(sub) => run_vm_subcommand(platform, telegram, &roots, sub).await,
            Err(e) => Err(e),
        },
        CliDispatch::Status => run_status_command(platform, telegram, &roots).await,
        CliDispatch::Reset => {
            run_vm_subcommand(platform, telegram, &roots, VmSubcommand::Reset).await
        }
        CliDispatch::Secret(rest) => {
            let stdin_val = if matches!(
                rest.first().map(String::as_str),
                Some("set-model-key" | "set")
            ) && ((rest.first().map(String::as_str) == Some("set-model-key")
                && rest.len() < 2)
                || (rest.first().map(String::as_str) == Some("set") && rest.len() < 3))
            {
                let mut buf = String::new();
                let _ = std::io::stdin().read_to_string(&mut buf);
                Some(buf)
            } else {
                None
            };
            match parse_secret_subcommand(&rest, stdin_val) {
                Ok(sub) => run_secret_subcommand(platform, &roots, sub).await,
                Err(e) => Err(e),
            }
        }
        CliDispatch::ModelProbe(rest) => match parse_model_probe_args(&rest) {
            Ok(opts) => run_model_probe(platform, &roots, opts).await,
            Err(e) => Err(e),
        },
        CliDispatch::GoldenRelease(rest) => run_golden_release_command(platform, &rest).await,
        CliDispatch::Ask(rest) => match parse_ask_args(&rest) {
            Ok(opts) => run_ask_command(platform, &roots, opts).await,
            Err(e) => Err(e),
        },
        CliDispatch::Command(rest) => run_slash_command_cli(platform, &roots, &rest).await,
        CliDispatch::Eval(rest) => match parse_eval_args(&rest) {
            Ok(opts) => run_eval_command(platform, &roots, opts).await,
            Err(e) => Err(e),
        },
        CliDispatch::Memory(rest) => match parse_memory_subcommand(&rest) {
            Ok(sub) => run_memory_subcommand(platform, &roots, sub).await,
            Err(e) => Err(e),
        },
        CliDispatch::Permissions(rest) => match parse_permissions_subcommand(&rest) {
            Ok(sub) => run_permissions_subcommand(platform, &roots, sub, false).await,
            Err(e) => Err(e),
        },
        CliDispatch::Telegram(rest) => match parse_telegram_subcommand(&rest) {
            Ok(sub) => run_telegram_subcommand(platform, telegram, &roots, sub, false).await,
            Err(e) => Err(e),
        },
        CliDispatch::Dictation(rest) => match parse_dictation_subcommand(&rest) {
            Ok(sub) => run_dictation_subcommand(&roots, sub).await,
            Err(e) => Err(e),
        },
        CliDispatch::Other(cmd) => {
            eprintln!("error: unknown command '{cmd}'");
            return ExitCode::FAILURE;
        }
    };

    match result {
        Ok(out) => {
            println!("{out}");
            ExitCode::SUCCESS
        }
        Err(e) => {
            eprintln!("error: {e}");
            ExitCode::FAILURE
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use dictator_liberated_platform_common::MockPlatformBundle;
    use tempfile::TempDir;

    #[test]
    fn parses_worker_flags_and_phase2_and_phase3_commands() {
        assert_eq!(
            parse_args(["dictator-liberated-cli".into(), "--worker-media".into()]),
            CliDispatch::WorkerMedia
        );
        assert_eq!(
            parse_args(["dictator-liberated-cli".into(), "--worker-ui".into()]),
            CliDispatch::WorkerUi
        );
        assert_eq!(
            parse_args(["dictator-liberated-cli".into(), "vm".into(), "provision".into()]),
            CliDispatch::Vm(vec!["provision".into()])
        );
        assert_eq!(
            parse_args([
                "dictator-liberated-cli".into(),
                "ask".into(),
                "123".into(),
                "hi".into()
            ]),
            CliDispatch::Ask(vec!["123".into(), "hi".into()])
        );
        assert_eq!(
            parse_args([
                "dictator-liberated-cli".into(),
                "eval".into(),
                "--suite".into(),
                "quick".into()
            ]),
            CliDispatch::Eval(vec!["--suite".into(), "quick".into()])
        );
        assert_eq!(
            parse_args(["dictator-liberated-cli".into(), "memory".into(), "list".into()]),
            CliDispatch::Memory(vec!["list".into()])
        );
        assert_eq!(
            parse_args(["dictator-liberated-cli".into(), "permissions".into(), "status".into()]),
            CliDispatch::Permissions(vec!["status".into()])
        );
        assert_eq!(
            parse_args(["dictator-liberated-cli".into(), "telegram".into(), "status".into()]),
            CliDispatch::Telegram(vec!["status".into()])
        );
        assert_eq!(
            parse_args(["dictator-liberated-cli".into(), "dictation".into(), "toggle".into()]),
            CliDispatch::Dictation(vec!["toggle".into()])
        );
        assert_eq!(parse_args(["dictator-liberated-cli".into()]), CliDispatch::Help);
    }

    #[tokio::test]
    async fn cli_vm_secret_probe_and_golden_release_end_to_end_with_mock_bundle() {
        let dir = TempDir::new().unwrap();
        let roots = StorageRoots::resolve_with_env(dir.path(), None, |_| None);
        let bundle = Arc::new(MockPlatformBundle::new());
        let telegram: Arc<dyn TelegramTransport> = Arc::new(CliBotFatherTransport::new());

        let prov = run_vm_subcommand(
            bundle.clone(),
            telegram.clone(),
            &roots,
            parse_vm_subcommand(&["provision".into()]).unwrap(),
        )
        .await
        .unwrap();
        assert!(prov.contains("provisioned"));

        let started = run_vm_subcommand(
            bundle.clone(),
            telegram.clone(),
            &roots,
            parse_vm_subcommand(&["start".into(), "--fresh".into()]).unwrap(),
        )
        .await
        .unwrap();
        assert!(started.contains("Ready"));

        let status = run_status_command(bundle.clone(), telegram.clone(), &roots)
            .await
            .unwrap();
        assert!(status.contains("BotFatherV1"));

        run_vm_subcommand(
            bundle.clone(),
            telegram.clone(),
            &roots,
            parse_vm_subcommand(&["stop".into()]).unwrap(),
        )
        .await
        .unwrap();
        run_vm_subcommand(
            bundle.clone(),
            telegram.clone(),
            &roots,
            parse_vm_subcommand(&["reset".into()]).unwrap(),
        )
        .await
        .unwrap();

        let set_sub = parse_secret_subcommand(
            &["set".into(), "MY_API_KEY".into()],
            Some("  secret-val-123  \n".into()),
        )
        .unwrap();
        run_secret_subcommand(bundle.clone(), &roots, set_sub)
            .await
            .unwrap();
        let list_out = run_secret_subcommand(
            bundle.clone(),
            &roots,
            parse_secret_subcommand(&["list".into()], None).unwrap(),
        )
        .await
        .unwrap();
        assert!(list_out.contains("MY_API_KEY"));

        let ping_opts = parse_model_probe_args(&["--ping".into()]).unwrap();
        let ping_out = run_model_probe(bundle.clone(), &roots, ping_opts)
            .await
            .unwrap();
        assert!(ping_out.contains("ping=pong"));
        assert!(ping_out.contains("configured=false"));

        run_secret_subcommand(
            bundle.clone(),
            &roots,
            parse_secret_subcommand(&["set-model-key".into(), "sk-test-123456".into()], None)
                .unwrap(),
        )
        .await
        .unwrap();

        let persistence = dictator_liberated_core::persistence::PersistenceManager::new(bundle.atomic_fs());
        let mut cfg = persistence
            .load_json_resilient::<dictator_liberated_core::config::HarnessConfig>(&roots.config_path(), true)
            .await
            .unwrap()
            .value;
        cfg.primary_model = "test/model".into();
        persistence
            .save_json_atomic(&roots.config_path(), &cfg)
            .await
            .unwrap();

        bundle
            .network_http
            .canned_responses
            .lock()
            .unwrap()
            .push_back(dictator_liberated_platform_common::EphemeralHttpResponse {
                status: 200,
                headers: Default::default(),
                body: br#"{"choices":[{"message":{"content":"OK"}}]}"#.to_vec(),
                resolved_remote_ip: None,
            });
        let probe_opts = parse_model_probe_args(&[
            "--repeat".into(),
            "1".into(),
            "--model".into(),
            "test/model".into(),
        ])
        .unwrap();
        let probe_out = run_model_probe(bundle.clone(), &roots, probe_opts)
            .await
            .unwrap();
        assert!(probe_out.contains("reply=OK"));

        run_secret_subcommand(
            bundle.clone(),
            &roots,
            parse_secret_subcommand(&["remove-model-key".into()], None).unwrap(),
        )
        .await
        .unwrap();
        let ping_after = run_model_probe(
            bundle.clone(),
            &roots,
            parse_model_probe_args(&["--ping".into()]).unwrap(),
        )
        .await
        .unwrap();
        assert!(ping_after.contains("configured=false"));

        let golden_out_dir = dir.path().join("golden-out");
        let artifact = run_golden_release_command(
            bundle,
            &["pack".into(), golden_out_dir.to_string_lossy().into_owned()],
        )
        .await
        .unwrap();
        assert!(PathBuf::from(artifact).exists());
    }

    #[tokio::test]
    async fn cli_ask_eval_memory_and_permissions_with_mock_bundle() {
        let dir = TempDir::new().unwrap();
        let roots = StorageRoots::resolve_with_env(dir.path(), None, |_| None);
        let bundle = Arc::new(MockPlatformBundle::new());

        // ask (both slash & turn)
        let ask_out = run_ask_command(
            bundle.clone(),
            &roots,
            parse_ask_args(&["12345".into(), "hello".into(), "--temp".into()]).unwrap(),
        )
        .await
        .unwrap();
        assert!(ask_out.contains("turn_dispatched"));
        let cmd_out = run_slash_command_cli(bundle.clone(), &roots, &["/status".into()])
            .await
            .unwrap();
        assert!(cmd_out.contains("provider=openrouter"));

        // eval
        let eval_out = run_eval_command(
            bundle.clone(),
            &roots,
            parse_eval_args(&["--suite".into(), "quick".into(), "--json".into()]).unwrap(),
        )
        .await
        .unwrap();
        assert!(eval_out.contains("\"passed_count\": 1"));

        // memory remember -> recall -> list -> forget -> clear
        run_memory_subcommand(
            bundle.clone(),
            &roots,
            parse_memory_subcommand(&[
                "remember".into(),
                "project".into(),
                "Dictator".into(),
                "CLI".into(),
            ])
            .unwrap(),
        )
        .await
        .unwrap();
        let recalled = run_memory_subcommand(
            bundle.clone(),
            &roots,
            parse_memory_subcommand(&["recall".into(), "Dictator".into()]).unwrap(),
        )
        .await
        .unwrap();
        assert!(recalled.contains("Dictator CLI"));
        assert!(run_memory_subcommand(
            bundle.clone(),
            &roots,
            parse_memory_subcommand(&["clear".into()]).unwrap(),
        )
        .await
        .is_err());
        run_memory_subcommand(
            bundle.clone(),
            &roots,
            parse_memory_subcommand(&["clear".into(), "--confirm".into()]).unwrap(),
        )
        .await
        .unwrap();

        // permissions: loosening refused without desktop confirmation, tightening succeeds
        assert!(run_permissions_subcommand(
            bundle.clone(),
            &roots,
            parse_permissions_subcommand(&["full".into(), "on".into()]).unwrap(),
            false,
        )
        .await
        .is_err());
        run_permissions_subcommand(
            bundle.clone(),
            &roots,
            parse_permissions_subcommand(&["action".into(), "send_message".into(), "deny".into()])
                .unwrap(),
            false,
        )
        .await
        .unwrap();

        // F-4B: `permissions reset` loosening (e.g. relaxing a Deny rule) is refused without desktop confirmation
        assert!(run_permissions_subcommand(
            bundle.clone(),
            &roots,
            parse_permissions_subcommand(&["reset".into()]).unwrap(),
            false,
        )
        .await
        .is_err());
        // With desktop confirmation, reset succeeds and re-seals vault
        run_permissions_subcommand(
            bundle.clone(),
            &roots,
            parse_permissions_subcommand(&["reset".into()]).unwrap(),
            true,
        )
        .await
        .unwrap();

        // Phase 4: telegram CLI subcommands (catalog, status, permissions, route, unsupported userbot)
        let tg: Arc<dyn TelegramTransport> = Arc::new(CliBotFatherTransport::new());
        let cat = crate::commands_telegram::run_telegram_subcommand(
            bundle.clone(),
            tg.clone(),
            &roots,
            crate::commands_telegram::parse_telegram_subcommand(&[]).unwrap(),
            false,
        )
        .await
        .unwrap();
        assert!(cat.contains("widget.send"));
        assert!(cat.contains("UnsupportedInV1"));

        let tg_status = crate::commands_telegram::run_telegram_subcommand(
            bundle.clone(),
            tg.clone(),
            &roots,
            crate::commands_telegram::parse_telegram_subcommand(&["status".into()]).unwrap(),
            false,
        )
        .await
        .unwrap();
        assert!(tg_status.contains("BotFatherV1"));

        let tg_perm = crate::commands_telegram::run_telegram_subcommand(
            bundle.clone(),
            tg.clone(),
            &roots,
            crate::commands_telegram::parse_telegram_subcommand(&[
                "permissions".into(),
                "status".into(),
            ])
            .unwrap(),
            false,
        )
        .await
        .unwrap();
        assert!(tg_perm.contains("\"version\": 2"));

        let tg_route = crate::commands_telegram::run_telegram_subcommand(
            bundle.clone(),
            tg.clone(),
            &roots,
            crate::commands_telegram::parse_telegram_subcommand(&[
                "route".into(),
                "any".into(),
                "unread".into(),
            ])
            .unwrap(),
            false,
        )
        .await
        .unwrap();
        assert!(tg_route.contains("BotFatherV1"));

        let tg_err = crate::commands_telegram::run_telegram_subcommand(
            bundle.clone(),
            tg.clone(),
            &roots,
            crate::commands_telegram::parse_telegram_subcommand(&[
                "telegram.read_messages".into(),
                "{}".into(),
            ])
            .unwrap(),
            false,
        )
        .await
        .unwrap_err();
        assert!(tg_err.to_string().contains("unsupported in v1"));

        let tg_disc = crate::commands_telegram::run_telegram_subcommand(
            bundle,
            tg,
            &roots,
            crate::commands_telegram::parse_telegram_subcommand(&["disconnect".into()]).unwrap(),
            false,
        )
        .await
        .unwrap();
        assert!(tg_disc.contains("disconnected"));
    }
}

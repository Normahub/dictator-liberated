use std::sync::Arc;

use chrono::Utc;
use dictator_liberated_core::config::{HarnessConfig, StorageRoots};
use dictator_liberated_core::fast_path::{
    classify_instant_or_pattern, is_fast_path_eligible, FastPathEligibilityInput, FastPathRouter,
};
use dictator_liberated_core::persistence::PersistenceManager;
use dictator_liberated_core::sealing::VaultSealService;
use dictator_liberated_core::strict_json::parse_strict_json;
use dictator_liberated_core::tool_catalog::{build_default_tool_catalog, V1SupportStatus};
use dictator_liberated_core::{CoreError, CoreResult};
use dictator_liberated_platform_common::PlatformServices;
use dictator_liberated_telegram::{SelfTestOptions, TelegramTransport};

use crate::commands_permissions::{parse_permissions_subcommand, run_permissions_subcommand};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TelegramSubcommand {
    Catalog,
    Status,
    Pair,
    Disconnect,
    SelfTest(SelfTestOptions),
    Permissions(Vec<String>),
    Route {
        text: String,
        chat_names: Vec<String>,
        chat_id: Option<String>,
    },
    ExecuteAction {
        action: String,
        args_json: Option<String>,
    },
}

pub fn parse_telegram_subcommand(args: &[String]) -> CoreResult<TelegramSubcommand> {
    let Some(sub) = args.first().map(String::as_str) else {
        return Ok(TelegramSubcommand::Catalog);
    };
    let rest = &args[1..];
    match sub {
        "catalog" | "list" => Ok(TelegramSubcommand::Catalog),
        "status" => Ok(TelegramSubcommand::Status),
        "pair" => Ok(TelegramSubcommand::Pair),
        "disconnect" => Ok(TelegramSubcommand::Disconnect),
        "permissions" => Ok(TelegramSubcommand::Permissions(rest.to_vec())),
        "self-test" | "selftest" => {
            let mut opts = SelfTestOptions {
                check_webhook_reclamation: true,
                check_send_edit: true,
            };
            for flag in rest {
                match flag.as_str() {
                    "--reads-only" => {
                        opts.check_send_edit = false;
                        opts.check_webhook_reclamation = false;
                    }
                    "--all" => {
                        opts.check_webhook_reclamation = true;
                        opts.check_send_edit = true;
                    }
                    "--no-webhook" => {
                        opts.check_webhook_reclamation = false;
                    }
                    "--contact" | "--call" => {}
                    other => {
                        return Err(CoreError::InvalidInput(format!(
                            "unknown telegram self-test flag '{other}'"
                        )));
                    }
                }
            }
            Ok(TelegramSubcommand::SelfTest(opts))
        }
        "route" => {
            let mut chat_names = Vec::new();
            let mut chat_id = None;
            let mut words = Vec::new();
            let mut i = 0;
            while i < rest.len() {
                match rest[i].as_str() {
                    "--chats" => {
                        let raw = rest.get(i + 1).ok_or_else(|| {
                            CoreError::InvalidInput("--chats requires pipe-delimited names".into())
                        })?;
                        chat_names = raw
                            .split('|')
                            .map(|s| s.trim().to_string())
                            .filter(|s| !s.is_empty())
                            .collect();
                        i += 2;
                    }
                    "--chat-id" => {
                        let cid = rest.get(i + 1).ok_or_else(|| {
                            CoreError::InvalidInput("--chat-id requires value".into())
                        })?;
                        chat_id = Some(cid.clone());
                        i += 2;
                    }
                    other => {
                        words.push(other.to_string());
                        i += 1;
                    }
                }
            }
            let text = words.join(" ");
            if text.trim().is_empty() {
                return Err(CoreError::InvalidInput(
                    "usage: telegram route <text> [--chats a|b] [--chat-id ID]".into(),
                ));
            }
            Ok(TelegramSubcommand::Route {
                text,
                chat_names,
                chat_id,
            })
        }
        action => Ok(TelegramSubcommand::ExecuteAction {
            action: action.to_string(),
            args_json: rest.first().cloned(),
        }),
    }
}

pub async fn run_telegram_subcommand(
    platform: Arc<dyn PlatformServices>,
    telegram: Arc<dyn TelegramTransport>,
    roots: &StorageRoots,
    sub: TelegramSubcommand,
    desktop_confirmed: bool,
) -> CoreResult<String> {
    let persistence = PersistenceManager::new(platform.atomic_fs());
    let mut cfg = persistence
        .load_json_resilient::<HarnessConfig>(&roots.config_path(), true)
        .await?
        .value;

    match sub {
        TelegramSubcommand::Catalog => {
            let catalog = build_default_tool_catalog(telegram.transport_kind());
            let mut lines = Vec::new();
            for tool in catalog {
                let status = match tool.v1_support {
                    V1SupportStatus::Active => "active".to_string(),
                    V1SupportStatus::UnsupportedInV1 { ref reason } => {
                        format!("UnsupportedInV1 ({reason})")
                    }
                };
                lines.push(format!(
                    "{} [{}] (timeout={}s): {} — {}",
                    tool.name,
                    tool.service.service_id(),
                    tool.service.timeout_secs(),
                    status,
                    tool.description
                ));
            }
            Ok(lines.join("\n"))
        }
        TelegramSubcommand::Status => {
            let st = telegram.status().await;
            let caps = telegram.capabilities();
            Ok(format!(
                "transport={:?}\nsupported={}\nphase={:?}\npaired_config={}\npaired_owner_chat_id={:?}\nbot_username={:?}\nconflict_409_count_3h={}\ncompanion_ipc={}\nclient_hooks={}\ndesign_lane={}",
                st.kind,
                caps.supported,
                st.phase,
                cfg.paired,
                st.paired_owner_chat_id,
                st.bot_username,
                st.conflict_409_count_3h,
                caps.supports_companion_ipc,
                caps.supports_client_hooks,
                caps.supports_design_lane,
            ))
        }
        TelegramSubcommand::Pair => {
            let session = telegram.start_pairing().await?;
            Ok(format!(
                "pairing_code={}\nexpires_in_secs={}\ndeep_link={:?}",
                session.code, session.expires_in_secs, session.deep_link
            ))
        }
        TelegramSubcommand::Disconnect => {
            telegram.disconnect().await?;
            let seal = VaultSealService::new(
                platform.secret_vault(),
                Arc::new(PersistenceManager::new(platform.atomic_fs())),
            );
            seal.disconnect_pairing(&roots.vault_service, &mut cfg)
                .await?;
            persistence
                .save_json_atomic(&roots.config_path(), &cfg)
                .await?;
            Ok("telegram disconnected".to_string())
        }
        TelegramSubcommand::SelfTest(opts) => {
            let report = telegram.run_self_test(opts).await?;
            Ok(serde_json::to_string_pretty(&report)?)
        }
        TelegramSubcommand::Permissions(perm_args) => {
            let parsed = parse_permissions_subcommand(&perm_args)?;
            run_permissions_subcommand(platform, roots, parsed, desktop_confirmed).await
        }
        TelegramSubcommand::Route {
            text,
            chat_names,
            chat_id,
        } => {
            let elig = FastPathEligibilityInput {
                text: text.clone(),
                forwarded: false,
                has_attachments: false,
                has_goal_command: false,
                plan_mode: false,
                custom_agent: false,
                eval_chat: false,
                active_goal: false,
                temporary_chat: false,
            };
            if !is_fast_path_eligible(&elig) {
                return Ok(format!(
                    "delegate_main_agent chat_id={:?} reason=not_fast_path_eligible",
                    chat_id
                ));
            }
            let router = FastPathRouter::new();
            let dir = router
                .refresh_directory_if_needed(telegram.as_ref(), Utc::now())
                .await?;
            let matched: Vec<String> = if chat_names.is_empty() {
                dir.chats
            } else {
                chat_names
            };
            match classify_instant_or_pattern(&text, false, &matched) {
                Some(intent) => Ok(format!(
                    "fast_path={intent:?} chat_id={:?} transport={:?}",
                    chat_id,
                    telegram.transport_kind()
                )),
                None => Ok(format!(
                    "delegate_main_agent chat_id={:?} reason=no_fast_path_match",
                    chat_id
                )),
            }
        }
        TelegramSubcommand::ExecuteAction { action, args_json } => {
            let args_val = match args_json {
                Some(raw) => parse_strict_json(&raw)?,
                None => serde_json::json!({}),
            };
            let res = telegram.execute_action(&action, args_val).await?;
            Ok(serde_json::to_string_pretty(&res)?)
        }
    }
}

use std::sync::Arc;

use dictator_liberated_core::config::{
    HarnessConfig, HostScriptsPolicy, RuleDecision, StorageRoots, TelegramPolicy,
};
use dictator_liberated_core::persistence::PersistenceManager;
use dictator_liberated_core::sealing::{SealedPolicySnapshot, VaultSealService};
use dictator_liberated_core::{CoreError, CoreResult};
use dictator_liberated_platform_common::{HostScriptKind, PlatformServices};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PermissionsSubcommand {
    Status,
    SetEnabled(bool),
    SetFullAccess(bool),
    SetActionRule {
        action: String,
        decision: RuleDecision,
    },
    BlockChat(String),
    UnblockChat(String),
    SetMaxMessages(u32),
    SetScriptRule {
        script: HostScriptKind,
        decision: RuleDecision,
    },
    Reset,
}

pub fn parse_permissions_subcommand(args: &[String]) -> CoreResult<PermissionsSubcommand> {
    let Some(sub) = args.first().map(String::as_str) else {
        return Ok(PermissionsSubcommand::Status);
    };
    match sub {
        "status" => Ok(PermissionsSubcommand::Status),
        "enable" => Ok(PermissionsSubcommand::SetEnabled(true)),
        "disable" => Ok(PermissionsSubcommand::SetEnabled(false)),
        "full" => {
            let val = args.get(1).map(String::as_str).unwrap_or("");
            match val {
                "on" | "true" => Ok(PermissionsSubcommand::SetFullAccess(true)),
                "off" | "false" => Ok(PermissionsSubcommand::SetFullAccess(false)),
                _ => Err(CoreError::InvalidInput(
                    "usage: permissions full <on|off>".into(),
                )),
            }
        }
        "action" => {
            let action = args
                .get(1)
                .ok_or_else(|| {
                    CoreError::InvalidInput(
                        "usage: permissions action <name> <allow|confirm|deny>".into(),
                    )
                })?
                .clone();
            let raw_dec = args.get(2).map(String::as_str).unwrap_or("");
            let decision = parse_decision_strict(raw_dec)?;
            Ok(PermissionsSubcommand::SetActionRule { action, decision })
        }
        "block" => {
            let chat = args
                .get(1)
                .ok_or_else(|| CoreError::InvalidInput("usage: permissions block <chat>".into()))?
                .clone();
            Ok(PermissionsSubcommand::BlockChat(chat))
        }
        "unblock" => {
            let chat = args
                .get(1)
                .ok_or_else(|| CoreError::InvalidInput("usage: permissions unblock <chat>".into()))?
                .clone();
            Ok(PermissionsSubcommand::UnblockChat(chat))
        }
        "limit" => {
            let n = args
                .get(1)
                .and_then(|s| s.parse::<u32>().ok())
                .filter(|n| (1..=100).contains(n))
                .ok_or_else(|| {
                    CoreError::InvalidInput("usage: permissions limit <1..=100>".into())
                })?;
            Ok(PermissionsSubcommand::SetMaxMessages(n))
        }
        "script" => {
            let kind = parse_script_kind(args.get(1).map(String::as_str).unwrap_or(""))?;
            let decision = parse_decision_strict(args.get(2).map(String::as_str).unwrap_or(""))?;
            Ok(PermissionsSubcommand::SetScriptRule {
                script: kind,
                decision,
            })
        }
        "reset" => Ok(PermissionsSubcommand::Reset),
        other => Err(CoreError::InvalidInput(format!(
            "unknown permissions subcommand '{other}'"
        ))),
    }
}

fn parse_decision_strict(raw: &str) -> CoreResult<RuleDecision> {
    match raw.trim().to_ascii_lowercase().as_str() {
        "allow" => Ok(RuleDecision::Allow),
        "confirm" | "ask" => Ok(RuleDecision::Confirm),
        "deny" | "never" => Ok(RuleDecision::Deny),
        other => Err(CoreError::InvalidInput(format!(
            "invalid rule '{other}' (expected allow, confirm, or deny)"
        ))),
    }
}

fn parse_script_kind(raw: &str) -> CoreResult<HostScriptKind> {
    match raw.trim().to_ascii_lowercase().as_str() {
        "show_notification" | "notification" => Ok(HostScriptKind::ShowNotification),
        "set_volume" | "volume" => Ok(HostScriptKind::SetVolume),
        "create_note" | "note" => Ok(HostScriptKind::CreateNote),
        "todays_events" | "events" => Ok(HostScriptKind::TodaysEvents),
        "open_https_link" | "open_link" => Ok(HostScriptKind::OpenHttpsLink),
        other => Err(CoreError::InvalidInput(format!(
            "unknown host script '{other}'"
        ))),
    }
}

/// Applies permission updates. Any loosening requires interactive confirmation from the running
/// desktop app (`desktop_confirmed = true`) and is refused otherwise (Section 4.3.2 / 7.4.3).
pub async fn run_permissions_subcommand(
    platform: Arc<dyn PlatformServices>,
    roots: &StorageRoots,
    sub: PermissionsSubcommand,
    desktop_confirmed: bool,
) -> CoreResult<String> {
    let persistence = PersistenceManager::new(platform.atomic_fs());
    let mut tg = persistence
        .load_json_resilient::<TelegramPolicy>(&roots.telegram_policy_path(), true)
        .await?
        .value;
    tg.migrate_to_v2();
    let mut hs = persistence
        .load_json_resilient::<HostScriptsPolicy>(&roots.host_scripts_policy_path(), true)
        .await?
        .value;

    let mut is_loosening = false;
    match &sub {
        PermissionsSubcommand::Status => {
            return Ok(serde_json::to_string_pretty(&serde_json::json!({
                "telegram": tg,
                "host_scripts": hs,
            }))?);
        }
        PermissionsSubcommand::SetEnabled(true) if !tg.enabled => is_loosening = true,
        PermissionsSubcommand::SetFullAccess(true) if !tg.full_access => is_loosening = true,
        PermissionsSubcommand::SetActionRule { action, decision } => {
            let cur = tg
                .per_action_rules
                .get(action)
                .copied()
                .unwrap_or(RuleDecision::Confirm);
            if *decision > cur {
                is_loosening = true;
            }
        }
        PermissionsSubcommand::UnblockChat(_) => is_loosening = true,
        PermissionsSubcommand::SetMaxMessages(n) if *n > tg.max_messages_per_read => {
            is_loosening = true;
        }
        PermissionsSubcommand::SetScriptRule { script, decision }
            if *decision > hs.rule_for(*script) =>
        {
            is_loosening = true;
        }
        PermissionsSubcommand::Reset => {
            let def_tg = TelegramPolicy::default();
            let def_hs = HostScriptsPolicy::default();
            let relaxes_tg = !tg.enabled
                || !tg.blocked_chats.is_empty()
                || tg.max_messages_per_read < def_tg.max_messages_per_read
                || tg.saved_messages_rule < def_tg.saved_messages_rule
                || tg
                    .per_action_rules
                    .values()
                    .any(|&r| r < RuleDecision::Confirm);
            let relaxes_hs = !hs.enabled
                || hs.rules.iter().any(|(k, &r)| {
                    let def = def_hs
                        .rules
                        .get(k)
                        .copied()
                        .unwrap_or(RuleDecision::Confirm);
                    r < def
                });
            if relaxes_tg || relaxes_hs {
                is_loosening = true;
            }
        }
        _ => {}
    }

    if is_loosening && !desktop_confirmed {
        return Err(CoreError::Security(
            "refused: loosening permission rules from CLI requires interactive confirmation in running desktop app".into(),
        ));
    }

    match sub {
        PermissionsSubcommand::Status => unreachable!(),
        PermissionsSubcommand::SetEnabled(v) => tg.enabled = v,
        PermissionsSubcommand::SetFullAccess(v) => tg.full_access = v,
        PermissionsSubcommand::SetActionRule { action, decision } => {
            tg.per_action_rules.insert(action, decision);
        }
        PermissionsSubcommand::BlockChat(chat) => {
            if !tg
                .blocked_chats
                .iter()
                .any(|c| c.eq_ignore_ascii_case(&chat))
            {
                tg.blocked_chats.push(chat);
            }
        }
        PermissionsSubcommand::UnblockChat(chat) => {
            tg.blocked_chats.retain(|c| !c.eq_ignore_ascii_case(&chat));
        }
        PermissionsSubcommand::SetMaxMessages(n) => tg.max_messages_per_read = n,
        PermissionsSubcommand::SetScriptRule { script, decision } => {
            hs.set_rule(script, decision);
        }
        PermissionsSubcommand::Reset => {
            tg = TelegramPolicy::default();
            hs = HostScriptsPolicy::default();
        }
    }

    persistence
        .save_json_atomic(&roots.telegram_policy_path(), &tg)
        .await?;
    persistence
        .save_json_atomic(&roots.host_scripts_policy_path(), &hs)
        .await?;

    let cfg = persistence
        .load_json_resilient::<HarnessConfig>(&roots.config_path(), true)
        .await?
        .value;
    let persistence_arc = Arc::new(persistence);
    let seal_svc = VaultSealService::new(platform.secret_vault(), persistence_arc);
    let snap = SealedPolicySnapshot::from_states(&cfg, &tg, &hs);
    seal_svc.seal_policies(roots, &snap).await?;

    Ok("permissions updated".to_string())
}

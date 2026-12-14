use std::sync::Arc;

use chrono::Utc;
use dictator_liberated_core::config::{HarnessConfig, StorageRoots};
use dictator_liberated_core::persistence::PersistenceManager;
use dictator_liberated_core::slash_commands::{dispatch_builtin_command, parse_slash_command};
use dictator_liberated_core::turn_queue::TurnQueueManager;
use dictator_liberated_core::{CoreError, CoreResult};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AskOptions {
    pub chat_id: String,
    pub text: String,
    pub temporary: bool,
}

pub fn parse_ask_args(args: &[String]) -> CoreResult<AskOptions> {
    let mut chat_id: Option<String> = None;
    let mut temporary = false;
    let mut text_parts = Vec::new();

    for arg in args {
        if arg == "--temp" || arg == "--temporary" {
            temporary = true;
        } else if chat_id.is_none() {
            chat_id = Some(arg.clone());
        } else {
            text_parts.push(arg.clone());
        }
    }

    let chat = chat_id
        .filter(|s| !s.trim().is_empty())
        .ok_or_else(|| CoreError::InvalidInput("usage: ask <chat_id> <text> [--temp]".into()))?;
    let text = text_parts.join(" ");
    if text.trim().is_empty() {
        return Err(CoreError::InvalidInput(
            "usage: ask <chat_id> <text> [--temp]".into(),
        ));
    }

    Ok(AskOptions {
        chat_id: chat,
        text,
        temporary,
    })
}

pub async fn run_ask_command(
    platform: Arc<dyn dictator_liberated_platform_common::PlatformServices>,
    roots: &StorageRoots,
    opts: AskOptions,
) -> CoreResult<String> {
    let persistence = PersistenceManager::new(platform.atomic_fs());
    let cfg = persistence
        .load_json_resilient::<HarnessConfig>(&roots.config_path(), true)
        .await?
        .value;

    if let Some(parsed) = parse_slash_command(&opts.text) {
        let reply = dispatch_builtin_command(&parsed, &cfg, &[])?;
        if reply.handled {
            return Ok(reply.reply_text);
        }
    }

    let tq = TurnQueueManager::new();
    let token = uuid::Uuid::new_v4();
    let enq = tq
        .enqueue(
            &opts.chat_id,
            "cli-root",
            token,
            &opts.text,
            true,
            true,
            Utc::now(),
        )
        .await?;

    let model_display = if cfg.primary_model.trim().is_empty() {
        "(none selected)"
    } else {
        cfg.primary_model.as_str()
    };
    let payload = serde_json::json!({
        "type": "turn_dispatched",
        "chat_id": opts.chat_id,
        "turn_id": enq.turn.turn_id,
        "temporary": opts.temporary,
        "model": model_display,
    });
    Ok(serde_json::to_string(&payload)?)
}

pub async fn run_slash_command_cli(
    platform: Arc<dyn dictator_liberated_platform_common::PlatformServices>,
    roots: &StorageRoots,
    args: &[String],
) -> CoreResult<String> {
    let raw = args.join(" ");
    let parsed = parse_slash_command(&raw)
        .ok_or_else(|| CoreError::InvalidInput("usage: command </slash_command [args]>".into()))?;
    let persistence = PersistenceManager::new(platform.atomic_fs());
    let cfg = persistence
        .load_json_resilient::<HarnessConfig>(&roots.config_path(), true)
        .await?
        .value;
    let reply = dispatch_builtin_command(&parsed, &cfg, &[])?;
    Ok(reply.reply_text)
}

use serde::{Deserialize, Serialize};

use crate::config::HarnessConfig;
use crate::error::{CoreError, CoreResult};
use crate::plugins::{builtin_vm_plugins, CustomPluginManifest};

pub const BUILTIN_COMMAND_NAMES: [&str; 29] = [
    "harness",
    "commands",
    "status",
    "model",
    "models",
    "plugins",
    "install",
    "plugin",
    "uninstall",
    "tasks",
    "stop",
    "agents",
    "ask",
    "memory",
    "remember",
    "forget",
    "recall",
    "mcp",
    "vm",
    "permissions",
    "block",
    "unblock",
    "scripts",
    "secrets",
    "approvals",
    "login",
    "logout",
    "restart",
    "limit",
];

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ParsedSlashCommand {
    pub command: String,
    pub args: Vec<String>,
    pub trailing_payload: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CommandSuggestion {
    pub command: String,
    pub description: String,
    pub from_plugin: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SlashCommandReply {
    pub handled: bool,
    pub reply_text: String,
}

/// Parses a slash command: strips `@bot_username` suffix, lowercases command, strips leading `#` on numeric IDs.
pub fn parse_slash_command(input: &str) -> Option<ParsedSlashCommand> {
    let trimmed = input.trim();
    let without_slash = trimmed.strip_prefix('/')?;
    if without_slash.is_empty() {
        return None;
    }

    let mut parts = without_slash.splitn(2, char::is_whitespace);
    let raw_cmd = parts.next()?.trim();
    let cmd_no_bot = raw_cmd.split('@').next().unwrap_or(raw_cmd);
    let command = cmd_no_bot.to_ascii_lowercase();
    if command.is_empty() {
        return None;
    }

    let trailing = parts.next().unwrap_or("").trim();
    let args: Vec<String> = trailing
        .split_whitespace()
        .map(|tok| {
            if let Some(rest) = tok.strip_prefix('#') {
                if rest.bytes().all(|b| b.is_ascii_digit()) && !rest.is_empty() {
                    return rest.to_string();
                }
            }
            tok.to_string()
        })
        .collect();

    Some(ParsedSlashCommand {
        command,
        args,
        trailing_payload: trailing.to_string(),
    })
}

/// Lists built-in commands + plan/goal + non-conflicting custom plugin commands (`GET /v1/commands`).
#[must_use]
pub fn suggested_commands(custom_plugins: &[CustomPluginManifest]) -> Vec<CommandSuggestion> {
    let mut out = vec![
        CommandSuggestion {
            command: "status".into(),
            description: "Show harness, VM, and model status".into(),
            from_plugin: false,
        },
        CommandSuggestion {
            command: "model".into(),
            description: "Show or switch active model and effort".into(),
            from_plugin: false,
        },
        CommandSuggestion {
            command: "models".into(),
            description: "List available models (up to 40)".into(),
            from_plugin: false,
        },
        CommandSuggestion {
            command: "plugins".into(),
            description: "List VM and integration plugins".into(),
            from_plugin: false,
        },
        CommandSuggestion {
            command: "memory".into(),
            description: "Review or clear local memories".into(),
            from_plugin: false,
        },
        CommandSuggestion {
            command: "remember".into(),
            description: "Save a durable memory fact".into(),
            from_plugin: false,
        },
        CommandSuggestion {
            command: "recall".into(),
            description: "Search memories and past turns".into(),
            from_plugin: false,
        },
        CommandSuggestion {
            command: "goal".into(),
            description: "Set, check, or clear an autonomous chat goal".into(),
            from_plugin: false,
        },
        CommandSuggestion {
            command: "plan".into(),
            description: "Run in read-only planning mode (<= 12 steps)".into(),
            from_plugin: false,
        },
        CommandSuggestion {
            command: "loop".into(),
            description: "Manage recurring fixed or self-paced chat loops".into(),
            from_plugin: false,
        },
        CommandSuggestion {
            command: "tasks".into(),
            description: "List recent background tasks".into(),
            from_plugin: false,
        },
        CommandSuggestion {
            command: "agents".into(),
            description: "List or manage custom agents".into(),
            from_plugin: false,
        },
        CommandSuggestion {
            command: "permissions".into(),
            description: "Inspect or update messaging permission rules".into(),
            from_plugin: false,
        },
        CommandSuggestion {
            command: "commands".into(),
            description: "List available slash commands".into(),
            from_plugin: false,
        },
        CommandSuggestion {
            command: "help".into(),
            description: "Show available Hermes & harness commands".into(),
            from_plugin: false,
        },
        CommandSuggestion {
            command: "effort".into(),
            description: "Show or switch reasoning effort level".into(),
            from_plugin: false,
        },
        CommandSuggestion {
            command: "compact".into(),
            description: "Compact conversation history context".into(),
            from_plugin: false,
        },
        CommandSuggestion {
            command: "skills".into(),
            description: "List or inspect available Hermes skills".into(),
            from_plugin: false,
        },
        CommandSuggestion {
            command: "web".into(),
            description: "Search or fetch public web pages via Hermes".into(),
            from_plugin: false,
        },
    ];

    for p in custom_plugins {
        if let Some(cmd) = &p.slash_command {
            if !out.iter().any(|c| c.command.eq_ignore_ascii_case(cmd)) {
                out.push(CommandSuggestion {
                    command: cmd.clone(),
                    description: p.summary.clone(),
                    from_plugin: true,
                });
            }
        }
    }
    out
}

/// Dispatches synchronous built-in slash commands cleanly.
pub fn dispatch_builtin_command(
    parsed: &ParsedSlashCommand,
    config: &HarnessConfig,
    custom_plugins: &[CustomPluginManifest],
) -> CoreResult<SlashCommandReply> {
    match parsed.command.as_str() {
        "harness" | "commands" | "help" => {
            let list: Vec<String> = suggested_commands(custom_plugins)
                .into_iter()
                .map(|c| format!("/{} - {}", c.command, c.description))
                .collect();
            Ok(SlashCommandReply {
                handled: true,
                reply_text: list.join("\n"),
            })
        }
        "status" => Ok(SlashCommandReply {
            handled: true,
            reply_text: format!(
                "provider={} model={} effort={} paired={} internet={}",
                config.provider_id,
                if config.primary_model.trim().is_empty() {
                    "(none selected)"
                } else {
                    config.primary_model.as_str()
                },
                config
                    .reasoning_effort
                    .map(|e| e.as_str())
                    .unwrap_or("default"),
                config.paired,
                config.vm_internet
            ),
        }),
        "effort" => Ok(SlashCommandReply {
            handled: true,
            reply_text: format!(
                "Current reasoning effort: {}",
                config
                    .reasoning_effort
                    .map(|e| e.as_str())
                    .unwrap_or("default")
            ),
        }),
        "models" => {
            let filter = parsed.args.first().map(|s| s.to_ascii_lowercase());
            let mut matches: Vec<String> = config
                .allowed_models
                .iter()
                .filter(|m| {
                    !m.trim().is_empty()
                        && filter
                            .as_ref()
                            .is_none_or(|f| m.to_ascii_lowercase().contains(f))
                })
                .cloned()
                .collect();
            if matches.is_empty() && !config.primary_model.trim().is_empty() {
                matches.push(config.primary_model.clone());
            }
            if matches.is_empty() {
                return Ok(SlashCommandReply {
                    handled: true,
                    reply_text: "(none selected) - Configure a model first.".into(),
                });
            }
            let total = matches.len();
            let shown: Vec<String> = matches.into_iter().take(40).collect();
            let rem = total.saturating_sub(shown.len());
            let mut text = shown.join("\n");
            if rem > 0 {
                text.push_str(&format!("\n... and {rem} more"));
            }
            Ok(SlashCommandReply {
                handled: true,
                reply_text: text,
            })
        }
        "plugins" => {
            let lines: Vec<String> = builtin_vm_plugins()
                .into_iter()
                .map(|p| format!("{} ({} MB)", p.slug, p.estimated_mb))
                .collect();
            Ok(SlashCommandReply {
                handled: true,
                reply_text: lines.join("\n"),
            })
        }
        "plugin" => {
            if !parsed.trailing_payload.contains("---") {
                return Err(CoreError::InvalidInput(
                    "/plugin markdown must contain YAML front-matter delimiter '---'".into(),
                ));
            }
            Ok(SlashCommandReply {
                handled: true,
                reply_text: "Plugin markdown validated".into(),
            })
        }
        "memory" => {
            if parsed.args.first().map(String::as_str) == Some("clear")
                && parsed.args.get(1).map(String::as_str) != Some("confirm")
            {
                return Ok(SlashCommandReply {
                    handled: true,
                    reply_text: "Pass `/memory clear confirm` to erase all stored memories.".into(),
                });
            }
            Ok(SlashCommandReply {
                handled: true,
                reply_text: "Memory operations require the active host memory store.".into(),
            })
        }
        "log" => {
            let lines = parsed
                .args
                .first()
                .and_then(|s| s.parse::<usize>().ok())
                .unwrap_or(20)
                .clamp(1, 200);
            Ok(SlashCommandReply {
                handled: true,
                reply_text: format!(
                    "Activity log inspection ({lines} lines requested) requires the active host activity journal."
                ),
            })
        }
        "permissions" => Ok(SlashCommandReply {
            handled: true,
            reply_text: format!(
                "auto_approve={} vm_internet={} custom_mcp_servers={}",
                config.vm_auto_approve,
                config.vm_internet,
                config.custom_mcp_servers.len(),
            ),
        }),
        _ => {
            // Check custom plugin commands
            if let Some(plugin) = custom_plugins.iter().find(|p| {
                p.slash_command
                    .as_deref()
                    .is_some_and(|c| c.eq_ignore_ascii_case(&parsed.command))
            }) {
                let tmpl = plugin
                    .prompt_template
                    .as_deref()
                    .unwrap_or("Execute plugin {{args}}");
                return Ok(SlashCommandReply {
                    handled: true,
                    reply_text: tmpl.replace("{{args}}", &parsed.trailing_payload),
                });
            }
            Ok(SlashCommandReply {
                handled: false,
                reply_text: String::new(),
            })
        }
    }
}

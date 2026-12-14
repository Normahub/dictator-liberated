use std::collections::HashMap;
use std::sync::Arc;

use chrono::Utc;
use dictator_liberated_core::config::StorageRoots;
use dictator_liberated_core::memory::{LocalMemoryStore, MemoryKind};
use dictator_liberated_core::persistence::PersistenceManager;
use dictator_liberated_core::{CoreError, CoreResult};
use dictator_liberated_platform_common::PlatformServices;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MemorySubcommand {
    List,
    Remember { kind: MemoryKind, text: String },
    Forget { id: u64 },
    Recall { query: String },
    Clear { confirmed: bool },
}

pub fn parse_memory_subcommand(args: &[String]) -> CoreResult<MemorySubcommand> {
    let Some(sub) = args.first().map(String::as_str) else {
        return Ok(MemorySubcommand::List);
    };
    match sub {
        "list" | "review" => Ok(MemorySubcommand::List),
        "remember" => {
            if args.len() < 3 {
                return Err(CoreError::InvalidInput(
                    "usage: memory remember <profile|preference|person|project|routine|fact> <text>"
                        .into(),
                ));
            }
            let kind = MemoryKind::parse(&args[1])?;
            let text = args[2..].join(" ");
            Ok(MemorySubcommand::Remember { kind, text })
        }
        "forget" => {
            let id = args
                .get(1)
                .and_then(|s| s.parse::<u64>().ok())
                .ok_or_else(|| {
                    CoreError::InvalidInput("usage: memory forget <numeric_id>".into())
                })?;
            Ok(MemorySubcommand::Forget { id })
        }
        "recall" => {
            let query = args[1..].join(" ");
            if query.trim().is_empty() {
                return Err(CoreError::InvalidInput(
                    "usage: memory recall <query>".into(),
                ));
            }
            Ok(MemorySubcommand::Recall { query })
        }
        "clear" => {
            let confirmed = args
                .get(1)
                .is_some_and(|a| a == "--confirm" || a == "confirm");
            Ok(MemorySubcommand::Clear { confirmed })
        }
        other => Err(CoreError::InvalidInput(format!(
            "unknown memory subcommand '{other}'"
        ))),
    }
}

pub async fn run_memory_subcommand(
    platform: Arc<dyn PlatformServices>,
    roots: &StorageRoots,
    sub: MemorySubcommand,
) -> CoreResult<String> {
    let persistence = Arc::new(PersistenceManager::new(platform.atomic_fs()));
    let store = LocalMemoryStore::new(roots.local_memory_path(), persistence);
    let now = Utc::now();

    match sub {
        MemorySubcommand::List => {
            let items = store.list().await?;
            if items.is_empty() {
                return Ok("(no saved memories)".into());
            }
            let lines: Vec<String> = items
                .into_iter()
                .map(|m| format!("[{}] ({:?}) {}", m.id, m.kind, m.text))
                .collect();
            Ok(lines.join("\n"))
        }
        MemorySubcommand::Remember { kind, text } => {
            let item = store.remember(kind, &text, "cli", now).await?;
            Ok(format!("saved memory [{}] ({:?})", item.id, item.kind))
        }
        MemorySubcommand::Forget { id } => {
            let removed = store.forget(id).await?;
            if removed {
                Ok(format!("forgot memory {id}"))
            } else {
                Err(CoreError::NotFound(format!("memory {id} not found")))
            }
        }
        MemorySubcommand::Recall { query } => {
            let matches = store
                .search_hybrid(&query, None, &HashMap::new(), 10)
                .await?;
            if matches.is_empty() {
                return Ok("(no matching memories)".into());
            }
            let lines: Vec<String> = matches
                .into_iter()
                .map(|m| {
                    format!(
                        "[{}] ({:?}, score={:.2}) {}",
                        m.item.id, m.item.kind, m.combined_score, m.item.text
                    )
                })
                .collect();
            Ok(lines.join("\n"))
        }
        MemorySubcommand::Clear { confirmed } => {
            let count = store.list().await?.len();
            if !confirmed {
                return Err(CoreError::InvalidInput(format!(
                    "{count} memory item(s) stored; pass --confirm to clear all"
                )));
            }
            store.clear_all().await?;
            Ok(format!("cleared {count} memory item(s)"))
        }
    }
}

use std::sync::Arc;

use dictator_liberated_core::config::{HarnessConfig, StorageRoots};
use dictator_liberated_core::persistence::PersistenceManager;
use dictator_liberated_core::{CoreError, CoreResult};
use dictator_liberated_platform_common::PlatformServices;

const LEGACY_MODEL_KEY_ACCOUNT: &str = "llm.api_key";
const ENV_SECRETS_INDEX_ACCOUNT: &str = "guest.env_secrets.index";

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SecretSubcommand {
    SetModelKey { value: String },
    RemoveModelKey,
    List,
    Set { name: String, value: String },
    Remove { name: String },
}

pub fn validate_secret_name(name: &str) -> CoreResult<()> {
    if name.is_empty() || name.len() > 64 {
        return Err(CoreError::InvalidInput(
            "secret name must be 1..=64 characters".into(),
        ));
    }
    let bytes = name.as_bytes();
    if !bytes[0].is_ascii_uppercase() && bytes[0] != b'_' {
        return Err(CoreError::InvalidInput(
            "secret name must start with an uppercase ASCII letter or '_'".into(),
        ));
    }
    if !bytes
        .iter()
        .all(|b| b.is_ascii_uppercase() || b.is_ascii_digit() || *b == b'_')
    {
        return Err(CoreError::InvalidInput(
            "secret name must contain only uppercase ASCII letters, digits, or '_'".into(),
        ));
    }
    Ok(())
}

pub fn parse_secret_subcommand(
    args: &[String],
    stdin_value: Option<String>,
) -> CoreResult<SecretSubcommand> {
    let Some(sub) = args.first().map(String::as_str) else {
        return Ok(SecretSubcommand::List);
    };
    match sub {
        "set-model-key" => {
            let raw = args.get(1).cloned().or(stdin_value).unwrap_or_default();
            let trimmed = raw.trim().to_string();
            if trimmed.is_empty() {
                return Err(CoreError::InvalidInput("model key cannot be empty".into()));
            }
            Ok(SecretSubcommand::SetModelKey { value: trimmed })
        }
        "remove-model-key" => Ok(SecretSubcommand::RemoveModelKey),
        "list" => Ok(SecretSubcommand::List),
        "set" => {
            let name = args
                .get(1)
                .ok_or_else(|| CoreError::InvalidInput("usage: secret set <NAME> [VALUE]".into()))?
                .clone();
            validate_secret_name(&name)?;
            let raw = args.get(2).cloned().or(stdin_value).unwrap_or_default();
            let trimmed = raw.trim().to_string();
            if trimmed.is_empty() {
                return Err(CoreError::InvalidInput(
                    "secret value cannot be empty".into(),
                ));
            }
            Ok(SecretSubcommand::Set {
                name,
                value: trimmed,
            })
        }
        "remove" => {
            let name = args
                .get(1)
                .ok_or_else(|| CoreError::InvalidInput("usage: secret remove <NAME>".into()))?
                .clone();
            validate_secret_name(&name)?;
            Ok(SecretSubcommand::Remove { name })
        }
        other => Err(CoreError::InvalidInput(format!(
            "unknown secret subcommand '{other}'"
        ))),
    }
}

pub async fn run_secret_subcommand(
    platform: Arc<dyn PlatformServices>,
    roots: &StorageRoots,
    sub: SecretSubcommand,
) -> CoreResult<String> {
    let vault = platform.secret_vault();
    vault.probe_unlocked_non_interactive().await?;
    let persistence = PersistenceManager::new(platform.atomic_fs());

    match sub {
        SecretSubcommand::SetModelKey { value } => {
            vault
                .set(&roots.vault_service, LEGACY_MODEL_KEY_ACCOUNT, &value)
                .await?;
            let mut cfg = persistence
                .load_json_resilient::<HarnessConfig>(&roots.config_path(), true)
                .await?
                .value;
            cfg.provider_configured = true;
            persistence
                .save_json_atomic(&roots.config_path(), &cfg)
                .await?;
            Ok("model key saved in OS secret vault".to_string())
        }
        SecretSubcommand::RemoveModelKey => {
            vault
                .delete(&roots.vault_service, LEGACY_MODEL_KEY_ACCOUNT)
                .await?;
            let mut cfg = persistence
                .load_json_resilient::<HarnessConfig>(&roots.config_path(), true)
                .await?
                .value;
            let active_key_present = vault
                .get(
                    &roots.vault_service,
                    &format!("{}.api_key", cfg.provider_id),
                )
                .await?
                .is_some()
                || vault
                    .get("dictator-liberated.providers", &format!("{}.api_key", cfg.provider_id))
                    .await?
                    .is_some();
            if !active_key_present {
                cfg.provider_configured = false;
                persistence
                    .save_json_atomic(&roots.config_path(), &cfg)
                    .await?;
            }
            Ok("model key removed from OS secret vault".to_string())
        }
        SecretSubcommand::List => {
            let names = load_secret_names(&*vault, &roots.vault_service).await?;
            if names.is_empty() {
                Ok("(no guest environment secrets stored)".to_string())
            } else {
                Ok(names.join("\n"))
            }
        }
        SecretSubcommand::Set { name, value } => {
            validate_secret_name(&name)?;
            vault
                .set(&roots.vault_service, &format!("env.{name}"), &value)
                .await?;
            let mut names = load_secret_names(&*vault, &roots.vault_service).await?;
            if !names.contains(&name) {
                names.push(name.clone());
                names.sort();
                let json = serde_json::to_string(&names)?;
                vault
                    .set(&roots.vault_service, ENV_SECRETS_INDEX_ACCOUNT, &json)
                    .await?;
            }
            Ok(format!("secret '{name}' saved"))
        }
        SecretSubcommand::Remove { name } => {
            validate_secret_name(&name)?;
            vault
                .delete(&roots.vault_service, &format!("env.{name}"))
                .await?;
            let mut names = load_secret_names(&*vault, &roots.vault_service).await?;
            names.retain(|n| n != &name);
            let json = serde_json::to_string(&names)?;
            vault
                .set(&roots.vault_service, ENV_SECRETS_INDEX_ACCOUNT, &json)
                .await?;
            Ok(format!("secret '{name}' removed"))
        }
    }
}

async fn load_secret_names(
    vault: &dyn dictator_liberated_platform_common::SecretVault,
    service: &str,
) -> CoreResult<Vec<String>> {
    match vault.get(service, ENV_SECRETS_INDEX_ACCOUNT).await? {
        Some(raw) => serde_json::from_str::<Vec<String>>(&raw)
            .map_err(|e| CoreError::Config(format!("corrupt secret index in vault: {e}"))),
        None => Ok(Vec::new()),
    }
}

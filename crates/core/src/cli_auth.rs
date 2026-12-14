use std::sync::Arc;

use dictator_liberated_platform_common::SecretVault;
use serde::{Deserialize, Serialize};

use crate::diagnostics::SecretScrubber;
use crate::error::{CoreError, CoreResult};

pub const CLI_AUTH_LOG_TAIL_BYTES: usize = 8 * 1024; // 8 KB
pub const CLI_AUTH_POLL_INTERVAL_MS: u64 = 1_500; // 1.5s
pub const CLI_AUTH_TIMEOUT_SECS: u64 = 300; // 300s

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum GuestCliProvider {
    GitHub,
    FlyIo,
    Railway,
}

impl GuestCliProvider {
    #[must_use]
    pub fn vault_account_name(self) -> &'static str {
        match self {
            Self::GitHub => "GH_TOKEN",
            Self::FlyIo => "FLY_API_TOKEN",
            Self::Railway => "RAILWAY_TOKEN",
        }
    }

    #[must_use]
    pub fn logout_command(self) -> &'static str {
        match self {
            Self::GitHub => "gh auth logout --hostname github.com",
            Self::FlyIo => "flyctl auth logout",
            Self::Railway => "railway logout",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CliAuthPrompt {
    pub verification_url: Option<String>,
    pub device_code: Option<String>,
    pub clean_tail: String,
    pub extracted_token: Option<String>,
}

/// Strips ANSI CSI/OSC escape sequences from terminal output and truncates to the trailing 8 KB.
#[must_use]
pub fn strip_ansi_and_tail_8kb(raw: &[u8]) -> String {
    let slice = if raw.len() > CLI_AUTH_LOG_TAIL_BYTES {
        &raw[raw.len() - CLI_AUTH_LOG_TAIL_BYTES..]
    } else {
        raw
    };
    let text = String::from_utf8_lossy(slice);
    let mut out = String::with_capacity(text.len());
    let mut chars = text.chars().peekable();

    while let Some(c) = chars.next() {
        if c == '\x1b' {
            match chars.peek().copied() {
                Some('[') => {
                    chars.next();
                    // CSI sequence ends at 0x40..=0x7E
                    for ch in chars.by_ref() {
                        if ('@'..='~').contains(&ch) {
                            break;
                        }
                    }
                }
                Some(']') => {
                    chars.next();
                    // OSC sequence ends at BEL (\x07) or ST (\x1b\\)
                    while let Some(ch) = chars.next() {
                        if ch == '\x07' {
                            break;
                        }
                        if ch == '\x1b' && chars.peek() == Some(&'\\') {
                            chars.next();
                            break;
                        }
                    }
                }
                Some(_) => {
                    chars.next();
                }
                None => {}
            }
        } else if c != '\r' {
            out.push(c);
        }
    }
    out
}

/// Extracts authorization URL, device code, and provider token (for GitHub/Fly.io) from ANSI-stripped tail.
#[must_use]
pub fn parse_cli_auth_tail(provider: GuestCliProvider, raw: &[u8]) -> CliAuthPrompt {
    let clean = strip_ansi_and_tail_8kb(raw);
    let verification_url = clean
        .split_whitespace()
        .find(|w| w.starts_with("https://"))
        .map(|w| {
            w.trim_end_matches(|c: char| !c.is_ascii_alphanumeric() && !"/#?=&_-:.".contains(c))
                .to_string()
        });

    let device_code = clean.split_whitespace().find_map(|tok| {
        let trimmed = tok.trim_matches(|c: char| !c.is_ascii_alphanumeric() && c != '-');
        let parts: Vec<&str> = trimmed.split('-').collect();
        if parts.len() == 2
            && parts[0].len() == 4
            && parts[1].len() == 4
            && parts.iter().all(|p| {
                p.bytes()
                    .all(|b| b.is_ascii_uppercase() || b.is_ascii_digit())
            })
        {
            Some(trimmed.to_string())
        } else {
            None
        }
    });

    let extracted_token = match provider {
        GuestCliProvider::GitHub => clean.split_whitespace().find_map(|tok| {
            let t = tok.trim();
            ((t.starts_with("gho_") || t.starts_with("ghp_") || t.starts_with("github_pat_"))
                && t.len() >= 16)
                .then(|| t.to_string())
        }),
        GuestCliProvider::FlyIo => clean.split_whitespace().find_map(|tok| {
            let t = tok.trim();
            ((t.starts_with("FlyV1 ") || t.starts_with("fo1_")) && t.len() >= 16)
                .then(|| t.to_string())
        }),
        GuestCliProvider::Railway => None,
    };

    let redacted_tail = if let Some(tok) = &extracted_token {
        let scrubber = SecretScrubber::compile([(provider.vault_account_name(), tok.as_str())]);
        scrubber.scrub_str(&clean).0
    } else {
        clean
    };

    CliAuthPrompt {
        verification_url,
        device_code,
        clean_tail: redacted_tail,
        extracted_token,
    }
}

/// Host manager for detached guest CLI browser sign-ins (GitHub, Fly.io, Railway).
pub struct GuestCliAuthManager {
    vault: Arc<dyn SecretVault>,
}

impl GuestCliAuthManager {
    #[must_use]
    pub fn new(vault: Arc<dyn SecretVault>) -> Self {
        Self { vault }
    }

    pub async fn ingest_log_tail(
        &self,
        vault_service: &str,
        provider: GuestCliProvider,
        raw_log_tail: &[u8],
        cancelled: bool,
    ) -> CoreResult<CliAuthPrompt> {
        if cancelled {
            return Err(CoreError::InvalidInput(format!(
                "CLI auth cancelled; run `{}` inside guest",
                provider.logout_command()
            )));
        }
        let parsed = parse_cli_auth_tail(provider, raw_log_tail);
        if let Some(tok) = &parsed.extracted_token {
            self.vault
                .set(vault_service, provider.vault_account_name(), tok)
                .await?;
        }
        Ok(parsed)
    }
}

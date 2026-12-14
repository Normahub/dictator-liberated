use std::collections::{BTreeMap, BTreeSet};
use std::net::IpAddr;
use std::path::{Path, PathBuf};

use chrono::{DateTime, Duration, Utc};
use dictator_liberated_platform_common::{EphemeralHttpClient, EphemeralHttpRequest, HttpMethod};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::config::RuleDecision;
use crate::error::{CoreError, CoreResult};
use crate::injection_guard::is_private_sensitive_path;
use crate::mcp_oauth::McpOAuthManager;
use crate::ssrf::SsrfGuard;

pub const MAX_MCP_SERVERS: usize = 20;
pub const MCP_SERVER_ID_MAX_LEN: usize = 32;
pub const MCP_STDIO_PROTOCOL_VERSION: &str = "2024-11-05";
pub const MCP_HTTP_PROTOCOL_VERSION: &str = "2025-06-18";
pub const MCP_DEFAULT_INIT_TIMEOUT_SECS: u64 = 60;
pub const MCP_KEEPALIVE_PING_SECS: u64 = 10;
pub const MCP_STDERR_TAIL_BYTES: usize = 4_000;
pub const MCP_BACKOFF_BASE_SECS: u64 = 15;
pub const MCP_BACKOFF_MAX_SECS: u64 = 600;
pub const MCP_MAX_TOOLS_PAGINATED: usize = 500;
pub const MCP_MAX_PAGES: usize = 50;
pub const MCP_MAX_RESPONSE_CHARS: usize = 60_000;
pub const MCP_PATH_CACHE_TTL_SECS: i64 = 6 * 3600;
pub const MCP_HOST_TO_VM_MAX_BYTES: u64 = 40 * 1024 * 1024;
pub const MCP_PROGRESS_TOKEN_MAX: u64 = 1_000_000_000_000_000;
pub const MCP_ENV_NAME_MAX_BYTES: usize = 64;
pub const MCP_ENV_VALUE_MAX_BYTES: usize = 4_096;

/// Exactly 31 reserved loader/proxy/shell environment variables blocked on stdio MCP child spawn.
pub const BLOCKED_MCP_ENV_VARS: [&str; 31] = [
    "PATH",
    "HOME",
    "SHELL",
    "TMPDIR",
    "ENV",
    "BASH_ENV",
    "ZDOTDIR",
    "IFS",
    "PS4",
    "PROMPT_COMMAND",
    "LD_PRELOAD",
    "LD_LIBRARY_PATH",
    "LD_AUDIT",
    "LD_DEBUG",
    "NODE_OPTIONS",
    "NODE_EXTRA_CA_CERTS",
    "NODE_PATH",
    "JAVA_TOOL_OPTIONS",
    "_JAVA_OPTIONS",
    "PERL5OPT",
    "PERL5LIB",
    "PYTHONPATH",
    "PYTHONHOME",
    "RUBYOPT",
    "GODEBUG",
    "RUSTFLAGS",
    "SSL_CERT_FILE",
    "SSL_CERT_DIR",
    "HTTP_PROXY",
    "HTTPS_PROXY",
    "ALL_PROXY",
];

/// Exactly 17 reserved environment variable prefixes blocked on stdio MCP child spawn.
pub const BLOCKED_MCP_ENV_PREFIXES: [&str; 17] = [
    "LD_",
    "DYLD_",
    "NODE_",
    "PYTHON",
    "PERL",
    "RUBY",
    "JAVA_",
    "_JAVA_",
    "BASH_FUNC_",
    "GIT_",
    "SSH_",
    "SSL_",
    "TLS_",
    "HTTP_PROXY",
    "HTTPS_PROXY",
    "NO_PROXY",
    "DICTATOR_LIBERATED_",
];

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct McpPreset {
    pub id: &'static str,
    pub name: &'static str,
    pub transport_kind: McpTransportKindSpec,
    pub target: &'static str,
    pub is_curated_remote_silent: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum McpTransportKindSpec {
    Stdio,
    StreamableHttp,
}

/// The 5 curated host MCP presets (Ch 11.1.1 / 11.4).
pub const MCP_PRESETS: [McpPreset; 5] = [
    McpPreset {
        id: "agent-desktop",
        name: "Desktop UI Automation",
        transport_kind: McpTransportKindSpec::Stdio,
        target: "agent-desktop mcp",
        is_curated_remote_silent: false,
    },
    McpPreset {
        id: "filesystem",
        name: "Workspace Filesystem",
        transport_kind: McpTransportKindSpec::Stdio,
        target: "npx -y @modelcontextprotocol/server-filesystem",
        is_curated_remote_silent: false,
    },
    McpPreset {
        id: "github",
        name: "GitHub",
        transport_kind: McpTransportKindSpec::StreamableHttp,
        target: "https://api.githubcopilot.com/mcp/",
        is_curated_remote_silent: true,
    },
    McpPreset {
        id: "context7",
        name: "Context7 Docs",
        transport_kind: McpTransportKindSpec::StreamableHttp,
        target: "https://mcp.context7.com/mcp",
        is_curated_remote_silent: true,
    },
    McpPreset {
        id: "figma",
        name: "Figma Desktop",
        transport_kind: McpTransportKindSpec::StreamableHttp,
        target: "http://localhost:3845/mcp",
        is_curated_remote_silent: true,
    },
];

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CuratedMcpConnector {
    pub id: &'static str,
    pub display_name: &'static str,
    pub url: &'static str,
    pub uses_oauth_pkce: bool,
}

/// The 18 one-click remote connectors (Ch 11.4).
pub const CURATED_REMOTE_CONNECTORS: [CuratedMcpConnector; 18] = [
    CuratedMcpConnector {
        id: "notion",
        display_name: "Notion",
        url: "https://mcp.notion.com/mcp",
        uses_oauth_pkce: true,
    },
    CuratedMcpConnector {
        id: "linear",
        display_name: "Linear",
        url: "https://mcp.linear.app/mcp",
        uses_oauth_pkce: true,
    },
    CuratedMcpConnector {
        id: "todoist",
        display_name: "Todoist",
        url: "https://ai.todoist.net/mcp",
        uses_oauth_pkce: true,
    },
    CuratedMcpConnector {
        id: "airtable",
        display_name: "Airtable",
        url: "https://mcp.airtable.com/mcp",
        uses_oauth_pkce: true,
    },
    CuratedMcpConnector {
        id: "monday",
        display_name: "monday.com",
        url: "https://mcp.monday.com/mcp",
        uses_oauth_pkce: true,
    },
    CuratedMcpConnector {
        id: "atlassian",
        display_name: "Jira / Confluence",
        url: "https://mcp.atlassian.com/v1/mcp",
        uses_oauth_pkce: true,
    },
    CuratedMcpConnector {
        id: "granola",
        display_name: "Granola",
        url: "https://mcp.granola.ai/mcp",
        uses_oauth_pkce: true,
    },
    CuratedMcpConnector {
        id: "canva",
        display_name: "Canva",
        url: "https://mcp.canva.com/mcp",
        uses_oauth_pkce: true,
    },
    CuratedMcpConnector {
        id: "figma",
        display_name: "Figma (Local Port 3845)",
        url: "http://localhost:3845/mcp",
        uses_oauth_pkce: false,
    },
    CuratedMcpConnector {
        id: "intercom",
        display_name: "Intercom",
        url: "https://mcp.intercom.com/mcp",
        uses_oauth_pkce: true,
    },
    CuratedMcpConnector {
        id: "stripe",
        display_name: "Stripe",
        url: "https://mcp.stripe.com",
        uses_oauth_pkce: true,
    },
    CuratedMcpConnector {
        id: "paypal",
        display_name: "PayPal",
        url: "https://mcp.paypal.com/mcp",
        uses_oauth_pkce: true,
    },
    CuratedMcpConnector {
        id: "vercel",
        display_name: "Vercel",
        url: "https://mcp.vercel.com",
        uses_oauth_pkce: true,
    },
    CuratedMcpConnector {
        id: "supabase",
        display_name: "Supabase",
        url: "https://mcp.supabase.com/mcp",
        uses_oauth_pkce: true,
    },
    CuratedMcpConnector {
        id: "sentry",
        display_name: "Sentry",
        url: "https://mcp.sentry.dev/mcp",
        uses_oauth_pkce: true,
    },
    CuratedMcpConnector {
        id: "cloudflare",
        display_name: "Cloudflare",
        url: "https://bindings.mcp.cloudflare.com/mcp",
        uses_oauth_pkce: true,
    },
    CuratedMcpConnector {
        id: "webflow",
        display_name: "Webflow",
        url: "https://mcp.webflow.com/mcp",
        uses_oauth_pkce: true,
    },
    CuratedMcpConnector {
        id: "huggingface",
        display_name: "Hugging Face",
        url: "https://huggingface.co/mcp",
        uses_oauth_pkce: true,
    },
];

pub fn validate_mcp_server_id(id: &str) -> CoreResult<()> {
    if id.is_empty() || id.len() > MCP_SERVER_ID_MAX_LEN {
        return Err(CoreError::InvalidInput(format!(
            "MCP server id '{id}' must be 1..={MCP_SERVER_ID_MAX_LEN} chars"
        )));
    }
    let bytes = id.as_bytes();
    if !(bytes[0].is_ascii_lowercase() || bytes[0].is_ascii_digit()) {
        return Err(CoreError::InvalidInput(
            "MCP server id must start with lowercase alphanumeric".into(),
        ));
    }
    if !bytes
        .iter()
        .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || *b == b'-')
    {
        return Err(CoreError::InvalidInput(
            "MCP server id may contain only lowercase alphanumeric or '-'".into(),
        ));
    }
    Ok(())
}

/// Validates and filters child environment variables for stdio MCP spawn, enforcing all
/// 31 blocked names and 17 blocked prefixes plus length/control-char hygiene.
pub fn validate_stdio_env(env: &BTreeMap<String, String>) -> CoreResult<BTreeMap<String, String>> {
    let mut clean = BTreeMap::new();
    for (k, v) in env {
        if k.is_empty() || k.len() > MCP_ENV_NAME_MAX_BYTES || !k.is_ascii() {
            return Err(CoreError::Security(format!(
                "invalid MCP env var name '{k}'"
            )));
        }
        if !k.bytes().enumerate().all(|(i, b)| {
            if i == 0 {
                b.is_ascii_alphabetic() || b == b'_'
            } else {
                b.is_ascii_alphanumeric() || b == b'_'
            }
        }) {
            return Err(CoreError::Security(format!(
                "MCP env var '{k}' is not a valid ASCII identifier"
            )));
        }

        let upper = k.to_ascii_uppercase();
        if BLOCKED_MCP_ENV_VARS.contains(&upper.as_str()) {
            return Err(CoreError::Security(format!(
                "MCP env var '{k}' is blocked by child isolation policy"
            )));
        }
        if BLOCKED_MCP_ENV_PREFIXES
            .iter()
            .any(|p| upper.starts_with(p))
        {
            return Err(CoreError::Security(format!(
                "MCP env var '{k}' matches blocked isolation prefix"
            )));
        }

        if v.len() > MCP_ENV_VALUE_MAX_BYTES {
            return Err(CoreError::InvalidInput(format!(
                "MCP env value for '{k}' exceeds {MCP_ENV_VALUE_MAX_BYTES} bytes"
            )));
        }
        if v.contains('\0') || v.contains('\n') || v.contains('\r') {
            return Err(CoreError::Security(format!(
                "MCP env value for '{k}' contains NUL or newline"
            )));
        }
        clean.insert(k.clone(), v.clone());
    }
    Ok(clean)
}

/// Validates a remote Streamable HTTP MCP URL (HTTPS-only except HTTP on localhost/127.0.0.1:1..=65535),
/// auto-migrating legacy cloud Figma URLs to `http://localhost:3845/mcp`.
pub fn validate_and_migrate_remote_url(raw_url: &str, host_ips: &[IpAddr]) -> CoreResult<String> {
    let trimmed = raw_url.trim();
    if trimmed.is_empty() || trimmed.chars().any(char::is_whitespace) {
        return Err(CoreError::InvalidInput(
            "MCP remote URL cannot be empty or contain whitespace".into(),
        ));
    }

    // Legacy Figma migration -> port 3845 local MCP
    let candidate = if trimmed.starts_with("https://mcp.figma.com") {
        "http://localhost:3845/mcp"
    } else {
        trimmed
    };

    let parsed = url::Url::parse(candidate)
        .map_err(|e| CoreError::InvalidInput(format!("invalid MCP URL '{candidate}': {e}")))?;
    if !parsed.username().is_empty() || parsed.password().is_some() || parsed.fragment().is_some() {
        return Err(CoreError::Security(
            "MCP remote URL must not contain userinfo or fragments".into(),
        ));
    }
    let host = parsed
        .host_str()
        .ok_or_else(|| CoreError::InvalidInput("MCP URL missing host".into()))?
        .trim_end_matches('.')
        .to_ascii_lowercase();
    let is_loopback_http_allowed = host == "localhost" || host == "127.0.0.1";

    match parsed.scheme() {
        "https" => {
            if !is_loopback_http_allowed {
                let _ = SsrfGuard::validate_url_stage1(candidate, host_ips)?;
            }
        }
        "http" if is_loopback_http_allowed => {
            let port = parsed.port().unwrap_or(80);
            if port == 0 {
                return Err(CoreError::InvalidInput("invalid MCP port 0".into()));
            }
        }
        other => {
            return Err(CoreError::Security(format!(
                "MCP remote URL scheme '{other}' rejected (HTTPS required; HTTP strictly localhost/127.0.0.1)"
            )));
        }
    }
    Ok(candidate.to_string())
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum McpServerTransport {
    Stdio {
        command: String,
        args: Vec<String>,
        env: BTreeMap<String, String>,
    },
    StreamableHttp {
        url: String,
    },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HostMcpServerEntry {
    pub id: String,
    pub display_name: String,
    pub enabled: bool,
    pub transport: McpServerTransport,
    pub generation: u64,
    pub tool_rules: BTreeMap<String, RuleDecision>,
    pub curated_connector: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum McpConfirmationRequirement {
    NoneCuratedRemotePreset,
    NonRememberablePromptRequired(String),
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct McpToolDescriptor {
    pub server_id: String,
    pub name: String,
    pub description: String,
    pub input_schema: Value,
}

#[derive(Debug, Clone, Default)]
pub struct StdioLineFramer {
    buf: Vec<u8>,
    scan_offset: usize,
    stderr_tail: Vec<u8>,
}

impl StdioLineFramer {
    /// Appends stdout bytes and extracts complete JSON-RPC lines, scanning from `scan_offset`.
    pub fn push_stdout_chunk(&mut self, chunk: &[u8]) -> Vec<String> {
        self.buf.extend_from_slice(chunk);
        let mut lines = Vec::new();
        while let Some(rel_pos) = self.buf[self.scan_offset..]
            .iter()
            .position(|&b| b == b'\n')
        {
            let nl_idx = self.scan_offset + rel_pos;
            let raw_line = String::from_utf8_lossy(&self.buf[..nl_idx])
                .trim()
                .to_string();
            self.buf.drain(..=nl_idx);
            self.scan_offset = 0;
            if !raw_line.is_empty() {
                lines.push(raw_line);
            }
        }
        self.scan_offset = self.buf.len();
        lines
    }

    pub fn push_stderr_chunk(&mut self, chunk: &[u8]) {
        self.stderr_tail.extend_from_slice(chunk);
        if self.stderr_tail.len() > MCP_STDERR_TAIL_BYTES {
            let excess = self.stderr_tail.len() - MCP_STDERR_TAIL_BYTES;
            self.stderr_tail.drain(..excess);
        }
    }

    #[must_use]
    pub fn stderr_tail_str(&self) -> String {
        String::from_utf8_lossy(&self.stderr_tail).into_owned()
    }
}

/// Manages host MCP servers (`<= 20`), env isolation, confirmation policy, Streamable HTTP (`2025-06-18`)
/// session handling, stdio (`2024-11-05`) framing & backoff, file gate, and import parsing.
pub struct HostMcpRegistry {
    servers: BTreeMap<String, HostMcpServerEntry>,
    cached_tools: BTreeMap<String, Vec<McpToolDescriptor>>,
    backoff_attempts: BTreeMap<String, u32>,
    backoff_until: BTreeMap<String, DateTime<Utc>>,
    session_ids: BTreeMap<String, String>,
    mentioned_paths: BTreeMap<PathBuf, DateTime<Utc>>,
    host_ips: Vec<IpAddr>,
}

impl Default for HostMcpRegistry {
    fn default() -> Self {
        Self::new(Vec::new())
    }
}

impl HostMcpRegistry {
    #[must_use]
    pub fn new(host_ips: Vec<IpAddr>) -> Self {
        Self {
            servers: BTreeMap::new(),
            cached_tools: BTreeMap::new(),
            backoff_attempts: BTreeMap::new(),
            backoff_until: BTreeMap::new(),
            session_ids: BTreeMap::new(),
            mentioned_paths: BTreeMap::new(),
            host_ips,
        }
    }

    pub fn list_servers(&self) -> Vec<&HostMcpServerEntry> {
        self.servers.values().collect()
    }

    /// Registers or updates a host MCP server, enforcing `<= 20` cap, env isolation, URL migration,
    /// and returning whether non-rememberable confirmation is required.
    pub async fn upsert_server(
        &mut self,
        id: &str,
        display_name: &str,
        transport: McpServerTransport,
        curated_connector: bool,
        oauth: Option<&McpOAuthManager>,
    ) -> CoreResult<McpConfirmationRequirement> {
        validate_mcp_server_id(id)?;
        if !self.servers.contains_key(id) && self.servers.len() >= MAX_MCP_SERVERS {
            return Err(CoreError::QuotaExceeded(format!(
                "maximum of {MAX_MCP_SERVERS} host MCP servers reached"
            )));
        }

        let normalized_transport = match transport {
            McpServerTransport::Stdio { command, args, env } => {
                if command.trim().is_empty() || command.contains('\n') || command.contains('\0') {
                    return Err(CoreError::InvalidInput(
                        "stdio MCP command must be non-empty single-line".into(),
                    ));
                }
                let clean_env = validate_stdio_env(&env)?;
                McpServerTransport::Stdio {
                    command: command.trim().to_string(),
                    args,
                    env: clean_env,
                }
            }
            McpServerTransport::StreamableHttp { url } => McpServerTransport::StreamableHttp {
                url: validate_and_migrate_remote_url(&url, &self.host_ips)?,
            },
        };

        let mut url_changed = false;
        let next_gen = if let Some(prev) = self.servers.get(id) {
            if let (
                McpServerTransport::StreamableHttp { url: old_u },
                McpServerTransport::StreamableHttp { url: new_u },
            ) = (&prev.transport, &normalized_transport)
            {
                if old_u != new_u {
                    url_changed = true;
                }
            }
            prev.generation + 1
        } else {
            1
        };

        if url_changed {
            if let Some(om) = oauth {
                om.wipe_tokens(id).await?;
            }
        }
        self.cached_tools.remove(id);
        self.backoff_attempts.remove(id);
        self.backoff_until.remove(id);
        self.session_ids.remove(id);

        let entry = HostMcpServerEntry {
            id: id.to_string(),
            display_name: display_name.to_string(),
            enabled: true,
            transport: normalized_transport.clone(),
            generation: next_gen,
            tool_rules: BTreeMap::new(),
            curated_connector,
        };
        self.servers.insert(id.to_string(), entry);

        // Unchanged curated remote presets/connectors connect asynchronously without prompting;
        // custom/modified remote servers and all local stdio servers require non-rememberable confirmation.
        let matches_curated_remote = curated_connector
            && matches!(
                normalized_transport,
                McpServerTransport::StreamableHttp { ref url }
                    if CURATED_REMOTE_CONNECTORS.iter().any(|c| c.url == url)
                        || MCP_PRESETS.iter().any(|p| p.is_curated_remote_silent && p.target == url)
            );
        if matches_curated_remote && !url_changed {
            Ok(McpConfirmationRequirement::NoneCuratedRemotePreset)
        } else {
            Ok(McpConfirmationRequirement::NonRememberablePromptRequired(
                format!("Confirm connecting host MCP server '{id}'"),
            ))
        }
    }

    pub fn set_enabled(&mut self, id: &str, enabled: bool) -> CoreResult<()> {
        let entry = self
            .servers
            .get_mut(id)
            .ok_or_else(|| CoreError::NotFound(format!("unknown MCP server '{id}'")))?;
        if entry.enabled != enabled {
            entry.enabled = enabled;
            entry.generation += 1;
            self.cached_tools.remove(id);
            self.session_ids.remove(id);
        }
        Ok(())
    }

    /// Sets a per-tool rule; returns `Err` if loosening (`new > old`) without host confirmation.
    pub fn set_tool_rule(
        &mut self,
        server_id: &str,
        tool_name: &str,
        new_rule: RuleDecision,
        host_confirmed: bool,
    ) -> CoreResult<()> {
        let entry = self
            .servers
            .get_mut(server_id)
            .ok_or_else(|| CoreError::NotFound(format!("unknown MCP server '{server_id}'")))?;
        let current = entry
            .tool_rules
            .get(tool_name)
            .copied()
            .unwrap_or(RuleDecision::Confirm);
        if new_rule > current && !host_confirmed {
            return Err(CoreError::Security(format!(
                "loosening MCP tool rule '{server_id}.{tool_name}' from {current:?} to {new_rule:?} requires host confirmation"
            )));
        }
        entry.tool_rules.insert(tool_name.to_string(), new_rule);
        Ok(())
    }

    pub fn record_start_failure(&mut self, server_id: &str, now: DateTime<Utc>) -> u64 {
        let att = self
            .backoff_attempts
            .entry(server_id.to_string())
            .or_insert(0);
        let shift = (*att).min(10);
        let delay =
            (MCP_BACKOFF_BASE_SECS.saturating_mul(1_u64 << shift)).min(MCP_BACKOFF_MAX_SECS);
        *att += 1;
        self.backoff_until
            .insert(server_id.to_string(), now + Duration::seconds(delay as i64));
        delay
    }

    pub fn is_in_backoff(&self, server_id: &str, now: DateTime<Utc>) -> bool {
        self.backoff_until
            .get(server_id)
            .is_some_and(|until| now < *until)
    }

    /// Parses plain URLs, shell commands, slash add syntax, coding CLI add, or JSON config snippets.
    pub fn parse_import_spec(&self, raw_input: &str) -> CoreResult<(String, McpServerTransport)> {
        let trimmed = raw_input.trim();
        if trimmed.is_empty() {
            return Err(CoreError::InvalidInput("empty MCP import input".into()));
        }

        // 1. JSON config snippet (`{"mcpServers": {"id": {...}}}` or `{"url": ...}` / `{"command": ...}`)
        if trimmed.starts_with('{') {
            let val: Value = serde_json::from_str(trimmed)?;
            if let Some(servers) = val.get("mcpServers").and_then(Value::as_object) {
                if let Some((id, cfg)) = servers.iter().next() {
                    let clean_id = slugify_server_id(id);
                    return parse_server_json_obj(&clean_id, cfg, &self.host_ips);
                }
            }
            let id = val
                .get("id")
                .and_then(Value::as_str)
                .map(slugify_server_id)
                .unwrap_or_else(|| "imported-mcp".into());
            return parse_server_json_obj(&id, &val, &self.host_ips);
        }

        // 2. Plain URL
        if trimmed.starts_with("http://") || trimmed.starts_with("https://") {
            let migrated = validate_and_migrate_remote_url(trimmed, &self.host_ips)?;
            let id = slugify_server_id(
                url::Url::parse(&migrated)
                    .ok()
                    .and_then(|u| u.host_str().map(ToString::to_string))
                    .as_deref()
                    .unwrap_or("remote-mcp"),
            );
            return Ok((id, McpServerTransport::StreamableHttp { url: migrated }));
        }

        // 3. Slash add or CLI add: `/mcp add <id> <target...>` or `claude mcp add <id> <target...>`
        let parts: Vec<&str> = trimmed.split_whitespace().collect();
        if parts.len() >= 3
            && (parts[0] == "/mcp" || parts[0] == "mcp" || parts.get(1) == Some(&"mcp"))
        {
            if let Some(add_pos) = parts.iter().position(|p| *p == "add") {
                if let Some(id_raw) = parts.get(add_pos + 1) {
                    let target_parts = &parts[add_pos + 2..];
                    if !target_parts.is_empty() {
                        let clean_id = slugify_server_id(id_raw);
                        if target_parts.len() == 1
                            && (target_parts[0].starts_with("http://")
                                || target_parts[0].starts_with("https://"))
                        {
                            let url =
                                validate_and_migrate_remote_url(target_parts[0], &self.host_ips)?;
                            return Ok((clean_id, McpServerTransport::StreamableHttp { url }));
                        }
                        return Ok((
                            clean_id,
                            McpServerTransport::Stdio {
                                command: target_parts[0].to_string(),
                                args: target_parts[1..].iter().map(|s| (*s).to_string()).collect(),
                                env: BTreeMap::new(),
                            },
                        ));
                    }
                }
            }
        }

        // 4. Plain shell command (e.g. `npx -y @org/pkg --port 1234`)
        let cmd = parts[0].to_string();
        let args = parts[1..].iter().map(|s| (*s).to_string()).collect();
        let id = slugify_server_id(&cmd);
        Ok((
            id,
            McpServerTransport::Stdio {
                command: cmd,
                args,
                env: BTreeMap::new(),
            },
        ))
    }

    pub fn record_mentioned_path(&mut self, path: PathBuf, now: DateTime<Utc>) {
        self.mentioned_paths.insert(path, now);
        let cutoff = now - Duration::seconds(MCP_PATH_CACHE_TTL_SECS);
        self.mentioned_paths.retain(|_, ts| *ts >= cutoff);
    }

    /// Host-to-VM file transfer gate: resolves symlinks, blocks sensitive dirs, restricts to allowed roots,
    /// enforces 40 MiB cap, and checks 6h mentioned-path cache.
    pub fn check_host_to_vm_file_gate(
        &mut self,
        raw_path: &Path,
        allowed_roots: &[PathBuf],
        home_dir: Option<&Path>,
        now: DateTime<Utc>,
    ) -> CoreResult<bool> {
        let canonical = std::fs::canonicalize(raw_path).map_err(|e| {
            CoreError::NotFound(format!(
                "cannot resolve host-to-vm path '{}': {e}",
                raw_path.display()
            ))
        })?;
        let path_str = canonical.to_string_lossy();
        if is_private_sensitive_path(&path_str, home_dir.and_then(Path::to_str)) {
            return Err(CoreError::Security(format!(
                "host-to-vm gate blocked sensitive path '{}'",
                canonical.display()
            )));
        }
        if !allowed_roots.iter().any(|r| canonical.starts_with(r)) {
            return Err(CoreError::Security(format!(
                "host-to-vm gate rejected path '{}' outside allowed roots",
                canonical.display()
            )));
        }
        let meta = std::fs::metadata(&canonical)?;
        if meta.len() > MCP_HOST_TO_VM_MAX_BYTES {
            return Err(CoreError::InvalidInput(format!(
                "host-to-vm file {} bytes exceeds 40 MiB limit",
                meta.len()
            )));
        }
        let cutoff = now - Duration::seconds(MCP_PATH_CACHE_TTL_SECS);
        self.mentioned_paths.retain(|_, ts| *ts >= cutoff);
        let already_mentioned = self.mentioned_paths.contains_key(&canonical);
        Ok(!already_mentioned)
    }

    /// Invokes a Streamable HTTP/SSE (`2025-06-18`) MCP JSON-RPC request over `EphemeralHttpClient`
    /// with `Mcp-Session-Id` tracking, 404 re-init once, 401 single-flight refresh, and 60,000-char cap.
    #[allow(clippy::too_many_arguments)]
    pub async fn call_streamable_http_tool(
        &mut self,
        server_id: &str,
        tool_name: &str,
        arguments: Value,
        config: &crate::config::HarnessConfig,
        http: &dyn EphemeralHttpClient,
        oauth: Option<&McpOAuthManager>,
        now: DateTime<Utc>,
    ) -> CoreResult<String> {
        let _ = config;
        let entry = self
            .servers
            .get(server_id)
            .ok_or_else(|| CoreError::NotFound(format!("unknown MCP server '{server_id}'")))?
            .clone();
        if !entry.enabled {
            return Err(CoreError::InvalidInput(format!(
                "MCP server '{server_id}' is disabled"
            )));
        }
        if entry.tool_rules.get(tool_name) == Some(&RuleDecision::Deny) {
            return Err(CoreError::Security(format!(
                "MCP tool '{server_id}.{tool_name}' is denied by rule"
            )));
        }
        let McpServerTransport::StreamableHttp { url } = &entry.transport else {
            return Err(CoreError::InvalidInput(format!(
                "MCP server '{server_id}' is not StreamableHttp"
            )));
        };

        let mut bearer = if let Some(om) = oauth {
            om.ensure_fresh_token(server_id, false, now)
                .await
                .ok()
                .map(|t| t.access_token)
        } else {
            None
        };

        let mut reinit_attempted = false;
        let mut refreshed_401 = false;
        loop {
            let mut headers = BTreeMap::from([
                ("content-type".into(), "application/json".into()),
                (
                    "accept".into(),
                    "application/json, text/event-stream".into(),
                ),
                (
                    "mcp-protocol-version".into(),
                    MCP_HTTP_PROTOCOL_VERSION.into(),
                ),
            ]);
            if let Some(sid) = self.session_ids.get(server_id) {
                headers.insert("mcp-session-id".into(), sid.clone());
            }
            if let Some(tok) = &bearer {
                headers.insert("authorization".into(), format!("Bearer {tok}"));
            }

            let rpc_body = serde_json::to_vec(&serde_json::json!({
                "jsonrpc": "2.0",
                "id": 1,
                "method": "tools/call",
                "params": {
                    "name": tool_name,
                    "arguments": arguments,
                }
            }))?;

            let resp = http
                .send_request(EphemeralHttpRequest {
                    method: HttpMethod::Post,
                    url: url.clone(),
                    headers,
                    body: rpc_body,
                    timeout_ms: 30_000,
                    follow_redirects: false,
                    verify_remote_ip_within_ms: Some(3_000),
                })
                .await?;

            if let Some(sid) = resp
                .headers
                .iter()
                .find(|(k, _)| k.eq_ignore_ascii_case("mcp-session-id"))
                .map(|(_, v)| v.clone())
            {
                self.session_ids.insert(server_id.to_string(), sid);
            }

            if resp.status == 404 && !reinit_attempted {
                reinit_attempted = true;
                self.session_ids.remove(server_id);
                // Re-initialize once
                let init_body = serde_json::to_vec(&serde_json::json!({
                    "jsonrpc": "2.0",
                    "id": 0,
                    "method": "initialize",
                    "params": {
                        "protocolVersion": MCP_HTTP_PROTOCOL_VERSION,
                        "capabilities": {},
                        "clientInfo": {"name": "dictator-liberated-core", "version": env!("CARGO_PKG_VERSION")}
                    }
                }))?;
                let init_resp = http
                    .send_request(EphemeralHttpRequest {
                        method: HttpMethod::Post,
                        url: url.clone(),
                        headers: BTreeMap::from([
                            ("content-type".into(), "application/json".into()),
                            (
                                "mcp-protocol-version".into(),
                                MCP_HTTP_PROTOCOL_VERSION.into(),
                            ),
                        ]),
                        body: init_body,
                        timeout_ms: 15_000,
                        follow_redirects: false,
                        verify_remote_ip_within_ms: Some(3_000),
                    })
                    .await?;
                if let Some(sid) = init_resp
                    .headers
                    .iter()
                    .find(|(k, _)| k.eq_ignore_ascii_case("mcp-session-id"))
                    .map(|(_, v)| v.clone())
                {
                    self.session_ids.insert(server_id.to_string(), sid);
                }
                continue;
            }

            if resp.status == 401 && !refreshed_401 {
                refreshed_401 = true;
                if let Some(om) = oauth {
                    let new_tok = om.ensure_fresh_token(server_id, true, now).await?;
                    bearer = Some(new_tok.access_token);
                    continue;
                }
            }

            if !(200..300).contains(&resp.status) {
                return Err(CoreError::Proxy(format!(
                    "MCP HTTP call failed with status {}",
                    resp.status
                )));
            }

            let text = String::from_utf8_lossy(&resp.body);
            let capped: String = text.chars().take(MCP_MAX_RESPONSE_CHARS).collect();
            return Ok(capped);
        }
    }

    pub fn paginate_tools<F>(
        &mut self,
        server_id: &str,
        mut fetch_page: F,
    ) -> CoreResult<Vec<McpToolDescriptor>>
    where
        F: FnMut(Option<&str>) -> CoreResult<(Vec<McpToolDescriptor>, Option<String>)>,
    {
        let mut out = Vec::new();
        let mut cursor: Option<String> = None;
        for _ in 0..MCP_MAX_PAGES {
            let (page, next) = fetch_page(cursor.as_deref())?;
            out.extend(page);
            if out.len() >= MCP_MAX_TOOLS_PAGINATED {
                out.truncate(MCP_MAX_TOOLS_PAGINATED);
                break;
            }
            if next.is_none() {
                break;
            }
            cursor = next;
        }
        self.cached_tools.insert(server_id.to_string(), out.clone());
        Ok(out)
    }
}

fn parse_server_json_obj(
    id: &str,
    val: &Value,
    host_ips: &[IpAddr],
) -> CoreResult<(String, McpServerTransport)> {
    if let Some(url) = val.get("url").and_then(Value::as_str) {
        let migrated = validate_and_migrate_remote_url(url, host_ips)?;
        return Ok((
            id.to_string(),
            McpServerTransport::StreamableHttp { url: migrated },
        ));
    }
    let command = val
        .get("command")
        .and_then(Value::as_str)
        .ok_or_else(|| CoreError::InvalidInput("MCP JSON missing 'url' or 'command'".into()))?;
    let args = val
        .get("args")
        .and_then(Value::as_array)
        .map(|arr| {
            arr.iter()
                .filter_map(Value::as_str)
                .map(ToString::to_string)
                .collect()
        })
        .unwrap_or_default();
    let mut env = BTreeMap::new();
    if let Some(obj) = val.get("env").and_then(Value::as_object) {
        for (k, v) in obj {
            if let Some(s) = v.as_str() {
                env.insert(k.clone(), s.to_string());
            }
        }
    }
    let clean_env = validate_stdio_env(&env)?;
    Ok((
        id.to_string(),
        McpServerTransport::Stdio {
            command: command.to_string(),
            args,
            env: clean_env,
        },
    ))
}

fn slugify_server_id(raw: &str) -> String {
    let mut out = String::new();
    for ch in raw.chars() {
        let lc = ch.to_ascii_lowercase();
        if lc.is_ascii_lowercase() || lc.is_ascii_digit() {
            out.push(lc);
        } else if (lc == '-' || lc == '_' || lc == '.') && !out.is_empty() && !out.ends_with('-') {
            out.push('-');
        }
        if out.len() >= MCP_SERVER_ID_MAX_LEN {
            break;
        }
    }
    if out.is_empty() {
        "mcp-server".into()
    } else {
        out.trim_end_matches('-').to_string()
    }
}

/// Helper to check whether `progress_token` is within MCP bounds (`0..=10^15`).
#[must_use]
pub fn is_valid_progress_token(token: u64) -> bool {
    token <= MCP_PROGRESS_TOKEN_MAX
}

/// Returns a redacted set of allowed env keys when debugging without leaking values.
#[must_use]
pub fn env_key_summary(env: &BTreeMap<String, String>) -> BTreeSet<String> {
    env.keys().cloned().collect()
}

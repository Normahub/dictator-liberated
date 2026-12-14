use std::collections::{BTreeMap, HashMap};
use std::net::IpAddr;
use std::sync::Arc;
use std::time::Duration;

use chrono::{DateTime, Utc};
use dictator_liberated_platform_common::{
    EphemeralHttpClient, EphemeralHttpRequest, HttpMethod, LoopbackOAuthListener,
    LoopbackOAuthServer, OAuthCallbackResult, SecretVault,
};
use serde::{Deserialize, Serialize};
use tokio::sync::Mutex;
use zeroize::Zeroizing;

use crate::error::{CoreError, CoreResult};
use crate::oauth::PkceChallenge;
use crate::ssrf::SsrfGuard;

pub const MCP_OAUTH_CALLBACK_TIMEOUT_SECS: u64 = 300;
pub const MCP_OAUTH_PROACTIVE_REFRESH_SECS: i64 = 60;
pub const MCP_OAUTH_SUCCESS_DEBOUNCE_SECS: i64 = 10;
pub const MCP_OAUTH_FAILURE_COOLDOWN_SECS: i64 = 60;
pub const MCP_OAUTH_VAULT_SERVICE: &str = "app.dictator-liberated.mcp.oauth";

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProtectedResourceMetadata {
    pub resource: String,
    pub authorization_servers: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AuthServerMetadata {
    pub issuer: String,
    pub authorization_endpoint: String,
    pub token_endpoint: String,
    pub registration_endpoint: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct McpOAuthTokenRecord {
    pub server_id: String,
    pub access_token: String,
    pub refresh_token: Option<String>,
    pub expires_at: DateTime<Utc>,
    pub client_id: String,
    pub token_endpoint: String,
    pub last_refresh_ok_at: Option<DateTime<Utc>>,
    pub last_refresh_err_at: Option<DateTime<Utc>>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct McpOAuthAuthStart {
    pub authorize_url: String,
    pub redirect_uri: String,
    pub client_id: String,
    pub token_endpoint: String,
    pub pkce: PkceChallenge,
}

/// Manages Streamable HTTP/SSE (`2025-06-18`) OAuth 2.0 S256 PKCE discovery, Dynamic Client Registration,
/// 300s loopback callbacks, vaulting, and single-flight refresh.
pub struct McpOAuthManager {
    http: Arc<dyn EphemeralHttpClient>,
    oauth_server: Arc<dyn LoopbackOAuthServer>,
    vault: Arc<dyn SecretVault>,
    host_ips: Vec<IpAddr>,
    /// In-memory buffer & single-flight refresh lock per `server_id`.
    memory_tokens: Mutex<HashMap<String, McpOAuthTokenRecord>>,
    refresh_locks: Mutex<HashMap<String, Arc<Mutex<()>>>>,
    active_listeners: Mutex<HashMap<String, Arc<dyn LoopbackOAuthListener>>>,
}

impl McpOAuthManager {
    #[must_use]
    pub fn new(
        http: Arc<dyn EphemeralHttpClient>,
        oauth_server: Arc<dyn LoopbackOAuthServer>,
        vault: Arc<dyn SecretVault>,
        host_ips: Vec<IpAddr>,
    ) -> Self {
        Self {
            http,
            oauth_server,
            vault,
            host_ips,
            memory_tokens: Mutex::new(HashMap::new()),
            refresh_locks: Mutex::new(HashMap::new()),
            active_listeners: Mutex::new(HashMap::new()),
        }
    }

    pub async fn active_listener_count(&self) -> usize {
        self.active_listeners.lock().await.len()
    }

    pub async fn wait_for_oauth_callback(&self, state: &str) -> CoreResult<OAuthCallbackResult> {
        let listener = self
            .active_listeners
            .lock()
            .await
            .get(state)
            .cloned()
            .ok_or_else(|| {
                CoreError::OAuth(format!("no active MCP OAuth listener for state '{state}'"))
            })?;
        let res = listener.wait_for_callback(state).await;
        self.active_listeners.lock().await.remove(state);
        Ok(res?)
    }

    pub async fn cancel_pkce_flow(&self, state: &str) -> CoreResult<()> {
        if let Some(listener) = self.active_listeners.lock().await.remove(state) {
            listener.cancel().await?;
        }
        Ok(())
    }

    pub async fn discover_metadata(&self, resource_url: &str) -> CoreResult<AuthServerMetadata> {
        let parsed = SsrfGuard::validate_url_stage1(resource_url, &self.host_ips)?;
        let origin = format!(
            "{}://{}{}",
            parsed.scheme(),
            parsed.host_str().unwrap_or_default(),
            parsed.port().map(|p| format!(":{p}")).unwrap_or_default()
        );

        let pr_url = format!("{origin}/.well-known/oauth-protected-resource");
        let auth_server_base = match self.fetch_json(&pr_url).await {
            Ok(val) => val
                .get("authorization_servers")
                .and_then(|v| v.as_array())
                .and_then(|a| a.first())
                .and_then(|s| s.as_str())
                .unwrap_or(&origin)
                .trim_end_matches('/')
                .to_string(),
            Err(_) => origin.clone(),
        };

        for suffix in [
            "/.well-known/oauth-authorization-server",
            "/.well-known/openid-configuration",
        ] {
            let url = format!("{auth_server_base}{suffix}");
            if let Ok(val) = self.fetch_json(&url).await {
                if let Ok(meta) = serde_json::from_value::<AuthServerMetadata>(val) {
                    return Ok(meta);
                }
            }
        }
        Err(CoreError::OAuth(format!(
            "OAuth discovery metadata unavailable for '{resource_url}'"
        )))
    }

    pub async fn dynamic_client_register(
        &self,
        registration_endpoint: &str,
        redirect_uri: &str,
        client_name: &str,
    ) -> CoreResult<String> {
        let _ = SsrfGuard::validate_url_stage1(registration_endpoint, &self.host_ips)?;
        let body = serde_json::to_vec(&serde_json::json!({
            "client_name": client_name,
            "redirect_uris": [redirect_uri],
            "grant_types": ["authorization_code", "refresh_token"],
            "response_types": ["code"],
            "token_endpoint_auth_method": "none"
        }))?;
        let resp = self
            .http
            .send_request(EphemeralHttpRequest {
                method: HttpMethod::Post,
                url: registration_endpoint.to_string(),
                headers: BTreeMap::from([("content-type".into(), "application/json".into())]),
                body,
                timeout_ms: 15_000,
                follow_redirects: false,
                verify_remote_ip_within_ms: Some(3_000),
            })
            .await?;
        if !(200..300).contains(&resp.status) {
            return Err(CoreError::OAuth(format!(
                "dynamic client registration returned HTTP {}",
                resp.status
            )));
        }
        let val: serde_json::Value = serde_json::from_slice(&resp.body)?;
        val.get("client_id")
            .and_then(|v| v.as_str())
            .map(ToString::to_string)
            .ok_or_else(|| CoreError::OAuth("DCR response missing client_id".into()))
    }

    pub async fn start_pkce_flow(
        &self,
        resource_url: &str,
        preferred_port: Option<u16>,
        static_client_id: Option<&str>,
    ) -> CoreResult<McpOAuthAuthStart> {
        let meta = self.discover_metadata(resource_url).await?;
        let pkce = PkceChallenge::generate()?;
        let listener = self
            .oauth_server
            .bind_ipv4_loopback_oauth(
                preferred_port,
                MCP_OAUTH_CALLBACK_TIMEOUT_SECS,
                "<html><body>Dictator MCP authorization complete.</body></html>",
            )
            .await?;
        let redirect_uri = listener.redirect_uri();
        let listener_arc: Arc<dyn LoopbackOAuthListener> = Arc::from(listener);
        self.active_listeners
            .lock()
            .await
            .insert(pkce.state.clone(), listener_arc);

        let client_id = if let Some(cid) = static_client_id {
            cid.to_string()
        } else if let Some(reg_ep) = meta.registration_endpoint.as_deref() {
            match self
                .dynamic_client_register(reg_ep, &redirect_uri, "Dictator Host MCP")
                .await
            {
                Ok(cid) => cid,
                Err(err) => {
                    if let Some(l) = self.active_listeners.lock().await.remove(&pkce.state) {
                        let _ = l.cancel().await;
                    }
                    return Err(err);
                }
            }
        } else {
            if let Some(l) = self.active_listeners.lock().await.remove(&pkce.state) {
                let _ = l.cancel().await;
            }
            return Err(CoreError::OAuth(
                "MCP OAuth requires client_id or registration_endpoint".into(),
            ));
        };

        let mut url = match SsrfGuard::validate_url_stage1(&meta.authorization_endpoint, &self.host_ips) {
            Ok(u) => u,
            Err(err) => {
                if let Some(l) = self.active_listeners.lock().await.remove(&pkce.state) {
                    let _ = l.cancel().await;
                }
                return Err(err);
            }
        };
        url.query_pairs_mut()
            .append_pair("response_type", "code")
            .append_pair("client_id", &client_id)
            .append_pair("redirect_uri", &redirect_uri)
            .append_pair("code_challenge", &pkce.challenge)
            .append_pair("code_challenge_method", "S256")
            .append_pair("state", &pkce.state);

        Ok(McpOAuthAuthStart {
            authorize_url: url.to_string(),
            redirect_uri,
            client_id,
            token_endpoint: meta.token_endpoint,
            pkce,
        })
    }

    /// Exchanges authorization code using S256 PKCE verifier and stores token in vault + memory cache.
    pub async fn exchange_code(
        &self,
        server_id: &str,
        start: &McpOAuthAuthStart,
        code: &str,
        returned_state: &str,
        now: DateTime<Utc>,
    ) -> CoreResult<McpOAuthTokenRecord> {
        if returned_state != start.pkce.state {
            return Err(CoreError::OAuth(
                "MCP OAuth callback state mismatch (CSRF blocked)".into(),
            ));
        }
        let _ = self.active_listeners.lock().await.remove(&start.pkce.state);
        let _ = SsrfGuard::validate_url_stage1(&start.token_endpoint, &self.host_ips)?;
        let form = url::form_urlencoded::Serializer::new(String::new())
            .append_pair("grant_type", "authorization_code")
            .append_pair("client_id", &start.client_id)
            .append_pair("code", code)
            .append_pair("redirect_uri", &start.redirect_uri)
            .append_pair("code_verifier", &start.pkce.verifier)
            .finish();

        let resp = self
            .http
            .send_request(EphemeralHttpRequest {
                method: HttpMethod::Post,
                url: start.token_endpoint.clone(),
                headers: BTreeMap::from([(
                    "content-type".into(),
                    "application/x-www-form-urlencoded".into(),
                )]),
                body: form.into_bytes(),
                timeout_ms: 15_000,
                follow_redirects: false,
                verify_remote_ip_within_ms: Some(3_000),
            })
            .await?;
        if !(200..300).contains(&resp.status) {
            return Err(CoreError::OAuth(format!(
                "MCP OAuth token exchange returned HTTP {}",
                resp.status
            )));
        }
        let val: serde_json::Value = serde_json::from_slice(&resp.body)?;
        let access = val
            .get("access_token")
            .and_then(|v| v.as_str())
            .ok_or_else(|| CoreError::OAuth("token response missing access_token".into()))?
            .to_string();
        let refresh = val
            .get("refresh_token")
            .and_then(|v| v.as_str())
            .map(ToString::to_string);
        let expires_in = val
            .get("expires_in")
            .and_then(|v| v.as_i64())
            .unwrap_or(3600);

        let rec = McpOAuthTokenRecord {
            server_id: server_id.to_string(),
            access_token: access,
            refresh_token: refresh,
            expires_at: now + chrono::Duration::seconds(expires_in),
            client_id: start.client_id.clone(),
            token_endpoint: start.token_endpoint.clone(),
            last_refresh_ok_at: Some(now),
            last_refresh_err_at: None,
        };
        self.persist_token(&rec).await?;
        Ok(rec)
    }

    pub async fn wipe_tokens(&self, server_id: &str) -> CoreResult<()> {
        self.memory_tokens.lock().await.remove(server_id);
        let _ = self.vault.delete(MCP_OAUTH_VAULT_SERVICE, server_id).await;
        Ok(())
    }

    /// Ensures a valid token, performing proactive refresh (`< 60s` left) or forced refresh on 401
    /// under a single-flight per-server lock with 10s success debounce & 60s failure cooldown.
    pub async fn ensure_fresh_token(
        &self,
        server_id: &str,
        force_on_401: bool,
        now: DateTime<Utc>,
    ) -> CoreResult<McpOAuthTokenRecord> {
        let lock = {
            let mut locks = self.refresh_locks.lock().await;
            locks
                .entry(server_id.to_string())
                .or_insert_with(|| Arc::new(Mutex::new(())))
                .clone()
        };
        let _guard = lock.lock().await;

        let mut rec = self.load_token(server_id).await?;
        let remaining = (rec.expires_at - now).num_seconds();
        if !force_on_401 && remaining > MCP_OAUTH_PROACTIVE_REFRESH_SECS {
            return Ok(rec);
        }

        if let Some(ok_at) = rec.last_refresh_ok_at {
            if (now - ok_at).num_seconds() < MCP_OAUTH_SUCCESS_DEBOUNCE_SECS {
                return Ok(rec);
            }
        }
        if let Some(err_at) = rec.last_refresh_err_at {
            if (now - err_at).num_seconds() < MCP_OAUTH_FAILURE_COOLDOWN_SECS {
                return Err(CoreError::OAuth(
                    "MCP OAuth refresh in 60s failure cooldown".into(),
                ));
            }
        }

        let Some(refresh_token) = rec.refresh_token.clone() else {
            return if remaining > 0 && !force_on_401 {
                Ok(rec)
            } else {
                Err(CoreError::OAuth(
                    "MCP OAuth token expired and no refresh_token available".into(),
                ))
            };
        };

        let _ = SsrfGuard::validate_url_stage1(&rec.token_endpoint, &self.host_ips)?;
        let form = url::form_urlencoded::Serializer::new(String::new())
            .append_pair("grant_type", "refresh_token")
            .append_pair("client_id", &rec.client_id)
            .append_pair("refresh_token", &refresh_token)
            .finish();

        let resp = self
            .http
            .send_request(EphemeralHttpRequest {
                method: HttpMethod::Post,
                url: rec.token_endpoint.clone(),
                headers: BTreeMap::from([(
                    "content-type".into(),
                    "application/x-www-form-urlencoded".into(),
                )]),
                body: form.into_bytes(),
                timeout_ms: 15_000,
                follow_redirects: false,
                verify_remote_ip_within_ms: Some(3_000),
            })
            .await;

        match resp {
            Ok(r) if (200..300).contains(&r.status) => {
                let val: serde_json::Value = serde_json::from_slice(&r.body)?;
                if let Some(acc) = val.get("access_token").and_then(|v| v.as_str()) {
                    rec.access_token = acc.to_string();
                }
                if let Some(rt) = val.get("refresh_token").and_then(|v| v.as_str()) {
                    rec.refresh_token = Some(rt.to_string());
                }
                let expires_in = val
                    .get("expires_in")
                    .and_then(|v| v.as_i64())
                    .unwrap_or(3600);
                rec.expires_at = now + chrono::Duration::seconds(expires_in);
                rec.last_refresh_ok_at = Some(now);
                rec.last_refresh_err_at = None;
                self.persist_token(&rec).await?;
                Ok(rec)
            }
            Ok(r) => {
                rec.last_refresh_err_at = Some(now);
                let _ = self.persist_token(&rec).await;
                Err(CoreError::OAuth(format!(
                    "MCP OAuth refresh failed with HTTP {}",
                    r.status
                )))
            }
            Err(e) => {
                rec.last_refresh_err_at = Some(now);
                let _ = self.persist_token(&rec).await;
                Err(CoreError::OAuth(format!("MCP OAuth refresh error: {e}")))
            }
        }
    }

    pub async fn persist_token(&self, rec: &McpOAuthTokenRecord) -> CoreResult<()> {
        self.memory_tokens
            .lock()
            .await
            .insert(rec.server_id.clone(), rec.clone());
        let json = Zeroizing::new(serde_json::to_string(rec)?);
        // Transient vault failures remain buffered in memory cleanly.
        let _ = self
            .vault
            .set(MCP_OAUTH_VAULT_SERVICE, &rec.server_id, &json)
            .await;
        Ok(())
    }

    pub async fn load_token(&self, server_id: &str) -> CoreResult<McpOAuthTokenRecord> {
        if let Some(mem) = self.memory_tokens.lock().await.get(server_id).cloned() {
            return Ok(mem);
        }
        if let Ok(Some(raw)) = self.vault.get(MCP_OAUTH_VAULT_SERVICE, server_id).await {
            let rec: McpOAuthTokenRecord = serde_json::from_str(raw.as_str())?;
            self.memory_tokens
                .lock()
                .await
                .insert(server_id.to_string(), rec.clone());
            return Ok(rec);
        }
        Err(CoreError::NotFound(format!(
            "no stored MCP OAuth token for '{server_id}'"
        )))
    }

    async fn fetch_json(&self, url: &str) -> CoreResult<serde_json::Value> {
        let _ = SsrfGuard::validate_url_stage1(url, &self.host_ips)?;
        let resp = tokio::time::timeout(
            Duration::from_secs(15),
            self.http.send_request(EphemeralHttpRequest {
                method: HttpMethod::Get,
                url: url.to_string(),
                headers: BTreeMap::new(),
                body: Vec::new(),
                timeout_ms: 15_000,
                follow_redirects: false,
                verify_remote_ip_within_ms: Some(3_000),
            }),
        )
        .await
        .map_err(|_| CoreError::Timeout("MCP OAuth discovery timeout".into()))??;
        if !(200..300).contains(&resp.status) {
            return Err(CoreError::OAuth(format!(
                "OAuth metadata HTTP {}",
                resp.status
            )));
        }
        Ok(serde_json::from_slice(&resp.body)?)
    }
}

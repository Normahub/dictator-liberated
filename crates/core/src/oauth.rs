use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::Arc;
use std::time::{Duration, Instant};

use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use base64::Engine;
use chrono::{DateTime, Utc};
use ring::signature::{UnparsedPublicKey, RSA_PKCS1_2048_8192_SHA256};
use dictator_liberated_platform_common::{
    EphemeralHttpClient, LoopbackOAuthListener, LoopbackOAuthServer, OAuthCallbackResult,
    SecretVault,
};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use tokio::sync::Mutex;

use crate::error::{CoreError, CoreResult};

pub const CHATGPT_OAUTH_PREFERRED_PORT: u16 = 1455;
pub const OAUTH_CALLBACK_TIMEOUT_SECS: u64 = 300;
pub const NORMAHUB_OAUTH_AUTHORIZE_URL: &str = "https://normahub.cc/oauth/authorize";
pub const NORMAHUB_OAUTH_TOKEN_URL: &str = "https://api.normahub.cc/oauth/token";
pub const NORMAHUB_OAUTH_CLIENT_ID: &str = "dictator-liberated-desktop";
pub const NORMAHUB_OAUTH_CLIENT_NAME: &str = "Dictator";
pub const NORMAHUB_OAUTH_SCOPES: &str = "responses:create chat:create messages:create";
pub const OIDC_CLOCK_SKEW_SECS: i64 = 60;
pub const CHATGPT_PROACTIVE_REFRESH_SECS: i64 = 15 * 60;
pub const CHATGPT_ONDEMAND_REFRESH_SECS: i64 = 5 * 60;
pub const GOOGLE_REFRESH_THRESHOLD_SECS: i64 = 120;
pub const OAUTH_REFRESH_BACKOFF_SECS: u64 = 60;
pub const WS_POOL_MAX_SOCKETS: usize = 4;
pub const WS_MAX_AGE_SECS: u64 = 50 * 60;
pub const WS_IDLE_LIMIT_SECS: u64 = 10 * 60;
pub const WS_KEEPWARM_INTERVAL_SECS: u64 = 25;
pub const LOOP_FINGERPRINT_TTL_SECS: u64 = 120;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PkceChallenge {
    pub verifier: String,
    pub challenge: String,
    pub state: String,
    pub nonce: String,
}

impl PkceChallenge {
    pub fn generate() -> CoreResult<Self> {
        let mut verifier_raw = [0_u8; 32];
        let mut state_raw = [0_u8; 16];
        let mut nonce_raw = [0_u8; 16];
        getrandom::getrandom(&mut verifier_raw)
            .map_err(|e| CoreError::OAuth(format!("CSPRNG failed: {e}")))?;
        getrandom::getrandom(&mut state_raw)
            .map_err(|e| CoreError::OAuth(format!("CSPRNG failed: {e}")))?;
        getrandom::getrandom(&mut nonce_raw)
            .map_err(|e| CoreError::OAuth(format!("CSPRNG failed: {e}")))?;

        let verifier = URL_SAFE_NO_PAD.encode(verifier_raw);
        let challenge = URL_SAFE_NO_PAD.encode(Sha256::digest(verifier.as_bytes()));
        let state = URL_SAFE_NO_PAD.encode(state_raw);
        let nonce = URL_SAFE_NO_PAD.encode(nonce_raw);
        Ok(Self {
            verifier,
            challenge,
            state,
            nonce,
        })
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct JwkRsaKey {
    pub kid: String,
    pub kty: String,
    pub alg: Option<String>,
    pub n: String,
    pub e: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct OidcClaims {
    pub iss: String,
    pub aud: String,
    pub nonce: Option<String>,
    pub exp: i64,
    pub email: Option<String>,
}

/// Verifies an OIDC RS256 ID token against a matching JWKS RSA key (`iss`, `aud`, `nonce`, `exp` +/- 60s).
pub fn verify_oidc_id_token_rs256(
    id_token: &str,
    jwks: &[JwkRsaKey],
    expected_issuer: &str,
    expected_audience: &str,
    expected_nonce: &str,
    now_unix: i64,
) -> CoreResult<OidcClaims> {
    let mut parts = id_token.split('.');
    let header_b64 = parts
        .next()
        .ok_or_else(|| CoreError::OAuth("JWT missing header".into()))?;
    let payload_b64 = parts
        .next()
        .ok_or_else(|| CoreError::OAuth("JWT missing payload".into()))?;
    let sig_b64 = parts
        .next()
        .ok_or_else(|| CoreError::OAuth("JWT missing signature".into()))?;
    if parts.next().is_some() {
        return Err(CoreError::OAuth(
            "JWT has unexpected trailing segments".into(),
        ));
    }

    let header_bytes = URL_SAFE_NO_PAD
        .decode(header_b64)
        .map_err(|e| CoreError::OAuth(format!("JWT header decode failed: {e}")))?;
    let header_json: serde_json::Value = serde_json::from_slice(&header_bytes)?;
    let alg = header_json
        .get("alg")
        .and_then(|v| v.as_str())
        .unwrap_or("");
    if alg != "RS256" {
        return Err(CoreError::OAuth(format!(
            "OIDC ID token algorithm must be RS256, got '{alg}'"
        )));
    }
    let kid = header_json.get("kid").and_then(|v| v.as_str());

    let key = jwks
        .iter()
        .find(|k| k.kty == "RSA" && kid.is_none_or(|id| k.kid == id))
        .ok_or_else(|| CoreError::OAuth("no matching RSA JWK found".into()))?;

    let n_bytes = URL_SAFE_NO_PAD
        .decode(&key.n)
        .map_err(|e| CoreError::OAuth(format!("invalid JWK modulus: {e}")))?;
    let e_bytes = URL_SAFE_NO_PAD
        .decode(&key.e)
        .map_err(|e| CoreError::OAuth(format!("invalid JWK exponent: {e}")))?;
    let der_pub = encode_rsa_pkcs1_der(&n_bytes, &e_bytes);

    let sig_bytes = URL_SAFE_NO_PAD
        .decode(sig_b64)
        .map_err(|e| CoreError::OAuth(format!("invalid JWT signature base64: {e}")))?;
    let signing_input = format!("{header_b64}.{payload_b64}");

    let verifier = UnparsedPublicKey::new(&RSA_PKCS1_2048_8192_SHA256, &der_pub);
    verifier
        .verify(signing_input.as_bytes(), &sig_bytes)
        .map_err(|_| {
            CoreError::OAuth("OIDC ID token RS256 signature verification failed".into())
        })?;

    let payload_bytes = URL_SAFE_NO_PAD
        .decode(payload_b64)
        .map_err(|e| CoreError::OAuth(format!("JWT payload decode failed: {e}")))?;
    let claims: OidcClaims = serde_json::from_slice(&payload_bytes)?;

    if claims.iss != expected_issuer {
        return Err(CoreError::OAuth(format!(
            "OIDC issuer mismatch: {} != {expected_issuer}",
            claims.iss
        )));
    }
    if claims.aud != expected_audience {
        return Err(CoreError::OAuth(format!(
            "OIDC audience mismatch: {} != {expected_audience}",
            claims.aud
        )));
    }
    if claims.nonce.as_deref() != Some(expected_nonce) {
        return Err(CoreError::OAuth("OIDC nonce mismatch".into()));
    }
    if now_unix > claims.exp + OIDC_CLOCK_SKEW_SECS {
        return Err(CoreError::OAuth("OIDC ID token expired".into()));
    }

    Ok(claims)
}

/// Encodes RSA `(n, e)` into ASN.1 DER `RSAPublicKey` (`SEQUENCE { INTEGER n, INTEGER e }`).
#[must_use]
pub fn encode_rsa_pkcs1_der(n: &[u8], e: &[u8]) -> Vec<u8> {
    fn encode_der_int(bytes: &[u8]) -> Vec<u8> {
        let stripped = match bytes.iter().position(|&b| b != 0) {
            Some(pos) => &bytes[pos..],
            None => &[0],
        };
        let needs_pad = stripped.first().is_some_and(|&b| (b & 0x80) != 0);
        let len = stripped.len() + usize::from(needs_pad);
        let mut out = vec![0x02];
        encode_der_len(&mut out, len);
        if needs_pad {
            out.push(0x00);
        }
        out.extend_from_slice(stripped);
        out
    }

    fn encode_der_len(out: &mut Vec<u8>, len: usize) {
        if len < 0x80 {
            out.push(len as u8);
        } else {
            let bytes = len.to_be_bytes();
            let first = bytes
                .iter()
                .position(|&b| b != 0)
                .unwrap_or(bytes.len() - 1);
            let slice = &bytes[first..];
            out.push(0x80 | (slice.len() as u8));
            out.extend_from_slice(slice);
        }
    }

    let n_enc = encode_der_int(n);
    let e_enc = encode_der_int(e);
    let mut seq = vec![0x30];
    encode_der_len(&mut seq, n_enc.len() + e_enc.len());
    seq.extend_from_slice(&n_enc);
    seq.extend_from_slice(&e_enc);
    seq
}

/// Sliding-window repetition / loop detector for ChatGPT Responses streams (Section 6.3.2):
/// checks 16 KB history every 2 KB over 4 KB windows (`< 10%` unique 16-byte shingles OR triple `1 KB` echo x3).
#[derive(Debug)]
pub struct StreamLoopDetector {
    history: Vec<u8>,
    bytes_since_last_check: usize,
    consecutive_low_diversity: u8,
    consecutive_triple_echo: u8,
}

impl Default for StreamLoopDetector {
    fn default() -> Self {
        Self::new()
    }
}

impl StreamLoopDetector {
    #[must_use]
    pub fn new() -> Self {
        Self {
            history: Vec::with_capacity(16 * 1024),
            bytes_since_last_check: 0,
            consecutive_low_diversity: 0,
            consecutive_triple_echo: 0,
        }
    }

    /// Feeds stream output bytes and returns `true` if a runaway loop is detected.
    pub fn push_and_check(&mut self, chunk: &[u8]) -> bool {
        self.history.extend_from_slice(chunk);
        if self.history.len() > 16 * 1024 {
            let excess = self.history.len() - 16 * 1024;
            self.history.drain(0..excess);
        }
        self.bytes_since_last_check += chunk.len();

        while self.bytes_since_last_check >= 2 * 1024 {
            self.bytes_since_last_check -= 2 * 1024;
            if self.history.len() >= 4 * 1024 {
                let win = &self.history[self.history.len() - 4 * 1024..];
                if low_shingle_diversity(win) {
                    self.consecutive_low_diversity += 1;
                } else {
                    self.consecutive_low_diversity = 0;
                }
                if has_triple_1kb_echo(win) {
                    self.consecutive_triple_echo += 1;
                } else {
                    self.consecutive_triple_echo = 0;
                }
                if self.consecutive_low_diversity >= 3 || self.consecutive_triple_echo >= 3 {
                    return true;
                }
            }
        }
        false
    }
}

fn low_shingle_diversity(win: &[u8]) -> bool {
    if win.len() < 16 {
        return false;
    }
    let total = win.len() - 15;
    let mut unique: HashSet<&[u8]> = HashSet::with_capacity(total / 4);
    for w in win.windows(16) {
        unique.insert(w);
    }
    (unique.len() * 100) < (total * 10)
}

fn has_triple_1kb_echo(win: &[u8]) -> bool {
    if win.len() < 3 * 1024 {
        return false;
    }
    let tail = &win[win.len() - 3 * 1024..];
    let a = &tail[0..1024];
    let b = &tail[1024..2048];
    let c = &tail[2048..3072];
    a == b && b == c
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PooledWsSlot {
    pub id: u64,
    pub created_at: Instant,
    pub last_used_at: Instant,
    pub in_use: bool,
}

/// Bounded <= 4 socket pool for ChatGPT Responses WebSocket connections (50m max age, 10m idle).
pub struct ResponsesWsPool {
    slots: Mutex<Vec<PooledWsSlot>>,
    next_id: Mutex<u64>,
    loop_fingerprints: Mutex<BTreeMap<String, Instant>>,
}

impl Default for ResponsesWsPool {
    fn default() -> Self {
        Self::new()
    }
}

impl ResponsesWsPool {
    #[must_use]
    pub fn new() -> Self {
        Self {
            slots: Mutex::new(Vec::with_capacity(WS_POOL_MAX_SOCKETS)),
            next_id: Mutex::new(1),
            loop_fingerprints: Mutex::new(BTreeMap::new()),
        }
    }

    pub async fn acquire_or_create(&self) -> u64 {
        let now = Instant::now();
        let mut slots = self.slots.lock().await;
        slots.retain(|s| {
            now.duration_since(s.created_at) < Duration::from_secs(WS_MAX_AGE_SECS)
                && (s.in_use
                    || now.duration_since(s.last_used_at) < Duration::from_secs(WS_IDLE_LIMIT_SECS))
        });

        if let Some(idle) = slots.iter_mut().find(|s| !s.in_use) {
            idle.in_use = true;
            idle.last_used_at = now;
            return idle.id;
        }

        if slots.len() < WS_POOL_MAX_SOCKETS {
            let mut next = self.next_id.lock().await;
            let id = *next;
            *next += 1;
            slots.push(PooledWsSlot {
                id,
                created_at: now,
                last_used_at: now,
                in_use: true,
            });
            return id;
        }

        // Recycle oldest idle or fallback ID
        0
    }

    pub async fn release(&self, id: u64) {
        let mut slots = self.slots.lock().await;
        if let Some(s) = slots.iter_mut().find(|s| s.id == id) {
            s.in_use = false;
            s.last_used_at = Instant::now();
        }
    }

    pub async fn pool_len(&self) -> usize {
        self.slots.lock().await.len()
    }

    pub async fn record_loop_fingerprint(&self, fp: &str) {
        let mut map = self.loop_fingerprints.lock().await;
        map.retain(|_, ts| ts.elapsed() < Duration::from_secs(LOOP_FINGERPRINT_TTL_SECS));
        map.insert(fp.to_string(), Instant::now());
    }

    pub async fn is_loop_bypass_active(&self, fp: &str) -> bool {
        let mut map = self.loop_fingerprints.lock().await;
        map.retain(|_, ts| ts.elapsed() < Duration::from_secs(LOOP_FINGERPRINT_TTL_SECS));
        map.contains_key(fp)
    }
}

/// Converts a Chat Completions JSON request into an OpenAI Responses API payload (Section 6.3.2).
pub fn chat_completions_to_responses(req: &serde_json::Value) -> CoreResult<serde_json::Value> {
    let obj = req
        .as_object()
        .ok_or_else(|| CoreError::OAuth("request must be JSON object".into()))?;
    let mut instructions: Option<String> = None;
    let mut input_items: Vec<serde_json::Value> = Vec::new();

    if let Some(msgs) = obj.get("messages").and_then(|v| v.as_array()) {
        for (idx, msg) in msgs.iter().enumerate() {
            let role = msg.get("role").and_then(|v| v.as_str()).unwrap_or("user");
            let content = msg.get("content").and_then(|v| v.as_str()).unwrap_or("");
            if idx == 0 && role == "system" {
                instructions = Some(content.to_string());
                continue;
            }
            if role == "tool" {
                input_items.push(serde_json::json!({
                    "type": "function_call_output",
                    "call_id": msg.get("tool_call_id").cloned().unwrap_or(serde_json::json!("")),
                    "output": content,
                }));
            } else {
                input_items.push(serde_json::json!({
                    "type": "message",
                    "role": role,
                    "content": content,
                }));
            }
        }
    }

    let mut out = serde_json::Map::new();
    if let Some(m) = obj.get("model") {
        out.insert("model".into(), m.clone());
    }
    if let Some(inst) = instructions {
        out.insert("instructions".into(), serde_json::Value::String(inst));
    }
    out.insert("input".into(), serde_json::Value::Array(input_items));
    if let Some(effort) = obj.get("reasoning_effort") {
        out.insert("reasoning".into(), serde_json::json!({ "effort": effort }));
    }
    if let Some(tools) = obj.get("tools") {
        out.insert("tools".into(), tools.clone());
    }
    Ok(serde_json::Value::Object(out))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum GoogleScopeKind {
    Gmail,
    Calendar,
}

impl GoogleScopeKind {
    #[must_use]
    pub fn required_scopes(self) -> &'static [&'static str] {
        match self {
            Self::Gmail => &[
                "https://www.googleapis.com/auth/gmail.readonly",
                "https://www.googleapis.com/auth/gmail.send",
                "https://www.googleapis.com/auth/gmail.compose",
                "https://www.googleapis.com/auth/gmail.modify",
            ],
            Self::Calendar => &[
                "https://www.googleapis.com/auth/calendar.readonly",
                "https://www.googleapis.com/auth/calendar.events",
            ],
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct GoogleOAuthCredential {
    pub email: String,
    pub access_token: String,
    pub refresh_token: String,
    pub expires_at: DateTime<Utc>,
    pub granted_scopes: Vec<String>,
    pub connection_timestamp: DateTime<Utc>,
}

/// Google & ChatGPT OAuth manager using `LoopbackOAuthServer`, `EphemeralHttpClient`, and `SecretVault`.
pub struct OAuthManager {
    pub http_client: Arc<dyn EphemeralHttpClient>,
    pub loopback_oauth: Arc<dyn LoopbackOAuthServer>,
    pub vault: Arc<dyn SecretVault>,
    active_listeners: Mutex<HashMap<String, Arc<dyn LoopbackOAuthListener>>>,
}

impl OAuthManager {
    #[must_use]
    pub fn new(
        http_client: Arc<dyn EphemeralHttpClient>,
        loopback_oauth: Arc<dyn LoopbackOAuthServer>,
        vault: Arc<dyn SecretVault>,
    ) -> Self {
        Self {
            http_client,
            loopback_oauth,
            vault,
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
                CoreError::OAuth(format!("no active OAuth listener for state '{state}'"))
            })?;
        let res = listener.wait_for_callback(state).await;
        self.active_listeners.lock().await.remove(state);
        Ok(res?)
    }

    pub async fn cancel_oauth(&self, state: &str) -> CoreResult<()> {
        if let Some(listener) = self.active_listeners.lock().await.remove(state) {
            listener.cancel().await?;
        }
        Ok(())
    }

    pub async fn start_chatgpt_oauth(
        &self,
        client_id: &str,
    ) -> CoreResult<(String, PkceChallenge, String)> {
        let pkce = PkceChallenge::generate()?;
        let listener = self
            .loopback_oauth
            .bind_ipv4_loopback_oauth(
                Some(CHATGPT_OAUTH_PREFERRED_PORT),
                OAUTH_CALLBACK_TIMEOUT_SECS,
                "<html><body>Sign-in complete. You may close this window.</body></html>",
            )
            .await?;
        let redirect_uri = listener.redirect_uri();
        let listener_arc: Arc<dyn LoopbackOAuthListener> = Arc::from(listener);
        self.active_listeners
            .lock()
            .await
            .insert(pkce.state.clone(), listener_arc);
        let auth_url = format!(
            "https://auth.openai.com/oauth/authorize?response_type=code&client_id={}&redirect_uri={}&scope=openid%20profile%20email%20offline_access&code_challenge={}&code_challenge_method=S256&state={}&nonce={}",
            urlencoding_minimal(client_id),
            urlencoding_minimal(&redirect_uri),
            pkce.challenge,
            pkce.state,
            pkce.nonce
        );
        if let Err(err) = self.http_client.open_external_https(&auth_url).await {
            if let Some(l) = self.active_listeners.lock().await.remove(&pkce.state) {
                let _ = l.cancel().await;
            }
            return Err(err.into());
        }
        Ok((auth_url, pkce, redirect_uri))
    }

    pub async fn start_google_oauth(
        &self,
        scope_kind: GoogleScopeKind,
        client_id: &str,
        login_hint_email: Option<&str>,
    ) -> CoreResult<(String, PkceChallenge, String)> {
        let pkce = PkceChallenge::generate()?;
        let listener = self
            .loopback_oauth
            .bind_ipv4_loopback_oauth(
                None,
                OAUTH_CALLBACK_TIMEOUT_SECS,
                "<html><body>Google authorization complete. You may close this window.</body></html>",
            )
            .await?;
        let redirect_uri = listener.redirect_uri();
        let listener_arc: Arc<dyn LoopbackOAuthListener> = Arc::from(listener);
        self.active_listeners
            .lock()
            .await
            .insert(pkce.state.clone(), listener_arc);
        let scopes = scope_kind.required_scopes().join(" ");
        let mut auth_url = format!(
            "https://accounts.google.com/o/oauth2/v2/auth?response_type=code&client_id={}&redirect_uri={}&scope={}&code_challenge={}&code_challenge_method=S256&access_type=offline&prompt=consent&state={}",
            urlencoding_minimal(client_id),
            urlencoding_minimal(&redirect_uri),
            urlencoding_minimal(&scopes),
            pkce.challenge,
            pkce.state,
        );
        if let Some(email) = login_hint_email {
            auth_url.push_str("&login_hint=");
            auth_url.push_str(&urlencoding_minimal(email));
        }
        if let Err(err) = self.http_client.open_external_https(&auth_url).await {
            if let Some(l) = self.active_listeners.lock().await.remove(&pkce.state) {
                let _ = l.cancel().await;
            }
            return Err(err.into());
        }
        Ok((auth_url, pkce, redirect_uri))
    }

    pub fn verify_google_granted_scopes(
        scope_kind: GoogleScopeKind,
        granted_scopes: &[String],
    ) -> CoreResult<()> {
        for req in scope_kind.required_scopes() {
            if !granted_scopes.iter().any(|g| g == req) {
                return Err(CoreError::OAuth(format!(
                    "missing required Google OAuth scope '{req}'"
                )));
            }
        }
        Ok(())
    }

    /// Re-verifies connection timestamp hasn't drifted post-approval before mutating Calendar/Gmail.
    pub fn verify_connection_timestamp_unchanged(
        captured_before_prompt: DateTime<Utc>,
        current_cred: &GoogleOAuthCredential,
    ) -> CoreResult<()> {
        if current_cred.connection_timestamp != captured_before_prompt {
            return Err(CoreError::Security(
                "account connection changed during confirmation prompt; aborting mutation".into(),
            ));
        }
        Ok(())
    }
}

/// Builds the canonical RFC 7636 PKCE (`S256`) authorization URL for NormaHub (`normahub.cc`).
#[must_use]
pub fn build_normahub_authorize_url(redirect_uri: &str, pkce: &PkceChallenge) -> String {
    format!(
        "{}?response_type=code&client_id={}&client_name={}&redirect_uri={}&code_challenge={}&code_challenge_method=S256&scope={}&state={}",
        NORMAHUB_OAUTH_AUTHORIZE_URL,
        urlencoding_minimal(NORMAHUB_OAUTH_CLIENT_ID),
        urlencoding_minimal(NORMAHUB_OAUTH_CLIENT_NAME),
        urlencoding_minimal(redirect_uri),
        pkce.challenge,
        urlencoding_minimal(NORMAHUB_OAUTH_SCOPES),
        pkce.state,
    )
}

fn urlencoding_minimal(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    for b in input.bytes() {
        if b.is_ascii_alphanumeric() || b"-_.~".contains(&b) {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

#[cfg(test)]
mod normahub_oauth_tests {
    use super::*;

    #[test]
    fn build_normahub_authorize_url_uses_rfc7636_s256_and_all_three_scopes() {
        let pkce = PkceChallenge::generate().expect("pkce");
        assert_eq!(pkce.verifier.len(), 43);
        assert_eq!(pkce.challenge.len(), 43);
        let url = build_normahub_authorize_url("http://127.0.0.1:43210/callback", &pkce);
        assert!(url.starts_with("https://normahub.cc/oauth/authorize?"));
        assert!(url.contains("response_type=code"));
        assert!(url.contains("client_id=dictator-liberated-desktop"));
        assert!(url.contains("client_name=Dictator"));
        assert!(url.contains("code_challenge_method=S256"));
        assert!(url.contains(&format!("code_challenge={}", pkce.challenge)));
        assert!(url.contains(&format!("state={}", pkce.state)));
        assert!(url.contains("redirect_uri=http%3A%2F%2F127.0.0.1%3A43210%2Fcallback"));
        assert!(url.contains("scope=responses%3Acreate%20chat%3Acreate%20messages%3Acreate"));
    }
}

//! Live MTProto driver backed by `grammers-client`, `grammers-session`, and `grammers-tl-types`.
//!
//! Sessions live strictly in RAM and are serialized into `MtprotoSessionPayload.auth_key_hex`
//! (stored exclusively in the host OS Secret Vault — never written in plaintext to disk and
//! never passed into the guest VM).

use std::collections::{HashMap, VecDeque};
use std::io::Cursor;
use std::net::Ipv4Addr;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex as StdMutex};

use async_trait::async_trait;
use base64::engine::general_purpose::{STANDARD, URL_SAFE_NO_PAD};
use base64::Engine as _;
use chrono::{Duration, Utc};
use grammers_client::client::auth::AuthorizationError;
use grammers_client::types::{Chat, InputMessage, LoginToken, PasswordToken, User};
use grammers_client::{
    Client, Config, FixedReconnect, InitParams, InvocationError, SignInError, Update,
};
use grammers_session::{PackedChat, PackedType, Session};
use grammers_tl_types as tl;
use tokio::sync::{mpsc, Mutex};
use tokio::task::{AbortHandle, JoinHandle};

use crate::grammers_client::SERVICE_NOTIFICATIONS_CHAT_ID;
use crate::grammers_mtsender::{
    classify_chat_type, MtprotoAccountIdentity, MtprotoApiCredentials, MtprotoAuthStep,
    MtprotoContact, MtprotoDialog, MtprotoGroupMember, MtprotoMessage, MtprotoPeerPreview,
    MtprotoSenderDriver, PhoneCodeChallenge, QrLoginToken,
};
use crate::grammers_vault_session::MtprotoSessionPayload;
use crate::proxy_detect::{self, HttpConnectToSocks5Bridge};
use crate::{Result, TelegramError};

const GRAMMERS_SESSION_BLOB_PREFIX: &str = "grammers-v07:";
/// Internal sentinel `token_id` returned by `LiveGrammersDriver::start_qr_login` when
/// `auth.importLoginToken` / `auth.exportLoginToken` immediately requires a 2FA cloud password.
pub(crate) const QR_2FA_REQUIRED_TOKEN_ID: &str = "__mtproto_2fa_required__";
const MIN_TELEGRAM_DC_ID: i32 = 1;
const MAX_TELEGRAM_DC_ID: i32 = 5;
const TELEGRAM_CONNECT_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(15);
const TELEGRAM_RPC_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(25);
const TELEGRAM_SEND_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(30);
const TELEGRAM_DELIVERY_CHECK_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(6);
const TELEGRAM_AVATAR_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(6);
const TELEGRAM_PREVIEW_SCAN_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(6);
const MAX_TELEGRAM_AVATAR_BYTES: usize = 256 * 1024;
pub const MAX_LIVE_CACHE_ENTRIES: usize = 512;
pub const INCOMING_MESSAGE_CHANNEL_CAP: usize = 256;

struct BoundedLruCache<K, V> {
    map: HashMap<K, V>,
    order: VecDeque<K>,
    cap: usize,
}

impl<K: Eq + std::hash::Hash + Clone, V> BoundedLruCache<K, V> {
    fn new(cap: usize) -> Self {
        Self {
            map: HashMap::new(),
            order: VecDeque::with_capacity(cap),
            cap: cap.max(1),
        }
    }

    fn get(&mut self, key: &K) -> Option<&V> {
        if self.map.contains_key(key) {
            self.order.retain(|k| k != key);
            self.order.push_back(key.clone());
        }
        self.map.get(key)
    }

    fn peek(&self, key: &K) -> Option<&V> {
        self.map.get(key)
    }

    fn insert(&mut self, key: K, val: V) {
        if self.map.contains_key(&key) {
            self.order.retain(|k| k != &key);
        } else {
            while self.map.len() >= self.cap {
                if let Some(oldest) = self.order.pop_front() {
                    self.map.remove(&oldest);
                } else {
                    break;
                }
            }
        }
        self.order.push_back(key.clone());
        self.map.insert(key, val);
    }

    fn clear(&mut self) {
        self.map.clear();
        self.order.clear();
    }

    fn values(&self) -> impl Iterator<Item = &V> {
        self.map.values()
    }
}
const TELEGRAM_CONNECT_TIMEOUT_ERR: &str =
    "Timed out connecting to Telegram servers (15s); check your network or VPN";
static TELEGRAM_RECONNECT_POLICY: FixedReconnect = FixedReconnect {
    attempts: 3,
    delay: std::time::Duration::from_secs(1),
};

#[derive(Default)]
struct LiveDriverState {
    client: Option<Client>,
    proxy_bridge: Option<Arc<HttpConnectToSocks5Bridge>>,
    creds: Option<MtprotoApiCredentials>,
    last_session_payload: Option<MtprotoSessionPayload>,
    pending_login_token: Option<LoginToken>,
    pending_phone: Option<String>,
    pending_password_token: Option<PasswordToken>,
    pending_qr_token: Option<Vec<u8>>,
    pending_qr_expires_at: Option<chrono::DateTime<Utc>>,
    self_user: Option<MtprotoAccountIdentity>,
    transport_generation: u64,
}

/// Maps a `grammers` `PackedChat` into Telegram's canonical Bot-API `chat_id` namespace so
/// users (`+id`), basic groups (`-id`), and supergroups/channels (`-100...`) never collide.
pub(crate) fn canonical_chat_id(packed: PackedChat) -> i64 {
    match packed.ty {
        PackedType::User | PackedType::Bot => packed.id,
        PackedType::Chat => -packed.id,
        PackedType::Megagroup | PackedType::Broadcast | PackedType::Gigagroup => {
            -1_000_000_000_000 - packed.id
        }
    }
}

/// Production MTProto driver using real `grammers-client` / `grammers-session` over TCP/MTProto.
pub struct LiveGrammersDriver {
    state: Arc<Mutex<LiveDriverState>>,
    peers: Arc<Mutex<BoundedLruCache<i64, PackedChat>>>,
    chat_objects: Arc<Mutex<BoundedLruCache<i64, Chat>>>,
    chat_avatars: Arc<Mutex<BoundedLruCache<i64, Option<String>>>>,
    dialogs_seeded: Arc<AtomicBool>,
    poll_qr_in_flight: Arc<AtomicBool>,
    listener_handle: StdMutex<Option<JoinHandle<()>>>,
    tracked_tasks: StdMutex<Vec<AbortHandle>>,
}

impl Default for LiveGrammersDriver {
    fn default() -> Self {
        Self::new()
    }
}

impl Drop for LiveGrammersDriver {
    fn drop(&mut self) {
        self.abort_all_tracked_tasks();
    }
}

impl LiveGrammersDriver {
    #[must_use]
    pub fn new() -> Self {
        Self {
            state: Arc::new(Mutex::new(LiveDriverState::default())),
            peers: Arc::new(Mutex::new(BoundedLruCache::new(MAX_LIVE_CACHE_ENTRIES))),
            chat_objects: Arc::new(Mutex::new(BoundedLruCache::new(MAX_LIVE_CACHE_ENTRIES))),
            chat_avatars: Arc::new(Mutex::new(BoundedLruCache::new(MAX_LIVE_CACHE_ENTRIES))),
            dialogs_seeded: Arc::new(AtomicBool::new(false)),
            poll_qr_in_flight: Arc::new(AtomicBool::new(false)),
            listener_handle: StdMutex::new(None),
            tracked_tasks: StdMutex::new(Vec::new()),
        }
    }

    /// Registers a spawned background runner/watchdog/bridge task so `disconnect_transport()`,
    /// `log_out()`, and `Drop` abort it immediately without leaking TCP sockets.
    pub(crate) fn track_task_handle(&self, handle: AbortHandle) {
        let mut guard = self
            .tracked_tasks
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        guard.retain(|h| !h.is_finished());
        guard.push(handle);
    }

    /// Aborts and clears every tracked background task handle (including the incoming-message
    /// listener and any runner/watchdog tasks).
    pub fn abort_all_tracked_tasks(&self) {
        self.stop_incoming_message_listener();
        let mut guard = self
            .tracked_tasks
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        for handle in guard.drain(..) {
            handle.abort();
        }
    }

    /// Returns the number of currently active tracked background tasks (including the incoming
    /// message listener).
    #[must_use]
    pub fn tracked_task_count(&self) -> usize {
        let listener_active = usize::from(self.has_active_incoming_listener());
        let mut guard = self
            .tracked_tasks
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        guard.retain(|h| !h.is_finished());
        listener_active + guard.len()
    }

    fn is_transport_disconnect_error(err: &TelegramError) -> bool {
        match err {
            TelegramError::Other(msg) => {
                let lower = msg.to_ascii_lowercase();
                lower.contains("timed out")
                    || lower.contains("timeout")
                    || lower.contains("connection")
                    || lower.contains("dropped")
                    || lower.contains("eof")
                    || lower.contains("reset")
                    || lower.contains("broken pipe")
                    || lower.contains("closed")
                    || lower.contains("io error")
                    || lower.contains("os error")
            }
            _ => false,
        }
    }

    async fn disconnect_on_transport_error<T>(&self, res: Result<T>) -> Result<T> {
        if let Err(ref err) = res {
            if Self::is_transport_disconnect_error(err) {
                self.disconnect_transport().await;
            }
        }
        res
    }

    /// Spawns a tracked watchdog that drops an idle, expired, unauthenticated QR login socket
    /// 15 seconds past its expiry if the user abandoned the QR flow without polling or refreshing,
    /// preventing Telegram DC2's server-side FIN from leaving the socket in `CLOSE-WAIT`.
    fn spawn_qr_expiry_watchdog(&self, expected_gen: u64, initial_expires_at: chrono::DateTime<Utc>) {
        let state = Arc::clone(&self.state);
        let handle = tokio::spawn(async move {
            let mut target_exp = initial_expires_at;
            loop {
                let deadline = target_exp + Duration::seconds(15);
                let wait_secs = deadline.timestamp().saturating_sub(Utc::now().timestamp());
                if wait_secs > 0 {
                    tokio::time::sleep(std::time::Duration::from_secs(wait_secs as u64)).await;
                }
                let (old_client, old_bridge) = {
                    let mut st = state.lock().await;
                    if st.transport_generation != expected_gen
                        || st.self_user.is_some()
                        || st.pending_qr_token.is_none()
                    {
                        return;
                    }
                    if let Some(latest_exp) = st.pending_qr_expires_at {
                        if latest_exp > target_exp {
                            target_exp = latest_exp;
                            continue;
                        }
                    }
                    st.transport_generation = st.transport_generation.wrapping_add(1);
                    (st.client.take(), st.proxy_bridge.take())
                };
                if let Some(ref bridge) = old_bridge {
                    bridge.abort();
                }
                drop(old_client);
                drop(old_bridge);
                return;
            }
        });
        self.track_task_handle(handle.abort_handle());
    }

    /// Aborts any active update listener / tracked runner tasks and drops the active MTProto
    /// client and proxy-bridge handles cleanly (without calling `sign_out`), preventing
    /// half-closed `CLOSE-WAIT` sockets on disconnect, login restart, transport error, or shutdown.
    pub async fn disconnect_transport(&self) {
        self.abort_all_tracked_tasks();
        let (old_client, old_bridge) = {
            let mut st = self.state.lock().await;
            st.transport_generation = st.transport_generation.wrapping_add(1);
            (st.client.take(), st.proxy_bridge.take())
        };
        if let Some(ref bridge) = old_bridge {
            bridge.abort();
        }
        drop(old_client);
        drop(old_bridge);
    }

    fn system_version_string() -> String {
        match std::env::consts::OS {
            "linux" => format!("Linux {}", std::env::consts::ARCH),
            "windows" => "Windows 11".to_string(),
            "macos" => format!("macOS {}", std::env::consts::ARCH),
            other => format!("{other} {}", std::env::consts::ARCH),
        }
    }

    fn init_params(proxy_url: Option<String>) -> InitParams {
        InitParams {
            device_model: "Dictator Desktop".into(),
            system_version: Self::system_version_string(),
            app_version: env!("CARGO_PKG_VERSION").into(),
            system_lang_code: "en".into(),
            lang_code: "en".into(),
            catch_up: false,
            // Surface FLOOD_WAIT immediately so FloodWaitController enforces our backoff policy.
            flood_sleep_threshold: 0,
            reconnection_policy: &TELEGRAM_RECONNECT_POLICY,
            proxy_url,
            ..Default::default()
        }
    }

    fn validate_dc_id(dc_id: i32) -> Result<i32> {
        if (MIN_TELEGRAM_DC_ID..=MAX_TELEGRAM_DC_ID).contains(&dc_id) {
            Ok(dc_id)
        } else {
            Err(TelegramError::Other(format!(
                "unsupported Telegram DC ID {dc_id}; expected {MIN_TELEGRAM_DC_ID}..={MAX_TELEGRAM_DC_ID}"
            )))
        }
    }

    async fn with_telegram_timeout<F, T>(timeout: std::time::Duration, fut: F) -> Result<T>
    where
        F: std::future::Future<Output = T>,
    {
        tokio::time::timeout(timeout, fut)
            .await
            .map_err(|_| TelegramError::Other(TELEGRAM_CONNECT_TIMEOUT_ERR.into()))
    }

    async fn with_default_telegram_timeout<F, T>(fut: F) -> Result<T>
    where
        F: std::future::Future<Output = T>,
    {
        Self::with_telegram_timeout(TELEGRAM_CONNECT_TIMEOUT, fut).await
    }

    async fn connect_direct_with_dc_fallback(
        creds: &MtprotoApiCredentials,
        session: Session,
    ) -> Result<Client> {
        if session.get_user().is_some() {
            return Self::with_default_telegram_timeout(Client::connect(Config {
                session,
                api_id: creds.api_id,
                api_hash: creds.api_hash.as_str().to_string(),
                params: Self::init_params(None),
            }))
            .await?
            .map_err(|err| TelegramError::Other(Self::format_network_error(&err.to_string())));
        }

        // Fresh login with no pinned home DC: try DC2 (default), then DC4, then DC1 with 8s each.
        // Many VPN exit nodes / ISPs drop packets on DC2 (149.154.167.51) while DC4/DC1 connect immediately.
        const FALLBACK_DCS: [i32; 3] = [2, 4, 1];
        let mut last_err: Option<TelegramError> = None;
        let mut initial_session = Some(session);

        for dc_id in FALLBACK_DCS {
            let attempt_session = if dc_id == 2 {
                initial_session.take().unwrap_or_else(Session::new)
            } else {
                let s = Session::new();
                s.set_user(0, dc_id, false);
                s
            };
            match Self::with_telegram_timeout(
                std::time::Duration::from_secs(8),
                Client::connect(Config {
                    session: attempt_session,
                    api_id: creds.api_id,
                    api_hash: creds.api_hash.as_str().to_string(),
                    params: Self::init_params(None),
                }),
            )
            .await
            {
                Ok(Ok(client)) => return Ok(client),
                Ok(Err(err)) => {
                    tracing::warn!(
                        target: "dictator_liberated_telegram::grammers_live",
                        dc_id,
                        "Direct MTProto connect to DC{dc_id} failed: {err}"
                    );
                    last_err = Some(TelegramError::Other(Self::format_network_error(
                        &err.to_string(),
                    )));
                }
                Err(timeout_err) => {
                    tracing::warn!(
                        target: "dictator_liberated_telegram::grammers_live",
                        dc_id,
                        "Direct MTProto connect to DC{dc_id} timed out after 8s"
                    );
                    last_err = Some(timeout_err);
                }
            }
        }

        Err(last_err.unwrap_or_else(|| TelegramError::Other(TELEGRAM_CONNECT_TIMEOUT_ERR.into())))
    }

    async fn connect_fresh(
        creds: &MtprotoApiCredentials,
        session: Session,
    ) -> Result<(Client, Option<Arc<HttpConnectToSocks5Bridge>>)> {
        let saved_session = session.save();
        if let Some(resolved) = proxy_detect::resolve_grammers_proxy().await {
            let proxy_attempt = Self::with_telegram_timeout(
                std::time::Duration::from_secs(8),
                Client::connect(Config {
                    session,
                    api_id: creds.api_id,
                    api_hash: creds.api_hash.as_str().to_string(),
                    params: Self::init_params(Some(resolved.proxy_url.clone())),
                }),
            )
            .await;

            if let Ok(Ok(client)) = proxy_attempt {
                return Ok((client, resolved.bridge));
            }
            drop(resolved);
            // Proxy attempt failed or timed out; fall back to direct MTProto connection
            // using a fresh clone of the serialized session.
            let fallback_session = if saved_session.is_empty() {
                Session::new()
            } else {
                Session::load(&saved_session).unwrap_or_else(|_| Session::new())
            };
            let client = Self::connect_direct_with_dc_fallback(creds, fallback_session).await?;
            return Ok((client, None));
        }

        let client = Self::connect_direct_with_dc_fallback(creds, session).await?;
        Ok((client, None))
    }

    /// Connects a fresh `Client` directly to `dc_id` without invoking `auth.ExportAuthorization`
    /// (which `Client::invoke_in_dc` requires and which fails with 401 before QR sign-in completes).
    async fn connect_fresh_in_dc(
        creds: &MtprotoApiCredentials,
        dc_id: i32,
    ) -> Result<(Client, Option<Arc<HttpConnectToSocks5Bridge>>)> {
        let dc_id = Self::validate_dc_id(dc_id)?;
        let session = Session::new();
        session.set_user(0, dc_id, false);
        Self::connect_fresh(creds, session).await
    }

    fn encode_qr_url(token_bytes: &[u8]) -> String {
        format!("tg://login?token={}", URL_SAFE_NO_PAD.encode(token_bytes))
    }

    /// Computes a clock-skew-safe QR expiration timestamp.
    /// If the local OS clock is ahead of or far behind Telegram server UTC (e.g. dual-boot
    /// or `-rtc base=localtime` drift), clamps to `now + 30s` so the UI never receives `0s`
    /// and enters a tight QR regeneration loop.
    pub(crate) fn compute_qr_expires_at(
        now: chrono::DateTime<Utc>,
        expires_unix: i64,
    ) -> chrono::DateTime<Utc> {
        let remaining = expires_unix.saturating_sub(now.timestamp());
        if (10..=120).contains(&remaining) {
            chrono::DateTime::from_timestamp(expires_unix, 0)
                .unwrap_or_else(|| now + Duration::seconds(30))
        } else {
            now + Duration::seconds(30)
        }
    }

    fn mask_phone(phone: Option<&str>) -> Option<String> {
        let raw = phone?.trim();
        if raw.is_empty() {
            return None;
        }
        let digits: String = raw.chars().filter(char::is_ascii_digit).collect();
        if digits.len() < 4 {
            return Some("***".into());
        }
        Some(format!("+***{}", &digits[digits.len() - 4..]))
    }

    fn format_dc_addr(ipv4: Option<i32>, port: i32) -> String {
        match ipv4 {
            Some(raw) => format!("{}:{port}", Ipv4Addr::from(raw.to_le_bytes())),
            None => String::new(),
        }
    }

    fn format_user_display_name(user: &User) -> Option<String> {
        let first = user.first_name().trim();
        let last = user.last_name().map(str::trim).unwrap_or("");
        match (first.is_empty(), last.is_empty()) {
            (false, false) => Some(format!("{first} {last}")),
            (false, true) => Some(first.to_string()),
            (true, false) => Some(last.to_string()),
            (true, true) => None,
        }
    }

    async fn download_chat_avatar_data_url(client: &Client, chat: &Chat) -> Option<String> {
        let downloadable = chat.photo_downloadable(false)?;
        let fut = async {
            let mut download = client.iter_download(&downloadable);
            let mut bytes = Vec::new();
            while let Ok(Some(chunk)) = download.next().await {
                if bytes.len().saturating_add(chunk.len()) > MAX_TELEGRAM_AVATAR_BYTES {
                    return None;
                }
                bytes.extend_from_slice(&chunk);
            }
            if bytes.is_empty() {
                return None;
            }
            let mime = if bytes.starts_with(b"\x89PNG\r\n\x1a\n") {
                "image/png"
            } else if bytes.starts_with(b"RIFF") && bytes.get(8..12) == Some(b"WEBP") {
                "image/webp"
            } else {
                "image/jpeg"
            };
            Some(format!("data:{mime};base64,{}", STANDARD.encode(&bytes)))
        };
        tokio::time::timeout(TELEGRAM_AVATAR_TIMEOUT, fut)
            .await
            .ok()
            .flatten()
    }

    async fn download_user_avatar_data_url(client: &Client, user: &User) -> Option<String> {
        let chat = Chat::User(user.clone());
        Self::download_chat_avatar_data_url(client, &chat).await
    }

    async fn cached_or_fetch_avatar_data_url(&self, client: &Client, chat: &Chat) -> Option<String> {
        let cid = canonical_chat_id(chat.pack());
        let cached = {
            let mut guard = self.chat_avatars.lock().await;
            guard.get(&cid).cloned()
        };
        if let Some(hit) = cached {
            return hit;
        }
        let fetched = Self::download_chat_avatar_data_url(client, chat).await;
        self.chat_avatars.lock().await.insert(cid, fetched.clone());
        fetched
    }

    fn export_session_payload(
        client: &Client,
        user: &User,
        display_name: Option<String>,
        avatar_data_url: Option<String>,
    ) -> MtprotoSessionPayload {
        let now = Utc::now().timestamp();
        let home_dc_id = client.session().get_user().map(|u| u.dc).unwrap_or(2);
        client
            .session()
            .set_user(user.id(), home_dc_id, user.is_bot());
        let saved = client.session().save();
        let dcs = client.session().get_dcs();
        let chosen_dc = dcs
            .iter()
            .find(|dc| dc.id == home_dc_id)
            .or_else(|| dcs.first());
        let (dc_id, dc_addr) = chosen_dc
            .map(|dc| (dc.id, Self::format_dc_addr(dc.ipv4, dc.port)))
            .unwrap_or((home_dc_id, String::new()));

        MtprotoSessionPayload {
            dc_id,
            dc_addr,
            auth_key_hex: format!("{GRAMMERS_SESSION_BLOB_PREFIX}{}", hex::encode(saved)),
            auth_key_id: 0,
            user_id: user.id(),
            username: user.username().map(ToString::to_string),
            phone_masked: Self::mask_phone(user.phone()),
            display_name,
            avatar_data_url,
            created_at_unix: now,
            last_active_unix: now,
        }
    }

    fn decode_session_blob(payload: &MtprotoSessionPayload) -> Result<Session> {
        let hex_part = payload
            .auth_key_hex
            .strip_prefix(GRAMMERS_SESSION_BLOB_PREFIX)
            .ok_or_else(|| {
                TelegramError::Other(
                    "vault session does not contain a live grammers session blob".into(),
                )
            })?;
        let bytes = hex::decode(hex_part).map_err(|err| {
            TelegramError::Other(format!("invalid grammers session blob hex: {err}"))
        })?;
        if bytes.is_empty() {
            return Err(TelegramError::Other("empty grammers session blob".into()));
        }
        Session::load(&bytes)
            .map_err(|err| TelegramError::Other(format!("failed to load grammers session: {err}")))
    }

    fn format_network_error(raw: &str) -> String {
        let lower = raw.to_ascii_lowercase();
        let is_connectivity = lower.contains("timed out")
            || lower.contains("timeout")
            || lower.contains("dns")
            || lower.contains("failed to lookup")
            || lower.contains("name or service not known")
            || lower.contains("nodename nor servname")
            || lower.contains("connection refused")
            || lower.contains("connection reset")
            || lower.contains("broken pipe")
            || lower.contains("unexpected eof")
            || lower.contains("network is unreachable")
            || lower.contains("host is unreachable")
            || lower.contains("tls")
            || lower.contains("ssl")
            || lower.contains("proxy")
            || lower.contains("socks")
            || lower.contains("dropped")
            || lower.contains("io error")
            || lower.contains("os error");
        if is_connectivity {
            format!(
                "Unable to reach Telegram servers ({raw}). Check your internet connection, VPN, or proxy settings and try again."
            )
        } else {
            format!("Telegram connection error: {raw}")
        }
    }

    fn map_rpc_error(code: i32, name: &str, value: Option<u32>) -> TelegramError {
        // FloodWait / rate-limit variants (including premium/phone/password/slowmode limits).
        if matches!(
            name,
            "FLOOD_WAIT"
                | "FLOOD_PREMIUM_WAIT"
                | "PHONE_NUMBER_FLOOD"
                | "PHONE_PASSWORD_FLOOD"
                | "WAIT_FOR_RETRY"
                | "SLOWMODE_WAIT"
        ) || name.starts_with("FLOOD_WAIT_")
            || name.starts_with("FLOOD_PREMIUM_WAIT_")
            || name.starts_with("SLOWMODE_WAIT_")
        {
            let default_secs = if matches!(name, "PHONE_NUMBER_FLOOD" | "PHONE_PASSWORD_FLOOD") {
                60
            } else {
                30
            };
            let secs = u64::from(value.unwrap_or(default_secs)).max(1);
            return TelegramError::RateLimited {
                retry_after_secs: secs,
            };
        }

        // NEVER map 401 SESSION_PASSWORD_NEEDED to NotPaired!
        match name {
            "SESSION_PASSWORD_NEEDED" => TelegramError::Other(
                "Telegram two-factor authentication (2FA) cloud password is required to complete sign-in."
                    .into(),
            ),
            "PHONE_NUMBER_BANNED" => TelegramError::Other(
                "This phone number is banned by Telegram (PHONE_NUMBER_BANNED). Contact Telegram support to appeal."
                    .into(),
            ),
            "PHONE_NUMBER_INVALID" => TelegramError::Other(
                "Invalid phone number format (PHONE_NUMBER_INVALID). Include your country code, e.g. +15551234567."
                    .into(),
            ),
            "PHONE_CODE_EXPIRED" => TelegramError::Other(
                "The Telegram login code has expired (PHONE_CODE_EXPIRED). Request a new code and try again."
                    .into(),
            ),
            "PHONE_CODE_INVALID" => TelegramError::Other(
                "Invalid Telegram login code (PHONE_CODE_INVALID). Check the code in your Telegram app or SMS and try again."
                    .into(),
            ),
            "PHONE_CODE_EMPTY" => {
                TelegramError::Other("Verification code cannot be empty.".into())
            }
            "PASSWORD_HASH_INVALID" => TelegramError::Other(
                "Incorrect Telegram 2FA cloud password (PASSWORD_HASH_INVALID). Check your password and try again."
                    .into(),
            ),
            "AUTH_TOKEN_EXPIRED" => TelegramError::Other(
                "QR login code expired (AUTH_TOKEN_EXPIRED). Click Refresh QR to generate a new code."
                    .into(),
            ),
            "AUTH_TOKEN_INVALID" => TelegramError::Other(
                "QR login code is invalid (AUTH_TOKEN_INVALID). Click Refresh QR to generate a new code."
                    .into(),
            ),
            "AUTH_RESTART" => TelegramError::Other(
                "Telegram requested restarting sign-in (AUTH_RESTART). Please start login again."
                    .into(),
            ),
            "EMAIL_UNSUPPORTED" => TelegramError::Other(
                "Telegram requires email verification for this account (EMAIL_UNSUPPORTED). Use QR login from an already signed-in Telegram app instead."
                    .into(),
            ),
            "UPDATE_APP_TO_LOGIN" => TelegramError::Other(
                "Telegram rejected phone login for this API key (UPDATE_APP_TO_LOGIN). Use QR login from your Telegram mobile app or configure custom API credentials."
                    .into(),
            ),
            "API_ID_INVALID" | "API_ID_PUBLISHED_FLOOD" => TelegramError::Other(
                "Telegram API ID or API Hash is invalid or restricted (API_ID_INVALID). Verify your custom API credentials in Settings."
                    .into(),
            ),
            "SESSION_REVOKED" => TelegramError::Other(
                "Telegram session was revoked from another device (SESSION_REVOKED). Please sign in again."
                    .into(),
            ),
            "AUTH_KEY_UNREGISTERED" => TelegramError::Other(
                "Telegram session is no longer registered (AUTH_KEY_UNREGISTERED). Please sign in again."
                    .into(),
            ),
            _ if code == 401 => TelegramError::NotPaired,
            _ => TelegramError::Other(format!("MTProto RPC error {code} ({name}): {value:?}")),
        }
    }

    fn map_invocation_error(err: InvocationError) -> TelegramError {
        match err {
            InvocationError::Rpc(rpc) => Self::map_rpc_error(rpc.code, &rpc.name, rpc.value),
            InvocationError::Read(io_err) => {
                TelegramError::Other(Self::format_network_error(&io_err.to_string()))
            }
            InvocationError::Dropped => TelegramError::Other(
                "Connection to Telegram servers was lost. Check your internet connection, VPN, or proxy settings and try again."
                    .into(),
            ),
        }
    }

    fn map_authorization_error(err: AuthorizationError) -> TelegramError {
        match err {
            AuthorizationError::Invoke(inv) => Self::map_invocation_error(inv),
            AuthorizationError::Gen(gen_err) => {
                TelegramError::Other(Self::format_network_error(&gen_err.to_string()))
            }
        }
    }

    fn assert_chat_not_hard_blocked(chat_id: i64) -> Result<()> {
        if chat_id == SERVICE_NOTIFICATIONS_CHAT_ID {
            return Err(TelegramError::Other(
                "Telegram service account 777000 is immutably blocked".into(),
            ));
        }
        Ok(())
    }

    async fn ensure_connected_client(&self) -> Result<Client> {
        let st = self.state.lock().await;
        st.client.clone().ok_or(TelegramError::NotPaired)
    }

    async fn reconnect_live_client_if_possible(&self) -> Result<Client> {
        self.abort_all_tracked_tasks();
        let (creds, session, old_client, old_bridge, expected_gen) = {
            let mut st = self.state.lock().await;
            let creds = st.creds.clone().ok_or(TelegramError::NotPaired)?;
            let session = st
                .last_session_payload
                .clone()
                .ok_or(TelegramError::NotPaired)?;
            // Drop any dead/half-closed client & proxy bridge BEFORE opening a new connection
            // so old TCP sockets never linger in CLOSE-WAIT.
            st.transport_generation = st.transport_generation.wrapping_add(1);
            let gen = st.transport_generation;
            (creds, session, st.client.take(), st.proxy_bridge.take(), gen)
        };
        if let Some(ref bridge) = old_bridge {
            bridge.abort();
        }
        drop(old_client);
        drop(old_bridge);
        let decoded = Self::decode_session_blob(&session)?;
        let (client, bridge) = Self::connect_fresh(&creds, decoded).await?;
        let mut st = self.state.lock().await;
        if st.transport_generation != expected_gen {
            if let Some(ref b) = bridge {
                b.abort();
            }
            drop(client);
            drop(bridge);
            return Err(TelegramError::Other(
                "MTProto reconnect superseded by disconnect or new session".into(),
            ));
        }
        st.client = Some(client.clone());
        st.proxy_bridge = bridge;
        Ok(client)
    }

    async fn resolve_peer(&self, client: &Client, chat_id: i64) -> Result<PackedChat> {
        Self::assert_chat_not_hard_blocked(chat_id)?;
        if let Some(peer) = self.peers.lock().await.get(&chat_id).copied() {
            return Ok(peer);
        }

        // Populate peer cache from dialogs (bounded to 100 per anti-spam rules).
        let mut iter = client.iter_dialogs();
        let mut fetched = 0usize;
        let mut found = None;
        let mut legacy_fallback = None;
        while fetched < 100 {
            match Self::with_default_telegram_timeout(iter.next())
                .await?
                .map_err(Self::map_invocation_error)?
            {
                Some(dialog) => {
                    fetched += 1;
                    let chat = dialog.chat();
                    let packed = chat.pack();
                    let canonical_id = canonical_chat_id(packed);
                    if canonical_id != SERVICE_NOTIFICATIONS_CHAT_ID {
                        self.peers.lock().await.insert(canonical_id, packed);
                        self.chat_objects
                            .lock()
                            .await
                            .insert(canonical_id, chat.clone());
                        if canonical_id == chat_id {
                            found = Some(packed);
                        } else if chat_id > 0 && legacy_fallback.is_none() && packed.id == chat_id {
                            legacy_fallback = Some(packed);
                        }
                    }
                }
                None => break,
            }
        }

        if let Some(peer) = found.or(legacy_fallback) {
            return Ok(peer);
        }

        Err(TelegramError::Other(format!(
            "MTProto peer {chat_id} not found in recent dialogs; call list_dialogs first"
        )))
    }

    #[allow(clippy::too_many_arguments)]
    fn build_mtproto_message(
        message_id: i64,
        chat_id: i64,
        sender_id: i64,
        sender_name: Option<String>,
        sender_username: Option<String>,
        outgoing: bool,
        text: String,
        timestamp_unix: i64,
        reply_to_message_id: Option<i64>,
        is_group: bool,
        is_channel: bool,
        chat_title: Option<String>,
    ) -> MtprotoMessage {
        MtprotoMessage {
            message_id,
            chat_id,
            sender_id,
            sender_name,
            sender_username,
            outgoing,
            text,
            timestamp_unix,
            reply_to_message_id,
            is_group,
            is_channel,
            chat_title,
        }
    }

    fn map_message(chat_id: i64, msg: &grammers_client::types::Message) -> MtprotoMessage {
        let chat = msg.chat();
        let (is_group, is_channel) = match &chat {
            Chat::Group(_) => (true, false),
            Chat::Channel(_) => (false, true),
            Chat::User(_) => (false, false),
        };
        let chat_title = {
            let n = chat.name().trim();
            if n.is_empty() {
                None
            } else {
                Some(n.to_string())
            }
        };
        let sender = msg.sender();
        let sender_id = sender
            .as_ref()
            .map_or(chat_id, |s| canonical_chat_id(s.pack()));
        let sender_name = sender
            .as_ref()
            .map(|c| c.name().trim().to_string())
            .filter(|s| !s.is_empty());
        let sender_username = sender
            .as_ref()
            .and_then(Chat::username)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(|u| format!("@{u}"));
        Self::build_mtproto_message(
            i64::from(msg.id()),
            chat_id,
            sender_id,
            sender_name,
            sender_username,
            msg.outgoing(),
            msg.text().to_string(),
            msg.date().timestamp(),
            msg.reply_to_message_id().map(i64::from),
            is_group,
            is_channel,
            chat_title,
        )
    }

    fn is_supported_regular_chat(chat: &Chat) -> bool {
        matches!(chat, Chat::User(_) | Chat::Group(_) | Chat::Channel(_))
    }

    fn should_forward_incoming_message(
        outgoing: bool,
        chat_id: i64,
        sender_id: i64,
        is_regular_chat: bool,
    ) -> bool {
        !outgoing
            && is_regular_chat
            && chat_id != SERVICE_NOTIFICATIONS_CHAT_ID
            && sender_id != SERVICE_NOTIFICATIONS_CHAT_ID
    }

    fn replace_listener_handle(&self, new_handle: Option<JoinHandle<()>>) {
        let mut guard = self
            .listener_handle
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if let Some(prev) = guard.take() {
            prev.abort();
        }
        *guard = new_handle;
    }

    /// Aborts any active background incoming-message listener loop.
    pub fn stop_incoming_message_listener(&self) {
        self.replace_listener_handle(None);
    }

    /// Returns `true` when a background incoming-message listener task is currently active.
    #[must_use]
    pub fn has_active_incoming_listener(&self) -> bool {
        let guard = self
            .listener_handle
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        guard.as_ref().is_some_and(|h| !h.is_finished())
    }

    /// Spawns a background update listener on the authorized `grammers` client that forwards
    /// incoming non-outgoing, non-777000, regular MTProto chat messages to the returned channel.
    pub async fn spawn_incoming_message_listener(
        &self,
    ) -> Result<mpsc::Receiver<MtprotoMessage>> {
        let client = self.ensure_connected_client().await?;
        if !client
            .is_authorized()
            .await
            .map_err(Self::map_invocation_error)?
        {
            return Err(TelegramError::NotPaired);
        }

        let (tx, rx) = mpsc::channel(INCOMING_MESSAGE_CHANNEL_CAP);
        let peers = Arc::clone(&self.peers);
        let chat_objects = Arc::clone(&self.chat_objects);
        let state_for_listener = Arc::clone(&self.state);
        let handle = tokio::spawn(async move {
            let mut drop_transport_on_exit = false;
            loop {
                let next = tokio::select! {
                    _ = tx.closed() => break,
                    res = client.next_update() => res,
                };

                match next {
                    Ok(Update::NewMessage(msg)) => {
                        let chat = msg.chat();
                        let chat_packed = chat.pack();
                        let chat_id = canonical_chat_id(chat_packed);
                        let sender = msg.sender();
                        let sender_id = sender
                            .as_ref()
                            .map_or(chat_id, |s| canonical_chat_id(s.pack()));
                        let is_regular_chat = Self::is_supported_regular_chat(&chat);
                        if !Self::should_forward_incoming_message(
                            msg.outgoing(),
                            chat_id,
                            sender_id,
                            is_regular_chat,
                        ) {
                            continue;
                        }
                        peers.lock().await.insert(chat_id, chat_packed);
                        chat_objects.lock().await.insert(chat_id, chat.clone());
                        if let Some(ref s) = sender {
                            let s_packed = s.pack();
                            let sid = canonical_chat_id(s_packed);
                            if sid != chat_id {
                                peers.lock().await.insert(sid, s_packed);
                                chat_objects.lock().await.insert(sid, s.clone());
                            }
                        }
                        let mapped = Self::map_message(chat_id, &msg);
                        if tx.send(mapped).await.is_err() {
                            break;
                        }
                    }
                    Ok(_) => continue,
                    Err(InvocationError::Dropped) => {
                        drop_transport_on_exit = true;
                        break;
                    }
                    Err(InvocationError::Read(err)) => {
                        tracing::warn!(
                            target: "dictator_liberated_telegram::grammers_live",
                            "MTProto update stream disconnected: {err}"
                        );
                        drop_transport_on_exit = true;
                        break;
                    }
                    Err(InvocationError::Rpc(rpc)) => {
                        if rpc.code == 401 {
                            tracing::info!(
                                target: "dictator_liberated_telegram::grammers_live",
                                "MTProto update stream unauthorized ({}); stopping listener",
                                rpc.name
                            );
                            drop_transport_on_exit = true;
                            break;
                        }
                        let wait_secs =
                            if rpc.name == "FLOOD_WAIT" || rpc.name == "FLOOD_PREMIUM_WAIT" {
                                u64::from(rpc.value.unwrap_or(5)).clamp(1, 60)
                            } else {
                                tracing::warn!(
                                    target: "dictator_liberated_telegram::grammers_live",
                                    "Transient MTProto update RPC error {} ({}): {:?}",
                                    rpc.code,
                                    rpc.name,
                                    rpc.value
                                );
                                1
                            };
                        tokio::select! {
                            _ = tx.closed() => break,
                            _ = tokio::time::sleep(std::time::Duration::from_secs(wait_secs)) => {}
                        }
                    }
                }
            }
            drop(client);
            if drop_transport_on_exit {
                let (old_client, old_bridge) = {
                    let mut st = state_for_listener.lock().await;
                    st.transport_generation = st.transport_generation.wrapping_add(1);
                    (st.client.take(), st.proxy_bridge.take())
                };
                if let Some(ref bridge) = old_bridge {
                    bridge.abort();
                }
                drop(old_client);
                drop(old_bridge);
            }
        });

        self.replace_listener_handle(Some(handle));
        Ok(rx)
    }

    async fn fetch_password_token(client: &Client) -> Result<PasswordToken> {
        let pw_raw = Self::with_default_telegram_timeout(
            client.invoke(&tl::functions::account::GetPassword {}),
        )
        .await?
        .map_err(Self::map_invocation_error)?;
        let tl::enums::account::Password::Password(pw) = pw_raw;
        Ok(PasswordToken::new(pw))
    }

    async fn refresh_pending_password_token(&self, client: &Client) {
        if let Ok(fresh_token) = Self::fetch_password_token(client).await {
            self.state.lock().await.pending_password_token = Some(fresh_token);
        }
    }

    /// Returns the latest pending QR login token (including rotated tokens observed during
    /// `poll_qr_login`), if a QR login session is active.
    pub async fn current_qr_login_token(&self) -> Option<QrLoginToken> {
        let st = self.state.lock().await;
        let bytes = st.pending_qr_token.as_ref()?;
        if bytes.is_empty() {
            return None;
        }
        let expires_at = st
            .pending_qr_expires_at
            .unwrap_or_else(|| Utc::now() + Duration::seconds(30));
        Some(QrLoginToken {
            token_id: hex::encode(bytes),
            qr_url: Self::encode_qr_url(bytes),
            expires_at,
        })
    }

    /// Re-requests a Telegram login code for the pending phone number, reusing the active
    /// MTProto client connection when healthy (or reconnecting transparently on drop/reset).
    pub async fn resend_login_code(&self) -> Result<PhoneCodeChallenge> {
        let (existing_client, creds, phone) = {
            let st = self.state.lock().await;
            let phone = st.pending_phone.clone().ok_or_else(|| {
                TelegramError::Other(
                    "No pending phone number to resend code to. Enter your phone number first."
                        .into(),
                )
            })?;
            let creds = st
                .creds
                .clone()
                .ok_or_else(|| TelegramError::Other("missing MTProto credentials".into()))?;
            (st.client.clone(), creds, phone)
        };

        let (client, maybe_new_bridge, token) = if let Some(client) = existing_client {
            match Self::with_telegram_timeout(
                TELEGRAM_RPC_TIMEOUT,
                client.request_login_code(&phone),
            )
            .await
            {
                Ok(Ok(tok)) => (client, None, tok),
                Ok(Err(AuthorizationError::Invoke(
                    InvocationError::Read(_) | InvocationError::Dropped,
                ))) => {
                    drop(client);
                    self.disconnect_transport().await;
                    let (fresh_client, fresh_bridge) =
                        Self::connect_fresh(&creds, Session::new()).await?;
                    let tok = Self::with_telegram_timeout(
                        TELEGRAM_RPC_TIMEOUT,
                        fresh_client.request_login_code(&phone),
                    )
                    .await?
                    .map_err(Self::map_authorization_error)?;
                    (fresh_client, Some(fresh_bridge), tok)
                }
                Ok(Err(err)) => return Err(Self::map_authorization_error(err)),
                Err(timeout_err) => {
                    drop(client);
                    self.disconnect_transport().await;
                    return Err(timeout_err);
                }
            }
        } else {
            let (fresh_client, fresh_bridge) =
                Self::connect_fresh(&creds, Session::new()).await?;
            let tok = Self::with_telegram_timeout(
                TELEGRAM_RPC_TIMEOUT,
                fresh_client.request_login_code(&phone),
            )
            .await?
            .map_err(Self::map_authorization_error)?;
            (fresh_client, Some(fresh_bridge), tok)
        };

        self.abort_all_tracked_tasks();
        let mut st = self.state.lock().await;
        st.client = Some(client);
        if let Some(bridge) = maybe_new_bridge {
            st.proxy_bridge = bridge;
        }
        st.creds = Some(creds);
        st.pending_login_token = Some(token);
        st.pending_phone = Some(phone.clone());
        st.pending_password_token = None;
        st.pending_qr_token = None;
        st.pending_qr_expires_at = None;

        Ok(PhoneCodeChallenge {
            phone,
            phone_code_hash: format!("grammers-login-{}", Utc::now().timestamp()),
            expires_at: Utc::now() + Duration::seconds(120),
        })
    }

    async fn finish_qr_authorization(
        &self,
        client: Client,
        home_dc_id: i32,
        auth: Option<tl::enums::auth::Authorization>,
    ) -> Result<MtprotoAuthStep> {
        let me = match auth {
            Some(tl::enums::auth::Authorization::SignUpRequired(_)) => {
                return Err(TelegramError::Other(
                    "Telegram account sign-up is required in an official client first".into(),
                ));
            }
            Some(tl::enums::auth::Authorization::Authorization(inner)) => {
                let u = User::from_raw(inner.user);
                client.session().set_user(u.id(), home_dc_id, u.is_bot());
                Self::with_default_telegram_timeout(client.get_me())
                    .await
                    .ok()
                    .and_then(std::result::Result::ok)
                    .unwrap_or(u)
            }
            None => {
                let u = Self::with_default_telegram_timeout(client.get_me())
                    .await?
                    .map_err(Self::map_invocation_error)?;
                client.session().set_user(u.id(), home_dc_id, u.is_bot());
                u
            }
        };

        let display_name = Self::format_user_display_name(&me);
        let avatar_data_url = Self::download_user_avatar_data_url(&client, &me).await;
        let payload = Self::export_session_payload(
            &client,
            &me,
            display_name.clone(),
            avatar_data_url.clone(),
        );
        self.abort_all_tracked_tasks();
        let mut st = self.state.lock().await;
        st.client = Some(client);
        st.last_session_payload = Some(payload.clone());
        st.self_user = Some(MtprotoAccountIdentity {
            user_id: me.id(),
            username: me.username().map(ToString::to_string),
            phone_masked: Self::mask_phone(me.phone()),
            display_name,
            avatar_data_url,
        });
        st.pending_qr_token = None;
        st.pending_qr_expires_at = None;
        st.pending_phone = None;
        st.pending_password_token = None;
        Ok(MtprotoAuthStep::Authorized(payload))
    }
}

#[async_trait]
impl MtprotoSenderDriver for LiveGrammersDriver {
    async fn start_qr_login(&self, creds: &MtprotoApiCredentials) -> Result<QrLoginToken> {
        // Drop any previous MTProto client/socket & tracked tasks before starting a new QR login flow (NORM-705).
        self.disconnect_transport().await;
        let expected_gen = self.state.lock().await.transport_generation;
        self.dialogs_seeded.store(false, Ordering::SeqCst);
        let (mut client, mut bridge) = Self::connect_fresh(creds, Session::new()).await?;
        let resp = match Self::with_telegram_timeout(
            TELEGRAM_RPC_TIMEOUT,
            client.invoke(&tl::functions::auth::ExportLoginToken {
                api_id: creds.api_id,
                api_hash: creds.api_hash.as_str().to_string(),
                except_ids: Vec::new(),
            }),
        )
        .await?
        {
            Ok(r) => r,
            Err(InvocationError::Rpc(rpc)) if rpc.name == "SESSION_PASSWORD_NEEDED" => {
                let pw_token = Self::fetch_password_token(&client).await?;
                let hint = pw_token.hint().map(ToString::to_string);
                let mut st = self.state.lock().await;
                if st.transport_generation != expected_gen {
                    if let Some(ref b) = bridge {
                        b.abort();
                    }
                    drop(client);
                    drop(bridge);
                    return Err(TelegramError::Other(
                        "QR login superseded by another session action".into(),
                    ));
                }
                st.client = Some(client);
                st.proxy_bridge = bridge;
                st.creds = Some(creds.clone());
                st.pending_qr_token = None;
                st.pending_qr_expires_at = None;
                st.pending_login_token = None;
                st.pending_phone = None;
                st.pending_password_token = Some(pw_token);
                return Ok(QrLoginToken {
                    token_id: QR_2FA_REQUIRED_TOKEN_ID.to_string(),
                    qr_url: hint.unwrap_or_default(),
                    expires_at: Utc::now() + Duration::seconds(300),
                });
            }
            Err(err) => return Err(Self::map_invocation_error(err)),
        };

        let (token_bytes, expires_unix) = match resp {
            tl::enums::auth::LoginToken::Token(tok) => (tok.token, i64::from(tok.expires)),
            tl::enums::auth::LoginToken::MigrateTo(mig) => {
                let (migrated_client, migrated_bridge) =
                    Self::connect_fresh_in_dc(creds, mig.dc_id).await?;
                let imported = Self::with_telegram_timeout(
                    TELEGRAM_RPC_TIMEOUT,
                    migrated_client
                        .invoke(&tl::functions::auth::ImportLoginToken { token: mig.token }),
                )
                .await?;
                match imported {
                    Ok(tl::enums::auth::LoginToken::Token(tok)) => {
                        if let Some(ref old_b) = bridge {
                            old_b.abort();
                        }
                        client = migrated_client;
                        bridge = migrated_bridge;
                        (tok.token, i64::from(tok.expires))
                    }
                    Ok(tl::enums::auth::LoginToken::Success(_)) => {
                        if let Some(ref old_b) = bridge {
                            old_b.abort();
                        }
                        client = migrated_client;
                        bridge = migrated_bridge;
                        (Vec::new(), (Utc::now() + Duration::seconds(30)).timestamp())
                    }
                    Ok(tl::enums::auth::LoginToken::MigrateTo(_)) => {
                        return Err(TelegramError::Other(
                            "unexpected nested DC migration during QR login".into(),
                        ));
                    }
                    Err(InvocationError::Rpc(rpc)) if rpc.name == "SESSION_PASSWORD_NEEDED" => {
                        let pw_token = Self::fetch_password_token(&migrated_client).await?;
                        let hint = pw_token.hint().map(ToString::to_string);
                        let mut st = self.state.lock().await;
                        if st.transport_generation != expected_gen {
                            if let Some(ref b) = migrated_bridge {
                                b.abort();
                            }
                            drop(migrated_client);
                            drop(migrated_bridge);
                            return Err(TelegramError::Other(
                                "QR login superseded by another session action".into(),
                            ));
                        }
                        st.client = Some(migrated_client);
                        st.proxy_bridge = migrated_bridge;
                        st.creds = Some(creds.clone());
                        st.pending_qr_token = None;
                        st.pending_qr_expires_at = None;
                        st.pending_login_token = None;
                        st.pending_phone = None;
                        st.pending_password_token = Some(pw_token);
                        return Ok(QrLoginToken {
                            token_id: QR_2FA_REQUIRED_TOKEN_ID.to_string(),
                            qr_url: hint.unwrap_or_default(),
                            expires_at: Utc::now() + Duration::seconds(300),
                        });
                    }
                    Err(err) => return Err(Self::map_invocation_error(err)),
                }
            }
            tl::enums::auth::LoginToken::Success(_) => {
                (Vec::new(), (Utc::now() + Duration::seconds(30)).timestamp())
            }
        };

        let token_id = hex::encode(&token_bytes);
        let qr_url = Self::encode_qr_url(&token_bytes);
        let expires_at = Self::compute_qr_expires_at(Utc::now(), expires_unix);

        self.abort_all_tracked_tasks();
        {
            let mut st = self.state.lock().await;
            if st.transport_generation != expected_gen {
                if let Some(ref b) = bridge {
                    b.abort();
                }
                drop(client);
                drop(bridge);
                return Err(TelegramError::Other(
                    "QR login superseded by another session action".into(),
                ));
            }
            st.client = Some(client);
            st.proxy_bridge = bridge;
            st.creds = Some(creds.clone());
            st.pending_qr_token = Some(token_bytes);
            st.pending_qr_expires_at = Some(expires_at);
            st.pending_login_token = None;
            st.pending_phone = None;
            st.pending_password_token = None;
        }
        self.spawn_qr_expiry_watchdog(expected_gen, expires_at);

        Ok(QrLoginToken {
            token_id,
            qr_url,
            expires_at,
        })
    }

    async fn poll_qr_login(&self, _token_id: &str) -> Result<MtprotoAuthStep> {
        if self
            .poll_qr_in_flight
            .compare_exchange(false, true, Ordering::SeqCst, Ordering::SeqCst)
            .is_err()
        {
            return Ok(MtprotoAuthStep::Pending);
        }
        struct PollQrInFlightGuard(Arc<AtomicBool>);
        impl Drop for PollQrInFlightGuard {
            fn drop(&mut self) {
                self.0.store(false, Ordering::SeqCst);
            }
        }
        let _in_flight_guard = PollQrInFlightGuard(Arc::clone(&self.poll_qr_in_flight));

        let (client, creds) = {
            let st = self.state.lock().await;
            let client = st
                .client
                .clone()
                .ok_or_else(|| TelegramError::Other("no active QR login session".into()))?;
            let creds = st
                .creds
                .clone()
                .ok_or_else(|| TelegramError::Other("missing MTProto credentials".into()))?;
            (client, creds)
        };

        let mut stage: &'static str = "export_login_token";
        let outcome: Result<MtprotoAuthStep> = async {
            let resp = Self::with_telegram_timeout(
                TELEGRAM_RPC_TIMEOUT,
                client.invoke(&tl::functions::auth::ExportLoginToken {
                    api_id: creds.api_id,
                    api_hash: creds.api_hash.as_str().to_string(),
                    except_ids: Vec::new(),
                }),
            )
            .await?;

            match resp {
                Ok(tl::enums::auth::LoginToken::Token(tok)) => {
                    let expires_at =
                        Self::compute_qr_expires_at(Utc::now(), i64::from(tok.expires));
                    let mut st = self.state.lock().await;
                    st.pending_qr_token = Some(tok.token);
                    st.pending_qr_expires_at = Some(expires_at);
                    Ok(MtprotoAuthStep::Pending)
                }
                Ok(tl::enums::auth::LoginToken::MigrateTo(mig)) => {
                    let migrated_dc = mig.dc_id;
                    stage = "migrate_dc_connect";
                    let (migrated_client, migrated_bridge) =
                        Self::connect_fresh_in_dc(&creds, migrated_dc).await?;
                    stage = "import_login_token";
                    let imported = Self::with_telegram_timeout(
                        TELEGRAM_RPC_TIMEOUT,
                        migrated_client
                            .invoke(&tl::functions::auth::ImportLoginToken { token: mig.token }),
                    )
                    .await?;
                    match imported {
                        Ok(tl::enums::auth::LoginToken::Success(succ)) => {
                            self.state.lock().await.proxy_bridge = migrated_bridge;
                            stage = "finish_qr_authorization";
                            self.finish_qr_authorization(
                                migrated_client,
                                migrated_dc,
                                Some(succ.authorization),
                            )
                            .await
                        }
                        Ok(tl::enums::auth::LoginToken::Token(tok)) => {
                            let expires_at =
                                Self::compute_qr_expires_at(Utc::now(), i64::from(tok.expires));
                            let mut st = self.state.lock().await;
                            st.client = Some(migrated_client);
                            st.proxy_bridge = migrated_bridge;
                            st.pending_qr_token = Some(tok.token);
                            st.pending_qr_expires_at = Some(expires_at);
                            Ok(MtprotoAuthStep::Pending)
                        }
                        Ok(tl::enums::auth::LoginToken::MigrateTo(_)) => Err(TelegramError::Other(
                            "unexpected repeated DC migration during QR login".into(),
                        )),
                        Err(InvocationError::Rpc(rpc)) if rpc.name == "SESSION_PASSWORD_NEEDED" => {
                            stage = "fetch_password_token";
                            let pw_token = Self::fetch_password_token(&migrated_client).await?;
                            let hint = pw_token.hint().map(ToString::to_string);
                            let mut st = self.state.lock().await;
                            st.client = Some(migrated_client);
                            st.proxy_bridge = migrated_bridge;
                            st.pending_qr_token = None;
                            st.pending_qr_expires_at = None;
                            st.pending_password_token = Some(pw_token);
                            Ok(MtprotoAuthStep::PasswordRequired { hint })
                        }
                        Err(InvocationError::Rpc(rpc))
                            if matches!(
                                rpc.name.as_str(),
                                "AUTH_TOKEN_EXPIRED" | "AUTH_TOKEN_INVALID"
                            ) =>
                        {
                            {
                                let mut st = self.state.lock().await;
                                st.pending_qr_token = None;
                                st.pending_qr_expires_at = None;
                            }
                            self.disconnect_transport().await;
                            Ok(MtprotoAuthStep::Expired)
                        }
                        Err(err) => Err(Self::map_invocation_error(err)),
                    }
                }
                Ok(tl::enums::auth::LoginToken::Success(succ)) => {
                    let home_dc = client.session().get_user().map(|u| u.dc).unwrap_or(2);
                    stage = "finish_qr_authorization";
                    self.finish_qr_authorization(client, home_dc, Some(succ.authorization))
                        .await
                }
                Err(InvocationError::Rpc(rpc)) if rpc.name == "SESSION_PASSWORD_NEEDED" => {
                    stage = "fetch_password_token";
                    let pw_token = Self::fetch_password_token(&client).await?;
                    let hint = pw_token.hint().map(ToString::to_string);
                    let mut st = self.state.lock().await;
                    st.pending_qr_token = None;
                    st.pending_qr_expires_at = None;
                    st.pending_password_token = Some(pw_token);
                    Ok(MtprotoAuthStep::PasswordRequired { hint })
                }
                Err(InvocationError::Rpc(rpc))
                    if matches!(
                        rpc.name.as_str(),
                        "AUTH_TOKEN_EXPIRED" | "AUTH_TOKEN_INVALID"
                    ) =>
                {
                    {
                        let mut st = self.state.lock().await;
                        st.pending_qr_token = None;
                        st.pending_qr_expires_at = None;
                    }
                    self.disconnect_transport().await;
                    Ok(MtprotoAuthStep::Expired)
                }
                Err(err) => Err(Self::map_invocation_error(err)),
            }
        }
        .await;

        if let Err(ref err) = outcome {
            if Self::is_transport_disconnect_error(err) {
                tracing::warn!(
                    target: "dictator_liberated_telegram::grammers_live",
                    stage,
                    "MTProto poll_qr_login transport error; aborting tasks and closing transport to prevent CLOSE-WAIT socket leak: {err}"
                );
                self.disconnect_transport().await;
            }
        }

        outcome
    }

    async fn send_login_code(
        &self,
        creds: &MtprotoApiCredentials,
        phone: &str,
    ) -> Result<PhoneCodeChallenge> {
        self.disconnect_transport().await;
        let expected_gen = self.state.lock().await.transport_generation;
        self.dialogs_seeded.store(false, Ordering::SeqCst);
        let (client, bridge) = Self::connect_fresh(creds, Session::new()).await?;
        let token = Self::with_telegram_timeout(
            TELEGRAM_RPC_TIMEOUT,
            client.request_login_code(phone),
        )
        .await?
        .map_err(Self::map_authorization_error)?;

        self.abort_all_tracked_tasks();
        let mut st = self.state.lock().await;
        if st.transport_generation != expected_gen {
            if let Some(ref b) = bridge {
                b.abort();
            }
            drop(client);
            drop(bridge);
            return Err(TelegramError::Other(
                "Phone login superseded by another session action".into(),
            ));
        }
        st.client = Some(client);
        st.proxy_bridge = bridge;
        st.creds = Some(creds.clone());
        st.pending_login_token = Some(token);
        st.pending_phone = Some(phone.to_string());
        st.pending_password_token = None;
        st.pending_qr_token = None;
        st.pending_qr_expires_at = None;

        Ok(PhoneCodeChallenge {
            phone: phone.to_string(),
            phone_code_hash: format!("grammers-login-{}", Utc::now().timestamp()),
            expires_at: Utc::now() + Duration::seconds(120),
        })
    }

    async fn sign_in_code(
        &self,
        _creds: &MtprotoApiCredentials,
        _phone: &str,
        _phone_code_hash: &str,
        code: &str,
    ) -> Result<MtprotoAuthStep> {
        let (client, login_token) = {
            let mut st = self.state.lock().await;
            let client = st
                .client
                .clone()
                .ok_or_else(|| TelegramError::Other("no active phone login session".into()))?;
            let token = st
                .pending_login_token
                .take()
                .ok_or_else(|| TelegramError::Other("no pending login code token".into()))?;
            (client, token)
        };

        let sign_in_res = match Self::with_telegram_timeout(
            TELEGRAM_RPC_TIMEOUT,
            client.sign_in(&login_token, code.trim()),
        )
        .await
        {
                Ok(res) => res,
                Err(err) => {
                    self.state.lock().await.pending_login_token = Some(login_token);
                    return Err(err);
                }
            };

        match sign_in_res {
            Ok(user) => {
                let display_name = Self::format_user_display_name(&user);
                let avatar_data_url = Self::download_user_avatar_data_url(&client, &user).await;
                let payload = Self::export_session_payload(
                    &client,
                    &user,
                    display_name.clone(),
                    avatar_data_url.clone(),
                );
                let mut st = self.state.lock().await;
                st.pending_phone = None;
                st.last_session_payload = Some(payload.clone());
                st.self_user = Some(MtprotoAccountIdentity {
                    user_id: user.id(),
                    username: user.username().map(ToString::to_string),
                    phone_masked: Self::mask_phone(user.phone()),
                    display_name,
                    avatar_data_url,
                });
                Ok(MtprotoAuthStep::Authorized(payload))
            }
            Err(SignInError::PasswordRequired(pw_token)) => {
                let hint = pw_token.hint().map(ToString::to_string);
                let mut st = self.state.lock().await;
                st.pending_phone = None;
                st.pending_password_token = Some(pw_token);
                Ok(MtprotoAuthStep::PasswordRequired { hint })
            }
            Err(SignInError::InvalidCode) => {
                self.state.lock().await.pending_login_token = Some(login_token);
                Err(TelegramError::Other(
                    "Invalid Telegram login code. Check the code in your Telegram app or SMS and try again."
                        .into(),
                ))
            }
            Err(SignInError::SignUpRequired { .. }) => Err(TelegramError::Other(
                "Telegram account sign-up is required in an official client first".into(),
            )),
            Err(SignInError::InvalidPassword) => Err(TelegramError::Other(
                "Incorrect Telegram 2FA cloud password. Please check your password and try again."
                    .into(),
            )),
            Err(SignInError::Other(inv)) => {
                let is_transport_err = matches!(
                    &inv,
                    InvocationError::Read(_) | InvocationError::Dropped
                );
                let should_discard = matches!(
                    &inv,
                    InvocationError::Rpc(rpc)
                        if matches!(
                            rpc.name.as_str(),
                            "PHONE_CODE_EXPIRED" | "AUTH_RESTART" | "PHONE_NUMBER_BANNED"
                        )
                );
                if !should_discard {
                    self.state.lock().await.pending_login_token = Some(login_token);
                }
                if is_transport_err {
                    drop(client);
                    self.disconnect_transport().await;
                }
                Err(Self::map_invocation_error(inv))
            }
        }
    }

    async fn verify_2fa_password(&self, password: &str) -> Result<MtprotoSessionPayload> {
        let (client, maybe_pw_token) = {
            let mut st = self.state.lock().await;
            let client = st
                .client
                .clone()
                .ok_or_else(|| TelegramError::Other("no active 2FA session".into()))?;
            let pw_token = st.pending_password_token.take();
            (client, pw_token)
        };

        // SRP tokens are single-use / salt-bound in Telegram; if missing (e.g. after a previous
        // transient failure), transparently fetch a fresh token before checking the password.
        let pw_token = match maybe_pw_token {
            Some(tok) => tok,
            None => Self::fetch_password_token(&client).await?,
        };

        let check_res = match Self::with_telegram_timeout(
            TELEGRAM_RPC_TIMEOUT,
            client.check_password(pw_token, password.as_bytes()),
        )
        .await
        {
            Ok(res) => res,
            Err(timeout_err) => {
                self.refresh_pending_password_token(&client).await;
                return Err(timeout_err);
            }
        };

        match check_res {
            Ok(user) => {
                let display_name = Self::format_user_display_name(&user);
                let avatar_data_url = Self::download_user_avatar_data_url(&client, &user).await;
                let payload = Self::export_session_payload(
                    &client,
                    &user,
                    display_name.clone(),
                    avatar_data_url.clone(),
                );
                let mut st = self.state.lock().await;
                st.pending_phone = None;
                st.last_session_payload = Some(payload.clone());
                st.self_user = Some(MtprotoAccountIdentity {
                    user_id: user.id(),
                    username: user.username().map(ToString::to_string),
                    phone_masked: Self::mask_phone(user.phone()),
                    display_name,
                    avatar_data_url,
                });
                Ok(payload)
            }
            Err(SignInError::InvalidPassword) => {
                self.refresh_pending_password_token(&client).await;
                Err(TelegramError::Other(
                    "Incorrect Telegram 2FA cloud password. Please check your password and try again."
                        .into(),
                ))
            }
            Err(SignInError::Other(inv)) => {
                let is_transport_err = matches!(
                    &inv,
                    InvocationError::Read(_) | InvocationError::Dropped
                );
                if is_transport_err {
                    drop(client);
                    self.disconnect_transport().await;
                } else {
                    self.refresh_pending_password_token(&client).await;
                }
                Err(Self::map_invocation_error(inv))
            }
            Err(other) => {
                self.refresh_pending_password_token(&client).await;
                Err(TelegramError::Other(other.to_string()))
            }
        }
    }

    async fn restore_session(
        &self,
        creds: &MtprotoApiCredentials,
        session: &MtprotoSessionPayload,
    ) -> Result<MtprotoAccountIdentity> {
        self.disconnect_transport().await;
        let expected_gen = self.state.lock().await.transport_generation;
        self.dialogs_seeded.store(false, Ordering::SeqCst);
        let decoded = Self::decode_session_blob(session)?;
        let (client, bridge) = Self::connect_fresh(creds, decoded).await?;
        if !Self::with_default_telegram_timeout(client.is_authorized())
            .await?
            .map_err(Self::map_invocation_error)?
        {
            if let Some(ref b) = bridge {
                b.abort();
            }
            drop(client);
            drop(bridge);
            return Err(TelegramError::NotPaired);
        }
        let me = Self::with_default_telegram_timeout(client.get_me())
            .await?
            .map_err(Self::map_invocation_error)?;
        let display_name =
            Self::format_user_display_name(&me).or_else(|| session.display_name.clone());
        let avatar_data_url = match Self::download_user_avatar_data_url(&client, &me).await {
            Some(url) => Some(url),
            None => session.avatar_data_url.clone(),
        };
        let identity = MtprotoAccountIdentity {
            user_id: me.id(),
            username: me.username().map(ToString::to_string),
            phone_masked: Self::mask_phone(me.phone()),
            display_name,
            avatar_data_url,
        };

        self.abort_all_tracked_tasks();
        let mut st = self.state.lock().await;
        if st.transport_generation != expected_gen {
            if let Some(ref b) = bridge {
                b.abort();
            }
            drop(client);
            drop(bridge);
            return Err(TelegramError::Other(
                "Session restore superseded by another session action".into(),
            ));
        }
        st.client = Some(client);
        st.proxy_bridge = bridge;
        st.creds = Some(creds.clone());
        st.last_session_payload = Some(session.clone());
        st.self_user = Some(identity.clone());
        Ok(identity)
    }

    async fn log_out(&self) -> Result<()> {
        self.abort_all_tracked_tasks();
        let (client, bridge) = {
            let mut st = self.state.lock().await;
            st.transport_generation = st.transport_generation.wrapping_add(1);
            st.pending_login_token = None;
            st.pending_phone = None;
            st.pending_password_token = None;
            st.pending_qr_token = None;
            st.pending_qr_expires_at = None;
            st.last_session_payload = None;
            st.self_user = None;
            (st.client.take(), st.proxy_bridge.take())
        };
        self.peers.lock().await.clear();
        self.chat_objects.lock().await.clear();
        self.chat_avatars.lock().await.clear();
        self.dialogs_seeded.store(false, Ordering::SeqCst);
        if let Some(c) = client {
            let _ = tokio::time::timeout(std::time::Duration::from_secs(3), c.sign_out()).await;
            drop(c);
        }
        if let Some(ref b) = bridge {
            b.abort();
        }
        drop(bridge);
        Ok(())
    }

    async fn list_dialogs(&self, limit: usize) -> Result<Vec<MtprotoDialog>> {
        let client = self.ensure_connected_client().await?;
        let capped = limit.min(100);
        let mut iter = client.iter_dialogs();
        let mut out = Vec::with_capacity(capped.min(32));

        while out.len() < capped {
            let next_dialog = self
                .disconnect_on_transport_error(
                    Self::with_default_telegram_timeout(iter.next())
                        .await
                        .and_then(|r| r.map_err(Self::map_invocation_error)),
                )
                .await?;
            match next_dialog {
                Some(dialog) => {
                    let chat = dialog.chat();
                    let packed = chat.pack();
                    let chat_id = canonical_chat_id(packed);
                    if chat_id == SERVICE_NOTIFICATIONS_CHAT_ID {
                        continue;
                    }
                    self.peers.lock().await.insert(chat_id, packed);
                    self.chat_objects.lock().await.insert(chat_id, chat.clone());
                    let (is_user, is_group, is_channel, is_contact, is_bot) = match chat {
                        Chat::User(user) => {
                            let contact = user.raw.contact || user.raw.mutual_contact;
                            (true, false, false, contact, user.is_bot())
                        }
                        Chat::Group(_) => (false, true, false, false, false),
                        Chat::Channel(_) => (false, false, true, false, false),
                    };
                    let chat_type =
                        classify_chat_type(is_user, is_group, is_channel, is_contact, is_bot, false);
                    let (unread_count, folder_id) = match &dialog.raw {
                        tl::enums::Dialog::Dialog(d) => (d.unread_count.max(0) as u32, d.folder_id),
                        tl::enums::Dialog::Folder(f) => {
                            let tl::enums::Folder::Folder(inner) = &f.folder;
                            (0, Some(inner.id))
                        }
                    };
                    out.push(MtprotoDialog {
                        chat_id,
                        title: chat.name().to_string(),
                        username: chat.username().map(ToString::to_string),
                        unread_count,
                        folder_id,
                        is_secret_chat: false,
                        is_channel,
                        is_group,
                        is_user,
                        is_contact,
                        is_bot,
                        chat_type,
                        topics: Vec::new(),
                    });
                }
                None => break,
            }
        }
        self.dialogs_seeded.store(true, Ordering::SeqCst);
        Ok(out)
    }

    async fn get_chat_info(&self, chat_id: i64) -> Result<Option<MtprotoDialog>> {
        if chat_id == SERVICE_NOTIFICATIONS_CHAT_ID {
            return Ok(None);
        }
        if let Some(chat) = self.chat_objects.lock().await.get(&chat_id).cloned() {
            let (is_user, is_group, is_channel, is_contact, is_bot) = match &chat {
                Chat::User(user) => {
                    let contact = user.raw.contact || user.raw.mutual_contact;
                    (true, false, false, contact, user.is_bot())
                }
                Chat::Group(_) => (false, true, false, false, false),
                Chat::Channel(_) => (false, false, true, false, false),
            };
            let chat_type =
                classify_chat_type(is_user, is_group, is_channel, is_contact, is_bot, false);
            return Ok(Some(MtprotoDialog {
                chat_id,
                title: chat.name().to_string(),
                username: chat.username().map(ToString::to_string),
                unread_count: 0,
                folder_id: None,
                is_secret_chat: false,
                is_channel,
                is_group,
                is_user,
                is_contact,
                is_bot,
                chat_type,
                topics: Vec::new(),
            }));
        }
        let dialogs = self.list_dialogs(100).await?;
        if let Some(d) = dialogs.into_iter().find(|d| d.chat_id == chat_id) {
            return Ok(Some(d));
        }
        let contacts = self.list_contacts(500).await?;
        Ok(contacts
            .into_iter()
            .find(|c| c.user_id == chat_id)
            .map(|c| MtprotoDialog {
                chat_id: c.user_id,
                title: c.first_name,
                username: c.username,
                unread_count: 0,
                folder_id: None,
                is_secret_chat: false,
                is_channel: false,
                is_group: false,
                is_user: true,
                is_contact: true,
                is_bot: false,
                chat_type: "contact".into(),
                topics: Vec::new(),
            }))
    }

    async fn cached_avatar_data_url(&self, chat_id: i64) -> Option<String> {
        let mut guard = self.chat_avatars.lock().await;
        guard.get(&chat_id).cloned().flatten()
    }

    async fn get_peer_preview(&self, chat_id: i64) -> Result<Option<MtprotoPeerPreview>> {
        if chat_id == SERVICE_NOTIFICATIONS_CHAT_ID {
            return Ok(None);
        }
        let client = self.ensure_connected_client().await?;
        let mut maybe_chat = self.chat_objects.lock().await.get(&chat_id).cloned();
        if maybe_chat.is_none() {
            let scan_fut = async {
                let mut iter = client.iter_dialogs();
                let mut scanned = 0usize;
                while scanned < 100 {
                    match iter.next().await {
                        Ok(Some(dialog)) => {
                            scanned += 1;
                            let c = dialog.chat();
                            let packed = c.pack();
                            let cid = canonical_chat_id(packed);
                            if cid == SERVICE_NOTIFICATIONS_CHAT_ID {
                                continue;
                            }
                            self.peers.lock().await.insert(cid, packed);
                            self.chat_objects.lock().await.insert(cid, c.clone());
                            if cid == chat_id {
                                return Some(c.clone());
                            }
                        }
                        _ => break,
                    }
                }
                None
            };
            maybe_chat = tokio::time::timeout(TELEGRAM_PREVIEW_SCAN_TIMEOUT, scan_fut)
                .await
                .ok()
                .flatten();
        }
        let Some(chat) = maybe_chat else {
            return Ok(None);
        };
        let avatar_data_url = self.cached_or_fetch_avatar_data_url(&client, &chat).await;
        let username = chat
            .username()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(|u| format!("@{u}"));
        let display_name = {
            let n = chat.name().trim();
            if !n.is_empty() {
                n.to_string()
            } else if let Some(ref handle) = username {
                handle.clone()
            } else {
                format!("Chat {chat_id}")
            }
        };
        Ok(Some(MtprotoPeerPreview {
            chat_id,
            display_name,
            username,
            avatar_data_url,
            is_group: matches!(chat, Chat::Group(_)),
        }))
    }

    async fn resolve_username(&self, username: &str) -> Result<Option<MtprotoPeerPreview>> {
        let clean = username.trim().trim_start_matches('@');
        if clean.is_empty() {
            return Ok(None);
        }
        // Fast path: check cached chats first (0ms hit for previously resolved or dialog chats).
        let cached_chat = {
            let guard = self.chat_objects.lock().await;
            let hit = guard
                .values()
                .find(|c| {
                    canonical_chat_id(c.pack()) != SERVICE_NOTIFICATIONS_CHAT_ID
                        && c.username()
                            .map(str::trim)
                            .is_some_and(|u| u.eq_ignore_ascii_case(clean))
                })
                .cloned();
            hit
        };
        if let Some(chat) = cached_chat {
            let cid = canonical_chat_id(chat.pack());
            let cached_avatar = {
                let mut guard = self.chat_avatars.lock().await;
                guard.get(&cid).cloned()
            };
            let avatar_data_url = match cached_avatar {
                Some(hit) => hit,
                None => match self.ensure_connected_client().await {
                    Ok(client) => self.cached_or_fetch_avatar_data_url(&client, &chat).await,
                    Err(_) => None,
                },
            };
            let display_name = {
                let n = chat.name().trim();
                if n.is_empty() {
                    format!("@{clean}")
                } else {
                    n.to_string()
                }
            };
            let resolved_username = chat
                .username()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(|u| format!("@{u}"))
                .or_else(|| Some(format!("@{clean}")));
            return Ok(Some(MtprotoPeerPreview {
                chat_id: cid,
                display_name,
                username: resolved_username,
                avatar_data_url,
                is_group: matches!(chat, Chat::Group(_)),
            }));
        }

        let mut client = self.ensure_connected_client().await?;
        let first_attempt =
            Self::with_default_telegram_timeout(client.resolve_username(clean)).await;
        let chat_opt = match first_attempt {
            Ok(Ok(opt)) => opt,
            Ok(Err(InvocationError::Read(_) | InvocationError::Dropped)) => {
                client = self.reconnect_live_client_if_possible().await?;
                Self::with_default_telegram_timeout(client.resolve_username(clean))
                    .await?
                    .map_err(Self::map_invocation_error)?
            }
            Err(TelegramError::Other(ref msg)) if msg.contains("Timed out") => {
                client = self.reconnect_live_client_if_possible().await?;
                Self::with_default_telegram_timeout(client.resolve_username(clean))
                    .await?
                    .map_err(Self::map_invocation_error)?
            }
            Ok(Err(inv)) => return Err(Self::map_invocation_error(inv)),
            Err(err) => return Err(err),
        };
        let Some(chat) = chat_opt else {
            return Ok(None);
        };
        let packed = chat.pack();
        let cid = canonical_chat_id(packed);
        if cid == SERVICE_NOTIFICATIONS_CHAT_ID {
            return Ok(None);
        }
        self.peers.lock().await.insert(cid, packed);
        self.chat_objects.lock().await.insert(cid, chat.clone());
        let avatar_data_url = self.cached_or_fetch_avatar_data_url(&client, &chat).await;
        let display_name = {
            let n = chat.name().trim();
            if n.is_empty() {
                format!("@{clean}")
            } else {
                n.to_string()
            }
        };
        let resolved_username = chat
            .username()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(|u| format!("@{u}"))
            .or_else(|| Some(format!("@{clean}")));
        Ok(Some(MtprotoPeerPreview {
            chat_id: cid,
            display_name,
            username: resolved_username,
            avatar_data_url,
            is_group: matches!(chat, Chat::Group(_)),
        }))
    }

    async fn list_contacts(&self, limit: usize) -> Result<Vec<MtprotoContact>> {
        let client = self.ensure_connected_client().await?;
        let capped = limit.min(500);
        let raw = self
            .disconnect_on_transport_error(
                Self::with_default_telegram_timeout(
                    client.invoke(&tl::functions::contacts::GetContacts { hash: 0 }),
                )
                .await
                .and_then(|r| r.map_err(Self::map_invocation_error)),
            )
            .await?;

        let mut out = Vec::new();
        if let tl::enums::contacts::Contacts::Contacts(c) = raw {
            for user_enum in c.users {
                if out.len() >= capped {
                    break;
                }
                if let tl::enums::User::User(ref u) = user_enum {
                    if u.id == SERVICE_NOTIFICATIONS_CHAT_ID {
                        continue;
                    }
                    let first_name = u.first_name.clone().unwrap_or_default();
                    let last_name = u.last_name.clone();
                    let username = u.username.clone();
                    let phone_masked = Self::mask_phone(u.phone.as_deref());
                    let wrapped_user = User::from_raw(user_enum);
                    let chat = Chat::User(wrapped_user);
                    let packed = chat.pack();
                    let cid = canonical_chat_id(packed);
                    self.peers.lock().await.insert(cid, packed);
                    self.chat_objects.lock().await.insert(cid, chat);
                    out.push(MtprotoContact {
                        user_id: cid,
                        first_name,
                        last_name,
                        username,
                        phone_masked,
                    });
                }
            }
        }
        Ok(out)
    }

    async fn search_chats(&self, query: &str, limit: usize) -> Result<Vec<MtprotoDialog>> {
        let needle = query.trim().to_ascii_lowercase();
        let needle_no_at = needle.trim_start_matches('@');
        if needle_no_at.is_empty() {
            return Ok(Vec::new());
        }
        let capped = limit.clamp(1, 25);
        let mut ranked: Vec<(u8, MtprotoDialog)> = Vec::new();
        let mut seen = std::collections::HashSet::new();

        let score_match = |title: &str, username: Option<&str>, chat_id: i64| -> Option<u8> {
            let title_l = title.to_ascii_lowercase();
            let user_l = username
                .unwrap_or("")
                .trim_start_matches('@')
                .to_ascii_lowercase();
            let id_s = chat_id.to_string();
            if id_s == needle_no_at
                || (!user_l.is_empty() && user_l == needle_no_at)
                || title_l == needle_no_at
            {
                Some(0)
            } else if title_l.starts_with(needle_no_at)
                || (!user_l.is_empty() && user_l.starts_with(needle_no_at))
            {
                Some(1)
            } else if title_l.contains(needle_no_at)
                || (!user_l.is_empty() && user_l.contains(needle_no_at))
                || id_s.contains(needle_no_at)
            {
                Some(2)
            } else {
                None
            }
        };

        // 1. Seed recent dialogs once per session so private groups/supergroups are always searchable.
        if !self.dialogs_seeded.load(Ordering::SeqCst) {
            let _ = self.list_dialogs(100).await;
        }
        let cached_chats: Vec<Chat> = self.chat_objects.lock().await.values().cloned().collect();
        for chat in cached_chats {
            let chat_id = canonical_chat_id(chat.pack());
            if chat_id == SERVICE_NOTIFICATIONS_CHAT_ID || !seen.insert(chat_id) {
                continue;
            }
            let title = chat.name().to_string();
            let username = chat.username().map(ToString::to_string);
            if let Some(r) = score_match(&title, username.as_deref(), chat_id) {
                let (is_user, is_group, is_channel, is_contact, is_bot) = match chat {
                    Chat::User(user) => {
                        let contact = user.raw.contact || user.raw.mutual_contact;
                        (true, false, false, contact, user.is_bot())
                    }
                    Chat::Group(_) => (false, true, false, false, false),
                    Chat::Channel(_) => (false, false, true, false, false),
                };
                let chat_type =
                    classify_chat_type(is_user, is_group, is_channel, is_contact, is_bot, false);
                ranked.push((
                    r,
                    MtprotoDialog {
                        chat_id,
                        title,
                        username,
                        unread_count: 0,
                        folder_id: None,
                        is_secret_chat: false,
                        is_channel,
                        is_group,
                        is_user,
                        is_contact,
                        is_bot,
                        chat_type,
                        topics: Vec::new(),
                    },
                ));
            }
        }

        // 2. Also query Telegram server-side contacts.search for chats beyond recent dialogs,
        //    caching every returned peer/chat under its canonical ID so follow-up calls succeed.
        if ranked.len() < capped && needle_no_at.len() >= 2 {
            if let Ok(client) = self.ensure_connected_client().await {
                if let Ok(Ok(tl::enums::contacts::Found::Found(found))) =
                    Self::with_default_telegram_timeout(client.invoke(
                        &tl::functions::contacts::Search {
                            q: needle_no_at.to_string(),
                            limit: capped as i32,
                        },
                    ))
                    .await
                {
                    for user_enum in found.users {
                        if let tl::enums::User::User(ref u) = user_enum {
                            let packed = PackedChat {
                                ty: if u.bot {
                                    PackedType::Bot
                                } else {
                                    PackedType::User
                                },
                                id: u.id,
                                access_hash: u.access_hash,
                            };
                            let chat_id = canonical_chat_id(packed);
                            if chat_id == SERVICE_NOTIFICATIONS_CHAT_ID || !seen.insert(chat_id) {
                                continue;
                            }
                            let full_name = [
                                u.first_name.as_deref().unwrap_or("").trim(),
                                u.last_name.as_deref().unwrap_or("").trim(),
                            ]
                            .into_iter()
                            .filter(|s| !s.is_empty())
                            .collect::<Vec<_>>()
                            .join(" ");
                            let username = u.username.clone();
                            let title = if full_name.is_empty() {
                                username.clone().unwrap_or_else(|| chat_id.to_string())
                            } else {
                                full_name
                            };
                            let is_contact = u.contact || u.mutual_contact;
                            let is_bot = u.bot;
                            let chat_type =
                                classify_chat_type(true, false, false, is_contact, is_bot, false);
                            let r =
                                score_match(&title, username.as_deref(), chat_id).unwrap_or(3);
                            let chat = Chat::User(User::from_raw(user_enum));
                            self.peers.lock().await.insert(chat_id, packed);
                            self.chat_objects.lock().await.insert(chat_id, chat);
                            ranked.push((
                                r,
                                MtprotoDialog {
                                    chat_id,
                                    title,
                                    username,
                                    unread_count: 0,
                                    folder_id: None,
                                    is_secret_chat: false,
                                    is_channel: false,
                                    is_group: false,
                                    is_user: true,
                                    is_contact,
                                    is_bot,
                                    chat_type,
                                    topics: Vec::new(),
                                },
                            ));
                        }
                    }
                    for chat_enum in found.chats {
                        match chat_enum {
                            tl::enums::Chat::Chat(ref c) => {
                                let packed = PackedChat {
                                    ty: PackedType::Chat,
                                    id: c.id,
                                    access_hash: None,
                                };
                                let chat_id = canonical_chat_id(packed);
                                if chat_id == SERVICE_NOTIFICATIONS_CHAT_ID || !seen.insert(chat_id)
                                {
                                    continue;
                                }
                                let title = c.title.clone();
                                let r = score_match(&title, None, chat_id).unwrap_or(3);
                                let chat = Chat::from_raw(chat_enum);
                                self.peers.lock().await.insert(chat_id, packed);
                                self.chat_objects.lock().await.insert(chat_id, chat);
                                ranked.push((
                                    r,
                                    MtprotoDialog {
                                        chat_id,
                                        title,
                                        username: None,
                                        unread_count: 0,
                                        folder_id: None,
                                        is_secret_chat: false,
                                        is_channel: false,
                                        is_group: true,
                                        is_user: false,
                                        is_contact: false,
                                        is_bot: false,
                                        chat_type: "group".into(),
                                        topics: Vec::new(),
                                    },
                                ));
                            }
                            tl::enums::Chat::Channel(ref ch) => {
                                let packed_ty = if ch.megagroup {
                                    PackedType::Megagroup
                                } else if ch.gigagroup {
                                    PackedType::Gigagroup
                                } else {
                                    PackedType::Broadcast
                                };
                                let packed = PackedChat {
                                    ty: packed_ty,
                                    id: ch.id,
                                    access_hash: ch.access_hash,
                                };
                                let chat_id = canonical_chat_id(packed);
                                if chat_id == SERVICE_NOTIFICATIONS_CHAT_ID || !seen.insert(chat_id)
                                {
                                    continue;
                                }
                                let is_group = ch.megagroup || !ch.broadcast;
                                let is_channel = !is_group;
                                let chat_type = classify_chat_type(
                                    false, is_group, is_channel, false, false, false,
                                );
                                let title = ch.title.clone();
                                let username = ch.username.clone();
                                let r = score_match(&title, username.as_deref(), chat_id)
                                    .unwrap_or(3);
                                let chat = Chat::from_raw(chat_enum);
                                self.peers.lock().await.insert(chat_id, packed);
                                self.chat_objects.lock().await.insert(chat_id, chat);
                                ranked.push((
                                    r,
                                    MtprotoDialog {
                                        chat_id,
                                        title,
                                        username,
                                        unread_count: 0,
                                        folder_id: None,
                                        is_secret_chat: false,
                                        is_channel,
                                        is_group,
                                        is_user: false,
                                        is_contact: false,
                                        is_bot: false,
                                        chat_type,
                                        topics: Vec::new(),
                                    },
                                ));
                            }
                            _ => {}
                        }
                    }
                }
            }
        }

        ranked.sort_by_key(|(r, _)| *r);
        Ok(ranked.into_iter().take(capped).map(|(_, d)| d).collect())
    }

    async fn get_saved_messages(&self, limit: usize) -> Result<Vec<MtprotoMessage>> {
        let client = self.ensure_connected_client().await?;
        let me = client.get_me().await.map_err(Self::map_invocation_error)?;
        let self_chat = me.pack();
        let self_id = canonical_chat_id(self_chat);
        self.peers.lock().await.insert(self_id, self_chat);

        let capped = limit.clamp(1, 100);
        let mut iter = client.iter_messages(self_chat).limit(capped);
        let mut out = Vec::with_capacity(capped.min(32));
        while let Some(msg) = iter.next().await.map_err(Self::map_invocation_error)? {
            out.push(Self::map_message(self_id, &msg));
        }
        Ok(out)
    }

    async fn read_messages(
        &self,
        chat_id: i64,
        limit: usize,
        query: Option<&str>,
    ) -> Result<Vec<MtprotoMessage>> {
        Self::assert_chat_not_hard_blocked(chat_id)?;
        let client = self.ensure_connected_client().await?;
        let peer = self.resolve_peer(&client, chat_id).await?;
        let canonical_id = canonical_chat_id(peer);
        let capped = limit.clamp(1, 100);
        let mut out = Vec::with_capacity(capped.min(32));

        if let Some(q) = query.map(str::trim).filter(|s| !s.is_empty()) {
            let mut iter = client.search_messages(peer).query(q).limit(capped);
            while let Some(msg) = iter.next().await.map_err(Self::map_invocation_error)? {
                out.push(Self::map_message(canonical_id, &msg));
            }
        } else {
            let mut iter = client.iter_messages(peer).limit(capped);
            while let Some(msg) = iter.next().await.map_err(Self::map_invocation_error)? {
                out.push(Self::map_message(canonical_id, &msg));
            }
        }
        Ok(out)
    }

    async fn list_group_members(
        &self,
        chat_id: i64,
        query: Option<&str>,
        limit: usize,
    ) -> Result<Vec<MtprotoGroupMember>> {
        Self::assert_chat_not_hard_blocked(chat_id)?;
        let client = self.ensure_connected_client().await?;
        let peer = self.resolve_peer(&client, chat_id).await?;
        let capped = limit.clamp(1, 200);
        let q_lower = query
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(|s| s.to_lowercase());
        let scan_limit = if q_lower.is_some() {
            capped.max(250)
        } else {
            capped
        };

        let mut iter = client.iter_participants(peer);
        let mut out = Vec::with_capacity(capped.min(32));
        let mut scanned = 0usize;
        while scanned < scan_limit {
            let Some(participant) = iter.next().await.map_err(Self::map_invocation_error)? else {
                break;
            };
            scanned += 1;
            let user = participant.user;
            let user_packed = user.pack();
            let user_id = canonical_chat_id(user_packed);
            if user_id == SERVICE_NOTIFICATIONS_CHAT_ID {
                continue;
            }
            self.peers.lock().await.insert(user_id, user_packed);
            let first_name = user.first_name().to_string();
            let last_name = user.last_name().map(ToString::to_string);
            let display_name = match &last_name {
                Some(last) if !last.trim().is_empty() => format!("{first_name} {last}"),
                _ => {
                    if first_name.trim().is_empty() {
                        format!("User {user_id}")
                    } else {
                        first_name.clone()
                    }
                }
            };
            let username = user.username().map(ToString::to_string);
            if let Some(ref q) = q_lower {
                let matched = display_name.to_lowercase().contains(q)
                    || first_name.to_lowercase().contains(q)
                    || last_name
                        .as_deref()
                        .is_some_and(|l| l.to_lowercase().contains(q))
                    || username
                        .as_deref()
                        .is_some_and(|u| u.to_lowercase().contains(q));
                if !matched {
                    continue;
                }
            }
            let role = match participant.role {
                grammers_client::types::participant::Role::Creator(_) => "creator",
                grammers_client::types::participant::Role::Admin(_) => "admin",
                grammers_client::types::participant::Role::User(_) => "member",
                grammers_client::types::participant::Role::Left(_) => "left",
                grammers_client::types::participant::Role::Banned(_) => "banned",
                _ => "member",
            }
            .to_string();
            out.push(MtprotoGroupMember {
                user_id,
                first_name,
                last_name,
                display_name,
                username,
                role,
                is_bot: user.is_bot(),
            });
            if out.len() >= capped {
                break;
            }
        }
        Ok(out)
    }

    async fn send_personal_message(
        &self,
        chat_id: i64,
        text: &str,
        reply_to_message_id: Option<i64>,
    ) -> Result<i64> {
        Self::assert_chat_not_hard_blocked(chat_id)?;
        let client = self.ensure_connected_client().await?;
        let peer = self.resolve_peer(&client, chat_id).await?;
        let started_at_unix = Utc::now().timestamp();
        let (expected_plain, _) = parse_telegram_mentions(text);
        let mut input = {
            let peers_guard = self.peers.lock().await;
            build_input_message_with_mentions_and_peers(text, &peers_guard)
        };
        if let Some(reply_id) = reply_to_message_id.and_then(|id| i32::try_from(id).ok()) {
            input = input.reply_to(Some(reply_id));
        }
        match tokio::time::timeout(TELEGRAM_SEND_TIMEOUT, client.send_message(peer, input)).await {
            Ok(Ok(sent)) => Ok(i64::from(sent.id())),
            Ok(Err(inv)) => {
                let mapped = Self::map_invocation_error(inv);
                self.disconnect_on_transport_error(Err(mapped)).await
            }
            Err(_) => {
                let expected_trimmed = expected_plain.trim();
                let verify_fut = async {
                    let mut iter = client.iter_messages(peer).limit(5);
                    while let Ok(Some(msg)) = iter.next().await {
                        if msg.outgoing()
                            && msg.date().timestamp() >= started_at_unix.saturating_sub(15)
                            && msg.text().trim() == expected_trimmed
                        {
                            return Some(i64::from(msg.id()));
                        }
                    }
                    None
                };
                if let Ok(Some(confirmed_id)) =
                    tokio::time::timeout(TELEGRAM_DELIVERY_CHECK_TIMEOUT, verify_fut).await
                {
                    return Ok(confirmed_id);
                }
                Err(TelegramError::Other(
                    "Timed out waiting for Telegram delivery confirmation (30s). The message may have ALREADY been delivered — DO NOT retry sending automatically; ask the user to check Telegram first."
                        .into(),
                ))
            }
        }
    }

    async fn edit_personal_message(&self, chat_id: i64, message_id: i64, text: &str) -> Result<()> {
        Self::assert_chat_not_hard_blocked(chat_id)?;
        let client = self.ensure_connected_client().await?;
        let peer = self.resolve_peer(&client, chat_id).await?;
        let msg_id = i32::try_from(message_id)
            .map_err(|_| TelegramError::Other(format!("invalid message_id {message_id}")))?;
        let input = {
            let peers_guard = self.peers.lock().await;
            build_input_message_with_mentions_and_peers(text, &peers_guard)
        };
        Self::with_telegram_timeout(TELEGRAM_SEND_TIMEOUT, client.edit_message(peer, msg_id, input))
        .await?
        .map_err(Self::map_invocation_error)
    }

    async fn send_reaction(&self, chat_id: i64, message_id: i64, emoticon: &str) -> Result<()> {
        Self::assert_chat_not_hard_blocked(chat_id)?;
        let client = self.ensure_connected_client().await?;
        let peer = self.resolve_peer(&client, chat_id).await?;
        let msg_id = i32::try_from(message_id)
            .map_err(|_| TelegramError::Other(format!("invalid message_id {message_id}")))?;
        Self::with_telegram_timeout(
            TELEGRAM_SEND_TIMEOUT,
            client.invoke(&tl::functions::messages::SendReaction {
                big: false,
                add_to_recent: false,
                peer: peer.to_input_peer(),
                msg_id,
                reaction: Some(vec![tl::enums::Reaction::Emoji(tl::types::ReactionEmoji {
                    emoticon: emoticon.to_string(),
                })]),
            }),
        )
        .await?
        .map_err(Self::map_invocation_error)?;
        Ok(())
    }

    async fn send_personal_file(
        &self,
        chat_id: i64,
        filename: &str,
        bytes: &[u8],
        caption: Option<&str>,
    ) -> Result<i64> {
        Self::assert_chat_not_hard_blocked(chat_id)?;
        let client = self.ensure_connected_client().await?;
        let peer = self.resolve_peer(&client, chat_id).await?;
        let mut cursor = Cursor::new(bytes.to_vec());
        let uploaded = Self::with_telegram_timeout(
            std::time::Duration::from_secs(90),
            client.upload_stream(&mut cursor, bytes.len(), filename.to_string()),
        )
        .await?
        .map_err(|err| TelegramError::Other(format!("upload_stream failed: {err}")))?;
        let input = {
            let peers_guard = self.peers.lock().await;
            build_input_message_with_mentions_and_peers(caption.unwrap_or(""), &peers_guard)
        }
        .file(uploaded);
        let sent = Self::with_telegram_timeout(
            std::time::Duration::from_secs(90),
            client.send_message(peer, input),
        )
        .await?
        .map_err(Self::map_invocation_error)?;
        Ok(i64::from(sent.id()))
    }

    async fn delete_messages(&self, chat_id: i64, message_ids: &[i64]) -> Result<usize> {
        Self::assert_chat_not_hard_blocked(chat_id)?;
        let client = self.ensure_connected_client().await?;
        let peer = self.resolve_peer(&client, chat_id).await?;
        let ids: Vec<i32> = message_ids
            .iter()
            .filter_map(|id| i32::try_from(*id).ok())
            .collect();
        client
            .delete_messages(peer, &ids)
            .await
            .map_err(Self::map_invocation_error)
    }

    async fn delete_chat(&self, chat_id: i64) -> Result<()> {
        Self::assert_chat_not_hard_blocked(chat_id)?;
        let client = self.ensure_connected_client().await?;
        let peer = self.resolve_peer(&client, chat_id).await?;
        client
            .delete_dialog(peer)
            .await
            .map_err(Self::map_invocation_error)
    }

    async fn block_user(&self, user_id: i64) -> Result<()> {
        Self::assert_chat_not_hard_blocked(user_id)?;
        let client = self.ensure_connected_client().await?;
        let peer = self.resolve_peer(&client, user_id).await?;
        client
            .invoke(&tl::functions::contacts::Block {
                my_stories_from: false,
                id: peer.to_input_peer(),
            })
            .await
            .map_err(Self::map_invocation_error)?;
        Ok(())
    }

    async fn leave_chat(&self, chat_id: i64) -> Result<()> {
        Self::assert_chat_not_hard_blocked(chat_id)?;
        let client = self.ensure_connected_client().await?;
        let peer = self.resolve_peer(&client, chat_id).await?;
        client
            .delete_dialog(peer)
            .await
            .map_err(Self::map_invocation_error)
    }
}

fn parse_telegram_mentions_with_peers(
    text: &str,
    peers: Option<&BoundedLruCache<i64, PackedChat>>,
) -> (String, Vec<tl::enums::MessageEntity>) {
    let Ok(re) = regex::Regex::new(r"\[([^\]]+)\]\(tg://user\?id=(\d+)\)") else {
        return (text.to_string(), Vec::new());
    };
    let mut out = String::with_capacity(text.len());
    let mut entities = Vec::new();
    let mut last_byte = 0usize;
    let mut utf16_offset: i32 = 0;

    for caps in re.captures_iter(text) {
        let Some(full) = caps.get(0) else {
            continue;
        };
        let Some(label_m) = caps.get(1) else {
            continue;
        };
        let Some(id_m) = caps.get(2) else {
            continue;
        };
        let Ok(user_id) = id_m.as_str().parse::<i64>() else {
            continue;
        };
        if full.start() > last_byte {
            let prefix = &text[last_byte..full.start()];
            out.push_str(prefix);
            utf16_offset += prefix.encode_utf16().count() as i32;
        }
        let label = label_m.as_str();
        let label_utf16_len = label.encode_utf16().count() as i32;
        out.push_str(label);
        if label_utf16_len > 0 {
            let cached_access_hash = peers
                .and_then(|cache| cache.peek(&user_id))
                .filter(|p| matches!(p.ty, PackedType::User | PackedType::Bot))
                .and_then(|p| p.access_hash.map(|ah| (p.id, ah)));
            if let Some((raw_uid, access_hash)) = cached_access_hash {
                entities.push(tl::enums::MessageEntity::InputMessageEntityMentionName(
                    tl::types::InputMessageEntityMentionName {
                        offset: utf16_offset,
                        length: label_utf16_len,
                        user_id: tl::enums::InputUser::User(tl::types::InputUser {
                            user_id: raw_uid,
                            access_hash,
                        }),
                    },
                ));
            } else {
                entities.push(tl::enums::MessageEntity::MentionName(
                    tl::types::MessageEntityMentionName {
                        offset: utf16_offset,
                        length: label_utf16_len,
                        user_id,
                    },
                ));
            }
        }
        utf16_offset += label_utf16_len;
        last_byte = full.end();
    }

    if last_byte < text.len() {
        out.push_str(&text[last_byte..]);
    }
    (out, entities)
}

fn parse_telegram_mentions(text: &str) -> (String, Vec<tl::enums::MessageEntity>) {
    parse_telegram_mentions_with_peers(text, None)
}

fn build_input_message_with_mentions_and_peers(
    text: &str,
    peers: &BoundedLruCache<i64, PackedChat>,
) -> InputMessage {
    let (plain, entities) = parse_telegram_mentions_with_peers(text, Some(peers));
    if entities.is_empty() {
        InputMessage::text(text)
    } else {
        InputMessage::text(plain).fmt_entities(entities)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn qr_url_encoding_uses_base64url_no_pad() {
        let url = LiveGrammersDriver::encode_qr_url(&[0x01, 0x02, 0xFF, 0xFE]);
        let token = url
            .strip_prefix("tg://login?token=")
            .expect("must have tg://login?token= prefix");
        assert!(!token.contains('='));
        assert!(!token.contains('+'));
        assert!(!token.contains('/'));
    }

    #[test]
    fn flood_wait_rpc_maps_to_rate_limited() {
        let mapped = LiveGrammersDriver::map_rpc_error(420, "FLOOD_WAIT", Some(47));
        assert!(matches!(
            mapped,
            TelegramError::RateLimited {
                retry_after_secs: 47
            }
        ));
    }

    #[test]
    fn hard_blocks_service_account_777000_at_driver_layer() {
        let err = LiveGrammersDriver::assert_chat_not_hard_blocked(SERVICE_NOTIFICATIONS_CHAT_ID)
            .unwrap_err();
        assert!(err.to_string().contains("777000"));
    }

    #[test]
    fn invalid_or_legacy_session_blob_is_rejected_cleanly() {
        let payload = MtprotoSessionPayload {
            dc_id: 2,
            dc_addr: String::new(),
            auth_key_hex: "deadbeef".into(),
            auth_key_id: 0,
            user_id: 1,
            username: None,
            phone_masked: None,
            display_name: None,
            avatar_data_url: None,
            created_at_unix: 0,
            last_active_unix: 0,
        };
        assert!(LiveGrammersDriver::decode_session_blob(&payload).is_err());
    }

    #[test]
    fn validate_dc_id_accepts_1_to_5_and_rejects_out_of_range() {
        for dc in 1..=5 {
            assert_eq!(LiveGrammersDriver::validate_dc_id(dc).unwrap(), dc);
        }
        assert!(LiveGrammersDriver::validate_dc_id(0).is_err());
        assert!(LiveGrammersDriver::validate_dc_id(-1).is_err());
        assert!(LiveGrammersDriver::validate_dc_id(6).is_err());
    }

    #[test]
    fn format_dc_addr_decodes_little_endian_ipv4() {
        // 149.154.167.51 stored as i32::from_le_bytes([149, 154, 167, 51])
        let raw_ip = i32::from_le_bytes([149, 154, 167, 51]);
        assert_eq!(
            LiveGrammersDriver::format_dc_addr(Some(raw_ip), 443),
            "149.154.167.51:443"
        );
        assert_eq!(LiveGrammersDriver::format_dc_addr(None, 443), "");
    }

    #[test]
    fn incoming_message_filter_rejects_outgoing_777000_and_non_regular_chats() {
        // Regular incoming message from non-777000 user/group/channel is accepted.
        assert!(LiveGrammersDriver::should_forward_incoming_message(
            false, 123_456, 123_456, true
        ));
        // Outgoing messages must be ignored to avoid self-reply loops.
        assert!(!LiveGrammersDriver::should_forward_incoming_message(
            true, 123_456, 999_001, true
        ));
        // Service notifications chat 777000 must always be ignored.
        assert!(!LiveGrammersDriver::should_forward_incoming_message(
            false,
            SERVICE_NOTIFICATIONS_CHAT_ID,
            SERVICE_NOTIFICATIONS_CHAT_ID,
            true
        ));
        // Messages from sender 777000 in any chat must also be ignored.
        assert!(!LiveGrammersDriver::should_forward_incoming_message(
            false,
            123_456,
            SERVICE_NOTIFICATIONS_CHAT_ID,
            true
        ));
        // Non-regular chats (e.g. secret chats) must be ignored.
        assert!(!LiveGrammersDriver::should_forward_incoming_message(
            false, 123_456, 123_456, false
        ));
    }

    #[test]
    fn build_mtproto_message_maps_incoming_fields_accurately() {
        let msg = LiveGrammersDriver::build_mtproto_message(
            42,
            20_001,
            20_002,
            Some("Alice".into()),
            Some("@alice".into()),
            false,
            "Hello from Telegram".into(),
            1_733_423_000,
            Some(41),
            true,
            false,
            Some("Engineering Group".into()),
        );
        assert_eq!(msg.message_id, 42);
        assert_eq!(msg.chat_id, 20_001);
        assert_eq!(msg.sender_id, 20_002);
        assert_eq!(msg.sender_name.as_deref(), Some("Alice"));
        assert_eq!(msg.sender_username.as_deref(), Some("@alice"));
        assert!(!msg.outgoing);
        assert_eq!(msg.text, "Hello from Telegram");
        assert_eq!(msg.timestamp_unix, 1_733_423_000);
        assert_eq!(msg.reply_to_message_id, Some(41));
        assert!(msg.is_group);
        assert!(!msg.is_channel);
        assert_eq!(msg.chat_title.as_deref(), Some("Engineering Group"));
    }

    #[test]
    fn canonical_chat_id_avoids_namespace_collisions_across_peer_types() {
        let raw_id = 123_456_789_i64;
        let user = PackedChat {
            ty: PackedType::User,
            id: raw_id,
            access_hash: Some(11),
        };
        let bot = PackedChat {
            ty: PackedType::Bot,
            id: raw_id,
            access_hash: Some(22),
        };
        let basic_chat = PackedChat {
            ty: PackedType::Chat,
            id: raw_id,
            access_hash: None,
        };
        let megagroup = PackedChat {
            ty: PackedType::Megagroup,
            id: raw_id,
            access_hash: Some(33),
        };
        let broadcast = PackedChat {
            ty: PackedType::Broadcast,
            id: raw_id,
            access_hash: Some(44),
        };
        let gigagroup = PackedChat {
            ty: PackedType::Gigagroup,
            id: raw_id,
            access_hash: Some(55),
        };

        assert_eq!(canonical_chat_id(user), raw_id);
        assert_eq!(canonical_chat_id(bot), raw_id);
        assert_eq!(canonical_chat_id(basic_chat), -raw_id);
        assert_eq!(canonical_chat_id(megagroup), -1_000_123_456_789);
        assert_eq!(canonical_chat_id(broadcast), -1_000_123_456_789);
        assert_eq!(canonical_chat_id(gigagroup), -1_000_123_456_789);

        // User, Basic Chat, and Channel/Supergroup namespaces must never collide.
        assert_ne!(canonical_chat_id(user), canonical_chat_id(basic_chat));
        assert_ne!(canonical_chat_id(user), canonical_chat_id(megagroup));
        assert_ne!(canonical_chat_id(basic_chat), canonical_chat_id(megagroup));
    }

    #[tokio::test]
    async fn spawn_incoming_message_listener_requires_active_client() {
        let driver = LiveGrammersDriver::new();
        let err = driver.spawn_incoming_message_listener().await.unwrap_err();
        assert!(matches!(err, TelegramError::NotPaired));
        assert!(!driver.has_active_incoming_listener());
    }

    #[tokio::test]
    async fn listener_handle_aborts_cleanly_on_logout_and_drop() {
        let driver = LiveGrammersDriver::new();
        let (tx, mut rx) = mpsc::channel::<MtprotoMessage>(INCOMING_MESSAGE_CHANNEL_CAP);
        let handle = tokio::spawn(async move {
            let _keep_tx = tx;
            std::future::pending::<()>().await;
        });
        driver.replace_listener_handle(Some(handle));
        assert!(driver.has_active_incoming_listener());

        // log_out() must cleanly abort the spawned listener and release the sender without panicking.
        driver.log_out().await.unwrap();
        assert!(!driver.has_active_incoming_listener());
        assert!(rx.recv().await.is_none());

        // Drop must also cleanly abort any active listener task.
        let (tx2, mut rx2) = mpsc::channel::<MtprotoMessage>(INCOMING_MESSAGE_CHANNEL_CAP);
        let handle2 = tokio::spawn(async move {
            let _keep_tx2 = tx2;
            std::future::pending::<()>().await;
        });
        driver.replace_listener_handle(Some(handle2));
        assert!(driver.has_active_incoming_listener());
        drop(driver);
        assert!(rx2.recv().await.is_none());
    }

    #[tokio::test]
    async fn telegram_timeout_fails_fast_with_clear_error_on_stalled_future() {
        assert_eq!(TELEGRAM_CONNECT_TIMEOUT, std::time::Duration::from_secs(15));
        let ready = LiveGrammersDriver::with_default_telegram_timeout(async { 42u8 })
            .await
            .expect("fast future should succeed within 15s timeout");
        assert_eq!(ready, 42);

        let err = LiveGrammersDriver::with_telegram_timeout(
            std::time::Duration::from_millis(20),
            std::future::pending::<()>(),
        )
        .await
        .expect_err("stalled future must fail on timeout");
        assert_eq!(
            err.to_string(),
            "Timed out connecting to Telegram servers (15s); check your network or VPN"
        );
    }

    #[test]
    fn parse_telegram_mentions_computes_exact_utf16_offsets_for_cyrillic_and_emoji() {
        let input = "Привет, [Антон](tg://user?id=4242) 🚀 и [Мария](tg://user?id=999)!";
        let (plain, entities) = parse_telegram_mentions(input);
        assert_eq!(plain, "Привет, Антон 🚀 и Мария!");
        assert_eq!(entities.len(), 2);

        // "Привет, " = 8 UTF-16 code units; "Антон" = 5
        match &entities[0] {
            tl::enums::MessageEntity::MentionName(m) => {
                assert_eq!(m.offset, 8);
                assert_eq!(m.length, 5);
                assert_eq!(m.user_id, 4242);
            }
            other => panic!("expected MentionName, got {other:?}"),
        }
        // "Привет, Антон 🚀 и " = 8 + 5 + 1 + 2 (rocket surrogate pair!) + 3 = 19; "Мария" = 5
        match &entities[1] {
            tl::enums::MessageEntity::MentionName(m) => {
                assert_eq!(m.offset, 19);
                assert_eq!(m.length, 5);
                assert_eq!(m.user_id, 999);
            }
            other => panic!("expected MentionName, got {other:?}"),
        }
    }

    #[test]
    fn bounded_lru_cache_evicts_least_recently_used_at_capacity() {
        let mut cache = BoundedLruCache::new(3);
        cache.insert(1_i64, "a");
        cache.insert(2_i64, "b");
        cache.insert(3_i64, "c");
        assert_eq!(cache.get(&1), Some(&"a"));
        cache.insert(4_i64, "d");
        assert!(cache.get(&2).is_none());
        assert_eq!(cache.get(&1), Some(&"a"));
        assert_eq!(cache.get(&3), Some(&"c"));
        assert_eq!(cache.get(&4), Some(&"d"));
    }

    #[test]
    fn compute_qr_expires_at_clamps_clock_skewed_timestamps() {
        let now = chrono::DateTime::from_timestamp(1_700_000_000, 0).unwrap();
        // Normal 30s server expiry is preserved
        assert_eq!(
            LiveGrammersDriver::compute_qr_expires_at(now, now.timestamp() + 28).timestamp(),
            now.timestamp() + 28
        );
        // Local clock 3 hours ahead of Telegram UTC (past expiry) -> clamped to now + 30s
        assert_eq!(
            LiveGrammersDriver::compute_qr_expires_at(now, now.timestamp() - 10_800).timestamp(),
            now.timestamp() + 30
        );
        // Local clock 3 hours behind Telegram UTC (far future) -> clamped to now + 30s
        assert_eq!(
            LiveGrammersDriver::compute_qr_expires_at(now, now.timestamp() + 10_800).timestamp(),
            now.timestamp() + 30
        );
    }

    #[test]
    fn init_params_uses_dictator_desktop_and_enriched_system_version() {
        let params = LiveGrammersDriver::init_params(None);
        assert_eq!(params.device_model, "Dictator Desktop");
        assert!(!params.device_model.to_ascii_lowercase().contains("senator"));
        assert_ne!(params.system_version, "linux");
        assert_ne!(params.system_version, "windows");
        assert!(!params.system_version.trim().is_empty());
    }

    #[test]
    fn map_rpc_error_never_maps_session_password_needed_to_not_paired() {
        let mapped = LiveGrammersDriver::map_rpc_error(401, "SESSION_PASSWORD_NEEDED", None);
        assert!(
            !matches!(mapped, TelegramError::NotPaired),
            "401 SESSION_PASSWORD_NEEDED must NEVER map to NotPaired"
        );
        let msg = mapped.to_string().to_ascii_lowercase();
        assert!(msg.contains("2fa") || msg.contains("password"), "got: {msg}");

        // Generic 401 without a specific override still maps to NotPaired
        let generic_401 = LiveGrammersDriver::map_rpc_error(401, "UNAUTHORIZED", None);
        assert!(matches!(generic_401, TelegramError::NotPaired));
    }

    #[test]
    fn map_rpc_error_classifies_all_flood_wait_variants() {
        for (name, val, expected) in [
            ("FLOOD_WAIT", Some(15), 15),
            ("FLOOD_PREMIUM_WAIT", Some(25), 25),
            ("PHONE_NUMBER_FLOOD", None, 60),
            ("PHONE_PASSWORD_FLOOD", Some(90), 90),
            ("WAIT_FOR_RETRY", Some(12), 12),
            ("SLOWMODE_WAIT", Some(45), 45),
        ] {
            let mapped = LiveGrammersDriver::map_rpc_error(420, name, val);
            assert!(
                matches!(
                    mapped,
                    TelegramError::RateLimited { retry_after_secs } if retry_after_secs == expected
                ),
                "expected RateLimited({expected}) for {name}, got {mapped:?}"
            );
        }
    }

    #[test]
    fn map_rpc_error_produces_actionable_anti_fraud_and_auth_messages() {
        let cases = [
            ("PHONE_NUMBER_BANNED", "banned"),
            ("PHONE_NUMBER_INVALID", "invalid phone"),
            ("PHONE_CODE_EXPIRED", "expired"),
            ("PHONE_CODE_INVALID", "invalid"),
            ("PASSWORD_HASH_INVALID", "2fa"),
            ("AUTH_TOKEN_EXPIRED", "qr"),
            ("AUTH_TOKEN_INVALID", "qr"),
            ("AUTH_RESTART", "restart"),
            ("EMAIL_UNSUPPORTED", "email"),
            ("UPDATE_APP_TO_LOGIN", "qr login"),
            ("API_ID_INVALID", "api"),
            ("SESSION_REVOKED", "revoked"),
            ("AUTH_KEY_UNREGISTERED", "sign in again"),
        ];
        for (name, needle) in cases {
            let err = LiveGrammersDriver::map_rpc_error(400, name, None);
            let msg = err.to_string().to_ascii_lowercase();
            assert!(
                msg.contains(needle),
                "expected error for {name} to contain '{needle}', got: {msg}"
            );
        }
    }

    #[test]
    fn network_errors_mention_internet_vpn_and_proxy() {
        for raw in [
            "dns error: failed to lookup address information",
            "connection refused (os error 111)",
            "TLS handshake timed out",
            "socks5 proxy unreachable",
        ] {
            let formatted = LiveGrammersDriver::format_network_error(raw).to_ascii_lowercase();
            assert!(
                formatted.contains("vpn") && formatted.contains("proxy"),
                "expected VPN/proxy guidance for '{raw}', got: {formatted}"
            );
        }
        let dropped = LiveGrammersDriver::map_invocation_error(InvocationError::Dropped)
            .to_string()
            .to_ascii_lowercase();
        assert!(dropped.contains("vpn") && dropped.contains("proxy"));
    }

    #[tokio::test]
    async fn resend_login_code_errors_cleanly_without_pending_phone() {
        let driver = LiveGrammersDriver::new();
        let err = driver.resend_login_code().await.unwrap_err();
        assert!(err.to_string().to_ascii_lowercase().contains("phone"));
    }

    #[tokio::test]
    async fn poll_qr_in_flight_skips_overlapping_polls_cleanly() {
        let driver = LiveGrammersDriver::new();
        assert!(!driver.poll_qr_in_flight.load(Ordering::SeqCst));

        // Simulate an already in-flight poll_qr_login RPC
        driver.poll_qr_in_flight.store(true, Ordering::SeqCst);
        let step = driver
            .poll_qr_login("dummy-token")
            .await
            .expect("overlapping poll must immediately return Pending");
        assert!(matches!(step, MtprotoAuthStep::Pending));
        assert!(
            driver.poll_qr_in_flight.load(Ordering::SeqCst),
            "overlapping poll must not clear the active poll's in-flight flag"
        );

        // Once cleared, a normal poll runs and RAII guard resets poll_qr_in_flight even on error
        driver.poll_qr_in_flight.store(false, Ordering::SeqCst);
        let err = driver
            .poll_qr_login("dummy-token")
            .await
            .expect_err("without an active client, normal poll should error");
        assert!(err.to_string().contains("no active QR login session"));
        assert!(
            !driver.poll_qr_in_flight.load(Ordering::SeqCst),
            "RAII guard must always reset poll_qr_in_flight on exit"
        );
    }

    #[tokio::test]
    async fn disconnect_transport_aborts_and_clears_all_tracked_task_handles_cleanly() {
        let driver = LiveGrammersDriver::new();

        // 1. Register an active incoming-message listener task.
        let (listener_tx, mut listener_rx) =
            mpsc::channel::<MtprotoMessage>(INCOMING_MESSAGE_CHANNEL_CAP);
        let listener_handle = tokio::spawn(async move {
            let _keep_tx = listener_tx;
            std::future::pending::<()>().await;
        });
        driver.replace_listener_handle(Some(listener_handle));

        // 2. Register two additional background runner/watchdog tasks.
        let (runner_tx, mut runner_rx) = mpsc::channel::<u8>(1);
        let runner_handle = tokio::spawn(async move {
            let _keep_tx = runner_tx;
            std::future::pending::<()>().await;
        });
        driver.track_task_handle(runner_handle.abort_handle());

        let (watchdog_tx, mut watchdog_rx) = mpsc::channel::<u8>(1);
        let watchdog_handle = tokio::spawn(async move {
            let _keep_tx = watchdog_tx;
            std::future::pending::<()>().await;
        });
        driver.track_task_handle(watchdog_handle.abort_handle());

        // 3. Attach an active HttpConnectToSocks5Bridge to driver state.
        let bridge = Arc::new(
            HttpConnectToSocks5Bridge::start("127.0.0.1:1".into(), None)
                .await
                .expect("start loopback proxy bridge"),
        );
        {
            let mut st = driver.state.lock().await;
            st.proxy_bridge = Some(Arc::clone(&bridge));
        }

        assert!(driver.has_active_incoming_listener());
        assert_eq!(driver.tracked_task_count(), 3);
        let gen_before = driver.state.lock().await.transport_generation;

        // disconnect_transport() must abort all tracked tasks, clear proxy_bridge, and bump generation.
        driver.disconnect_transport().await;

        assert!(!driver.has_active_incoming_listener());
        assert_eq!(driver.tracked_task_count(), 0);
        assert!(driver.state.lock().await.proxy_bridge.is_none());
        assert!(driver.state.lock().await.client.is_none());
        assert_eq!(
            driver.state.lock().await.transport_generation,
            gen_before.wrapping_add(1)
        );
        assert!(listener_rx.recv().await.is_none());
        assert!(runner_rx.recv().await.is_none());
        assert!(watchdog_rx.recv().await.is_none());
        assert_eq!(bridge.active_tunnel_count(), 0);
    }
}

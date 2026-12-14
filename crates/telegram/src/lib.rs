pub mod anti_spam_cache;
pub mod botfather;
pub mod confirmation_lock;
pub mod flood_wait;
pub mod grammers_client;
pub mod grammers_live;
pub mod grammers_mtsender;
pub mod grammers_vault_session;
pub mod hybrid_transport;
pub mod markdown_split;
pub mod miniapps_proxy;
pub mod pairing;
pub mod proxy_detect;
pub mod security_log;
pub mod self_test;
pub mod v2_stub;

use async_trait::async_trait;
use serde::{Deserialize, Serialize};
use thiserror::Error;
use tokio::sync::broadcast;

pub use anti_spam_cache::{
    clamp_messages_per_read, AntiSpamReadCache, CachedContactEntry, CachedDialogEntry,
    CACHE_TTL_SECS, DEFAULT_MAX_MESSAGES_PER_READ, MAX_CACHED_CHATS, MAX_CACHED_CONTACTS,
    MAX_MESSAGES_PER_READ, MIN_MESSAGES_PER_READ,
};
pub use botfather::{
    compute_backoff_secs, generate_fence_nonce_12hex, is_valid_botfather_token, scrub_bot_secrets,
    wrap_forwarded_with_nonce, BotFatherConfig, BotFatherTransport, BotIdentity,
    StreamingDraftState, ALBUM_COALESCE_MS, ALBUM_POLL_TIMEOUT_SECS, BOT_API_MAX_FILE_BYTES,
    CONFLICT_409_WINDOW_SECS, LONG_POLL_TIMEOUT_SECS,
};
pub use confirmation_lock::{
    build_confirmation_keyboard, format_callback_data, format_confirmation_card_text,
    generate_callback_token_hex, is_valid_callback_token_hex, parse_callback_data, ConfirmChannel,
    ConfirmOutcome, ConfirmationRecord, SingleWinnerLock, CONFIRMATION_LIFETIME_SECS,
};
pub use flood_wait::{parse_flood_wait_secs, FloodWaitController};
pub use grammers_client::{
    fence_untrusted_mtproto_text, is_hard_blocked_chat, FastPathUnreadSummary, GrammersAuditRecord,
    GrammersAuthState, GrammersConfig, GrammersRuleDecision, GrammersTransport,
    PromptInjectionFencedContent, HIGH_RISK_MTPROTO_ACTIONS, SERVICE_NOTIFICATIONS_CHAT_ID,
};
pub use grammers_live::LiveGrammersDriver;
pub use grammers_mtsender::{
    classify_chat_type, sha1_digest, ApiCredentialSource, MtprotoAbridgedCodec,
    MtprotoAccountIdentity, MtprotoApiCredentials, MtprotoAuthStep, MtprotoContact, MtprotoDialog,
    MtprotoGroupMember, MtprotoMessage, MtprotoPeerPreview, MtprotoSenderDriver, MtprotoTopic,
    PhoneCodeChallenge, QrLoginToken, SimulatedMtprotoDriver,
};
pub use grammers_vault_session::{
    MtprotoSessionPayload, VaultSessionStore, VaultedApiCredsOverride,
    MTPROTO_CREDS_OVERRIDE_ACCOUNT, MTPROTO_SESSION_ACCOUNT, MTPROTO_VAULT_SERVICE,
};
pub use hybrid_transport::{HybridTelegramTransport, HybridTransportStatus};
pub use markdown_split::{
    format_blockquote, format_table_preformatted, sanitize_public_reply, sanitize_title,
    split_markdown_utf16, strip_bidi_and_invisible, utf16_len, TELEGRAM_MAX_UTF16_UNITS,
    TELEGRAM_SAFE_CHUNK_UTF16,
};
pub use miniapps_proxy::{
    build_owner_menu_button_payload, detect_destructive_migration, is_confirmed_serverless_webhook,
    parse_and_validate_schema, scan_project_dir_for_secrets, scan_text_for_secrets,
    validate_blank_loader, validate_bundle_assets, validate_menu_button_params, ColumnType,
    DestructiveMigrationDiff, MiniAppColumn, MiniAppDbSchema, MiniAppProjectSpec, MiniAppTable,
    MiniAppsProxy, WebhookInfo, WebhookReclaimOutcome, WEBHOOK_RECLAIM_POST_DEPLOY_DELAYS_SECS,
};
pub use pairing::{
    ActivePairingCode, PairingAttemptOutcome, PairingManager, PAIRING_ALPHABET,
    PAIRING_MAX_FAILURES_PER_SENDER, PAIRING_MAX_TOTAL_FAILURES_BURN, PAIRING_TTL_SECS,
};
pub use security_log::{
    LogThrottleDecision, SecurityAuditEntry, SecurityAuditLog, SecurityRejectReason,
    SECURITY_LOG_MAX_BYTES,
};
pub use self_test::run_botfather_self_test;
pub use v2_stub::FutureTdlibIpcStub;

#[derive(Debug, Error)]
pub enum TelegramError {
    #[error("unsupported in v1: {0}")]
    UnsupportedInV1(String),

    #[error("invalid bot token format")]
    InvalidTokenFormat,

    #[error("not paired")]
    NotPaired,

    #[error("rate limited (retry after {retry_after_secs}s)")]
    RateLimited { retry_after_secs: u64 },

    #[error("conflict: {0}")]
    Conflict(String),

    #[error("transport stopped")]
    Stopped,

    #[error("platform error: {0}")]
    Platform(#[from] dictator_liberated_platform_common::PlatformError),

    #[error("{0}")]
    Other(String),
}

pub type Result<T> = std::result::Result<T, TelegramError>;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum TelegramTransportKind {
    BotFatherV1,
    GrammersV1,
    HybridBotFatherAndGrammers,
    FutureTdlibIpc,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TelegramCapabilities {
    pub supported: bool,
    pub reason: Option<String>,
    pub supports_bot_dm: bool,
    pub supports_streaming_edits: bool,
    pub supports_confirmation_cards: bool,
    pub supports_miniapps_proxy: bool,
    pub supports_companion_ipc: bool,
    pub supports_client_hooks: bool,
    pub supports_design_lane: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum PollingPhase {
    Off,
    Validating,
    Polling,
    Backoff,
    Failed,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TelegramTransportStatus {
    pub kind: TelegramTransportKind,
    pub phase: PollingPhase,
    pub paired_owner_chat_id: Option<i64>,
    pub bot_username: Option<String>,
    pub conflict_409_count_3h: u32,
    pub last_error: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PairingSession {
    pub code: String,
    pub expires_in_secs: u64,
    pub deep_link: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct InboundPeerInfo {
    pub from_user_id: i64,
    pub sender_display_name: Option<String>,
    pub sender_username: Option<String>,
    pub chat_title: Option<String>,
    pub chat_username: Option<String>,
    pub is_group: bool,
    pub is_owner: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct BotFatherChatProfile {
    pub display_name: Option<String>,
    pub username: Option<String>,
    pub avatar_data_url: Option<String>,
    pub is_group: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum TelegramInboundEvent {
    DirectMessage {
        chat_id: i64,
        message_id: i64,
        text: String,
        forwarded: bool,
        media_group_id: Option<String>,
        #[serde(default)]
        peer: Option<InboundPeerInfo>,
    },
    CallbackQuery {
        callback_id: String,
        chat_id: i64,
        message_id: i64,
        token_hex: String,
        data: String,
    },
    InlineQuery {
        query_id: String,
        from_user_id: i64,
        query: String,
    },
    GuestMention {
        chat_id: i64,
        message_id: i64,
        text: String,
        #[serde(default)]
        peer: Option<InboundPeerInfo>,
    },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct OutboundMessage {
    pub chat_id: i64,
    pub text: String,
    pub reply_to_message_id: Option<i64>,
    pub parse_mode_markdown: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct EditMessageRequest {
    pub chat_id: i64,
    pub message_id: i64,
    pub text: String,
    pub parse_mode_markdown: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SentMessageReceipt {
    pub chat_id: i64,
    pub message_ids: Vec<i64>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum ChatAction {
    Typing,
    UploadDocument,
    RecordVoice,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RemoteConfirmationCard {
    pub chat_id: i64,
    pub callback_token_hex: String,
    pub title: String,
    pub body: String,
    pub approve_label: String,
    pub decline_label: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SelfTestOptions {
    pub check_webhook_reclamation: bool,
    pub check_send_edit: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SelfTestReport {
    pub ok: bool,
    pub checks: Vec<String>,
    pub details: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BridgePolicyProof {
    HostPolicyVerified,
}

/// Abstract Telegram transport contract (Section 2.2).
/// In v1, all communication routes exclusively through `BotFatherV1`.
#[async_trait]
pub trait TelegramTransport: Send + Sync {
    fn transport_kind(&self) -> TelegramTransportKind;
    fn capabilities(&self) -> TelegramCapabilities;

    async fn start(&self) -> Result<()>;
    async fn stop(&self) -> Result<()>;
    async fn status(&self) -> TelegramTransportStatus;

    // Pairing & identity
    async fn start_pairing(&self) -> Result<PairingSession>;
    async fn cancel_pairing(&self) -> Result<()>;
    async fn disconnect(&self) -> Result<()>;

    // Inbound event stream (DM turns, albums, callbacks, inline queries, guest mentions)
    fn subscribe_events(&self) -> broadcast::Receiver<TelegramInboundEvent>;

    // Outbound delivery & streaming drafts
    async fn send_message(&self, req: OutboundMessage) -> Result<SentMessageReceipt>;
    async fn edit_message(&self, req: EditMessageRequest) -> Result<()>;
    async fn send_chat_action(&self, chat_id: i64, action: ChatAction) -> Result<()>;
    async fn send_confirmation_card(&self, card: RemoteConfirmationCard) -> Result<String>;
    async fn update_confirmation_card(&self, msg_ref: &str, outcome: &str) -> Result<()>;

    // Cataloged action execution (returns UnsupportedInV1 for client-only userbot actions)
    async fn execute_action(
        &self,
        action: &str,
        args: serde_json::Value,
    ) -> Result<serde_json::Value>;

    /// Executes an action whose Permissions v2 and confirmation checks have already
    /// been verified by an authorized host bridge (skipping only redundant transport-level
    /// confirmation-token checks while retaining all hard transport-level filters and fencing).
    async fn execute_bridge_verified_action(
        &self,
        action: &str,
        args: serde_json::Value,
        _proof: BridgePolicyProof,
    ) -> Result<serde_json::Value> {
        self.execute_action(action, args).await
    }

    async fn run_self_test(&self, opts: SelfTestOptions) -> Result<SelfTestReport>;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn future_tdlib_ipc_stub_returns_unsupported_in_v1() {
        let stub = FutureTdlibIpcStub::new();
        assert_eq!(stub.transport_kind(), TelegramTransportKind::FutureTdlibIpc);

        let caps = stub.capabilities();
        assert!(!caps.supported);
        assert_eq!(
            caps.reason.as_deref(),
            Some("Excluded in v1; BotFather transport active")
        );

        assert!(matches!(
            stub.start().await,
            Err(TelegramError::UnsupportedInV1(_))
        ));
        assert!(matches!(
            stub.stop().await,
            Err(TelegramError::UnsupportedInV1(_))
        ));
        assert!(matches!(
            stub.start_pairing().await,
            Err(TelegramError::UnsupportedInV1(_))
        ));
        assert!(matches!(
            stub.cancel_pairing().await,
            Err(TelegramError::UnsupportedInV1(_))
        ));
        assert!(matches!(
            stub.disconnect().await,
            Err(TelegramError::UnsupportedInV1(_))
        ));
        assert!(matches!(
            stub.send_message(OutboundMessage {
                chat_id: 1,
                text: "hi".into(),
                reply_to_message_id: None,
                parse_mode_markdown: false,
            })
            .await,
            Err(TelegramError::UnsupportedInV1(_))
        ));
        assert!(matches!(
            stub.execute_action("client_hooks.list", serde_json::json!({}))
                .await,
            Err(TelegramError::UnsupportedInV1(_))
        ));
        assert!(matches!(
            stub.run_self_test(SelfTestOptions::default()).await,
            Err(TelegramError::UnsupportedInV1(_))
        ));
    }
}

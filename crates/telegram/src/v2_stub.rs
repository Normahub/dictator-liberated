use async_trait::async_trait;
use tokio::sync::broadcast;

use crate::{
    ChatAction, EditMessageRequest, OutboundMessage, PairingSession, PollingPhase,
    RemoteConfirmationCard, Result, SelfTestOptions, SelfTestReport, SentMessageReceipt,
    TelegramCapabilities, TelegramError, TelegramInboundEvent, TelegramTransport,
    TelegramTransportKind, TelegramTransportStatus,
};

const V2_REASON: &str = "Excluded in v1; BotFather transport active";

/// Future v2 extension slot for TDLib / local Telegram client IPC.
///
/// Explicitly excluded in v1 per `SPEC.md` Section 0.3 & 2.2: every operational method
/// returns `TelegramError::UnsupportedInV1`.
pub struct FutureTdlibIpcStub {
    events_tx: broadcast::Sender<TelegramInboundEvent>,
}

impl Default for FutureTdlibIpcStub {
    fn default() -> Self {
        Self::new()
    }
}

impl FutureTdlibIpcStub {
    #[must_use]
    pub fn new() -> Self {
        let (events_tx, _) = broadcast::channel(4);
        Self { events_tx }
    }

    fn unsupported<T>() -> Result<T> {
        Err(TelegramError::UnsupportedInV1(V2_REASON.to_string()))
    }
}

#[async_trait]
impl TelegramTransport for FutureTdlibIpcStub {
    fn transport_kind(&self) -> TelegramTransportKind {
        TelegramTransportKind::FutureTdlibIpc
    }

    fn capabilities(&self) -> TelegramCapabilities {
        TelegramCapabilities {
            supported: false,
            reason: Some(V2_REASON.to_string()),
            supports_bot_dm: false,
            supports_streaming_edits: false,
            supports_confirmation_cards: false,
            supports_miniapps_proxy: false,
            supports_companion_ipc: false,
            supports_client_hooks: false,
            supports_design_lane: false,
        }
    }

    async fn start(&self) -> Result<()> {
        Self::unsupported()
    }

    async fn stop(&self) -> Result<()> {
        Self::unsupported()
    }

    async fn status(&self) -> TelegramTransportStatus {
        TelegramTransportStatus {
            kind: TelegramTransportKind::FutureTdlibIpc,
            phase: PollingPhase::Off,
            paired_owner_chat_id: None,
            bot_username: None,
            conflict_409_count_3h: 0,
            last_error: Some(V2_REASON.to_string()),
        }
    }

    async fn start_pairing(&self) -> Result<PairingSession> {
        Self::unsupported()
    }

    async fn cancel_pairing(&self) -> Result<()> {
        Self::unsupported()
    }

    async fn disconnect(&self) -> Result<()> {
        Self::unsupported()
    }

    fn subscribe_events(&self) -> broadcast::Receiver<TelegramInboundEvent> {
        self.events_tx.subscribe()
    }

    async fn send_message(&self, _req: OutboundMessage) -> Result<SentMessageReceipt> {
        Self::unsupported()
    }

    async fn edit_message(&self, _req: EditMessageRequest) -> Result<()> {
        Self::unsupported()
    }

    async fn send_chat_action(&self, _chat_id: i64, _action: ChatAction) -> Result<()> {
        Self::unsupported()
    }

    async fn send_confirmation_card(&self, _card: RemoteConfirmationCard) -> Result<String> {
        Self::unsupported()
    }

    async fn update_confirmation_card(&self, _msg_ref: &str, _outcome: &str) -> Result<()> {
        Self::unsupported()
    }

    async fn execute_action(
        &self,
        _action: &str,
        _args: serde_json::Value,
    ) -> Result<serde_json::Value> {
        Self::unsupported()
    }

    async fn run_self_test(&self, _opts: SelfTestOptions) -> Result<SelfTestReport> {
        Self::unsupported()
    }
}

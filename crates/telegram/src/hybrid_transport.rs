use std::sync::Arc;

use async_trait::async_trait;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use tokio::sync::broadcast;

use crate::botfather::BotFatherTransport;
use crate::grammers_client::{FastPathUnreadSummary, GrammersAuthState, GrammersTransport};
use crate::{
    BridgePolicyProof, ChatAction, EditMessageRequest, OutboundMessage, PairingSession,
    RemoteConfirmationCard, Result, SelfTestOptions, SelfTestReport, SentMessageReceipt,
    TelegramCapabilities, TelegramError, TelegramInboundEvent, TelegramTransport,
    TelegramTransportKind, TelegramTransportStatus,
};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HybridTransportStatus {
    pub botfather: TelegramTransportStatus,
    pub grammers_auth: GrammersAuthState,
    pub grammers_status: TelegramTransportStatus,
}

/// Hybrid `TelegramTransport` combining `BotFatherTransport` (agent DM conversation turns,
/// pairing, and dual-channel `SingleWinnerLock` confirmation cards) with `GrammersTransport`
/// (personal Telegram account chats, channels, folders, topics, contacts, Saved Messages,
/// reactions, files, and Fast-Path unread/contact routing).
pub struct HybridTelegramTransport {
    botfather: Arc<BotFatherTransport>,
    grammers: Arc<GrammersTransport>,
    merged_events_tx: broadcast::Sender<TelegramInboundEvent>,
    fan_in_handles: Vec<tokio::task::JoinHandle<()>>,
}

impl Drop for HybridTelegramTransport {
    fn drop(&mut self) {
        for handle in &self.fan_in_handles {
            handle.abort();
        }
    }
}

impl HybridTelegramTransport {
    #[must_use]
    pub fn new(botfather: Arc<BotFatherTransport>, grammers: Arc<GrammersTransport>) -> Self {
        grammers.bind_confirmation_lock(botfather.confirmations().clone());
        let (merged_events_tx, _) = broadcast::channel(512);

        // Fan-in both BotFather and Grammers inbound streams into the unified event bus.
        let mut bf_rx = botfather.subscribe_events();
        let tx1 = merged_events_tx.clone();
        let h1 = tokio::spawn(async move {
            loop {
                match bf_rx.recv().await {
                    Ok(ev) => {
                        let _ = tx1.send(ev);
                    }
                    Err(broadcast::error::RecvError::Lagged(_)) => continue,
                    Err(broadcast::error::RecvError::Closed) => break,
                }
            }
        });

        let mut gr_rx = grammers.subscribe_events();
        let tx2 = merged_events_tx.clone();
        let h2 = tokio::spawn(async move {
            loop {
                match gr_rx.recv().await {
                    Ok(ev) => {
                        let _ = tx2.send(ev);
                    }
                    Err(broadcast::error::RecvError::Lagged(_)) => continue,
                    Err(broadcast::error::RecvError::Closed) => break,
                }
            }
        });

        Self {
            botfather,
            grammers,
            merged_events_tx,
            fan_in_handles: vec![h1, h2],
        }
    }

    #[must_use]
    pub fn botfather(&self) -> &Arc<BotFatherTransport> {
        &self.botfather
    }

    #[must_use]
    pub fn grammers(&self) -> &Arc<GrammersTransport> {
        &self.grammers
    }

    pub async fn hybrid_status(&self) -> HybridTransportStatus {
        HybridTransportStatus {
            botfather: self.botfather.status().await,
            grammers_auth: self.grammers.auth_state().await,
            grammers_status: self.grammers.status().await,
        }
    }

    /// Fast-Path unread overview powered by the active `GrammersTransport`.
    pub async fn fast_path_unread_overview(&self) -> Result<FastPathUnreadSummary> {
        self.grammers.fast_path_unread_overview().await
    }
}

fn is_grammers_personal_action(action: &str) -> bool {
    matches!(
        action,
        "list_dialogs"
            | "search_chats"
            | "get_chats"
            | "list_contacts"
            | "get_contacts"
            | "list_group_members"
            | "get_unread"
            | "read_messages"
            | "get_messages"
            | "search_messages"
            | "get_folders"
            | "get_topics"
            | "read_saved_messages"
            | "send_personal_message"
            | "edit_personal_message"
            | "send_reaction"
            | "send_personal_file"
            | "delete_messages"
            | "delete_chat"
            | "block_user"
            | "leave_chat"
            | "change_privacy"
            | "fast_path_unread"
            | "fast_path_directory"
    )
}

fn is_botfather_action(action: &str) -> bool {
    matches!(
        action,
        "send_message"
            | "edit_message"
            | "send_chat_action"
            | "send_file"
            | "send_voice"
            | "review_card"
            | "table_card"
            | "widget_preview"
            | "get_me"
            | "get_webhook_info"
            | "reclaim_webhook"
            | "set_menu_button"
    )
}

#[async_trait]
impl TelegramTransport for HybridTelegramTransport {
    fn transport_kind(&self) -> TelegramTransportKind {
        TelegramTransportKind::HybridBotFatherAndGrammers
    }

    fn capabilities(&self) -> TelegramCapabilities {
        TelegramCapabilities {
            supported: true,
            reason: None,
            supports_bot_dm: true,
            supports_streaming_edits: true,
            supports_confirmation_cards: true,
            supports_miniapps_proxy: true,
            supports_companion_ipc: false,
            supports_client_hooks: false,
            supports_design_lane: false,
        }
    }

    async fn start(&self) -> Result<()> {
        let bf_res = self.botfather.start().await;
        let gr_res = self.grammers.start().await;
        bf_res?;
        if let Err(e) = gr_res {
            tracing::warn!(
                target: "dictator_liberated_telegram::hybrid",
                "Grammers personal account restore skipped/deferred during hybrid start: {e}"
            );
        }
        Ok(())
    }

    async fn stop(&self) -> Result<()> {
        let bf_res = self.botfather.stop().await;
        let gr_res = self.grammers.stop().await;
        bf_res.and(gr_res)
    }

    async fn status(&self) -> TelegramTransportStatus {
        let mut st = self.botfather.status().await;
        st.kind = TelegramTransportKind::HybridBotFatherAndGrammers;
        st
    }

    async fn start_pairing(&self) -> Result<PairingSession> {
        self.botfather.start_pairing().await
    }

    async fn cancel_pairing(&self) -> Result<()> {
        self.botfather.cancel_pairing().await
    }

    async fn disconnect(&self) -> Result<()> {
        let r1 = self.botfather.disconnect().await;
        let r2 = self.grammers.disconnect().await;
        r1.and(r2)
    }

    fn subscribe_events(&self) -> broadcast::Receiver<TelegramInboundEvent> {
        self.merged_events_tx.subscribe()
    }

    async fn send_message(&self, req: OutboundMessage) -> Result<SentMessageReceipt> {
        self.botfather.send_message(req).await
    }

    async fn edit_message(&self, req: EditMessageRequest) -> Result<()> {
        self.botfather.edit_message(req).await
    }

    async fn send_chat_action(&self, chat_id: i64, action: ChatAction) -> Result<()> {
        self.botfather.send_chat_action(chat_id, action).await
    }

    async fn send_confirmation_card(&self, card: RemoteConfirmationCard) -> Result<String> {
        self.botfather.send_confirmation_card(card).await
    }

    async fn update_confirmation_card(&self, msg_ref: &str, outcome: &str) -> Result<()> {
        self.botfather
            .update_confirmation_card(msg_ref, outcome)
            .await
    }

    async fn execute_action(&self, action: &str, args: Value) -> Result<Value> {
        if is_grammers_personal_action(action) {
            return self.grammers.execute_action(action, args).await;
        }
        if is_botfather_action(action) {
            return self.botfather.execute_action(action, args).await;
        }
        Err(TelegramError::UnsupportedInV1(format!(
            "action '{action}' is excluded in v1 hybrid mode"
        )))
    }

    async fn execute_bridge_verified_action(
        &self,
        action: &str,
        args: Value,
        proof: BridgePolicyProof,
    ) -> Result<Value> {
        if is_grammers_personal_action(action) {
            return self
                .grammers
                .execute_bridge_verified_action(action, args, proof)
                .await;
        }
        if is_botfather_action(action) {
            return self.botfather.execute_action(action, args).await;
        }
        Err(TelegramError::UnsupportedInV1(format!(
            "action '{action}' is excluded in v1 hybrid mode"
        )))
    }

    async fn run_self_test(&self, opts: SelfTestOptions) -> Result<SelfTestReport> {
        let bf = self.botfather.run_self_test(opts.clone()).await?;
        let gr = self.grammers.run_self_test(opts).await?;
        let mut checks = bf.checks;
        checks.extend(gr.checks);
        let details = match (bf.details, gr.details) {
            (Some(a), Some(b)) => Some(format!("{a}; {b}")),
            (Some(a), None) => Some(a),
            (None, Some(b)) => Some(b),
            (None, None) => None,
        };
        Ok(SelfTestReport {
            ok: bf.ok && gr.ok,
            checks,
            details,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::is_grammers_personal_action;

    #[test]
    fn hybrid_routes_all_grammers_personal_actions_including_search_chats() {
        for action in [
            "list_dialogs",
            "search_chats",
            "get_chats",
            "list_contacts",
            "get_contacts",
            "list_group_members",
            "get_unread",
            "read_messages",
            "get_messages",
            "search_messages",
            "get_folders",
            "get_topics",
            "read_saved_messages",
            "send_personal_message",
            "edit_personal_message",
            "send_reaction",
            "send_personal_file",
            "delete_messages",
            "delete_chat",
            "block_user",
            "leave_chat",
            "change_privacy",
            "fast_path_unread",
            "fast_path_directory",
        ] {
            assert!(
                is_grammers_personal_action(action),
                "expected '{action}' to be routed to GrammersTransport in hybrid mode"
            );
        }
    }
}

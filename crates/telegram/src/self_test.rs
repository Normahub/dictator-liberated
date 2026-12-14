use crate::botfather::BotFatherTransport;
use crate::miniapps_proxy::WebhookReclaimOutcome;
use crate::{
    EditMessageRequest, OutboundMessage, Result, SelfTestOptions, SelfTestReport, TelegramTransport,
};

/// Comprehensive v1 BotFather self-test (`getMe`, webhook reclamation check, send/edit probe,
/// and 3h 409 conflict status).
pub async fn run_botfather_self_test(
    transport: &BotFatherTransport,
    opts: SelfTestOptions,
) -> Result<SelfTestReport> {
    let mut checks = Vec::new();
    let mut detail_parts = Vec::new();
    let mut all_ok = true;

    // 1. getMe probe
    match transport.get_me().await {
        Ok(identity) => {
            let uname = identity.username.as_deref().unwrap_or("<unnamed>");
            checks.push(format!("getMe:ok (@{uname}, id={})", identity.id));
        }
        Err(err) => {
            all_ok = false;
            checks.push("getMe:failed".to_string());
            detail_parts.push(format!("getMe error: {err}"));
        }
    }

    // 2. Webhook reclamation check
    if opts.check_webhook_reclamation {
        match transport.reclaim_serverless_webhook().await {
            Ok(WebhookReclaimOutcome::AlreadyClear) => {
                checks.push("webhook_reclamation:ok (none active)".to_string());
            }
            Ok(WebhookReclaimOutcome::ReclaimedServerless {
                url,
                pending_update_count,
            }) => {
                checks.push(format!(
                    "webhook_reclamation:reclaimed_serverless (pending_preserved={pending_update_count})"
                ));
                detail_parts.push(format!("reclaimed Serverless webhook: {url}"));
            }
            Ok(WebhookReclaimOutcome::ExternalWebhookRequiresConfirmation {
                url,
                pending_update_count,
            }) => {
                all_ok = false;
                checks.push("webhook_reclamation:external_webhook_present".to_string());
                detail_parts.push(format!(
                    "external webhook requires manual confirmation: {url} (pending={pending_update_count})"
                ));
            }
            Err(err) => {
                all_ok = false;
                checks.push("webhook_reclamation:failed".to_string());
                detail_parts.push(format!("webhook check error: {err}"));
            }
        }
    }

    // 3. Send & edit probe (requires paired owner chat)
    let status = transport.status().await;
    if opts.check_send_edit {
        if let Some(owner_chat_id) = status.paired_owner_chat_id {
            match transport
                .send_message(OutboundMessage {
                    chat_id: owner_chat_id,
                    text: "Dictator BotFather self-test probe...".to_string(),
                    reply_to_message_id: None,
                    parse_mode_markdown: false,
                })
                .await
            {
                Ok(receipt) => {
                    if let Some(&msg_id) = receipt.message_ids.first() {
                        match transport
                            .edit_message(EditMessageRequest {
                                chat_id: owner_chat_id,
                                message_id: msg_id,
                                text: "Dictator BotFather self-test passed.".to_string(),
                                parse_mode_markdown: false,
                            })
                            .await
                        {
                            Ok(()) => checks.push("send_edit_probe:ok".to_string()),
                            Err(err) => {
                                all_ok = false;
                                checks.push("send_edit_probe:edit_failed".to_string());
                                detail_parts.push(format!("edit_message error: {err}"));
                            }
                        }
                    } else {
                        all_ok = false;
                        checks.push("send_edit_probe:no_message_id".to_string());
                    }
                }
                Err(err) => {
                    all_ok = false;
                    checks.push("send_edit_probe:send_failed".to_string());
                    detail_parts.push(format!("send_message error: {err}"));
                }
            }
        } else {
            checks.push("send_edit_probe:skipped (not paired)".to_string());
        }
    }

    // 4. 3h 409 conflict status
    checks.push(format!(
        "conflict_409_3h:count={}",
        status.conflict_409_count_3h
    ));
    if status.conflict_409_count_3h > 0 {
        detail_parts.push(format!(
            "observed {} HTTP 409 conflict(s) in trailing 3h window",
            status.conflict_409_count_3h
        ));
    }

    Ok(SelfTestReport {
        ok: all_ok,
        checks,
        details: if detail_parts.is_empty() {
            None
        } else {
            Some(detail_parts.join("; "))
        },
    })
}

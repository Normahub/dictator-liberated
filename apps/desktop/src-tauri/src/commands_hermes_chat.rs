use std::collections::BTreeMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Duration;

use chrono::Utc;
use dictator_liberated_core::agent_link::{
    compute_tool_catalog_hash, dispatch_turn_over_vsock_rich, validate_and_build_user_content,
    AgentLink, ChatAttachmentPayload, DispatchTurnOptions, SseStreamEvent, SseUsageStats,
};
use dictator_liberated_core::config::{HarnessConfig, ReasoningEffort};
use dictator_liberated_core::error::CoreError;
use dictator_liberated_core::llm::infer_model_context_window;
use dictator_liberated_core::plugins::CustomPluginManifest;
use dictator_liberated_core::proxy::{
    active_dictator_liberated_mcp_tools, HostHttpProxy, TurnModelOverride,
};
use dictator_liberated_core::slash_commands::{dispatch_builtin_command, parse_slash_command, suggested_commands};
use dictator_liberated_core::vm::VmPhase;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use tauri::{AppHandle, Emitter, State};

use crate::commands::AppBackendState;
use crate::hermes_bridge::{
    classify_tool_source, derive_title_from_prompt, humanize_tool_display_name,
    sanitize_generated_title, BeginStreamOrEnqueue, DesktopTurnOutcome,
    HermesChatAttachmentInputDto, HermesChatAttachmentSummaryDto, HermesChatQueueUpdatedPayload,
    HermesChatStreamEventDto, HermesContextUsageDto, HermesConversationDetailDto,
    HermesConversationSummaryDto, HermesToolInvocationDto, QueuedChatMessage, QueuedChatMessageDto,
    EVENT_DICTATOR_LIBERATED_CHAT_QUEUE_UPDATED, EVENT_DICTATOR_LIBERATED_CHAT_STREAM,
};

pub const EVENT_DICTATOR_LIBERATED_CHAT_CONVERSATIONS_UPDATED: &str = "dictator-liberated://chat-conversations-updated";

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HermesChatConversationsUpdatedPayload {
    pub conversation_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub channel: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SlashCommandDescriptorDto {
    pub command: String,
    pub description: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub usage_hint: Option<String>,
    pub category: String,
    pub from_plugin: bool,
    pub local_only: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SlashCommandExecutionResultDto {
    pub handled: bool,
    pub local_only: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub action: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reply_text: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub conversation: Option<HermesConversationDetailDto>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

struct ActiveStreamGuard {
    bridge: Arc<crate::hermes_bridge::HermesBridgeRuntime>,
    conversation_id: String,
    active: bool,
}

impl ActiveStreamGuard {
    fn new(
        bridge: Arc<crate::hermes_bridge::HermesBridgeRuntime>,
        conversation_id: String,
    ) -> Self {
        Self {
            bridge,
            conversation_id,
            active: true,
        }
    }

    async fn finish(mut self) {
        self.active = false;
        self.bridge
            .finish_active_stream(&self.conversation_id)
            .await;
    }

    async fn finish_and_claim_next(
        mut self,
        chat_key: &str,
        auto_drain: bool,
    ) -> (Option<QueuedChatMessage>, Vec<QueuedChatMessageDto>) {
        self.active = false;
        self.bridge
            .finish_active_stream_and_claim_next(&self.conversation_id, chat_key, auto_drain)
            .await
    }
}

impl Drop for ActiveStreamGuard {
    fn drop(&mut self) {
        if self.active {
            let bridge = Arc::clone(&self.bridge);
            let conv_id = self.conversation_id.clone();
            if let Ok(handle) = tokio::runtime::Handle::try_current() {
                handle.spawn(async move {
                    bridge.finish_active_stream(&conv_id).await;
                });
            }
        }
    }
}

struct TurnModelOverrideGuard {
    proxy: Arc<HostHttpProxy>,
    active: bool,
}

impl TurnModelOverrideGuard {
    fn new(proxy: Arc<HostHttpProxy>) -> Self {
        Self {
            proxy,
            active: true,
        }
    }

    async fn clear(mut self) {
        self.active = false;
        self.proxy.set_active_turn_model_override(None).await;
    }
}

impl Drop for TurnModelOverrideGuard {
    fn drop(&mut self) {
        if self.active {
            let proxy = Arc::clone(&self.proxy);
            if let Ok(handle) = tokio::runtime::Handle::try_current() {
                handle.spawn(async move {
                    proxy.set_active_turn_model_override(None).await;
                });
            }
        }
    }
}

fn chat_tool_catalog_hash(cfg: &HarnessConfig, mtproto_connected: bool) -> String {
    let tool_names: Vec<String> = active_dictator_liberated_mcp_tools(cfg, mtproto_connected)
        .into_iter()
        .filter_map(|v| {
            v.get("name")
                .and_then(Value::as_str)
                .map(ToString::to_string)
        })
        .collect();
    compute_tool_catalog_hash("dictator-liberated-telegram-host-bridge-v1", &tool_names)
}

fn now_epoch_ms_chat() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

const HIDDEN_COMPACT_PROMPT: &str = "Produce a dense, factual compaction summary of our conversation so far (in the same language the user used). Preserve exact file paths, Telegram chat IDs, user decisions, facts, tool results, and pending tasks. Output ONLY the summary with no preamble, no meta-commentary, and do not mention slash commands.";

fn expand_forwarded_slash_prompt(prompt: &str) -> String {
    let trimmed = prompt.trim();
    if let Some(rest) = trimmed.strip_prefix("/plan").filter(|r| r.starts_with(char::is_whitespace)) {
        let task = rest.trim();
        if !task.is_empty() {
            return format!(
                "Create a concise read-only step-by-step plan (<= 12 steps) before making any changes for: {task}"
            );
        }
    }
    if let Some(rest) = trimmed.strip_prefix("/goal").filter(|r| r.starts_with(char::is_whitespace)) {
        let obj = rest.trim();
        if !obj.is_empty() {
            return format!(
                "Work thoroughly step-by-step toward this objective until complete: {obj}"
            );
        }
    }
    if let Some(rest) = trimmed.strip_prefix("/loop").filter(|r| r.starts_with(char::is_whitespace)) {
        let instr = rest.trim();
        if !instr.is_empty() {
            return format!("Handle this iterative or recurring task: {instr}");
        }
    }
    if let Some(rest) = trimmed.strip_prefix("/web").filter(|r| r.starts_with(char::is_whitespace)) {
        let q = rest.trim();
        if !q.is_empty() {
            return format!("Search or fetch public web information for: {q}");
        }
    }
    trimmed.to_string()
}

fn format_slash_command_category(cmd: &str, from_plugin: bool) -> (&'static str, bool, Option<&'static str>) {
    if from_plugin {
        return ("plugin", false, None);
    }
    match cmd {
        "new" => ("harness", true, None),
        "clear" => ("harness", true, None),
        "title" => ("harness", true, Some("[new title]")),
        "model" => ("harness", true, Some("[model-id]")),
        "effort" => ("harness", true, Some("<low|medium|high|xhigh|default>")),
        "remember" => ("harness", true, Some("<fact>")),
        "recall" => ("harness", true, Some("[query]")),
        "compact" => ("harness", false, Some("[focus]")),
        "status" | "models" | "plugins" | "memory" | "log" | "permissions" | "commands" | "help"
        | "tasks" | "agents" | "skills" => ("harness", true, None),
        "plan" => ("hermes", false, Some("<task>")),
        "goal" => ("hermes", false, Some("<objective>")),
        "loop" => ("hermes", false, Some("<instruction>")),
        "web" => ("hermes", false, Some("<query or url>")),
        _ => ("hermes", false, None),
    }
}

pub(crate) fn resolve_model_context_window(
    discovered: &BTreeMap<String, Vec<crate::commands::ModelDescriptor>>,
    provider_id: &str,
    model_id: &str,
) -> u32 {
    if let Some(list) = discovered.get(provider_id) {
        if let Some(found) = list.iter().find(|m| m.id == model_id) {
            if found.context_window > 0 {
                return found.context_window;
            }
        }
    }
    for list in discovered.values() {
        if let Some(found) = list.iter().find(|m| m.id == model_id) {
            if found.context_window > 0 {
                return found.context_window;
            }
        }
    }
    infer_model_context_window(model_id)
}

fn emit_chat_stream_event(
    app: Option<&AppHandle>,
    emitter: &crate::events::EventEmitter,
    payload: &HermesChatStreamEventDto,
) {
    if let Some(app_handle) = app {
        let _ = app_handle.emit(EVENT_DICTATOR_LIBERATED_CHAT_STREAM, payload);
    } else {
        emitter.emit_typed(EVENT_DICTATOR_LIBERATED_CHAT_STREAM, payload);
    }
}

fn emit_conversations_updated(
    app: Option<&AppHandle>,
    emitter: &crate::events::EventEmitter,
    conversation_id: &str,
) {
    let payload = HermesChatConversationsUpdatedPayload {
        conversation_id: conversation_id.to_string(),
        channel: None,
    };
    if let Some(app_handle) = app {
        let _ = app_handle.emit(EVENT_DICTATOR_LIBERATED_CHAT_CONVERSATIONS_UPDATED, &payload);
    } else {
        emitter.emit_typed(EVENT_DICTATOR_LIBERATED_CHAT_CONVERSATIONS_UPDATED, &payload);
    }
}

fn emit_chat_queue_updated(
    app: Option<&AppHandle>,
    emitter: &crate::events::EventEmitter,
    conversation_id: &str,
    items: Vec<QueuedChatMessageDto>,
) {
    let payload = HermesChatQueueUpdatedPayload {
        conversation_id: conversation_id.to_string(),
        items,
    };
    if let Some(app_handle) = app {
        let _ = app_handle.emit(EVENT_DICTATOR_LIBERATED_CHAT_QUEUE_UPDATED, &payload);
    } else {
        emitter.emit_typed(EVENT_DICTATOR_LIBERATED_CHAT_QUEUE_UPDATED, &payload);
    }
}

impl AppBackendState {
    pub async fn hermes_list_conversations_inner(&self) -> Vec<HermesConversationSummaryDto> {
        let roots = self.roots();
        let list = self
            .hermes_bridge
            .list_conversations(
                &roots,
                &self.persistence,
                &self.agent_link,
                &self.vm_mgr,
                &self.guest_executor,
            )
            .await;
        self.hermes_bridge.maybe_spawn_background_guest_sync(
            roots.clone(),
            Arc::clone(&self.persistence),
            Arc::clone(&self.agent_link),
            Arc::clone(&self.vm_mgr),
            Arc::clone(&self.guest_executor),
            self.emitter.clone(),
        );
        self.hermes_bridge
            .maybe_spawn_background_telegram_peer_hydration(
                roots,
                Arc::clone(&self.persistence),
                Arc::clone(&self.grammers),
                Arc::clone(&self.botfather),
                self.emitter.clone(),
            );
        list
    }

    pub async fn hermes_get_conversation_inner(
        &self,
        conversation_id: String,
    ) -> Result<HermesConversationDetailDto, String> {
        self.hermes_bridge
            .get_conversation(
                &self.roots(),
                &self.persistence,
                &self.agent_link,
                &self.vm_mgr,
                &self.guest_executor,
                &conversation_id,
            )
            .await
    }

    pub async fn hermes_create_conversation_inner(
        &self,
        title: Option<String>,
    ) -> Result<HermesConversationDetailDto, String> {
        self.hermes_create_conversation_with_options_inner(title, None, None, None)
            .await
    }

    pub async fn hermes_create_conversation_with_channel_inner(
        &self,
        title: Option<String>,
        channel: Option<String>,
    ) -> Result<HermesConversationDetailDto, String> {
        self.hermes_create_conversation_with_options_inner(title, channel, None, None)
            .await
    }

    pub async fn hermes_create_conversation_with_options_inner(
        &self,
        title: Option<String>,
        channel: Option<String>,
        model: Option<String>,
        provider_id: Option<String>,
    ) -> Result<HermesConversationDetailDto, String> {
        let (default_provider, default_model) = {
            let cfg = self.shared_proxy_config.read().await;
            if cfg.provider_configured && !cfg.primary_model.trim().is_empty() {
                (
                    (!cfg.provider_id.trim().is_empty()).then(|| cfg.provider_id.clone()),
                    Some(cfg.primary_model.clone()),
                )
            } else {
                (None, None)
            }
        };
        let resolved_model = model
            .map(|m| m.trim().to_string())
            .filter(|m| !m.is_empty())
            .or(default_model);
        let resolved_provider = provider_id
            .map(|p| p.trim().to_string())
            .filter(|p| !p.is_empty())
            .or(default_provider);
        let parsed_channel = match channel
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_ascii_lowercase)
            .as_deref()
        {
            None | Some("desktop") => Some(crate::hermes_bridge::HermesConversationChannel::Desktop),
            Some("telegram") => Some(crate::hermes_bridge::HermesConversationChannel::Telegram),
            Some(other) => {
                return Err(format!("unknown conversation channel '{other}'"));
            }
        };
        let detail = self
            .hermes_bridge
            .create_conversation_with_channel(
                &self.roots(),
                &self.persistence,
                &self.agent_link,
                title,
                resolved_model,
                resolved_provider,
                parsed_channel,
            )
            .await?;
        emit_conversations_updated(None, &self.emitter, &detail.summary.id);
        Ok(detail)
    }

    pub async fn hermes_set_conversation_model_inner(
        &self,
        app: Option<&AppHandle>,
        conversation_id: String,
        provider_id: Option<String>,
        model: Option<String>,
    ) -> Result<HermesConversationSummaryDto, String> {
        let summary = self
            .hermes_bridge
            .set_conversation_model(
                &self.roots(),
                &self.persistence,
                &self.agent_link,
                &conversation_id,
                provider_id,
                model,
            )
            .await?;
        emit_conversations_updated(app, &self.emitter, &summary.id);
        Ok(summary)
    }

    pub async fn hermes_rename_conversation_inner(
        &self,
        conversation_id: String,
        title: String,
    ) -> Result<HermesConversationSummaryDto, String> {
        let summary = self
            .hermes_bridge
            .rename_conversation(
                &self.roots(),
                &self.persistence,
                &self.agent_link,
                &conversation_id,
                &title,
            )
            .await?;
        emit_conversations_updated(None, &self.emitter, &summary.id);
        Ok(summary)
    }

    pub async fn hermes_set_conversation_workdir_inner(
        &self,
        app: Option<&AppHandle>,
        conversation_id: String,
        working_dir: Option<String>,
    ) -> Result<HermesConversationSummaryDto, String> {
        let vm_ready = matches!(self.vm_mgr.phase().await, VmPhase::Ready);
        let mtproto_connected = matches!(
            self.grammers.auth_state().await,
            dictator_liberated_telegram::GrammersAuthState::Connected { .. }
        );
        let (validated, tool_hash) = {
            let rt = self.runtime.lock().await;
            let resolved =
                validate_conversation_workdir(working_dir.as_deref(), &rt.config.vm_shared_dirs)?;
            if let Some(ref guest_path) = resolved {
                if vm_ready {
                    let is_mounted = rt.active_vm_shared_dirs.iter().any(|f| {
                        format!("/home/dictator-liberated/shared/{}", f.name) == *guest_path
                            && rt.mounted_shared_dir_ids.iter().any(|id| id == &f.id)
                    });
                    if !is_mounted {
                        return Err(
                            "Folder is not mounted yet — restart the VM to mount it first"
                                .to_string(),
                        );
                    }
                }
            }
            let hash = chat_tool_catalog_hash(&rt.config, mtproto_connected);
            (resolved, hash)
        };

        let outcome = self
            .hermes_bridge
            .set_conversation_working_dir(
                &self.roots(),
                &self.persistence,
                &self.agent_link,
                &conversation_id,
                validated.clone(),
                &tool_hash,
            )
            .await?;
        emit_conversations_updated(app, &self.emitter, &outcome.summary.id);

        if vm_ready && matches!(*self.guest_executor, crate::commands::GuestControlExecutor::Live(_))
        {
            let hermes_bridge = Arc::clone(&self.hermes_bridge);
            let roots = self.roots();
            let guest_executor = Arc::clone(&self.guest_executor);
            let target_dir = validated.unwrap_or_else(|| "/home/dictator-liberated".to_string());
            let mut old_ids = Vec::new();
            if let Some(sid) = outcome.old_guest_db_session_id {
                old_ids.push(sid);
            }
            if let Some(sid) = outcome.old_hermes_session_id {
                if !old_ids.contains(&sid) {
                    old_ids.push(sid);
                }
            }
            let new_sid = if outcome.forked {
                outcome.new_hermes_session_id
            } else {
                None
            };
            tokio::spawn(async move {
                hermes_bridge
                    .fork_and_move_guest_hermes_session(
                        &roots,
                        &guest_executor,
                        &old_ids,
                        new_sid.as_deref(),
                        &target_dir,
                    )
                    .await;
            });
        }

        Ok(outcome.summary)
    }

    async fn cancel_pending_confirmations_for_conversation(&self, conversation_id: &str) {
        let tokens: Vec<String> = {
            let rt = self.runtime.lock().await;
            if rt
                .active_desktop_chat_turn
                .as_ref()
                .is_some_and(|t| t.conversation_id == conversation_id)
            {
                rt.active_confirm_payloads
                    .iter()
                    .filter(|p| p.telegram_preview.is_none())
                    .map(|p| p.token_hex.clone())
                    .collect()
            } else {
                Vec::new()
            }
        };
        for token_hex in tokens {
            let _ = self
                .resolve_confirmation_inner(crate::commands::ResolveConfirmationInput {
                    token_hex,
                    outcome: dictator_liberated_core::permissions_v2::ConfirmOutcome::DeclineOnce,
                    channel: Some(
                        dictator_liberated_core::permissions_v2::ConfirmChannel::DesktopAlert,
                    ),
                    key_trigger: None,
                })
                .await;
        }
    }

    pub async fn hermes_delete_conversation_inner(
        &self,
        conversation_id: String,
    ) -> Result<(), String> {
        let is_active_turn = self
            .runtime
            .lock()
            .await
            .active_desktop_chat_turn
            .as_ref()
            .is_some_and(|t| t.conversation_id == conversation_id);
        if is_active_turn {
            self.host_proxy.cancel_active_turn(Duration::from_secs(25));
            self.cancel_pending_confirmations_for_conversation(&conversation_id)
                .await;
        }
        self.hermes_bridge
            .delete_conversation(
                &self.roots(),
                &self.persistence,
                &self.agent_link,
                &self.vm_mgr,
                &self.guest_executor,
                &conversation_id,
            )
            .await?;
        emit_chat_queue_updated(None, &self.emitter, &conversation_id, Vec::new());
        emit_conversations_updated(None, &self.emitter, &conversation_id);
        Ok(())
    }

    pub async fn hermes_cancel_message_inner(&self, conversation_id: String) -> Result<(), String> {
        let chat_key = self
            .hermes_bridge
            .get_chat_key_for_conversation(
                &self.roots(),
                &self.persistence,
                &self.agent_link,
                &conversation_id,
            )
            .await?;
        let _ = self.agent_link.bump_cancel_epoch(&chat_key).await;
        self.host_proxy.cancel_active_turn(Duration::from_secs(25));
        self.cancel_pending_confirmations_for_conversation(&conversation_id)
            .await;
        Ok(())
    }

    pub async fn hermes_list_slash_commands_inner(&self) -> Vec<SlashCommandDescriptorDto> {
        let manifests: Vec<CustomPluginManifest> = self
            .plugin_mgr
            .list_custom()
            .await
            .unwrap_or_default()
            .into_iter()
            .filter(|m| {
                m.prompt_template
                    .as_deref()
                    .is_some_and(|t| !t.trim().is_empty())
            })
            .collect();

        let mut out: Vec<SlashCommandDescriptorDto> = suggested_commands(&manifests)
            .into_iter()
            .map(|c| {
                let (category, local_only, usage_hint) =
                    format_slash_command_category(&c.command, c.from_plugin);
                SlashCommandDescriptorDto {
                    command: c.command,
                    description: c.description,
                    usage_hint: usage_hint.map(ToString::to_string),
                    category: category.to_string(),
                    from_plugin: c.from_plugin,
                    local_only,
                }
            })
            .collect();

        for (cmd, desc, hint) in [
            ("new", "Start a new chat conversation", None),
            ("clear", "Clear all messages in the current chat", None),
            ("title", "Generate or set the current chat title", Some("[new title]")),
        ] {
            if !out.iter().any(|c| c.command == cmd) {
                out.push(SlashCommandDescriptorDto {
                    command: cmd.to_string(),
                    description: desc.to_string(),
                    usage_hint: hint.map(ToString::to_string),
                    category: "harness".to_string(),
                    from_plugin: false,
                    local_only: true,
                });
            }
        }
        out
    }

    pub async fn hermes_execute_slash_command_inner(
        &self,
        app: Option<&AppHandle>,
        conversation_id: Option<String>,
        input: String,
    ) -> Result<SlashCommandExecutionResultDto, String> {
        let Some(parsed) = parse_slash_command(&input) else {
            return Ok(SlashCommandExecutionResultDto {
                handled: false,
                local_only: false,
                action: Some("forward_to_agent".into()),
                reply_text: None,
                conversation: None,
                error: Some("Input is not a slash command".into()),
            });
        };

        let conv_id_opt = conversation_id
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string);

        let mut result: SlashCommandExecutionResultDto = match parsed.command.as_str() {
            "new" => {
                let title = (!parsed.trailing_payload.trim().is_empty())
                    .then(|| parsed.trailing_payload.trim().to_string());
                let conv = self.hermes_create_conversation_inner(title).await?;
                emit_conversations_updated(app, &self.emitter, &conv.summary.id);
                SlashCommandExecutionResultDto {
                    handled: true,
                    local_only: true,
                    action: Some("new_chat".into()),
                    reply_text: Some(format!("Created conversation '{}'.", conv.summary.title)),
                    conversation: Some(conv),
                    error: None,
                }
            }
            "clear" => {
                if let Some(ref cid) = conv_id_opt {
                    let conv = self
                        .hermes_bridge
                        .clear_conversation_messages(
                            &self.roots(),
                            &self.persistence,
                            &self.agent_link,
                            cid,
                        )
                        .await?;
                    let cleared_q = self.hermes_bridge.clear_queued_messages(cid).await;
                    emit_chat_queue_updated(app, &self.emitter, cid, cleared_q);
                    emit_conversations_updated(app, &self.emitter, cid);
                    SlashCommandExecutionResultDto {
                        handled: true,
                        local_only: true,
                        action: Some("clear_chat".into()),
                        reply_text: Some("Cleared conversation history.".into()),
                        conversation: Some(conv),
                        error: None,
                    }
                } else {
                    SlashCommandExecutionResultDto {
                        handled: true,
                        local_only: true,
                        action: Some("reply".into()),
                        reply_text: Some("No active conversation to clear.".into()),
                        conversation: None,
                        error: None,
                    }
                }
            }
            "title" => {
                if let Some(ref cid) = conv_id_opt {
                    let requested = parsed.trailing_payload.trim();
                    let updated_summary = if !requested.is_empty() {
                        self.hermes_rename_conversation_inner(cid.clone(), requested.to_string())
                            .await?
                    } else {
                        self.hermes_generate_conversation_title_inner(app, cid.clone())
                            .await?
                    };
                    let conv = self.hermes_get_conversation_inner(cid.clone()).await?;
                    emit_conversations_updated(app, &self.emitter, cid);
                    SlashCommandExecutionResultDto {
                        handled: true,
                        local_only: true,
                        action: Some("title_updated".into()),
                        reply_text: Some(format!("Conversation title: {}", updated_summary.title)),
                        conversation: Some(conv),
                        error: None,
                    }
                } else {
                    SlashCommandExecutionResultDto {
                        handled: true,
                        local_only: true,
                        action: Some("reply".into()),
                        reply_text: Some("Open a conversation first to set its title.".into()),
                        conversation: None,
                        error: None,
                    }
                }
            }
            "model" => {
                let requested = parsed.trailing_payload.trim();
                if requested.is_empty() {
                    let cfg = self.runtime.lock().await.config.clone();
                    let (conv_provider, conv_model) = if let Some(ref cid) = conv_id_opt {
                        self.hermes_bridge.get_conversation_model_binding(cid).await
                    } else {
                        (None, None)
                    };
                    let active_provider = conv_provider
                        .as_deref()
                        .filter(|s| !s.trim().is_empty())
                        .unwrap_or(cfg.provider_id.as_str());
                    let active_model = conv_model
                        .as_deref()
                        .filter(|s| !s.trim().is_empty())
                        .unwrap_or(cfg.primary_model.as_str());
                    SlashCommandExecutionResultDto {
                        handled: true,
                        local_only: true,
                        action: Some("reply".into()),
                        reply_text: Some(format!(
                            "Active provider: {} | model: {} | reasoning effort: {}",
                            active_provider,
                            if active_model.trim().is_empty() {
                                "(none)"
                            } else {
                                active_model
                            },
                            cfg.reasoning_effort.map(|e| e.as_str()).unwrap_or("default")
                        )),
                        conversation: None,
                        error: None,
                    }
                } else if let Some(ref cid) = conv_id_opt {
                    let (existing_provider, _) =
                        self.hermes_bridge.get_conversation_model_binding(cid).await;
                    let fallback_provider = {
                        let cfg = self.runtime.lock().await.config.clone();
                        (!cfg.provider_id.trim().is_empty()).then_some(cfg.provider_id)
                    };
                    let provider_to_set = existing_provider.or(fallback_provider);
                    self.hermes_set_conversation_model_inner(
                        app,
                        cid.clone(),
                        provider_to_set,
                        Some(requested.to_string()),
                    )
                    .await?;
                    let conv = self.hermes_get_conversation_inner(cid.clone()).await.ok();
                    SlashCommandExecutionResultDto {
                        handled: true,
                        local_only: true,
                        action: Some("model_updated".into()),
                        reply_text: Some(format!(
                            "Switched this conversation's model to `{requested}`."
                        )),
                        conversation: conv,
                        error: None,
                    }
                } else {
                    SlashCommandExecutionResultDto {
                        handled: true,
                        local_only: true,
                        action: Some("reply".into()),
                        reply_text: Some(
                            "Open a conversation first to switch its model, or change the default model in Settings."
                                .into(),
                        ),
                        conversation: None,
                        error: None,
                    }
                }
            }
            "effort" => {
                let arg = parsed.args.first().map(|s| s.trim().to_ascii_lowercase());
                match arg.as_deref() {
                    None => {
                        let cfg = self.runtime.lock().await.config.clone();
                        let reply = dispatch_builtin_command(&parsed, &cfg, &[])
                            .map_err(|e| e.to_string())?;
                        SlashCommandExecutionResultDto {
                            handled: true,
                            local_only: true,
                            action: Some("reply".into()),
                            reply_text: Some(reply.reply_text),
                            conversation: None,
                            error: None,
                        }
                    }
                    Some("default" | "off" | "auto" | "none") => {
                        {
                            let mut rt = self.runtime.lock().await;
                            rt.config.reasoning_effort = None;
                            self.persist_config_and_seal(&rt).await;
                        }
                        let _ = self.emit_snapshot(app).await;
                        SlashCommandExecutionResultDto {
                            handled: true,
                            local_only: true,
                            action: Some("model_updated".into()),
                            reply_text: Some("Reasoning effort reset to provider default.".into()),
                            conversation: None,
                            error: None,
                        }
                    }
                    Some(level) => {
                        let effort_opt = match level {
                            "none" | "off" => Some(ReasoningEffort::None),
                            "minimal" => Some(ReasoningEffort::Minimal),
                            "low" => Some(ReasoningEffort::Low),
                            "medium" => Some(ReasoningEffort::Medium),
                            "high" => Some(ReasoningEffort::High),
                            "xhigh" | "extra_high" | "extra-high" => Some(ReasoningEffort::ExtraHigh),
                            "max" => Some(ReasoningEffort::Max),
                            _ => None,
                        };
                        if let Some(effort) = effort_opt {
                            {
                                let mut rt = self.runtime.lock().await;
                                rt.config.reasoning_effort = Some(effort);
                                self.persist_config_and_seal(&rt).await;
                            }
                            let _ = self.emit_snapshot(app).await;
                            SlashCommandExecutionResultDto {
                                handled: true,
                                local_only: true,
                                action: Some("model_updated".into()),
                                reply_text: Some(format!("Reasoning effort set to `{}`.", effort.as_str())),
                                conversation: None,
                                error: None,
                            }
                        } else {
                            SlashCommandExecutionResultDto {
                                handled: true,
                                local_only: true,
                                action: Some("reply".into()),
                                reply_text: Some(format!(
                                    "Unsupported reasoning effort '{level}'. Use low, medium, high, xhigh, or default."
                                )),
                                conversation: None,
                                error: Some(format!("Unsupported reasoning effort '{level}'")),
                            }
                        }
                    }
                }
            }
            "remember" => {
                let text = parsed.trailing_payload.trim();
                if text.is_empty() {
                    SlashCommandExecutionResultDto {
                        handled: true,
                        local_only: true,
                        action: Some("reply".into()),
                        reply_text: Some("Usage: /remember <fact to save>".into()),
                        conversation: None,
                        error: None,
                    }
                } else {
                    let item = self
                        .memory_store
                        .remember(
                            dictator_liberated_core::memory::MemoryKind::Fact,
                            text,
                            "slash",
                            Utc::now(),
                        )
                        .await
                        .map_err(|e| e.to_string())?;
                    let _ = self.emit_snapshot(app).await;
                    SlashCommandExecutionResultDto {
                        handled: true,
                        local_only: true,
                        action: Some("reply".into()),
                        reply_text: Some(format!("Saved to memory (#{}): {}", item.id, item.text)),
                        conversation: None,
                        error: None,
                    }
                }
            }
            "recall" => {
                let query = parsed.trailing_payload.trim();
                let reply = if query.is_empty() {
                    let items = self.memory_store.list().await.unwrap_or_default();
                    if items.is_empty() {
                        "No saved memories yet. Use /remember <fact> to store one.".to_string()
                    } else {
                        items
                            .iter()
                            .rev()
                            .take(8)
                            .map(|m| format!("- [#{}] {}", m.id, m.text))
                            .collect::<Vec<_>>()
                            .join("\n")
                    }
                } else {
                    let matches = self
                        .memory_store
                        .search_hybrid(query, None, &std::collections::HashMap::new(), 8)
                        .await
                        .unwrap_or_default();
                    if matches.is_empty() {
                        format!("No matching memories found for '{query}'.")
                    } else {
                        matches
                            .into_iter()
                            .map(|m| format!("- [#{}] {}", m.item.id, m.item.text))
                            .collect::<Vec<_>>()
                            .join("\n")
                    }
                };
                SlashCommandExecutionResultDto {
                    handled: true,
                    local_only: true,
                    action: Some("reply".into()),
                    reply_text: Some(reply),
                    conversation: None,
                    error: None,
                }
            }
            "memory" => {
                let sub = parsed.args.first().map(|s| s.trim().to_ascii_lowercase());
                let reply = match sub.as_deref() {
                    None | Some("list") => {
                        let items = self.memory_store.list().await.map_err(|e| e.to_string())?;
                        if items.is_empty() {
                            "No saved memories yet.".to_string()
                        } else {
                            items
                                .iter()
                                .map(|m| format!("#{} [{:?}] {}", m.id, m.kind, m.text))
                                .collect::<Vec<_>>()
                                .join("\n")
                        }
                    }
                    Some("clear") => {
                        let confirmed = parsed
                            .args
                            .get(1)
                            .is_some_and(|a| a.trim().eq_ignore_ascii_case("confirm"));
                        if !confirmed {
                            "To clear all saved memories, run: /memory clear confirm".to_string()
                        } else {
                            let count = self.memory_store.list().await.unwrap_or_default().len();
                            self.memory_store
                                .clear_all()
                                .await
                                .map_err(|e| e.to_string())?;
                            let _ = self.deep_memory.clear_all_memories().await;
                            let _ = self.emit_snapshot(app).await;
                            format!(
                                "Cleared {count} saved {}.",
                                if count == 1 { "memory" } else { "memories" }
                            )
                        }
                    }
                    Some("forget") => {
                        let id_opt = parsed
                            .args
                            .get(1)
                            .and_then(|s| s.trim().trim_start_matches('#').parse::<u64>().ok());
                        match id_opt {
                            Some(id) => {
                                let removed = self
                                    .memory_store
                                    .forget(id)
                                    .await
                                    .map_err(|e| e.to_string())?;
                                let _ = self.emit_snapshot(app).await;
                                if removed {
                                    format!("Forgot memory #{id}.")
                                } else {
                                    format!("Memory #{id} not found.")
                                }
                            }
                            None => "Usage: /memory forget <id>".to_string(),
                        }
                    }
                    Some("add") => {
                        let payload = parsed.trailing_payload.trim();
                        let text = payload
                            .get(3..)
                            .map(str::trim)
                            .unwrap_or("");
                        if text.is_empty() {
                            "Usage: /memory add <text>".to_string()
                        } else {
                            let item = self
                                .memory_store
                                .remember(
                                    dictator_liberated_core::memory::MemoryKind::Fact,
                                    text,
                                    "slash",
                                    Utc::now(),
                                )
                                .await
                                .map_err(|e| e.to_string())?;
                            let _ = self.emit_snapshot(app).await;
                            format!("Saved memory #{} [{:?}]: {}", item.id, item.kind, item.text)
                        }
                    }
                    Some(other) => format!(
                        "Unknown /memory subcommand '{other}'. Usage: /memory [list | add <text> | forget <id> | clear confirm]"
                    ),
                };
                SlashCommandExecutionResultDto {
                    handled: true,
                    local_only: true,
                    action: Some("reply".into()),
                    reply_text: Some(reply),
                    conversation: None,
                    error: None,
                }
            }
            "log" => {
                let n = parsed
                    .args
                    .first()
                    .and_then(|s| s.trim().parse::<usize>().ok())
                    .unwrap_or(20)
                    .clamp(1, 200);
                let entries = self.tail_activity_log_inner(Some(n), None, None).await?;
                let reply = if entries.is_empty() {
                    "Activity log is empty.".to_string()
                } else {
                    entries.join("\n")
                };
                SlashCommandExecutionResultDto {
                    handled: true,
                    local_only: true,
                    action: Some("reply".into()),
                    reply_text: Some(reply),
                    conversation: None,
                    error: None,
                }
            }
            "tasks" => {
                let (installing, active_chat, vm_phase) = {
                    let rt = self.runtime.lock().await;
                    (
                        rt.installing_plugin
                            .as_ref()
                            .map(|(slug, stage)| format!("plugin install '{slug}' ({stage:?})")),
                        rt.active_desktop_chat_turn
                            .as_ref()
                            .map(|t| format!("chat turn in {}", t.conversation_id)),
                        self.vm_mgr.phase().await,
                    )
                };
                let mut active = Vec::new();
                if let Some(p) = installing {
                    active.push(p);
                }
                if let Some(c) = active_chat {
                    active.push(c);
                }
                let reply = if active.is_empty() {
                    format!("No background tasks running (VM: {vm_phase:?}).")
                } else {
                    format!("Active tasks (VM: {vm_phase:?}): {}", active.join(", "))
                };
                SlashCommandExecutionResultDto {
                    handled: true,
                    local_only: true,
                    action: Some("reply".into()),
                    reply_text: Some(reply),
                    conversation: None,
                    error: None,
                }
            }
            "agents" => {
                let cfg = self.runtime.lock().await.config.clone();
                SlashCommandExecutionResultDto {
                    handled: true,
                    local_only: true,
                    action: Some("reply".into()),
                    reply_text: Some(format!(
                        "Active agent: Hermes (provider={}, model={}, effort={})",
                        cfg.provider_id,
                        if cfg.primary_model.trim().is_empty() {
                            "(none)"
                        } else {
                            cfg.primary_model.as_str()
                        },
                        cfg.reasoning_effort
                            .map(|e| e.as_str())
                            .unwrap_or("default")
                    )),
                    conversation: None,
                    error: None,
                }
            }
            "skills" => {
                let (installed_plugins, tool_count) = {
                    let rt = self.runtime.lock().await;
                    (
                        rt.installed_vm_plugins.clone(),
                        self.host_proxy.mcp_tools().await.len(),
                    )
                };
                let plugins_str = if installed_plugins.is_empty() {
                    "none".to_string()
                } else {
                    installed_plugins.join(", ")
                };
                SlashCommandExecutionResultDto {
                    handled: true,
                    local_only: true,
                    action: Some("reply".into()),
                    reply_text: Some(format!(
                        "Installed VM plugins: {plugins_str} | Host MCP tools: {tool_count}"
                    )),
                    conversation: None,
                    error: None,
                }
            }
            "plan" | "goal" | "loop" | "web" if parsed.trailing_payload.trim().is_empty() => {
                let usage = match parsed.command.as_str() {
                    "plan" => "Usage: /plan <task>",
                    "goal" => "Usage: /goal <objective>",
                    "loop" => "Usage: /loop <instruction>",
                    _ => "Usage: /web <query or url>",
                };
                SlashCommandExecutionResultDto {
                    handled: true,
                    local_only: true,
                    action: Some("reply".into()),
                    reply_text: Some(usage.to_string()),
                    conversation: None,
                    error: None,
                }
            }
            "status" | "commands" | "help" | "models" | "plugins" | "permissions" => {
                let (mut cfg, discovered, tg_policy) = {
                    let rt = self.runtime.lock().await;
                    (
                        rt.config.clone(),
                        rt.discovered_models.get(&rt.config.provider_id).cloned(),
                        rt.telegram_policy.clone(),
                    )
                };
                if parsed.command == "permissions" {
                    SlashCommandExecutionResultDto {
                        handled: true,
                        local_only: true,
                        action: Some("reply".into()),
                        reply_text: Some(format!(
                            "auto_approve={} vm_internet={} telegram_enabled={} telegram_full_access={} blocked_chats={}",
                            cfg.vm_auto_approve,
                            cfg.vm_internet,
                            tg_policy.enabled,
                            tg_policy.full_access,
                            tg_policy.blocked_chats.len(),
                        )),
                        conversation: None,
                        error: None,
                    }
                } else {
                    if cfg.allowed_models.is_empty() {
                        if let Some(list) = discovered {
                            cfg.allowed_models = list.into_iter().map(|m| m.id).collect();
                        }
                    }
                    let manifests: Vec<CustomPluginManifest> = self
                        .plugin_mgr
                        .list_custom()
                        .await
                        .unwrap_or_default()
                        .into_iter()
                        .filter(|m| {
                            m.prompt_template
                                .as_deref()
                                .is_some_and(|t| !t.trim().is_empty())
                        })
                        .collect();
                    let reply = dispatch_builtin_command(&parsed, &cfg, &manifests)
                        .map_err(|e| e.to_string())?;
                    SlashCommandExecutionResultDto {
                        handled: reply.handled,
                        local_only: true,
                        action: Some("reply".into()),
                        reply_text: Some(reply.reply_text),
                        conversation: None,
                        error: None,
                    }
                }
            }
            _ => SlashCommandExecutionResultDto {
                handled: false,
                local_only: false,
                action: Some("forward_to_agent".into()),
                reply_text: None,
                conversation: None,
                error: None,
            },
        };

        if result.handled
            && matches!(result.action.as_deref(), Some("reply") | Some("model_updated"))
            && result.conversation.is_none()
        {
            if let Some(ref cid) = conv_id_opt {
                let cfg = self.runtime.lock().await.config.clone();
                let roots = self.roots();
                if let Ok((_, _, _user_msg_id, assistant_msg_id, _)) = self
                    .hermes_bridge
                    .prepare_desktop_turn(
                        &roots,
                        &self.persistence,
                        &self.agent_link,
                        cid,
                        input.trim(),
                        &cfg.primary_model,
                        Some(&cfg.provider_id),
                        Vec::new(),
                    )
                    .await
                {
                    let reply = result.reply_text.clone().unwrap_or_default();
                    if let Ok(detail) = self
                        .hermes_bridge
                        .finalize_desktop_turn(
                            &roots,
                            &self.persistence,
                            cid,
                            &assistant_msg_id,
                            DesktopTurnOutcome {
                                content: reply,
                                status: "complete",
                                error: result.error.clone(),
                                tool_invocations: Vec::new(),
                                context_usage: None,
                                reasoning: None,
                                thinking_duration_ms: None,
                            },
                        )
                        .await
                    {
                        result.conversation = Some(detail);
                        emit_conversations_updated(app, &self.emitter, cid);
                    }
                }
            }
        }

        Ok(result)
    }

    pub async fn hermes_generate_conversation_title_inner(
        &self,
        app: Option<&AppHandle>,
        conversation_id: String,
    ) -> Result<HermesConversationSummaryDto, String> {
        let (custom_title, prior_turns) = self
            .hermes_bridge
            .get_conversation_for_title_gen(
                &self.roots(),
                &self.persistence,
                &self.agent_link,
                &conversation_id,
            )
            .await?;
        let first_prompt = prior_turns
            .iter()
            .find(|t| t.role == "user")
            .map(|t| t.text.as_str())
            .unwrap_or("New chat");
        let fallback_title = derive_title_from_prompt(first_prompt);
        if custom_title {
            let detail = self
                .hermes_get_conversation_inner(conversation_id)
                .await?;
            return Ok(detail.summary);
        }

        // 1. Prefer the authentic AI-generated session title that Hermes wrote to its own state.db.
        if self.vm_mgr.phase().await == VmPhase::Ready
            && matches!(
                self.guest_executor.as_ref(),
                crate::commands::GuestControlExecutor::Live(_)
            )
        {
            let changed = self
                .hermes_bridge
                .sync_guest_sessions_now(
                    &self.roots(),
                    &self.persistence,
                    &self.agent_link,
                    &self.vm_mgr,
                    &self.guest_executor,
                    true,
                )
                .await;
            if let Ok(detail) = self
                .hermes_get_conversation_inner(conversation_id.clone())
                .await
            {
                if detail.summary.title_auto_generated == Some(true) {
                    if changed {
                        emit_conversations_updated(app, &self.emitter, "");
                    }
                    return Ok(detail.summary);
                }
            }
        }

        let cfg = self.runtime.lock().await.config.clone();
        let title_model = cfg
            .fast_lane_model
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or(&cfg.primary_model)
            .to_string();

        // 2. Fallback: ask Hermes gateway directly for a concise AI title if Hermes didn't save one.
        let mut ai_generated_title: Option<String> = None;
        if self.vm_mgr.phase().await == VmPhase::Ready && !title_model.trim().is_empty() {
            self.host_proxy.clear_turn_cancellation();
            self.hermes_bridge
                .ensure_guest_bearer_synced(&self.roots(), &self.guest_executor, &self.agent_link)
                .await;
            if let Ok(Ok(stream)) = tokio::time::timeout(
                Duration::from_secs(15),
                self.hermes_bridge.connect_hermes_gateway(&self.vm_mgr),
            )
            .await
            {
                let bearer = self.hermes_bridge.effective_bearer(&self.agent_link).await;
                let snippet: String = prior_turns
                    .iter()
                    .take(4)
                    .map(|t| {
                        let clipped: String = t.text.chars().take(280).collect();
                        format!("{}: {}", t.role, clipped)
                    })
                    .collect::<Vec<_>>()
                    .join("\n");
                let title_prompt = format!(
                    "Conversation excerpt:\n{snippet}\n\nOutput a concise 2 to 6 word title:"
                );
                let session_id = format!("titlegen_{conversation_id}");
                let res = tokio::time::timeout(
                    Duration::from_secs(25),
                    dispatch_turn_over_vsock_rich(
                        stream,
                        &bearer,
                        &session_id,
                        &title_model,
                        &title_prompt,
                        Some("You generate concise 2 to 6 word chat titles in the exact language of the user prompt. Output ONLY the title text without quotes, bullets, or markdown."),
                        &[],
                        None,
                        DispatchTurnOptions {
                            reasoning_effort: Some(ReasoningEffort::None),
                            attachments: &[],
                            stream: false,
                            max_tokens: Some(96),
                            temperature: Some(0.2),
                            working_dir: None,
                            idempotency_key: None,
                        },
                        None::<fn(SseStreamEvent)>,
                    ),
                )
                .await;
                match res {
                    Ok(Ok(turn)) => {
                        if let Some(clean) = sanitize_generated_title(&turn.output.text) {
                            ai_generated_title = Some(clean);
                        }
                    }
                    Ok(Err(err)) => {
                        tracing::warn!(
                            target: "hermes_chat",
                            conversation_id = %conversation_id,
                            error = %err,
                            "auxiliary title_generation failed; falling back to local prompt title"
                        );
                    }
                    Err(_) => {
                        tracing::warn!(
                            target: "hermes_chat",
                            conversation_id = %conversation_id,
                            "auxiliary title_generation timed out; falling back to local prompt title"
                        );
                    }
                }
            }
        }

        if let Some(clean_title) = ai_generated_title {
            if let Some(updated) = self
                .hermes_bridge
                .apply_auto_generated_title(
                    &self.roots(),
                    &self.persistence,
                    &conversation_id,
                    &clean_title,
                    true,
                )
                .await?
            {
                emit_conversations_updated(app, &self.emitter, "");
                return Ok(updated);
            }
        } else if !fallback_title.trim().is_empty() {
            // Deterministic local fallback title (<= 48 chars) when auxiliary title_generation fails (e.g. HTTP 502).
            if let Ok(Some(updated)) = self
                .hermes_bridge
                .apply_fallback_local_title(
                    &self.roots(),
                    &self.persistence,
                    &conversation_id,
                    first_prompt,
                )
                .await
            {
                emit_conversations_updated(app, &self.emitter, "");
                return Ok(updated);
            }
        }

        let detail = self
            .hermes_get_conversation_inner(conversation_id)
            .await?;
        Ok(detail.summary)
    }

    pub async fn hermes_send_message_inner(
        &self,
        app: Option<&AppHandle>,
        conversation_id: Option<String>,
        prompt: String,
        attachments: Vec<HermesChatAttachmentInputDto>,
    ) -> Result<HermesConversationDetailDto, String> {
        self.hermes_send_message_with_model_inner(app, conversation_id, prompt, attachments, None, None)
            .await
    }

    pub async fn hermes_send_message_with_model_inner(
        &self,
        app: Option<&AppHandle>,
        conversation_id: Option<String>,
        prompt: String,
        attachments: Vec<HermesChatAttachmentInputDto>,
        model: Option<String>,
        provider_id: Option<String>,
    ) -> Result<HermesConversationDetailDto, String> {
        let trimmed_prompt = prompt.trim();
        if trimmed_prompt.is_empty() && attachments.is_empty() {
            return Err("Message cannot be empty.".into());
        }

        // Handle local slash commands immediately if applicable (before VM readiness check).
        if attachments.is_empty() && trimmed_prompt.starts_with('/') {
            let exec = self
                .hermes_execute_slash_command_inner(
                    app,
                    conversation_id.clone(),
                    trimmed_prompt.to_string(),
                )
                .await?;
            if exec.handled && exec.local_only {
                if let Some(conv) = exec.conversation {
                    return Ok(conv);
                }
                let target_conv_id = match conversation_id
                    .as_deref()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                {
                    Some(id) => id.to_string(),
                    None => {
                        self.hermes_create_conversation_inner(None)
                            .await?
                            .summary
                            .id
                    }
                };
                let (cfg, _) = {
                    let rt = self.runtime.lock().await;
                    (rt.config.clone(), rt.learn_from_usage)
                };
                let (_, _, _user_msg_id, assistant_msg_id, _) = self
                    .hermes_bridge
                    .prepare_desktop_turn(
                        &self.roots(),
                        &self.persistence,
                        &self.agent_link,
                        &target_conv_id,
                        trimmed_prompt,
                        &cfg.primary_model,
                        Some(&cfg.provider_id),
                        Vec::new(),
                    )
                    .await?;
                let reply = exec.reply_text.unwrap_or_default();
                let detail = self
                    .hermes_bridge
                    .finalize_desktop_turn(
                        &self.roots(),
                        &self.persistence,
                        &target_conv_id,
                        &assistant_msg_id,
                        DesktopTurnOutcome {
                            content: reply.clone(),
                            status: "complete",
                            error: None,
                            tool_invocations: Vec::new(),
                            context_usage: None,
                            reasoning: None,
                            thinking_duration_ms: None,
                        },
                    )
                    .await?;
                emit_chat_stream_event(
                    app,
                    &self.emitter,
                    &HermesChatStreamEventDto {
                        conversation_id: target_conv_id.clone(),
                        message_id: assistant_msg_id,
                        delta: reply,
                        reasoning_delta: None,
                        done: true,
                        error: None,
                        cancelled: Some(false),
                        tool_invocation: None,
                        context_usage: None,
                        title: Some(detail.summary.title.clone()),
                    },
                );
                emit_conversations_updated(app, &self.emitter, &target_conv_id);
                return Ok(detail);
            }
        }

        // Validate attachments strictly before mutating state.
        let core_attachments: Vec<ChatAttachmentPayload> = attachments
            .iter()
            .map(|a| ChatAttachmentPayload {
                id: a.id.clone(),
                name: a.name.clone(),
                mime_type: a.mime_type.clone(),
                size_bytes: a.size_bytes,
                kind: a.kind.clone(),
                base64_data: a.base64_data.clone(),
                text_content: a.text_content.clone(),
            })
            .collect();
        if !core_attachments.is_empty() {
            validate_and_build_user_content(trimmed_prompt, &core_attachments)
                .map_err(|e| e.to_string())?;
        }

        let phase = self.vm_mgr.phase().await;
        if phase != VmPhase::Ready {
            let reason = match phase {
                VmPhase::NotProvisioned => {
                    "Virtual computer is not set up yet. Set up and start the Computer first."
                        .to_string()
                }
                VmPhase::Stopped => {
                    "Virtual computer is stopped. Start the Computer to chat with Hermes."
                        .to_string()
                }
                VmPhase::Failed => {
                    "Virtual computer is in a failed state. Check Computer settings to repair or restart it."
                        .to_string()
                }
                _ => "Virtual computer is still starting up. Please wait until it is ready."
                    .to_string(),
            };
            return Err(reason);
        }

        let cfg = {
            let rt = self.runtime.lock().await;
            rt.config.clone()
        };
        if !cfg.provider_configured || cfg.primary_model.trim().is_empty() {
            return Err(
                "No AI model is configured. Connect an AI provider and choose a model in Model settings first."
                    .into(),
            );
        }

        let conversation_id = match conversation_id
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            Some(id) => {
                let id_str = id.to_string();
                let clean_model = model
                    .as_deref()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(ToString::to_string);
                let clean_provider = provider_id
                    .as_deref()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(ToString::to_string);
                if clean_model.is_some() || clean_provider.is_some() {
                    let (existing_provider, existing_model) =
                        self.hermes_bridge.get_conversation_model_binding(&id_str).await;
                    let _ = self
                        .hermes_set_conversation_model_inner(
                            app,
                            id_str.clone(),
                            clean_provider.or(existing_provider),
                            clean_model.or(existing_model),
                        )
                        .await;
                }
                id_str
            }
            None => {
                self.hermes_create_conversation_with_options_inner(None, None, model, provider_id)
                    .await?
                    .summary
                    .id
            }
        };

        let chat_key = self
            .hermes_bridge
            .get_chat_key_for_conversation(
                &self.roots(),
                &self.persistence,
                &self.agent_link,
                &conversation_id,
            )
            .await?;

        let queued_item = QueuedChatMessage {
            id: format!("q_{}", uuid::Uuid::new_v4().simple()),
            conversation_id: conversation_id.clone(),
            prompt: prompt.clone(),
            attachments: attachments.clone(),
            source: "chat".to_string(),
            created_at_ms: now_epoch_ms_chat(),
        };
        match self
            .hermes_bridge
            .begin_stream_or_enqueue(&conversation_id, &chat_key, queued_item)
            .await?
        {
            BeginStreamOrEnqueue::Queued { queue, .. } => {
                emit_chat_queue_updated(app, &self.emitter, &conversation_id, queue);
                let mut detail = self.hermes_get_conversation_inner(conversation_id).await?;
                detail.queued = Some(true);
                return Ok(detail);
            }
            BeginStreamOrEnqueue::Started => {}
        }

        self.run_claimed_desktop_turn(app, conversation_id, chat_key, prompt, attachments)
            .await
    }

    pub(crate) fn run_claimed_desktop_turn<'a>(
        &'a self,
        app: Option<&'a AppHandle>,
        conversation_id: String,
        _claimed_chat_key: String,
        prompt: String,
        attachments: Vec<HermesChatAttachmentInputDto>,
    ) -> std::pin::Pin<
        Box<dyn std::future::Future<Output = Result<HermesConversationDetailDto, String>> + Send + 'a>,
    > {
        Box::pin(async move {
        let stream_guard =
            ActiveStreamGuard::new(Arc::clone(&self.hermes_bridge), conversation_id.clone());

        let trimmed_prompt = prompt.trim();
        let core_attachments: Vec<ChatAttachmentPayload> = attachments
            .iter()
            .map(|a| ChatAttachmentPayload {
                id: a.id.clone(),
                name: a.name.clone(),
                mime_type: a.mime_type.clone(),
                size_bytes: a.size_bytes,
                kind: a.kind.clone(),
                base64_data: a.base64_data.clone(),
                text_content: a.text_content.clone(),
            })
            .collect();
        if !core_attachments.is_empty() {
            if let Err(err) = validate_and_build_user_content(trimmed_prompt, &core_attachments) {
                stream_guard.finish().await;
                return Err(err.to_string());
            }
        }
        const MAX_PERSISTED_PREVIEW_DATA_URL_BYTES: usize = 1_500_000;
        let attachment_summaries: Vec<HermesChatAttachmentSummaryDto> = attachments
            .iter()
            .map(|a| HermesChatAttachmentSummaryDto {
                id: a.id.clone(),
                name: a.name.clone(),
                mime_type: a.mime_type.clone(),
                size_bytes: a.size_bytes,
                kind: a.kind.clone(),
                preview_data_url: a
                    .preview_data_url
                    .as_ref()
                    .filter(|u| u.len() <= MAX_PERSISTED_PREVIEW_DATA_URL_BYTES)
                    .cloned(),
            })
            .collect();

        let phase = self.vm_mgr.phase().await;
        if phase != VmPhase::Ready {
            stream_guard.finish().await;
            return Err("Virtual computer is not ready. Start the Computer to chat with Hermes.".into());
        }
        let (cfg, learn_from_usage, discovered_models, providers) = {
            let rt = self.runtime.lock().await;
            (
                rt.config.clone(),
                rt.learn_from_usage,
                rt.discovered_models.clone(),
                rt.connected_providers.clone(),
            )
        };
        let (conv_provider_opt, conv_model_opt) = self
            .hermes_bridge
            .get_conversation_model_binding(&conversation_id)
            .await;
        let effective_provider_id = conv_provider_opt
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(ToString::to_string)
            .unwrap_or_else(|| cfg.provider_id.clone());
        let effective_model = conv_model_opt
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(ToString::to_string)
            .unwrap_or_else(|| cfg.primary_model.clone());
        if !cfg.provider_configured || effective_model.trim().is_empty() {
            stream_guard.finish().await;
            return Err(
                "No AI model is configured. Connect an AI provider and choose a model in Model settings first."
                    .into(),
            );
        }
        let effective_base_url = if effective_provider_id == "normahub" {
            dictator_liberated_core::llm::normahub_base_url_for_model(&effective_model).to_string()
        } else {
            providers
                .get(&effective_provider_id)
                .map(|p| p.base_url.clone())
                .filter(|u| !u.trim().is_empty())
                .or_else(|| {
                    if effective_provider_id == cfg.provider_id && !cfg.llm_base_url.trim().is_empty() {
                        Some(cfg.llm_base_url.clone())
                    } else {
                        Self::default_base_url_for_provider(&effective_provider_id)
                            .map(ToString::to_string)
                    }
                })
                .unwrap_or_else(|| cfg.llm_base_url.clone())
        };

        self.hermes_bridge
            .ensure_guest_bearer_synced(&self.roots(), &self.guest_executor, &self.agent_link)
            .await;

        let initial_stream = match self
            .hermes_bridge
            .connect_hermes_gateway(&self.vm_mgr)
            .await
        {
            Ok(s) => s,
            Err(err) => {
                stream_guard.finish().await;
                return Err(format!(
                    "Hermes gateway is not reachable yet ({err}). Make sure the Computer is running."
                ));
            }
        };

        let effective_prompt_text = if trimmed_prompt.is_empty() {
            "Inspect the attached files or images."
        } else {
            trimmed_prompt
        };

        let (resolved_chat_key, prior_turns, user_msg_id, assistant_msg_id, is_first_turn) =
            match self
                .hermes_bridge
                .prepare_desktop_turn(
                    &self.roots(),
                    &self.persistence,
                    &self.agent_link,
                    &conversation_id,
                    effective_prompt_text,
                    &effective_model,
                    Some(&effective_provider_id),
                    attachment_summaries,
                )
                .await
            {
                Ok(v) => v,
                Err(err) => {
                    stream_guard.finish().await;
                    return Err(err);
                }
            };
        emit_conversations_updated(app, &self.emitter, &conversation_id);
        self.runtime.lock().await.recent_declines.clear();

        let chat_lock = self.agent_link.chat_lock(&resolved_chat_key).await;
        let _turn_guard = chat_lock.lock().await;

        self.host_proxy
            .set_active_turn_model_override(Some(TurnModelOverride {
                provider_id: effective_provider_id.clone(),
                base_url: effective_base_url,
                model: effective_model.clone(),
            }))
            .await;
        let turn_override_guard = TurnModelOverrideGuard::new(Arc::clone(&self.host_proxy));

        let mtproto_connected = matches!(
            self.grammers.auth_state().await,
            dictator_liberated_telegram::GrammersAuthState::Connected { .. }
        );
        let host_mcp_names: Vec<String> = self
            .host_proxy
            .mcp_tools()
            .await
            .into_iter()
            .filter_map(|v| {
                v.get("name")
                    .and_then(Value::as_str)
                    .map(ToString::to_string)
            })
            .collect();
        let tool_hash = chat_tool_catalog_hash(&cfg, mtproto_connected);
        let (mapping, reset) = self
            .agent_link
            .resolve_or_reset_session(&resolved_chat_key, &tool_hash, Utc::now())
            .await;
        self.hermes_bridge
            .update_session_id_for_conversation(
                &self.roots(),
                &self.persistence,
                &conversation_id,
                &mapping.session_id,
            )
            .await;

        let (conv_workdir, force_reseed, forked_from) = self
            .hermes_bridge
            .get_conversation_workdir_state(&conversation_id)
            .await;

        let (effective_workdir, shared_dirs_note) = {
            let rt = self.runtime.lock().await;
            let mounted_folders: Vec<&dictator_liberated_core::config::VmSharedFolderConfig> = rt
                .active_vm_shared_dirs
                .iter()
                .filter(|f| rt.mounted_shared_dir_ids.iter().any(|id| id == &f.id))
                .collect();

            let active_folder = conv_workdir.as_deref().and_then(|wd| {
                mounted_folders
                    .iter()
                    .copied()
                    .find(|f| format!("/home/dictator-liberated/shared/{}", f.name) == wd)
            });

            if let Some(active) = active_folder {
                let mode = if active.read_only {
                    "read-only"
                } else {
                    "read-write"
                };
                let guest_path = format!("/home/dictator-liberated/shared/{}", active.name);
                let ro_note = if active.read_only {
                    " This directory is mounted read-only; do not modify files in it."
                } else {
                    ""
                };
                let others: Vec<String> = mounted_folders
                    .iter()
                    .filter(|f| f.id != active.id)
                    .map(|f| {
                        let m = if f.read_only { "read-only" } else { "read-write" };
                        format!("/home/dictator-liberated/shared/{} ({m})", f.name)
                    })
                    .collect();
                let others_note = if others.is_empty() {
                    String::new()
                } else {
                    format!(" Other mounted host directories: {}.", others.join(", "))
                };
                let prefix = if force_reseed && forked_from.is_some() {
                    format!(
                        "[Session forked (/fork) and moved to active working directory: {guest_path} ({mode}). Previous session preserved as parent."
                    )
                } else {
                    format!("[Active working directory: {guest_path} ({mode}).")
                };
                (
                    Some(guest_path.clone()),
                    Some(format!(
                        "{prefix} Treat this directory as the current project root for all file reads/edits, searches, and terminal commands (use cwd=\"{guest_path}\" or cd into it first).{ro_note}{others_note}]"
                    )),
                )
            } else if !mounted_folders.is_empty() {
                let list: Vec<String> = mounted_folders
                    .iter()
                    .map(|f| {
                        let m = if f.read_only { "read-only" } else { "read-write" };
                        format!("/home/dictator-liberated/shared/{} ({m})", f.name)
                    })
                    .collect();
                let prefix = if force_reseed && forked_from.is_some() {
                    "[Session forked (/fork) and moved to active working directory: /home/dictator-liberated. Previous session preserved as parent."
                } else {
                    "[Active working directory: /home/dictator-liberated."
                };
                (
                    Some("/home/dictator-liberated".to_string()),
                    Some(format!(
                        "{prefix} Your default working/home directory is /home/dictator-liberated — create and save files, scripts, and outputs inside /home/dictator-liberated rather than ~/.hermes/cache/scratch unless explicitly asked otherwise. Mounted host directories available inside the VM: {}.]",
                        list.join(", ")
                    )),
                )
            } else if force_reseed && forked_from.is_some() {
                (
                    Some("/home/dictator-liberated".to_string()),
                    Some(
                        "[Session forked (/fork) and moved to active working directory: /home/dictator-liberated. Previous session preserved as parent. Your default working/home directory is /home/dictator-liberated — create and save files, scripts, and outputs inside /home/dictator-liberated rather than ~/.hermes/cache/scratch unless explicitly asked otherwise.]"
                            .to_string(),
                    ),
                )
            } else {
                (
                    Some("/home/dictator-liberated".to_string()),
                    Some(
                        "[Active working directory: /home/dictator-liberated. Your default working/home directory is /home/dictator-liberated — create and save files, scripts, and outputs inside /home/dictator-liberated rather than ~/.hermes/cache/scratch unless explicitly asked otherwise.]"
                            .to_string(),
                    ),
                )
            }
        };

        let compacted_summary = self
            .hermes_bridge
            .get_conversation_compaction_summary(&conversation_id)
            .await;

        let mut prior_turns = prior_turns;
        let mut seeded_preamble = {
            let history_frame = if (reset || force_reseed)
                && (!prior_turns.is_empty() || compacted_summary.is_some())
            {
                Some(AgentLink::build_history_framing(
                    &prior_turns,
                    compacted_summary.as_deref(),
                    &[],
                    false,
                    false,
                ))
            } else {
                None
            };
            let mut parts: Vec<String> = vec![
                crate::hermes_bridge::OWNER_MCP_PRIORITY_PREAMBLE.to_string(),
            ];
            let workdir_display = effective_workdir
                .as_deref()
                .unwrap_or("/home/dictator-liberated");
            parts.push(format!(
                "[Local Workspace Execution: You are operating directly inside Dictator's local Linux VM workspace at `{workdir_display}` with local shell and file tools. Always use your local file/terminal tools to create, edit, build, and run files directly inside `{workdir_display}` rather than dumping raw code scripts into chat or referencing non-existent remote paths like `/home/oai` or `/mnt/data`.]"
            ));
            if let Some(note) = shared_dirs_note {
                if !note.trim().is_empty() {
                    parts.push(note);
                }
            }
            if let Some(frame) = history_frame {
                if !frame.trim().is_empty() {
                    parts.push(frame);
                }
            }
            Some(parts.join("\n\n"))
        };

        let cancel_watch = self.agent_link.cancel_watch(&resolved_chat_key).await;
        self.host_proxy.clear_turn_cancellation();
        let bearer = self.hermes_bridge.effective_bearer(&self.agent_link).await;

        let saw_delta = Arc::new(AtomicBool::new(false));
        let streamed_buf = Arc::new(std::sync::Mutex::new(String::new()));
        let streamed_reasoning = Arc::new(std::sync::Mutex::new(String::new()));
        let turn_started_at = std::time::Instant::now();
        let first_text_at = Arc::new(std::sync::Mutex::new(Option::<std::time::Instant>::None));
        let streamed_tools = Arc::new(std::sync::Mutex::new(Vec::<HermesToolInvocationDto>::new()));
        let streamed_usage = Arc::new(std::sync::Mutex::new(Option::<SseUsageStats>::None));

        let prev_reported_tokens: u32 = self
            .hermes_bridge
            .get_conversation_last_used_tokens(&conversation_id)
            .await;

        let fmt_tok_short = |n: u32| -> String {
            if n >= 1000 {
                format!("{:.1}k", (n as f64) / 1000.0)
            } else {
                n.to_string()
            }
        };

        let is_compact_cmd =
            trimmed_prompt == "/compact" || trimmed_prompt.starts_with("/compact ");
        let should_auto_compact = !is_compact_cmd
            && !trimmed_prompt.starts_with('/')
            && cfg.auto_compact_tokens > 0
            && prior_turns.len() >= 4
            && prev_reported_tokens >= cfg.auto_compact_tokens;

        if should_auto_compact {
            let auto_cid = format!("compact-auto-{}", uuid::Uuid::new_v4().simple());
            let running_dto = HermesToolInvocationDto {
                id: auto_cid.clone(),
                tool_name: "context_compact".into(),
                display_name: "Auto-Compact".into(),
                source: "dictator_liberated_mcp".into(),
                mcp_server: Some("dictator_liberated_host_bridge".into()),
                status: "running".into(),
                started_at_ms: now_epoch_ms_chat(),
                finished_at_ms: None,
                summary: None,
                is_error: None,
            };
            if let Ok(mut list) = streamed_tools.lock() {
                list.push(running_dto.clone());
            }
            emit_chat_stream_event(
                app,
                &self.emitter,
                &HermesChatStreamEventDto {
                    conversation_id: conversation_id.clone(),
                    message_id: assistant_msg_id.clone(),
                    delta: String::new(),
                    reasoning_delta: None,
                    done: false,
                    error: None,
                    cancelled: None,
                    tool_invocation: Some(running_dto),
                    context_usage: None,
                    title: None,
                },
            );
            if let Ok(compact_stream) = self.hermes_bridge.connect_hermes_gateway(&self.vm_mgr).await {
                let compact_opts = DispatchTurnOptions {
                    reasoning_effort: Some(ReasoningEffort::None),
                    attachments: &[],
                    stream: false,
                    max_tokens: None,
                    temperature: None,
                    working_dir: effective_workdir.as_deref(),
                    idempotency_key: None,
                };
                match dispatch_turn_over_vsock_rich(
                    compact_stream,
                    &bearer,
                    &mapping.session_id,
                    &effective_model,
                    HIDDEN_COMPACT_PROMPT,
                    seeded_preamble.as_deref(),
                    &prior_turns,
                    Some(&cancel_watch),
                    compact_opts,
                    None::<fn(SseStreamEvent)>,
                )
                .await
                {
                    Ok(compact_out) if !compact_out.cancelled && !compact_out.output.text.trim().is_empty() => {
                        let summary_text = compact_out.output.text.trim().to_string();
                        let after_tokens = compact_out
                            .output
                            .usage
                            .map(|u| u.completion_tokens.max(120))
                            .unwrap_or_else(|| ((summary_text.chars().count() / 4) as u32).max(120));
                        let saved = prev_reported_tokens.saturating_sub(after_tokens);
                        let summary_label = if saved > 0 {
                            format!("saved {} tokens", fmt_tok_short(saved))
                        } else {
                            "Context compacted".to_string()
                        };
                        let _ = self
                            .hermes_bridge
                            .apply_conversation_compaction(
                                &self.roots(),
                                &self.persistence,
                                &self.agent_link,
                                &conversation_id,
                                &tool_hash,
                                summary_text.clone(),
                                None,
                            )
                            .await;
                        let compacted_frame = AgentLink::build_history_framing(
                            &[],
                            Some(&summary_text),
                            &[],
                            false,
                            false,
                        );
                        seeded_preamble = Some(match seeded_preamble {
                            Some(existing) => format!("{existing}\n\n{compacted_frame}"),
                            None => compacted_frame,
                        });
                        prior_turns.clear();
                        let done_dto = streamed_tools.lock().ok().and_then(|mut list| {
                            let inv = list.iter_mut().find(|t| t.id == auto_cid)?;
                            inv.status = "completed".to_string();
                            inv.finished_at_ms = Some(now_epoch_ms_chat());
                            inv.summary = Some(summary_label);
                            Some(inv.clone())
                        });
                        if let Some(dto) = done_dto {
                            emit_chat_stream_event(
                                app,
                                &self.emitter,
                                &HermesChatStreamEventDto {
                                    conversation_id: conversation_id.clone(),
                                    message_id: assistant_msg_id.clone(),
                                    delta: String::new(),
                                    reasoning_delta: None,
                                    done: false,
                                    error: None,
                                    cancelled: None,
                                    tool_invocation: Some(dto),
                                    context_usage: None,
                                    title: None,
                                },
                            );
                        }
                    }
                    _ => {
                        let err_dto = streamed_tools.lock().ok().and_then(|mut list| {
                            let inv = list.iter_mut().find(|t| t.id == auto_cid)?;
                            inv.status = "error".to_string();
                            inv.finished_at_ms = Some(now_epoch_ms_chat());
                            inv.is_error = Some(true);
                            Some(inv.clone())
                        });
                        if let Some(dto) = err_dto {
                            emit_chat_stream_event(
                                app,
                                &self.emitter,
                                &HermesChatStreamEventDto {
                                    conversation_id: conversation_id.clone(),
                                    message_id: assistant_msg_id.clone(),
                                    delta: String::new(),
                                    reasoning_delta: None,
                                    done: false,
                                    error: None,
                                    cancelled: None,
                                    tool_invocation: Some(dto),
                                    context_usage: None,
                                    title: None,
                                },
                            );
                        }
                    }
                }
            }
        }

        let compact_before_tokens: u32 = if is_compact_cmd {
            if prev_reported_tokens > 0 {
                prev_reported_tokens
            } else {
                let prior_chars: usize = prior_turns.iter().map(|t| t.text.chars().count()).sum();
                (prior_chars / 4) as u32
            }
        } else {
            0
        };
        let compact_tool_id: Option<String> = if is_compact_cmd {
            let id = format!("compact-{}", uuid::Uuid::new_v4().simple());
            let dto = HermesToolInvocationDto {
                id: id.clone(),
                tool_name: "context_compact".into(),
                display_name: "Context Compaction".into(),
                source: "dictator_liberated_mcp".into(),
                mcp_server: Some("dictator_liberated_host_bridge".into()),
                status: "running".into(),
                started_at_ms: now_epoch_ms_chat(),
                finished_at_ms: None,
                summary: Some(format!("Compacting {} messages…", prior_turns.len())),
                is_error: None,
            };
            if let Ok(mut list) = streamed_tools.lock() {
                list.push(dto.clone());
            }
            emit_chat_stream_event(
                app,
                &self.emitter,
                &HermesChatStreamEventDto {
                    conversation_id: conversation_id.clone(),
                    message_id: assistant_msg_id.clone(),
                    delta: String::new(),
                    reasoning_delta: None,
                    done: false,
                    error: None,
                    cancelled: None,
                    tool_invocation: Some(dto),
                    context_usage: None,
                    title: None,
                },
            );
            Some(id)
        } else {
            None
        };

        {
            let mut rt = self.runtime.lock().await;
            rt.active_desktop_chat_turn = Some(crate::hermes_bridge::ActiveDesktopChatTurn {
                conversation_id: conversation_id.clone(),
                message_id: assistant_msg_id.clone(),
                tools: Arc::clone(&streamed_tools),
            });
        }

        let make_event_cb = |app_clone: Option<AppHandle>,
                             emitter_clone: crate::events::EventEmitter,
                             conv_id: String,
                             msg_id: String,
                             saw_delta_flag: Arc<AtomicBool>,
                             buf_ref: Arc<std::sync::Mutex<String>>,
                             reasoning_ref: Arc<std::sync::Mutex<String>>,
                             first_text_ref: Arc<std::sync::Mutex<Option<std::time::Instant>>>,
                             tools_ref: Arc<std::sync::Mutex<Vec<HermesToolInvocationDto>>>,
                             usage_ref: Arc<std::sync::Mutex<Option<SseUsageStats>>>,
                             mcp_names: Vec<String>| {
            move |ev: SseStreamEvent| match ev {
                SseStreamEvent::TextDelta(delta) => {
                    saw_delta_flag.store(true, Ordering::SeqCst);
                    if !delta.is_empty() {
                        if let Ok(mut guard) = first_text_ref.lock() {
                            if guard.is_none() {
                                *guard = Some(std::time::Instant::now());
                            }
                        }
                        let completed_standard: Vec<HermesToolInvocationDto> =
                            if let Ok(mut list) = tools_ref.lock() {
                                let now_ms = now_epoch_ms_chat();
                                let mut done_list = Vec::new();
                                for tool in list.iter_mut() {
                                    if tool.status == "running" && tool.source == "standard" {
                                        tool.status = "completed".to_string();
                                        if tool.finished_at_ms.is_none() {
                                            tool.finished_at_ms = Some(now_ms);
                                        }
                                        done_list.push(tool.clone());
                                    }
                                }
                                done_list
                            } else {
                                Vec::new()
                            };
                        for done_tool in completed_standard {
                            let done_payload = HermesChatStreamEventDto {
                                conversation_id: conv_id.clone(),
                                message_id: msg_id.clone(),
                                delta: String::new(),
                                reasoning_delta: None,
                                done: false,
                                error: None,
                                cancelled: None,
                                tool_invocation: Some(done_tool),
                                context_usage: None,
                                title: None,
                            };
                            emit_chat_stream_event(
                                app_clone.as_ref(),
                                &emitter_clone,
                                &done_payload,
                            );
                        }
                    }
                    if let Ok(mut b) = buf_ref.lock() {
                        b.push_str(&delta);
                    }
                    let payload = HermesChatStreamEventDto {
                        conversation_id: conv_id.clone(),
                        message_id: msg_id.clone(),
                        delta,
                        reasoning_delta: None,
                        done: false,
                        error: None,
                        cancelled: None,
                        tool_invocation: None,
                        context_usage: None,
                        title: None,
                    };
                    emit_chat_stream_event(app_clone.as_ref(), &emitter_clone, &payload);
                }
                SseStreamEvent::ReasoningDelta(reasoning_delta) => {
                    saw_delta_flag.store(true, Ordering::SeqCst);
                    if let Ok(mut r) = reasoning_ref.lock() {
                        r.push_str(&reasoning_delta);
                    }
                    let payload = HermesChatStreamEventDto {
                        conversation_id: conv_id.clone(),
                        message_id: msg_id.clone(),
                        delta: String::new(),
                        reasoning_delta: Some(reasoning_delta),
                        done: false,
                        error: None,
                        cancelled: None,
                        tool_invocation: None,
                        context_usage: None,
                        title: None,
                    };
                    emit_chat_stream_event(app_clone.as_ref(), &emitter_clone, &payload);
                }
                SseStreamEvent::ToolCall(tc) => {
                    saw_delta_flag.store(true, Ordering::SeqCst);
                    let (source, mcp_server) = classify_tool_source(&tc.tool_name, &mcp_names);
                    let display_name = humanize_tool_display_name(&tc.tool_name);
                    let now_ms = now_epoch_ms_chat();
                    let mut prior_completed_standard: Vec<HermesToolInvocationDto> = Vec::new();
                    let dto = if let Ok(mut list) = tools_ref.lock() {
                        if tc.status == "running" {
                            for prev in list.iter_mut() {
                                if prev.id != tc.id
                                    && prev.status == "running"
                                    && prev.source == "standard"
                                {
                                    prev.status = "completed".to_string();
                                    if prev.finished_at_ms.is_none() {
                                        prev.finished_at_ms = Some(now_ms);
                                    }
                                    prior_completed_standard.push(prev.clone());
                                }
                            }
                        }
                        if let Some(existing) = list.iter_mut().find(|t| t.id == tc.id) {
                            existing.status = tc.status.clone();
                            if tc.summary.is_some() {
                                existing.summary = tc.summary.clone();
                            }
                            if tc.status == "completed" || tc.status == "error" {
                                existing.finished_at_ms = Some(now_ms);
                            }
                            if tc.is_error {
                                existing.is_error = Some(true);
                            }
                            existing.clone()
                        } else {
                            let item = HermesToolInvocationDto {
                                id: tc.id,
                                tool_name: tc.tool_name,
                                display_name,
                                source: source.to_string(),
                                mcp_server,
                                status: tc.status.clone(),
                                started_at_ms: now_ms,
                                finished_at_ms: (tc.status == "completed" || tc.status == "error")
                                    .then_some(now_ms),
                                summary: tc.summary,
                                is_error: tc.is_error.then_some(true),
                            };
                            list.push(item.clone());
                            item
                        }
                    } else {
                        HermesToolInvocationDto {
                            id: tc.id,
                            tool_name: tc.tool_name,
                            display_name,
                            source: source.to_string(),
                            mcp_server,
                            status: tc.status,
                            started_at_ms: now_ms,
                            finished_at_ms: None,
                            summary: tc.summary,
                            is_error: tc.is_error.then_some(true),
                        }
                    };
                    for done_tool in prior_completed_standard {
                        let done_payload = HermesChatStreamEventDto {
                            conversation_id: conv_id.clone(),
                            message_id: msg_id.clone(),
                            delta: String::new(),
                            reasoning_delta: None,
                            done: false,
                            error: None,
                            cancelled: None,
                            tool_invocation: Some(done_tool),
                            context_usage: None,
                            title: None,
                        };
                        emit_chat_stream_event(app_clone.as_ref(), &emitter_clone, &done_payload);
                    }
                    let payload = HermesChatStreamEventDto {
                        conversation_id: conv_id.clone(),
                        message_id: msg_id.clone(),
                        delta: String::new(),
                        reasoning_delta: None,
                        done: false,
                        error: None,
                        cancelled: None,
                        tool_invocation: Some(dto),
                        context_usage: None,
                        title: None,
                    };
                    emit_chat_stream_event(app_clone.as_ref(), &emitter_clone, &payload);
                }
                SseStreamEvent::Usage(u) => {
                    if let Ok(mut guard) = usage_ref.lock() {
                        *guard = Some(u);
                    }
                }
            }
        };

        if is_compact_cmd {
            let cid = compact_tool_id
                .clone()
                .unwrap_or_else(|| format!("compact-{}", uuid::Uuid::new_v4().simple()));
            let context_window = resolve_model_context_window(
                &discovered_models,
                &effective_provider_id,
                &effective_model,
            );
            let (done_summary, is_err, new_usage_opt, cancelled_flag) =
                if prior_turns.is_empty() && compacted_summary.is_none() {
                    (Some("Nothing to compact".to_string()), false, None, false)
                } else {
                    let focus = trimmed_prompt
                        .strip_prefix("/compact")
                        .map(str::trim)
                        .unwrap_or("");
                    let compact_prompt = if focus.is_empty() {
                        HIDDEN_COMPACT_PROMPT.to_string()
                    } else {
                        format!("{HIDDEN_COMPACT_PROMPT}\nFocus especially on: {focus}")
                    };
                    let compact_opts = DispatchTurnOptions {
                        reasoning_effort: Some(ReasoningEffort::None),
                        attachments: &[],
                        stream: false,
                        max_tokens: None,
                        temperature: None,
                        working_dir: effective_workdir.as_deref(),
                        idempotency_key: None,
                    };
                    match dispatch_turn_over_vsock_rich(
                        initial_stream,
                        &bearer,
                        &mapping.session_id,
                        &effective_model,
                        &compact_prompt,
                        seeded_preamble.as_deref(),
                        &prior_turns,
                        Some(&cancel_watch),
                        compact_opts,
                        None::<fn(SseStreamEvent)>,
                    )
                    .await
                    {
                        Ok(compact_out) if compact_out.cancelled => {
                            (Some("Cancelled".to_string()), true, None, true)
                        }
                        Ok(compact_out) if !compact_out.output.text.trim().is_empty() => {
                            let summary_text = compact_out.output.text.trim().to_string();
                            let after_tokens =
                                ((summary_text.chars().count() / 4) as u32).max(120);
                            let new_usage = HermesContextUsageDto {
                                used_tokens: after_tokens,
                                prompt_tokens: after_tokens,
                                completion_tokens: 0,
                                context_window,
                                remaining_tokens: context_window.saturating_sub(after_tokens),
                                estimated: true,
                            };
                            let _ = self
                                .hermes_bridge
                                .apply_conversation_compaction(
                                    &self.roots(),
                                    &self.persistence,
                                    &self.agent_link,
                                    &conversation_id,
                                    &tool_hash,
                                    summary_text,
                                    Some(new_usage.clone()),
                                )
                                .await;
                            let saved = compact_before_tokens.saturating_sub(after_tokens);
                            let label = if saved > 0 {
                                format!("saved {} tokens", fmt_tok_short(saved))
                            } else {
                                "Context compacted".to_string()
                            };
                            (Some(label), false, Some(new_usage), false)
                        }
                        _ => (Some("Compaction failed".to_string()), true, None, false),
                    }
                };

            let done_dto = streamed_tools.lock().ok().and_then(|mut list| {
                let inv = list.iter_mut().find(|t| t.id == cid)?;
                inv.status = if is_err {
                    "error".to_string()
                } else {
                    "completed".to_string()
                };
                inv.finished_at_ms = Some(now_epoch_ms_chat());
                inv.summary = done_summary;
                if is_err {
                    inv.is_error = Some(true);
                }
                Some(inv.clone())
            });
            let recorded_tools = streamed_tools
                .lock()
                .map(|t| t.clone())
                .unwrap_or_default();
            {
                let mut rt = self.runtime.lock().await;
                if rt
                    .active_desktop_chat_turn
                    .as_ref()
                    .is_some_and(|t| t.message_id == assistant_msg_id)
                {
                    rt.active_desktop_chat_turn = None;
                }
            }
            let detail = self
                .hermes_bridge
                .finalize_desktop_turn(
                    &self.roots(),
                    &self.persistence,
                    &conversation_id,
                    &assistant_msg_id,
                    DesktopTurnOutcome {
                        content: String::new(),
                        status: if cancelled_flag {
                            "cancelled"
                        } else {
                            "complete"
                        },
                        error: None,
                        tool_invocations: recorded_tools,
                        context_usage: new_usage_opt.clone(),
                        reasoning: None,
                        thinking_duration_ms: None,
                    },
                )
                .await?;
            emit_chat_stream_event(
                app,
                &self.emitter,
                &HermesChatStreamEventDto {
                    conversation_id: conversation_id.clone(),
                    message_id: assistant_msg_id.clone(),
                    delta: String::new(),
                    reasoning_delta: None,
                    done: true,
                    error: None,
                    cancelled: Some(cancelled_flag),
                    tool_invocation: done_dto,
                    context_usage: new_usage_opt,
                    title: None,
                },
            );
            emit_conversations_updated(app, &self.emitter, &conversation_id);
            turn_override_guard.clear().await;
            stream_guard.finish().await;
            return Ok(detail);
        }

        let dispatch_prompt_owned = expand_forwarded_slash_prompt(effective_prompt_text);
        let dispatch_prompt = dispatch_prompt_owned.as_str();

        let rich_opts = DispatchTurnOptions {
            reasoning_effort: cfg.reasoning_effort,
            attachments: &core_attachments,
            stream: true,
            max_tokens: None,
            temperature: None,
            working_dir: effective_workdir.as_deref(),
            idempotency_key: Some(assistant_msg_id.as_str()),
        };

        let mut dispatch_res = dispatch_turn_over_vsock_rich(
            initial_stream,
            &bearer,
            &mapping.session_id,
            &effective_model,
            dispatch_prompt,
            seeded_preamble.as_deref(),
            &prior_turns,
            Some(&cancel_watch),
            rich_opts.clone(),
            Some(make_event_cb(
                app.cloned(),
                self.emitter.clone(),
                conversation_id.clone(),
                assistant_msg_id.clone(),
                Arc::clone(&saw_delta),
                Arc::clone(&streamed_buf),
                Arc::clone(&streamed_reasoning),
                Arc::clone(&first_text_at),
                Arc::clone(&streamed_tools),
                Arc::clone(&streamed_usage),
                host_mcp_names.clone(),
            )),
        )
        .await;

        if matches!(&dispatch_res, Err(CoreError::Proxy(msg)) if msg.contains("401"))
            && !saw_delta.load(Ordering::SeqCst)
        {
            self.hermes_bridge
                .sync_guest_bearer(&self.roots(), &self.guest_executor, &self.agent_link)
                .await;
            let refreshed = self.hermes_bridge.effective_bearer(&self.agent_link).await;
            if let Ok(retry_stream) = self
                .hermes_bridge
                .connect_hermes_gateway(&self.vm_mgr)
                .await
            {
                dispatch_res = dispatch_turn_over_vsock_rich(
                    retry_stream,
                    &refreshed,
                    &mapping.session_id,
                    &effective_model,
                    dispatch_prompt,
                    seeded_preamble.as_deref(),
                    &prior_turns,
                    Some(&cancel_watch),
                    rich_opts,
                    Some(make_event_cb(
                        app.cloned(),
                        self.emitter.clone(),
                        conversation_id.clone(),
                        assistant_msg_id.clone(),
                        Arc::clone(&saw_delta),
                        Arc::clone(&streamed_buf),
                        Arc::clone(&streamed_reasoning),
                        Arc::clone(&first_text_at),
                        Arc::clone(&streamed_tools),
                        Arc::clone(&streamed_usage),
                        host_mcp_names,
                    )),
                )
                .await;
            }
        }

        if force_reseed && dispatch_res.is_ok() {
            self.hermes_bridge
                .clear_force_history_reseed(&self.roots(), &self.persistence, &conversation_id)
                .await;
        }

        {
            let mut rt = self.runtime.lock().await;
            if rt
                .active_desktop_chat_turn
                .as_ref()
                .is_some_and(|t| t.message_id == assistant_msg_id)
            {
                rt.active_desktop_chat_turn = None;
            }
        }

        let mut was_cancelled = false;
        let result = match dispatch_res {
            Ok(outcome) => {
                was_cancelled = outcome.cancelled;
                let status = if outcome.cancelled {
                    "cancelled"
                } else {
                    "complete"
                };
                let final_text = if outcome.output.text.is_empty() {
                    streamed_buf.lock().map(|b| b.clone()).unwrap_or_default()
                } else {
                    outcome.output.text.clone()
                };
                let compacted_after_tokens = ((final_text.chars().count() / 4) as u32).max(120);
                let compact_done_dto = if let Some(ref cid) = compact_tool_id {
                    let summary = if outcome.cancelled {
                        Some("Cancelled".into())
                    } else if compact_before_tokens > compacted_after_tokens {
                        let saved = compact_before_tokens.saturating_sub(compacted_after_tokens);
                        Some(format!("saved {} tokens", fmt_tok_short(saved)))
                    } else {
                        Some("Context compacted".into())
                    };
                    streamed_tools.lock().ok().and_then(|mut list| {
                        let inv = list.iter_mut().find(|t| &t.id == cid)?;
                        inv.status = if outcome.cancelled {
                            "error".to_string()
                        } else {
                            "completed".to_string()
                        };
                        inv.finished_at_ms = Some(now_epoch_ms_chat());
                        inv.summary = summary;
                        if outcome.cancelled {
                            inv.is_error = Some(true);
                        }
                        Some(inv.clone())
                    })
                } else {
                    None
                };
                let recorded_tools = streamed_tools
                    .lock()
                    .map(|mut t| {
                        let now_ms = now_epoch_ms_chat();
                        for inv in t.iter_mut() {
                            if inv.status == "running" {
                                inv.status = if outcome.cancelled {
                                    "error".to_string()
                                } else {
                                    "completed".to_string()
                                };
                                inv.finished_at_ms.get_or_insert(now_ms);
                            }
                        }
                        t.clone()
                    })
                    .unwrap_or_default();

                let context_window = resolve_model_context_window(
                    &discovered_models,
                    &effective_provider_id,
                    &effective_model,
                );
                let usage_opt = self
                    .host_proxy
                    .latest_llm_usage_since(turn_started_at)
                    .or(outcome.output.usage)
                    .or_else(|| streamed_usage.lock().ok().and_then(|g| *g));
                let context_usage = usage_opt.map(|u| {
                    let used = u
                        .total_tokens
                        .max(u.prompt_tokens.saturating_add(u.completion_tokens));
                    HermesContextUsageDto {
                        used_tokens: used,
                        prompt_tokens: u.prompt_tokens,
                        completion_tokens: u.completion_tokens,
                        context_window,
                        remaining_tokens: context_window.saturating_sub(used),
                        estimated: false,
                    }
                });

                let final_reasoning = streamed_reasoning
                    .lock()
                    .ok()
                    .map(|r| r.trim().to_string())
                    .filter(|r| !r.is_empty());
                let thinking_duration_ms = final_reasoning.as_ref().map(|_| {
                    let end = first_text_at
                        .lock()
                        .ok()
                        .and_then(|g| *g)
                        .unwrap_or_else(std::time::Instant::now);
                    end.saturating_duration_since(turn_started_at).as_millis() as u64
                });

                let detail = self
                    .hermes_bridge
                    .finalize_desktop_turn(
                        &self.roots(),
                        &self.persistence,
                        &conversation_id,
                        &assistant_msg_id,
                        DesktopTurnOutcome {
                            content: final_text.clone(),
                            status,
                            error: None,
                            tool_invocations: recorded_tools,
                            context_usage: context_usage.clone(),
                            reasoning: final_reasoning,
                            thinking_duration_ms,
                        },
                    )
                    .await?;

                emit_chat_stream_event(
                    app,
                    &self.emitter,
                    &HermesChatStreamEventDto {
                        conversation_id: conversation_id.clone(),
                        message_id: assistant_msg_id.clone(),
                        delta: String::new(),
                        reasoning_delta: None,
                        done: true,
                        error: None,
                        cancelled: Some(outcome.cancelled),
                        tool_invocation: compact_done_dto,
                        context_usage: detail.summary.context_usage.clone().or(context_usage),
                        title: None,
                    },
                );
                emit_conversations_updated(app, &self.emitter, &conversation_id);

                if !outcome.cancelled && !final_text.trim().is_empty() {
                    let focused = app
                        .map(crate::windows::is_main_window_focused)
                        .unwrap_or(false);
                    let active_section = self.runtime.lock().await.active_section.clone();
                    tracing::debug!(
                        focused,
                        active_section = %active_section,
                        "playing AgentReply sound cue"
                    );
                    self.sound_player
                        .play(dictator_liberated_core::dictation::chimes::ChimeKind::AgentReply);
                    if let Some(app_handle) = app {
                        let cleaned_preview: String = final_text
                            .replace(['#', '*', '`'], "")
                            .split_whitespace()
                            .collect::<Vec<_>>()
                            .join(" ");
                        let preview = if cleaned_preview.chars().count() > 140 {
                            format!(
                                "{}…",
                                cleaned_preview.chars().take(139).collect::<String>().trim_end()
                            )
                        } else {
                            cleaned_preview
                        };
                        let reply_payload = crate::windows::ReplyToastPayload {
                            conversation_id: conversation_id.clone(),
                            title: detail.summary.title.clone(),
                            preview,
                            model: detail.summary.model.clone(),
                            timestamp_ms: now_epoch_ms_chat(),
                        };
                        let _ = app_handle.emit("dictator-liberated://chat-reply-activity", &reply_payload);
                        crate::windows::show_reply_toast(app_handle, reply_payload);
                    }
                }

                if !outcome.cancelled
                    && (is_first_turn || detail.summary.title_auto_generated != Some(true))
                    && detail.summary.title_auto_generated != Some(true)
                    && !final_text.trim().is_empty()
                {
                    let state_bg = self.clone();
                    let app_bg = app.cloned();
                    let conv_bg = conversation_id.clone();
                    tokio::spawn(async move {
                        if matches!(
                            state_bg.guest_executor.as_ref(),
                            crate::commands::GuestControlExecutor::Live(_)
                        ) {
                            tokio::time::sleep(Duration::from_millis(1800)).await;
                        }
                        let _ = state_bg
                            .hermes_generate_conversation_title_inner(app_bg.as_ref(), conv_bg)
                            .await;
                    });
                }

                if !outcome.cancelled && learn_from_usage && !final_text.trim().is_empty() {
                    let scrubber = self.shared_scrubber.read().await.clone();
                    let _ = self
                        .memory_store
                        .record_turn_scrubbed(
                            &conversation_id,
                            effective_prompt_text,
                            &final_text,
                            Utc::now(),
                            &scrubber,
                        )
                        .await;
                }

                Ok(detail)
            }
            Err(err) => {
                let err_msg = err.to_string();
                let partial = streamed_buf.lock().map(|b| b.clone()).unwrap_or_default();
                if !cancel_watch.is_cancelled() {
                    self.sound_player
                        .play(dictator_liberated_core::dictation::chimes::ChimeKind::AgentError);
                }

                emit_chat_stream_event(
                    app,
                    &self.emitter,
                    &HermesChatStreamEventDto {
                        conversation_id: conversation_id.clone(),
                        message_id: assistant_msg_id.clone(),
                        delta: String::new(),
                        reasoning_delta: None,
                        done: true,
                        error: Some(err_msg.clone()),
                        cancelled: Some(false),
                        tool_invocation: None,
                        context_usage: None,
                        title: None,
                    },
                );

                if partial.is_empty() {
                    self.hermes_bridge
                        .rollback_empty_desktop_turn(
                            &self.roots(),
                            &self.persistence,
                            &conversation_id,
                            &user_msg_id,
                            &assistant_msg_id,
                        )
                        .await;
                    emit_conversations_updated(app, &self.emitter, &conversation_id);
                    Err(err_msg)
                } else {
                    let recorded_tools = streamed_tools
                        .lock()
                        .map(|t| t.clone())
                        .unwrap_or_default();
                    let final_reasoning = streamed_reasoning
                        .lock()
                        .ok()
                        .map(|r| r.trim().to_string())
                        .filter(|r| !r.is_empty());
                    let res = self
                        .hermes_bridge
                        .finalize_desktop_turn(
                            &self.roots(),
                            &self.persistence,
                            &conversation_id,
                            &assistant_msg_id,
                            DesktopTurnOutcome {
                                content: partial,
                                status: "error",
                                error: Some(err_msg),
                                tool_invocations: recorded_tools,
                                context_usage: None,
                                reasoning: final_reasoning,
                                thinking_duration_ms: None,
                            },
                        )
                        .await;
                    emit_conversations_updated(app, &self.emitter, &conversation_id);
                    res
                }
            }
        };

        let auto_drain = result.is_ok() && !was_cancelled;
        turn_override_guard.clear().await;
        let (next_queued, remaining_queue) = stream_guard
            .finish_and_claim_next(&resolved_chat_key, auto_drain)
            .await;
        if let Some(next_item) = next_queued {
            emit_chat_queue_updated(app, &self.emitter, &conversation_id, remaining_queue);
            let state_bg = self.clone();
            let app_bg = app.cloned();
            let conv_bg = conversation_id.clone();
            let chat_key_bg = resolved_chat_key.clone();
            tokio::spawn(async move {
                let _ = state_bg
                    .run_claimed_desktop_turn(
                        app_bg.as_ref(),
                        conv_bg.clone(),
                        chat_key_bg,
                        next_item.prompt,
                        next_item.attachments,
                    )
                    .await;
                emit_conversations_updated(app_bg.as_ref(), &state_bg.emitter, &conv_bg);
            });
        }
        result
        })
    }

    pub async fn hermes_get_queued_messages_inner(
        &self,
        conversation_id: String,
    ) -> Vec<QueuedChatMessageDto> {
        let trimmed = conversation_id.trim();
        if trimmed.is_empty() {
            return Vec::new();
        }
        self.hermes_bridge.list_queued_messages(trimmed).await
    }

    pub async fn hermes_remove_queued_message_inner(
        &self,
        app: Option<&AppHandle>,
        conversation_id: String,
        queue_id: String,
    ) -> Vec<QueuedChatMessageDto> {
        let trimmed = conversation_id.trim();
        if trimmed.is_empty() {
            return Vec::new();
        }
        let remaining = self
            .hermes_bridge
            .remove_queued_message(trimmed, queue_id.trim())
            .await;
        emit_chat_queue_updated(app, &self.emitter, trimmed, remaining.clone());
        remaining
    }

    pub async fn hermes_clear_queued_messages_inner(
        &self,
        app: Option<&AppHandle>,
        conversation_id: String,
    ) -> Vec<QueuedChatMessageDto> {
        let trimmed = conversation_id.trim();
        if trimmed.is_empty() {
            return Vec::new();
        }
        let remaining = self.hermes_bridge.clear_queued_messages(trimmed).await;
        emit_chat_queue_updated(app, &self.emitter, trimmed, remaining.clone());
        remaining
    }

    pub async fn hermes_drain_queued_messages_inner(
        &self,
        app: Option<&AppHandle>,
        conversation_id: String,
        queue_id: Option<String>,
    ) -> Result<Vec<QueuedChatMessageDto>, String> {
        let trimmed = conversation_id.trim();
        if trimmed.is_empty() {
            return Ok(Vec::new());
        }
        if self.vm_mgr.phase().await != VmPhase::Ready {
            return Err(
                "Virtual computer is not ready. Start the Computer to chat with Hermes.".into(),
            );
        }
        let (provider_configured, model_empty) = {
            let rt = self.runtime.lock().await;
            (
                rt.config.provider_configured,
                rt.config.primary_model.trim().is_empty(),
            )
        };
        if !provider_configured || model_empty {
            return Err(
                "No AI model is configured. Connect an AI provider and choose a model in Model settings first."
                    .into(),
            );
        }
        let chat_key = self
            .hermes_bridge
            .get_chat_key_for_conversation(
                &self.roots(),
                &self.persistence,
                &self.agent_link,
                trimmed,
            )
            .await?;
        let (claimed, remaining) = self
            .hermes_bridge
            .claim_next_queued_message_if_idle(trimmed, &chat_key, queue_id.as_deref())
            .await;
        if let Some(next_item) = claimed {
            emit_chat_queue_updated(app, &self.emitter, trimmed, remaining.clone());
            let state_bg = self.clone();
            let app_bg = app.cloned();
            let conv_bg = trimmed.to_string();
            let chat_key_bg = chat_key;
            tokio::spawn(async move {
                let _ = state_bg
                    .run_claimed_desktop_turn(
                        app_bg.as_ref(),
                        conv_bg.clone(),
                        chat_key_bg,
                        next_item.prompt,
                        next_item.attachments,
                    )
                    .await;
                emit_conversations_updated(app_bg.as_ref(), &state_bg.emitter, &conv_bg);
            });
        }
        Ok(remaining)
    }
}

pub(crate) async fn resolve_or_create_target_conversation_id(
    state: &AppBackendState,
) -> Result<(String, String), String> {
    if let Some((id, title)) = state
        .hermes_bridge
        .resolve_existing_target_conversation(
            &state.roots(),
            &state.persistence,
            &state.agent_link,
            &state.vm_mgr,
            &state.guest_executor,
        )
        .await
    {
        return Ok((id, title));
    }
    let created = state.hermes_create_conversation_inner(None).await?;
    Ok((created.summary.id, created.summary.title))
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct VoiceDispatchOutcome {
    pub conversation_id: String,
    pub title: String,
    pub queued_position: Option<usize>,
}

pub(crate) async fn dispatch_voice_prompt_to_chat_detailed(
    app: Option<AppHandle>,
    state: AppBackendState,
    prompt: String,
) -> Result<VoiceDispatchOutcome, String> {
    let trimmed = prompt.trim();
    if trimmed.is_empty() {
        return Err("Voice prompt cannot be empty.".into());
    }

    let (conv_id, title) = resolve_or_create_target_conversation_id(&state).await?;
    emit_conversations_updated(app.as_ref(), &state.emitter, &conv_id);

    let phase = state.vm_mgr.phase().await;
    if phase != VmPhase::Ready {
        let reason = match phase {
            VmPhase::NotProvisioned => {
                "Virtual computer is not set up yet. Set up and start the Computer first."
                    .to_string()
            }
            VmPhase::Stopped => {
                "Virtual computer is stopped. Start the Computer to chat with Hermes.".to_string()
            }
            VmPhase::Failed => {
                "Virtual computer is in a failed state. Check Computer settings to repair or restart it."
                    .to_string()
            }
            _ => "Virtual computer is still starting up. Please wait until it is ready."
                .to_string(),
        };
        return Err(reason);
    }

    let (provider_configured, model_empty) = {
        let rt = state.runtime.lock().await;
        (
            rt.config.provider_configured,
            rt.config.primary_model.trim().is_empty(),
        )
    };
    if !provider_configured || model_empty {
        return Err(
            "No AI model is configured. Connect an AI provider and choose a model in Model settings first."
                .into(),
        );
    }

    let chat_key = state
        .hermes_bridge
        .get_chat_key_for_conversation(
            &state.roots(),
            &state.persistence,
            &state.agent_link,
            &conv_id,
        )
        .await?;

    let queued_item = QueuedChatMessage {
        id: format!("q_{}", uuid::Uuid::new_v4().simple()),
        conversation_id: conv_id.clone(),
        prompt: trimmed.to_string(),
        attachments: Vec::new(),
        source: "voice".to_string(),
        created_at_ms: now_epoch_ms_chat(),
    };
    match state
        .hermes_bridge
        .begin_stream_or_enqueue(&conv_id, &chat_key, queued_item)
        .await?
    {
        BeginStreamOrEnqueue::Queued { position, queue } => {
            emit_chat_queue_updated(app.as_ref(), &state.emitter, &conv_id, queue);
            return Ok(VoiceDispatchOutcome {
                conversation_id: conv_id,
                title,
                queued_position: Some(position),
            });
        }
        BeginStreamOrEnqueue::Started => {}
    }

    let conv_id_bg = conv_id.clone();
    let prompt_bg = trimmed.to_string();
    let state_bg = state.clone();
    tokio::spawn(async move {
        let _ = state_bg
            .run_claimed_desktop_turn(
                app.as_ref(),
                conv_id_bg.clone(),
                chat_key,
                prompt_bg,
                Vec::new(),
            )
            .await;
        emit_conversations_updated(app.as_ref(), &state_bg.emitter, &conv_id_bg);
    });

    Ok(VoiceDispatchOutcome {
        conversation_id: conv_id,
        title,
        queued_position: None,
    })
}

pub(crate) async fn dispatch_voice_prompt_to_chat(
    app: Option<AppHandle>,
    state: AppBackendState,
    prompt: String,
) -> Result<(String, String), String> {
    let out = dispatch_voice_prompt_to_chat_detailed(app, state, prompt).await?;
    Ok((out.conversation_id, out.title))
}

fn encode_base64_standard(bytes: &[u8]) -> String {
    const TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for chunk in bytes.chunks(3) {
        let b0 = u32::from(chunk[0]);
        let b1 = if chunk.len() > 1 { u32::from(chunk[1]) } else { 0 };
        let b2 = if chunk.len() > 2 { u32::from(chunk[2]) } else { 0 };
        let triple = (b0 << 16) | (b1 << 8) | b2;
        out.push(TABLE[((triple >> 18) & 0x3f) as usize] as char);
        out.push(TABLE[((triple >> 12) & 0x3f) as usize] as char);
        if chunk.len() > 1 {
            out.push(TABLE[((triple >> 6) & 0x3f) as usize] as char);
        } else {
            out.push('=');
        }
        if chunk.len() > 2 {
            out.push(TABLE[(triple & 0x3f) as usize] as char);
        } else {
            out.push('=');
        }
    }
    out
}

fn detect_attachment_kind_and_mime(
    path: &std::path::Path,
    bytes: &[u8],
) -> (&'static str, &'static str, bool) {
    // Check image magic bytes first (handles extensionless screenshots cleanly)
    if bytes.starts_with(b"\x89PNG\r\n\x1a\n") {
        return ("image", "image/png", false);
    }
    if bytes.len() >= 3 && bytes[0] == 0xFF && bytes[1] == 0xD8 && bytes[2] == 0xFF {
        return ("image", "image/jpeg", false);
    }
    if bytes.starts_with(b"GIF87a") || bytes.starts_with(b"GIF89a") {
        return ("image", "image/gif", false);
    }
    if bytes.len() >= 12 && &bytes[0..4] == b"RIFF" && &bytes[8..12] == b"WEBP" {
        return ("image", "image/webp", false);
    }

    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .map(|s| s.to_ascii_lowercase());
    match ext.as_deref() {
        Some("png") => ("image", "image/png", false),
        Some("jpg" | "jpeg") => ("image", "image/jpeg", false),
        Some("webp") => ("image", "image/webp", false),
        Some("gif") => ("image", "image/gif", false),
        Some("json") => ("file", "application/json", true),
        Some("md" | "markdown") => ("file", "text/markdown", true),
        Some("csv") => ("file", "text/csv", true),
        Some("html" | "htm") => ("file", "text/html", true),
        Some("css") => ("file", "text/css", true),
        Some("xml") => ("file", "application/xml", true),
        Some(
            "txt" | "ts" | "tsx" | "js" | "jsx" | "mjs" | "cjs" | "py" | "rs" | "toml" | "yaml"
            | "yml" | "log" | "sh" | "bash" | "zsh" | "sql" | "go" | "java" | "c" | "cpp"
            | "cc" | "h" | "hpp" | "ini" | "conf" | "cfg",
        ) => ("file", "text/plain", true),
        Some("pdf") => ("file", "application/pdf", false),
        _ => ("file", "application/octet-stream", false),
    }
}

impl AppBackendState {
    pub async fn hermes_read_dropped_attachments_inner(
        &self,
        paths: Vec<String>,
    ) -> Result<Vec<HermesChatAttachmentInputDto>, String> {
        const MAX_FILES: usize = 6;
        const MAX_IMAGES: usize = 4;
        const MAX_IMAGE_BYTES: u64 = 20 * 1024 * 1024;
        const MAX_FILE_BYTES: u64 = 40 * 1024 * 1024;
        const MAX_TEXT_INLINE_BYTES: usize = 1024 * 1024;

        let roots = self.roots();
        let config_root = std::fs::canonicalize(&roots.config_control_root)
            .unwrap_or_else(|_| roots.config_control_root.clone());

        tokio::task::spawn_blocking(move || {
            let mut out = Vec::new();
            let mut image_count = 0usize;
            let mut first_err: Option<String> = None;

            for raw_path in paths {
                if out.len() >= MAX_FILES {
                    break;
                }
                let trimmed = raw_path.trim();
                if trimmed.is_empty() {
                    continue;
                }
                let canonical = match std::fs::canonicalize(trimmed) {
                    Ok(p) => p,
                    Err(e) => {
                        first_err.get_or_insert_with(|| format!("Cannot read '{trimmed}': {e}"));
                        continue;
                    }
                };
                if canonical.starts_with(&config_root) {
                    first_err.get_or_insert_with(|| {
                        "Protected Dictator config/vault files cannot be attached.".to_string()
                    });
                    continue;
                }
                let meta = match std::fs::metadata(&canonical) {
                    Ok(m) => m,
                    Err(e) => {
                        first_err.get_or_insert_with(|| format!("Cannot stat '{trimmed}': {e}"));
                        continue;
                    }
                };
                if !meta.is_file() {
                    first_err.get_or_insert_with(|| {
                        format!(
                            "'{}' is a folder or special file; drop regular files instead.",
                            canonical
                                .file_name()
                                .and_then(|n| n.to_str())
                                .unwrap_or(trimmed)
                        )
                    });
                    continue;
                }
                let size_bytes = meta.len();
                if size_bytes > MAX_FILE_BYTES {
                    first_err.get_or_insert_with(|| {
                        format!(
                            "'{}' exceeds the 40 MB file limit.",
                            canonical
                                .file_name()
                                .and_then(|n| n.to_str())
                                .unwrap_or(trimmed)
                        )
                    });
                    continue;
                }
                let bytes = match std::fs::read(&canonical) {
                    Ok(b) => b,
                    Err(e) => {
                        first_err.get_or_insert_with(|| format!("Failed to read '{trimmed}': {e}"));
                        continue;
                    }
                };
                let (kind, mime, is_text_like) =
                    detect_attachment_kind_and_mime(&canonical, &bytes);
                if kind == "image" {
                    if image_count >= MAX_IMAGES {
                        first_err
                            .get_or_insert_with(|| "Maximum 4 images per message.".to_string());
                        continue;
                    }
                    if size_bytes > MAX_IMAGE_BYTES {
                        first_err.get_or_insert_with(|| {
                            format!(
                                "'{}' exceeds the 20 MB image limit.",
                                canonical
                                    .file_name()
                                    .and_then(|n| n.to_str())
                                    .unwrap_or(trimmed)
                            )
                        });
                        continue;
                    }
                    image_count += 1;
                }

                let name = canonical
                    .file_name()
                    .and_then(|n| n.to_str())
                    .unwrap_or("attachment")
                    .to_string();
                let id = format!("att-{}", uuid::Uuid::new_v4().simple());

                let (base64_data, text_content, preview_data_url) = if kind == "image" {
                    let b64 = encode_base64_standard(&bytes);
                    let preview = format!("data:{mime};base64,{b64}");
                    (Some(b64), None, Some(preview))
                } else if is_text_like && bytes.len() <= MAX_TEXT_INLINE_BYTES {
                    match std::str::from_utf8(&bytes) {
                        Ok(txt) => (None, Some(txt.to_string()), None),
                        Err(_) => (Some(encode_base64_standard(&bytes)), None, None),
                    }
                } else {
                    (Some(encode_base64_standard(&bytes)), None, None)
                };

                out.push(HermesChatAttachmentInputDto {
                    id,
                    name,
                    mime_type: mime.to_string(),
                    size_bytes,
                    kind: kind.to_string(),
                    base64_data,
                    text_content,
                    preview_data_url,
                });
            }

            if out.is_empty() {
                if let Some(err) = first_err {
                    return Err(err);
                }
            }
            Ok(out)
        })
        .await
        .map_err(|e| format!("Dropped file reader failed: {e}"))?
    }
}

#[tauri::command]
pub async fn hermes_read_dropped_attachments(
    state: State<'_, Arc<AppBackendState>>,
    paths: Vec<String>,
) -> Result<Vec<HermesChatAttachmentInputDto>, String> {
    state.hermes_read_dropped_attachments_inner(paths).await
}

#[tauri::command]
pub async fn hermes_list_conversations(
    state: State<'_, Arc<AppBackendState>>,
) -> Result<Vec<HermesConversationSummaryDto>, String> {
    Ok(state.hermes_list_conversations_inner().await)
}

#[tauri::command]
pub async fn hermes_get_conversation(
    state: State<'_, Arc<AppBackendState>>,
    conversation_id: String,
) -> Result<HermesConversationDetailDto, String> {
    state.hermes_get_conversation_inner(conversation_id).await
}

#[tauri::command]
pub async fn hermes_create_conversation(
    state: State<'_, Arc<AppBackendState>>,
    title: Option<String>,
    channel: Option<String>,
    model: Option<String>,
    provider_id: Option<String>,
) -> Result<HermesConversationDetailDto, String> {
    state
        .hermes_create_conversation_with_options_inner(title, channel, model, provider_id)
        .await
}

#[tauri::command]
pub async fn hermes_set_conversation_model(
    app: AppHandle,
    state: State<'_, Arc<AppBackendState>>,
    conversation_id: String,
    provider_id: Option<String>,
    model: Option<String>,
) -> Result<HermesConversationSummaryDto, String> {
    state
        .hermes_set_conversation_model_inner(Some(&app), conversation_id, provider_id, model)
        .await
}

#[tauri::command]
pub async fn hermes_send_message(
    app: AppHandle,
    state: State<'_, Arc<AppBackendState>>,
    conversation_id: Option<String>,
    prompt: String,
    attachments: Option<Vec<HermesChatAttachmentInputDto>>,
    model: Option<String>,
    provider_id: Option<String>,
) -> Result<HermesConversationDetailDto, String> {
    state
        .hermes_send_message_with_model_inner(
            Some(&app),
            conversation_id,
            prompt,
            attachments.unwrap_or_default(),
            model,
            provider_id,
        )
        .await
}

#[tauri::command]
pub async fn hermes_generate_conversation_title(
    app: AppHandle,
    state: State<'_, Arc<AppBackendState>>,
    conversation_id: String,
) -> Result<HermesConversationSummaryDto, String> {
    state
        .hermes_generate_conversation_title_inner(Some(&app), conversation_id)
        .await
}

#[tauri::command]
pub async fn hermes_list_slash_commands(
    state: State<'_, Arc<AppBackendState>>,
) -> Result<Vec<SlashCommandDescriptorDto>, String> {
    Ok(state.hermes_list_slash_commands_inner().await)
}

#[tauri::command]
pub async fn hermes_execute_slash_command(
    app: AppHandle,
    state: State<'_, Arc<AppBackendState>>,
    conversation_id: Option<String>,
    input: String,
) -> Result<SlashCommandExecutionResultDto, String> {
    state
        .hermes_execute_slash_command_inner(Some(&app), conversation_id, input)
        .await
}

#[tauri::command]
pub async fn hermes_cancel_message(
    state: State<'_, Arc<AppBackendState>>,
    conversation_id: String,
) -> Result<(), String> {
    state.hermes_cancel_message_inner(conversation_id).await
}

#[tauri::command]
pub async fn hermes_rename_conversation(
    state: State<'_, Arc<AppBackendState>>,
    conversation_id: String,
    title: String,
) -> Result<HermesConversationSummaryDto, String> {
    state
        .hermes_rename_conversation_inner(conversation_id, title)
        .await
}

#[tauri::command]
pub async fn hermes_set_conversation_workdir(
    app: AppHandle,
    state: State<'_, Arc<AppBackendState>>,
    conversation_id: String,
    working_dir: Option<String>,
) -> Result<HermesConversationSummaryDto, String> {
    state
        .hermes_set_conversation_workdir_inner(Some(&app), conversation_id, working_dir)
        .await
}

fn validate_conversation_workdir(
    raw: Option<&str>,
    shared_dirs: &[dictator_liberated_core::config::VmSharedFolderConfig],
) -> Result<Option<String>, String> {
    let Some(trimmed) = raw.map(str::trim).filter(|s| !s.is_empty()) else {
        return Ok(None);
    };
    if matches!(trimmed, "/home/dictator-liberated" | "/home/dictator-liberated/" | "~" | "~/") {
        return Ok(None);
    }
    if trimmed.contains("..") || trimmed.chars().any(|c| c.is_control()) {
        return Err("Invalid working directory path".to_string());
    }
    let normalized = trimmed.trim_end_matches('/');
    for folder in shared_dirs {
        let expected = format!("/home/dictator-liberated/shared/{}", folder.name);
        if normalized == expected {
            return Ok(Some(expected));
        }
    }
    Err("Selected working directory is not a configured VM shared folder".to_string())
}

#[tauri::command]
pub async fn hermes_delete_conversation(
    state: State<'_, Arc<AppBackendState>>,
    conversation_id: String,
) -> Result<(), String> {
    state
        .hermes_delete_conversation_inner(conversation_id)
        .await
}

#[tauri::command]
pub async fn hermes_get_queued_messages(
    state: State<'_, Arc<AppBackendState>>,
    conversation_id: String,
) -> Result<Vec<QueuedChatMessageDto>, String> {
    Ok(state.hermes_get_queued_messages_inner(conversation_id).await)
}

#[tauri::command]
pub async fn hermes_remove_queued_message(
    app: AppHandle,
    state: State<'_, Arc<AppBackendState>>,
    conversation_id: String,
    queue_id: String,
) -> Result<Vec<QueuedChatMessageDto>, String> {
    Ok(state
        .hermes_remove_queued_message_inner(Some(&app), conversation_id, queue_id)
        .await)
}

#[tauri::command]
pub async fn hermes_clear_queued_messages(
    app: AppHandle,
    state: State<'_, Arc<AppBackendState>>,
    conversation_id: String,
) -> Result<Vec<QueuedChatMessageDto>, String> {
    Ok(state
        .hermes_clear_queued_messages_inner(Some(&app), conversation_id)
        .await)
}

#[tauri::command]
pub async fn hermes_drain_queued_messages(
    app: AppHandle,
    state: State<'_, Arc<AppBackendState>>,
    conversation_id: String,
    queue_id: Option<String>,
) -> Result<Vec<QueuedChatMessageDto>, String> {
    state
        .hermes_drain_queued_messages_inner(Some(&app), conversation_id, queue_id)
        .await
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::commands::ModelConfigInput;
    use crate::events::EventEmitter;
    use dictator_liberated_core::config::StorageRoots;
    use dictator_liberated_platform_common::{MockPlatformBundle, PlatformServices};
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpListener;
    use uuid::Uuid;

    async fn make_chat_test_state() -> (Arc<AppBackendState>, std::path::PathBuf) {
        let dir = std::env::temp_dir().join(format!("dictator-liberated-hermes-chat-{}", Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let platform: Arc<dyn PlatformServices> = Arc::new(MockPlatformBundle::new());
        let roots = StorageRoots::resolve(&dir, None);
        let state = Arc::new(
            AppBackendState::initialize(platform, roots, EventEmitter::with_recording()).await,
        );
        (state, dir)
    }

    #[tokio::test]
    async fn hermes_send_message_rejects_when_vm_stopped_or_model_missing_without_faking() {
        let (state, dir) = make_chat_test_state().await;
        let conv = state
            .hermes_create_conversation_inner(Some("Check".into()))
            .await
            .unwrap();

        // VM is NotProvisioned / Stopped -> must error cleanly, never fake AI reply
        let err_vm = state
            .hermes_send_message_inner(None, Some(conv.summary.id.clone()), "Hello".into(), Vec::new())
            .await
            .unwrap_err();
        assert!(
            err_vm.to_lowercase().contains("computer"),
            "expected actionable VM error, got: {err_vm}"
        );

        // Even if VM is Ready, missing AI model must error cleanly
        state.vm_mgr.set_phase(VmPhase::Ready).await;
        let err_model = state
            .hermes_send_message_inner(None, Some(conv.summary.id.clone()), "Hello".into(), Vec::new())
            .await
            .unwrap_err();
        assert!(
            err_model.to_lowercase().contains("model"),
            "expected actionable model error, got: {err_model}"
        );

        let detail = state
            .hermes_get_conversation_inner(conv.summary.id)
            .await
            .unwrap();
        assert!(
            detail.messages.is_empty(),
            "failed preflight must not inject fake messages"
        );

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn hermes_send_message_streams_live_sse_and_persists_reply() {
        let (state, dir) = make_chat_test_state().await;
        state.vm_mgr.set_phase(VmPhase::Ready).await;
        state
            .connect_api_key_provider_inner(
                "openrouter".into(),
                "sk-or-test-key-123456".into(),
                None,
            )
            .await
            .unwrap();
        state
            .set_model_config_inner(ModelConfigInput {
                primary_model: Some("anthropic/claude-sonnet-4".into()),
                ..Default::default()
            })
            .await
            .unwrap();

        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        state
            .hermes_bridge
            .set_gateway_endpoint_override(Some(addr.to_string()))
            .await;

        let expected_bearer = state.agent_link.bearer_token().await;
        let server_task = tokio::spawn(async move {
            let (mut sock, _) = listener.accept().await.unwrap();
            let mut req_buf = Vec::new();
            let mut tmp = [0_u8; 4096];
            loop {
                let n = sock.read(&mut tmp).await.unwrap();
                if n == 0 {
                    break;
                }
                req_buf.extend_from_slice(&tmp[..n]);
                if req_buf.windows(4).any(|w| w == b"\r\n\r\n") {
                    break;
                }
            }
            let req_text = String::from_utf8_lossy(&req_buf);
            assert!(req_text.contains(&format!("Authorization: Bearer {expected_bearer}")));
            let resp = "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nConnection: close\r\n\r\n\
                data: {\"id\":\"chat_1\",\"choices\":[{\"delta\":{\"content\":\"Hello \"}}]}\n\n\
                data: {\"id\":\"chat_1\",\"choices\":[{\"delta\":{\"content\":\"from Hermes!\"}}]}\n\n\
                data: [DONE]\n\n";
            sock.write_all(resp.as_bytes()).await.unwrap();
            let _ = sock.shutdown().await;
        });

        let conv = state.hermes_create_conversation_inner(None).await.unwrap();
        let detail = state
            .hermes_send_message_inner(
                None,
                Some(conv.summary.id.clone()),
                "Explain Rust ownership".into(),
                Vec::new(),
            )
            .await
            .unwrap();
        server_task.await.unwrap();

        assert_eq!(detail.summary.title, "Explain Rust ownership");
        assert_eq!(detail.messages.len(), 2);
        assert_eq!(detail.messages[0].role, "user");
        assert_eq!(detail.messages[1].role, "assistant");
        assert_eq!(detail.messages[1].content, "Hello from Hermes!");
        assert_eq!(detail.messages[1].status.as_deref(), Some("complete"));

        let events = state.emitter.take_recorded();
        let stream_events: Vec<_> = events
            .into_iter()
            .filter(|e| e.name == EVENT_DICTATOR_LIBERATED_CHAT_STREAM)
            .collect();
        assert_eq!(stream_events.len(), 3);
        assert_eq!(stream_events[0].payload["delta"], "Hello ");
        assert_eq!(stream_events[1].payload["delta"], "from Hermes!");
        assert_eq!(stream_events[2].payload["done"], true);
        assert_eq!(stream_events[2].payload["cancelled"], false);

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn hermes_cancel_message_aborts_stream_and_preserves_partial_reply() {
        let (state, dir) = make_chat_test_state().await;
        state.vm_mgr.set_phase(VmPhase::Ready).await;
        state
            .connect_api_key_provider_inner(
                "openrouter".into(),
                "sk-or-test-key-123456".into(),
                None,
            )
            .await
            .unwrap();
        state
            .set_model_config_inner(ModelConfigInput {
                primary_model: Some("anthropic/claude-sonnet-4".into()),
                ..Default::default()
            })
            .await
            .unwrap();

        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        state
            .hermes_bridge
            .set_gateway_endpoint_override(Some(addr.to_string()))
            .await;

        let server_task = tokio::spawn(async move {
            let (mut sock, _) = listener.accept().await.unwrap();
            let mut tmp = [0_u8; 4096];
            let _ = sock.read(&mut tmp).await;
            let resp = "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nConnection: close\r\n\r\n\
                data: {\"id\":\"chat_cancel\",\"choices\":[{\"delta\":{\"content\":\"First chunk \"}}]}\n\n";
            sock.write_all(resp.as_bytes()).await.unwrap();
            sock.flush().await.unwrap();
            tokio::time::sleep(std::time::Duration::from_secs(10)).await;
        });

        let conv = state
            .hermes_create_conversation_inner(Some("Cancelable".into()))
            .await
            .unwrap();
        let conv_id = conv.summary.id.clone();

        let state_send = Arc::clone(&state);
        let conv_id_send = conv_id.clone();
        let send_task = tokio::spawn(async move {
            state_send
                .hermes_send_message_inner(
                    None,
                    Some(conv_id_send),
                    "Write long story".into(),
                    Vec::new(),
                )
                .await
        });

        tokio::time::sleep(std::time::Duration::from_millis(80)).await;
        state
            .hermes_cancel_message_inner(conv_id.clone())
            .await
            .unwrap();

        let detail = send_task.await.unwrap().unwrap();
        server_task.abort();

        assert_eq!(detail.messages.len(), 2);
        assert_eq!(detail.messages[1].content, "First chunk ");
        assert_eq!(detail.messages[1].status.as_deref(), Some("cancelled"));

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn resolve_or_create_target_conversation_and_voice_dispatch_work() {
        let (state, dir) = make_chat_test_state().await;

        // 1. When store is empty, creates a fresh conversation and marks it active
        let (first_id, first_title) = resolve_or_create_target_conversation_id(&state)
            .await
            .unwrap();
        assert_eq!(first_title, "New chat");
        assert_eq!(
            state
                .hermes_bridge
                .active_conversation_id()
                .await
                .as_deref(),
            Some(first_id.as_str())
        );

        // 2. Creating a second conversation makes it active; opening the first switches active back
        let second = state
            .hermes_create_conversation_inner(Some("Second Chat".into()))
            .await
            .unwrap();
        assert_eq!(
            state
                .hermes_bridge
                .active_conversation_id()
                .await
                .as_deref(),
            Some(second.summary.id.as_str())
        );

        state
            .hermes_get_conversation_inner(first_id.clone())
            .await
            .unwrap();
        let (resolved_id, _) = resolve_or_create_target_conversation_id(&state)
            .await
            .unwrap();
        assert_eq!(resolved_id, first_id);

        // 3. Deleting the active conversation re-points to most recently updated remaining conversation
        state
            .hermes_delete_conversation_inner(first_id.clone())
            .await
            .unwrap();
        let (fallback_id, fallback_title) = resolve_or_create_target_conversation_id(&state)
            .await
            .unwrap();
        assert_eq!(fallback_id, second.summary.id);
        assert_eq!(fallback_title, "Second Chat");

        // 4. Voice dispatch routes a spoken transcript to the active conversation in the background
        state.vm_mgr.set_phase(VmPhase::Ready).await;
        state
            .connect_api_key_provider_inner(
                "openrouter".into(),
                "sk-or-test-key-123456".into(),
                None,
            )
            .await
            .unwrap();
        state
            .set_model_config_inner(ModelConfigInput {
                primary_model: Some("anthropic/claude-sonnet-4".into()),
                ..Default::default()
            })
            .await
            .unwrap();

        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        state
            .hermes_bridge
            .set_gateway_endpoint_override(Some(addr.to_string()))
            .await;

        let server_task = tokio::spawn(async move {
            let (mut sock, _) = listener.accept().await.unwrap();
            let mut tmp = [0_u8; 4096];
            let _ = sock.read(&mut tmp).await;
            let resp = "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nConnection: close\r\n\r\n\
                data: {\"id\":\"voice_1\",\"choices\":[{\"delta\":{\"content\":\"Voice reply\"}}]}\n\n\
                data: [DONE]\n\n";
            sock.write_all(resp.as_bytes()).await.unwrap();
            let _ = sock.shutdown().await;
        });

        let (dispatched_id, dispatched_title) =
            dispatch_voice_prompt_to_chat(None, (*state).clone(), "Summarize my notes".into())
                .await
                .unwrap();
        assert_eq!(dispatched_id, second.summary.id);
        assert_eq!(dispatched_title, "Second Chat");

        server_task.await.unwrap();
        for _ in 0..40 {
            let detail = state
                .hermes_get_conversation_inner(second.summary.id.clone())
                .await
                .unwrap();
            if detail.messages.len() == 2
                && detail.messages[1].status.as_deref() == Some("complete")
            {
                break;
            }
            tokio::time::sleep(std::time::Duration::from_millis(25)).await;
        }

        let final_detail = state
            .hermes_get_conversation_inner(second.summary.id.clone())
            .await
            .unwrap();
        assert_eq!(final_detail.messages.len(), 2);
        assert_eq!(final_detail.messages[0].content, "Summarize my notes");
        assert_eq!(final_detail.messages[1].content, "Voice reply");

        let events = state.emitter.take_recorded();
        assert!(events
            .iter()
            .any(|e| e.name == EVENT_DICTATOR_LIBERATED_CHAT_CONVERSATIONS_UPDATED));
        assert!(events
            .iter()
            .any(|e| e.name == EVENT_DICTATOR_LIBERATED_CHAT_STREAM && e.payload["delta"] == "Voice reply"));

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn hermes_send_creates_conversation_with_attachments_tools_usage_and_ai_title() {
        let (state, dir) = make_chat_test_state().await;
        state.vm_mgr.set_phase(VmPhase::Ready).await;
        state
            .connect_api_key_provider_inner(
                "openrouter".into(),
                "sk-or-test-key-123456".into(),
                None,
            )
            .await
            .unwrap();
        state
            .set_model_config_inner(ModelConfigInput {
                primary_model: Some("anthropic/claude-sonnet-4".into()),
                reasoning_effort: Some(ReasoningEffort::High),
                ..Default::default()
            })
            .await
            .unwrap();

        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        state
            .hermes_bridge
            .set_gateway_endpoint_override(Some(addr.to_string()))
            .await;

        let server_task = tokio::spawn(async move {
            // Turn 1: streaming response with dictator-liberated MCP tool call + standard tool call + usage
            {
                let (mut sock, _) = listener.accept().await.unwrap();
                let mut req_buf = Vec::new();
                let mut tmp = [0_u8; 4096];
                loop {
                    let n = sock.read(&mut tmp).await.unwrap();
                    if n == 0 {
                        break;
                    }
                    req_buf.extend_from_slice(&tmp[..n]);
                    let txt = String::from_utf8_lossy(&req_buf);
                    if let Some(hdr_end) = txt.find("\r\n\r\n") {
                        let cl = txt[..hdr_end]
                            .lines()
                            .find_map(|l| {
                                l.to_ascii_lowercase()
                                    .strip_prefix("content-length:")
                                    .and_then(|v| v.trim().parse::<usize>().ok())
                            })
                            .unwrap_or(0);
                        if req_buf.len() >= hdr_end + 4 + cl {
                            break;
                        }
                    }
                }
                let req_text = String::from_utf8_lossy(&req_buf);
                let body_str = req_text
                    .split_once("\r\n\r\n")
                    .map(|(_, b)| b)
                    .unwrap_or("");
                let parsed_req: serde_json::Value = serde_json::from_str(body_str).unwrap();
                assert_eq!(parsed_req["reasoning_effort"], "high");
                assert_eq!(parsed_req["stream_options"]["include_usage"], true);
                let user_content = &parsed_req["messages"].as_array().unwrap().last().unwrap()["content"];
                let content_json = user_content.to_string();
                assert!(content_json.contains("image_url"));
                assert!(user_content.as_array().unwrap()[0]["text"]
                    .as_str()
                    .unwrap()
                    .contains("<attached_file name=\"notes.txt\""));

                let resp = "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nConnection: close\r\n\r\n\
                    data: {\"choices\":[{\"delta\":{\"tool_calls\":[{\"index\":0,\"id\":\"call_web\",\"function\":{\"name\":\"web_fetch\"}}]}}]}\n\n\
                    data: {\"choices\":[{\"delta\":{\"tool_calls\":[{\"index\":1,\"id\":\"call_bash\",\"function\":{\"name\":\"bash\"}}]}}]}\n\n\
                    data: {\"choices\":[{\"delta\":{\"content\":\"Analyzed image and file.\"}}]}\n\n\
                    data: {\"choices\":[],\"usage\":{\"prompt_tokens\":42,\"completion_tokens\":8,\"total_tokens\":50}}\n\n\
                    data: [DONE]\n\n";
                sock.write_all(resp.as_bytes()).await.unwrap();
                let _ = sock.shutdown().await;
            }
            // Turn 2: non-blocking AI title generation request
            {
                let (mut sock, _) = listener.accept().await.unwrap();
                let mut tmp = [0_u8; 4096];
                let _ = sock.read(&mut tmp).await;
                let body = serde_json::json!({
                    "choices": [{"message": {"content": "\"Image and Notes Analysis\""}}]
                })
                .to_string();
                let resp = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                    body.len(),
                    body
                );
                sock.write_all(resp.as_bytes()).await.unwrap();
                let _ = sock.shutdown().await;
            }
        });

        let attachments = vec![
            HermesChatAttachmentInputDto {
                id: "att_img".into(),
                name: "shot.png".into(),
                mime_type: "image/png".into(),
                size_bytes: 4,
                kind: "image".into(),
                base64_data: Some("AQIDBA==".into()),
                text_content: None,
                preview_data_url: Some("data:image/png;base64,AQIDBA==".into()),
            },
            HermesChatAttachmentInputDto {
                id: "att_file".into(),
                name: "notes.txt".into(),
                mime_type: "text/plain".into(),
                size_bytes: 12,
                kind: "file".into(),
                base64_data: None,
                text_content: Some("hello world!".into()),
                preview_data_url: None,
            },
        ];

        // conversationId: None must automatically create a new conversation cleanly.
        let detail = state
            .hermes_send_message_inner(None, None, "Review attachments".into(), attachments)
            .await
            .unwrap();
        assert_eq!(detail.messages.len(), 2);
        assert_eq!(detail.messages[0].attachments.as_ref().unwrap().len(), 2);

        let invs = detail.messages[1].tool_invocations.as_ref().unwrap();
        let web_inv = invs.iter().find(|t| t.tool_name == "web_fetch").unwrap();
        assert_eq!(web_inv.source, "dictator_liberated_mcp");
        assert_eq!(web_inv.mcp_server.as_deref(), Some("dictator_liberated_host_bridge"));
        let bash_inv = invs.iter().find(|t| t.tool_name == "bash").unwrap();
        assert_eq!(bash_inv.source, "standard");
        assert_eq!(bash_inv.mcp_server, None);

        let usage = detail.summary.context_usage.as_ref().unwrap();
        assert_eq!(usage.used_tokens, 50);
        assert!(!usage.estimated);
        assert!(usage.context_window >= 200_000);

        server_task.await.unwrap();
        // Wait briefly for non-blocking AI title task to apply cleaned title.
        let mut final_title = detail.summary.title.clone();
        for _ in 0..40 {
            let reloaded = state
                .hermes_get_conversation_inner(detail.summary.id.clone())
                .await
                .unwrap();
            if reloaded.summary.title_auto_generated == Some(true) {
                final_title = reloaded.summary.title;
                break;
            }
            tokio::time::sleep(std::time::Duration::from_millis(25)).await;
        }
        assert_eq!(final_title, "Image and Notes Analysis");

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn hermes_slash_commands_list_and_execute_harness_actions() {
        let (state, dir) = make_chat_test_state().await;

        let cmds = state.hermes_list_slash_commands_inner().await;
        assert!(cmds.iter().any(|c| c.command == "status" && c.local_only));
        assert!(cmds.iter().any(|c| c.command == "effort" && c.local_only && c.usage_hint.as_deref() == Some("<low|medium|high|xhigh|default>")));
        assert!(cmds.iter().any(|c| c.command == "new" && c.local_only && c.usage_hint.is_none()));
        assert!(cmds.iter().any(|c| c.command == "clear" && c.local_only && c.usage_hint.is_none()));
        assert!(cmds.iter().any(|c| c.command == "title" && c.local_only && c.usage_hint.as_deref() == Some("[new title]")));
        assert!(cmds.iter().any(|c| c.command == "permissions" && c.local_only));
        assert!(cmds.iter().any(|c| c.command == "plan" && !c.local_only && c.usage_hint.as_deref() == Some("<task>")));

        let new_res = state
            .hermes_execute_slash_command_inner(None, None, "/new Scratchpad".into())
            .await
            .unwrap();
        assert!(new_res.handled);
        assert_eq!(new_res.action.as_deref(), Some("new_chat"));
        let conv_id = new_res.conversation.unwrap().summary.id;

        let effort_res = state
            .hermes_execute_slash_command_inner(None, Some(conv_id.clone()), "/effort high".into())
            .await
            .unwrap();
        assert!(effort_res.handled);
        assert_eq!(effort_res.action.as_deref(), Some("model_updated"));
        assert_eq!(
            state.runtime.lock().await.config.reasoning_effort,
            Some(ReasoningEffort::High)
        );

        let help_res = state
            .hermes_execute_slash_command_inner(None, Some(conv_id.clone()), "/commands".into())
            .await
            .unwrap();
        assert!(help_res.handled);
        assert!(help_res.reply_text.unwrap_or_default().contains("/status"));

        let perm_res = state
            .hermes_execute_slash_command_inner(None, Some(conv_id.clone()), "/permissions".into())
            .await
            .unwrap();
        assert!(perm_res.handled);
        assert!(perm_res.local_only);
        assert!(perm_res
            .reply_text
            .unwrap_or_default()
            .contains("auto_approve="));

        let forward_res = state
            .hermes_execute_slash_command_inner(None, Some(conv_id.clone()), "/plan build release".into())
            .await
            .unwrap();
        assert!(!forward_res.handled);
        assert_eq!(forward_res.action.as_deref(), Some("forward_to_agent"));

        // Bare /plan returns local usage hint instead of confusing the LLM.
        let bare_plan = state
            .hermes_execute_slash_command_inner(None, Some(conv_id.clone()), "/plan".into())
            .await
            .unwrap();
        assert!(bare_plan.handled);
        assert!(bare_plan.local_only);
        assert!(bare_plan.reply_text.unwrap_or_default().contains("/plan <task>"));

        // /remember and /recall run locally via memory_store.
        let rem_res = state
            .hermes_execute_slash_command_inner(
                None,
                Some(conv_id.clone()),
                "/remember Favorite editor is Neovim".into(),
            )
            .await
            .unwrap();
        assert!(rem_res.handled);
        assert!(rem_res.local_only);
        assert!(rem_res.reply_text.unwrap_or_default().contains("Neovim"));

        let rec_res = state
            .hermes_execute_slash_command_inner(None, Some(conv_id), "/recall Neovim".into())
            .await
            .unwrap();
        assert!(rec_res.handled);
        assert!(rec_res.local_only);
        assert!(rec_res.reply_text.unwrap_or_default().contains("Neovim"));

        assert!(expand_forwarded_slash_prompt("/plan build release").contains("build release"));
        assert!(!expand_forwarded_slash_prompt("/plan build release").starts_with("/plan"));

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn hermes_read_dropped_attachments_reads_png_text_and_rejects_vault_paths() {
        let (state, dir) = make_chat_test_state().await;
        let user_drop_dir = std::env::temp_dir().join(format!(
            "dictator-liberated-drop-test-{}",
            uuid::Uuid::new_v4().simple()
        ));
        std::fs::create_dir_all(&user_drop_dir).unwrap();

        let png_path = user_drop_dir.join("screenshot.png");
        let png_bytes = b"\x89PNG\r\n\x1a\n\x00\x00\x00\rIHDR";
        std::fs::write(&png_path, png_bytes).unwrap();

        let code_path = user_drop_dir.join("main.rs");
        std::fs::write(&code_path, "fn main() { println!(\"hi\"); }\n").unwrap();

        let sub_dir = user_drop_dir.join("folder");
        std::fs::create_dir_all(&sub_dir).unwrap();

        let roots = state.roots();
        let secret_file = roots.config_control_root.join("vault.sealed");
        std::fs::create_dir_all(&roots.config_control_root).unwrap();
        std::fs::write(&secret_file, b"TOP_SECRET").unwrap();

        // 1. Protected vault path alone must be rejected
        let err = state
            .hermes_read_dropped_attachments_inner(vec![secret_file.to_string_lossy().to_string()])
            .await
            .unwrap_err();
        assert!(err.contains("Protected Dictator config/vault"));

        // 2. Folder alone must be rejected
        let dir_err = state
            .hermes_read_dropped_attachments_inner(vec![sub_dir.to_string_lossy().to_string()])
            .await
            .unwrap_err();
        assert!(dir_err.contains("folder"));

        // 3. Mixed valid PNG + Rust source file + vault file -> reads PNG & text, skips vault
        let atts = state
            .hermes_read_dropped_attachments_inner(vec![
                png_path.to_string_lossy().to_string(),
                code_path.to_string_lossy().to_string(),
                secret_file.to_string_lossy().to_string(),
            ])
            .await
            .unwrap();
        assert_eq!(atts.len(), 2);
        assert_eq!(atts[0].kind, "image");
        assert_eq!(atts[0].mime_type, "image/png");
        assert!(atts[0]
            .preview_data_url
            .as_deref()
            .unwrap_or("")
            .starts_with("data:image/png;base64,"));
        assert!(atts[0].base64_data.as_deref().is_some_and(|s| !s.is_empty()));

        assert_eq!(atts[1].kind, "file");
        assert_eq!(atts[1].name, "main.rs");
        assert!(atts[1]
            .text_content
            .as_deref()
            .unwrap_or("")
            .contains("println!"));

        let _ = std::fs::remove_dir_all(&user_drop_dir);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn hermes_set_conversation_workdir_validates_and_persists() {
        let (state, dir) = make_chat_test_state().await;
        let proj_root =
            std::env::temp_dir().join(format!("dictator-liberated-workdir-test-{}", uuid::Uuid::new_v4()));
        let repo_dir = proj_root.join("awesome_repo");
        std::fs::create_dir_all(&repo_dir).unwrap();

        state
            .add_vm_shared_folder_inner(repo_dir.display().to_string(), None, false)
            .await
            .unwrap();

        let created = state
            .hermes_create_conversation_inner(Some("Code chat".into()))
            .await
            .unwrap();
        let conv_id = created.summary.id.clone();

        // Reject traversal and unknown paths
        assert!(state
            .hermes_set_conversation_workdir_inner(None, conv_id.clone(), Some("/etc".into()))
            .await
            .is_err());
        assert!(state
            .hermes_set_conversation_workdir_inner(
                None,
                conv_id.clone(),
                Some("/home/dictator-liberated/shared/../etc".into()),
            )
            .await
            .is_err());

        // Set to configured shared folder (empty chat -> no fork yet)
        let updated = state
            .hermes_set_conversation_workdir_inner(
                None,
                conv_id.clone(),
                Some("/home/dictator-liberated/shared/awesome_repo".into()),
            )
            .await
            .unwrap();
        assert_eq!(
            updated.working_dir.as_deref(),
            Some("/home/dictator-liberated/shared/awesome_repo")
        );

        // Persisted in get_conversation
        let fetched = state
            .hermes_get_conversation_inner(conv_id.clone())
            .await
            .unwrap();
        assert_eq!(
            fetched.summary.working_dir.as_deref(),
            Some("/home/dictator-liberated/shared/awesome_repo")
        );

        // Add a user message so the conversation has history, then switch back to VM home -> must fork session
        let _ = state
            .hermes_bridge
            .prepare_desktop_turn(
                &state.roots(),
                &state.persistence,
                &state.agent_link,
                &conv_id,
                "Hello in repo",
                "gpt-5.4",
                None,
                Vec::new(),
            )
            .await
            .unwrap();

        let reset = state
            .hermes_set_conversation_workdir_inner(
                None,
                conv_id.clone(),
                Some("/home/dictator-liberated".into()),
            )
            .await
            .unwrap();
        assert_eq!(reset.working_dir, None);
        let (wd_after, reseed_after, forked_from) = state
            .hermes_bridge
            .get_conversation_workdir_state(&conv_id)
            .await;
        assert_eq!(wd_after, None);
        assert!(reseed_after, "changing workdir on non-empty chat must trigger history reseed");
        assert!(forked_from.is_some(), "changing workdir on non-empty chat must fork Hermes session");
        assert!(
            state
                .agent_link
                .due_pending_deletes(chrono::Utc::now() + chrono::Duration::days(1))
                .await
                .is_empty(),
            "forking must preserve parent session without scheduling delete"
        );

        let _ = std::fs::remove_dir_all(&proj_root);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn hermes_create_conversation_with_channel_routes_desktop_telegram_and_rejects_unknown() {
        let (state, dir) = make_chat_test_state().await;

        let default_conv = state
            .hermes_create_conversation_with_channel_inner(Some("Default".into()), None)
            .await
            .unwrap();
        assert_eq!(
            default_conv.summary.channel,
            crate::hermes_bridge::HermesConversationChannel::Desktop
        );

        let desktop_conv = state
            .hermes_create_conversation_with_channel_inner(
                Some("Explicit Desktop".into()),
                Some("  Desktop  ".into()),
            )
            .await
            .unwrap();
        assert_eq!(
            desktop_conv.summary.channel,
            crate::hermes_bridge::HermesConversationChannel::Desktop
        );

        let telegram_conv = state
            .hermes_create_conversation_with_channel_inner(
                Some("Telegram Thread".into()),
                Some("telegram".into()),
            )
            .await
            .unwrap();
        assert_eq!(
            telegram_conv.summary.channel,
            crate::hermes_bridge::HermesConversationChannel::Telegram
        );

        let invalid_err = state
            .hermes_create_conversation_with_channel_inner(
                Some("Invalid".into()),
                Some("slack".into()),
            )
            .await
            .unwrap_err();
        assert!(invalid_err.contains("unknown conversation channel 'slack'"));

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn hermes_slash_commands_exclude_fake_vm_plugins_and_persist_memory_and_log() {
        let (state, dir) = make_chat_test_state().await;

        // Even when VM plugins like `whisper`, `desktop`, `toolbox` are installed,
        // they must NOT synthesize fake slash commands in list or /help.
        {
            let mut rt = state.runtime.lock().await;
            rt.installed_vm_plugins = vec![
                "whisper".into(),
                "desktop".into(),
                "toolbox".into(),
                "deep-memory".into(),
            ];
        }

        let cmds = state.hermes_list_slash_commands_inner().await;
        for fake in ["whisper", "desktop", "toolbox", "deep-memory"] {
            assert!(
                !cmds.iter().any(|c| c.command == fake),
                "fake VM plugin command /{fake} must not appear in slash commands"
            );
        }

        let created = state
            .hermes_create_conversation_inner(Some("Slash Persistence".into()))
            .await
            .unwrap();
        let conv_id = created.summary.id.clone();

        let help_res = state
            .hermes_execute_slash_command_inner(None, Some(conv_id.clone()), "/help".into())
            .await
            .unwrap();
        assert!(help_res.handled);
        let help_text = help_res.reply_text.clone().unwrap_or_default();
        assert!(!help_text.contains("/whisper"));
        assert!(!help_text.contains("/toolbox"));
        assert!(help_res.conversation.is_some(), "local slash reply must persist into conversation");

        // /memory empty -> list -> add -> list -> forget -> clear guard -> clear confirm
        let mem_empty = state
            .hermes_execute_slash_command_inner(None, Some(conv_id.clone()), "/memory".into())
            .await
            .unwrap();
        assert_eq!(mem_empty.reply_text.as_deref(), Some("No saved memories yet."));

        let mem_add = state
            .hermes_execute_slash_command_inner(
                None,
                Some(conv_id.clone()),
                "/memory add Prefers dark mode".into(),
            )
            .await
            .unwrap();
        assert!(mem_add
            .reply_text
            .as_deref()
            .unwrap_or("")
            .contains("Prefers dark mode"));

        let mem_list = state
            .hermes_execute_slash_command_inner(None, Some(conv_id.clone()), "/memory list".into())
            .await
            .unwrap();
        let list_text = mem_list.reply_text.clone().unwrap_or_default();
        assert!(list_text.contains("#1 [Fact] Prefers dark mode"));

        let mem_clear_guard = state
            .hermes_execute_slash_command_inner(None, Some(conv_id.clone()), "/memory clear".into())
            .await
            .unwrap();
        assert!(mem_clear_guard
            .reply_text
            .as_deref()
            .unwrap_or("")
            .contains("/memory clear confirm"));

        let mem_forget = state
            .hermes_execute_slash_command_inner(
                None,
                Some(conv_id.clone()),
                "/memory forget 1".into(),
            )
            .await
            .unwrap();
        assert_eq!(mem_forget.reply_text.as_deref(), Some("Forgot memory #1."));

        let _ = state
            .hermes_execute_slash_command_inner(
                None,
                Some(conv_id.clone()),
                "/memory add Second fact".into(),
            )
            .await
            .unwrap();
        let mem_clear = state
            .hermes_execute_slash_command_inner(
                None,
                Some(conv_id.clone()),
                "/memory clear confirm".into(),
            )
            .await
            .unwrap();
        assert!(mem_clear
            .reply_text
            .as_deref()
            .unwrap_or("")
            .contains("Cleared 1 saved memory."));

        // /log empty -> after journal append -> returns real entry
        let log_empty = state
            .hermes_execute_slash_command_inner(None, Some(conv_id.clone()), "/log 5".into())
            .await
            .unwrap();
        assert_eq!(log_empty.reply_text.as_deref(), Some("Activity log is empty."));

        state
            .journal
            .append("test", "slash log verification line")
            .await
            .unwrap();
        let log_res = state
            .hermes_execute_slash_command_inner(None, Some(conv_id.clone()), "/log 5".into())
            .await
            .unwrap();
        assert!(log_res
            .reply_text
            .as_deref()
            .unwrap_or("")
            .contains("slash log verification line"));

        // Verify persisted slash turns exist in the conversation store.
        let persisted = state.hermes_get_conversation_inner(conv_id).await.unwrap();
        assert!(
            persisted
                .messages
                .iter()
                .any(|m| m.role == "user" && m.content == "/log 5"),
            "slash command input should be persisted as user message"
        );
        assert!(
            persisted
                .messages
                .iter()
                .any(|m| m.role == "assistant" && m.content.contains("slash log verification line")),
            "slash command reply should be persisted as assistant message"
        );

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn voice_and_chat_prompts_queue_fifo_and_drain_sequentially_on_same_hermes_session() {
        let (state, dir) = make_chat_test_state().await;
        let conv = state
            .hermes_create_conversation_inner(Some("Queue Test Chat".into()))
            .await
            .unwrap();
        let conv_id = conv.summary.id.clone();

        state.vm_mgr.set_phase(VmPhase::Ready).await;
        state
            .connect_api_key_provider_inner(
                "openrouter".into(),
                "sk-or-test-key-queue".into(),
                None,
            )
            .await
            .unwrap();
        state
            .set_model_config_inner(ModelConfigInput {
                primary_model: Some("anthropic/claude-sonnet-4".into()),
                ..Default::default()
            })
            .await
            .unwrap();

        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        state
            .hermes_bridge
            .set_gateway_endpoint_override(Some(addr.to_string()))
            .await;

        let (turn1_started_tx, turn1_started_rx) = tokio::sync::oneshot::channel::<()>();
        let (turn1_release_tx, turn1_release_rx) = tokio::sync::oneshot::channel::<()>();
        let recorded_headers: Arc<std::sync::Mutex<Vec<(String, String)>>> =
            Arc::new(std::sync::Mutex::new(Vec::new()));
        let recorded_headers_srv = Arc::clone(&recorded_headers);

        let server_task = tokio::spawn(async move {
            let mut turn1_started_tx = Some(turn1_started_tx);
            let mut turn1_release_rx = Some(turn1_release_rx);
            for turn_idx in 1..=3_u32 {
                let (mut sock, _) = listener.accept().await.unwrap();
                let mut buf = vec![0_u8; 8192];
                let n = sock.read(&mut buf).await.unwrap();
                let req_str = String::from_utf8_lossy(&buf[..n]).to_string();
                let session_hdr = req_str
                    .lines()
                    .find_map(|l| l.strip_prefix("X-Hermes-Session-Id: "))
                    .unwrap_or("")
                    .trim()
                    .to_string();
                let idem_hdr = req_str
                    .lines()
                    .find_map(|l| l.strip_prefix("Idempotency-Key: "))
                    .unwrap_or("")
                    .trim()
                    .to_string();
                recorded_headers_srv
                    .lock()
                    .unwrap()
                    .push((session_hdr, idem_hdr));

                if turn_idx == 1 {
                    if let Some(tx) = turn1_started_tx.take() {
                        let _ = tx.send(());
                    }
                    if let Some(rx) = turn1_release_rx.take() {
                        let _ = rx.await;
                    }
                }
                let resp = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nConnection: close\r\n\r\n\
                     data: {{\"id\":\"q_{turn_idx}\",\"choices\":[{{\"delta\":{{\"content\":\"Reply {turn_idx}\"}}}}]}}\n\n\
                     data: [DONE]\n\n"
                );
                sock.write_all(resp.as_bytes()).await.unwrap();
                let _ = sock.shutdown().await;
            }
        });

        let first = dispatch_voice_prompt_to_chat_detailed(
            None,
            (*state).clone(),
            "First voice message".into(),
        )
        .await
        .unwrap();
        assert_eq!(first.conversation_id, conv_id);
        assert_eq!(first.queued_position, None);

        // Wait until turn #1 hits the mock Hermes server.
        turn1_started_rx.await.unwrap();

        // Enqueue #2 via VoiceHUD and #3 via Chat composer while turn #1 is active.
        let second = dispatch_voice_prompt_to_chat_detailed(
            None,
            (*state).clone(),
            "Second voice message".into(),
        )
        .await
        .unwrap();
        assert_eq!(second.queued_position, Some(1));

        let third_detail = state
            .hermes_send_message_inner(
                None,
                Some(conv_id.clone()),
                "Third chat message".into(),
                Vec::new(),
            )
            .await
            .unwrap();
        assert_eq!(third_detail.queued, Some(true));

        let queued_now = state.hermes_get_queued_messages_inner(conv_id.clone()).await;
        assert_eq!(queued_now.len(), 2);
        assert_eq!(queued_now[0].prompt, "Second voice message");
        assert_eq!(queued_now[0].source, "voice");
        assert_eq!(queued_now[1].prompt, "Third chat message");
        assert_eq!(queued_now[1].source, "chat");

        // Release turn #1 and wait for all 3 turns to drain sequentially.
        let _ = turn1_release_tx.send(());
        server_task.await.unwrap();

        for _ in 0..80 {
            let detail = state
                .hermes_get_conversation_inner(conv_id.clone())
                .await
                .unwrap();
            if detail.messages.len() == 6
                && detail.messages[5].status.as_deref() == Some("complete")
            {
                break;
            }
            tokio::time::sleep(std::time::Duration::from_millis(25)).await;
        }

        let final_detail = state
            .hermes_get_conversation_inner(conv_id.clone())
            .await
            .unwrap();
        assert_eq!(final_detail.messages.len(), 6);
        assert_eq!(final_detail.messages[0].content, "First voice message");
        assert_eq!(final_detail.messages[1].content, "Reply 1");
        assert_eq!(final_detail.messages[2].content, "Second voice message");
        assert_eq!(final_detail.messages[3].content, "Reply 2");
        assert_eq!(final_detail.messages[4].content, "Third chat message");
        assert_eq!(final_detail.messages[5].content, "Reply 3");

        let headers = recorded_headers.lock().unwrap().clone();
        assert_eq!(headers.len(), 3);
        assert!(!headers[0].0.is_empty());
        assert_eq!(headers[0].0, headers[1].0);
        assert_eq!(headers[1].0, headers[2].0);
        assert!(!headers[0].1.is_empty());
        assert_ne!(headers[0].1, headers[1].1);
        assert_ne!(headers[1].1, headers[2].1);

        let events = state.emitter.take_recorded();
        assert!(events
            .iter()
            .any(|e| e.name == EVENT_DICTATOR_LIBERATED_CHAT_QUEUE_UPDATED));

        assert!(state
            .hermes_get_queued_messages_inner(conv_id.clone())
            .await
            .is_empty());

        // Test queue remove + pause-on-cancel + manual drain.
        let listener2 = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr2 = listener2.local_addr().unwrap();
        state
            .hermes_bridge
            .set_gateway_endpoint_override(Some(addr2.to_string()))
            .await;

        let (c_started_tx, c_started_rx) = tokio::sync::oneshot::channel::<()>();
        let server_task2 = tokio::spawn(async move {
            // Turn A: hold open until cancelled (socket closed by client).
            let (mut sock_a, _) = listener2.accept().await.unwrap();
            let mut buf = vec![0_u8; 4096];
            let _ = sock_a.read(&mut buf).await;
            let _ = c_started_tx.send(());
            let _ = sock_a
                .write_all(b"HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\n\r\n")
                .await;
            tokio::time::sleep(std::time::Duration::from_millis(400)).await;
            drop(sock_a);

            // Turn B: resumed via manual drain.
            let (mut sock_b, _) = listener2.accept().await.unwrap();
            let _ = sock_b.read(&mut buf).await;
            let resp = "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nConnection: close\r\n\r\n\
                 data: {\"id\":\"q_resumed\",\"choices\":[{\"delta\":{\"content\":\"Resumed reply\"}}]}\n\n\
                 data: [DONE]\n\n";
            sock_b.write_all(resp.as_bytes()).await.unwrap();
            let _ = sock_b.shutdown().await;
        });

        let _ = dispatch_voice_prompt_to_chat_detailed(
            None,
            (*state).clone(),
            "Cancelable turn".into(),
        )
        .await
        .unwrap();
        c_started_rx.await.unwrap();

        let _ = dispatch_voice_prompt_to_chat_detailed(
            None,
            (*state).clone(),
            "Drop me".into(),
        )
        .await
        .unwrap();
        let _ = dispatch_voice_prompt_to_chat_detailed(
            None,
            (*state).clone(),
            "Keep and drain me".into(),
        )
        .await
        .unwrap();
        let q_list = state.hermes_get_queued_messages_inner(conv_id.clone()).await;
        assert_eq!(q_list.len(), 2);
        let after_rm = state
            .hermes_remove_queued_message_inner(None, conv_id.clone(), q_list[0].id.clone())
            .await;
        assert_eq!(after_rm.len(), 1);
        assert_eq!(after_rm[0].prompt, "Keep and drain me");

        // Cancel active turn: queued item must remain paused, NOT dropped.
        state
            .hermes_cancel_message_inner(conv_id.clone())
            .await
            .unwrap();
        for _ in 0..40 {
            let detail = state
                .hermes_get_conversation_inner(conv_id.clone())
                .await
                .unwrap();
            if detail
                .messages
                .last()
                .is_some_and(|m| m.status.as_deref() == Some("cancelled"))
            {
                break;
            }
            tokio::time::sleep(std::time::Duration::from_millis(25)).await;
        }
        let still_queued = state.hermes_get_queued_messages_inner(conv_id.clone()).await;
        assert_eq!(still_queued.len(), 1);

        // Manually drain paused queue item.
        let after_drain = state
            .hermes_drain_queued_messages_inner(None, conv_id.clone(), None)
            .await
            .unwrap();
        assert!(after_drain.is_empty());
        server_task2.await.unwrap();

        for _ in 0..40 {
            let detail = state
                .hermes_get_conversation_inner(conv_id.clone())
                .await
                .unwrap();
            if detail
                .messages
                .last()
                .is_some_and(|m| m.content == "Resumed reply" && m.status.as_deref() == Some("complete"))
            {
                break;
            }
            tokio::time::sleep(std::time::Duration::from_millis(25)).await;
        }
        let resumed_detail = state
            .hermes_get_conversation_inner(conv_id.clone())
            .await
            .unwrap();
        assert_eq!(
            resumed_detail.messages.last().map(|m| m.content.as_str()),
            Some("Resumed reply")
        );

        let _ = std::fs::remove_dir_all(&dir);
    }
}

use std::sync::Arc;

use chrono::Utc;
use dictator_liberated_telegram::{
    GrammersAuthState, MtprotoApiCredentials, TelegramError, TelegramTransport,
};
use serde::{Deserialize, Serialize};
use tauri::State;

use crate::commands::AppBackendState;

pub const EVENT_TELEGRAM_MTPROTO_AUTH_STATE: &str = "telegram://mtproto-auth-state";
pub const EVENT_TELEGRAM_MTPROTO_QR_UPDATED: &str = "telegram://mtproto-qr-updated";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum MtprotoUiAuthStep {
    Disconnected,
    QrReady,
    AwaitingPhone,
    AwaitingCode,
    #[serde(rename = "awaiting-2fa", alias = "awaiting2fa")]
    Awaiting2fa,
    Connected,
    FloodWait,
    Error,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum MtprotoApiCredentialsSource {
    BuildEnv,
    CustomOverride,
    Missing,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum MtprotoSessionVaultStorage {
    HostSecretVault,
    None,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MtprotoAccountStatus {
    pub supported_in_current_phase: bool,
    pub auth_step: MtprotoUiAuthStep,
    pub account_label: Option<String>,
    pub display_name: Option<String>,
    pub avatar_data_url: Option<String>,
    pub qr_login_url: Option<String>,
    pub qr_expires_in_sec: Option<u64>,
    pub api_credentials_configured: bool,
    pub api_credentials_source: MtprotoApiCredentialsSource,
    pub custom_api_id_override: Option<String>,
    pub has_custom_api_hash_override: bool,
    pub masked_phone_hint: Option<String>,
    pub two_factor_hint: Option<String>,
    pub flood_wait_seconds_remaining: Option<u64>,
    pub last_error: Option<String>,
    pub session_vault_storage: MtprotoSessionVaultStorage,
    pub hybrid_mode_active: bool,
    pub fast_path_unlocked: bool,
    pub personal_watch_unlocked: bool,
    pub ai_tools_enabled: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MtprotoQrUpdatedPayload {
    pub qr_login_url: String,
}

#[derive(Debug, Clone, Default)]
pub struct MtprotoUiRuntimeMeta {
    pub qr_expires_at_unix: Option<i64>,
    pub masked_phone_hint: Option<String>,
    pub flood_wait_until_unix: Option<i64>,
    pub last_error: Option<String>,
    /// Monotonic generation bumped on every QR/phone/logout transition so stale in-flight
    /// polls or background errors can never wipe or reset an active QR login flow (NORM-706).
    pub qr_flow_generation: u64,
}

pub(crate) fn compute_flood_wait_remaining(
    flood_wait_until_unix: Option<i64>,
    now_unix: i64,
) -> Option<u64> {
    let until = flood_wait_until_unix?;
    let remaining = until.saturating_sub(now_unix);
    if remaining > 0 {
        Some(remaining as u64)
    } else {
        None
    }
}

fn mask_phone_hint(phone: &str) -> String {
    let trimmed = phone.trim();
    let chars: Vec<char> = trimmed.chars().collect();
    if chars.len() <= 4 {
        return "••••".into();
    }
    let prefix: String = chars.iter().take(2).collect();
    let suffix: String = chars.iter().skip(chars.len() - 4).collect();
    format!("{prefix}••••{suffix}")
}

impl AppBackendState {
    async fn resolve_api_credentials_status(
        &self,
    ) -> (bool, MtprotoApiCredentialsSource, Option<String>, bool) {
        if let Ok(Some((id, _hash))) = self
            .grammers
            .session_store()
            .load_api_creds_override()
            .await
        {
            return (
                true,
                MtprotoApiCredentialsSource::CustomOverride,
                Some(id.to_string()),
                true,
            );
        }

        if let Ok(creds) = MtprotoApiCredentials::resolve(None, None) {
            return (
                true,
                MtprotoApiCredentialsSource::BuildEnv,
                None,
                creds.source == dictator_liberated_telegram::ApiCredentialSource::SettingsOverride,
            );
        }

        (false, MtprotoApiCredentialsSource::Missing, None, false)
    }

    pub async fn get_mtproto_account_status_inner(&self) -> MtprotoAccountStatus {
        let auth_state = self.grammers.auth_state().await;
        let has_vault_session = self
            .grammers
            .session_store()
            .load_session()
            .await
            .ok()
            .flatten()
            .is_some();

        let (
            api_credentials_configured,
            api_credentials_source,
            custom_api_id_override,
            has_custom_api_hash_override,
        ) = self.resolve_api_credentials_status().await;

        let bot_paired_remote = self.botfather.status().await.paired_owner_chat_id.is_some();

        let now_unix = Utc::now().timestamp();
        let (policy_enabled, meta, bot_paired_cfg, ai_tools_enabled, flood_wait_seconds_remaining) = {
            let mut rt = self.runtime.lock().await;
            let remaining =
                compute_flood_wait_remaining(rt.mtproto_meta.flood_wait_until_unix, now_unix);
            if remaining.is_none() && rt.mtproto_meta.flood_wait_until_unix.is_some() {
                rt.mtproto_meta.flood_wait_until_unix = None;
                if rt.mtproto_meta.last_error.as_deref().is_some_and(|e| {
                    let lower = e.to_ascii_lowercase();
                    lower.contains("rate limited") || lower.contains("flood")
                }) {
                    rt.mtproto_meta.last_error = None;
                }
            }
            (
                rt.telegram_policy.enabled,
                rt.mtproto_meta.clone(),
                rt.config.paired || rt.poller.bot_paired,
                rt.config.mtproto_ai_tools_enabled,
                remaining,
            )
        };
        let bot_paired = bot_paired_cfg || bot_paired_remote;

        let mut auth_step;
        let mut account_label = None;
        let mut display_name = None;
        let mut avatar_data_url = None;
        let mut qr_login_url = None;
        let mut qr_expires_in_sec = None;
        let mut masked_phone_hint = meta.masked_phone_hint.clone();
        let mut two_factor_hint = None;
        let mut connected = false;

        match auth_state {
            GrammersAuthState::Disconnected => {
                auth_step = if flood_wait_seconds_remaining.is_some() {
                    MtprotoUiAuthStep::FloodWait
                } else if meta.last_error.is_some() {
                    MtprotoUiAuthStep::Error
                } else {
                    MtprotoUiAuthStep::Disconnected
                };
            }
            GrammersAuthState::QrPending { qr_url, .. } => {
                auth_step = MtprotoUiAuthStep::QrReady;
                qr_login_url = Some(qr_url);
                qr_expires_in_sec = meta
                    .qr_expires_at_unix
                    .map(|exp| exp.saturating_sub(now_unix).max(0) as u64)
                    .or(Some(30));
            }
            GrammersAuthState::CodePending { phone, .. } => {
                auth_step = MtprotoUiAuthStep::AwaitingCode;
                masked_phone_hint = Some(mask_phone_hint(&phone));
            }
            GrammersAuthState::Password2faRequired { hint } => {
                auth_step = MtprotoUiAuthStep::Awaiting2fa;
                two_factor_hint = hint;
            }
            GrammersAuthState::Connected {
                user_id,
                username,
                phone_masked,
                display_name: conn_display_name,
                avatar_data_url: conn_avatar,
            } => {
                auth_step = MtprotoUiAuthStep::Connected;
                connected = true;
                masked_phone_hint = phone_masked.clone().or(masked_phone_hint);
                display_name = conn_display_name;
                avatar_data_url = conn_avatar;
                account_label = Some(match username {
                    Some(u) if !u.trim().is_empty() => format!("@{u}"),
                    _ => format!("Account {user_id}"),
                });
            }
        }

        if flood_wait_seconds_remaining.is_some() && !connected {
            auth_step = MtprotoUiAuthStep::FloodWait;
        }

        let session_vault_storage = if connected || has_vault_session {
            MtprotoSessionVaultStorage::HostSecretVault
        } else {
            MtprotoSessionVaultStorage::None
        };

        let hybrid_mode_active = connected && bot_paired && policy_enabled;
        let fast_path_unlocked = hybrid_mode_active;
        let personal_watch_unlocked = hybrid_mode_active;

        MtprotoAccountStatus {
            supported_in_current_phase: true,
            auth_step,
            account_label,
            display_name,
            avatar_data_url,
            qr_login_url,
            qr_expires_in_sec,
            api_credentials_configured,
            api_credentials_source,
            custom_api_id_override,
            has_custom_api_hash_override,
            masked_phone_hint,
            two_factor_hint,
            flood_wait_seconds_remaining,
            last_error: meta.last_error,
            session_vault_storage,
            hybrid_mode_active,
            fast_path_unlocked,
            personal_watch_unlocked,
            ai_tools_enabled,
        }
    }

    async fn emit_mtproto_status(&self) -> MtprotoAccountStatus {
        let status = self.get_mtproto_account_status_inner().await;
        self.emitter
            .emit_typed(EVENT_TELEGRAM_MTPROTO_AUTH_STATE, &status);
        status
    }

    async fn emit_mtproto_status_and_snapshot(&self) -> MtprotoAccountStatus {
        let status = self.emit_mtproto_status().await;
        let _ = self.emit_snapshot_without_app().await;
        status
    }

    async fn emit_mtproto_status_then_refresh_snapshot(&self) -> MtprotoAccountStatus {
        let status = self.emit_mtproto_status().await;
        let state = self.clone();
        tokio::spawn(async move {
            let _ = state.emit_snapshot_without_app().await;
        });
        status
    }

    async fn ensure_mtproto_auth_allowed(&self) -> Result<(), String> {
        let enabled = {
            let rt = self.runtime.lock().await;
            rt.telegram_policy.enabled
        };
        if !enabled {
            let msg = "Telegram integration is disabled in policy".to_string();
            {
                let mut rt = self.runtime.lock().await;
                rt.mtproto_meta.last_error = Some(msg.clone());
            }
            let _ = self.journal.append("grammers.policy_deny", &msg).await;
            let _ = self.emit_mtproto_status_and_snapshot().await;
            return Err(msg);
        }
        Ok(())
    }

    async fn map_telegram_auth_error(&self, err: TelegramError) -> String {
        let msg = err.to_string();
        let mut rt = self.runtime.lock().await;
        match err {
            TelegramError::RateLimited { retry_after_secs } => {
                let now_unix = Utc::now().timestamp();
                let wait_secs = retry_after_secs.max(1) as i64;
                rt.mtproto_meta.flood_wait_until_unix = Some(now_unix.saturating_add(wait_secs));
                rt.mtproto_meta.last_error = Some(msg.clone());
            }
            _ => {
                rt.mtproto_meta.flood_wait_until_unix = None;
                rt.mtproto_meta.last_error = Some(msg.clone());
            }
        }
        drop(rt);
        let _ = self.emit_mtproto_status_and_snapshot().await;
        msg
    }

    pub async fn start_mtproto_qr_login_inner(&self) -> Result<MtprotoAccountStatus, String> {
        self.ensure_mtproto_auth_allowed().await?;
        let start_gen = {
            let mut rt = self.runtime.lock().await;
            rt.mtproto_meta.qr_flow_generation = rt.mtproto_meta.qr_flow_generation.wrapping_add(1);
            rt.mtproto_meta.qr_flow_generation
        };
        let token = match self.grammers.start_qr_login().await {
            Ok(t) => t,
            Err(e) => {
                let cur_gen = self.runtime.lock().await.mtproto_meta.qr_flow_generation;
                if cur_gen != start_gen {
                    return Ok(self.get_mtproto_account_status_inner().await);
                }
                return Err(self.map_telegram_auth_error(e).await);
            }
        };
        if self.runtime.lock().await.mtproto_meta.qr_flow_generation != start_gen {
            return Ok(self.get_mtproto_account_status_inner().await);
        }
        if matches!(
            self.grammers.auth_state().await,
            GrammersAuthState::Password2faRequired { .. }
        ) {
            {
                let mut rt = self.runtime.lock().await;
                rt.mtproto_meta.qr_expires_at_unix = None;
                rt.mtproto_meta.flood_wait_until_unix = None;
                rt.mtproto_meta.last_error = None;
            }
            let _ = self
                .journal
                .append(
                    "grammers.auth",
                    "MTProto QR login requires 2FA cloud password",
                )
                .await;
            return Ok(self.emit_mtproto_status_then_refresh_snapshot().await);
        }
        {
            let now = Utc::now().timestamp();
            let raw_exp = token.expires_at.timestamp();
            let ttl = raw_exp.saturating_sub(now);
            let clamped_exp = if (10..=120).contains(&ttl) {
                raw_exp
            } else {
                now + 30
            };
            let mut rt = self.runtime.lock().await;
            rt.mtproto_meta.qr_expires_at_unix = Some(clamped_exp);
            rt.mtproto_meta.flood_wait_until_unix = None;
            rt.mtproto_meta.last_error = None;
        }
        self.emitter.emit_typed(
            EVENT_TELEGRAM_MTPROTO_QR_UPDATED,
            &MtprotoQrUpdatedPayload {
                qr_login_url: token.qr_url,
            },
        );
        let _ = self
            .journal
            .append("grammers.auth", "Started MTProto QR login flow")
            .await;
        Ok(self.emit_mtproto_status_then_refresh_snapshot().await)
    }

    pub async fn poll_mtproto_qr_login_inner(
        &self,
        simulate_complete: Option<bool>,
    ) -> Result<MtprotoAccountStatus, String> {
        if simulate_complete == Some(true) {
            #[cfg(not(test))]
            {
                return Err("simulate_complete is disabled in production".into());
            }
            #[cfg(test)]
            if self.simulated_mtproto_driver.is_none() {
                return Err("simulate_complete is disabled in production".into());
            }
        }
        self.ensure_mtproto_auth_allowed().await?;
        let poll_gen = self.runtime.lock().await.mtproto_meta.qr_flow_generation;
        let token_id = match self.grammers.auth_state().await {
            GrammersAuthState::QrPending { token_id, .. } => token_id,
            GrammersAuthState::Connected { .. }
            | GrammersAuthState::Password2faRequired { .. } => {
                return Ok(self.emit_mtproto_status_and_snapshot().await);
            }
            _ => return Err("no active MTProto QR login session".into()),
        };

        if simulate_complete == Some(true) {
            #[cfg(test)]
            if let Some(sim) = &self.simulated_mtproto_driver {
                sim.approve_qr_scan().await;
            }
        }

        match self.grammers.poll_qr_login(&token_id).await {
            Ok(next_state) => {
                if self.runtime.lock().await.mtproto_meta.qr_flow_generation != poll_gen {
                    // A newer QR flow, phone login, or explicit logout superseded this poll;
                    // ignore stale results without touching runtime meta or emitting stale events.
                    return Ok(self.get_mtproto_account_status_inner().await);
                }
                match next_state {
                    GrammersAuthState::QrPending {
                        qr_url: prev_url, ..
                    } => {
                        if let Some(live) = &self.live_grammers_driver {
                            if let Some(rotated) = live.current_qr_login_token().await {
                                let now = Utc::now().timestamp();
                                let raw_exp = rotated.expires_at.timestamp();
                                let ttl = raw_exp.saturating_sub(now);
                                let clamped_exp = if (10..=120).contains(&ttl) {
                                    raw_exp
                                } else {
                                    now + 30
                                };
                                {
                                    let mut rt = self.runtime.lock().await;
                                    rt.mtproto_meta.qr_expires_at_unix = Some(clamped_exp);
                                }
                                if rotated.qr_url != prev_url {
                                    self.grammers
                                        .update_pending_qr_token(
                                            rotated.token_id,
                                            rotated.qr_url.clone(),
                                        )
                                        .await;
                                    self.emitter.emit_typed(
                                        EVENT_TELEGRAM_MTPROTO_QR_UPDATED,
                                        &MtprotoQrUpdatedPayload {
                                            qr_login_url: rotated.qr_url,
                                        },
                                    );
                                }
                            }
                        }
                    }
                    GrammersAuthState::Password2faRequired { .. } => {
                        let mut rt = self.runtime.lock().await;
                        rt.mtproto_meta.qr_expires_at_unix = None;
                        rt.mtproto_meta.flood_wait_until_unix = None;
                        rt.mtproto_meta.last_error = None;
                    }
                    GrammersAuthState::Connected { .. } => {
                        {
                            let mut rt = self.runtime.lock().await;
                            rt.mtproto_meta.qr_expires_at_unix = None;
                            rt.mtproto_meta.flood_wait_until_unix = None;
                            rt.mtproto_meta.last_error = None;
                        }
                        let _ = self.grammers.start().await;
                        self.start_live_grammers_incoming_loop().await;
                        self.refresh_journal_scrubber().await;
                        self.refresh_active_mcp_tools().await;
                    }
                    _ => {}
                }
                Ok(self.emit_mtproto_status_and_snapshot().await)
            }
            Err(e) => {
                if self.runtime.lock().await.mtproto_meta.qr_flow_generation != poll_gen {
                    return Ok(self.get_mtproto_account_status_inner().await);
                }
                Err(self.map_telegram_auth_error(e).await)
            }
        }
    }

    pub async fn start_mtproto_phone_login_inner(
        &self,
        phone_number: String,
    ) -> Result<MtprotoAccountStatus, String> {
        self.ensure_mtproto_auth_allowed().await?;
        // Clear any stale QR pending state immediately so phone login errors never snap the UI back to QR.
        self.grammers.clear_pending_qr_state().await;
        {
            let mut rt = self.runtime.lock().await;
            rt.mtproto_meta.qr_flow_generation = rt.mtproto_meta.qr_flow_generation.wrapping_add(1);
            rt.mtproto_meta.qr_expires_at_unix = None;
        }
        let trimmed = phone_number.trim();
        if trimmed.len() < 6 {
            let msg = "Valid phone number with country code is required (e.g. +15551234567)".to_string();
            {
                let mut rt = self.runtime.lock().await;
                rt.mtproto_meta.flood_wait_until_unix = None;
                rt.mtproto_meta.last_error = Some(msg.clone());
            }
            let _ = self.emit_mtproto_status_and_snapshot().await;
            return Err(msg);
        }
        match self.grammers.send_login_code(trimmed).await {
            Ok(challenge) => {
                let mut rt = self.runtime.lock().await;
                rt.mtproto_meta.masked_phone_hint = Some(mask_phone_hint(&challenge.phone));
                rt.mtproto_meta.flood_wait_until_unix = None;
                rt.mtproto_meta.last_error = None;
                drop(rt);
                let _ = self
                    .journal
                    .append("grammers.auth", "Requested MTProto phone login code")
                    .await;
                Ok(self.emit_mtproto_status_and_snapshot().await)
            }
            Err(e) => Err(self.map_telegram_auth_error(e).await),
        }
    }

    pub async fn mtproto_resend_code_inner(&self) -> Result<MtprotoAccountStatus, String> {
        self.ensure_mtproto_auth_allowed().await?;
        match self.grammers.resend_login_code().await {
            Ok(challenge) => {
                {
                    let mut rt = self.runtime.lock().await;
                    rt.mtproto_meta.masked_phone_hint = Some(mask_phone_hint(&challenge.phone));
                    rt.mtproto_meta.flood_wait_until_unix = None;
                    rt.mtproto_meta.last_error = None;
                }
                let _ = self
                    .journal
                    .append("grammers.auth", "Resent MTProto phone login code")
                    .await;
                Ok(self.emit_mtproto_status_and_snapshot().await)
            }
            Err(e) => Err(self.map_telegram_auth_error(e).await),
        }
    }

    pub async fn submit_mtproto_code_inner(
        &self,
        code: String,
    ) -> Result<MtprotoAccountStatus, String> {
        self.ensure_mtproto_auth_allowed().await?;
        let trimmed = code.trim();
        if trimmed.is_empty() {
            return Err("verification code cannot be empty".into());
        }
        let (phone, phone_code_hash) = match self.grammers.auth_state().await {
            GrammersAuthState::CodePending {
                phone,
                phone_code_hash,
            } => (phone, phone_code_hash),
            _ => return Err("no pending phone login code challenge".into()),
        };

        match self
            .grammers
            .sign_in_code(&phone, &phone_code_hash, trimmed)
            .await
        {
            Ok(next_state) => {
                {
                    let mut rt = self.runtime.lock().await;
                    rt.mtproto_meta.flood_wait_until_unix = None;
                    rt.mtproto_meta.last_error = None;
                }
                if matches!(next_state, GrammersAuthState::Connected { .. }) {
                    let _ = self.grammers.start().await;
                    self.start_live_grammers_incoming_loop().await;
                    self.refresh_journal_scrubber().await;
                    self.refresh_active_mcp_tools().await;
                }
                Ok(self.emit_mtproto_status_and_snapshot().await)
            }
            Err(e) => Err(self.map_telegram_auth_error(e).await),
        }
    }

    pub async fn submit_mtproto_2fa_inner(
        &self,
        password: String,
    ) -> Result<MtprotoAccountStatus, String> {
        self.ensure_mtproto_auth_allowed().await?;
        if password.is_empty() {
            return Err("2FA password cannot be empty".into());
        }
        if !matches!(
            self.grammers.auth_state().await,
            GrammersAuthState::Password2faRequired { .. }
        ) {
            return Err("2FA password is not currently requested".into());
        }

        match self.grammers.verify_2fa_password(&password).await {
            Ok(_) => {
                {
                    let mut rt = self.runtime.lock().await;
                    rt.mtproto_meta.flood_wait_until_unix = None;
                    rt.mtproto_meta.last_error = None;
                }
                let _ = self.grammers.start().await;
                self.start_live_grammers_incoming_loop().await;
                self.refresh_journal_scrubber().await;
                self.refresh_active_mcp_tools().await;
                let _ = self
                    .journal
                    .append("grammers.auth", "MTProto 2FA verified and session vaulted")
                    .await;
                Ok(self.emit_mtproto_status_and_snapshot().await)
            }
            Err(e) => Err(self.map_telegram_auth_error(e).await),
        }
    }

    pub async fn logout_mtproto_inner(&self) -> Result<MtprotoAccountStatus, String> {
        {
            let mut rt = self.runtime.lock().await;
            rt.mtproto_meta.qr_flow_generation = rt.mtproto_meta.qr_flow_generation.wrapping_add(1);
        }
        self.stop_live_grammers_incoming_loop().await;
        // Always complete local reset + vault wipe even if offline, disconnected, in FloodWait, or in Error state.
        let _ = self.grammers.log_out().await;
        if let Some(live) = &self.live_grammers_driver {
            live.disconnect_transport().await;
        }
        {
            let mut rt = self.runtime.lock().await;
            let next_gen = rt.mtproto_meta.qr_flow_generation.wrapping_add(1);
            rt.mtproto_meta = MtprotoUiRuntimeMeta {
                qr_flow_generation: next_gen,
                ..Default::default()
            };
        }
        self.refresh_journal_scrubber().await;
        self.refresh_active_mcp_tools().await;
        let _ = self
            .journal
            .append(
                "grammers.auth",
                "Logged out personal Telegram account and wiped host SecretVault session",
            )
            .await;
        Ok(self.emit_mtproto_status_then_refresh_snapshot().await)
    }

    pub async fn set_mtproto_ai_tools_enabled_inner(
        &self,
        enabled: bool,
    ) -> Result<MtprotoAccountStatus, String> {
        {
            let mut rt = self.runtime.lock().await;
            rt.config.mtproto_ai_tools_enabled = enabled;
            self.persist_config_and_seal(&rt).await;
        }
        self.refresh_active_mcp_tools().await;
        let _ = self
            .journal
            .append(
                "grammers.config",
                &format!("Set personal Telegram AI tools exposure to {enabled}"),
            )
            .await;
        Ok(self.emit_mtproto_status_and_snapshot().await)
    }

    pub async fn set_mtproto_api_override_inner(
        &self,
        api_id: Option<String>,
        api_hash: Option<String>,
    ) -> Result<MtprotoAccountStatus, String> {
        let id_clean = api_id.as_deref().map(str::trim).filter(|s| !s.is_empty());
        let hash_clean = api_hash.as_deref().map(str::trim).filter(|s| !s.is_empty());

        match (id_clean, hash_clean) {
            (None, None) => {
                self.grammers
                    .session_store()
                    .clear_api_creds_override()
                    .await
                    .map_err(|e| e.to_string())?;
                self.grammers
                    .update_policy(|cfg| {
                        cfg.override_api_id = None;
                        cfg.override_api_hash = None;
                    })
                    .await;
                self.refresh_journal_scrubber().await;
                let _ = self
                    .journal
                    .append(
                        "grammers.config",
                        "Cleared MTProto API credentials override",
                    )
                    .await;
                Ok(self.emit_mtproto_status_and_snapshot().await)
            }
            (Some(id_str), Some(hash_str)) => {
                self.ensure_mtproto_auth_allowed().await?;
                let parsed_id = id_str
                    .parse::<i32>()
                    .map_err(|_| "api_id must be a positive integer".to_string())?;
                MtprotoApiCredentials::from_override(parsed_id, hash_str)
                    .map_err(|e| e.to_string())?;
                self.grammers
                    .set_api_credentials_override(parsed_id, hash_str)
                    .await
                    .map_err(|e| e.to_string())?;
                {
                    let mut rt = self.runtime.lock().await;
                    rt.mtproto_meta.last_error = None;
                }
                self.refresh_journal_scrubber().await;
                let _ = self
                    .journal
                    .append(
                        "grammers.config",
                        "Saved MTProto API credentials override in host SecretVault",
                    )
                    .await;
                Ok(self.emit_mtproto_status_and_snapshot().await)
            }
            _ => Err("both api_id and api_hash must be provided together".into()),
        }
    }
}

// ============================================================================
// Tauri v2 #[tauri::command] Phase 7 MTProto IPC Surface
// ============================================================================

#[tauri::command]
pub async fn get_mtproto_account_status(
    state: State<'_, Arc<AppBackendState>>,
) -> Result<MtprotoAccountStatus, String> {
    Ok(state.get_mtproto_account_status_inner().await)
}

#[tauri::command]
pub async fn start_mtproto_qr_login(
    state: State<'_, Arc<AppBackendState>>,
) -> Result<MtprotoAccountStatus, String> {
    state.start_mtproto_qr_login_inner().await
}

#[tauri::command]
pub async fn poll_mtproto_qr_login(
    state: State<'_, Arc<AppBackendState>>,
    simulate_complete: Option<bool>,
) -> Result<MtprotoAccountStatus, String> {
    #[cfg(not(test))]
    if simulate_complete == Some(true) {
        return Err("simulate_complete is disabled in production".into());
    }
    state.poll_mtproto_qr_login_inner(simulate_complete).await
}

#[tauri::command]
pub async fn submit_mtproto_phone(
    state: State<'_, Arc<AppBackendState>>,
    phone_number: String,
) -> Result<MtprotoAccountStatus, String> {
    state.start_mtproto_phone_login_inner(phone_number).await
}

#[tauri::command]
pub async fn start_mtproto_phone_login(
    state: State<'_, Arc<AppBackendState>>,
    phone_number: String,
) -> Result<MtprotoAccountStatus, String> {
    state.start_mtproto_phone_login_inner(phone_number).await
}

#[tauri::command]
pub async fn mtproto_resend_code(
    state: State<'_, Arc<AppBackendState>>,
) -> Result<MtprotoAccountStatus, String> {
    state.mtproto_resend_code_inner().await
}

#[tauri::command]
pub async fn submit_mtproto_code(
    state: State<'_, Arc<AppBackendState>>,
    code: String,
) -> Result<MtprotoAccountStatus, String> {
    state.submit_mtproto_code_inner(code).await
}

#[tauri::command]
pub async fn submit_mtproto_2fa_password(
    state: State<'_, Arc<AppBackendState>>,
    password: String,
) -> Result<MtprotoAccountStatus, String> {
    state.submit_mtproto_2fa_inner(password).await
}

#[tauri::command]
pub async fn submit_mtproto_2fa(
    state: State<'_, Arc<AppBackendState>>,
    password: String,
) -> Result<MtprotoAccountStatus, String> {
    state.submit_mtproto_2fa_inner(password).await
}

#[tauri::command]
pub async fn logout_mtproto_account(
    state: State<'_, Arc<AppBackendState>>,
) -> Result<MtprotoAccountStatus, String> {
    state.logout_mtproto_inner().await
}

#[tauri::command]
pub async fn logout_mtproto(
    state: State<'_, Arc<AppBackendState>>,
) -> Result<MtprotoAccountStatus, String> {
    state.logout_mtproto_inner().await
}

#[derive(Debug, Clone, Deserialize)]
#[serde(untagged)]
pub enum FlexibleApiId {
    Str(String),
    Int(i64),
    Uint(u64),
}

impl FlexibleApiId {
    fn into_opt_string(self) -> Option<String> {
        match self {
            Self::Str(s) => {
                let t = s.trim().to_string();
                (!t.is_empty()).then_some(t)
            }
            Self::Int(n) => Some(n.to_string()),
            Self::Uint(n) => Some(n.to_string()),
        }
    }
}

#[tauri::command]
pub async fn save_tg_api_credentials_override(
    state: State<'_, Arc<AppBackendState>>,
    api_id: Option<FlexibleApiId>,
    api_hash: Option<String>,
) -> Result<MtprotoAccountStatus, String> {
    state
        .set_mtproto_api_override_inner(api_id.and_then(FlexibleApiId::into_opt_string), api_hash)
        .await
}

#[tauri::command]
pub async fn set_mtproto_api_override(
    state: State<'_, Arc<AppBackendState>>,
    api_id: Option<FlexibleApiId>,
    api_hash: Option<String>,
) -> Result<MtprotoAccountStatus, String> {
    state
        .set_mtproto_api_override_inner(api_id.and_then(FlexibleApiId::into_opt_string), api_hash)
        .await
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TelegramContactItemDto {
    pub user_id: i64,
    pub display_name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub username: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub phone_masked: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub avatar_data_url: Option<String>,
}

impl AppBackendState {
    pub async fn list_mtproto_contacts_inner(
        &self,
        force_refresh: bool,
    ) -> Result<Vec<TelegramContactItemDto>, String> {
        let contacts = self
            .grammers
            .list_owner_contacts(force_refresh)
            .await
            .map_err(|e| e.to_string())?;
        let mut out: Vec<TelegramContactItemDto> = Vec::with_capacity(contacts.len());
        for c in contacts {
            let first = c.first_name.trim();
            let last = c.last_name.as_deref().map(str::trim).unwrap_or("");
            let full_name = match (first.is_empty(), last.is_empty()) {
                (false, false) => format!("{first} {last}"),
                (false, true) => first.to_string(),
                (true, false) => last.to_string(),
                (true, true) => c
                    .username
                    .as_deref()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(|u| format!("@{}", u.trim_start_matches('@')))
                    .unwrap_or_else(|| format!("User {}", c.user_id)),
            };
            let username = c
                .username
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(|u| format!("@{}", u.trim_start_matches('@')));
            let avatar_data_url = self
                .grammers
                .cached_avatar_data_url(c.user_id)
                .await
                .filter(|u| u.starts_with("data:image/") && u.len() <= 512_000);
            out.push(TelegramContactItemDto {
                user_id: c.user_id,
                display_name: full_name,
                username,
                phone_masked: c.phone_masked,
                avatar_data_url,
            });
        }
        out.sort_by(|a, b| {
            a.display_name
                .to_lowercase()
                .cmp(&b.display_name.to_lowercase())
        });
        Ok(out)
    }

    pub async fn hydrate_mtproto_contact_avatars_inner(
        &self,
        user_ids: Vec<i64>,
    ) -> Result<std::collections::HashMap<i64, String>, String> {
        let mut unique_ids = Vec::new();
        let mut seen = std::collections::HashSet::new();
        for uid in user_ids {
            if uid == 0
                || uid == dictator_liberated_telegram::SERVICE_NOTIFICATIONS_CHAT_ID
                || !seen.insert(uid)
            {
                continue;
            }
            unique_ids.push(uid);
            if unique_ids.len() >= 24 {
                break;
            }
        }
        if unique_ids.is_empty() {
            return Ok(std::collections::HashMap::new());
        }
        let sem = Arc::new(tokio::sync::Semaphore::new(6));
        let mut set = tokio::task::JoinSet::new();
        for uid in unique_ids {
            let grammers = Arc::clone(&self.grammers);
            let permit_sem = Arc::clone(&sem);
            set.spawn(async move {
                let Ok(_permit) = permit_sem.acquire_owned().await else {
                    return (uid, None);
                };
                let avatar = grammers
                    .peer_preview(uid)
                    .await
                    .and_then(|p| p.avatar_data_url)
                    .filter(|u| u.starts_with("data:image/") && u.len() <= 512_000);
                (uid, avatar)
            });
        }
        let mut out = std::collections::HashMap::new();
        while let Some(res) = set.join_next().await {
            if let Ok((uid, Some(av))) = res {
                out.insert(uid, av);
            }
        }
        Ok(out)
    }
}

#[tauri::command]
pub async fn set_mtproto_ai_tools_enabled(
    state: State<'_, Arc<AppBackendState>>,
    enabled: bool,
) -> Result<MtprotoAccountStatus, String> {
    state.set_mtproto_ai_tools_enabled_inner(enabled).await
}

#[tauri::command]
pub async fn list_mtproto_contacts(
    state: State<'_, Arc<AppBackendState>>,
    force_refresh: Option<bool>,
) -> Result<Vec<TelegramContactItemDto>, String> {
    state
        .list_mtproto_contacts_inner(force_refresh.unwrap_or(false))
        .await
}

#[tauri::command]
pub async fn hydrate_mtproto_contact_avatars(
    state: State<'_, Arc<AppBackendState>>,
    user_ids: Vec<i64>,
) -> Result<std::collections::HashMap<i64, String>, String> {
    state.hydrate_mtproto_contact_avatars_inner(user_ids).await
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use super::*;
    use dictator_liberated_core::config::StorageRoots;
    use dictator_liberated_platform_common::{MockPlatformBundle, PlatformServices};
    use dictator_liberated_telegram::TelegramTransportKind;
    use uuid::Uuid;

    use crate::events::EventEmitter;

    async fn make_mtproto_test_backend() -> (Arc<AppBackendState>, PathBuf) {
        let dir = std::env::temp_dir().join(format!("dictator-liberated-mtproto-test-{}", Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let platform: Arc<dyn PlatformServices> = Arc::new(MockPlatformBundle::new());
        let roots = StorageRoots::resolve(&dir, None);
        let state = Arc::new(
            AppBackendState::initialize(platform, roots, EventEmitter::with_recording()).await,
        );
        (state, dir)
    }

    #[tokio::test]
    async fn flexible_api_id_accepts_both_string_and_numeric_json() {
        let s: FlexibleApiId = serde_json::from_str(r#""123456""#).unwrap();
        assert_eq!(s.into_opt_string().as_deref(), Some("123456"));

        let n: FlexibleApiId = serde_json::from_str("123456").unwrap();
        assert_eq!(n.into_opt_string().as_deref(), Some("123456"));
    }

    #[tokio::test]
    async fn qr_to_phone_code_2fa_connected_and_logout_wipes_vault() {
        let (state, dir) = make_mtproto_test_backend().await;

        // Configure API override strictly in SecretVault without leaking api_hash
        let test_hash = "0123456789abcdef0123456789abcdef";
        let creds_status = state
            .set_mtproto_api_override_inner(Some("123456".into()), Some(test_hash.into()))
            .await
            .unwrap();
        assert!(creds_status.api_credentials_configured);
        assert_eq!(
            creds_status.api_credentials_source,
            MtprotoApiCredentialsSource::CustomOverride
        );
        assert_eq!(
            creds_status.custom_api_id_override.as_deref(),
            Some("123456")
        );
        assert!(creds_status.has_custom_api_hash_override);

        let serialized_status = serde_json::to_string(&creds_status).unwrap();
        assert!(!serialized_status.contains(test_hash));

        // 1. Start QR login -> QrReady
        let qr = state.start_mtproto_qr_login_inner().await.unwrap();
        assert_eq!(qr.auth_step, MtprotoUiAuthStep::QrReady);
        assert!(qr
            .qr_login_url
            .as_deref()
            .is_some_and(|u| u.starts_with("tg://login?token=")));

        // Poll pending QR stays QrReady
        let still_qr = state
            .poll_mtproto_qr_login_inner(Some(false))
            .await
            .unwrap();
        assert_eq!(still_qr.auth_step, MtprotoUiAuthStep::QrReady);

        // 2. Fallback to Phone -> Code -> 2FA -> Connected
        state
            .simulated_mtproto_driver
            .as_ref()
            .expect("simulated driver in tests")
            .set_2fa_password(Some("vault-2fa-secret"))
            .await;

        let awaiting_code = state
            .start_mtproto_phone_login_inner("+15551230199".into())
            .await
            .unwrap();
        assert_eq!(awaiting_code.auth_step, MtprotoUiAuthStep::AwaitingCode);
        assert_eq!(
            awaiting_code.masked_phone_hint.as_deref(),
            Some("+1••••0199")
        );

        let awaiting_2fa = state
            .submit_mtproto_code_inner("12345".into())
            .await
            .unwrap();
        assert_eq!(awaiting_2fa.auth_step, MtprotoUiAuthStep::Awaiting2fa);

        let connected = state
            .submit_mtproto_2fa_inner("vault-2fa-secret".into())
            .await
            .unwrap();
        assert_eq!(connected.auth_step, MtprotoUiAuthStep::Connected);
        assert_eq!(connected.display_name.as_deref(), Some("Personal Owner"));
        assert_eq!(
            connected.session_vault_storage,
            MtprotoSessionVaultStorage::HostSecretVault
        );
        // Without a paired BotFather bot, hybrid_mode_active MUST remain false
        assert!(!connected.hybrid_mode_active);
        assert!(!connected.fast_path_unlocked);
        assert!(!connected.personal_watch_unlocked);

        // Verify vault actually holds session and snapshot stays BotFatherV1 until bot is paired
        assert!(state
            .grammers
            .session_store()
            .load_session()
            .await
            .unwrap()
            .is_some());
        let snap_unpaired = state.snapshot_inner().await;
        assert_eq!(
            snap_unpaired.bot_status.transport_kind,
            TelegramTransportKind::BotFatherV1
        );
        assert_eq!(
            snap_unpaired.mtproto.auth_step,
            MtprotoUiAuthStep::Connected
        );

        // Pairing BotFather activates Hybrid mode cleanly
        state.botfather.set_paired_owner(Some(888_001)).await;
        let snap = state.snapshot_inner().await;
        assert!(snap.mtproto.hybrid_mode_active);
        assert!(snap.mtproto.fast_path_unlocked);
        assert!(snap.mtproto.personal_watch_unlocked);
        assert_eq!(
            snap.bot_status.transport_kind,
            TelegramTransportKind::HybridBotFatherAndGrammers
        );
        assert_eq!(snap.mtproto.auth_step, MtprotoUiAuthStep::Connected);
        let snap_json = serde_json::to_string(&snap).unwrap();
        assert!(!snap_json.contains(test_hash));
        assert!(!snap_json.contains("auth_key_hex"));

        // 3. Log Out wipes vaulted session & returns to Disconnected + BotFatherV1
        let logged_out = state.logout_mtproto_inner().await.unwrap();
        assert_eq!(logged_out.auth_step, MtprotoUiAuthStep::Disconnected);
        assert_eq!(
            logged_out.session_vault_storage,
            MtprotoSessionVaultStorage::None
        );
        assert!(!logged_out.hybrid_mode_active);
        assert!(!logged_out.fast_path_unlocked);
        assert!(state
            .grammers
            .session_store()
            .load_session()
            .await
            .unwrap()
            .is_none());

        let snap_after = state.snapshot_inner().await;
        assert_eq!(
            snap_after.bot_status.transport_kind,
            TelegramTransportKind::BotFatherV1
        );

        // 4. Verify QR scan with 2FA -> Awaiting2fa, and direct QR without 2FA -> Connected
        let _ = state.start_mtproto_qr_login_inner().await.unwrap();
        let qr_2fa = state.poll_mtproto_qr_login_inner(Some(true)).await.unwrap();
        assert_eq!(qr_2fa.auth_step, MtprotoUiAuthStep::Awaiting2fa);

        state
            .simulated_mtproto_driver
            .as_ref()
            .expect("simulated driver in tests")
            .set_2fa_password(None)
            .await;
        let _ = state.start_mtproto_qr_login_inner().await.unwrap();
        let qr_done = state.poll_mtproto_qr_login_inner(Some(true)).await.unwrap();
        assert_eq!(qr_done.auth_step, MtprotoUiAuthStep::Connected);

        let events = state.emitter.take_recorded();
        assert!(events
            .iter()
            .any(|e| e.name == EVENT_TELEGRAM_MTPROTO_QR_UPDATED));
        assert!(events
            .iter()
            .any(|e| e.name == EVENT_TELEGRAM_MTPROTO_AUTH_STATE));

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn flood_wait_maps_status() {
        let (state, dir) = make_mtproto_test_backend().await;

        state
            .set_mtproto_api_override_inner(
                Some("654321".into()),
                Some("abcdef0123456789abcdef0123456789".into()),
            )
            .await
            .unwrap();

        // Inject FloodWait -> verify FloodWait UI status mapping
        state
            .simulated_mtproto_driver
            .as_ref()
            .expect("simulated driver in tests")
            .push_error(
                "auth.exportLoginToken",
                TelegramError::RateLimited {
                    retry_after_secs: 42,
                },
            )
            .await;

        let flood_err = state.start_mtproto_qr_login_inner().await.unwrap_err();
        assert!(flood_err.contains("42"));
        let st = state.get_mtproto_account_status_inner().await;
        assert_eq!(st.auth_step, MtprotoUiAuthStep::FloodWait);
        assert!(
            matches!(st.flood_wait_seconds_remaining, Some(40..=42)),
            "expected ~42s remaining, got {:?}",
            st.flood_wait_seconds_remaining
        );

        // Once flood_wait_until_unix expires (<= now), status clears FloodWait automatically
        {
            let mut rt = state.runtime.lock().await;
            rt.mtproto_meta.flood_wait_until_unix = Some(Utc::now().timestamp() - 1);
        }
        let cleared = state.get_mtproto_account_status_inner().await;
        assert_eq!(cleared.auth_step, MtprotoUiAuthStep::Disconnected);
        assert_eq!(cleared.flood_wait_seconds_remaining, None);
        assert_eq!(cleared.last_error, None);

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn phone_validation_error_clears_stale_qr_and_logout_always_resets() {
        let (state, dir) = make_mtproto_test_backend().await;

        state
            .set_mtproto_api_override_inner(
                Some("123456".into()),
                Some("0123456789abcdef0123456789abcdef".into()),
            )
            .await
            .unwrap();

        // Start QR login -> QrReady
        let qr = state.start_mtproto_qr_login_inner().await.unwrap();
        assert_eq!(qr.auth_step, MtprotoUiAuthStep::QrReady);

        // Switch to phone login with an invalid short phone -> must clear stale QrPending and record last_error
        let err = state
            .start_mtproto_phone_login_inner("123".into())
            .await
            .unwrap_err();
        assert!(err.to_ascii_lowercase().contains("phone"));
        let st = state.get_mtproto_account_status_inner().await;
        assert_eq!(st.auth_step, MtprotoUiAuthStep::Error);
        assert_eq!(st.qr_login_url, None);
        assert_eq!(st.last_error.as_deref(), Some(err.as_str()));

        // Valid phone login -> AwaitingCode -> mtproto_resend_code_inner succeeds
        let awaiting = state
            .start_mtproto_phone_login_inner("+15551230199".into())
            .await
            .unwrap();
        assert_eq!(awaiting.auth_step, MtprotoUiAuthStep::AwaitingCode);
        let resent = state.mtproto_resend_code_inner().await.unwrap();
        assert_eq!(resent.auth_step, MtprotoUiAuthStep::AwaitingCode);
        assert_eq!(resent.masked_phone_hint.as_deref(), Some("+1••••0199"));

        // Inject FloodWait + last_error and verify logout_mtproto_inner ALWAYS resets to clean Disconnected
        {
            let mut rt = state.runtime.lock().await;
            rt.mtproto_meta.flood_wait_until_unix = Some(Utc::now().timestamp() + 120);
            rt.mtproto_meta.last_error = Some("rate limited (retry after 120s)".into());
        }
        let reset = state.logout_mtproto_inner().await.unwrap();
        assert_eq!(reset.auth_step, MtprotoUiAuthStep::Disconnected);
        assert_eq!(reset.flood_wait_seconds_remaining, None);
        assert_eq!(reset.last_error, None);
        assert_eq!(reset.qr_login_url, None);
        assert_eq!(reset.masked_phone_hint, None);
        assert_eq!(reset.two_factor_hint, None);

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn telegram_policy_updates_sync_into_grammers_transport() {
        use dictator_liberated_core::config::RuleDecision;

        use crate::commands::TelegramPermissionsUpdate;

        let (state, dir) = make_mtproto_test_backend().await;

        state
            .set_mtproto_api_override_inner(
                Some("123456".into()),
                Some("0123456789abcdef0123456789abcdef".into()),
            )
            .await
            .unwrap();
        let _ = state.start_mtproto_qr_login_inner().await.unwrap();
        let connected = state.poll_mtproto_qr_login_inner(Some(true)).await.unwrap();
        assert_eq!(connected.auth_step, MtprotoUiAuthStep::Connected);

        // Before blocking, dialog 20_001 is visible (777_000 and secret 9_990_001 are already excluded)
        let dialogs_before = state.grammers.list_dialogs_filtered(true).await.unwrap();
        assert!(dialogs_before.iter().any(|d| d.chat_id == 20_001));
        assert!(!dialogs_before.iter().any(|d| d.chat_id == 777_000));

        // 1. Update policy: block chat 20_001, enable full_access, set max_messages_per_read=12, deny saved_messages
        state
            .update_telegram_permissions_inner(TelegramPermissionsUpdate {
                enabled: Some(true),
                full_access: Some(true),
                per_action_rules: None,
                saved_messages_rule: Some(RuleDecision::Deny),
                add_blocked_chat: Some("20001".into()),
                remove_blocked_chat: None,
                max_messages_per_read: Some(12),
                forget_always_allow_action: None,
                forget_always_allow_chat_id: None,
                auto_responder: None,
            })
            .await
            .unwrap();

        // Sync must filter 20_001 from Grammers dialogs & block reads
        let dialogs_after = state.grammers.list_dialogs_filtered(false).await.unwrap();
        assert!(!dialogs_after.iter().any(|d| d.chat_id == 20_001));
        assert!(state
            .grammers
            .read_messages_fenced(20_001, Some(5), None)
            .await
            .is_err());

        // Saved messages rule synced as Deny
        assert!(state
            .grammers
            .read_saved_messages(Some(5), false)
            .await
            .is_err());

        // Full Access synced: non-high-risk send_personal_message executes without prompt
        assert!(state
            .grammers
            .send_personal_message(20_002, "hello", None, false)
            .await
            .is_ok());

        // 2. Disabling policy via update_telegram_permissions_inner disables Grammers too
        state
            .update_telegram_permissions_inner(TelegramPermissionsUpdate {
                enabled: Some(false),
                full_access: None,
                per_action_rules: None,
                saved_messages_rule: None,
                add_blocked_chat: None,
                remove_blocked_chat: None,
                max_messages_per_read: None,
                forget_always_allow_action: None,
                forget_always_allow_chat_id: None,
                auto_responder: None,
            })
            .await
            .unwrap();
        assert!(state.grammers.list_dialogs_filtered(true).await.is_err());

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn simulate_complete_is_rejected_without_simulated_driver() {
        let dir = std::env::temp_dir().join(format!("dictator-liberated-mtproto-live-{}", Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let platform: Arc<dyn PlatformServices> = Arc::new(MockPlatformBundle::new());
        let roots = StorageRoots::resolve(&dir, None);
        let state = Arc::new(
            AppBackendState::initialize_live(platform, roots, EventEmitter::with_recording()).await,
        );

        let err = state
            .poll_mtproto_qr_login_inner(Some(true))
            .await
            .unwrap_err();
        assert!(
            err.contains("disabled in production"),
            "unexpected error: {err}"
        );

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn first_run_qr_login_allowed_and_disabled_policy_emits_error_status() {
        use crate::commands::TelegramPermissionsUpdate;
        use crate::events::EVENT_SNAPSHOT_UPDATED;

        let (state, dir) = make_mtproto_test_backend().await;
        state
            .set_mtproto_api_override_inner(
                Some("123456".into()),
                Some("0123456789abcdef0123456789abcdef".into()),
            )
            .await
            .unwrap();

        // First-run default config allows initiating QR login without toggling extra flags
        let qr = state.start_mtproto_qr_login_inner().await.unwrap();
        assert_eq!(qr.auth_step, MtprotoUiAuthStep::QrReady);
        let _ = state.logout_mtproto_inner().await.unwrap();

        // When policy disables Telegram integration, auth error is surfaced to UI via last_error + events
        state
            .update_telegram_permissions_inner(TelegramPermissionsUpdate {
                enabled: Some(false),
                full_access: None,
                per_action_rules: None,
                saved_messages_rule: None,
                add_blocked_chat: None,
                remove_blocked_chat: None,
                max_messages_per_read: None,
                forget_always_allow_action: None,
                forget_always_allow_chat_id: None,
                auto_responder: None,
            })
            .await
            .unwrap();
        let _ = state.emitter.take_recorded();

        let err = state.start_mtproto_qr_login_inner().await.unwrap_err();
        assert!(err.contains("disabled in policy"));

        let st = state.get_mtproto_account_status_inner().await;
        assert_eq!(st.auth_step, MtprotoUiAuthStep::Error);
        assert_eq!(st.last_error.as_deref(), Some(err.as_str()));

        let events = state.emitter.take_recorded();
        assert!(events
            .iter()
            .any(|e| e.name == EVENT_TELEGRAM_MTPROTO_AUTH_STATE));
        assert!(events.iter().any(|e| e.name == EVENT_SNAPSHOT_UPDATED));

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn set_mtproto_ai_tools_enabled_toggles_catalog_without_dropping_session() {
        use crate::events::EVENT_SNAPSHOT_UPDATED;

        let (state, dir) = make_mtproto_test_backend().await;
        state
            .set_mtproto_api_override_inner(
                Some("123456".into()),
                Some("0123456789abcdef0123456789abcdef".into()),
            )
            .await
            .unwrap();
        state.start_mtproto_qr_login_inner().await.unwrap();
        let connected = state.poll_mtproto_qr_login_inner(Some(true)).await.unwrap();
        assert_eq!(connected.auth_step, MtprotoUiAuthStep::Connected);
        assert!(connected.ai_tools_enabled);

        let tool_name = |v: &serde_json::Value| {
            v.get("name")
                .and_then(|n| n.as_str())
                .unwrap_or_default()
                .to_string()
        };

        let initial_tools = state.host_proxy.mcp_tools().await;
        assert!(initial_tools.iter().any(|t| tool_name(t) == "telegram_list_dialogs"));
        assert!(initial_tools.iter().any(|t| tool_name(t) == "web_search"));
        assert!(initial_tools.iter().any(|t| tool_name(t) == "web_fetch"));

        let _ = state.emitter.take_recorded();
        let disabled = state.set_mtproto_ai_tools_enabled_inner(false).await.unwrap();
        assert!(!disabled.ai_tools_enabled);
        assert_eq!(disabled.auth_step, MtprotoUiAuthStep::Connected);

        let disabled_tools = state.host_proxy.mcp_tools().await;
        assert!(!disabled_tools.iter().any(|t| tool_name(t).starts_with("telegram_")));
        assert!(disabled_tools.iter().any(|t| tool_name(t) == "web_search"));
        assert!(disabled_tools.iter().any(|t| tool_name(t) == "web_fetch"));

        let events = state.emitter.take_recorded();
        assert!(events
            .iter()
            .any(|e| e.name == EVENT_TELEGRAM_MTPROTO_AUTH_STATE));
        assert!(events.iter().any(|e| e.name == EVENT_SNAPSHOT_UPDATED));

        let reenabled = state.set_mtproto_ai_tools_enabled_inner(true).await.unwrap();
        assert!(reenabled.ai_tools_enabled);
        assert_eq!(reenabled.auth_step, MtprotoUiAuthStep::Connected);
        let reenabled_tools = state.host_proxy.mcp_tools().await;
        assert!(reenabled_tools.iter().any(|t| tool_name(t) == "telegram_list_dialogs"));

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn active_qr_flow_bumps_generation_and_survives_background_restore() {
        let (state, dir) = make_mtproto_test_backend().await;
        state
            .set_mtproto_api_override_inner(
                Some("123456".into()),
                Some("0123456789abcdef0123456789abcdef".into()),
            )
            .await
            .unwrap();

        let gen0 = state.runtime.lock().await.mtproto_meta.qr_flow_generation;
        let qr = state.start_mtproto_qr_login_inner().await.unwrap();
        assert_eq!(qr.auth_step, MtprotoUiAuthStep::QrReady);
        let gen1 = state.runtime.lock().await.mtproto_meta.qr_flow_generation;
        assert_eq!(gen1, gen0.wrapping_add(1));

        // Background restore_vaulted_session must not wipe or reset the active QR flow.
        assert!(state.grammers.restore_vaulted_session().await.unwrap().is_none());
        let st = state.get_mtproto_account_status_inner().await;
        assert_eq!(st.auth_step, MtprotoUiAuthStep::QrReady);
        assert_eq!(st.last_error, None);

        // Explicit logout bumps generation monotonically instead of resetting it to 0.
        let logged_out = state.logout_mtproto_inner().await.unwrap();
        assert_eq!(logged_out.auth_step, MtprotoUiAuthStep::Disconnected);
        let gen2 = state.runtime.lock().await.mtproto_meta.qr_flow_generation;
        assert_eq!(gen2, gen1.wrapping_add(1));

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn mtproto_ui_auth_step_serializes_exact_frontend_kebab_strings() {
        let cases = [
            (MtprotoUiAuthStep::Disconnected, "\"disconnected\""),
            (MtprotoUiAuthStep::QrReady, "\"qr-ready\""),
            (MtprotoUiAuthStep::AwaitingPhone, "\"awaiting-phone\""),
            (MtprotoUiAuthStep::AwaitingCode, "\"awaiting-code\""),
            (MtprotoUiAuthStep::Awaiting2fa, "\"awaiting-2fa\""),
            (MtprotoUiAuthStep::Connected, "\"connected\""),
            (MtprotoUiAuthStep::FloodWait, "\"flood-wait\""),
            (MtprotoUiAuthStep::Error, "\"error\""),
        ];
        for (variant, expected_json) in cases {
            assert_eq!(
                serde_json::to_string(&variant).unwrap(),
                expected_json,
                "MtprotoUiAuthStep::{variant:?} must serialize to {expected_json}"
            );
            let roundtrip: MtprotoUiAuthStep = serde_json::from_str(expected_json).unwrap();
            assert_eq!(roundtrip, variant);
        }
        // Legacy alias without hyphen still deserializes cleanly.
        let legacy: MtprotoUiAuthStep = serde_json::from_str("\"awaiting2fa\"").unwrap();
        assert_eq!(legacy, MtprotoUiAuthStep::Awaiting2fa);
    }
}

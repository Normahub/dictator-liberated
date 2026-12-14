use std::net::IpAddr;
use std::sync::Arc;

use chrono::{DateTime, Utc};
use dictator_liberated_platform_common::{
    HostScriptKind, HostScriptOutput, HostScriptRequest, HostScriptsAndLocalMedia,
};
use serde::{Deserialize, Serialize};
use url::Url;

use crate::config::{HarnessConfig, HostScriptsPolicy, RuleDecision};
use crate::error::{CoreError, CoreResult};
use crate::permissions_v2::SingleWinnerLock;
use crate::ssrf::SsrfGuard;

pub const HOST_SCRIPT_TIMEOUT_SECS: u64 = 60;
pub const MAX_SCRIPT_TEXT_CHARS: usize = 2_000;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HostScriptInvocation {
    pub kind: HostScriptKind,
    pub params: serde_json::Value,
    pub headless_cli_mode: bool,
    pub pre_confirmed_token: Option<String>,
}

/// Validates, governs, and dispatches the 5 fixed host desktop scripts (Ch 11.7 & 7.4.2).
pub struct HostScriptBroker {
    backend: Arc<dyn HostScriptsAndLocalMedia>,
    confirmation_lock: Option<Arc<SingleWinnerLock>>,
    host_ips: Vec<IpAddr>,
}

impl HostScriptBroker {
    #[must_use]
    pub fn new(
        backend: Arc<dyn HostScriptsAndLocalMedia>,
        confirmation_lock: Option<Arc<SingleWinnerLock>>,
        host_ips: Vec<IpAddr>,
    ) -> Self {
        Self {
            backend,
            confirmation_lock,
            host_ips,
        }
    }

    pub async fn execute(
        &self,
        req: HostScriptInvocation,
        config: &HarnessConfig,
        policy: &HostScriptsPolicy,
        now: DateTime<Utc>,
    ) -> CoreResult<HostScriptOutput> {
        let _ = config;
        if !policy.enabled {
            return Err(CoreError::Security(
                "host desktop scripts are globally disabled in policy".into(),
            ));
        }

        let decision = policy.rule_for(req.kind);
        match decision {
            RuleDecision::Deny => {
                return Err(CoreError::Security(format!(
                    "host script {:?} is denied by policy",
                    req.kind
                )));
            }
            RuleDecision::Confirm => {
                if req.headless_cli_mode {
                    return Err(CoreError::Security(format!(
                        "host script {:?} requires interactive confirmation (declined in headless CLI mode)",
                        req.kind
                    )));
                }
                let lock = self.confirmation_lock.as_ref().ok_or_else(|| {
                    CoreError::Security(format!(
                        "host script {:?} requires interactive confirmation",
                        req.kind
                    ))
                })?;
                let token = req.pre_confirmed_token.as_deref().ok_or_else(|| {
                    CoreError::Security(format!(
                        "host script {:?} requires confirmation token",
                        req.kind
                    ))
                })?;
                lock.verify_approved(token, host_script_action_name(req.kind), now)
                    .await?;
            }
            RuleDecision::Allow => {}
        }

        validate_script_params(req.kind, &req.params, &self.host_ips)?;

        let out = self
            .backend
            .execute_host_script(
                HostScriptRequest {
                    kind: req.kind,
                    params: req.params,
                },
                HOST_SCRIPT_TIMEOUT_SECS,
            )
            .await?;
        Ok(out)
    }
}

pub fn validate_script_params(
    kind: HostScriptKind,
    params: &serde_json::Value,
    host_ips: &[IpAddr],
) -> CoreResult<()> {
    match kind {
        HostScriptKind::ShowNotification => {
            let title = params
                .get("title")
                .and_then(|v| v.as_str())
                .ok_or_else(|| {
                    CoreError::InvalidInput("show_notification requires title".into())
                })?;
            if title.trim().is_empty() || title.chars().count() > 256 || title.contains('\0') {
                return Err(CoreError::InvalidInput(
                    "invalid show_notification title".into(),
                ));
            }
            if let Some(body) = params.get("body").and_then(|v| v.as_str()) {
                if body.chars().count() > MAX_SCRIPT_TEXT_CHARS || body.contains('\0') {
                    return Err(CoreError::InvalidInput(
                        "invalid show_notification body".into(),
                    ));
                }
            }
            Ok(())
        }
        HostScriptKind::SetVolume => {
            let level = params
                .get("level")
                .and_then(|v| v.as_i64())
                .ok_or_else(|| {
                    CoreError::InvalidInput("set_volume requires integer level 0..=100".into())
                })?;
            if !(0..=100).contains(&level) {
                return Err(CoreError::InvalidInput(format!(
                    "set_volume level {level} out of range 0..=100"
                )));
            }
            Ok(())
        }
        HostScriptKind::CreateNote => {
            let title = params
                .get("title")
                .and_then(|v| v.as_str())
                .ok_or_else(|| CoreError::InvalidInput("create_note requires title".into()))?;
            if title.trim().is_empty() || title.chars().count() > 256 {
                return Err(CoreError::InvalidInput("invalid create_note title".into()));
            }
            Ok(())
        }
        HostScriptKind::TodaysEvents => {
            if let Some(limit) = params.get("limit").and_then(|v| v.as_i64()) {
                if !(1..=200).contains(&limit) {
                    return Err(CoreError::InvalidInput(
                        "todays_events limit must be 1..=200".into(),
                    ));
                }
            }
            Ok(())
        }
        HostScriptKind::OpenHttpsLink => {
            let raw = params
                .get("url")
                .and_then(|v| v.as_str())
                .ok_or_else(|| CoreError::InvalidInput("open_https_link requires url".into()))?;
            let parsed = SsrfGuard::validate_url_stage1(raw, host_ips)?;
            if parsed.scheme() != "https" {
                return Err(CoreError::Security(format!(
                    "open_https_link allows only https:// URLs, got '{}'",
                    parsed.scheme()
                )));
            }
            let _: Url = parsed;
            Ok(())
        }
    }
}

fn host_script_action_name(kind: HostScriptKind) -> &'static str {
    match kind {
        HostScriptKind::ShowNotification => "show_notification",
        HostScriptKind::SetVolume => "set_volume",
        HostScriptKind::CreateNote => "create_note",
        HostScriptKind::TodaysEvents => "todays_events",
        HostScriptKind::OpenHttpsLink => "open_https_link",
    }
}

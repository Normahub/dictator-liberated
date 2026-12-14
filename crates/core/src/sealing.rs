use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;
use std::sync::Arc;

use base64::engine::general_purpose::STANDARD as B64;
use base64::Engine;
use chrono::{DateTime, Utc};
use hmac::{Hmac, Mac};
use dictator_liberated_platform_common::{PlatformError, SecretVault};
use serde::{Deserialize, Serialize};
use sha2::Sha256;
use subtle::ConstantTimeEq;
use zeroize::Zeroizing;

use crate::config::{
    canonical_sorted_json, policy_fingerprint_8bytes, AlwaysAllowRule, HarnessConfig,
    HostScriptsPolicy, RuleDecision, StorageRoots, TelegramPolicy,
};
use crate::error::{CoreError, CoreResult};
use crate::incidents::IncidentTracker;
use crate::persistence::PersistenceManager;

pub const PAIRING_DOMAIN_LABEL: &str = "dictator-liberated.pairing.v1";
const PAIRING_SECRET_SLOT_KEY: &str = "pairing.secret";
const POLICY_SEAL_SLOT_KEY: &str = "policy.seal";
const PAIRING_DECLINE_SLOT_KEY: &str = "pairing.decline";
const MAX_VAULT_SLOTS: u8 = 8;

type HmacSha256 = Hmac<Sha256>;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum PairingState {
    Paired,
    Unverified,
    Unpaired,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PairingResolution {
    pub state: PairingState,
    pub needs_re_pairing: bool,
    pub reason: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct PairingDeclineMetadata {
    pub count: u32,
    pub last_declined_at: Option<DateTime<Utc>>,
}

impl PairingDeclineMetadata {
    /// Progressive cooldown in seconds (`0`, `30`, `60`, `120`, `300`, `600`).
    #[must_use]
    pub fn cooldown_secs(&self) -> u64 {
        match self.count {
            0 => 0,
            1 => 30,
            2 => 60,
            3 => 120,
            4 => 300,
            _ => 600,
        }
    }
}

/// Security-critical configuration guards sealed alongside Telegram & Host Script policies.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ConfigSecurityGuards {
    pub vm_internet: bool,
    pub vm_auto_approve: bool,
    pub daily_request_limit: u32,
    pub provider_configured: bool,
}

impl ConfigSecurityGuards {
    #[must_use]
    pub fn from_config(cfg: &HarnessConfig) -> Self {
        Self {
            vm_internet: cfg.vm_internet,
            vm_auto_approve: cfg.vm_auto_approve,
            daily_request_limit: cfg.daily_request_limit,
            provider_configured: cfg.provider_configured,
        }
    }

    pub fn apply_to_config(&self, cfg: &mut HarnessConfig) {
        cfg.vm_internet = self.vm_internet;
        cfg.vm_auto_approve = self.vm_auto_approve;
        cfg.daily_request_limit = self.daily_request_limit;
        cfg.provider_configured = self.provider_configured;
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SealedPolicySnapshot {
    pub telegram: TelegramPolicy,
    pub host_scripts: HostScriptsPolicy,
    pub guards: ConfigSecurityGuards,
}

impl SealedPolicySnapshot {
    #[must_use]
    pub fn from_states(
        config: &HarnessConfig,
        telegram: &TelegramPolicy,
        host_scripts: &HostScriptsPolicy,
    ) -> Self {
        Self {
            telegram: telegram.clone(),
            host_scripts: host_scripts.clone(),
            guards: ConfigSecurityGuards::from_config(config),
        }
    }

    /// Strictest safe baseline enforced on seal loss or unrecoverable tampering (Section 4.5.2).
    #[must_use]
    pub fn strictest_baseline(current: &Self) -> Self {
        let mut tg = current.telegram.clone();
        tg.full_access = false;
        tg.always_allow_rules.clear();
        tg.saved_messages_rule = tg.saved_messages_rule.min(RuleDecision::Confirm);
        for rule in tg.per_action_rules.values_mut() {
            *rule = (*rule).min(RuleDecision::Confirm);
        }
        tg.auto_responder.enabled = false;

        let mut hs = current.host_scripts.clone();
        for rule in hs.rules.values_mut() {
            *rule = (*rule).min(RuleDecision::Confirm);
        }

        let guards = ConfigSecurityGuards {
            vm_internet: false,
            vm_auto_approve: false,
            daily_request_limit: match current.guards.daily_request_limit {
                0 => 100,
                n => n.min(100),
            },
            provider_configured: current.guards.provider_configured,
        };

        Self {
            telegram: tg,
            host_scripts: hs,
            guards,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum MeetClassification {
    Unchanged,
    TightenedOnly,
    LoosenedTamper { changed_fields: Vec<String> },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MeetOutcome {
    pub result: SealedPolicySnapshot,
    pub classification: MeetClassification,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TamperResetAudit {
    pub timestamp: DateTime<Utc>,
    pub reason: String,
    pub changed_fields: Vec<String>,
    pub rejected_files: Vec<PathBuf>,
    pub prior_fingerprint: String,
    pub enforced_fingerprint: String,
    pub backup_for_restore: Option<SealedPolicySnapshot>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PolicyLoadOutcome {
    pub enforced: SealedPolicySnapshot,
    pub vault_locked: bool,
    pub tightened_and_resealed: bool,
    pub tamper_audit: Option<TamperResetAudit>,
}

/// Computes the lattice meet between `disk` and `sealed` policy snapshots.
#[must_use]
pub fn meet_policies(disk: &SealedPolicySnapshot, sealed: &SealedPolicySnapshot) -> MeetOutcome {
    let mut loosened_fields = Vec::new();
    let mut tightened = false;

    // --- Telegram domain ---
    let tg_enabled = disk.telegram.enabled && sealed.telegram.enabled;
    if disk.telegram.enabled && !sealed.telegram.enabled {
        loosened_fields.push("telegram.enabled".into());
    } else if !disk.telegram.enabled && sealed.telegram.enabled {
        tightened = true;
    }

    let tg_full_access = disk.telegram.full_access && sealed.telegram.full_access;
    if disk.telegram.full_access && !sealed.telegram.full_access {
        loosened_fields.push("telegram.full_access".into());
    } else if !disk.telegram.full_access && sealed.telegram.full_access {
        tightened = true;
    }

    let saved_messages_rule = disk
        .telegram
        .saved_messages_rule
        .min(sealed.telegram.saved_messages_rule);
    if disk.telegram.saved_messages_rule > sealed.telegram.saved_messages_rule {
        loosened_fields.push("telegram.saved_messages_rule".into());
    } else if disk.telegram.saved_messages_rule < sealed.telegram.saved_messages_rule {
        tightened = true;
    }

    let max_messages_per_read = disk
        .telegram
        .max_messages_per_read
        .min(sealed.telegram.max_messages_per_read);
    if disk.telegram.max_messages_per_read > sealed.telegram.max_messages_per_read {
        loosened_fields.push("telegram.max_messages_per_read".into());
    } else if disk.telegram.max_messages_per_read < sealed.telegram.max_messages_per_read {
        tightened = true;
    }

    let mut per_action_rules = BTreeMap::new();
    let all_actions: BTreeSet<&String> = disk
        .telegram
        .per_action_rules
        .keys()
        .chain(sealed.telegram.per_action_rules.keys())
        .collect();
    for action in all_actions {
        let d = disk
            .telegram
            .per_action_rules
            .get(action)
            .copied()
            .unwrap_or(RuleDecision::Confirm);
        let s = sealed
            .telegram
            .per_action_rules
            .get(action)
            .copied()
            .unwrap_or(RuleDecision::Confirm);
        if d > s {
            loosened_fields.push(format!("telegram.per_action_rules.{action}"));
        } else if d < s {
            tightened = true;
        }
        per_action_rules.insert(action.clone(), d.min(s));
    }

    // Blocked chats: case-insensitive union (removing a blocked chat from disk is loosening)
    let disk_blocked: BTreeMap<String, String> = disk
        .telegram
        .blocked_chats
        .iter()
        .map(|c| (c.trim().to_ascii_lowercase(), c.trim().to_string()))
        .collect();
    let sealed_blocked: BTreeMap<String, String> = sealed
        .telegram
        .blocked_chats
        .iter()
        .map(|c| (c.trim().to_ascii_lowercase(), c.trim().to_string()))
        .collect();
    for k in sealed_blocked.keys() {
        if !disk_blocked.contains_key(k) {
            loosened_fields.push(format!("telegram.blocked_chats.removed:{k}"));
        }
    }
    for k in disk_blocked.keys() {
        if !sealed_blocked.contains_key(k) {
            tightened = true;
        }
    }
    let mut union_blocked: BTreeMap<String, String> = sealed_blocked;
    for (k, v) in disk_blocked {
        union_blocked.entry(k).or_insert(v);
    }
    let blocked_chats: Vec<String> = union_blocked.into_values().collect();

    // Always-allow rules: intersection by (action, chat_id) scope
    let sealed_scopes: BTreeSet<(&str, Option<&str>)> = sealed
        .telegram
        .always_allow_rules
        .iter()
        .map(|r| (r.action.as_str(), r.chat_id.as_deref()))
        .collect();
    let disk_scopes: BTreeSet<(&str, Option<&str>)> = disk
        .telegram
        .always_allow_rules
        .iter()
        .map(|r| (r.action.as_str(), r.chat_id.as_deref()))
        .collect();
    for (action, chat) in &disk_scopes {
        if !sealed_scopes.contains(&(*action, *chat)) {
            loosened_fields.push(format!("telegram.always_allow_rules.added:{action}"));
        }
    }
    for (action, chat) in &sealed_scopes {
        if !disk_scopes.contains(&(*action, *chat)) {
            tightened = true;
        }
    }
    let always_allow_rules: Vec<AlwaysAllowRule> = sealed
        .telegram
        .always_allow_rules
        .iter()
        .filter(|r| disk_scopes.contains(&(r.action.as_str(), r.chat_id.as_deref())))
        .cloned()
        .collect();

    // --- Host Scripts domain ---
    let hs_enabled = disk.host_scripts.enabled && sealed.host_scripts.enabled;
    if disk.host_scripts.enabled && !sealed.host_scripts.enabled {
        loosened_fields.push("host_scripts.enabled".into());
    } else if !disk.host_scripts.enabled && sealed.host_scripts.enabled {
        tightened = true;
    }

    let mut hs_rules = BTreeMap::new();
    let all_scripts: BTreeSet<&String> = disk
        .host_scripts
        .rules
        .keys()
        .chain(sealed.host_scripts.rules.keys())
        .collect();
    for script in all_scripts {
        let d = disk
            .host_scripts
            .rules
            .get(script)
            .copied()
            .unwrap_or(RuleDecision::Confirm);
        let s = sealed
            .host_scripts
            .rules
            .get(script)
            .copied()
            .unwrap_or(RuleDecision::Confirm);
        if d > s {
            loosened_fields.push(format!("host_scripts.rules.{script}"));
        } else if d < s {
            tightened = true;
        }
        hs_rules.insert(script.clone(), d.min(s));
    }

    // --- Config guards domain ---
    let vm_internet = disk.guards.vm_internet && sealed.guards.vm_internet;
    if disk.guards.vm_internet && !sealed.guards.vm_internet {
        loosened_fields.push("guards.vm_internet".into());
    } else if !disk.guards.vm_internet && sealed.guards.vm_internet {
        tightened = true;
    }

    let vm_auto_approve = disk.guards.vm_auto_approve && sealed.guards.vm_auto_approve;
    if disk.guards.vm_auto_approve && !sealed.guards.vm_auto_approve {
        loosened_fields.push("guards.vm_auto_approve".into());
    } else if !disk.guards.vm_auto_approve && sealed.guards.vm_auto_approve {
        tightened = true;
    }

    let provider_configured = disk.guards.provider_configured || sealed.guards.provider_configured;
    if !disk.guards.provider_configured && sealed.guards.provider_configured {
        loosened_fields.push("guards.provider_configured".into());
    } else if disk.guards.provider_configured && !sealed.guards.provider_configured {
        tightened = true;
    }

    // Daily request limit: 0 is looser than any positive integer
    let daily_request_limit = meet_daily_limit(
        disk.guards.daily_request_limit,
        sealed.guards.daily_request_limit,
    );
    if is_limit_looser(
        disk.guards.daily_request_limit,
        sealed.guards.daily_request_limit,
    ) {
        loosened_fields.push("guards.daily_request_limit".into());
    } else if is_limit_looser(
        sealed.guards.daily_request_limit,
        disk.guards.daily_request_limit,
    ) {
        tightened = true;
    }

    // --- Telegram Auto-Responder domain ---
    let ar_enabled = disk.telegram.auto_responder.enabled && sealed.telegram.auto_responder.enabled;
    if disk.telegram.auto_responder.enabled && !sealed.telegram.auto_responder.enabled {
        loosened_fields.push("telegram.auto_responder.enabled".into());
    } else if !disk.telegram.auto_responder.enabled && sealed.telegram.auto_responder.enabled {
        tightened = true;
    }

    for dc in &disk.telegram.auto_responder.contacts {
        if !sealed
            .telegram
            .auto_responder
            .contacts
            .iter()
            .any(|sc| sc.user_id == dc.user_id)
        {
            loosened_fields.push(format!("telegram.auto_responder.contacts.{}", dc.user_id));
        }
    }

    let mut ar_contacts = Vec::new();
    for sc in &sealed.telegram.auto_responder.contacts {
        let Some(dc) = disk
            .telegram
            .auto_responder
            .contacts
            .iter()
            .find(|c| c.user_id == sc.user_id)
        else {
            tightened = true;
            continue;
        };

        let contact_enabled = dc.enabled && sc.enabled;
        if dc.enabled && !sc.enabled {
            loosened_fields.push(format!(
                "telegram.auto_responder.contacts.{}.enabled",
                sc.user_id
            ));
        } else if !dc.enabled && sc.enabled {
            tightened = true;
        }

        let mut meet_perm = |disk_val: bool, sealed_val: bool, field_name: &str| -> bool {
            if disk_val && !sealed_val {
                loosened_fields.push(format!(
                    "telegram.auto_responder.contacts.{}.permissions.{field_name}",
                    sc.user_id
                ));
            } else if !disk_val && sealed_val {
                tightened = true;
            }
            disk_val && sealed_val
        };

        let dp = &dc.permissions;
        let sp = &sc.permissions;
        let met_perms = crate::config::AutoResponderPermissions {
            allow_reply: meet_perm(dp.allow_reply, sp.allow_reply, "allow_reply"),
            allow_send_files: meet_perm(dp.allow_send_files, sp.allow_send_files, "allow_send_files"),
            allow_create_notes: meet_perm(
                dp.allow_create_notes,
                sp.allow_create_notes,
                "allow_create_notes",
            ),
            allow_read_this_chat: meet_perm(
                dp.allow_read_this_chat,
                sp.allow_read_this_chat,
                "allow_read_this_chat",
            ),
            allow_web_search: meet_perm(dp.allow_web_search, sp.allow_web_search, "allow_web_search"),
            allow_code_execution: meet_perm(
                dp.allow_code_execution,
                sp.allow_code_execution,
                "allow_code_execution",
            ),
            allow_browser: meet_perm(dp.allow_browser, sp.allow_browser, "allow_browser"),
            allow_media_tools: meet_perm(
                dp.allow_media_tools,
                sp.allow_media_tools,
                "allow_media_tools",
            ),
            allow_host_notifications: meet_perm(
                dp.allow_host_notifications,
                sp.allow_host_notifications,
                "allow_host_notifications",
            ),
            allow_read_calendar: meet_perm(
                dp.allow_read_calendar,
                sp.allow_read_calendar,
                "allow_read_calendar",
            ),
            allow_memory_read: meet_perm(
                dp.allow_memory_read,
                sp.allow_memory_read,
                "allow_memory_read",
            ),
        };

        ar_contacts.push(crate::config::AutoResponderContactRule {
            user_id: sc.user_id,
            display_name: sc.display_name.clone(),
            username: sc.username.clone(),
            avatar_data_url: sc.avatar_data_url.clone(),
            enabled: contact_enabled,
            permissions: met_perms,
            custom_instructions: sc.custom_instructions.clone(),
        });
    }

    let classification = if !loosened_fields.is_empty() {
        MeetClassification::LoosenedTamper {
            changed_fields: loosened_fields,
        }
    } else if tightened {
        MeetClassification::TightenedOnly
    } else {
        MeetClassification::Unchanged
    };

    MeetOutcome {
        result: SealedPolicySnapshot {
            telegram: TelegramPolicy {
                version: disk.telegram.version.max(sealed.telegram.version),
                enabled: tg_enabled,
                full_access: tg_full_access,
                per_action_rules,
                saved_messages_rule,
                blocked_chats,
                max_messages_per_read,
                always_allow_rules,
                auto_responder: crate::config::TelegramAutoResponderPolicy {
                    enabled: ar_enabled,
                    contacts: ar_contacts,
                },
            },
            host_scripts: HostScriptsPolicy {
                enabled: hs_enabled,
                rules: hs_rules,
            },
            guards: ConfigSecurityGuards {
                vm_internet,
                vm_auto_approve,
                daily_request_limit,
                provider_configured,
            },
        },
        classification,
    }
}

#[must_use]
fn meet_daily_limit(a: u32, b: u32) -> u32 {
    match (a, b) {
        (0, x) | (x, 0) => x,
        (x, y) => x.min(y),
    }
}

#[must_use]
fn is_limit_looser(candidate: u32, baseline: u32) -> bool {
    match (candidate, baseline) {
        (0, b) if b > 0 => true,
        (c, b) if c > 0 && b > 0 => c > b,
        _ => false,
    }
}

/// Cryptographic pairing seal and meet-semilattice policy sealing service.
pub struct VaultSealService {
    vault: Arc<dyn SecretVault>,
    persistence: Arc<PersistenceManager>,
}

impl VaultSealService {
    #[must_use]
    pub fn new(vault: Arc<dyn SecretVault>, persistence: Arc<PersistenceManager>) -> Self {
        Self { vault, persistence }
    }

    pub fn generate_pairing_secret() -> CoreResult<Zeroizing<[u8; 32]>> {
        let mut buf = Zeroizing::new([0_u8; 32]);
        getrandom::getrandom(&mut *buf)
            .map_err(|e| CoreError::Security(format!("CSPRNG failed: {e}")))?;
        Ok(buf)
    }

    #[must_use]
    pub fn compute_pairing_hmac(secret: &[u8; 32]) -> String {
        let mut mac =
            <HmacSha256 as Mac>::new_from_slice(secret).expect("HMAC-SHA256 accepts 32-byte key");
        mac.update(PAIRING_DOMAIN_LABEL.as_bytes());
        let tag = mac.finalize().into_bytes();
        B64.encode(tag)
    }

    #[must_use]
    pub fn verify_pairing_hmac(secret: &[u8; 32], seal_b64: &str) -> bool {
        let Ok(decoded) = B64.decode(seal_b64.trim()) else {
            return false;
        };
        let mut mac =
            <HmacSha256 as Mac>::new_from_slice(secret).expect("HMAC-SHA256 accepts 32-byte key");
        mac.update(PAIRING_DOMAIN_LABEL.as_bytes());
        let expected = mac.finalize().into_bytes();
        decoded.len() == expected.len() && bool::from(decoded.as_slice().ct_eq(&expected))
    }

    pub async fn resolve_pairing_state(
        &self,
        vault_service: &str,
        config: &HarnessConfig,
    ) -> CoreResult<PairingResolution> {
        if !config.paired {
            return Ok(PairingResolution {
                state: PairingState::Unpaired,
                needs_re_pairing: false,
                reason: None,
            });
        }

        // Legacy migration: bare paired=true without cryptographic seal cannot be trusted
        if config.pairing_seal.trim().is_empty() {
            return match self.vault.probe_unlocked_non_interactive().await {
                Err(PlatformError::VaultLocked) => Ok(PairingResolution {
                    state: PairingState::Unverified,
                    needs_re_pairing: true,
                    reason: Some("vault locked during legacy pairing migration".into()),
                }),
                Ok(()) => Ok(PairingResolution {
                    state: PairingState::Unpaired,
                    needs_re_pairing: true,
                    reason: Some(
                        "legacy pairing lacks cryptographic seal; re-pairing required".into(),
                    ),
                }),
                Err(e) => Err(e.into()),
            };
        }

        match self
            .vault
            .read_owned_slot(vault_service, PAIRING_SECRET_SLOT_KEY, MAX_VAULT_SLOTS)
            .await
        {
            Err(PlatformError::VaultLocked) => Ok(PairingResolution {
                state: PairingState::Unverified,
                needs_re_pairing: false,
                reason: Some("OS secret vault is locked".into()),
            }),
            Err(e) => Err(e.into()),
            Ok(slot_read) => {
                let Some(secret_b64) = slot_read.value else {
                    return Ok(PairingResolution {
                        state: PairingState::Unpaired,
                        needs_re_pairing: false,
                        reason: Some("pairing secret missing from vault".into()),
                    });
                };
                let Ok(raw) = B64.decode(secret_b64.trim()) else {
                    return Ok(PairingResolution {
                        state: PairingState::Unpaired,
                        needs_re_pairing: false,
                        reason: Some("pairing secret corrupted".into()),
                    });
                };
                let Ok(secret): Result<[u8; 32], _> = raw.try_into() else {
                    return Ok(PairingResolution {
                        state: PairingState::Unpaired,
                        needs_re_pairing: false,
                        reason: Some("pairing secret wrong length".into()),
                    });
                };
                if Self::verify_pairing_hmac(&secret, &config.pairing_seal) {
                    Ok(PairingResolution {
                        state: PairingState::Paired,
                        needs_re_pairing: false,
                        reason: None,
                    })
                } else {
                    Ok(PairingResolution {
                        state: PairingState::Unpaired,
                        needs_re_pairing: false,
                        reason: Some("pairing HMAC mismatch".into()),
                    })
                }
            }
        }
    }

    /// Generates & stores a 32-byte pairing key and sets `paired` + `pairing_seal` on `config`.
    pub async fn approve_pairing(
        &self,
        vault_service: &str,
        config: &mut HarnessConfig,
    ) -> CoreResult<()> {
        let secret = Self::generate_pairing_secret()?;
        let secret_b64 = Zeroizing::new(B64.encode(*secret));
        self.vault
            .write_owned_slot(
                vault_service,
                PAIRING_SECRET_SLOT_KEY,
                MAX_VAULT_SLOTS,
                &secret_b64,
            )
            .await
            .map_err(map_vault_err)?;

        config.paired = true;
        config.pairing_seal = Self::compute_pairing_hmac(&secret);
        Ok(())
    }

    /// Disconnects pairing by rotating the vault secret (up to 3 tries, falling back to delete).
    /// Refuses disconnect if vault cannot be modified so an old seal cannot remain valid.
    pub async fn disconnect_pairing(
        &self,
        vault_service: &str,
        config: &mut HarnessConfig,
    ) -> CoreResult<()> {
        let mut rotated = false;
        for _ in 0..3 {
            let new_secret = Self::generate_pairing_secret()?;
            let new_b64 = Zeroizing::new(B64.encode(*new_secret));
            if self
                .vault
                .write_owned_slot(
                    vault_service,
                    PAIRING_SECRET_SLOT_KEY,
                    MAX_VAULT_SLOTS,
                    &new_b64,
                )
                .await
                .is_ok()
            {
                rotated = true;
                break;
            }
        }
        if !rotated {
            for idx in 0..MAX_VAULT_SLOTS {
                self.vault
                    .delete(
                        vault_service,
                        &format!("{PAIRING_SECRET_SLOT_KEY}.slot.{idx}"),
                    )
                    .await
                    .map_err(map_vault_err)?;
            }
            self.vault
                .delete(
                    vault_service,
                    &format!("{PAIRING_SECRET_SLOT_KEY}.slot.spare"),
                )
                .await
                .map_err(map_vault_err)?;
        }
        config.paired = false;
        config.pairing_seal.clear();
        Ok(())
    }

    pub async fn record_pairing_decline(
        &self,
        vault_service: &str,
    ) -> CoreResult<PairingDeclineMetadata> {
        let mut meta = match self
            .vault
            .get(vault_service, PAIRING_DECLINE_SLOT_KEY)
            .await
        {
            Ok(Some(raw)) => {
                serde_json::from_str::<PairingDeclineMetadata>(&raw).unwrap_or_default()
            }
            _ => PairingDeclineMetadata::default(),
        };
        meta.count = meta.count.saturating_add(1);
        meta.last_declined_at = Some(Utc::now());
        let serialized = canonical_sorted_json(&meta)?;
        self.vault
            .set(vault_service, PAIRING_DECLINE_SLOT_KEY, &serialized)
            .await
            .map_err(map_vault_err)?;
        Ok(meta)
    }

    /// Seals `snapshot` into the OS Secret Vault (rotating up to 8 slots if foreign-owned)
    /// and writes the local `vault_seal.marker` file.
    pub async fn seal_policies(
        &self,
        roots: &StorageRoots,
        snapshot: &SealedPolicySnapshot,
    ) -> CoreResult<()> {
        let json = canonical_sorted_json(snapshot)?;
        let write = self
            .vault
            .write_owned_slot(
                &roots.vault_service,
                POLICY_SEAL_SLOT_KEY,
                MAX_VAULT_SLOTS,
                &json,
            )
            .await
            .map_err(map_vault_err)?;
        let marker = format!(
            "slot={:?};fp={};ts={}\n",
            write.slot,
            policy_fingerprint_8bytes(snapshot)?,
            Utc::now().to_rfc3339()
        );
        self.persistence
            .write_bytes_atomic(&roots.vault_seal_marker_path(), marker.as_bytes())
            .await?;
        Ok(())
    }

    /// Loads and verifies sealed policies via meet-semilattice protection (Section 4.5.2).
    pub async fn load_and_verify_sealed_policies(
        &self,
        roots: &StorageRoots,
        disk_config: &mut HarnessConfig,
        disk_telegram: &mut TelegramPolicy,
        disk_host_scripts: &mut HostScriptsPolicy,
        last_trusted: Option<&SealedPolicySnapshot>,
        incidents: Option<&IncidentTracker>,
    ) -> CoreResult<PolicyLoadOutcome> {
        let disk_snap =
            SealedPolicySnapshot::from_states(disk_config, disk_telegram, disk_host_scripts);
        let marker_exists = tokio::fs::try_exists(&roots.vault_seal_marker_path())
            .await
            .unwrap_or(false);

        let slot_res = self
            .vault
            .read_owned_slot(&roots.vault_service, POLICY_SEAL_SLOT_KEY, MAX_VAULT_SLOTS)
            .await;

        match slot_res {
            Err(PlatformError::VaultLocked) => {
                // Vault temporarily locked: intersect against last trusted state or strictest baseline
                let baseline = last_trusted
                    .cloned()
                    .unwrap_or_else(|| SealedPolicySnapshot::strictest_baseline(&disk_snap));
                let meet = meet_policies(&disk_snap, &baseline);
                apply_snapshot(&meet.result, disk_config, disk_telegram, disk_host_scripts);
                Ok(PolicyLoadOutcome {
                    enforced: meet.result,
                    vault_locked: true,
                    tightened_and_resealed: false,
                    tamper_audit: None,
                })
            }
            Err(e) => Err(e.into()),
            Ok(slot_read) => {
                if slot_read.foreign_slots_skipped > 0 {
                    if let Some(inc) = incidents {
                        let _ = inc
                            .record(
                                "Foreign vault slot skipped",
                                &format!(
                                    "Skipped {} foreign-owned policy seal slot(s)",
                                    slot_read.foreign_slots_skipped
                                ),
                                false,
                            )
                            .await;
                    }
                }

                match slot_read.value {
                    None if !marker_exists => {
                        // Save the inputs before creating a seal so a restart compares
                        // the seal with the same policies, even if OOBE was interrupted.
                        self.persist_policies(roots, disk_config, disk_telegram, disk_host_scripts)
                            .await?;
                        self.seal_policies(roots, &disk_snap).await?;
                        Ok(PolicyLoadOutcome {
                            enforced: disk_snap,
                            vault_locked: false,
                            tightened_and_resealed: false,
                            tamper_audit: None,
                        })
                    }
                    None => {
                        // Seal loss: marker exists without vault snapshot
                        let enforced = SealedPolicySnapshot::strictest_baseline(&disk_snap);
                        let rejected_files = self
                            .quarantine_tampered_files(
                                roots,
                                &["telegram_policy", "host_scripts_policy", "config"],
                            )
                            .await?;
                        apply_snapshot(&enforced, disk_config, disk_telegram, disk_host_scripts);
                        self.persist_policies(roots, disk_config, disk_telegram, disk_host_scripts)
                            .await?;
                        let _ = self.seal_policies(roots, &enforced).await;
                        if let Some(inc) = incidents {
                            let _ = inc
                                .record(
                                    "Policy seal missing",
                                    "Sealed marker present without vault entry; enforced strictest baseline",
                                    true,
                                )
                                .await;
                        }
                        let audit = TamperResetAudit {
                            timestamp: Utc::now(),
                            reason: "seal_lost".into(),
                            changed_fields: vec!["vault_seal_missing".into()],
                            rejected_files,
                            prior_fingerprint: policy_fingerprint_8bytes(&disk_snap)?,
                            enforced_fingerprint: policy_fingerprint_8bytes(&enforced)?,
                            backup_for_restore: Some(disk_snap),
                        };
                        Ok(PolicyLoadOutcome {
                            enforced,
                            vault_locked: false,
                            tightened_and_resealed: false,
                            tamper_audit: Some(audit),
                        })
                    }
                    Some(raw_sealed) => {
                        let Ok(sealed_snap) =
                            serde_json::from_str::<SealedPolicySnapshot>(&raw_sealed)
                        else {
                            // Corrupt vault entry treated as seal loss
                            let enforced = SealedPolicySnapshot::strictest_baseline(&disk_snap);
                            apply_snapshot(
                                &enforced,
                                disk_config,
                                disk_telegram,
                                disk_host_scripts,
                            );
                            let _ = self.seal_policies(roots, &enforced).await;
                            if let Some(inc) = incidents {
                                let _ = inc
                                    .record(
                                        "Policy seal corrupted",
                                        "Vault policy seal failed JSON decode; enforced strictest baseline",
                                        true,
                                    )
                                    .await;
                            }
                            let audit = TamperResetAudit {
                                timestamp: Utc::now(),
                                reason: "seal_corrupt".into(),
                                changed_fields: vec!["vault_seal_corrupt".into()],
                                rejected_files: Vec::new(),
                                prior_fingerprint: policy_fingerprint_8bytes(&disk_snap)?,
                                enforced_fingerprint: policy_fingerprint_8bytes(&enforced)?,
                                backup_for_restore: Some(disk_snap),
                            };
                            return Ok(PolicyLoadOutcome {
                                enforced,
                                vault_locked: false,
                                tightened_and_resealed: false,
                                tamper_audit: Some(audit),
                            });
                        };

                        if !marker_exists
                            && !tokio::fs::try_exists(roots.config_path()).await?
                            && !tokio::fs::try_exists(roots.telegram_policy_path()).await?
                            && !tokio::fs::try_exists(roots.host_scripts_policy_path()).await?
                        {
                            // A clean config directory can still have an owned OS vault entry.
                            // Restore its policy without treating generated defaults as disk edits.
                            apply_snapshot(
                                &sealed_snap,
                                disk_config,
                                disk_telegram,
                                disk_host_scripts,
                            );
                            self.persist_policies(roots, disk_config, disk_telegram, disk_host_scripts)
                                .await?;
                            self.seal_policies(roots, &sealed_snap).await?;
                            return Ok(PolicyLoadOutcome {
                                enforced: sealed_snap,
                                vault_locked: false,
                                tightened_and_resealed: false,
                                tamper_audit: None,
                            });
                        }

                        let meet = meet_policies(&disk_snap, &sealed_snap);
                        match meet.classification {
                            MeetClassification::Unchanged => Ok(PolicyLoadOutcome {
                                enforced: meet.result,
                                vault_locked: false,
                                tightened_and_resealed: false,
                                tamper_audit: None,
                            }),
                            MeetClassification::TightenedOnly => {
                                apply_snapshot(
                                    &meet.result,
                                    disk_config,
                                    disk_telegram,
                                    disk_host_scripts,
                                );
                                self.seal_policies(roots, &meet.result).await?;
                                Ok(PolicyLoadOutcome {
                                    enforced: meet.result,
                                    vault_locked: false,
                                    tightened_and_resealed: true,
                                    tamper_audit: None,
                                })
                            }
                            MeetClassification::LoosenedTamper { changed_fields } => {
                                // Enforce meet baseline
                                let mut enforced = meet.result;
                                enforced.guards.vm_internet = false;
                                enforced.guards.vm_auto_approve = false;

                                let rejected_files = self
                                    .quarantine_tampered_files(
                                        roots,
                                        &changed_fields_to_domains(&changed_fields),
                                    )
                                    .await?;

                                apply_snapshot(
                                    &enforced,
                                    disk_config,
                                    disk_telegram,
                                    disk_host_scripts,
                                );
                                self.persist_policies(
                                    roots,
                                    disk_config,
                                    disk_telegram,
                                    disk_host_scripts,
                                )
                                .await?;
                                self.seal_policies(roots, &enforced).await?;

                                if let Some(inc) = incidents {
                                    let _ = inc
                                        .record(
                                            "Tampered policy quarantined",
                                            &format!(
                                                "External loosening detected ({}); enforced strict baseline",
                                                changed_fields.join(", ")
                                            ),
                                            true,
                                        )
                                        .await;
                                }

                                let audit = TamperResetAudit {
                                    timestamp: Utc::now(),
                                    reason: "changed_outside".into(),
                                    changed_fields,
                                    rejected_files,
                                    prior_fingerprint: policy_fingerprint_8bytes(&disk_snap)?,
                                    enforced_fingerprint: policy_fingerprint_8bytes(&enforced)?,
                                    backup_for_restore: Some(sealed_snap),
                                };
                                Ok(PolicyLoadOutcome {
                                    enforced,
                                    vault_locked: false,
                                    tightened_and_resealed: false,
                                    tamper_audit: Some(audit),
                                })
                            }
                        }
                    }
                }
            }
        }
    }

    async fn quarantine_tampered_files(
        &self,
        roots: &StorageRoots,
        domains: &[&str],
    ) -> CoreResult<Vec<PathBuf>> {
        let mut out = Vec::new();
        for domain in domains {
            let path = match *domain {
                "telegram_policy" => roots.telegram_policy_path(),
                "host_scripts_policy" => roots.host_scripts_policy_path(),
                "config" => roots.config_path(),
                _ => continue,
            };
            if tokio::fs::try_exists(&path).await.unwrap_or(false) {
                if let Ok(q) = self.persistence.quarantine_file(&path, "rejected").await {
                    out.push(q);
                }
            }
        }
        Ok(out)
    }

    async fn persist_policies(
        &self,
        roots: &StorageRoots,
        config: &HarnessConfig,
        telegram: &TelegramPolicy,
        host_scripts: &HostScriptsPolicy,
    ) -> CoreResult<()> {
        self.persistence
            .save_json_atomic(&roots.config_path(), config)
            .await?;
        self.persistence
            .save_json_atomic(&roots.telegram_policy_path(), telegram)
            .await?;
        self.persistence
            .save_json_atomic(&roots.host_scripts_policy_path(), host_scripts)
            .await?;
        Ok(())
    }
}

fn changed_fields_to_domains(fields: &[String]) -> Vec<&'static str> {
    let mut domains = Vec::new();
    if fields.iter().any(|f| f.starts_with("telegram.")) {
        domains.push("telegram_policy");
    }
    if fields.iter().any(|f| f.starts_with("host_scripts.")) {
        domains.push("host_scripts_policy");
    }
    if fields.iter().any(|f| f.starts_with("guards.")) {
        domains.push("config");
    }
    domains
}

fn apply_snapshot(
    snap: &SealedPolicySnapshot,
    config: &mut HarnessConfig,
    telegram: &mut TelegramPolicy,
    host_scripts: &mut HostScriptsPolicy,
) {
    *telegram = snap.telegram.clone();
    *host_scripts = snap.host_scripts.clone();
    snap.guards.apply_to_config(config);
}

fn map_vault_err(err: PlatformError) -> CoreError {
    match err {
        PlatformError::VaultLocked => CoreError::VaultLocked,
        other => CoreError::Platform(other),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::{
        AutoResponderContactRule, AutoResponderPermissions, TelegramAutoResponderPolicy,
    };

    #[test]
    fn sealing_meet_and_strictest_baseline_enforce_auto_responder_permissions() {
        let cfg = HarnessConfig::default();
        let hs = HostScriptsPolicy::default();

        let mut sealed_tg = TelegramPolicy::default();
        sealed_tg.auto_responder = TelegramAutoResponderPolicy {
            enabled: false,
            contacts: vec![AutoResponderContactRule {
                user_id: 1_000_420_001,
                display_name: "Alex Rivera".into(),
                username: Some("@alex_demo".into()),
                avatar_data_url: None,
                enabled: true,
                permissions: AutoResponderPermissions {
                    allow_reply: true,
                    allow_create_notes: true,
                    allow_code_execution: false,
                    allow_web_search: false,
                    ..Default::default()
                },
                custom_instructions: Some("Keep it brief".into()),
            }],
        };

        let mut disk_tg = sealed_tg.clone();
        disk_tg.auto_responder.enabled = true;
        disk_tg.auto_responder.contacts[0].permissions.allow_code_execution = true;
        disk_tg.auto_responder.contacts[0].permissions.allow_web_search = true;
        disk_tg.auto_responder.contacts[0].custom_instructions =
            Some("Tampered instructions".into());

        let sealed = SealedPolicySnapshot::from_states(&cfg, &sealed_tg, &hs);
        let disk = SealedPolicySnapshot::from_states(&cfg, &disk_tg, &hs);

        let outcome = meet_policies(&disk, &sealed);
        assert!(!outcome.result.telegram.auto_responder.enabled);
        let met_contact = &outcome.result.telegram.auto_responder.contacts[0];
        assert!(!met_contact.permissions.allow_code_execution);
        assert!(!met_contact.permissions.allow_web_search);
        assert_eq!(
            met_contact.custom_instructions.as_deref(),
            Some("Keep it brief")
        );
        match outcome.classification {
            MeetClassification::LoosenedTamper { changed_fields } => {
                assert!(changed_fields.iter().any(|f| f == "telegram.auto_responder.enabled"));
                assert!(changed_fields
                    .iter()
                    .any(|f| f.ends_with(".permissions.allow_code_execution")));
                assert!(changed_fields
                    .iter()
                    .any(|f| f.ends_with(".permissions.allow_web_search")));
            }
            other => panic!("expected LoosenedTamper, got {other:?}"),
        }

        let baseline = SealedPolicySnapshot::strictest_baseline(&disk);
        assert!(!baseline.telegram.auto_responder.enabled);
    }
}

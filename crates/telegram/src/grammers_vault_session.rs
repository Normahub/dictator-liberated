use std::collections::BTreeMap;
use std::sync::Arc;

use chrono::Utc;
use dictator_liberated_platform_common::SecretVault;
use serde::{Deserialize, Serialize};
use tokio::sync::Mutex;
use zeroize::{Zeroize, Zeroizing};

use crate::{Result, TelegramError};

pub const MTPROTO_VAULT_SERVICE: &str = "dictator-liberated.telegram.mtproto";
pub const MTPROTO_SESSION_ACCOUNT: &str = "grammers.session.v1";
pub const MTPROTO_CREDS_OVERRIDE_ACCOUNT: &str = "grammers.api_creds_override.v1";

#[derive(Clone, Serialize, Deserialize)]
pub struct MtprotoSessionPayload {
    pub dc_id: i32,
    pub dc_addr: String,
    pub auth_key_hex: String,
    pub auth_key_id: u64,
    pub user_id: i64,
    pub username: Option<String>,
    pub phone_masked: Option<String>,
    #[serde(default)]
    pub display_name: Option<String>,
    #[serde(default)]
    pub avatar_data_url: Option<String>,
    pub created_at_unix: i64,
    pub last_active_unix: i64,
}

impl std::fmt::Debug for MtprotoSessionPayload {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("MtprotoSessionPayload")
            .field("dc_id", &self.dc_id)
            .field("dc_addr", &self.dc_addr)
            .field("auth_key_hex", &"[REDACTED]")
            .field("auth_key_id", &self.auth_key_id)
            .field("user_id", &self.user_id)
            .field("username", &self.username)
            .field("phone_masked", &self.phone_masked)
            .field("display_name", &self.display_name)
            .field("has_avatar", &self.avatar_data_url.is_some())
            .field("created_at_unix", &self.created_at_unix)
            .field("last_active_unix", &self.last_active_unix)
            .finish()
    }
}

impl Drop for MtprotoSessionPayload {
    fn drop(&mut self) {
        self.auth_key_hex.zeroize();
        self.dc_addr.zeroize();
        if let Some(ref mut phone) = self.phone_masked {
            phone.zeroize();
        }
    }
}

#[derive(Clone, Serialize, Deserialize)]
pub struct VaultedApiCredsOverride {
    pub api_id: i32,
    pub api_hash: String,
}

impl Drop for VaultedApiCredsOverride {
    fn drop(&mut self) {
        self.api_hash.zeroize();
    }
}

/// Host-only encrypted/zeroized MTProto session store backed strictly by `SecretVault`
/// (`libsecret` on Linux, Credential Manager / DPAPI on Windows).
///
/// Never writes plaintext session files to disk and never exports session keys to the guest VM.
pub struct VaultSessionStore {
    vault: Arc<dyn SecretVault>,
    service: String,
    account: String,
    /// `None` = not yet loaded from vault, `Some(None)` = confirmed absent, `Some(Some(s))` = cached session.
    cached: Mutex<Option<Option<MtprotoSessionPayload>>>,
    /// `None` = not yet loaded from vault, `Some(None)` = confirmed absent, `Some(Some(c))` = cached override.
    cached_api_creds: Mutex<Option<Option<(i32, Zeroizing<String>)>>>,
}

impl VaultSessionStore {
    #[must_use]
    pub fn new(vault: Arc<dyn SecretVault>) -> Self {
        Self::with_service_and_account(vault, MTPROTO_VAULT_SERVICE, MTPROTO_SESSION_ACCOUNT)
    }

    #[must_use]
    pub fn with_service_and_account(
        vault: Arc<dyn SecretVault>,
        service: impl Into<String>,
        account: impl Into<String>,
    ) -> Self {
        Self {
            vault,
            service: service.into(),
            account: account.into(),
            cached: Mutex::new(None),
            cached_api_creds: Mutex::new(None),
        }
    }

    /// Saves the MTProto session strictly in the host OS `SecretVault`.
    pub async fn save_session(&self, session: &MtprotoSessionPayload) -> Result<()> {
        if session.auth_key_hex.trim().is_empty() {
            return Err(TelegramError::Other(
                "cannot vault empty MTProto auth key".into(),
            ));
        }
        self.vault.probe_unlocked_non_interactive().await?;
        let serialized = Zeroizing::new(
            serde_json::to_string(session)
                .map_err(|e| TelegramError::Other(format!("session serialize failed: {e}")))?,
        );
        self.vault
            .set(&self.service, &self.account, &serialized)
            .await?;

        let mut guard = self.cached.lock().await;
        *guard = Some(Some(session.clone()));
        Ok(())
    }

    /// Loads the MTProto session from the host OS `SecretVault` without touching disk.
    pub async fn load_session(&self) -> Result<Option<MtprotoSessionPayload>> {
        if let Some(in_mem) = self.cached.lock().await.clone() {
            return Ok(in_mem);
        }
        self.vault.probe_unlocked_non_interactive().await?;

        let Some(raw) = self.vault.get(&self.service, &self.account).await? else {
            *self.cached.lock().await = Some(None);
            return Ok(None);
        };
        let parsed: MtprotoSessionPayload = serde_json::from_str(raw.trim())
            .map_err(|e| TelegramError::Other(format!("corrupt vaulted MTProto session: {e}")))?;
        if parsed.auth_key_hex.trim().is_empty() {
            return Err(TelegramError::Other(
                "vaulted MTProto session has empty auth key".into(),
            ));
        }
        *self.cached.lock().await = Some(Some(parsed.clone()));
        Ok(Some(parsed))
    }

    /// Updates `last_active_unix` in the vaulted session if present.
    pub async fn touch_session(&self) -> Result<()> {
        if let Some(mut session) = self.load_session().await? {
            session.last_active_unix = Utc::now().timestamp();
            self.save_session(&session).await?;
        }
        Ok(())
    }

    /// Wipes the in-memory session (zeroizing secret buffers) and deletes it from `SecretVault`.
    pub async fn logout_and_wipe(&self) -> Result<()> {
        {
            let mut guard = self.cached.lock().await;
            if let Some(Some(mut prev)) = guard.take() {
                prev.auth_key_hex.zeroize();
            }
            *guard = Some(None);
        }
        self.vault.delete(&self.service, &self.account).await?;
        Ok(())
    }

    /// Saves optional user-overridden `api_id` / `api_hash` in `SecretVault` (never plaintext on disk).
    pub async fn save_api_creds_override(&self, api_id: i32, api_hash: &str) -> Result<()> {
        if api_id <= 0 || api_hash.trim().len() < 16 {
            return Err(TelegramError::Other(
                "invalid Telegram API credentials override".into(),
            ));
        }
        self.vault.probe_unlocked_non_interactive().await?;
        let payload = VaultedApiCredsOverride {
            api_id,
            api_hash: api_hash.trim().to_string(),
        };
        let raw = Zeroizing::new(
            serde_json::to_string(&payload)
                .map_err(|e| TelegramError::Other(format!("creds serialize failed: {e}")))?,
        );
        self.vault
            .set(&self.service, MTPROTO_CREDS_OVERRIDE_ACCOUNT, &raw)
            .await?;
        *self.cached_api_creds.lock().await =
            Some(Some((api_id, Zeroizing::new(api_hash.trim().to_string()))));
        Ok(())
    }

    pub async fn load_api_creds_override(&self) -> Result<Option<(i32, Zeroizing<String>)>> {
        if let Some(cached) = self.cached_api_creds.lock().await.clone() {
            return Ok(cached);
        }
        self.vault.probe_unlocked_non_interactive().await?;
        let Some(raw) = self
            .vault
            .get(&self.service, MTPROTO_CREDS_OVERRIDE_ACCOUNT)
            .await?
        else {
            *self.cached_api_creds.lock().await = Some(None);
            return Ok(None);
        };
        let parsed: VaultedApiCredsOverride = serde_json::from_str(raw.trim())
            .map_err(|e| TelegramError::Other(format!("corrupt vaulted API creds: {e}")))?;
        let out = (parsed.api_id, Zeroizing::new(parsed.api_hash.clone()));
        *self.cached_api_creds.lock().await = Some(Some(out.clone()));
        Ok(Some(out))
    }

    pub async fn clear_api_creds_override(&self) -> Result<()> {
        *self.cached_api_creds.lock().await = Some(None);
        self.vault
            .delete(&self.service, MTPROTO_CREDS_OVERRIDE_ACCOUNT)
            .await?;
        Ok(())
    }

    /// Guest VM secret export boundary: MTProto session keys MUST NEVER be exported to the guest VM.
    #[must_use]
    pub fn export_for_guest_vm(&self) -> BTreeMap<String, String> {
        BTreeMap::new()
    }

    /// Explicit denial helper for callers attempting to export MTProto keys to the guest VM.
    pub fn try_export_for_guest_vm(&self) -> Result<()> {
        Err(TelegramError::Conflict(
            "MTProto session keys are strictly host-only and never exported to the guest VM".into(),
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use dictator_liberated_platform_common::mock::InMemorySecretVault;

    #[tokio::test]
    async fn session_persists_in_vault_never_exports_to_vm_and_wipes_on_logout() {
        let vault = Arc::new(InMemorySecretVault::default());
        let store = VaultSessionStore::new(vault.clone());
        let sample = MtprotoSessionPayload {
            dc_id: 2,
            dc_addr: "149.154.167.50:443".into(),
            auth_key_hex: "aa".repeat(256),
            auth_key_id: 0x1234_5678_9abc_def0,
            user_id: 42_000,
            username: Some("owner_user".into()),
            phone_masked: Some("+1***0100".into()),
            display_name: Some("Owner User".into()),
            avatar_data_url: None,
            created_at_unix: 1_700_000_000,
            last_active_unix: 1_700_000_000,
        };

        store.save_session(&sample).await.unwrap();
        assert!(store.export_for_guest_vm().is_empty());
        assert!(store.try_export_for_guest_vm().is_err());

        // Debug representation never leaks auth key
        let dbg = format!("{sample:?}");
        assert!(!dbg.contains(&"aa".repeat(8)));
        assert!(dbg.contains("[REDACTED]"));

        // Clear in-memory cache by creating a second store over same vault
        let store2 = VaultSessionStore::new(vault.clone());
        let loaded = store2.load_session().await.unwrap().unwrap();
        assert_eq!(loaded.user_id, 42_000);
        assert_eq!(loaded.dc_id, 2);

        store2.logout_and_wipe().await.unwrap();
        assert!(store2.load_session().await.unwrap().is_none());
    }
}

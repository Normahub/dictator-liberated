use async_trait::async_trait;
use serde::{Deserialize, Serialize};
use zeroize::Zeroizing;

use crate::error::PlatformResult;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum SlotKind {
    Numbered(u8),
    Spare,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SlotRead {
    pub slot: Option<SlotKind>,
    pub value: Option<Zeroizing<String>>,
    pub foreign_slots_skipped: u8,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SlotWrite {
    pub slot: SlotKind,
    pub account_name: String,
}

/// Contract 2.2: OS Secret & Credential Vault.
#[async_trait]
pub trait SecretVault: Send + Sync {
    /// Strictly non-interactive probe: MUST fail immediately with `PlatformError::VaultLocked`
    /// when the user vault is locked, and MUST NEVER trigger an OS unlock dialog.
    async fn probe_unlocked_non_interactive(&self) -> PlatformResult<()>;

    async fn get(&self, service: &str, account: &str) -> PlatformResult<Option<Zeroizing<String>>>;
    async fn set(&self, service: &str, account: &str, value: &str) -> PlatformResult<()>;
    async fn delete(&self, service: &str, account: &str) -> PlatformResult<()>;

    /// Reads the newest caller-owned slot across `0..max_slots` (default 8) plus a spare slot,
    /// leaving any foreign-created ACL entries untouched.
    async fn read_owned_slot(
        &self,
        service: &str,
        base_key: &str,
        max_slots: u8,
    ) -> PlatformResult<SlotRead>;

    async fn write_owned_slot(
        &self,
        service: &str,
        base_key: &str,
        max_slots: u8,
        value: &str,
    ) -> PlatformResult<SlotWrite>;
}

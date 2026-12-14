use async_trait::async_trait;
use serde::{Deserialize, Serialize};

use crate::error::PlatformResult;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ClipboardFlavor {
    pub mime_or_format: String,
    pub bytes: Vec<u8>,
    pub synthesized_fallback: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ClipboardSnapshot {
    pub change_count: u64,
    pub is_restorable: bool,
    pub concealed_reason: Option<String>,
    pub flavors: Vec<ClipboardFlavor>,
}

/// Contract 2.14: Clipboard Preservation & Concealed-Data Protection.
#[async_trait]
pub trait ClipboardGuard: Send + Sync {
    async fn capture_snapshot(&self) -> PlatformResult<ClipboardSnapshot>;
    async fn write_transient_text(&self, text: &str) -> PlatformResult<u64>;
    async fn change_count(&self) -> PlatformResult<u64>;
    async fn restore_if_unchanged(&self, snapshot: &ClipboardSnapshot) -> PlatformResult<bool>;
}

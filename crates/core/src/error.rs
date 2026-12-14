use dictator_liberated_platform_common::PlatformError;
use dictator_liberated_telegram::TelegramError;
use thiserror::Error;

/// Unified error type for `dictator-liberated-core`.
#[derive(Debug, Error)]
pub enum CoreError {
    #[error("platform error: {0}")]
    Platform(#[from] PlatformError),

    #[error("telegram error: {0}")]
    Telegram(#[from] TelegramError),

    #[error("i/o error: {0}")]
    Io(#[from] std::io::Error),

    #[error("json error: {0}")]
    Json(#[from] serde_json::Error),

    #[error("configuration error: {0}")]
    Config(String),

    #[error("security violation: {0}")]
    Security(String),

    #[error("policy tampering detected: {0}")]
    PolicyTampered(String),

    #[error("secret vault is locked")]
    VaultLocked,

    #[error("SSRF blocked: {0}")]
    SsrfBlocked(String),

    #[error("VM lifecycle error: {0}")]
    Vm(String),

    #[error("golden layer error: {0}")]
    Golden(String),

    #[error("storage migration error: {0}")]
    Migration(String),

    #[error("transfer channel error: {0}")]
    Transfer(String),

    #[error("update error: {0}")]
    Update(String),

    #[error("proxy error: {0}")]
    Proxy(String),

    #[error("oauth error: {0}")]
    OAuth(String),

    #[error("quota exceeded: {0}")]
    QuotaExceeded(String),

    #[error("invalid input: {0}")]
    InvalidInput(String),

    #[error("not found: {0}")]
    NotFound(String),

    #[error("conflict: {0}")]
    Conflict(String),

    #[error("timeout: {0}")]
    Timeout(String),
}

pub type CoreResult<T> = std::result::Result<T, CoreError>;

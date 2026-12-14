use thiserror::Error;

/// Unified error type returned by all platform capability contracts.
#[derive(Debug, Error)]
pub enum PlatformError {
    #[error("unsupported on current platform: {0}")]
    UnsupportedOnPlatform(String),

    #[error("secret vault is locked (non-interactive probe refused unlock prompt)")]
    VaultLocked,

    #[error("resource not found: {0}")]
    NotFound(String),

    #[error("permission denied: {0}")]
    PermissionDenied(String),

    #[error("operation timed out after {0}ms")]
    Timeout(u64),

    #[error("invalid input: {0}")]
    InvalidInput(String),

    #[error("cryptographic verification failed: {0}")]
    VerifyFailed(String),

    #[error("operation cancelled")]
    Cancelled,

    #[error("conflict: {0}")]
    Conflict(String),

    #[error("resource limit exceeded: {0}")]
    ResourceLimit(String),

    #[error("i/o failure: {0}")]
    Io(#[from] std::io::Error),

    #[error("{0}")]
    Other(String),
}

pub type PlatformResult<T> = Result<T, PlatformError>;

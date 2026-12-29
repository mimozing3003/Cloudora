use serde::Serialize;
use thiserror::Error;

#[derive(Debug, Error)]
pub enum NovaError {
    #[error("Database error: {0}")]
    Database(#[from] rusqlite::Error),

    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),

    #[error("Security policy violation: {0}")]
    SecurityViolation(String),

    #[error("Protected path cannot be accessed or modified: {0}")]
    ProtectedPath(String),

    #[error("File is currently locked or in use by another process: {0}")]
    FileLocked(String),

    #[error("Checksum mismatch: expected {expected}, got {actual}")]
    ChecksumMismatch { expected: String, actual: String },

    #[error("Google Drive API error: {0}")]
    DriveApi(String),

    #[error("Authentication required or expired: {0}")]
    AuthRequired(String),

    #[error("Conflict detected at destination: {0}")]
    Conflict(String),

    #[error("Invalid input: {0}")]
    InvalidInput(String),

    #[error("Google Drive upload session expired")]
    UploadSessionExpired,

    #[error("Operation cancelled")]
    Cancelled,

    #[error("Dry-run mode is active: destructive local deletion skipped")]
    DryRunActive,
}

impl Serialize for NovaError {
    fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: serde::Serializer,
    {
        serializer.serialize_str(&self.to_string())
    }
}

pub type NovaResult<T> = Result<T, NovaError>;

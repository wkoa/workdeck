//! Unified error types for `workdeck-storage`.

use thiserror::Error;

/// Convenience result alias for storage operations.
pub type StorageResult<T> = Result<T, StorageError>;

/// Errors returned by persistence, authentication, blob, and locking primitives.
#[derive(Debug, Error)]
pub enum StorageError {
    /// Filesystem I/O failure.
    #[error("storage I/O error: {0}")]
    Io(#[from] std::io::Error),

    /// JSON serialization or deserialization error.
    #[error("storage JSON error: {0}")]
    Json(#[from] serde_json::Error),

    /// Caller supplied a malformed identifier, filename, or digest.
    #[error("invalid identifier: {0}")]
    InvalidIdentifier(String),

    /// Password, secret material, or hash parameters failed validation.
    #[error("invalid credential: {0}")]
    InvalidCredential(String),

    /// Session token has passed its expiration timestamp.
    #[error("session expired")]
    SessionExpired,

    /// Session token is malformed, revoked, or failed HMAC verification.
    #[error("invalid session: {0}")]
    SessionInvalid(String),

    /// Uploaded blob exceeds the configured maximum byte length.
    #[error("blob size {size} bytes exceeds maximum allowed {max} bytes")]
    BlobTooLarge {
        /// Actual byte length supplied by the caller.
        size: usize,
        /// Hard upper bound in bytes.
        max: usize,
    },

    /// Requested blob could not be located.
    #[error("blob not found: {0}")]
    BlobNotFound(String),

    /// Exclusive filesystem lock could not be acquired before the deadline.
    #[error("lock acquisition timed out: {0}")]
    LockTimeout(String),

    /// Persisted snapshot, journal entry, or key file is corrupt or unreadable.
    #[error("corrupt snapshot: {0}")]
    CorruptSnapshot(String),

    /// Persisted snapshot declares a newer schema version than this binary supports.
    #[error("unsupported storage schema version {found} (maximum supported: {max_supported})")]
    UnsupportedSchemaVersion {
        /// Schema version found in persisted storage.
        found: u32,
        /// Highest schema version supported by this binary.
        max_supported: u32,
    },

    /// Detached authority anchor directory conflicts with the workspace data directory.
    #[error("authority anchor conflict: {0}")]
    AuthorityAnchorConflict(String),
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn storage_error_variants_format_cleanly() {
        let io_err: StorageError =
            std::io::Error::new(std::io::ErrorKind::NotFound, "missing").into();
        assert!(io_err.to_string().contains("missing"));

        let json_res: Result<serde_json::Value, _> = serde_json::from_str("{invalid");
        assert!(json_res.is_err());
        if let Err(err) = json_res {
            let wrapped: StorageError = err.into();
            assert!(wrapped.to_string().contains("storage JSON error"));
        }

        let cases = [
            StorageError::InvalidIdentifier("bad id".to_owned()),
            StorageError::InvalidCredential("too short".to_owned()),
            StorageError::SessionExpired,
            StorageError::SessionInvalid("revoked".to_owned()),
            StorageError::BlobTooLarge { size: 11, max: 10 },
            StorageError::BlobNotFound("abc".to_owned()),
            StorageError::LockTimeout("10ms".to_owned()),
            StorageError::CorruptSnapshot("truncated".to_owned()),
            StorageError::UnsupportedSchemaVersion {
                found: 99,
                max_supported: 1,
            },
            StorageError::AuthorityAnchorConflict("nested path".to_owned()),
        ];
        for err in cases {
            assert!(!err.to_string().is_empty());
        }
    }
}

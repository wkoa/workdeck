//! Pure-Rust, zero-`unsafe` storage and authentication primitives for Workdeck.
//!
//! This crate provides seven self-contained, clean-room building blocks dual-licensed
//! under `MIT OR Apache-2.0`:
//!
//! - [`error`]: Unified [`StorageError`] and [`StorageResult`] types.
//! - [`auth`]: Constant-time PBKDF2-HMAC-SHA256 [`PasswordHasher`] and post-quantum-safe
//!   symmetric HMAC-SHA256 [`SessionAuthority`] / [`SessionSecret`] cookie tokens.
//! - [`totp`]: Pure-Rust RFC 4648 Base32 codec, RFC 6238 HMAC-SHA1 TOTP 2FA ([`TotpSecret`],
//!   [`generate_totp_code`], [`verify_totp_code`], [`build_otpauth_uri`]), and single-use
//!   SHA-256 recovery codes.
//! - [`snapshot`]: Cross-platform crash-safe [`AtomicJsonStore`], schema version validation
//!   and forward migration ([`CURRENT_STORAGE_SCHEMA_VERSION`], [`validate_schema_version`]),
//!   [`FileLockGuard`], append-only JSONL event journal with compaction and [`StorageStats`],
//!   and [`VerifiedBackupBundle`] export.
//! - [`detached`]: Physically detached anti-rollback authority anchor primitives
//!   ([`ensure_detached_from`], [`DetachedAnchorStore`]) for lock-protected keys, atomic
//!   head state, and append-only NDJSON receipt logs outside the workspace `--data-dir`.
//! - [`blobs`]: Content-addressed [`BlobStore`] (`blobs/<sha256>`) with streaming uploads,
//!   RFC 9110 byte-range downloads ([`parse_single_byte_range`]), strict path traversal
//!   rejection, filename sanitization, and safe MIME / `Content-Disposition` policy.
//! - [`search`]: Lightweight CJK + English full-text ranking via [`search_documents`].
//!
//! # Quick Start
//!
//! ```rust
//! use workdeck_storage::{
//!     BlobStore, PasswordHasher, SessionAuthority, SessionSecret, is_safe_inline_mime,
//! };
//!
//! # fn main() -> Result<(), workdeck_storage::StorageError> {
//! // 1. Constant-time password hashing & verification
//! let hash = PasswordHasher::hash_password_with_rounds("correct-horse-battery", 1_000)?;
//! assert!(PasswordHasher::verify_password("correct-horse-battery", &hash)?);
//! assert!(!PasswordHasher::verify_password("wrong-password", &hash)?);
//!
//! // 2. Tamper-proof HMAC-SHA256 session tokens
//! let authority = SessionAuthority::new(SessionSecret::generate());
//! let (token, claims) = authority.issue_at("alice@example.com", 3600, 1_700_000_000)?;
//! let verified = authority.verify(&token, 1_700_000_100)?;
//! assert_eq!(verified.user_id, claims.user_id);
//!
//! // 3. Content-addressed attachment storage with safe MIME enforcement
//! let blobs = BlobStore::in_memory();
//! let meta = blobs.put("diagram.png", "image/png", "alice@example.com", b"png-bytes")?;
//! assert!(is_safe_inline_mime(&meta.content_type));
//! assert_eq!(blobs.get_bytes(&meta.sha256_hex)?, Some(b"png-bytes".to_vec()));
//! # Ok(())
//! # }
//! ```

#![forbid(unsafe_code)]

pub mod auth;
pub mod blobs;
pub mod detached;
pub mod error;
mod model_binding;
pub mod search;
pub mod snapshot;
pub mod totp;

pub use auth::{
    PasswordHasher, SessionAuthority, SessionClaims, SessionSecret, DEFAULT_PBKDF2_ROUNDS,
    MAX_PASSWORD_CHARS, MIN_PASSWORD_CHARS, PASSWORD_SCHEME_PREFIX,
};
pub use blobs::{
    content_disposition_for, is_safe_inline_mime, is_valid_sha256_hex, normalize_content_type,
    parse_single_byte_range, sanitize_filename, BlobStore, StoredBlobMeta, MAX_BLOB_BYTES,
    MAX_STREAM_BLOB_BYTES,
};
pub use detached::{ensure_detached_from, DetachedAnchorStore};
pub use error::{StorageError, StorageResult};
pub use search::{search_documents, SearchDocument, SearchHit};
pub use snapshot::{
    validate_schema_version, AtomicJsonStore, FileLockGuard, StorageStats, VerifiedBackupBundle,
    CURRENT_STORAGE_SCHEMA_VERSION, DEFAULT_LOCK_TIMEOUT,
};
pub use totp::{
    base32_decode, base32_encode, build_otpauth_uri, generate_recovery_codes, generate_totp_code,
    verify_and_consume_recovery_code, verify_totp_code, TotpSecret, TOTP_DIGITS, TOTP_PERIOD_SECS,
    TOTP_SECRET_BYTES,
};

#[cfg(test)]
pub(crate) mod test_support {
    use std::fs;
    use std::path::{Path, PathBuf};

    use uuid::Uuid;

    pub(crate) struct TempTestDir {
        path: PathBuf,
    }

    impl TempTestDir {
        pub(crate) fn new(prefix: &str) -> Result<Self, std::io::Error> {
            let path =
                std::env::temp_dir().join(format!("workdeck-storage-{prefix}-{}", Uuid::new_v4()));
            fs::create_dir_all(&path)?;
            Ok(Self { path })
        }

        pub(crate) fn path(&self) -> &Path {
            &self.path
        }
    }

    impl Drop for TempTestDir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.path);
        }
    }
}

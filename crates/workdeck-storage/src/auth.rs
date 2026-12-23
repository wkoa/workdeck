//! Zero-leak password hashing (PBKDF2-HMAC-SHA256) and tamper-proof symmetric
//! HMAC-SHA256 session cookie issuance, verification, and revocation.

use std::collections::HashSet;
use std::fmt;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::RwLock;

use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use base64::Engine as _;
use chrono::Utc;
use hmac::{Hmac, Mac};
use pbkdf2::pbkdf2_hmac;
use rand::rngs::OsRng;
use rand::RngCore;
use serde::{Deserialize, Serialize};
use sha2::Sha256;
use subtle::ConstantTimeEq;
use uuid::Uuid;
use zeroize::{Zeroize, ZeroizeOnDrop, Zeroizing};

use crate::error::StorageError;
use crate::snapshot::{atomic_write_file, FileLockGuard, DEFAULT_LOCK_TIMEOUT};

/// Default PBKDF2-HMAC-SHA256 iteration count for production password hashing.
pub const DEFAULT_PBKDF2_ROUNDS: u32 = 100_000;

/// Minimum accepted password length in Unicode scalar values.
pub const MIN_PASSWORD_CHARS: usize = 8;

/// Maximum accepted password length in Unicode scalar values.
pub const MAX_PASSWORD_CHARS: usize = 256;

/// Canonical encoded scheme prefix for PBKDF2-HMAC-SHA256 password hashes.
pub const PASSWORD_SCHEME_PREFIX: &str = "pbkdf2-sha256";

const MAX_PBKDF2_ROUNDS: u32 = 2_000_000;
const SALT_LEN: usize = 16;
const DERIVED_KEY_LEN: usize = 32;
const SESSION_SECRET_LEN: usize = 32;
const HMAC_TAG_LEN: usize = 32;
const MAX_TOKEN_BYTES: usize = 4096;
const MAX_USER_ID_CHARS: usize = 128;
const SESSION_MAC_DOMAIN: &[u8] = b"workdeck-session-v1:";

type HmacSha256 = Hmac<Sha256>;

/// Constant-time PBKDF2-HMAC-SHA256 password hashing and verification helper.
///
/// Encoded password hashes follow the compact four-field format:
/// `"pbkdf2-sha256$<rounds>$<salt_b64>$<hash_b64>"` using unpadded Base64URL encoding.
#[derive(Debug, Default, Clone, Copy)]
pub struct PasswordHasher;

impl PasswordHasher {
    /// Hashes `password` using [`DEFAULT_PBKDF2_ROUNDS`] (`100_000`) iterations and a
    /// fresh 16-byte `OsRng` salt.
    ///
    /// # Errors
    ///
    /// Returns [`StorageError::InvalidCredential`] if `password` fails length (`8..=256` chars)
    /// or contains NUL bytes.
    pub fn hash_password(password: &str) -> Result<String, StorageError> {
        Self::hash_password_with_rounds(password, DEFAULT_PBKDF2_ROUNDS)
    }

    /// Hashes `password` with an explicit PBKDF2 iteration count and a fresh 16-byte `OsRng` salt.
    ///
    /// Primarily useful for fast deterministic tests; production callers should prefer
    /// [`PasswordHasher::hash_password`].
    ///
    /// # Errors
    ///
    /// Returns [`StorageError::InvalidCredential`] if `password` violates length/NUL rules
    /// or `rounds` is `0` or exceeds `2_000_000`.
    pub fn hash_password_with_rounds(password: &str, rounds: u32) -> Result<String, StorageError> {
        validate_new_password(password)?;
        validate_rounds(rounds)?;

        let mut salt = Zeroizing::new([0u8; SALT_LEN]);
        OsRng.fill_bytes(salt.as_mut());

        let mut derived = Zeroizing::new([0u8; DERIVED_KEY_LEN]);
        pbkdf2_hmac::<Sha256>(
            password.as_bytes(),
            salt.as_slice(),
            rounds,
            derived.as_mut(),
        );

        let salt_b64 = Zeroizing::new(URL_SAFE_NO_PAD.encode(salt.as_slice()));
        let hash_b64 = Zeroizing::new(URL_SAFE_NO_PAD.encode(derived.as_slice()));

        Ok(format!(
            "{PASSWORD_SCHEME_PREFIX}${rounds}${}${}",
            salt_b64.as_str(),
            hash_b64.as_str()
        ))
    }

    /// Verifies `password` against `stored_hash` in constant time.
    ///
    /// Never panics on malformed `stored_hash` inputs; malformed hashes return
    /// `Err(StorageError::InvalidCredential)` whereas valid hashes that do not match
    /// `password` return `Ok(false)`.
    ///
    /// # Errors
    ///
    /// Returns [`StorageError::InvalidCredential`] if `stored_hash` is malformed, uses an
    /// unsupported scheme, has an out-of-range round count, or has invalid Base64/lengths.
    pub fn verify_password(password: &str, stored_hash: &str) -> Result<bool, StorageError> {
        let mut parts = stored_hash.split('$');
        let (Some(scheme), Some(rounds_str), Some(salt_b64), Some(hash_b64), None) = (
            parts.next(),
            parts.next(),
            parts.next(),
            parts.next(),
            parts.next(),
        ) else {
            return Err(StorageError::InvalidCredential(
                "malformed password hash format".to_owned(),
            ));
        };

        if scheme != PASSWORD_SCHEME_PREFIX {
            return Err(StorageError::InvalidCredential(
                "unsupported password hash scheme".to_owned(),
            ));
        }

        let rounds: u32 = rounds_str.parse().map_err(|_| {
            StorageError::InvalidCredential("invalid PBKDF2 iteration count".to_owned())
        })?;
        validate_rounds(rounds)?;

        let salt =
            Zeroizing::new(URL_SAFE_NO_PAD.decode(salt_b64).map_err(|_| {
                StorageError::InvalidCredential("invalid salt encoding".to_owned())
            })?);
        if salt.len() != SALT_LEN {
            return Err(StorageError::InvalidCredential(
                "invalid salt length".to_owned(),
            ));
        }

        let expected =
            Zeroizing::new(URL_SAFE_NO_PAD.decode(hash_b64).map_err(|_| {
                StorageError::InvalidCredential("invalid hash encoding".to_owned())
            })?);
        if expected.len() != DERIVED_KEY_LEN {
            return Err(StorageError::InvalidCredential(
                "invalid derived key length".to_owned(),
            ));
        }

        // Reject absurdly long candidate inputs without burning CPU, while still allowing
        // normal mismatched passwords (including short ones) to go through PBKDF2 cleanly.
        if password.contains('\0') || password.chars().count() > MAX_PASSWORD_CHARS {
            return Ok(false);
        }

        let mut derived = Zeroizing::new([0u8; DERIVED_KEY_LEN]);
        pbkdf2_hmac::<Sha256>(
            password.as_bytes(),
            salt.as_slice(),
            rounds,
            derived.as_mut(),
        );

        Ok(bool::from(derived.as_slice().ct_eq(expected.as_slice())))
    }
}

fn validate_new_password(password: &str) -> Result<(), StorageError> {
    if password.contains('\0') {
        return Err(StorageError::InvalidCredential(
            "password must not contain NUL bytes".to_owned(),
        ));
    }
    let char_count = password.chars().count();
    if char_count < MIN_PASSWORD_CHARS {
        return Err(StorageError::InvalidCredential(format!(
            "password must be at least {MIN_PASSWORD_CHARS} characters"
        )));
    }
    if char_count > MAX_PASSWORD_CHARS {
        return Err(StorageError::InvalidCredential(format!(
            "password must not exceed {MAX_PASSWORD_CHARS} characters"
        )));
    }
    Ok(())
}

fn validate_rounds(rounds: u32) -> Result<(), StorageError> {
    if rounds == 0 || rounds > MAX_PBKDF2_ROUNDS {
        return Err(StorageError::InvalidCredential(format!(
            "PBKDF2 rounds must be in 1..={MAX_PBKDF2_ROUNDS}"
        )));
    }
    Ok(())
}

/// 256-bit symmetric HMAC-SHA256 signing key for session cookies.
///
/// Key bytes are automatically wiped from memory on drop via `zeroize` and are always
/// redacted in [`fmt::Debug`] output.
#[derive(Zeroize, ZeroizeOnDrop)]
pub struct SessionSecret {
    key: [u8; SESSION_SECRET_LEN],
}

impl fmt::Debug for SessionSecret {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("SessionSecret([REDACTED])")
    }
}

impl SessionSecret {
    /// Generates a cryptographically random 32-byte session secret from `OsRng`.
    #[must_use]
    pub fn generate() -> Self {
        let mut key = [0u8; SESSION_SECRET_LEN];
        OsRng.fill_bytes(&mut key);
        Self { key }
    }

    /// Constructs a [`SessionSecret`] from raw 32-byte key material, rejecting an all-zero key.
    ///
    /// # Errors
    ///
    /// Returns [`StorageError::InvalidCredential`] if all bytes are zero.
    pub fn try_from_bytes(bytes: [u8; SESSION_SECRET_LEN]) -> Result<Self, StorageError> {
        if is_all_zero(&bytes) {
            return Err(StorageError::InvalidCredential(
                "session secret must not be all zeroes".to_owned(),
            ));
        }
        Ok(Self { key: bytes })
    }

    /// Loads an existing 32-byte secret key from `path`, or atomically generates and persists
    /// a new one with Unix `0600` permissions so active user sessions survive server restarts.
    ///
    /// # Errors
    ///
    /// Returns [`StorageError::CorruptSnapshot`] if `path` exists with an invalid length or
    /// all-zero content, [`StorageError::LockTimeout`] if key creation lock acquisition fails,
    /// or [`StorageError::Io`] on filesystem errors.
    pub fn load_or_create(path: &Path) -> Result<Self, StorageError> {
        if let Some(secret) = try_read_secret_file(path)? {
            return Ok(secret);
        }

        let lock_path = key_lock_path(path);
        let _lock = FileLockGuard::acquire(lock_path, DEFAULT_LOCK_TIMEOUT)?;

        // Re-check under the lock in case another process just created the key file.
        if let Some(secret) = try_read_secret_file(path)? {
            return Ok(secret);
        }

        let secret = Self::generate();
        atomic_write_file(path, &secret.key)?;
        Ok(secret)
    }

    pub(crate) fn as_bytes(&self) -> &[u8; SESSION_SECRET_LEN] {
        &self.key
    }
}

fn try_read_secret_file(path: &Path) -> Result<Option<SessionSecret>, StorageError> {
    let raw = match fs::read(path) {
        Ok(bytes) => Zeroizing::new(bytes),
        Err(err) if err.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(err) => return Err(StorageError::Io(err)),
    };

    if raw.len() != SESSION_SECRET_LEN {
        return Err(StorageError::CorruptSnapshot(format!(
            "session key file {} must be exactly {SESSION_SECRET_LEN} bytes",
            path.display()
        )));
    }

    let mut key = Zeroizing::new([0u8; SESSION_SECRET_LEN]);
    key.copy_from_slice(raw.as_slice());
    if is_all_zero(key.as_slice()) {
        return Err(StorageError::CorruptSnapshot(format!(
            "session key file {} contains all zeroes",
            path.display()
        )));
    }

    let secret = SessionSecret { key: *key };
    Ok(Some(secret))
}

fn key_lock_path(path: &Path) -> PathBuf {
    let base = path
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or("session.key");
    let lock_name = format!(".{base}.lock");
    match path.parent() {
        Some(parent) if !parent.as_os_str().is_empty() => parent.join(lock_name),
        _ => PathBuf::from(lock_name),
    }
}

fn is_all_zero(bytes: &[u8]) -> bool {
    let zero = [0u8; SESSION_SECRET_LEN];
    if bytes.len() != zero.len() {
        return bytes.iter().all(|&b| b == 0);
    }
    bool::from(bytes.ct_eq(&zero))
}

/// Authenticated claims embedded inside an HMAC-SHA256 session cookie token.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SessionClaims {
    /// Unique opaque session identifier (UUID v4) used for revocation.
    pub session_id: String,
    /// Authenticated user identifier.
    pub user_id: String,
    /// Unix timestamp (seconds) when the session was issued.
    pub issued_at: i64,
    /// Unix timestamp (seconds) when the session expires.
    pub expires_at: i64,
}

/// Authority that issues, verifies, and revokes tamper-proof HMAC-SHA256 session tokens.
///
/// Tokens use the compact, post-quantum-safe symmetric wire format
/// `<payload_b64>.<hmac_sha256_b64>` (unpadded Base64URL).
pub struct SessionAuthority {
    secret: SessionSecret,
    revoked: RwLock<HashSet<String>>,
}

impl fmt::Debug for SessionAuthority {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let revoked_count = self
            .revoked
            .read()
            .map_or_else(|poisoned| poisoned.into_inner().len(), |guard| guard.len());
        f.debug_struct("SessionAuthority")
            .field("secret", &"[REDACTED]")
            .field("revoked_count", &revoked_count)
            .finish()
    }
}

impl SessionAuthority {
    /// Creates a new [`SessionAuthority`] backed by `secret`.
    #[must_use]
    pub fn new(secret: SessionSecret) -> Self {
        Self {
            secret,
            revoked: RwLock::new(HashSet::new()),
        }
    }

    /// Loads or creates a persistent [`SessionSecret`] at `path` and constructs a [`SessionAuthority`].
    ///
    /// # Errors
    ///
    /// Propagates errors from [`SessionSecret::load_or_create`].
    pub fn from_key_file(path: &Path) -> Result<Self, StorageError> {
        let secret = SessionSecret::load_or_create(path)?;
        Ok(Self::new(secret))
    }

    /// Issues a signed session token for `user_id` valid for `ttl_secs` seconds from now.
    ///
    /// Returns `(token, claims)` where `token` has the format `<payload_b64>.<hmac_sha256_b64>`.
    ///
    /// # Errors
    ///
    /// Returns [`StorageError::InvalidIdentifier`] if `user_id` is empty/control-containing/too long,
    /// or [`StorageError::InvalidCredential`] if `ttl_secs <= 0` or timestamp addition overflows.
    pub fn issue(
        &self,
        user_id: &str,
        ttl_secs: i64,
    ) -> Result<(String, SessionClaims), StorageError> {
        self.issue_at(user_id, ttl_secs, Utc::now().timestamp())
    }

    /// Issues a signed session token anchored at an explicit Unix timestamp `now_unix`.
    ///
    /// # Errors
    ///
    /// Returns [`StorageError::InvalidIdentifier`] for invalid `user_id` or
    /// [`StorageError::InvalidCredential`] for non-positive/overflowing `ttl_secs`.
    pub fn issue_at(
        &self,
        user_id: &str,
        ttl_secs: i64,
        now_unix: i64,
    ) -> Result<(String, SessionClaims), StorageError> {
        validate_user_id(user_id)?;
        if ttl_secs <= 0 {
            return Err(StorageError::InvalidCredential(
                "session TTL must be positive".to_owned(),
            ));
        }
        let expires_at = now_unix.checked_add(ttl_secs).ok_or_else(|| {
            StorageError::InvalidCredential("session expiry timestamp overflow".to_owned())
        })?;

        let claims = SessionClaims {
            session_id: Uuid::new_v4().to_string(),
            user_id: user_id.to_owned(),
            issued_at: now_unix,
            expires_at,
        };

        let payload_json = serde_json::to_vec(&claims)?;
        let payload_b64 = URL_SAFE_NO_PAD.encode(&payload_json);
        let tag = self.compute_mac(&payload_b64)?;
        let tag_b64 = URL_SAFE_NO_PAD.encode(tag.as_slice());

        Ok((format!("{payload_b64}.{tag_b64}"), claims))
    }

    /// Verifies `token` at Unix timestamp `now_unix`, checking constant-time HMAC-SHA256 tag,
    /// claim integrity, revocation status, and expiration.
    ///
    /// # Errors
    ///
    /// Returns [`StorageError::SessionInvalid`] if the token is malformed, fails constant-time
    /// signature verification, or has been revoked; returns [`StorageError::SessionExpired`]
    /// if `now_unix >= claims.expires_at`.
    pub fn verify(&self, token: &str, now_unix: i64) -> Result<SessionClaims, StorageError> {
        if token.is_empty() || token.len() > MAX_TOKEN_BYTES {
            return Err(StorageError::SessionInvalid(
                "malformed session token length".to_owned(),
            ));
        }

        let Some((payload_b64, tag_b64)) = token.split_once('.') else {
            return Err(StorageError::SessionInvalid(
                "malformed session token structure".to_owned(),
            ));
        };
        if payload_b64.is_empty() || tag_b64.is_empty() || tag_b64.contains('.') {
            return Err(StorageError::SessionInvalid(
                "malformed session token segments".to_owned(),
            ));
        }

        let provided_tag = URL_SAFE_NO_PAD.decode(tag_b64).map_err(|_| {
            StorageError::SessionInvalid("invalid session signature encoding".to_owned())
        })?;
        if provided_tag.len() != HMAC_TAG_LEN {
            return Err(StorageError::SessionInvalid(
                "invalid session signature length".to_owned(),
            ));
        }

        // Authenticate the payload BEFORE parsing untrusted JSON.
        let expected_tag = self.compute_mac(payload_b64)?;
        if !bool::from(expected_tag.as_slice().ct_eq(provided_tag.as_slice())) {
            return Err(StorageError::SessionInvalid(
                "invalid session signature".to_owned(),
            ));
        }

        let payload_bytes = URL_SAFE_NO_PAD.decode(payload_b64).map_err(|_| {
            StorageError::SessionInvalid("invalid session payload encoding".to_owned())
        })?;
        let claims: SessionClaims = serde_json::from_slice(&payload_bytes)
            .map_err(|_| StorageError::SessionInvalid("malformed session payload".to_owned()))?;

        if claims.session_id.trim().is_empty()
            || claims.user_id.trim().is_empty()
            || claims.expires_at < claims.issued_at
        {
            return Err(StorageError::SessionInvalid(
                "invalid session claims".to_owned(),
            ));
        }

        if self.is_revoked(&claims.session_id) {
            return Err(StorageError::SessionInvalid(
                "session has been revoked".to_owned(),
            ));
        }

        if now_unix >= claims.expires_at {
            return Err(StorageError::SessionExpired);
        }

        Ok(claims)
    }

    /// Marks `session_id` as revoked so future [`SessionAuthority::verify`] calls reject it.
    pub fn revoke(&self, session_id: &str) {
        if session_id.trim().is_empty() {
            return;
        }
        let mut guard = self
            .revoked
            .write()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        guard.insert(session_id.to_owned());
    }

    /// Returns `true` if `session_id` is currently in the revocation set.
    #[must_use]
    pub fn is_revoked(&self, session_id: &str) -> bool {
        let guard = self
            .revoked
            .read()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        guard.contains(session_id)
    }

    fn compute_mac(
        &self,
        payload_b64: &str,
    ) -> Result<Zeroizing<[u8; HMAC_TAG_LEN]>, StorageError> {
        let mut mac = HmacSha256::new_from_slice(self.secret.as_bytes()).map_err(|_| {
            StorageError::InvalidCredential("invalid HMAC session key length".to_owned())
        })?;
        mac.update(SESSION_MAC_DOMAIN);
        mac.update(payload_b64.as_bytes());
        let finalized = mac.finalize().into_bytes();
        let mut out = Zeroizing::new([0u8; HMAC_TAG_LEN]);
        out.copy_from_slice(finalized.as_slice());
        Ok(out)
    }
}

fn validate_user_id(user_id: &str) -> Result<(), StorageError> {
    if user_id.trim().is_empty() {
        return Err(StorageError::InvalidIdentifier(
            "user_id must not be empty".to_owned(),
        ));
    }
    if user_id.chars().count() > MAX_USER_ID_CHARS {
        return Err(StorageError::InvalidIdentifier(format!(
            "user_id must not exceed {MAX_USER_ID_CHARS} characters"
        )));
    }
    if user_id.chars().any(char::is_control) {
        return Err(StorageError::InvalidIdentifier(
            "user_id must not contain control characters".to_owned(),
        ));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::TempTestDir;

    #[test]
    fn password_hash_default_format_and_verify() -> Result<(), Box<dyn std::error::Error>> {
        let h1 = PasswordHasher::hash_password("workdeck-s3cret!")?;
        let h2 = PasswordHasher::hash_password("workdeck-s3cret!")?;

        assert_ne!(
            h1, h2,
            "fresh OsRng salts must yield unique password hashes"
        );

        let parts: Vec<&str> = h1.split('$').collect();
        assert_eq!(parts.len(), 4);
        assert_eq!(parts[0], "pbkdf2-sha256");
        assert_eq!(parts[1], "100000");
        assert_eq!(URL_SAFE_NO_PAD.decode(parts[2])?.len(), 16);
        assert_eq!(URL_SAFE_NO_PAD.decode(parts[3])?.len(), 32);

        assert!(PasswordHasher::verify_password("workdeck-s3cret!", &h1)?);
        assert!(PasswordHasher::verify_password("workdeck-s3cret!", &h2)?);
        assert!(!PasswordHasher::verify_password("workdeck-s3cret?", &h1)?);
        assert!(!PasswordHasher::verify_password("short", &h1)?);
        Ok(())
    }

    #[test]
    fn password_hash_validation_and_malformed_hashes_never_panic(
    ) -> Result<(), Box<dyn std::error::Error>> {
        assert!(matches!(
            PasswordHasher::hash_password_with_rounds("short7!", 1_000),
            Err(StorageError::InvalidCredential(_))
        ));
        let too_long = "a".repeat(MAX_PASSWORD_CHARS + 1);
        assert!(matches!(
            PasswordHasher::hash_password_with_rounds(&too_long, 1_000),
            Err(StorageError::InvalidCredential(_))
        ));
        assert!(matches!(
            PasswordHasher::hash_password_with_rounds("has\0null-byte", 1_000),
            Err(StorageError::InvalidCredential(_))
        ));
        assert!(matches!(
            PasswordHasher::hash_password_with_rounds("valid-pass-123", 0),
            Err(StorageError::InvalidCredential(_))
        ));
        assert!(matches!(
            PasswordHasher::hash_password_with_rounds("valid-pass-123", 2_000_001),
            Err(StorageError::InvalidCredential(_))
        ));

        let valid = PasswordHasher::hash_password_with_rounds("valid-pass-123", 1_000)?;
        assert!(PasswordHasher::verify_password("valid-pass-123", &valid)?);
        assert!(!PasswordHasher::verify_password(&too_long, &valid)?);
        assert!(!PasswordHasher::verify_password("valid\0pass", &valid)?);

        let malformed_inputs = [
            "",
            "pbkdf2-sha256",
            "argon2id$1000$AAAA$BBBB",
            "pbkdf2-sha256$notanumber$AAAA$BBBB",
            "pbkdf2-sha256$0$AAAA$BBBB",
            "pbkdf2-sha256$99999999$AAAA$BBBB",
            "pbkdf2-sha256$1000$!!!bad-b64!!!$AAAA",
            "pbkdf2-sha256$1000$AAAA$BBBB",
            "pbkdf2-sha256$1000$AAAAAAAAAAAAAAAAAAAAAA$BBBB$extra",
        ];
        for bad in malformed_inputs {
            assert!(
                matches!(
                    PasswordHasher::verify_password("valid-pass-123", bad),
                    Err(StorageError::InvalidCredential(_))
                ),
                "malformed hash must return InvalidCredential: {bad}"
            );
        }
        Ok(())
    }

    #[test]
    fn session_secret_load_or_create_persists_across_restarts(
    ) -> Result<(), Box<dyn std::error::Error>> {
        let dir = TempTestDir::new("session-key")?;
        let key_path = dir.path().join("nested").join("session.key");

        let auth_before = SessionAuthority::from_key_file(&key_path)?;
        let (token, claims) = auth_before.issue_at("alice@example.com", 3600, 1_700_000_000)?;

        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = fs::metadata(&key_path)?.permissions().mode() & 0o777;
            assert_eq!(mode, 0o600, "session.key must be created with 0600 mode");
        }

        // Simulate server restart loading the same persisted secret key.
        let auth_after = SessionAuthority::from_key_file(&key_path)?;
        let verified = auth_after.verify(&token, 1_700_000_500)?;
        assert_eq!(verified, claims);

        // Corrupt key length and all-zero key files must be rejected.
        let short_key = dir.path().join("short.key");
        fs::write(&short_key, b"too-short")?;
        assert!(matches!(
            SessionSecret::load_or_create(&short_key),
            Err(StorageError::CorruptSnapshot(_))
        ));

        let zero_key = dir.path().join("zero.key");
        fs::write(&zero_key, [0u8; 32])?;
        assert!(matches!(
            SessionSecret::load_or_create(&zero_key),
            Err(StorageError::CorruptSnapshot(_))
        ));

        assert!(matches!(
            SessionSecret::try_from_bytes([0u8; 32]),
            Err(StorageError::InvalidCredential(_))
        ));
        Ok(())
    }

    #[test]
    fn session_authority_issue_verify_tamper_expiry_and_revoke(
    ) -> Result<(), Box<dyn std::error::Error>> {
        let authority = SessionAuthority::new(SessionSecret::generate());
        let now = 1_700_000_000i64;
        let (token, claims) = authority.issue_at("alice@example.com", 120, now)?;

        assert_eq!(claims.user_id, "alice@example.com");
        assert_eq!(claims.issued_at, now);
        assert_eq!(claims.expires_at, now + 120);
        assert_eq!(token.split('.').count(), 2);

        // Valid verification before expiry.
        assert_eq!(authority.verify(&token, now + 119)?, claims);

        // Expiry at and after `expires_at`.
        assert!(matches!(
            authority.verify(&token, now + 120),
            Err(StorageError::SessionExpired)
        ));
        assert!(matches!(
            authority.verify(&token, now + 500),
            Err(StorageError::SessionExpired)
        ));

        // Tampering payload or signature fails verification.
        let (payload_b64, tag_b64) = token
            .split_once('.')
            .ok_or_else(|| StorageError::SessionInvalid("missing dot".to_owned()))?;
        let mut tampered_payload = payload_b64.as_bytes().to_vec();
        tampered_payload[0] = if tampered_payload[0] == b'A' {
            b'B'
        } else {
            b'A'
        };
        let tampered_payload_token = format!("{}.{tag_b64}", String::from_utf8(tampered_payload)?);
        assert!(matches!(
            authority.verify(&tampered_payload_token, now + 10),
            Err(StorageError::SessionInvalid(_))
        ));

        let mut tampered_tag = tag_b64.as_bytes().to_vec();
        tampered_tag[0] = if tampered_tag[0] == b'A' { b'B' } else { b'A' };
        let tampered_tag_token = format!("{payload_b64}.{}", String::from_utf8(tampered_tag)?);
        assert!(matches!(
            authority.verify(&tampered_tag_token, now + 10),
            Err(StorageError::SessionInvalid(_))
        ));

        // Token signed by another key fails verification.
        let other = SessionAuthority::new(SessionSecret::generate());
        assert!(matches!(
            other.verify(&token, now + 10),
            Err(StorageError::SessionInvalid(_))
        ));

        // Malformed tokens fail cleanly.
        for bad in ["", "nodot", "a.b.c", ".tag", "payload.", "a.!!!"] {
            assert!(matches!(
                authority.verify(bad, now + 10),
                Err(StorageError::SessionInvalid(_))
            ));
        }

        // Revocation rejects previously valid token.
        assert!(!authority.is_revoked(&claims.session_id));
        authority.revoke(&claims.session_id);
        assert!(authority.is_revoked(&claims.session_id));
        assert!(matches!(
            authority.verify(&token, now + 10),
            Err(StorageError::SessionInvalid(_))
        ));

        // Invalid issue parameters.
        assert!(matches!(
            authority.issue_at("", 60, now),
            Err(StorageError::InvalidIdentifier(_))
        ));
        assert!(matches!(
            authority.issue_at("alice@example.com", 0, now),
            Err(StorageError::InvalidCredential(_))
        ));
        Ok(())
    }

    #[test]
    fn session_debug_redacts_secrets_and_tokens() -> Result<(), Box<dyn std::error::Error>> {
        let raw_bytes = [0x5Au8; 32];
        let hex_needle = hex::encode(raw_bytes);
        let b64_needle = URL_SAFE_NO_PAD.encode(raw_bytes);

        let secret = SessionSecret::try_from_bytes(raw_bytes)?;
        let secret_dbg = format!("{secret:?}");
        assert!(secret_dbg.contains("[REDACTED]"));
        assert!(!secret_dbg.contains(&hex_needle));
        assert!(!secret_dbg.contains(&b64_needle));
        assert!(!secret_dbg.contains("90")); // 0x5A decimal

        let authority = SessionAuthority::new(secret);
        let (token, claims) = authority.issue_at("alice@example.com", 600, 1_700_000_000)?;
        authority.revoke(&claims.session_id);

        let auth_dbg = format!("{authority:?}");
        assert!(auth_dbg.contains("[REDACTED]"));
        assert!(!auth_dbg.contains(&hex_needle));
        assert!(!auth_dbg.contains(&b64_needle));
        assert!(!auth_dbg.contains(&token));
        assert!(!auth_dbg.contains(&claims.session_id));
        Ok(())
    }

    #[test]
    fn session_secret_load_or_create_concurrent_init_converges(
    ) -> Result<(), Box<dyn std::error::Error>> {
        let dir = TempTestDir::new("session-key-race")?;
        let key_path = dir.path().join("session.key");

        let mut handles = Vec::new();
        for idx in 0..8usize {
            let path_cloned = key_path.clone();
            handles.push(std::thread::spawn(
                move || -> Result<String, StorageError> {
                    let auth = SessionAuthority::from_key_file(&path_cloned)?;
                    let (tok, _) =
                        auth.issue_at(&format!("user-{idx}@example.com"), 600, 1_700_000_000)?;
                    Ok(tok)
                },
            ));
        }

        let mut tokens = Vec::new();
        for handle in handles {
            let tok = handle
                .join()
                .map_err(|_| StorageError::CorruptSnapshot("worker panicked".to_owned()))??;
            tokens.push(tok);
        }

        // Every concurrently created authority must have converged on the exact same key.
        let verifier = SessionAuthority::from_key_file(&key_path)?;
        for (idx, tok) in tokens.iter().enumerate() {
            let verified = verifier.verify(tok, 1_700_000_010)?;
            assert_eq!(verified.user_id, format!("user-{idx}@example.com"));
        }
        Ok(())
    }
}

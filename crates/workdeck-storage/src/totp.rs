//! Clean-room pure-Rust RFC 6238 TOTP (HMAC-SHA1), RFC 4648 Base32 codec,
//! `otpauth://` provisioning URIs, and single-use SHA-256 recovery codes.

use std::fmt;

use hmac::{Hmac, Mac};
use rand::rngs::OsRng;
use rand::RngCore;
use sha1::Sha1;
use sha2::{Digest, Sha256};
use subtle::{Choice, ConstantTimeEq};
use zeroize::{Zeroize, ZeroizeOnDrop, Zeroizing};

use crate::error::StorageError;

/// Length of an RFC 4226 / RFC 6238 HMAC-SHA1 TOTP shared secret in bytes (160 bits).
pub const TOTP_SECRET_BYTES: usize = 20;

/// Number of decimal digits in a generated TOTP code.
pub const TOTP_DIGITS: u32 = 6;

/// Standard TOTP time-step period in seconds (RFC 6238).
pub const TOTP_PERIOD_SECS: u64 = 30;

const TOTP_MODULO: u32 = 1_000_000;
const MAX_TOTP_SKEW_STEPS: u64 = 60;
const RECOVERY_CODE_HALF_LEN: usize = 4;

const BASE32_ALPHABET: &[u8; 32] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZ234567";
// Unambiguous 32-symbol alphabet (omits visually ambiguous 0/O and 1/I) for unbiased 5-bit sampling.
const RECOVERY_ALPHABET: &[u8; 32] = b"ABCDEFGHJKLMNPQRSTUVWXYZ23456789";

type HmacSha1 = Hmac<Sha1>;

/// 160-bit TOTP shared secret with automatic `zeroize` memory scrubbing and redacted [`fmt::Debug`].
#[derive(Zeroize, ZeroizeOnDrop)]
pub struct TotpSecret {
    bytes: [u8; TOTP_SECRET_BYTES],
}

impl fmt::Debug for TotpSecret {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("TotpSecret([REDACTED])")
    }
}

impl TotpSecret {
    /// Generates a cryptographically random 20-byte (160-bit) TOTP secret using `OsRng`.
    #[must_use]
    pub fn generate() -> Self {
        let mut bytes = [0u8; TOTP_SECRET_BYTES];
        loop {
            OsRng.fill_bytes(&mut bytes);
            if !is_all_zero(&bytes) {
                return Self { bytes };
            }
        }
    }

    /// Constructs a [`TotpSecret`] from raw 20-byte key material, rejecting an all-zero secret.
    ///
    /// # Errors
    ///
    /// Returns [`StorageError::InvalidCredential`] if all 20 bytes are zero.
    pub fn try_from_bytes(bytes: [u8; TOTP_SECRET_BYTES]) -> Result<Self, StorageError> {
        if is_all_zero(&bytes) {
            return Err(StorageError::InvalidCredential(
                "TOTP secret must not be all zeroes".to_owned(),
            ));
        }
        Ok(Self { bytes })
    }

    /// Decodes a 20-byte TOTP secret from RFC 4648 Base32 (case-insensitive, ignoring spaces and hyphens).
    ///
    /// # Errors
    ///
    /// Returns [`StorageError::InvalidCredential`] if `encoded` is invalid Base32, does not
    /// decode to exactly 20 bytes, or decodes to all zeroes.
    pub fn from_base32(encoded: &str) -> Result<Self, StorageError> {
        let decoded = Zeroizing::new(base32_decode(encoded)?);
        let Ok(bytes) = <[u8; TOTP_SECRET_BYTES]>::try_from(decoded.as_slice()) else {
            return Err(StorageError::InvalidCredential(format!(
                "TOTP secret must decode to exactly {TOTP_SECRET_BYTES} bytes, got {}",
                decoded.len()
            )));
        };
        Self::try_from_bytes(bytes)
    }

    /// Encodes the secret as unpadded uppercase RFC 4648 Base32 wrapped in [`Zeroizing`].
    #[must_use]
    pub fn to_base32(&self) -> Zeroizing<String> {
        Zeroizing::new(base32_encode(&self.bytes))
    }

    /// Exposes the raw 20-byte secret key material.
    #[must_use]
    pub fn as_bytes(&self) -> &[u8; TOTP_SECRET_BYTES] {
        &self.bytes
    }
}

/// Encodes `data` into uppercase RFC 4648 Base32 (`A-Z`, `2-7`) with no `=` padding.
#[must_use]
pub fn base32_encode(data: &[u8]) -> String {
    if data.is_empty() {
        return String::new();
    }

    let out_len = (data.len().saturating_mul(8)).div_ceil(5);
    let mut out = String::with_capacity(out_len);
    let mut buffer: u32 = 0;
    let mut bits: u32 = 0;

    for &byte in data {
        buffer = (buffer << 8) | u32::from(byte);
        bits += 8;
        while bits >= 5 {
            bits -= 5;
            let idx = usize::from(((buffer >> bits) & 0x1F) as u8);
            out.push(char::from(BASE32_ALPHABET[idx]));
        }
    }

    if bits > 0 {
        let idx = usize::from(((buffer << (5 - bits)) & 0x1F) as u8);
        out.push(char::from(BASE32_ALPHABET[idx]));
    }

    out
}

/// Decodes RFC 4648 Base32 text into raw bytes.
///
/// Decoding is case-insensitive (`A-Z`, `a-z`, `2-7`), ignores spaces and hyphens, and accepts
/// optional trailing `=` padding. Invalid characters, mid-string padding, impossible symbol
/// counts, or non-zero trailing padding bits return [`StorageError::InvalidCredential`].
///
/// # Errors
///
/// Returns [`StorageError::InvalidCredential`] on malformed Base32 input.
pub fn base32_decode(input: &str) -> Result<Vec<u8>, StorageError> {
    let mut out = Vec::with_capacity((input.len().saturating_mul(5)) / 8);
    let mut buffer: u32 = 0;
    let mut bits: u32 = 0;
    let mut saw_padding = false;

    for byte in input.bytes() {
        if matches!(byte, b' ' | b'-') {
            continue;
        }
        if byte == b'=' {
            saw_padding = true;
            continue;
        }
        if saw_padding {
            return Err(StorageError::InvalidCredential(
                "unexpected data after Base32 '=' padding".to_owned(),
            ));
        }

        let val: u32 = match byte {
            b'A'..=b'Z' => u32::from(byte - b'A'),
            b'a'..=b'z' => u32::from(byte - b'a'),
            b'2'..=b'7' => u32::from(byte - b'2' + 26),
            _ => {
                return Err(StorageError::InvalidCredential(
                    "invalid Base32 character".to_owned(),
                ));
            }
        };

        buffer = (buffer << 5) | val;
        bits += 5;
        if bits >= 8 {
            bits -= 8;
            out.push(((buffer >> bits) & 0xFF) as u8);
        }
    }

    if bits >= 5 {
        return Err(StorageError::InvalidCredential(
            "truncated Base32 symbol sequence".to_owned(),
        ));
    }
    if bits > 0 && (buffer & ((1u32 << bits) - 1)) != 0 {
        return Err(StorageError::InvalidCredential(
            "non-zero trailing bits in Base32 input".to_owned(),
        ));
    }

    Ok(out)
}

/// Generates a zero-padded 6-digit RFC 6238 TOTP code (HMAC-SHA1, 30-second period) at `unix_secs`.
///
/// # Errors
///
/// Returns [`StorageError::InvalidCredential`] if HMAC initialization or truncation fails.
pub fn generate_totp_code(secret: &TotpSecret, unix_secs: u64) -> Result<String, StorageError> {
    let step = unix_secs / TOTP_PERIOD_SECS;
    generate_totp_for_step(secret, step)
}

/// Verifies a 6-digit TOTP `code` against `secret` at `unix_secs`, allowing `±skew_steps`
/// 30-second windows (clamped to at most 60 steps).
///
/// Compares candidate digits across the full skew window in constant time using
/// [`subtle::ConstantTimeEq`] without leaking which step matched.
#[must_use]
pub fn verify_totp_code(secret: &TotpSecret, code: &str, unix_secs: u64, skew_steps: u64) -> bool {
    let trimmed = code.trim();
    if trimmed.len() != usize::try_from(TOTP_DIGITS).unwrap_or(6)
        || !trimmed.bytes().all(|b| b.is_ascii_digit())
    {
        return false;
    }

    let clamped_skew = skew_steps.min(MAX_TOTP_SKEW_STEPS);
    let center_step = unix_secs / TOTP_PERIOD_SECS;
    let start_step = center_step.saturating_sub(clamped_skew);
    let end_step = center_step.saturating_add(clamped_skew);

    let mut matched = Choice::from(0u8);
    for step in start_step..=end_step {
        if let Ok(expected) = generate_totp_for_step(secret, step) {
            matched |= expected.as_bytes().ct_eq(trimmed.as_bytes());
        }
    }

    bool::from(matched)
}

/// Builds a standard RFC 6238 / Key-URI `otpauth://` provisioning URI with percent-encoded
/// `issuer` and `account` labels:
///
/// `otpauth://totp/<issuer>:<account>?secret=<B32>&issuer=<issuer>&algorithm=SHA1&digits=6&period=30`
#[must_use]
pub fn build_otpauth_uri(issuer: &str, account: &str, secret: &TotpSecret) -> Zeroizing<String> {
    let enc_issuer = percent_encode_uri_component(issuer);
    let enc_account = percent_encode_uri_component(account);
    let secret_b32 = secret.to_base32();

    Zeroizing::new(format!(
        "otpauth://totp/{enc_issuer}:{enc_account}?secret={}&issuer={enc_issuer}&algorithm=SHA1&digits={TOTP_DIGITS}&period={TOTP_PERIOD_SECS}",
        secret_b32.as_str()
    ))
}

/// Generates `count` unique single-use recovery codes formatted as `XXXX-XXXX` using `OsRng`,
/// returning `(plaintext_codes, sha256_hashes)`.
///
/// Store only `sha256_hashes` persistently and display `plaintext_codes` to the user once.
#[must_use]
pub fn generate_recovery_codes(count: usize) -> (Vec<String>, Vec<String>) {
    let mut plaintext_codes = Vec::with_capacity(count);
    let mut hashes = Vec::with_capacity(count);

    while plaintext_codes.len() < count {
        let mut raw = [0u8; RECOVERY_CODE_HALF_LEN * 2];
        OsRng.fill_bytes(&mut raw);

        let mut normalized = String::with_capacity(RECOVERY_CODE_HALF_LEN * 2);
        for byte in raw {
            let idx = usize::from(byte & 0x1F);
            normalized.push(char::from(RECOVERY_ALPHABET[idx]));
        }

        let hash = hash_normalized_recovery_code(&normalized);
        if hashes.contains(&hash) {
            continue;
        }

        let formatted = format!(
            "{}-{}",
            &normalized[..RECOVERY_CODE_HALF_LEN],
            &normalized[RECOVERY_CODE_HALF_LEN..]
        );
        plaintext_codes.push(formatted);
        hashes.push(hash);
    }

    (plaintext_codes, hashes)
}

/// Verifies `candidate` against stored SHA-256 recovery code `hashes`, consuming the matched
/// hash on success so every recovery code can be used at most once.
///
/// Input normalization uppercases ASCII letters and removes hyphens and whitespace before
/// hashing with SHA-256. Every stored hash is checked using constant-time byte comparison.
pub fn verify_and_consume_recovery_code(hashes: &mut Vec<String>, candidate: &str) -> bool {
    let normalized = Zeroizing::new(normalize_recovery_code(candidate));
    if normalized.is_empty() || hashes.is_empty() {
        return false;
    }

    let candidate_hash = Zeroizing::new(hash_normalized_recovery_code(normalized.as_str()));
    let mut matched_index: Option<usize> = None;

    for (idx, stored_hash) in hashes.iter().enumerate() {
        let stored_bytes = stored_hash.as_bytes();
        if stored_bytes.len() == candidate_hash.len()
            && bool::from(stored_bytes.ct_eq(candidate_hash.as_bytes()))
        {
            matched_index = Some(idx);
        }
    }

    if let Some(idx) = matched_index {
        hashes.remove(idx);
        true
    } else {
        false
    }
}

fn generate_totp_for_step(secret: &TotpSecret, step: u64) -> Result<String, StorageError> {
    let mut mac = HmacSha1::new_from_slice(&secret.bytes)
        .map_err(|_| StorageError::InvalidCredential("invalid HMAC-SHA1 key length".to_owned()))?;
    mac.update(&step.to_be_bytes());
    let digest_arr: [u8; 20] = mac.finalize().into_bytes().into();
    let digest = Zeroizing::new(digest_arr);

    let Some(&last_byte) = digest.as_slice().last() else {
        return Err(StorageError::InvalidCredential(
            "empty HMAC-SHA1 digest".to_owned(),
        ));
    };
    let offset = usize::from(last_byte & 0x0F);
    let Some(slice) = digest.as_slice().get(offset..offset + 4) else {
        return Err(StorageError::InvalidCredential(
            "HMAC-SHA1 digest shorter than dynamic truncation window".to_owned(),
        ));
    };
    let Ok([b0, b1, b2, b3]) = <[u8; 4]>::try_from(slice) else {
        return Err(StorageError::InvalidCredential(
            "failed to extract 4-byte dynamic truncation window".to_owned(),
        ));
    };

    let binary = ((u32::from(b0) & 0x7F) << 24)
        | (u32::from(b1) << 16)
        | (u32::from(b2) << 8)
        | u32::from(b3);
    let otp = binary % TOTP_MODULO;
    Ok(format!("{otp:06}"))
}

fn normalize_recovery_code(input: &str) -> String {
    input
        .chars()
        .filter(|ch| !matches!(ch, '-' | ' ' | '\t' | '\r' | '\n'))
        .map(|ch| ch.to_ascii_uppercase())
        .collect()
}

fn hash_normalized_recovery_code(normalized: &str) -> String {
    hex::encode(Sha256::digest(normalized.as_bytes()))
}

fn is_all_zero(bytes: &[u8]) -> bool {
    bytes.iter().fold(0u8, |acc, &b| acc | b) == 0
}

fn percent_encode_uri_component(input: &str) -> String {
    const HEX: &[u8; 16] = b"0123456789ABCDEF";
    let mut out = String::with_capacity(input.len() * 3);
    for &byte in input.as_bytes() {
        if byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'.' | b'_' | b'~') {
            out.push(char::from(byte));
        } else {
            out.push('%');
            out.push(char::from(HEX[usize::from(byte >> 4)]));
            out.push(char::from(HEX[usize::from(byte & 0x0F)]));
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn base32_rfc4648_vectors_roundtrip_and_normalization() -> Result<(), Box<dyn std::error::Error>>
    {
        // RFC 4648 Section 10 test vectors (unpadded).
        let vectors: &[(&[u8], &str)] = &[
            (b"", ""),
            (b"f", "MY"),
            (b"fo", "MZXQ"),
            (b"foo", "MZXW6"),
            (b"foob", "MZXW6YQ"),
            (b"fooba", "MZXW6YTB"),
            (b"foobar", "MZXW6YTBOI"),
            (b"12345678901234567890", "GEZDGNBVGY3TQOJQGEZDGNBVGY3TQOJQ"),
        ];

        for &(raw, expected_b32) in vectors {
            let encoded = base32_encode(raw);
            assert_eq!(encoded, expected_b32);
            assert_eq!(base32_decode(&encoded)?, raw);
        }

        // Case-insensitive decode ignoring spaces, hyphens, and optional trailing '=' padding.
        assert_eq!(
            base32_decode("gezd-gnbv gy3t qojq gezd-gnbv gy3t qojq")?,
            b"12345678901234567890"
        );
        assert_eq!(base32_decode("mzxw6===")?, b"foo");

        // Invalid Base32 inputs rejected cleanly.
        for bad in ["0189", "MZXW6!@#", "A", "MY=MY", "MZ", "MZXW"] {
            assert!(
                matches!(base32_decode(bad), Err(StorageError::InvalidCredential(_))),
                "invalid Base32 input must fail: {bad:?}"
            );
        }
        Ok(())
    }

    #[test]
    fn totp_secret_generate_roundtrip_and_redacted_debug() -> Result<(), Box<dyn std::error::Error>>
    {
        let secret = TotpSecret::generate();
        let b32 = secret.to_base32();
        assert_eq!(b32.len(), 32);
        assert!(b32.bytes().all(|b| matches!(b, b'A'..=b'Z' | b'2'..=b'7')));

        let restored = TotpSecret::from_base32(b32.as_str())?;
        assert_eq!(restored.as_bytes(), secret.as_bytes());

        // Debug output MUST NEVER leak raw bytes or Base32 secret.
        let dbg = format!("{secret:?}");
        assert_eq!(dbg, "TotpSecret([REDACTED])");
        assert!(!dbg.contains(b32.as_str()));

        // All-zero secret and wrong-length Base32 secrets are rejected.
        assert!(matches!(
            TotpSecret::try_from_bytes([0u8; TOTP_SECRET_BYTES]),
            Err(StorageError::InvalidCredential(_))
        ));
        assert!(matches!(
            TotpSecret::from_base32("AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA"),
            Err(StorageError::InvalidCredential(_))
        ));
        assert!(matches!(
            TotpSecret::from_base32("MZXW6YTBOI"),
            Err(StorageError::InvalidCredential(_))
        ));
        Ok(())
    }

    #[test]
    fn rfc6238_sha1_official_test_vectors_and_clock_skew() -> Result<(), Box<dyn std::error::Error>>
    {
        // RFC 6238 Appendix B SHA-1 test secret ("12345678901234567890" ASCII).
        let secret = TotpSecret::from_base32("GEZDGNBVGY3TQOJQGEZDGNBVGY3TQOJQ")?;
        assert_eq!(secret.as_bytes(), b"12345678901234567890");

        let vectors: &[(u64, &str)] = &[
            (59, "287082"),
            (1_111_111_109, "081804"),
            (1_111_111_111, "050471"),
            (1_234_567_890, "005924"),
            (2_000_000_000, "279037"),
            (20_000_000_000, "353130"),
        ];

        for &(unix_secs, expected_code) in vectors {
            let generated = generate_totp_code(&secret, unix_secs)?;
            assert_eq!(generated, expected_code, "mismatch at t={unix_secs}");
            assert!(verify_totp_code(&secret, expected_code, unix_secs, 0));
        }

        // Verify ±1 step clock skew acceptance and ±2 step rejection when skew_steps == 1.
        let base_t = 1_111_111_109u64;
        let prev_code = generate_totp_code(&secret, base_t - TOTP_PERIOD_SECS)?;
        let curr_code = generate_totp_code(&secret, base_t)?;
        let next_code = generate_totp_code(&secret, base_t + TOTP_PERIOD_SECS)?;
        let far_past_code = generate_totp_code(&secret, base_t - 2 * TOTP_PERIOD_SECS)?;
        let far_future_code = generate_totp_code(&secret, base_t + 2 * TOTP_PERIOD_SECS)?;

        assert!(verify_totp_code(&secret, &prev_code, base_t, 1));
        assert!(verify_totp_code(&secret, &curr_code, base_t, 1));
        assert!(verify_totp_code(&secret, &next_code, base_t, 1));
        assert!(!verify_totp_code(&secret, &far_past_code, base_t, 1));
        assert!(!verify_totp_code(&secret, &far_future_code, base_t, 1));

        // Wrong digits, short/long, or non-digit codes are rejected.
        assert!(!verify_totp_code(&secret, "000000", base_t, 1));
        assert!(!verify_totp_code(&secret, "08180", base_t, 1));
        assert!(!verify_totp_code(&secret, "0818049", base_t, 1));
        assert!(!verify_totp_code(&secret, "08180a", base_t, 1));
        assert!(!verify_totp_code(&secret, "", base_t, 1));

        // Near Unix epoch (step 0) does not underflow with skew_steps > 0.
        let epoch_code = generate_totp_code(&secret, 0)?;
        assert!(verify_totp_code(&secret, &epoch_code, 0, 2));
        Ok(())
    }

    #[test]
    fn otpauth_uri_encodes_issuer_and_account_safely() -> Result<(), Box<dyn std::error::Error>> {
        let secret = TotpSecret::from_base32("GEZDGNBVGY3TQOJQGEZDGNBVGY3TQOJQ")?;
        let uri = build_otpauth_uri("Workdeck Ops", "alice@example.com", &secret);
        assert_eq!(
            uri.as_str(),
            "otpauth://totp/Workdeck%20Ops:alice%40example.com?secret=GEZDGNBVGY3TQOJQGEZDGNBVGY3TQOJQ&issuer=Workdeck%20Ops&algorithm=SHA1&digits=6&period=30"
        );

        // Verify reserved URI characters are safely percent-encoded against parameter injection.
        let tricky = build_otpauth_uri("Corp&Evil=1", "user:name?admin=true", &secret);
        assert!(tricky
            .as_str()
            .starts_with("otpauth://totp/Corp%26Evil%3D1:user%3Aname%3Fadmin%3Dtrue?secret="));
        assert!(tricky
            .as_str()
            .contains("&issuer=Corp%26Evil%3D1&algorithm=SHA1&digits=6&period=30"));
        Ok(())
    }

    #[test]
    fn recovery_codes_generation_normalization_and_consume_once() {
        let (codes, mut hashes) = generate_recovery_codes(8);
        assert_eq!(codes.len(), 8);
        assert_eq!(hashes.len(), 8);

        // Check XXXX-XXXX format and 64-char hex SHA-256 hashes.
        for (code, hash) in codes.iter().zip(hashes.iter()) {
            assert_eq!(code.len(), 9);
            assert_eq!(code.as_bytes()[4], b'-');
            assert_eq!(hash.len(), 64);
            assert!(hash.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f')));
        }

        // First code verifies with lowercase + spaces instead of hyphen, and is consumed once.
        let target = codes[3].to_ascii_lowercase().replace('-', "  ");
        assert!(verify_and_consume_recovery_code(&mut hashes, &target));
        assert_eq!(hashes.len(), 7);

        // Reusing the same recovery code MUST fail.
        assert!(!verify_and_consume_recovery_code(&mut hashes, &codes[3]));
        assert_eq!(hashes.len(), 7);

        // Second code works without hyphens, and bogus/empty candidates fail.
        let compact = codes[0].replace('-', "");
        assert!(verify_and_consume_recovery_code(&mut hashes, &compact));
        assert_eq!(hashes.len(), 6);

        assert!(!verify_and_consume_recovery_code(&mut hashes, ""));
        assert!(!verify_and_consume_recovery_code(&mut hashes, "----"));
        assert!(!verify_and_consume_recovery_code(&mut hashes, "ZZZZ-ZZZZ"));
        assert_eq!(hashes.len(), 6);

        let (empty_codes, empty_hashes) = generate_recovery_codes(0);
        assert!(empty_codes.is_empty());
        assert!(empty_hashes.is_empty());
    }
}

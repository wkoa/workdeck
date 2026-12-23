//! Safe content-addressed file attachment store (`blobs/<sha256>`) with strict
//! filename sanitization, path traversal rejection, and safe MIME / Content-Disposition policy.

use std::collections::HashMap;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::RwLock;

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use uuid::Uuid;

use crate::error::StorageError;
use crate::snapshot::atomic_write_file;

/// Hard maximum blob upload size (10 MiB).
pub const MAX_BLOB_BYTES: usize = 10 * 1024 * 1024;

const MAX_FILENAME_CHARS: usize = 128;
const MAX_UPLOADER_CHARS: usize = 128;
const MAX_EXTENSION_PRESERVE_CHARS: usize = 16;

/// Metadata record returned whenever a blob is stored in [`BlobStore`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StoredBlobMeta {
    /// Unique attachment identifier (UUID v4) for this upload record.
    pub blob_id: String,
    /// Sanitized basename safe for filesystem and HTTP `Content-Disposition` headers.
    pub filename: String,
    /// Normalized safe MIME type (`application/octet-stream` for active/untrusted formats).
    pub content_type: String,
    /// Exact byte size of the stored payload (`1..=MAX_BLOB_BYTES`).
    pub size_bytes: u64,
    /// Content-addressed lowercase SHA-256 hex digest (64 hex chars).
    pub sha256_hex: String,
    /// Identifier of the user or principal who uploaded the attachment.
    pub uploaded_by: String,
    /// UTC timestamp when the attachment was stored.
    pub uploaded_at: DateTime<Utc>,
}

/// Content-addressed attachment store supporting both on-disk (`<root>/blobs/<sha256>`)
/// and ephemeral in-memory backends.
#[derive(Debug)]
pub struct BlobStore {
    backend: BlobBackend,
}

#[derive(Debug)]
enum BlobBackend {
    Disk {
        blobs_dir: PathBuf,
    },
    Memory {
        blobs: RwLock<HashMap<String, Vec<u8>>>,
    },
}

impl BlobStore {
    /// Opens (or initializes) a disk-backed content-addressed store under `<root>/blobs`.
    ///
    /// # Errors
    ///
    /// Returns [`StorageError::Io`] if `<root>/blobs` cannot be created.
    pub fn open(root: impl Into<PathBuf>) -> Result<Self, StorageError> {
        let blobs_dir = root.into().join("blobs");
        fs::create_dir_all(&blobs_dir)?;
        Ok(Self {
            backend: BlobBackend::Disk { blobs_dir },
        })
    }

    /// Creates an ephemeral in-memory [`BlobStore`] suitable for tests and dry-run previews.
    #[must_use]
    pub fn in_memory() -> Self {
        Self {
            backend: BlobBackend::Memory {
                blobs: RwLock::new(HashMap::new()),
            },
        }
    }

    /// Returns the on-disk `<root>/blobs` directory if this store is disk-backed.
    #[must_use]
    pub fn blobs_dir(&self) -> Option<&Path> {
        match &self.backend {
            BlobBackend::Disk { blobs_dir } => Some(blobs_dir.as_path()),
            BlobBackend::Memory { .. } => None,
        }
    }

    /// Stores `data` under its SHA-256 digest after enforcing size bounds (`1..=MAX_BLOB_BYTES`),
    /// filename sanitization, and safe MIME classification.
    ///
    /// Disk writes use atomic temporary staging + `sync_all()` + rename and deduplicate
    /// immutable payloads that already exist under the same SHA-256 digest.
    ///
    /// # Errors
    ///
    /// - [`StorageError::BlobTooLarge`] if `data.len() > MAX_BLOB_BYTES`
    /// - [`StorageError::InvalidIdentifier`] if `data` is empty, `filename` is unsafe/empty,
    ///   or `uploaded_by` is empty/invalid
    /// - [`StorageError::Io`] on underlying filesystem errors
    pub fn put(
        &self,
        filename: &str,
        content_type: &str,
        uploaded_by: &str,
        data: &[u8],
    ) -> Result<StoredBlobMeta, StorageError> {
        if data.is_empty() {
            return Err(StorageError::InvalidIdentifier(
                "blob payload must not be empty".to_owned(),
            ));
        }
        if data.len() > MAX_BLOB_BYTES {
            return Err(StorageError::BlobTooLarge {
                size: data.len(),
                max: MAX_BLOB_BYTES,
            });
        }

        let safe_filename = sanitize_filename(filename)?;
        validate_uploaded_by(uploaded_by)?;
        let safe_content_type = classify_safe_content_type(&safe_filename, content_type);
        let sha256_hex = hex::encode(Sha256::digest(data));

        match &self.backend {
            BlobBackend::Disk { blobs_dir } => {
                let target = blobs_dir.join(&sha256_hex);
                if !target.exists() {
                    atomic_write_file(&target, data)?;
                }
            }
            BlobBackend::Memory { blobs } => {
                let mut guard = blobs
                    .write()
                    .unwrap_or_else(|poisoned| poisoned.into_inner());
                guard
                    .entry(sha256_hex.clone())
                    .or_insert_with(|| data.to_vec());
            }
        }

        let size_bytes = u64::try_from(data.len()).map_err(|_| StorageError::BlobTooLarge {
            size: data.len(),
            max: MAX_BLOB_BYTES,
        })?;

        Ok(StoredBlobMeta {
            blob_id: Uuid::new_v4().to_string(),
            filename: safe_filename,
            content_type: safe_content_type,
            size_bytes,
            sha256_hex,
            uploaded_by: uploaded_by.to_owned(),
            uploaded_at: Utc::now(),
        })
    }

    /// Retrieves raw blob bytes by content-addressed `sha256_hex`.
    ///
    /// Strictly validates that `sha256_hex` consists of exactly 64 lowercase hexadecimal
    /// characters before touching the filesystem, eliminating any path traversal surface.
    ///
    /// # Errors
    ///
    /// Returns [`StorageError::InvalidIdentifier`] if `sha256_hex` is not 64 lowercase hex chars,
    /// or [`StorageError::Io`] on underlying filesystem errors.
    pub fn get_bytes(&self, sha256_hex: &str) -> Result<Option<Vec<u8>>, StorageError> {
        if !is_valid_sha256_hex(sha256_hex) {
            return Err(StorageError::InvalidIdentifier(
                "sha256_hex must be exactly 64 lowercase hexadecimal characters".to_owned(),
            ));
        }

        match &self.backend {
            BlobBackend::Disk { blobs_dir } => {
                let target = blobs_dir.join(sha256_hex);
                match fs::read(&target) {
                    Ok(bytes) => Ok(Some(bytes)),
                    Err(err) if err.kind() == io::ErrorKind::NotFound => Ok(None),
                    Err(err) => Err(StorageError::Io(err)),
                }
            }
            BlobBackend::Memory { blobs } => {
                let guard = blobs
                    .read()
                    .unwrap_or_else(|poisoned| poisoned.into_inner());
                Ok(guard.get(sha256_hex).cloned())
            }
        }
    }

    /// Returns `true` if a blob with the validated `sha256_hex` digest exists in the store.
    ///
    /// # Errors
    ///
    /// Returns [`StorageError::InvalidIdentifier`] if `sha256_hex` is not 64 lowercase hex chars.
    pub fn exists(&self, sha256_hex: &str) -> Result<bool, StorageError> {
        if !is_valid_sha256_hex(sha256_hex) {
            return Err(StorageError::InvalidIdentifier(
                "sha256_hex must be exactly 64 lowercase hexadecimal characters".to_owned(),
            ));
        }

        match &self.backend {
            BlobBackend::Disk { blobs_dir } => Ok(blobs_dir.join(sha256_hex).is_file()),
            BlobBackend::Memory { blobs } => {
                let guard = blobs
                    .read()
                    .unwrap_or_else(|poisoned| poisoned.into_inner());
                Ok(guard.contains_key(sha256_hex))
            }
        }
    }
}

/// Validates that `digest` is exactly 64 lowercase ASCII hexadecimal characters (`[0-9a-f]{64}`).
#[must_use]
pub fn is_valid_sha256_hex(digest: &str) -> bool {
    digest.len() == 64
        && digest
            .bytes()
            .all(|byte| matches!(byte, b'0'..=b'9' | b'a'..=b'f'))
}

/// Returns `true` ONLY for raster image MIME types safe to render inline in browsers:
/// `image/png`, `image/jpeg`, `image/webp`, and `image/gif`.
///
/// Every other type (including `image/svg+xml`, `text/html`, `application/javascript`,
/// `application/pdf`, and `application/octet-stream`) MUST be served with
/// `Content-Disposition: attachment`.
#[must_use]
pub fn is_safe_inline_mime(content_type: &str) -> bool {
    let media_type = content_type
        .split(';')
        .next()
        .unwrap_or_default()
        .trim()
        .to_ascii_lowercase();
    matches!(
        media_type.as_str(),
        "image/png" | "image/jpeg" | "image/webp" | "image/gif"
    )
}

/// Normalizes a raw HTTP `Content-Type` string to a clean lowercase `type/subtype` token,
/// stripping parameters and falling back to `"application/octet-stream"` when malformed.
#[must_use]
pub fn normalize_content_type(content_type: &str) -> String {
    let base = content_type.split(';').next().unwrap_or_default().trim();
    if base.is_empty() || base.len() > 127 || base.chars().any(char::is_control) {
        return "application/octet-stream".to_owned();
    }

    let Some((major, minor)) = base.split_once('/') else {
        return "application/octet-stream".to_owned();
    };
    if major.is_empty()
        || minor.is_empty()
        || minor.contains('/')
        || !is_valid_mime_token(major)
        || !is_valid_mime_token(minor)
    {
        return "application/octet-stream".to_owned();
    }

    format!(
        "{}/{}",
        major.to_ascii_lowercase(),
        minor.to_ascii_lowercase()
    )
}

/// Builds a safe HTTP `Content-Disposition` header value for serving a stored attachment.
///
/// Uses `inline` ONLY when [`is_safe_inline_mime`] returns `true` for `content_type`;
/// all other MIME types are forced to `attachment`.
#[must_use]
pub fn content_disposition_for(filename: &str, content_type: &str) -> String {
    let disposition = if is_safe_inline_mime(content_type) {
        "inline"
    } else {
        "attachment"
    };

    let mut ascii_fallback = String::with_capacity(filename.len());
    let mut needs_rfc5987 = false;
    for ch in filename.chars() {
        if ch.is_ascii_graphic() && !matches!(ch, '"' | '\\' | ';' | '/' | ':') {
            ascii_fallback.push(ch);
        } else if ch == ' ' {
            ascii_fallback.push(' ');
        } else {
            ascii_fallback.push('_');
            needs_rfc5987 = true;
        }
    }
    let fallback = if ascii_fallback.trim().is_empty() {
        "download".to_owned()
    } else {
        ascii_fallback
    };

    if needs_rfc5987 {
        let encoded = percent_encode_rfc5987(filename);
        format!("{disposition}; filename=\"{fallback}\"; filename*=UTF-8''{encoded}")
    } else {
        format!("{disposition}; filename=\"{fallback}\"")
    }
}

/// Sanitizes an untrusted upload filename into a safe single-segment basename (`<= 128` chars).
///
/// Enforces:
/// - Rejects any input containing `..` or ASCII/Unicode control characters (`\0`, `\r`, `\n`, etc.)
/// - Strips directory path prefixes across both `/` and `\` separators
/// - Replaces filesystem-hostile punctuation (`:`, `<`, `>`, `"`, `|`, `?`, `*`) with `_`
/// - Rejects `.`, empty names, and Windows reserved device names (`CON`, `PRN`, `AUX`, `NUL`,
///   `COM1`..`COM9`, `LPT1`..`LPT9`, with or without extensions)
/// - Truncates cleanly on UTF-8 character boundaries to at most 128 characters while
///   preserving short alphanumeric extensions when possible
///
/// # Errors
///
/// Returns [`StorageError::InvalidIdentifier`] if the filename violates security rules or
/// reduces to an empty / reserved name.
pub fn sanitize_filename(raw: &str) -> Result<String, StorageError> {
    if raw.is_empty() {
        return Err(StorageError::InvalidIdentifier(
            "filename must not be empty".to_owned(),
        ));
    }
    if raw.chars().any(char::is_control) {
        return Err(StorageError::InvalidIdentifier(
            "filename must not contain control characters".to_owned(),
        ));
    }
    if raw.contains("..") {
        return Err(StorageError::InvalidIdentifier(
            "filename must not contain path traversal sequence '..'".to_owned(),
        ));
    }

    // Strip path separators by extracting the final segment.
    let basename = raw.rsplit(['/', '\\']).next().unwrap_or_default();
    if basename.is_empty() {
        return Err(StorageError::InvalidIdentifier(
            "filename must not end with a path separator".to_owned(),
        ));
    }

    let cleaned: String = basename
        .chars()
        .map(|ch| {
            if matches!(ch, ':' | '<' | '>' | '"' | '|' | '?' | '*') {
                '_'
            } else {
                ch
            }
        })
        .collect();

    let trimmed = cleaned.trim().trim_end_matches(['.', ' ']);
    if trimmed.is_empty() || trimmed == "." || trimmed == ".." {
        return Err(StorageError::InvalidIdentifier(
            "filename is empty or invalid after sanitization".to_owned(),
        ));
    }

    let truncated = truncate_filename_utf8(trimmed, MAX_FILENAME_CHARS);
    let final_name = truncated.trim().trim_end_matches(['.', ' ']).to_owned();

    if final_name.is_empty() || final_name == "." || final_name == ".." {
        return Err(StorageError::InvalidIdentifier(
            "filename is empty after truncation".to_owned(),
        ));
    }
    if is_windows_reserved_name(&final_name) {
        return Err(StorageError::InvalidIdentifier(format!(
            "filename uses Windows reserved device name: {final_name}"
        )));
    }

    Ok(final_name)
}

fn classify_safe_content_type(filename: &str, raw_content_type: &str) -> String {
    let normalized = normalize_content_type(raw_content_type);
    if has_dangerous_active_extension(filename) || is_dangerous_active_mime(&normalized) {
        return "application/octet-stream".to_owned();
    }
    normalized
}

fn has_dangerous_active_extension(filename: &str) -> bool {
    let Some((_, ext)) = filename.rsplit_once('.') else {
        return false;
    };
    matches!(
        ext.to_ascii_lowercase().as_str(),
        "html"
            | "htm"
            | "xhtml"
            | "xht"
            | "svg"
            | "svgz"
            | "js"
            | "mjs"
            | "cjs"
            | "xml"
            | "xsl"
            | "xslt"
            | "swf"
    )
}

fn is_dangerous_active_mime(normalized: &str) -> bool {
    matches!(
        normalized,
        "text/html"
            | "application/xhtml+xml"
            | "image/svg+xml"
            | "text/javascript"
            | "application/javascript"
            | "application/x-javascript"
            | "application/ecmascript"
            | "text/ecmascript"
            | "text/xml"
            | "application/xml"
    )
}

fn is_valid_mime_token(segment: &str) -> bool {
    segment.bytes().all(|b| {
        b.is_ascii_alphanumeric()
            || matches!(
                b,
                b'!' | b'#' | b'$' | b'&' | b'^' | b'_' | b'.' | b'+' | b'-'
            )
    })
}

fn is_windows_reserved_name(name: &str) -> bool {
    let stem = name.split('.').next().unwrap_or(name).trim_end();
    let upper = stem.to_ascii_uppercase();
    matches!(
        upper.as_str(),
        "CON"
            | "PRN"
            | "AUX"
            | "NUL"
            | "COM1"
            | "COM2"
            | "COM3"
            | "COM4"
            | "COM5"
            | "COM6"
            | "COM7"
            | "COM8"
            | "COM9"
            | "LPT1"
            | "LPT2"
            | "LPT3"
            | "LPT4"
            | "LPT5"
            | "LPT6"
            | "LPT7"
            | "LPT8"
            | "LPT9"
    )
}

fn truncate_filename_utf8(name: &str, max_chars: usize) -> String {
    if name.chars().count() <= max_chars {
        return name.to_owned();
    }

    if let Some((stem, ext)) = name.rsplit_once('.') {
        let ext_chars = ext.chars().count();
        if !stem.is_empty()
            && !ext.is_empty()
            && ext_chars <= MAX_EXTENSION_PRESERVE_CHARS
            && ext.chars().all(|c| c.is_ascii_alphanumeric())
            && max_chars > ext_chars + 1
        {
            let stem_budget = max_chars - ext_chars - 1;
            let truncated_stem: String = stem.chars().take(stem_budget).collect();
            let clean_stem = truncated_stem.trim_end_matches(['.', ' ']);
            if !clean_stem.is_empty() {
                return format!("{clean_stem}.{ext}");
            }
        }
    }

    name.chars().take(max_chars).collect()
}

fn validate_uploaded_by(uploaded_by: &str) -> Result<(), StorageError> {
    if uploaded_by.trim().is_empty() {
        return Err(StorageError::InvalidIdentifier(
            "uploaded_by must not be empty".to_owned(),
        ));
    }
    if uploaded_by.chars().count() > MAX_UPLOADER_CHARS {
        return Err(StorageError::InvalidIdentifier(format!(
            "uploaded_by must not exceed {MAX_UPLOADER_CHARS} characters"
        )));
    }
    if uploaded_by.chars().any(char::is_control) {
        return Err(StorageError::InvalidIdentifier(
            "uploaded_by must not contain control characters".to_owned(),
        ));
    }
    Ok(())
}

fn percent_encode_rfc5987(input: &str) -> String {
    const HEX: &[u8; 16] = b"0123456789ABCDEF";
    let mut out = String::with_capacity(input.len() * 3);
    for &byte in input.as_bytes() {
        if byte.is_ascii_alphanumeric()
            || matches!(
                byte,
                b'!' | b'#' | b'$' | b'&' | b'+' | b'-' | b'.' | b'^' | b'_' | b'`' | b'|' | b'~'
            )
        {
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
    use crate::test_support::TempTestDir;

    #[test]
    fn blob_disk_and_in_memory_put_get_and_deduplication() -> Result<(), Box<dyn std::error::Error>>
    {
        let dir = TempTestDir::new("blobs-disk")?;
        let disk_store = BlobStore::open(dir.path())?;
        let mem_store = BlobStore::in_memory();

        assert!(disk_store.blobs_dir().is_some());
        assert!(mem_store.blobs_dir().is_none());

        let payload = b"\x89PNG\r\n\x1a\nworkdeck-demo-image";
        let m1 = disk_store.put("whiteboard.png", "image/png", "alice@example.com", payload)?;
        let m2 = disk_store.put("copy.png", "image/png", "bob@example.com", payload)?;

        assert_eq!(m1.sha256_hex, m2.sha256_hex);
        assert_ne!(m1.blob_id, m2.blob_id);
        assert_eq!(m1.size_bytes, u64::try_from(payload.len())?);
        assert!(is_valid_sha256_hex(&m1.sha256_hex));
        assert!(disk_store.exists(&m1.sha256_hex)?);
        assert_eq!(
            disk_store.get_bytes(&m1.sha256_hex)?,
            Some(payload.to_vec())
        );

        let absent_digest = "0".repeat(64);
        assert!(!disk_store.exists(&absent_digest)?);
        assert_eq!(disk_store.get_bytes(&absent_digest)?, None);

        let mm = mem_store.put(
            "notes.txt",
            "text/plain; charset=utf-8",
            "alice@example.com",
            b"hello",
        )?;
        assert_eq!(mm.content_type, "text/plain");
        assert!(mem_store.exists(&mm.sha256_hex)?);
        assert_eq!(
            mem_store.get_bytes(&mm.sha256_hex)?,
            Some(b"hello".to_vec())
        );
        assert_eq!(mem_store.get_bytes(&absent_digest)?, None);
        Ok(())
    }

    #[test]
    fn blob_enforces_size_bounds() -> Result<(), Box<dyn std::error::Error>> {
        let store = BlobStore::in_memory();

        assert!(matches!(
            store.put(
                "empty.bin",
                "application/octet-stream",
                "alice@example.com",
                b""
            ),
            Err(StorageError::InvalidIdentifier(_))
        ));

        let oversized = vec![0xABu8; MAX_BLOB_BYTES + 1];
        assert!(matches!(
            store.put(
                "huge.bin",
                "application/octet-stream",
                "alice@example.com",
                &oversized
            ),
            Err(StorageError::BlobTooLarge {
                size,
                max
            }) if size == MAX_BLOB_BYTES + 1 && max == MAX_BLOB_BYTES
        ));

        // Exact boundary 10 MiB succeeds.
        let exact_max = vec![0xCDu8; MAX_BLOB_BYTES];
        let meta = store.put(
            "max-ok.bin",
            "application/octet-stream",
            "alice@example.com",
            &exact_max,
        )?;
        assert_eq!(meta.size_bytes, u64::try_from(MAX_BLOB_BYTES)?);
        Ok(())
    }

    #[test]
    fn blob_get_bytes_rejects_traversal_and_invalid_digests(
    ) -> Result<(), Box<dyn std::error::Error>> {
        let dir = TempTestDir::new("blobs-traversal")?;
        let store = BlobStore::open(dir.path())?;
        // Place a decoy file in parent directory to confirm traversal can never reach it.
        fs::write(dir.path().join("secret.txt"), b"do-not-read")?;

        let invalid_digests = [
            "",
            "../secret.txt",
            "..\\secret.txt",
            "../../etc/passwd",
            &"A".repeat(64), // uppercase rejected
            &"a".repeat(63), // too short
            &"a".repeat(65), // too long
            &format!("{}g", "a".repeat(63)),
            &format!("../{}", "a".repeat(61)),
            &format!("{}\0", "a".repeat(63)),
        ];
        for bad in invalid_digests {
            assert!(
                matches!(
                    store.get_bytes(bad),
                    Err(StorageError::InvalidIdentifier(_))
                ),
                "invalid sha256_hex must be rejected: {bad:?}"
            );
            assert!(
                matches!(store.exists(bad), Err(StorageError::InvalidIdentifier(_))),
                "invalid sha256_hex must be rejected by exists: {bad:?}"
            );
        }
        Ok(())
    }

    #[test]
    fn blob_filename_sanitization_hardening() -> Result<(), Box<dyn std::error::Error>> {
        // Strips Unix and Windows directory prefixes.
        assert_eq!(sanitize_filename("reports/2026/q3.pdf")?, "q3.pdf");
        assert_eq!(
            sanitize_filename("C:\\Users\\alice\\Desktop\\photo.png")?,
            "photo.png"
        );
        assert_eq!(
            sanitize_filename("会议纪要 (最终版).pdf")?,
            "会议纪要 (最终版).pdf"
        );

        // Rejects traversal, control characters, empty/dot, and Windows reserved names.
        let rejected = [
            "",
            ".",
            "..",
            "../etc/passwd",
            "safe/../../evil.png",
            "a\\..\\b.txt",
            "dir/trailing/",
            "bad\0null.png",
            "header\r\ninjection.png",
            "tab\tname.txt",
            "CON",
            "con.txt",
            "PRN.pdf",
            "aux",
            "NUL.png",
            "com1",
            "COM9.tar.gz",
            "lpt1.bin",
            "LPT9",
            "CON   .txt",
        ];
        for bad in rejected {
            assert!(
                matches!(
                    sanitize_filename(bad),
                    Err(StorageError::InvalidIdentifier(_))
                ),
                "unsafe filename must be rejected: {bad:?}"
            );
        }

        // Truncates cleanly to <= 128 UTF-8 chars while preserving short extension.
        let long_cjk = format!("{}.pdf", "会".repeat(150));
        let truncated = sanitize_filename(&long_cjk)?;
        assert!(truncated.chars().count() <= 128);
        assert!(truncated.ends_with(".pdf"));
        Ok(())
    }

    #[test]
    fn blob_safe_mime_and_content_disposition_rules() -> Result<(), Box<dyn std::error::Error>> {
        // ONLY raster image types are safe inline.
        for allowed in [
            "image/png",
            "IMAGE/PNG; charset=binary",
            "image/jpeg",
            "image/webp",
            "image/gif",
        ] {
            assert!(
                is_safe_inline_mime(allowed),
                "expected inline-safe: {allowed}"
            );
        }

        for disallowed in [
            "image/svg+xml",
            "text/html",
            "text/html; charset=utf-8",
            "application/javascript",
            "text/javascript",
            "application/pdf",
            "application/octet-stream",
            "text/plain",
            "",
        ] {
            assert!(
                !is_safe_inline_mime(disallowed),
                "expected attachment-only: {disallowed}"
            );
        }

        let store = BlobStore::in_memory();

        // Legitimate PNG remains inline-safe.
        let png = store.put("slide.png", "IMAGE/PNG", "alice@example.com", b"png-bytes")?;
        assert_eq!(png.content_type, "image/png");
        assert!(is_safe_inline_mime(&png.content_type));
        assert_eq!(
            content_disposition_for(&png.filename, &png.content_type),
            "inline; filename=\"slide.png\""
        );

        // Dangerous active files (.html, .svg, .js) MUST be forced to attachment even if MIME spoofed.
        for (name, claimed_mime) in [
            ("xss.html", "text/html"),
            ("spoof.html", "image/png"),
            ("vector.svg", "image/svg+xml"),
            ("spoof.svg", "image/png"),
            ("script.js", "application/javascript"),
            ("spoof.mjs", "image/webp"),
        ] {
            let meta = store.put(name, claimed_mime, "alice@example.com", b"<payload>")?;
            assert_eq!(meta.content_type, "application/octet-stream");
            assert!(!is_safe_inline_mime(&meta.content_type));
            assert!(
                content_disposition_for(&meta.filename, &meta.content_type)
                    .starts_with("attachment;"),
                "{name} must be served as attachment"
            );
        }

        // PDF keeps application/pdf metadata while still serving as attachment, and CJK adds RFC 5987.
        let pdf = store.put(
            "会议纪要.pdf",
            "application/pdf",
            "alice@example.com",
            b"%PDF-1.7",
        )?;
        assert_eq!(pdf.content_type, "application/pdf");
        assert!(!is_safe_inline_mime(&pdf.content_type));
        let cd = content_disposition_for(&pdf.filename, &pdf.content_type);
        assert!(cd.starts_with("attachment;"));
        assert!(cd.contains("filename*=UTF-8''"));
        Ok(())
    }
}

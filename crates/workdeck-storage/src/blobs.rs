//! Safe content-addressed file attachment store (`blobs/<sha256>`) with strict
//! filename sanitization, path traversal rejection, and safe MIME / Content-Disposition policy.

use std::collections::HashMap;
use std::fs::{self, File, OpenOptions};
use std::io::{self, Read, Seek, Write};
use std::path::{Path, PathBuf};
use std::sync::RwLock;

#[cfg(unix)]
use std::os::unix::fs::OpenOptionsExt;

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use uuid::Uuid;

use crate::error::StorageError;
use crate::snapshot::atomic_write_file;
#[cfg(unix)]
use crate::snapshot::sync_parent_dir;

/// Hard maximum blob upload size for legacy JSON Base64 uploads (10 MiB).
pub const MAX_BLOB_BYTES: usize = 10 * 1024 * 1024;

/// Hard maximum blob upload size for streaming uploads and byte-range slices (64 MiB).
pub const MAX_STREAM_BLOB_BYTES: usize = 64 * 1024 * 1024;

const STREAM_CHUNK_BYTES: usize = 64 * 1024;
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
    /// Exact byte size of the stored payload (`1..=max_bytes`).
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
        self.put_bytes_with_limit(filename, content_type, uploaded_by, data, MAX_BLOB_BYTES)
    }

    /// Stores `bytes` under its SHA-256 digest using a caller-specified maximum byte limit
    /// (for example [`MAX_BLOB_BYTES`] or [`MAX_STREAM_BLOB_BYTES`]).
    ///
    /// # Errors
    ///
    /// - [`StorageError::BlobTooLarge`] if `bytes.len() > max_bytes`
    /// - [`StorageError::InvalidIdentifier`] if `bytes` is empty, `filename` is unsafe/empty,
    ///   or `uploaded_by` is empty/invalid
    /// - [`StorageError::Io`] on underlying filesystem errors
    pub fn put_bytes_with_limit(
        &self,
        filename: &str,
        content_type: &str,
        uploaded_by: &str,
        bytes: &[u8],
        max_bytes: usize,
    ) -> Result<StoredBlobMeta, StorageError> {
        if bytes.is_empty() {
            return Err(StorageError::InvalidIdentifier(
                "blob payload must not be empty".to_owned(),
            ));
        }
        if bytes.len() > max_bytes {
            return Err(StorageError::BlobTooLarge {
                size: bytes.len(),
                max: max_bytes,
            });
        }

        let safe_filename = sanitize_filename(filename)?;
        validate_uploaded_by(uploaded_by)?;
        let safe_content_type = classify_safe_content_type(&safe_filename, content_type);
        let sha256_hex = hex::encode(Sha256::digest(bytes));

        match &self.backend {
            BlobBackend::Disk { blobs_dir } => {
                let target = blobs_dir.join(&sha256_hex);
                if !target.exists() {
                    atomic_write_file(&target, bytes)?;
                }
            }
            BlobBackend::Memory { blobs } => {
                let mut guard = blobs
                    .write()
                    .unwrap_or_else(|poisoned| poisoned.into_inner());
                guard
                    .entry(sha256_hex.clone())
                    .or_insert_with(|| bytes.to_vec());
            }
        }

        let size_bytes = u64::try_from(bytes.len()).map_err(|_| StorageError::BlobTooLarge {
            size: bytes.len(),
            max: max_bytes,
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

    /// Streams a blob payload from `reader` in fixed-size chunks, computing its SHA-256 digest
    /// incrementally and enforcing `1..=max_bytes` without buffering the whole payload in RAM
    /// when disk-backed.
    ///
    /// On disk-backed stores, incoming chunks are written to a unique temporary file inside
    /// `<root>/blobs`, flushed via `sync_all()`, and atomically moved to `<sha256>`. Any
    /// temporary file is guaranteed to be cleaned up on overflow, empty input, I/O error, or
    /// content deduplication.
    ///
    /// # Errors
    ///
    /// - [`StorageError::BlobTooLarge`] if the stream exceeds `max_bytes`
    /// - [`StorageError::InvalidIdentifier`] if the stream is empty, `filename` is unsafe/empty,
    ///   or `uploaded_by` is empty/invalid
    /// - [`StorageError::Io`] on underlying read or filesystem errors
    pub fn put_from_reader<R: Read>(
        &self,
        filename: &str,
        content_type: &str,
        uploaded_by: &str,
        mut reader: R,
        max_bytes: usize,
    ) -> Result<StoredBlobMeta, StorageError> {
        let safe_filename = sanitize_filename(filename)?;
        validate_uploaded_by(uploaded_by)?;
        let safe_content_type = classify_safe_content_type(&safe_filename, content_type);

        let mut chunk = vec![0u8; STREAM_CHUNK_BYTES];
        let mut hasher = Sha256::new();
        let mut total_bytes: usize = 0;

        let sha256_hex = match &self.backend {
            BlobBackend::Disk { blobs_dir } => {
                fs::create_dir_all(blobs_dir)?;
                let tmp_path = blobs_dir.join(format!(".upload-{}.tmp", Uuid::new_v4()));
                let mut tmp_guard = TempFileGuard::new(tmp_path.clone());

                let mut opts = OpenOptions::new();
                opts.write(true).create_new(true);
                #[cfg(unix)]
                {
                    opts.mode(0o600);
                }
                let mut file = opts.open(&tmp_path)?;

                loop {
                    let n = match reader.read(&mut chunk) {
                        Ok(0) => break,
                        Ok(n) => n,
                        Err(err) if err.kind() == io::ErrorKind::Interrupted => continue,
                        Err(err) => return Err(StorageError::Io(err)),
                    };
                    let next_total = total_bytes.checked_add(n);
                    if next_total.is_none_or(|t| t > max_bytes) {
                        return Err(StorageError::BlobTooLarge {
                            size: next_total.unwrap_or(usize::MAX),
                            max: max_bytes,
                        });
                    }
                    total_bytes = next_total.unwrap_or(usize::MAX);
                    let slice = chunk.get(..n).ok_or_else(|| {
                        StorageError::Io(io::Error::other("stream read exceeded chunk buffer"))
                    })?;
                    hasher.update(slice);
                    file.write_all(slice)?;
                }

                if total_bytes == 0 {
                    return Err(StorageError::InvalidIdentifier(
                        "blob payload must not be empty".to_owned(),
                    ));
                }

                file.sync_all()?;
                drop(file);

                let digest = hex::encode(hasher.finalize());
                let target = blobs_dir.join(&digest);
                if !target.exists() {
                    match fs::rename(&tmp_path, &target) {
                        Ok(()) => {
                            tmp_guard.disarm();
                            #[cfg(unix)]
                            sync_parent_dir(blobs_dir)?;
                        }
                        Err(_) if target.exists() => {
                            // Concurrent deduplication win: retain the existing immutable blob
                            // and allow `tmp_guard` to remove the redundant temporary file.
                        }
                        Err(err) => return Err(StorageError::Io(err)),
                    }
                }
                digest
            }
            BlobBackend::Memory { blobs } => {
                let mut buf = Vec::new();
                loop {
                    let n = match reader.read(&mut chunk) {
                        Ok(0) => break,
                        Ok(n) => n,
                        Err(err) if err.kind() == io::ErrorKind::Interrupted => continue,
                        Err(err) => return Err(StorageError::Io(err)),
                    };
                    let next_total = total_bytes.checked_add(n);
                    if next_total.is_none_or(|t| t > max_bytes) {
                        return Err(StorageError::BlobTooLarge {
                            size: next_total.unwrap_or(usize::MAX),
                            max: max_bytes,
                        });
                    }
                    total_bytes = next_total.unwrap_or(usize::MAX);
                    let slice = chunk.get(..n).ok_or_else(|| {
                        StorageError::Io(io::Error::other("stream read exceeded chunk buffer"))
                    })?;
                    hasher.update(slice);
                    buf.extend_from_slice(slice);
                }

                if total_bytes == 0 {
                    return Err(StorageError::InvalidIdentifier(
                        "blob payload must not be empty".to_owned(),
                    ));
                }

                let digest = hex::encode(hasher.finalize());
                let mut guard = blobs
                    .write()
                    .unwrap_or_else(|poisoned| poisoned.into_inner());
                guard.entry(digest.clone()).or_insert(buf);
                digest
            }
        };

        let size_bytes = u64::try_from(total_bytes).map_err(|_| StorageError::BlobTooLarge {
            size: total_bytes,
            max: max_bytes,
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

    /// Reads an inclusive byte range `[start, end_inclusive]` from a stored blob identified by
    /// its validated 64-char lowercase `sha256_hex`, returning `(slice, total_len)`.
    ///
    /// Disk-backed stores seek directly to `start` and use [`Read::take`] without loading the
    /// whole file into memory. Requested end offsets beyond `total_len - 1` are clamped to
    /// `total_len - 1`, and returned slice lengths are bounded by [`MAX_STREAM_BLOB_BYTES`].
    ///
    /// # Errors
    ///
    /// - [`StorageError::InvalidIdentifier`] if `sha256_hex` is invalid, `start > end_inclusive`,
    ///   or `start >= total_len`
    /// - [`StorageError::BlobNotFound`] if the blob does not exist in storage
    /// - [`StorageError::Io`] on underlying filesystem errors
    pub fn get_range(
        &self,
        sha256_hex: &str,
        start: u64,
        end_inclusive: u64,
    ) -> Result<(Vec<u8>, u64), StorageError> {
        if !is_valid_sha256_hex(sha256_hex) {
            return Err(StorageError::InvalidIdentifier(
                "sha256_hex must be exactly 64 lowercase hexadecimal characters".to_owned(),
            ));
        }
        if start > end_inclusive {
            return Err(StorageError::InvalidIdentifier(format!(
                "invalid byte range: start ({start}) exceeds end ({end_inclusive})"
            )));
        }

        let max_slice_u64 = u64::try_from(MAX_STREAM_BLOB_BYTES).unwrap_or(u64::MAX);

        match &self.backend {
            BlobBackend::Disk { blobs_dir } => {
                let target = blobs_dir.join(sha256_hex);
                let mut file = match File::open(&target) {
                    Ok(file) => file,
                    Err(err) if err.kind() == io::ErrorKind::NotFound => {
                        return Err(StorageError::BlobNotFound(sha256_hex.to_owned()));
                    }
                    Err(err) => return Err(StorageError::Io(err)),
                };

                let total_len = file.metadata()?.len();
                if total_len == 0 || start >= total_len {
                    return Err(StorageError::InvalidIdentifier(format!(
                        "byte range start {start} out of bounds for {total_len}-byte blob"
                    )));
                }

                let effective_end = end_inclusive.min(total_len - 1);
                let slice_len = (effective_end - start + 1).min(max_slice_u64);

                file.seek(io::SeekFrom::Start(start))?;
                let initial_cap = usize::try_from(slice_len).unwrap_or(0).min(1024 * 1024);
                let mut buf = Vec::with_capacity(initial_cap);
                file.take(slice_len).read_to_end(&mut buf)?;
                Ok((buf, total_len))
            }
            BlobBackend::Memory { blobs } => {
                let guard = blobs
                    .read()
                    .unwrap_or_else(|poisoned| poisoned.into_inner());
                let Some(data) = guard.get(sha256_hex) else {
                    return Err(StorageError::BlobNotFound(sha256_hex.to_owned()));
                };

                let total_len = u64::try_from(data.len()).map_err(|_| {
                    StorageError::InvalidIdentifier("blob length exceeds u64".to_owned())
                })?;
                if total_len == 0 || start >= total_len {
                    return Err(StorageError::InvalidIdentifier(format!(
                        "byte range start {start} out of bounds for {total_len}-byte blob"
                    )));
                }

                let effective_end = end_inclusive.min(total_len - 1);
                let slice_len = (effective_end - start + 1).min(max_slice_u64);

                let start_idx = usize::try_from(start).map_err(|_| {
                    StorageError::InvalidIdentifier(
                        "byte range start exceeds platform usize".to_owned(),
                    )
                })?;
                let len_idx = usize::try_from(slice_len).map_err(|_| {
                    StorageError::InvalidIdentifier(
                        "byte range length exceeds platform usize".to_owned(),
                    )
                })?;
                let end_exclusive = start_idx.checked_add(len_idx).ok_or_else(|| {
                    StorageError::InvalidIdentifier("byte range overflows usize".to_owned())
                })?;
                let slice = data.get(start_idx..end_exclusive).ok_or_else(|| {
                    StorageError::InvalidIdentifier("byte range out of bounds".to_owned())
                })?;
                Ok((slice.to_vec(), total_len))
            }
        }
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

/// Parses a single RFC 9110 HTTP `Range` header value against a representation of length
/// `total_len` and returns the inclusive `(start, end_inclusive)` byte bounds.
///
/// Supports the three RFC 9110 §14.1.2 single-range forms:
/// - `bytes=<start>-<end>` (clamps `end` to `total_len - 1` when `end >= total_len`)
/// - `bytes=<start>-` (open-ended through `total_len - 1`)
/// - `bytes=-<suffix>` (last `suffix` bytes, clamped to the whole blob when `suffix >= total_len`)
///
/// Returns `None` for empty representations (`total_len == 0`), multi-range headers (containing
/// `,`), non-`bytes` units, malformed syntax, zero-length suffixes (`bytes=-0`), or unsatisfiable
/// ranges (`start > end` or `start >= total_len`).
#[must_use]
pub fn parse_single_byte_range(header: &str, total_len: u64) -> Option<(u64, u64)> {
    if total_len == 0 {
        return None;
    }

    let trimmed = header.trim();
    let (unit, spec) = trimmed.split_once('=')?;
    if !unit.eq_ignore_ascii_case("bytes") || spec.contains(',') {
        return None;
    }

    let range = spec.trim();
    let (start_str, end_str) = range.split_once('-')?;

    match (start_str.is_empty(), end_str.is_empty()) {
        // Invalid bare "-"
        (true, true) => None,
        // Suffix range: bytes=-<suffix>
        (true, false) => {
            let suffix = parse_ascii_u64(end_str)?;
            if suffix == 0 {
                return None;
            }
            let start = total_len.saturating_sub(suffix);
            Some((start, total_len - 1))
        }
        // Open-ended range: bytes=<start>-
        (false, true) => {
            let start = parse_ascii_u64(start_str)?;
            if start >= total_len {
                return None;
            }
            Some((start, total_len - 1))
        }
        // Explicit range: bytes=<start>-<end>
        (false, false) => {
            let start = parse_ascii_u64(start_str)?;
            let end = parse_ascii_u64(end_str)?;
            if start > end || start >= total_len {
                return None;
            }
            Some((start, end.min(total_len - 1)))
        }
    }
}

fn parse_ascii_u64(raw: &str) -> Option<u64> {
    if raw.is_empty() || !raw.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    raw.parse::<u64>().ok()
}

struct TempFileGuard {
    path: PathBuf,
    active: bool,
}

impl TempFileGuard {
    fn new(path: PathBuf) -> Self {
        Self { path, active: true }
    }

    fn disarm(&mut self) {
        self.active = false;
    }
}

impl Drop for TempFileGuard {
    fn drop(&mut self) {
        if self.active {
            let _ = fs::remove_file(&self.path);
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

    struct ChunkedReader<'a> {
        data: &'a [u8],
        pos: usize,
        step: usize,
        inject_interrupt: bool,
        fail_after: Option<usize>,
    }

    impl<'a> Read for ChunkedReader<'a> {
        fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
            if self.inject_interrupt {
                self.inject_interrupt = false;
                return Err(io::Error::new(
                    io::ErrorKind::Interrupted,
                    "simulated EINTR",
                ));
            }
            if let Some(limit) = self.fail_after {
                if self.pos >= limit {
                    return Err(io::Error::new(
                        io::ErrorKind::BrokenPipe,
                        "simulated stream drop",
                    ));
                }
            }
            if self.pos >= self.data.len() {
                return Ok(0);
            }
            let remaining = self.data.len() - self.pos;
            let count = remaining.min(self.step).min(buf.len());
            buf[..count].copy_from_slice(&self.data[self.pos..self.pos + count]);
            self.pos += count;
            Ok(count)
        }
    }

    fn list_dir_names(dir: &Path) -> Result<Vec<String>, io::Error> {
        let mut names = Vec::new();
        for entry in fs::read_dir(dir)? {
            let entry = entry?;
            names.push(entry.file_name().to_string_lossy().into_owned());
        }
        names.sort();
        Ok(names)
    }

    #[test]
    fn put_bytes_with_limit_and_stream_constant() -> Result<(), Box<dyn std::error::Error>> {
        assert_eq!(MAX_BLOB_BYTES, 10 * 1024 * 1024);
        assert_eq!(MAX_STREAM_BLOB_BYTES, 64 * 1024 * 1024);

        let store = BlobStore::in_memory();
        let data = vec![0x5Au8; 256];
        let meta = store.put_bytes_with_limit(
            "small.bin",
            "application/octet-stream",
            "alice@example.com",
            &data,
            256,
        )?;
        assert_eq!(meta.size_bytes, 256);

        assert!(matches!(
            store.put_bytes_with_limit(
                "too-big.bin",
                "application/octet-stream",
                "alice@example.com",
                &data,
                255,
            ),
            Err(StorageError::BlobTooLarge {
                size: 256,
                max: 255
            })
        ));
        Ok(())
    }

    #[test]
    fn put_from_reader_streaming_disk_memory_dedup_and_cleanup(
    ) -> Result<(), Box<dyn std::error::Error>> {
        let dir = TempTestDir::new("blobs-stream")?;
        let disk_store = BlobStore::open(dir.path())?;
        let mem_store = BlobStore::in_memory();
        let blobs_dir = dir.path().join("blobs");

        // 192 KiB payload spanning multiple 64 KiB stream chunks and small partial reads.
        let payload: Vec<u8> = (0..(192 * 1024))
            .map(|i| u8::try_from(i % 251).unwrap_or(0))
            .collect();
        let expected_sha = hex::encode(Sha256::digest(&payload));

        // Disk streaming upload with simulated EINTR and small chunk reads.
        let reader1 = ChunkedReader {
            data: &payload,
            pos: 0,
            step: 4093,
            inject_interrupt: true,
            fail_after: None,
        };
        let m1 = disk_store.put_from_reader(
            "recording.mp4",
            "video/mp4",
            "alice@example.com",
            reader1,
            MAX_STREAM_BLOB_BYTES,
        )?;
        assert_eq!(m1.sha256_hex, expected_sha);
        assert_eq!(m1.size_bytes, u64::try_from(payload.len())?);
        assert_eq!(disk_store.get_bytes(&m1.sha256_hex)?, Some(payload.clone()));

        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = fs::metadata(blobs_dir.join(&m1.sha256_hex))?
                .permissions()
                .mode()
                & 0o777;
            assert_eq!(mode, 0o600);
        }

        // Duplicate streaming upload deduplicates and leaves zero leftover temp files.
        let m2 = disk_store.put_from_reader(
            "recording-copy.mp4",
            "video/mp4",
            "bob@example.com",
            io::Cursor::new(&payload),
            MAX_STREAM_BLOB_BYTES,
        )?;
        assert_eq!(m2.sha256_hex, m1.sha256_hex);
        assert_ne!(m2.blob_id, m1.blob_id);
        assert_eq!(list_dir_names(&blobs_dir)?, vec![expected_sha.clone()]);

        // Exceeding max_bytes fails with BlobTooLarge and cleans up temp file.
        let over_err = disk_store.put_from_reader(
            "oversized.bin",
            "application/octet-stream",
            "alice@example.com",
            io::Cursor::new(&payload),
            100 * 1024,
        );
        assert!(matches!(
            over_err,
            Err(StorageError::BlobTooLarge { size, max: 102_400 }) if size > 102_400
        ));
        assert_eq!(list_dir_names(&blobs_dir)?, vec![expected_sha.clone()]);

        // Empty stream fails cleanly and cleans up temp file.
        let empty_err = disk_store.put_from_reader(
            "empty.bin",
            "application/octet-stream",
            "alice@example.com",
            io::empty(),
            MAX_STREAM_BLOB_BYTES,
        );
        assert!(matches!(empty_err, Err(StorageError::InvalidIdentifier(_))));
        assert_eq!(list_dir_names(&blobs_dir)?, vec![expected_sha.clone()]);

        // Mid-stream I/O error fails cleanly and cleans up temp file.
        let failing_reader = ChunkedReader {
            data: &payload,
            pos: 0,
            step: 8192,
            inject_interrupt: false,
            fail_after: Some(24 * 1024),
        };
        let io_err = disk_store.put_from_reader(
            "dropped.bin",
            "application/octet-stream",
            "alice@example.com",
            failing_reader,
            MAX_STREAM_BLOB_BYTES,
        );
        assert!(matches!(io_err, Err(StorageError::Io(_))));
        assert_eq!(list_dir_names(&blobs_dir)?, vec![expected_sha]);

        // In-memory streaming upload, exact boundary, overflow, and empty checks.
        let mem_meta = mem_store.put_from_reader(
            "recording.mp4",
            "video/mp4",
            "alice@example.com",
            io::Cursor::new(&payload),
            payload.len(),
        )?;
        assert_eq!(mem_meta.sha256_hex, m1.sha256_hex);
        assert_eq!(
            mem_store.get_bytes(&mem_meta.sha256_hex)?,
            Some(payload.clone())
        );

        assert!(matches!(
            mem_store.put_from_reader(
                "too-large.bin",
                "application/octet-stream",
                "alice@example.com",
                io::Cursor::new(&payload),
                payload.len() - 1,
            ),
            Err(StorageError::BlobTooLarge { .. })
        ));
        assert!(matches!(
            mem_store.put_from_reader(
                "empty.bin",
                "application/octet-stream",
                "alice@example.com",
                io::empty(),
                1024,
            ),
            Err(StorageError::InvalidIdentifier(_))
        ));
        Ok(())
    }

    #[test]
    fn get_range_and_parse_single_byte_range_behave_per_rfc9110(
    ) -> Result<(), Box<dyn std::error::Error>> {
        // Exact, open-ended, suffix, and clamped valid ranges on 10-byte resource.
        assert_eq!(parse_single_byte_range("bytes=0-0", 10), Some((0, 0)));
        assert_eq!(parse_single_byte_range("bytes=2-5", 10), Some((2, 5)));
        assert_eq!(parse_single_byte_range("bytes=0-999", 10), Some((0, 9)));
        assert_eq!(parse_single_byte_range("bytes=6-", 10), Some((6, 9)));
        assert_eq!(parse_single_byte_range("bytes=-4", 10), Some((6, 9)));
        assert_eq!(parse_single_byte_range("bytes=-500", 10), Some((0, 9)));
        assert_eq!(parse_single_byte_range("  BYTES=1-3  ", 10), Some((1, 3)));

        // Unsatisfiable, malformed, and multi-range headers rejected.
        for bad in [
            "",
            "items=0-5",
            "bytes=",
            "bytes=-",
            "bytes=-0",
            "bytes=10-",
            "bytes=10-12",
            "bytes=5-2",
            "bytes=0-1, 2-3",
            "bytes=+0-5",
            "bytes=0-1-2",
            "bytes=abc-def",
            "bytes =0-5",
            "bytes=99999999999999999999999999-1",
            "bytes=0-99999999999999999999999999",
        ] {
            assert_eq!(
                parse_single_byte_range(bad, 10),
                None,
                "expected None for header: {bad:?}"
            );
        }
        assert_eq!(parse_single_byte_range("bytes=0-0", 0), None);

        // Verify disk and in-memory get_range behavior end-to-end.
        let dir = TempTestDir::new("blobs-range")?;
        let disk_store = BlobStore::open(dir.path())?;
        let mem_store = BlobStore::in_memory();
        let data = b"0123456789abcdefghijklmnopqrstuvwxyz";
        let total = u64::try_from(data.len())?;

        let disk_meta = disk_store.put_from_reader(
            "alphabet.txt",
            "text/plain",
            "alice@example.com",
            io::Cursor::new(data),
            MAX_STREAM_BLOB_BYTES,
        )?;
        let mem_meta = mem_store.put_bytes_with_limit(
            "alphabet.txt",
            "text/plain",
            "alice@example.com",
            data,
            MAX_STREAM_BLOB_BYTES,
        )?;

        for (store, sha) in [
            (&disk_store, &disk_meta.sha256_hex),
            (&mem_store, &mem_meta.sha256_hex),
        ] {
            let (slice, len) = store.get_range(sha, 0, 9)?;
            assert_eq!(slice, b"0123456789");
            assert_eq!(len, total);

            let (start, end) =
                parse_single_byte_range("bytes=10-15", total).ok_or("valid range should parse")?;
            let (slice, len) = store.get_range(sha, start, end)?;
            assert_eq!(slice, b"abcdef");
            assert_eq!(len, total);

            let (start, end) =
                parse_single_byte_range("bytes=-6", total).ok_or("suffix range should parse")?;
            let (slice, len) = store.get_range(sha, start, end)?;
            assert_eq!(slice, b"uvwxyz");
            assert_eq!(len, total);

            // End beyond total_len clamps cleanly to EOF.
            let (slice, len) = store.get_range(sha, total - 3, total + 100)?;
            assert_eq!(slice, b"xyz");
            assert_eq!(len, total);

            // Invalid bounds rejected.
            assert!(matches!(
                store.get_range(sha, 10, 5),
                Err(StorageError::InvalidIdentifier(_))
            ));
            assert!(matches!(
                store.get_range(sha, total, total + 1),
                Err(StorageError::InvalidIdentifier(_))
            ));
            assert!(matches!(
                store.get_range("../secret.txt", 0, 5),
                Err(StorageError::InvalidIdentifier(_))
            ));
            assert!(matches!(
                store.get_range(&"f".repeat(64), 0, 5),
                Err(StorageError::BlobNotFound(_))
            ));
        }
        Ok(())
    }
}

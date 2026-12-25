//! Physically detached anti-rollback authority anchor file store.
//!
//! Workdeck keeps monotonic authority heads, append-only audit receipts, and
//! signing keys in a separate filesystem directory outside the workspace
//! `--data-dir`. Storing those files outside the workspace directory prevents
//! restoring an older workspace snapshot from silently rolling back the
//! authority anchor at the same time.
//!
//! # Security Properties
//!
//! - [`ensure_detached_from`] enforces strict path separation in both
//!   directions: the anchor directory cannot equal the workspace directory,
//!   cannot be nested inside it, and cannot be an ancestor containing it.
//!   Both lexical normalization and canonical filesystem resolution (including
//!   symlinks along existing ancestors) are checked, failing closed with
//!   [`StorageError::AuthorityAnchorConflict`].
//! - On Unix platforms, the anchor directory is created and locked down to
//!   `0700`, and all key, head, lock, and NDJSON record files use `0600`.
//! - Head updates are lock-protected and written atomically via temp file +
//!   `sync_all()` + atomic rename + POSIX parent directory fsync.
//! - NDJSON record logs are lock-protected, append-only, fsynced per write,
//!   and reject embedded newline/carriage-return injection.

use std::ffi::OsString;
use std::fs::{self, File, OpenOptions};
use std::io::{self, BufRead, BufReader, Write};
use std::path::{Component, Path, PathBuf};
use std::time::Duration;

#[cfg(unix)]
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt, PermissionsExt};

use zeroize::Zeroizing;

use crate::error::{StorageError, StorageResult};
use crate::snapshot::{atomic_write_file, FileLockGuard, DEFAULT_LOCK_TIMEOUT};

#[cfg(unix)]
use crate::snapshot::sync_parent_dir;

const MAX_SEGMENT_BYTES: usize = 128;
const LOCK_FILENAME: &str = ".anchor.lock";
const HEAD_SUFFIX: &str = ".head.json";
const RECORDS_SUFFIX: &str = ".records.ndjson";
const KEY_SUFFIX: &str = ".key";

/// Verifies that `anchor_dir` is physically detached from `workspace_dir`.
///
/// Fails closed with [`StorageError::AuthorityAnchorConflict`] if either path
/// is empty, if the two directories are identical, if `anchor_dir` is nested
/// inside `workspace_dir`, or if `workspace_dir` is nested inside `anchor_dir`.
///
/// Both lexical normalization (resolving relative paths against the current
/// working directory and collapsing `.` / `..`) and canonical filesystem paths
/// (resolving existing symlinks and deepest existing ancestors) are verified.
///
/// # Errors
///
/// Returns [`StorageError::AuthorityAnchorConflict`] on path overlap or
/// dangling symlinks, or [`StorageError::Io`] on unexpected filesystem errors.
pub fn ensure_detached_from(anchor_dir: &Path, workspace_dir: &Path) -> StorageResult<()> {
    if anchor_dir.as_os_str().is_empty() {
        return Err(StorageError::AuthorityAnchorConflict(
            "authority anchor directory path must not be empty".to_owned(),
        ));
    }
    if workspace_dir.as_os_str().is_empty() {
        return Err(StorageError::AuthorityAnchorConflict(
            "workspace data directory path must not be empty".to_owned(),
        ));
    }

    let anchor_lexical = normalize_lexical(anchor_dir)?;
    let workspace_lexical = normalize_lexical(workspace_dir)?;
    reject_overlap(
        &anchor_lexical,
        &workspace_lexical,
        anchor_dir,
        workspace_dir,
    )?;

    let anchor_canonical = canonicalize_best_effort(anchor_dir, &anchor_lexical)?;
    let workspace_canonical = canonicalize_best_effort(workspace_dir, &workspace_lexical)?;
    if let (Some(anchor_canon), Some(workspace_canon)) = (anchor_canonical, workspace_canonical) {
        reject_overlap(&anchor_canon, &workspace_canon, anchor_dir, workspace_dir)?;
    }

    Ok(())
}

/// Lock-protected, crash-safe filesystem store for a detached authority anchor.
///
/// Manages files inside a dedicated anchor directory outside `--data-dir`:
/// - `<anchor_dir>/<name>.key`: `0600` hex-encoded secret key files
/// - `<anchor_dir>/<scope_slug>.head.json`: atomically replaced JSON head state
/// - `<anchor_dir>/<scope_slug>.records.ndjson`: fsynced append-only NDJSON log
/// - `<anchor_dir>/.anchor.lock`: exclusive cross-platform coordination lock
///
/// # Examples
///
/// ```rust
/// use workdeck_storage::DetachedAnchorStore;
///
/// # fn main() -> Result<(), Box<dyn std::error::Error>> {
/// let base = std::env::temp_dir().join(format!("workdeck-doc-anchor-{}", uuid::Uuid::new_v4()));
/// let workspace = base.join("workspace");
/// let anchor = base.join("anchor");
/// std::fs::create_dir_all(&workspace)?;
///
/// let store = DetachedAnchorStore::open(&anchor, Some(&workspace))?;
/// let key = store.load_or_create_key_hex("authority", || {
///     Ok("0123456789abcdef0123456789abcdef".to_owned())
/// })?;
/// assert_eq!(key, "0123456789abcdef0123456789abcdef");
///
/// store.write_head_json_atomic("default", r#"{"seq":1}"#)?;
/// assert_eq!(store.read_head_json("default")?.as_deref(), Some(r#"{"seq":1}"#));
/// store.append_record_ndjson("default", r#"{"seq":1,"kind":"commit"}"#)?;
/// assert_eq!(store.list_scope_slugs()?, vec!["default".to_owned()]);
///
/// let _ = std::fs::remove_dir_all(&base);
/// # Ok(())
/// # }
/// ```
#[derive(Debug, Clone)]
pub struct DetachedAnchorStore {
    root: PathBuf,
    lock_timeout: Duration,
}

impl DetachedAnchorStore {
    /// Opens (or initializes) a [`DetachedAnchorStore`] at `anchor_dir`.
    ///
    /// When `workspace_dir` is `Some`, enforces [`ensure_detached_from`] both
    /// before creating the directory and again after initialization to prevent
    /// colocated or symlink-aliased anchor directories.
    ///
    /// On Unix platforms, `anchor_dir` is created and enforced with `0700`
    /// permissions.
    ///
    /// # Errors
    ///
    /// Returns [`StorageError::AuthorityAnchorConflict`] if `anchor_dir`
    /// conflicts with `workspace_dir`, [`StorageError::InvalidIdentifier`] if
    /// `anchor_dir` is empty, or [`StorageError::Io`] on filesystem errors.
    pub fn open(
        anchor_dir: impl Into<PathBuf>,
        workspace_dir: Option<&Path>,
    ) -> StorageResult<Self> {
        let root = anchor_dir.into();
        if let Some(ws) = workspace_dir {
            ensure_detached_from(&root, ws)?;
        }
        if root.as_os_str().is_empty() {
            return Err(StorageError::InvalidIdentifier(
                "anchor directory path must not be empty".to_owned(),
            ));
        }

        create_private_dir(&root)?;

        if let Some(ws) = workspace_dir {
            ensure_detached_from(&root, ws)?;
        }

        Ok(Self {
            root,
            lock_timeout: DEFAULT_LOCK_TIMEOUT,
        })
    }

    /// Configures a custom lock acquisition timeout for subsequent operations.
    #[must_use]
    pub fn with_lock_timeout(mut self, timeout: Duration) -> Self {
        self.lock_timeout = timeout;
        self
    }

    /// Returns the filesystem path of the anchor directory.
    #[must_use]
    pub fn path(&self) -> &Path {
        &self.root
    }

    /// Loads `<anchor_dir>/<name>.key`, or atomically creates it via `generate`
    /// if it does not yet exist.
    ///
    /// `name` must be a valid single-segment filename without path separators.
    /// On Unix platforms, newly created key files are written with `0600`
    /// permissions via atomic temp-file replacement.
    ///
    /// # Errors
    ///
    /// Returns [`StorageError::InvalidIdentifier`] for an unsafe `name`,
    /// [`StorageError::CorruptSnapshot`] if an existing key file is corrupt or
    /// a symlink, [`StorageError::InvalidCredential`] if `generate` returns
    /// invalid or all-zero hex material, [`StorageError::LockTimeout`], or
    /// [`StorageError::Io`].
    pub fn load_or_create_key_hex<F>(&self, name: &str, generate: F) -> StorageResult<String>
    where
        F: FnOnce() -> StorageResult<String>,
    {
        validate_safe_segment(name, "key name")?;
        let _lock = FileLockGuard::acquire(self.lock_path(), self.lock_timeout)?;
        let key_path = self.key_path(name);
        reject_non_regular_file(&key_path)?;

        match fs::read(&key_path) {
            Ok(bytes) => {
                let zeroized = Zeroizing::new(bytes);
                let text = std::str::from_utf8(&zeroized).map_err(|err| {
                    StorageError::CorruptSnapshot(format!(
                        "key file {} is not valid UTF-8: {err}",
                        key_path.display()
                    ))
                })?;
                validate_hex_key(text, "persisted key file").map_err(StorageError::CorruptSnapshot)
            }
            Err(err) if err.kind() == io::ErrorKind::NotFound => {
                let generated = Zeroizing::new(generate()?);
                let validated = validate_hex_key(&generated, "generated key")
                    .map_err(StorageError::InvalidCredential)?;
                let mut payload = Zeroizing::new(Vec::with_capacity(validated.len() + 1));
                payload.extend_from_slice(validated.as_bytes());
                payload.push(b'\n');
                atomic_write_file(&key_path, &payload)?;
                Ok(validated)
            }
            Err(err) => Err(StorageError::Io(err)),
        }
    }

    /// Reads the persisted head JSON for `scope_slug` from
    /// `<anchor_dir>/<scope_slug>.head.json`.
    ///
    /// Returns `Ok(None)` when no head has been persisted for `scope_slug`.
    ///
    /// # Errors
    ///
    /// Returns [`StorageError::InvalidIdentifier`] for an unsafe `scope_slug`,
    /// [`StorageError::CorruptSnapshot`] if the head file is empty, invalid
    /// UTF-8, malformed JSON, or a symlink, [`StorageError::LockTimeout`], or
    /// [`StorageError::Io`].
    pub fn read_head_json(&self, scope_slug: &str) -> StorageResult<Option<String>> {
        validate_safe_segment(scope_slug, "scope slug")?;
        let _lock = FileLockGuard::acquire(self.lock_path(), self.lock_timeout)?;
        let path = self.head_path(scope_slug);
        reject_non_regular_file(&path)?;

        let bytes = match fs::read(&path) {
            Ok(bytes) => bytes,
            Err(err) if err.kind() == io::ErrorKind::NotFound => return Ok(None),
            Err(err) => return Err(StorageError::Io(err)),
        };

        let text = String::from_utf8(bytes).map_err(|err| {
            StorageError::CorruptSnapshot(format!(
                "head file {} is not valid UTF-8: {err}",
                path.display()
            ))
        })?;
        if text.trim().is_empty() {
            return Err(StorageError::CorruptSnapshot(format!(
                "head file {} is empty",
                path.display()
            )));
        }
        let _: serde_json::Value = serde_json::from_str(&text).map_err(|err| {
            StorageError::CorruptSnapshot(format!(
                "head file {} contains invalid JSON: {err}",
                path.display()
            ))
        })?;
        Ok(Some(text))
    }

    /// Atomically replaces `<anchor_dir>/<scope_slug>.head.json` with `json`.
    ///
    /// Protected by an exclusive lockfile and written via temp-file creation
    /// (`0600` on Unix), `sync_all()`, atomic rename, and POSIX parent
    /// directory fsync.
    ///
    /// # Errors
    ///
    /// Returns [`StorageError::InvalidIdentifier`] for an unsafe `scope_slug`,
    /// [`StorageError::Json`] if `json` is not valid JSON,
    /// [`StorageError::LockTimeout`], or [`StorageError::Io`].
    pub fn write_head_json_atomic(&self, scope_slug: &str, json: &str) -> StorageResult<()> {
        validate_safe_segment(scope_slug, "scope slug")?;
        let _: serde_json::Value = serde_json::from_str(json)?;
        let _lock = FileLockGuard::acquire(self.lock_path(), self.lock_timeout)?;
        let path = self.head_path(scope_slug);
        reject_non_regular_file(&path)?;
        atomic_write_file(&path, json.as_bytes())
    }

    /// Reads all append-only NDJSON record lines for `scope_slug` from
    /// `<anchor_dir>/<scope_slug>.records.ndjson`.
    ///
    /// Returns an empty `Vec` if no record log exists yet for `scope_slug`.
    ///
    /// # Errors
    ///
    /// Returns [`StorageError::InvalidIdentifier`] for an unsafe `scope_slug`,
    /// [`StorageError::CorruptSnapshot`] if any non-empty line is invalid UTF-8
    /// or malformed JSON or if the path is a symlink,
    /// [`StorageError::LockTimeout`], or [`StorageError::Io`].
    pub fn read_records_ndjson(&self, scope_slug: &str) -> StorageResult<Vec<String>> {
        validate_safe_segment(scope_slug, "scope slug")?;
        let _lock = FileLockGuard::acquire(self.lock_path(), self.lock_timeout)?;
        let path = self.records_path(scope_slug);
        reject_non_regular_file(&path)?;

        let file = match File::open(&path) {
            Ok(file) => file,
            Err(err) if err.kind() == io::ErrorKind::NotFound => return Ok(Vec::new()),
            Err(err) => return Err(StorageError::Io(err)),
        };

        let reader = BufReader::new(file);
        let mut records = Vec::new();
        for (idx, line_res) in reader.lines().enumerate() {
            let line = match line_res {
                Ok(line) => line,
                Err(err) if err.kind() == io::ErrorKind::InvalidData => {
                    return Err(StorageError::CorruptSnapshot(format!(
                        "NDJSON record at line {} is not valid UTF-8: {err}",
                        idx + 1
                    )));
                }
                Err(err) => return Err(StorageError::Io(err)),
            };
            if line.trim().is_empty() {
                continue;
            }
            let _: serde_json::Value = serde_json::from_str(&line).map_err(|err| {
                StorageError::CorruptSnapshot(format!(
                    "invalid NDJSON record at line {}: {err}",
                    idx + 1
                ))
            })?;
            records.push(line);
        }
        Ok(records)
    }

    /// Appends a single JSON record line to
    /// `<anchor_dir>/<scope_slug>.records.ndjson` and calls `sync_all()`.
    ///
    /// Rejects empty lines, embedded newline (`\n`), carriage return (`\r`),
    /// NUL (`\0`), and invalid JSON before opening the log.
    ///
    /// # Errors
    ///
    /// Returns [`StorageError::InvalidIdentifier`] for an unsafe `scope_slug`
    /// or a line containing newlines/carriage returns/NUL or only whitespace,
    /// [`StorageError::Json`] if `line` is not valid JSON,
    /// [`StorageError::CorruptSnapshot`] if the target path is a symlink,
    /// [`StorageError::LockTimeout`], or [`StorageError::Io`].
    pub fn append_record_ndjson(&self, scope_slug: &str, line: &str) -> StorageResult<()> {
        validate_safe_segment(scope_slug, "scope slug")?;
        if line.contains('\n') || line.contains('\r') || line.contains('\0') {
            return Err(StorageError::InvalidIdentifier(
                "NDJSON record line must not contain newline, carriage return, or NUL characters"
                    .to_owned(),
            ));
        }
        if line.trim().is_empty() {
            return Err(StorageError::InvalidIdentifier(
                "NDJSON record line must not be empty".to_owned(),
            ));
        }
        let _: serde_json::Value = serde_json::from_str(line)?;

        let _lock = FileLockGuard::acquire(self.lock_path(), self.lock_timeout)?;
        let path = self.records_path(scope_slug);
        reject_non_regular_file(&path)?;

        let existed = path.exists();
        let mut opts = OpenOptions::new();
        opts.create(true).append(true);
        #[cfg(unix)]
        {
            opts.mode(0o600);
        }

        let mut payload = String::with_capacity(line.len() + 1);
        payload.push_str(line);
        payload.push('\n');

        let mut file = opts.open(&path)?;
        file.write_all(payload.as_bytes())?;
        file.sync_all()?;
        drop(file);

        #[cfg(unix)]
        if !existed {
            sync_parent_dir(&self.root)?;
        }
        #[cfg(not(unix))]
        let _ = existed;

        Ok(())
    }

    /// Discovers persisted `<slug>.head.json` scope slugs in sorted order.
    ///
    /// Ignores lockfiles, hidden temp files, key files, record logs,
    /// subdirectories, and symlinks.
    ///
    /// # Errors
    ///
    /// Returns [`StorageError::LockTimeout`] or [`StorageError::Io`].
    pub fn list_scope_slugs(&self) -> StorageResult<Vec<String>> {
        let _lock = FileLockGuard::acquire(self.lock_path(), self.lock_timeout)?;
        let mut slugs = Vec::new();
        for entry_res in fs::read_dir(&self.root)? {
            let entry = entry_res?;
            let file_type = entry.file_type()?;
            if !file_type.is_file() {
                continue;
            }
            let file_name = entry.file_name();
            let Some(name) = file_name.to_str() else {
                continue;
            };
            if name.starts_with('.') {
                continue;
            }
            let Some(slug) = name.strip_suffix(HEAD_SUFFIX) else {
                continue;
            };
            if validate_safe_segment(slug, "scope slug").is_ok() {
                slugs.push(slug.to_owned());
            }
        }
        slugs.sort();
        Ok(slugs)
    }

    fn lock_path(&self) -> PathBuf {
        self.root.join(LOCK_FILENAME)
    }

    fn key_path(&self, name: &str) -> PathBuf {
        self.root.join(format!("{name}{KEY_SUFFIX}"))
    }

    fn head_path(&self, scope_slug: &str) -> PathBuf {
        self.root.join(format!("{scope_slug}{HEAD_SUFFIX}"))
    }

    fn records_path(&self, scope_slug: &str) -> PathBuf {
        self.root.join(format!("{scope_slug}{RECORDS_SUFFIX}"))
    }
}

fn create_private_dir(path: &Path) -> StorageResult<()> {
    #[cfg(unix)]
    {
        fs::DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(path)?;
        fs::set_permissions(path, fs::Permissions::from_mode(0o700))?;
    }
    #[cfg(not(unix))]
    {
        fs::create_dir_all(path)?;
    }
    Ok(())
}

fn reject_non_regular_file(path: &Path) -> StorageResult<()> {
    match fs::symlink_metadata(path) {
        Ok(meta) if meta.file_type().is_symlink() => Err(StorageError::CorruptSnapshot(format!(
            "refusing to follow symlink inside anchor directory: {}",
            path.display()
        ))),
        Ok(meta) if !meta.file_type().is_file() => Err(StorageError::CorruptSnapshot(format!(
            "expected regular file inside anchor directory: {}",
            path.display()
        ))),
        Ok(_) => Ok(()),
        Err(err) if err.kind() == io::ErrorKind::NotFound => Ok(()),
        Err(err) => Err(StorageError::Io(err)),
    }
}

fn reject_overlap(
    anchor_norm: &Path,
    workspace_norm: &Path,
    anchor_raw: &Path,
    workspace_raw: &Path,
) -> StorageResult<()> {
    if anchor_norm == workspace_norm {
        return Err(StorageError::AuthorityAnchorConflict(format!(
            "authority anchor directory {} must not equal workspace data directory {}",
            anchor_raw.display(),
            workspace_raw.display()
        )));
    }
    if anchor_norm.starts_with(workspace_norm) {
        return Err(StorageError::AuthorityAnchorConflict(format!(
            "authority anchor directory {} must not be nested inside workspace data directory {}",
            anchor_raw.display(),
            workspace_raw.display()
        )));
    }
    if workspace_norm.starts_with(anchor_norm) {
        return Err(StorageError::AuthorityAnchorConflict(format!(
            "workspace data directory {} must not be nested inside authority anchor directory {}",
            workspace_raw.display(),
            anchor_raw.display()
        )));
    }
    Ok(())
}

fn absolutize(path: &Path) -> StorageResult<PathBuf> {
    if path.is_absolute() {
        Ok(path.to_path_buf())
    } else {
        Ok(std::env::current_dir()?.join(path))
    }
}

fn normalize_lexical(path: &Path) -> StorageResult<PathBuf> {
    let abs = absolutize(path)?;
    Ok(collapse_components(&abs))
}

fn collapse_components(path: &Path) -> PathBuf {
    let mut normalized = PathBuf::new();
    let mut normal_depth = 0usize;
    for component in path.components() {
        match component {
            Component::Prefix(prefix) => {
                normalized.push(prefix.as_os_str());
                normal_depth = 0;
            }
            Component::RootDir => {
                normalized.push(component.as_os_str());
                normal_depth = 0;
            }
            Component::CurDir => {}
            Component::ParentDir => {
                if normal_depth > 0 {
                    normalized.pop();
                    normal_depth -= 1;
                }
            }
            Component::Normal(part) => {
                normalized.push(part);
                normal_depth += 1;
            }
        }
    }
    normalized
}

fn canonicalize_best_effort(raw_path: &Path, lexical: &Path) -> StorageResult<Option<PathBuf>> {
    let abs = absolutize(raw_path)?;
    if let Some(resolved) = canonicalize_walk(&abs)? {
        return Ok(Some(resolved));
    }
    canonicalize_walk(lexical)
}

fn canonicalize_walk(start: &Path) -> StorageResult<Option<PathBuf>> {
    let mut current = start.to_path_buf();
    let mut tail: Vec<OsString> = Vec::new();

    loop {
        match fs::canonicalize(&current) {
            Ok(mut canon) => {
                for segment in tail.into_iter().rev() {
                    canon.push(segment);
                }
                return Ok(Some(collapse_components(&canon)));
            }
            Err(err) if err.kind() == io::ErrorKind::NotFound => {
                if let Ok(meta) = fs::symlink_metadata(&current) {
                    if meta.file_type().is_symlink() {
                        return Err(StorageError::AuthorityAnchorConflict(format!(
                            "path contains a dangling symlink: {}",
                            current.display()
                        )));
                    }
                }
                let Some(file_name) = current.file_name() else {
                    return Ok(None);
                };
                tail.push(file_name.to_os_string());
                let Some(parent) = current.parent() else {
                    return Ok(None);
                };
                if parent == current {
                    return Ok(None);
                }
                current = parent.to_path_buf();
            }
            Err(err) => return Err(StorageError::Io(err)),
        }
    }
}

fn validate_safe_segment(segment: &str, label: &str) -> StorageResult<()> {
    if segment.is_empty() || segment.len() > MAX_SEGMENT_BYTES {
        return Err(StorageError::InvalidIdentifier(format!(
            "{label} must be 1..={MAX_SEGMENT_BYTES} ASCII characters"
        )));
    }
    if segment.starts_with('.') || segment.ends_with('.') || segment.contains("..") {
        return Err(StorageError::InvalidIdentifier(format!(
            "{label} must be a single safe filename segment without leading/trailing dots or '..'"
        )));
    }
    if !segment
        .bytes()
        .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.'))
    {
        return Err(StorageError::InvalidIdentifier(format!(
            "{label} may contain only ASCII letters, digits, '-', '_', and '.'"
        )));
    }
    let stem = segment.split('.').next().unwrap_or(segment);
    if is_windows_reserved_device_name(stem) {
        return Err(StorageError::InvalidIdentifier(format!(
            "{label} must not use reserved device name '{stem}'"
        )));
    }
    Ok(())
}

fn is_windows_reserved_device_name(stem: &str) -> bool {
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

fn validate_hex_key(raw: &str, context: &str) -> Result<String, String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err(format!("{context} must not be empty"));
    }
    if !trimmed.len().is_multiple_of(2) {
        return Err(format!(
            "{context} must contain an even number of hex characters"
        ));
    }
    if !trimmed.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err(format!("{context} must contain only ASCII hex digits"));
    }
    if trimmed.bytes().all(|b| b == b'0') {
        return Err(format!("{context} must not be all zeroes"));
    }
    Ok(trimmed.to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::TempTestDir;

    #[test]
    fn ensure_detached_from_rejects_identical_child_and_parent_and_accepts_siblings(
    ) -> Result<(), Box<dyn std::error::Error>> {
        let base = TempTestDir::new("detached-paths")?;
        let workspace = base.path().join("workspace");
        let sibling_anchor = base.path().join("anchor");
        let prefix_sibling = base.path().join("workspace-anchor");
        let nested_child = workspace.join("anchor");
        let deep_child = workspace.join("nested").join("anchor");
        fs::create_dir_all(&workspace)?;

        // Sibling directories (including shared string prefix) are accepted.
        ensure_detached_from(&sibling_anchor, &workspace)?;
        ensure_detached_from(&prefix_sibling, &workspace)?;

        // Identical directory (including with `.` / `..` traversal) is rejected.
        assert!(matches!(
            ensure_detached_from(&workspace, &workspace),
            Err(StorageError::AuthorityAnchorConflict(_))
        ));
        assert!(matches!(
            ensure_detached_from(&workspace.join("sub").join(".."), &workspace),
            Err(StorageError::AuthorityAnchorConflict(_))
        ));

        // Anchor nested inside workspace is rejected (even before creation).
        assert!(matches!(
            ensure_detached_from(&nested_child, &workspace),
            Err(StorageError::AuthorityAnchorConflict(_))
        ));
        assert!(matches!(
            ensure_detached_from(&deep_child, &workspace),
            Err(StorageError::AuthorityAnchorConflict(_))
        ));

        // Workspace nested inside anchor (anchor is parent of workspace) is rejected.
        assert!(matches!(
            ensure_detached_from(base.path(), &workspace),
            Err(StorageError::AuthorityAnchorConflict(_))
        ));

        // Empty paths fail closed.
        assert!(matches!(
            ensure_detached_from(Path::new(""), &workspace),
            Err(StorageError::AuthorityAnchorConflict(_))
        ));
        assert!(matches!(
            ensure_detached_from(&sibling_anchor, Path::new("")),
            Err(StorageError::AuthorityAnchorConflict(_))
        ));

        // Opening DetachedAnchorStore enforces detachment before creating directories.
        assert!(matches!(
            DetachedAnchorStore::open(&nested_child, Some(&workspace)),
            Err(StorageError::AuthorityAnchorConflict(_))
        ));
        assert!(
            !nested_child.exists(),
            "rejected nested anchor directory must not be created"
        );
        Ok(())
    }

    #[cfg(unix)]
    #[test]
    fn ensure_detached_from_rejects_symlink_aliases_into_workspace(
    ) -> Result<(), Box<dyn std::error::Error>> {
        use std::os::unix::fs::symlink;

        let base = TempTestDir::new("detached-symlink")?;
        let workspace = base.path().join("workspace");
        let workspace_sub = workspace.join("inner");
        fs::create_dir_all(&workspace_sub)?;

        // Symlink directly aliasing workspace directory.
        let alias_link = base.path().join("alias");
        symlink(&workspace, &alias_link)?;
        assert!(matches!(
            ensure_detached_from(&alias_link, &workspace),
            Err(StorageError::AuthorityAnchorConflict(_))
        ));
        // Non-existent child beneath a symlink into workspace.
        assert!(matches!(
            ensure_detached_from(&alias_link.join("child"), &workspace),
            Err(StorageError::AuthorityAnchorConflict(_))
        ));

        // Symlink to workspace/inner followed by `..` resolves to workspace!
        let inner_link_parent = base.path().join("outside");
        fs::create_dir_all(&inner_link_parent)?;
        let inner_link = inner_link_parent.join("link");
        symlink(&workspace_sub, &inner_link)?;
        assert!(matches!(
            ensure_detached_from(&inner_link.join(".."), &workspace),
            Err(StorageError::AuthorityAnchorConflict(_))
        ));
        assert!(matches!(
            ensure_detached_from(&inner_link.join("..").join("new-anchor"), &workspace),
            Err(StorageError::AuthorityAnchorConflict(_))
        ));

        // Dangling symlink fails closed.
        let dangling = base.path().join("dangling");
        symlink(workspace.join("does-not-exist"), &dangling)?;
        assert!(matches!(
            ensure_detached_from(&dangling, &workspace),
            Err(StorageError::AuthorityAnchorConflict(_))
        ));
        Ok(())
    }

    #[test]
    fn detached_store_key_creation_permissions_and_reload() -> Result<(), Box<dyn std::error::Error>>
    {
        let base = TempTestDir::new("detached-key")?;
        let workspace = base.path().join("workspace");
        let anchor = base.path().join("anchor");
        fs::create_dir_all(&workspace)?;

        let store = DetachedAnchorStore::open(&anchor, Some(&workspace))?;
        assert_eq!(store.path(), anchor.as_path());

        #[cfg(unix)]
        {
            let dir_mode = fs::metadata(&anchor)?.permissions().mode() & 0o777;
            assert_eq!(dir_mode, 0o700, "anchor directory must use 0700 on Unix");
        }

        let expected_hex = "a1b2c3d4e5f60718293a4b5c6d7e8f90a1b2c3d4e5f60718293a4b5c6d7e8f90";
        let mut generator_calls = 0usize;
        let created = store.load_or_create_key_hex("authority-ed25519", || {
            generator_calls += 1;
            Ok(expected_hex.to_owned())
        })?;
        assert_eq!(created, expected_hex);
        assert_eq!(generator_calls, 1);

        #[cfg(unix)]
        {
            let key_mode = fs::metadata(anchor.join("authority-ed25519.key"))?
                .permissions()
                .mode()
                & 0o777;
            assert_eq!(key_mode, 0o600, "key file must use 0600 on Unix");
        }

        // Second call loads existing key without invoking generator.
        let reloaded = store.load_or_create_key_hex("authority-ed25519", || {
            generator_calls += 1;
            Ok("ffffffffffffffffffffffffffffffff".to_owned())
        })?;
        assert_eq!(reloaded, expected_hex);
        assert_eq!(generator_calls, 1);

        // Unsafe key names are rejected cleanly.
        for bad_name in [
            "",
            ".",
            "..",
            "../escape",
            "sub/key",
            "sub\\key",
            ".hidden",
            "foo..bar",
            "CON",
        ] {
            assert!(
                matches!(
                    store.load_or_create_key_hex(bad_name, || Ok("deadbeef".to_owned())),
                    Err(StorageError::InvalidIdentifier(_))
                ),
                "expected InvalidIdentifier for key name {bad_name:?}"
            );
        }

        // Invalid generated hex keys are rejected without writing a key file.
        for bad_hex in ["", "xyz1", "abc", "00000000"] {
            assert!(matches!(
                store.load_or_create_key_hex("bad-gen", || Ok(bad_hex.to_owned())),
                Err(StorageError::InvalidCredential(_))
            ));
            assert!(!anchor.join("bad-gen.key").exists());
        }
        Ok(())
    }

    #[test]
    fn detached_store_head_ndjson_newline_rejection_and_scope_discovery(
    ) -> Result<(), Box<dyn std::error::Error>> {
        let base = TempTestDir::new("detached-ops")?;
        let workspace = base.path().join("workspace");
        let anchor = base.path().join("anchor");
        fs::create_dir_all(&workspace)?;

        let store = DetachedAnchorStore::open(&anchor, Some(&workspace))?;

        // Initially empty.
        assert_eq!(store.read_head_json("workspace-alpha")?, None);
        assert!(store.read_records_ndjson("workspace-alpha")?.is_empty());
        assert!(store.list_scope_slugs()?.is_empty());

        // Atomic head write, reload, and overwrite.
        let head_v1 = r#"{"scope":"workspace-alpha","seq":1,"digest":"aa11"}"#;
        let head_v2 = r#"{"scope":"workspace-alpha","seq":2,"digest":"bb22"}"#;
        store.write_head_json_atomic("workspace-alpha", head_v1)?;
        assert_eq!(
            store.read_head_json("workspace-alpha")?.as_deref(),
            Some(head_v1)
        );
        store.write_head_json_atomic("workspace-alpha", head_v2)?;
        assert_eq!(
            store.read_head_json("workspace-alpha")?.as_deref(),
            Some(head_v2)
        );

        #[cfg(unix)]
        {
            let head_mode = fs::metadata(anchor.join("workspace-alpha.head.json"))?
                .permissions()
                .mode()
                & 0o777;
            assert_eq!(head_mode, 0o600, "head file must use 0600 on Unix");
        }

        // Invalid head JSON is rejected before touching disk.
        assert!(matches!(
            store.write_head_json_atomic("workspace-alpha", "{not-json"),
            Err(StorageError::Json(_))
        ));
        assert_eq!(
            store.read_head_json("workspace-alpha")?.as_deref(),
            Some(head_v2)
        );

        // Append-only NDJSON records round-trip in exact order.
        let rec1 = r#"{"seq":1,"event":"anchor_init"}"#;
        let rec2 = r#"{"seq":2,"event":"state_commit"}"#;
        store.append_record_ndjson("workspace-alpha", rec1)?;
        store.append_record_ndjson("workspace-alpha", rec2)?;
        assert_eq!(
            store.read_records_ndjson("workspace-alpha")?,
            vec![rec1.to_owned(), rec2.to_owned()]
        );

        #[cfg(unix)]
        {
            let rec_mode = fs::metadata(anchor.join("workspace-alpha.records.ndjson"))?
                .permissions()
                .mode()
                & 0o777;
            assert_eq!(rec_mode, 0o600, "NDJSON log must use 0600 on Unix");
        }

        // Embedded newline / CR / NUL / blank injection is rejected.
        for bad_line in [
            "{\"seq\":3}\n{\"seq\":4}",
            "{\"seq\":3}\r\n{\"seq\":4}",
            "{\"seq\":3}\r{\"seq\":4}",
            "{\"seq\":3}\0",
            "",
            "   ",
        ] {
            assert!(
                matches!(
                    store.append_record_ndjson("workspace-alpha", bad_line),
                    Err(StorageError::InvalidIdentifier(_))
                ),
                "expected InvalidIdentifier for record line {bad_line:?}"
            );
        }
        assert_eq!(store.read_records_ndjson("workspace-alpha")?.len(), 2);

        // Scope discovery finds persisted `<slug>.head.json` files sorted and ignores
        // key files, NDJSON logs, hidden files, and subdirectories.
        store.write_head_json_atomic("org.beta", r#"{"seq":1}"#)?;
        store.write_head_json_atomic("alpha_01", r#"{"seq":1}"#)?;
        let _ = store.load_or_create_key_hex("signing", || Ok("1234abcd".to_owned()))?;
        fs::write(anchor.join(".ignored.head.json"), b"{}")?;
        fs::create_dir_all(anchor.join("subdir.head.json"))?;

        assert_eq!(
            store.list_scope_slugs()?,
            vec![
                "alpha_01".to_owned(),
                "org.beta".to_owned(),
                "workspace-alpha".to_owned(),
            ]
        );
        assert!(
            !anchor.join(LOCK_FILENAME).exists(),
            "lockfile must be released"
        );
        Ok(())
    }

    #[test]
    fn detached_store_corruption_relative_paths_and_concurrent_safety(
    ) -> Result<(), Box<dyn std::error::Error>> {
        use std::sync::Arc;
        use std::thread;

        // Relative `.` conflicts with the current working directory.
        let cwd = std::env::current_dir()?;
        assert!(matches!(
            ensure_detached_from(Path::new("."), &cwd),
            Err(StorageError::AuthorityAnchorConflict(_))
        ));

        // Opening without workspace_dir rejects empty path and succeeds on valid dir.
        assert!(matches!(
            DetachedAnchorStore::open(Path::new(""), None),
            Err(StorageError::InvalidIdentifier(_))
        ));

        let base = TempTestDir::new("detached-hardening")?;
        let anchor = base.path().join("anchor");
        let store = Arc::new(DetachedAnchorStore::open(&anchor, None)?);

        // Corrupt existing key / head / NDJSON files fail closed with CorruptSnapshot.
        fs::write(anchor.join("corrupt.key"), b"not-valid-hex\n")?;
        assert!(matches!(
            store.load_or_create_key_hex("corrupt", || Ok("deadbeef".to_owned())),
            Err(StorageError::CorruptSnapshot(_))
        ));

        fs::write(anchor.join("bad-head.head.json"), b"{broken")?;
        assert!(matches!(
            store.read_head_json("bad-head"),
            Err(StorageError::CorruptSnapshot(_))
        ));

        fs::write(anchor.join("bad-log.records.ndjson"), b"{\"ok\":1}\n{bad\n")?;
        assert!(matches!(
            store.read_records_ndjson("bad-log"),
            Err(StorageError::CorruptSnapshot(_))
        ));

        // Symlinked files inside the anchor directory are rejected and skipped by discovery.
        #[cfg(unix)]
        {
            use std::os::unix::fs::symlink;
            let decoy = base.path().join("decoy.json");
            fs::write(&decoy, br#"{"seq":999}"#)?;
            symlink(&decoy, anchor.join("sym-scope.head.json"))?;
            assert!(matches!(
                store.read_head_json("sym-scope"),
                Err(StorageError::CorruptSnapshot(_))
            ));
            assert!(!store.list_scope_slugs()?.contains(&"sym-scope".to_owned()));
        }

        // Concurrent key initialization converges and concurrent NDJSON appends never interleave.
        let workers = 6usize;
        let records_per_worker = 8usize;
        let mut handles = Vec::with_capacity(workers);
        for worker in 0..workers {
            let store_cloned = Arc::clone(&store);
            handles.push(thread::spawn(move || -> StorageResult<String> {
                let candidate = format!("{:032x}", worker + 1);
                let key = store_cloned.load_or_create_key_hex("shared", || Ok(candidate))?;
                for seq in 0..records_per_worker {
                    let rec = format!(r#"{{"worker":{worker},"seq":{seq}}}"#);
                    store_cloned.append_record_ndjson("concurrent-scope", &rec)?;
                }
                store_cloned.write_head_json_atomic(
                    "concurrent-scope",
                    &format!(r#"{{"last_worker":{worker}}}"#),
                )?;
                Ok(key)
            }));
        }

        let mut observed_keys = Vec::with_capacity(workers);
        for handle in handles {
            let res = handle
                .join()
                .map_err(|_| StorageError::CorruptSnapshot("worker thread panicked".to_owned()))?;
            observed_keys.push(res?);
        }
        assert!(observed_keys.windows(2).all(|pair| pair[0] == pair[1]));
        assert_eq!(
            store.read_records_ndjson("concurrent-scope")?.len(),
            workers * records_per_worker
        );
        assert!(store.read_head_json("concurrent-scope")?.is_some());
        assert!(!anchor.join(LOCK_FILENAME).exists());
        Ok(())
    }
}

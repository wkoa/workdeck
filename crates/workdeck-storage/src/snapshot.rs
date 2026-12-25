//! Crash-safe atomic JSON snapshot persistence, append-only event journal,
//! cross-platform file locking, and verified workspace backup export.

use std::fs::{self, File, OpenOptions};
use std::io::{self, BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::thread;
use std::time::{Duration, Instant};

#[cfg(unix)]
use std::os::unix::fs::OpenOptionsExt;

use chrono::{DateTime, Utc};
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use subtle::ConstantTimeEq;
use uuid::Uuid;

use crate::error::{StorageError, StorageResult};

/// Current storage snapshot schema version (`1` for Workdeck `1.0.0` GA).
///
/// Legacy `v0.5.0` snapshots lacking an explicit `schema_version` field default to `0`
/// and are forward-migrated on load via [`AtomicJsonStore::load_or_migrate`].
pub const CURRENT_STORAGE_SCHEMA_VERSION: u32 = 1;

/// Validates a persisted snapshot's schema version against `max_supported`.
///
/// Versions in `0..=max_supported` are accepted (`0` covers legacy `v0.5.0` snapshots
/// written before explicit schema version tracking). Any version greater than
/// `max_supported` fails closed with [`StorageError::UnsupportedSchemaVersion`].
///
/// # Errors
///
/// Returns [`StorageError::UnsupportedSchemaVersion`] when `found > max_supported`.
pub fn validate_schema_version(found: u32, max_supported: u32) -> StorageResult<()> {
    if found > max_supported {
        return Err(StorageError::UnsupportedSchemaVersion {
            found,
            max_supported,
        });
    }
    Ok(())
}

/// Default maximum wait duration when acquiring [`FileLockGuard`].
pub const DEFAULT_LOCK_TIMEOUT: Duration = Duration::from_secs(10);

const INITIAL_LOCK_POLL_MS: u64 = 2;
const MAX_LOCK_POLL_MS: u64 = 25;

/// Exclusive cross-platform filesystem lock guard backed by a unique `create_new` lockfile.
///
/// On Windows NTFS, recently deleted files can transiently remain in a delete-pending state
/// and raise `PermissionDenied` on `create_new`. To prevent lock races on Windows:
/// - Acquisition retries on both `AlreadyExists` and (on Windows) `PermissionDenied`.
/// - Dropping the guard on Windows performs a tombstone rename to a unique sibling filename
///   before removing the tombstone, freeing the canonical lock path immediately.
#[derive(Debug)]
pub struct FileLockGuard {
    lock_path: PathBuf,
}

impl FileLockGuard {
    /// Acquires an exclusive lock at `lock_path`, retrying with bounded backoff up to `timeout`.
    ///
    /// # Errors
    ///
    /// Returns [`StorageError::LockTimeout`] if the lock remains held past `timeout`,
    /// or [`StorageError::Io`] on underlying filesystem errors.
    pub fn acquire(lock_path: impl Into<PathBuf>, timeout: Duration) -> Result<Self, StorageError> {
        let lock_path = lock_path.into();
        if let Some(parent) = lock_path.parent() {
            if !parent.as_os_str().is_empty() {
                fs::create_dir_all(parent)?;
            }
        }

        let deadline = Instant::now() + timeout;
        let mut backoff_ms = INITIAL_LOCK_POLL_MS;

        loop {
            let mut opts = OpenOptions::new();
            opts.write(true).create_new(true);
            #[cfg(unix)]
            {
                opts.mode(0o600);
            }

            match opts.open(&lock_path) {
                Ok(mut file) => {
                    let meta = format!(
                        "pid={}\nacquired_at={}\n",
                        std::process::id(),
                        Utc::now().to_rfc3339()
                    );
                    if let Err(err) = file.write_all(meta.as_bytes()).and_then(|()| file.flush()) {
                        drop(file);
                        let _ = fs::remove_file(&lock_path);
                        return Err(StorageError::Io(err));
                    }
                    return Ok(Self { lock_path });
                }
                Err(err)
                    if err.kind() == io::ErrorKind::AlreadyExists
                        || (cfg!(windows) && err.kind() == io::ErrorKind::PermissionDenied) =>
                {
                    let now = Instant::now();
                    if now >= deadline {
                        return Err(StorageError::LockTimeout(format!(
                            "timed out after {} ms waiting for {}",
                            timeout.as_millis(),
                            lock_path.display()
                        )));
                    }
                    let remaining = deadline.saturating_duration_since(now);
                    let sleep_dur = Duration::from_millis(backoff_ms).min(remaining);
                    thread::sleep(sleep_dur);
                    backoff_ms = (backoff_ms.saturating_mul(2)).min(MAX_LOCK_POLL_MS);
                }
                Err(err) => return Err(StorageError::Io(err)),
            }
        }
    }

    /// Returns the filesystem path of the active lockfile.
    #[must_use]
    pub fn lock_path(&self) -> &Path {
        &self.lock_path
    }
}

#[cfg(any(windows, test))]
fn tombstone_path_for(lock_path: &Path) -> PathBuf {
    let base = lock_path
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or("state.lock");
    let tombstone_name = format!(".{base}.released.{}", Uuid::new_v4());
    match lock_path.parent() {
        Some(parent) if !parent.as_os_str().is_empty() => parent.join(tombstone_name),
        _ => PathBuf::from(tombstone_name),
    }
}

impl Drop for FileLockGuard {
    fn drop(&mut self) {
        #[cfg(windows)]
        {
            let tombstone = tombstone_path_for(&self.lock_path);
            if fs::rename(&self.lock_path, &tombstone).is_ok() {
                let _ = fs::remove_file(&tombstone);
                return;
            }
        }
        let _ = fs::remove_file(&self.lock_path);
    }
}

/// Self-verifying workspace backup bundle produced by [`AtomicJsonStore::export_verified_bundle`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct VerifiedBackupBundle {
    /// UTC timestamp when the backup bundle was exported.
    pub exported_at: DateTime<Utc>,
    /// Lowercase SHA-256 hex digest of `snapshot_json` UTF-8 bytes.
    pub sha256_hex: String,
    /// Raw UTF-8 JSON contents of `state.json`.
    pub snapshot_json: String,
}

/// Storage footprint and journal depth metrics for an [`AtomicJsonStore`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StorageStats {
    /// Whether `<root>/state.json` currently exists on disk.
    pub snapshot_exists: bool,
    /// Byte length of `<root>/state.json` (`0` when no snapshot exists).
    pub snapshot_bytes: u64,
    /// Byte length of `<root>/events.jsonl` (`0` when no journal exists or after compaction).
    pub journal_bytes: u64,
    /// Number of non-empty JSONL event records currently in `<root>/events.jsonl`.
    pub journal_entries: usize,
}

impl VerifiedBackupBundle {
    /// Verifies that `sha256_hex` matches the SHA-256 digest of `snapshot_json`
    /// using constant-time byte comparison.
    #[must_use]
    pub fn verify_integrity(&self) -> bool {
        if self.sha256_hex.len() != 64
            || !self
                .sha256_hex
                .bytes()
                .all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
        {
            return false;
        }
        let expected = hex::encode(Sha256::digest(self.snapshot_json.as_bytes()));
        bool::from(expected.as_bytes().ct_eq(self.sha256_hex.as_bytes()))
    }
}

/// Crash-safe JSON snapshot and append-only JSONL journal store.
///
/// Manages three files inside its root directory:
/// - `<root>/state.json`: latest atomically replaced snapshot
/// - `<root>/events.jsonl`: append-only newline-delimited JSON event log
/// - `<root>/state.lock`: exclusive cross-platform coordination lockfile
///
/// # Examples
///
/// ```rust
/// use serde::{Deserialize, Serialize};
/// use workdeck_storage::AtomicJsonStore;
///
/// #[derive(Debug, PartialEq, Eq, Serialize, Deserialize)]
/// struct DemoState {
///     revision: u64,
/// }
///
/// # fn main() -> Result<(), Box<dyn std::error::Error>> {
/// let dir = std::env::temp_dir().join(format!("workdeck-doc-snap-{}", uuid::Uuid::new_v4()));
/// let store = AtomicJsonStore::open(&dir)?;
/// assert_eq!(store.load_snapshot::<DemoState>()?, None);
/// store.save_snapshot(&DemoState { revision: 1 })?;
/// assert_eq!(store.load_snapshot::<DemoState>()?, Some(DemoState { revision: 1 }));
/// let bundle = store.export_verified_bundle()?;
/// assert!(bundle.verify_integrity());
/// let _ = std::fs::remove_dir_all(&dir);
/// # Ok(())
/// # }
/// ```
#[derive(Debug, Clone)]
pub struct AtomicJsonStore {
    root: PathBuf,
    lock_timeout: Duration,
}

impl AtomicJsonStore {
    /// Opens (or initializes) an [`AtomicJsonStore`] rooted at `root`.
    ///
    /// # Errors
    ///
    /// Returns [`StorageError::Io`] if the root directory cannot be created.
    pub fn open(root: impl Into<PathBuf>) -> Result<Self, StorageError> {
        let root = root.into();
        fs::create_dir_all(&root)?;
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

    /// Returns the root directory managed by this store.
    #[must_use]
    pub fn root(&self) -> &Path {
        &self.root
    }

    /// Returns the path to `<root>/state.json`.
    #[must_use]
    pub fn snapshot_path(&self) -> PathBuf {
        self.root.join("state.json")
    }

    /// Returns the path to `<root>/events.jsonl`.
    #[must_use]
    pub fn journal_path(&self) -> PathBuf {
        self.root.join("events.jsonl")
    }

    /// Returns the path to `<root>/state.lock`.
    #[must_use]
    pub fn lock_path(&self) -> PathBuf {
        self.root.join("state.lock")
    }

    /// Serializes `value` as pretty-printed JSON and atomically replaces `<root>/state.json`.
    ///
    /// The write is protected by [`FileLockGuard`], staged to a unique sibling `.tmp` file
    /// with Unix `0600` permissions, flushed with `sync_all()`, atomically swapped into place,
    /// and followed by parent directory fsync on POSIX platforms.
    ///
    /// # Errors
    ///
    /// Returns [`StorageError::LockTimeout`], [`StorageError::Json`], or [`StorageError::Io`].
    pub fn save_snapshot<T: Serialize>(&self, value: &T) -> Result<(), StorageError> {
        let _lock = FileLockGuard::acquire(self.lock_path(), self.lock_timeout)?;
        self.save_snapshot_unlocked(value)
    }

    /// Loads and deserializes `<root>/state.json`.
    ///
    /// Returns `Ok(None)` cleanly on first boot when `state.json` does not yet exist.
    ///
    /// # Errors
    ///
    /// Returns [`StorageError::CorruptSnapshot`] if the snapshot file exists but contains
    /// empty or malformed JSON, [`StorageError::LockTimeout`] if the lock cannot be acquired,
    /// or [`StorageError::Io`] on filesystem errors.
    pub fn load_snapshot<T: DeserializeOwned>(&self) -> Result<Option<T>, StorageError> {
        let _lock = FileLockGuard::acquire(self.lock_path(), self.lock_timeout)?;
        self.load_snapshot_unlocked()
    }

    /// Loads `<root>/state.json`, invokes `migrate` on the deserialized value, and
    /// atomically re-persists the snapshot when `migrate` returns `Ok(true)`.
    ///
    /// Returns `Ok(None)` cleanly on first boot when `state.json` does not yet exist
    /// without invoking `migrate`. Both the load and any conditional atomic save execute
    /// under a single exclusive [`FileLockGuard`] acquisition so concurrent processes
    /// cannot race during schema migration.
    ///
    /// # Errors
    ///
    /// Returns [`StorageError::CorruptSnapshot`] if `state.json` is empty or malformed JSON,
    /// propagates any [`StorageError`] returned by `migrate` (such as
    /// [`StorageError::UnsupportedSchemaVersion`]) without modifying disk state, or returns
    /// [`StorageError::LockTimeout`], [`StorageError::Json`], or [`StorageError::Io`].
    pub fn load_or_migrate<T, F>(&self, migrate: F) -> StorageResult<Option<T>>
    where
        T: Serialize + DeserializeOwned,
        F: FnOnce(&mut T) -> StorageResult<bool>,
    {
        let _lock = FileLockGuard::acquire(self.lock_path(), self.lock_timeout)?;
        let Some(mut value) = self.load_snapshot_unlocked::<T>()? else {
            return Ok(None);
        };
        let migrated = migrate(&mut value)?;
        if migrated {
            self.save_snapshot_unlocked(&value)?;
        }
        Ok(Some(value))
    }

    fn save_snapshot_unlocked<T: Serialize>(&self, value: &T) -> StorageResult<()> {
        let mut payload = serde_json::to_vec_pretty(value)?;
        payload.push(b'\n');
        atomic_write_file(&self.snapshot_path(), &payload)
    }

    fn load_snapshot_unlocked<T: DeserializeOwned>(&self) -> StorageResult<Option<T>> {
        let path = self.snapshot_path();
        let bytes = match fs::read(&path) {
            Ok(bytes) => bytes,
            Err(err) if err.kind() == io::ErrorKind::NotFound => return Ok(None),
            Err(err) => return Err(StorageError::Io(err)),
        };

        if bytes.iter().all(|b| b.is_ascii_whitespace()) {
            return Err(StorageError::CorruptSnapshot(
                "snapshot file is empty".to_owned(),
            ));
        }

        let parsed = serde_json::from_slice(&bytes).map_err(|err| {
            StorageError::CorruptSnapshot(format!("invalid snapshot JSON: {err}"))
        })?;
        Ok(Some(parsed))
    }

    /// Preserve the original byte stream before a schema upgrade. Repeated
    /// starts do not overwrite an earlier restore point or follow a symlink.
    pub fn preserve_legacy_snapshot(&self) -> Result<PathBuf, StorageError> {
        let _lock = FileLockGuard::acquire(self.lock_path(), self.lock_timeout)?;
        let bytes = fs::read(self.snapshot_path())?;
        let digest = hex::encode(Sha256::digest(&bytes));
        let backup = self.root.join(format!("state.v1-{digest}.json"));
        match fs::symlink_metadata(&backup) {
            Ok(meta) if meta.is_file() && fs::read(&backup)? == bytes => (),
            Ok(_) => {
                return Err(StorageError::CorruptSnapshot(
                    "old snapshot backup does not match".into(),
                ))
            }
            Err(e) if e.kind() == io::ErrorKind::NotFound => atomic_write_file(&backup, &bytes)?,
            Err(e) => return Err(e.into()),
        }
        Ok(backup)
    }

    /// Appends a single JSON-encoded event line to `<root>/events.jsonl` and calls `sync_all()`.
    ///
    /// # Errors
    ///
    /// Returns [`StorageError::LockTimeout`], [`StorageError::Json`], or [`StorageError::Io`].
    pub fn append_journal_event<T: Serialize>(&self, event: &T) -> Result<(), StorageError> {
        let _lock = FileLockGuard::acquire(self.lock_path(), self.lock_timeout)?;
        let mut line = serde_json::to_string(event)?;
        line.push('\n');

        let path = self.journal_path();
        let existed = path.exists();
        let mut opts = OpenOptions::new();
        opts.create(true).append(true);
        #[cfg(unix)]
        {
            opts.mode(0o600);
        }

        let mut file = opts.open(&path)?;
        file.write_all(line.as_bytes())?;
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

    /// Reads and deserializes all recorded events from `<root>/events.jsonl`.
    ///
    /// Returns an empty `Vec` if no journal file exists yet.
    ///
    /// # Errors
    ///
    /// Returns [`StorageError::CorruptSnapshot`] if any journal line is malformed JSON,
    /// [`StorageError::LockTimeout`] if the lock cannot be acquired, or [`StorageError::Io`].
    pub fn read_journal_events<T: DeserializeOwned>(&self) -> Result<Vec<T>, StorageError> {
        let _lock = FileLockGuard::acquire(self.lock_path(), self.lock_timeout)?;
        let path = self.journal_path();
        let file = match File::open(&path) {
            Ok(file) => file,
            Err(err) if err.kind() == io::ErrorKind::NotFound => return Ok(Vec::new()),
            Err(err) => return Err(StorageError::Io(err)),
        };

        let reader = BufReader::new(file);
        let mut events = Vec::new();
        for (idx, line_res) in reader.lines().enumerate() {
            let line = line_res?;
            if line.trim().is_empty() {
                continue;
            }
            let event = serde_json::from_str(&line).map_err(|err| {
                StorageError::CorruptSnapshot(format!(
                    "invalid JSONL event at line {}: {err}",
                    idx + 1
                ))
            })?;
            events.push(event);
        }
        Ok(events)
    }

    /// Exports the current `<root>/state.json` together with its export timestamp and SHA-256 digest.
    ///
    /// # Errors
    ///
    /// Returns [`StorageError::CorruptSnapshot`] if no snapshot exists or if `state.json`
    /// is not valid UTF-8 / valid JSON, [`StorageError::LockTimeout`], or [`StorageError::Io`].
    pub fn export_verified_bundle(&self) -> Result<VerifiedBackupBundle, StorageError> {
        let _lock = FileLockGuard::acquire(self.lock_path(), self.lock_timeout)?;
        let path = self.snapshot_path();
        let bytes = match fs::read(&path) {
            Ok(bytes) => bytes,
            Err(err) if err.kind() == io::ErrorKind::NotFound => {
                return Err(StorageError::CorruptSnapshot(
                    "cannot export backup: snapshot file does not exist".to_owned(),
                ));
            }
            Err(err) => return Err(StorageError::Io(err)),
        };

        let snapshot_json = String::from_utf8(bytes).map_err(|err| {
            StorageError::CorruptSnapshot(format!("snapshot is not valid UTF-8: {err}"))
        })?;
        let _: serde_json::Value = serde_json::from_str(&snapshot_json).map_err(|err| {
            StorageError::CorruptSnapshot(format!("snapshot is not valid JSON: {err}"))
        })?;

        let sha256_hex = hex::encode(Sha256::digest(snapshot_json.as_bytes()));
        Ok(VerifiedBackupBundle {
            exported_at: Utc::now(),
            sha256_hex,
            snapshot_json,
        })
    }

    /// Atomically writes a fresh `<root>/state.json` snapshot, resets `<root>/events.jsonl`
    /// to an empty journal, and returns the updated [`StorageStats`].
    ///
    /// Both operations execute under the exclusive [`FileLockGuard`]. The snapshot is
    /// atomically replaced and synced *before* resetting the journal so an unexpected crash
    /// never discards uncompacted events.
    ///
    /// # Errors
    ///
    /// Returns [`StorageError::LockTimeout`], [`StorageError::Json`], or [`StorageError::Io`].
    pub fn compact_snapshot<T: Serialize>(
        &self,
        payload: &T,
    ) -> Result<StorageStats, StorageError> {
        let _lock = FileLockGuard::acquire(self.lock_path(), self.lock_timeout)?;
        self.save_snapshot_unlocked(payload)?;

        let journal_path = self.journal_path();
        if journal_path.exists() {
            atomic_write_file(&journal_path, b"")?;
        }

        self.collect_stats_unlocked()
    }

    /// Inspects `<root>/state.json` and `<root>/events.jsonl` under the exclusive store lock
    /// and returns their current [`StorageStats`].
    ///
    /// # Errors
    ///
    /// Returns [`StorageError::LockTimeout`] or [`StorageError::Io`].
    pub fn stats(&self) -> Result<StorageStats, StorageError> {
        let _lock = FileLockGuard::acquire(self.lock_path(), self.lock_timeout)?;
        self.collect_stats_unlocked()
    }

    fn collect_stats_unlocked(&self) -> Result<StorageStats, StorageError> {
        let (snapshot_exists, snapshot_bytes) = match fs::metadata(self.snapshot_path()) {
            Ok(meta) => (true, meta.len()),
            Err(err) if err.kind() == io::ErrorKind::NotFound => (false, 0),
            Err(err) => return Err(StorageError::Io(err)),
        };

        let (journal_bytes, journal_entries) = match File::open(self.journal_path()) {
            Ok(file) => {
                let bytes = file.metadata()?.len();
                let reader = BufReader::new(file);
                let mut entries = 0usize;
                for line_res in reader.lines() {
                    let line = line_res?;
                    if !line.trim().is_empty() {
                        entries += 1;
                    }
                }
                (bytes, entries)
            }
            Err(err) if err.kind() == io::ErrorKind::NotFound => (0, 0),
            Err(err) => return Err(StorageError::Io(err)),
        };

        Ok(StorageStats {
            snapshot_exists,
            snapshot_bytes,
            journal_bytes,
            journal_entries,
        })
    }
}

/// Atomically writes `bytes` to `target` using a unique sibling `.tmp` file,
/// Unix `0600` permissions, `sync_all()`, crash-safe replace, and POSIX parent directory fsync.
pub(crate) fn atomic_write_file(target: &Path, bytes: &[u8]) -> Result<(), StorageError> {
    let parent = target.parent().ok_or_else(|| {
        StorageError::InvalidIdentifier(format!(
            "target path has no parent directory: {}",
            target.display()
        ))
    })?;
    if !parent.as_os_str().is_empty() {
        fs::create_dir_all(parent)?;
    }

    let base_name = target
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or("file");
    let tmp_path = parent.join(format!(".{base_name}.{}.tmp", Uuid::new_v4()));

    let write_res = (|| -> io::Result<()> {
        let mut opts = OpenOptions::new();
        opts.write(true).create_new(true);
        #[cfg(unix)]
        {
            opts.mode(0o600);
        }
        let mut file = opts.open(&tmp_path)?;
        file.write_all(bytes)?;
        file.sync_all()?;
        Ok(())
    })();

    if let Err(err) = write_res {
        let _ = fs::remove_file(&tmp_path);
        return Err(StorageError::Io(err));
    }

    #[cfg(unix)]
    {
        if let Err(err) = fs::rename(&tmp_path, target) {
            let _ = fs::remove_file(&tmp_path);
            return Err(StorageError::Io(err));
        }
        sync_parent_dir(parent)?;
        Ok(())
    }

    #[cfg(windows)]
    {
        replace_file_windows(&tmp_path, target, parent, base_name)
    }

    #[cfg(not(any(unix, windows)))]
    {
        if let Err(err) = fs::rename(&tmp_path, target) {
            let _ = fs::remove_file(&tmp_path);
            return Err(StorageError::Io(err));
        }
        Ok(())
    }
}

#[cfg(unix)]
pub(crate) fn sync_parent_dir(parent: &Path) -> Result<(), StorageError> {
    let dir_path = if parent.as_os_str().is_empty() {
        Path::new(".")
    } else {
        parent
    };
    let dir = File::open(dir_path)?;
    match dir.sync_all() {
        Ok(()) => Ok(()),
        Err(err)
            if matches!(
                err.kind(),
                io::ErrorKind::InvalidInput | io::ErrorKind::Unsupported
            ) =>
        {
            Ok(())
        }
        Err(err) => Err(StorageError::Io(err)),
    }
}

#[cfg(windows)]
fn replace_file_windows(
    tmp_path: &Path,
    target: &Path,
    parent: &Path,
    base_name: &str,
) -> Result<(), StorageError> {
    // Fast path when target does not yet exist.
    match fs::rename(tmp_path, target) {
        Ok(()) => return Ok(()),
        Err(err) if !target.exists() => {
            let _ = fs::remove_file(tmp_path);
            return Err(StorageError::Io(err));
        }
        Err(_) => {}
    }

    // Backup-rename-restore sequence to prevent data loss if replacing target fails.
    let backup_path = parent.join(format!(".{base_name}.{}.bak", Uuid::new_v4()));
    if let Err(err) = rename_with_retry_windows(target, &backup_path) {
        let _ = fs::remove_file(tmp_path);
        return Err(StorageError::Io(err));
    }

    match rename_with_retry_windows(tmp_path, target) {
        Ok(()) => {
            let _ = fs::remove_file(&backup_path);
            Ok(())
        }
        Err(err) => {
            let _ = rename_with_retry_windows(&backup_path, target);
            let _ = fs::remove_file(tmp_path);
            Err(StorageError::Io(err))
        }
    }
}

#[cfg(windows)]
fn rename_with_retry_windows(from: &Path, to: &Path) -> io::Result<()> {
    let mut attempts = 0u32;
    loop {
        match fs::rename(from, to) {
            Ok(()) => return Ok(()),
            Err(err) if err.kind() == io::ErrorKind::PermissionDenied && attempts < 10 => {
                attempts += 1;
                thread::sleep(Duration::from_millis(5 * u64::from(attempts)));
            }
            Err(err) => return Err(err),
        }
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use super::*;
    use crate::test_support::TempTestDir;

    #[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
    struct WorkspaceSnapshot {
        workspace_id: String,
        revision: u64,
        notes: Vec<String>,
    }

    #[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
    struct JournalEvent {
        worker: usize,
        seq: usize,
        action: String,
    }

    #[test]
    fn snapshot_first_boot_save_reload_and_corruption_checks(
    ) -> Result<(), Box<dyn std::error::Error>> {
        let dir = TempTestDir::new("snap-basic")?;
        let store = AtomicJsonStore::open(dir.path())?;

        // First boot cleanly returns Ok(None).
        assert_eq!(store.load_snapshot::<WorkspaceSnapshot>()?, None);

        let v1 = WorkspaceSnapshot {
            workspace_id: "ws-alpha".to_owned(),
            revision: 1,
            notes: vec!["initial note".to_owned()],
        };
        store.save_snapshot(&v1)?;
        assert_eq!(store.load_snapshot::<WorkspaceSnapshot>()?, Some(v1));

        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = fs::metadata(store.snapshot_path())?.permissions().mode() & 0o777;
            assert_eq!(mode, 0o600, "state.json must use 0600 permissions on Unix");
        }

        // Atomic overwrite replaces cleanly.
        let v2 = WorkspaceSnapshot {
            workspace_id: "ws-alpha".to_owned(),
            revision: 2,
            notes: vec!["initial note".to_owned(), "会议室投屏记录".to_owned()],
        };
        store.save_snapshot(&v2)?;
        assert_eq!(store.load_snapshot::<WorkspaceSnapshot>()?, Some(v2));

        // Corrupt JSON or empty file yields CorruptSnapshot.
        fs::write(store.snapshot_path(), b"   \n")?;
        assert!(matches!(
            store.load_snapshot::<WorkspaceSnapshot>(),
            Err(StorageError::CorruptSnapshot(_))
        ));

        fs::write(store.snapshot_path(), b"{broken-json")?;
        assert!(matches!(
            store.load_snapshot::<WorkspaceSnapshot>(),
            Err(StorageError::CorruptSnapshot(_))
        ));
        Ok(())
    }

    #[test]
    fn journal_append_replay_and_corrupt_line_detection() -> Result<(), Box<dyn std::error::Error>>
    {
        let dir = TempTestDir::new("snap-journal")?;
        let store = AtomicJsonStore::open(dir.path())?;

        assert!(store.read_journal_events::<JournalEvent>()?.is_empty());

        let events = vec![
            JournalEvent {
                worker: 0,
                seq: 1,
                action: "created".to_owned(),
            },
            JournalEvent {
                worker: 0,
                seq: 2,
                action: "updated".to_owned(),
            },
        ];
        for ev in &events {
            store.append_journal_event(ev)?;
        }

        let replayed: Vec<JournalEvent> = store.read_journal_events()?;
        assert_eq!(replayed, events);

        // Append a broken JSON line and confirm replay flags CorruptSnapshot.
        let mut raw = fs::read_to_string(store.journal_path())?;
        raw.push_str("{corrupt-jsonl-line\n");
        fs::write(store.journal_path(), raw)?;
        assert!(matches!(
            store.read_journal_events::<JournalEvent>(),
            Err(StorageError::CorruptSnapshot(_))
        ));
        Ok(())
    }

    #[test]
    fn verified_backup_bundle_export_and_tamper_detection() -> Result<(), Box<dyn std::error::Error>>
    {
        let dir = TempTestDir::new("snap-backup")?;
        let store = AtomicJsonStore::open(dir.path())?;

        // Exporting before first snapshot fails cleanly.
        assert!(matches!(
            store.export_verified_bundle(),
            Err(StorageError::CorruptSnapshot(_))
        ));

        let snap = WorkspaceSnapshot {
            workspace_id: "ws-backup".to_owned(),
            revision: 42,
            notes: vec!["audit log".to_owned()],
        };
        store.save_snapshot(&snap)?;

        let mut bundle = store.export_verified_bundle()?;
        assert!(bundle.verify_integrity());
        let parsed: WorkspaceSnapshot = serde_json::from_str(&bundle.snapshot_json)?;
        assert_eq!(parsed, snap);

        // Tampering with snapshot_json invalidates integrity verification.
        bundle.snapshot_json.push(' ');
        assert!(!bundle.verify_integrity());
        Ok(())
    }

    #[test]
    fn file_lock_timeout_and_tombstone_naming() -> Result<(), Box<dyn std::error::Error>> {
        let dir = TempTestDir::new("snap-lock")?;
        let lock_path = dir.path().join("state.lock");

        let guard = FileLockGuard::acquire(&lock_path, Duration::from_secs(2))?;
        assert_eq!(guard.lock_path(), lock_path.as_path());

        // Second acquisition times out cleanly while the guard is held.
        let second = FileLockGuard::acquire(&lock_path, Duration::from_millis(40));
        assert!(matches!(second, Err(StorageError::LockTimeout(_))));

        // Verify tombstone sibling path stays inside same parent dir.
        let tomb = tombstone_path_for(&lock_path);
        assert_eq!(tomb.parent(), lock_path.parent());
        assert_ne!(tomb, lock_path);

        drop(guard);
        assert!(!lock_path.exists());

        // Acquisition succeeds immediately after release.
        let third = FileLockGuard::acquire(&lock_path, Duration::from_secs(2))?;
        drop(third);
        Ok(())
    }

    #[test]
    fn concurrent_snapshot_and_journal_lockfile_stress() -> Result<(), Box<dyn std::error::Error>> {
        let dir = TempTestDir::new("snap-stress")?;
        let store = Arc::new(AtomicJsonStore::open(dir.path())?);
        let workers = 8usize;
        let iterations = 12usize;

        let mut handles = Vec::with_capacity(workers);
        for worker in 0..workers {
            let store_cloned = Arc::clone(&store);
            let handle = thread::spawn(move || -> Result<(), StorageError> {
                for seq in 0..iterations {
                    let snap = WorkspaceSnapshot {
                        workspace_id: format!("worker-{worker}"),
                        revision: u64::try_from(seq).unwrap_or(0),
                        notes: vec![format!("w{worker}-s{seq}")],
                    };
                    store_cloned.save_snapshot(&snap)?;
                    let loaded: Option<WorkspaceSnapshot> = store_cloned.load_snapshot()?;
                    if loaded.is_none() {
                        return Err(StorageError::CorruptSnapshot(
                            "snapshot unexpectedly missing after save".to_owned(),
                        ));
                    }
                    store_cloned.append_journal_event(&JournalEvent {
                        worker,
                        seq,
                        action: "commit".to_owned(),
                    })?;
                }
                Ok(())
            });
            handles.push(handle);
        }

        for handle in handles {
            let res = handle
                .join()
                .map_err(|_| StorageError::CorruptSnapshot("worker thread panicked".to_owned()))?;
            res?;
        }

        let final_snap: Option<WorkspaceSnapshot> = store.load_snapshot()?;
        assert!(final_snap.is_some());

        let events: Vec<JournalEvent> = store.read_journal_events()?;
        assert_eq!(events.len(), workers * iterations);
        assert!(!store.lock_path().exists(), "lockfile must be released");
        Ok(())
    }

    #[test]
    fn snapshot_stats_and_journal_compaction_lifecycle() -> Result<(), Box<dyn std::error::Error>> {
        let dir = TempTestDir::new("snap-compact")?;
        let store = AtomicJsonStore::open(dir.path())?;

        // Fresh store reports empty snapshot & journal metrics.
        let initial = store.stats()?;
        assert_eq!(
            initial,
            StorageStats {
                snapshot_exists: false,
                snapshot_bytes: 0,
                journal_bytes: 0,
                journal_entries: 0,
            }
        );

        // Save initial snapshot and append three journal entries.
        let v1 = WorkspaceSnapshot {
            workspace_id: "ws-compact".to_owned(),
            revision: 1,
            notes: vec!["first".to_owned()],
        };
        store.save_snapshot(&v1)?;
        for seq in 1..=3 {
            store.append_journal_event(&JournalEvent {
                worker: 1,
                seq,
                action: format!("op-{seq}"),
            })?;
        }

        let before = store.stats()?;
        assert!(before.snapshot_exists);
        assert!(before.snapshot_bytes > 0);
        assert!(before.journal_bytes > 0);
        assert_eq!(before.journal_entries, 3);

        // Compact snapshot with updated payload and confirm journal truncation.
        let v2 = WorkspaceSnapshot {
            workspace_id: "ws-compact".to_owned(),
            revision: 4,
            notes: vec!["first".to_owned(), "compacted".to_owned()],
        };
        let after = store.compact_snapshot(&v2)?;
        assert!(after.snapshot_exists);
        assert!(after.snapshot_bytes > before.snapshot_bytes);
        assert_eq!(after.journal_bytes, 0);
        assert_eq!(after.journal_entries, 0);
        assert_eq!(store.stats()?, after);

        // Snapshot reflects compacted payload and journal replay is empty.
        assert_eq!(store.load_snapshot::<WorkspaceSnapshot>()?, Some(v2));
        assert!(store.read_journal_events::<JournalEvent>()?.is_empty());

        // Subsequent journal appends work cleanly after compaction.
        store.append_journal_event(&JournalEvent {
            worker: 2,
            seq: 5,
            action: "post-compact".to_owned(),
        })?;
        let post_append = store.stats()?;
        assert_eq!(post_append.journal_entries, 1);
        assert!(post_append.journal_bytes > 0);
        assert_eq!(store.read_journal_events::<JournalEvent>()?.len(), 1);

        // StorageStats round-trips cleanly via JSON.
        let stats_json = serde_json::to_string(&post_append)?;
        let decoded: StorageStats = serde_json::from_str(&stats_json)?;
        assert_eq!(decoded, post_append);
        assert!(!store.lock_path().exists(), "lockfile must be released");
        Ok(())
    }

    #[test]
    fn compact_snapshot_without_prior_journal_succeeds() -> Result<(), Box<dyn std::error::Error>> {
        let dir = TempTestDir::new("snap-compact-no-journal")?;
        let store = AtomicJsonStore::open(dir.path())?;

        let snap = WorkspaceSnapshot {
            workspace_id: "ws-fresh".to_owned(),
            revision: 10,
            notes: vec!["clean".to_owned()],
        };
        let stats = store.compact_snapshot(&snap)?;
        assert!(stats.snapshot_exists);
        assert!(stats.snapshot_bytes > 0);
        assert_eq!(stats.journal_bytes, 0);
        assert_eq!(stats.journal_entries, 0);
        assert_eq!(store.load_snapshot::<WorkspaceSnapshot>()?, Some(snap));
        Ok(())
    }

    #[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
    struct VersionedSnapshot {
        #[serde(default)]
        schema_version: u32,
        workspace_id: String,
        #[serde(default)]
        notes: Vec<String>,
    }

    #[test]
    fn validate_schema_version_accepts_legacy_and_rejects_future() {
        assert!(validate_schema_version(0, CURRENT_STORAGE_SCHEMA_VERSION).is_ok());
        assert!(validate_schema_version(
            CURRENT_STORAGE_SCHEMA_VERSION,
            CURRENT_STORAGE_SCHEMA_VERSION
        )
        .is_ok());

        let err = validate_schema_version(99, CURRENT_STORAGE_SCHEMA_VERSION);
        assert!(matches!(
            err,
            Err(StorageError::UnsupportedSchemaVersion {
                found: 99,
                max_supported: CURRENT_STORAGE_SCHEMA_VERSION
            })
        ));
    }

    #[test]
    fn load_or_migrate_upgrades_legacy_v0_5_snapshot_and_rejects_future(
    ) -> Result<(), Box<dyn std::error::Error>> {
        let dir = TempTestDir::new("snap-migrate")?;
        let store = AtomicJsonStore::open(dir.path())?;

        // First boot returns None without invoking migration closure.
        let mut called = false;
        let empty = store.load_or_migrate::<VersionedSnapshot, _>(|_| {
            called = true;
            Ok(false)
        })?;
        assert_eq!(empty, None);
        assert!(!called);

        // Simulate a legacy v0.5.0 snapshot lacking `schema_version` (deserializes as 0).
        fs::write(
            store.snapshot_path(),
            br#"{"workspace_id":"ws-legacy","notes":["v0.5.0"]}"#,
        )?;

        let upgraded = store.load_or_migrate::<VersionedSnapshot, _>(|snap| {
            validate_schema_version(snap.schema_version, CURRENT_STORAGE_SCHEMA_VERSION)?;
            if snap.schema_version < CURRENT_STORAGE_SCHEMA_VERSION {
                snap.schema_version = CURRENT_STORAGE_SCHEMA_VERSION;
                snap.notes.push("migrated-to-v1".to_owned());
                return Ok(true);
            }
            Ok(false)
        })?;

        let expected = VersionedSnapshot {
            schema_version: CURRENT_STORAGE_SCHEMA_VERSION,
            workspace_id: "ws-legacy".to_owned(),
            notes: vec!["v0.5.0".to_owned(), "migrated-to-v1".to_owned()],
        };
        assert_eq!(upgraded, Some(expected.clone()));

        // Verify the migrated state was atomically re-persisted to disk.
        let reloaded: Option<VersionedSnapshot> = store.load_snapshot()?;
        assert_eq!(reloaded, Some(expected.clone()));
        let raw_disk: serde_json::Value =
            serde_json::from_slice(&fs::read(store.snapshot_path())?)?;
        assert_eq!(
            raw_disk["schema_version"].as_u64(),
            Some(u64::from(CURRENT_STORAGE_SCHEMA_VERSION))
        );

        // Subsequent load_or_migrate sees v1 and reports migrated = false (no-op).
        let mut ran_upgrade = false;
        let second = store.load_or_migrate::<VersionedSnapshot, _>(|snap| {
            validate_schema_version(snap.schema_version, CURRENT_STORAGE_SCHEMA_VERSION)?;
            if snap.schema_version < CURRENT_STORAGE_SCHEMA_VERSION {
                ran_upgrade = true;
                return Ok(true);
            }
            Ok(false)
        })?;
        assert_eq!(second, Some(expected));
        assert!(!ran_upgrade);

        // Future schema version (99) fails closed and leaves disk contents untouched.
        let future_json = br#"{"schema_version":99,"workspace_id":"ws-future","notes":[]}"#;
        fs::write(store.snapshot_path(), future_json)?;
        let future_res = store.load_or_migrate::<VersionedSnapshot, _>(|snap| {
            validate_schema_version(snap.schema_version, CURRENT_STORAGE_SCHEMA_VERSION)?;
            Ok(false)
        });
        assert!(matches!(
            future_res,
            Err(StorageError::UnsupportedSchemaVersion {
                found: 99,
                max_supported: CURRENT_STORAGE_SCHEMA_VERSION
            })
        ));
        assert_eq!(fs::read(store.snapshot_path())?, future_json);
        assert!(!store.lock_path().exists(), "lockfile must be released");
        Ok(())
    }
}

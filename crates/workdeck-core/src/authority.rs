//! Detached cryptographic authority anchor backed by `workgraph_schema::authority_log`.
//!
//! [`AuthorityAnchorManager`] stores Ed25519-signed heads and SHA-256 hash-chained
//! [`AuthorityRecord`] streams in a physically detached directory that is strictly forbidden
//! from overlapping with the workspace snapshot directory. Every read and audit re-reads from
//! disk and cryptographically re-verifies the Ed25519 signature and complete SHA-256 chain.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;
use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::{Component, Path, PathBuf};
use std::sync::{Arc, Mutex};

use chrono::Utc;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use uuid::Uuid;
use workgraph_schema::authority_log::{
    authority_key_id, generate_signing_key, verifying_key_from_hex, verifying_key_to_hex,
    AuthorityLog, AuthorityLogError, AuthorityPayload, AuthorityRecord, GoalDecisionKind,
    SignedAuthorityHead, SigningKey, VerifyingKey, GENESIS_HASH,
};
use workgraph_schema::goal_chain::GoalKey;
use workgraph_schema::provenance::ScopedReference;
use workgraph_schema::revocation_graph::{Change, Invalidated};

use crate::error::WorkdeckError;

const KEY_FILE_NAME: &str = "authority.key";
const SCOPES_DIR_NAME: &str = "scopes";
const HEAD_FILE_SUFFIX: &str = ".head.json";
const RECORDS_FILE_SUFFIX: &str = ".records.ndjson";
const DEFAULT_GENERATION: u64 = 1;

/// Cryptographic verification and anti-rollback status for a single authority scope.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AuthorityScopeStatus {
    /// Whether a detached authority anchor is configured.
    pub configured: bool,
    /// `true` iff the on-disk signed head and complete SHA-256 record chain verified cleanly.
    pub verified: bool,
    /// Workspace scope identifier covered by this status report.
    pub scope: String,
    /// 16-char lowercase hex Ed25519 key identifier derived via [`authority_key_id`].
    pub key_id: String,
    /// Monotonic authority generation (`>= 1` when verified).
    pub generation: u64,
    /// Highest committed unified sequence number (`0` for an empty scope).
    pub sequence: u64,
    /// SHA-256 hash of the latest committed record, or [`GENESIS_HASH`] when empty.
    pub head_hash: String,
    /// `true` when the workspace snapshot sequence lags behind or conflicts with the detached anchor.
    pub rollback_detected: bool,
    /// Diagnostic error detail if verification failed or rollback was detected.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

impl AuthorityScopeStatus {
    /// Builds an unconfigured status report when no detached authority directory is active.
    pub fn unconfigured(scope: impl Into<String>) -> Self {
        Self {
            configured: false,
            verified: false,
            scope: scope.into(),
            key_id: String::new(),
            generation: 0,
            sequence: 0,
            head_hash: String::new(),
            rollback_detected: false,
            error: Some("detached authority anchor is not configured".into()),
        }
    }
}

/// Aggregated cryptographic audit summary across every persisted scope in the authority anchor.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AuthorityAuditSummary {
    /// Whether a detached authority anchor is configured.
    pub configured: bool,
    /// `true` iff every persisted scope passed Ed25519 head + SHA-256 hash-chain verification.
    pub all_valid: bool,
    /// 16-char lowercase hex Ed25519 key identifier derived via [`authority_key_id`].
    pub key_id: String,
    /// 64-char lowercase hex Ed25519 public verifying key.
    pub public_key_hex: String,
    /// Number of persisted scope logs audited.
    pub scope_count: usize,
    /// Total verified [`AuthorityRecord`] count across all persisted scopes.
    pub total_records: u64,
    /// Per-scope cryptographic verification reports.
    pub scopes: Vec<AuthorityScopeStatus>,
}

impl AuthorityAuditSummary {
    /// Builds an unconfigured summary when no detached authority directory is active.
    pub fn unconfigured() -> Self {
        Self {
            configured: false,
            all_valid: false,
            key_id: String::new(),
            public_key_hex: String::new(),
            scope_count: 0,
            total_records: 0,
            scopes: Vec::new(),
        }
    }
}

struct AuthorityAnchorInner {
    authority_dir: PathBuf,
    scopes_dir: PathBuf,
    signing_key: SigningKey,
    verifying_key: VerifyingKey,
    key_id: String,
    public_key_hex: String,
}

impl fmt::Debug for AuthorityAnchorInner {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("AuthorityAnchorInner")
            .field("authority_dir", &self.authority_dir)
            .field("key_id", &self.key_id)
            .field("public_key_hex", &self.public_key_hex)
            .field("signing_key", &"[REDACTED]")
            .finish()
    }
}

/// Thread-safe detached cryptographic authority anchor managing Ed25519-signed heads and
/// SHA-256 hash-chained [`AuthorityRecord`] streams outside the workspace snapshot directory.
#[derive(Clone)]
pub struct AuthorityAnchorManager {
    inner: Arc<Mutex<AuthorityAnchorInner>>,
}

impl fmt::Debug for AuthorityAnchorManager {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self.inner.lock() {
            Ok(guard) => f
                .debug_struct("AuthorityAnchorManager")
                .field("authority_dir", &guard.authority_dir)
                .field("key_id", &guard.key_id)
                .field("public_key_hex", &guard.public_key_hex)
                .finish(),
            Err(_) => f
                .debug_struct("AuthorityAnchorManager")
                .field("state", &"<poisoned>")
                .finish(),
        }
    }
}

/// Validates that `authority_dir` is a safe, non-symlink path physically detached from
/// `workspace_dir` (never equal to, nested inside, or containing `workspace_dir`).
pub fn validate_detached_authority_dir(
    authority_dir: &Path,
    workspace_dir: Option<&Path>,
) -> Result<PathBuf, WorkdeckError> {
    if authority_dir.as_os_str().is_empty() {
        return Err(WorkdeckError::InvalidInput(
            "authority_dir must not be empty".into(),
        ));
    }
    if authority_dir.to_string_lossy().contains('\0') {
        return Err(WorkdeckError::InvalidInput(
            "authority_dir must not contain NUL bytes".into(),
        ));
    }
    if let Ok(meta) = fs::symlink_metadata(authority_dir) {
        if meta.file_type().is_symlink() {
            return Err(WorkdeckError::InvalidInput(
                "authority_dir must not be a symbolic link".into(),
            ));
        }
        if !meta.is_dir() {
            return Err(WorkdeckError::InvalidInput(
                "authority_dir path exists and is not a directory".into(),
            ));
        }
    }

    let resolved_auth = normalize_path_with_symlinks(authority_dir)?;

    if let Some(ws) = workspace_dir {
        if ws.as_os_str().is_empty() {
            return Err(WorkdeckError::InvalidInput(
                "workspace_dir must not be empty when validating authority separation".into(),
            ));
        }
        let resolved_ws = normalize_path_with_symlinks(ws)?;
        if resolved_auth == resolved_ws
            || resolved_auth.starts_with(&resolved_ws)
            || resolved_ws.starts_with(&resolved_auth)
        {
            return Err(WorkdeckError::InvalidInput(
                "authority_dir must be physically detached from workspace_dir (cannot equal or overlap workspace_dir)"
                    .into(),
            ));
        }
    }

    Ok(resolved_auth)
}

impl AuthorityAnchorManager {
    /// Opens or initializes a detached cryptographic authority anchor at `authority_dir`.
    ///
    /// Enforces physical separation from `workspace_dir` (when provided), creates or loads
    /// the `0600` Ed25519 `authority.key`, and cryptographically verifies every existing
    /// scope log under `scopes/` before returning.
    pub fn open(
        authority_dir: impl Into<PathBuf>,
        workspace_dir: Option<&Path>,
    ) -> Result<Self, WorkdeckError> {
        let requested_dir = authority_dir.into();
        let validated_dir = validate_detached_authority_dir(&requested_dir, workspace_dir)?;
        let scopes_dir = validated_dir.join(SCOPES_DIR_NAME);

        create_private_dir_all(&validated_dir)?;
        create_private_dir_all(&scopes_dir)?;

        // Re-check canonical physical separation after directory creation against symlink races.
        let canonical_auth = validate_detached_authority_dir(&validated_dir, workspace_dir)?;
        let canonical_scopes = canonical_auth.join(SCOPES_DIR_NAME);

        let signing_key = load_or_create_signing_key(&canonical_auth.join(KEY_FILE_NAME))?;
        let verifying_key = signing_key.verifying_key();
        if verifying_key.is_weak() {
            return Err(WorkdeckError::AuthorityLog(Box::new(
                AuthorityLogError::InvalidKey,
            )));
        }
        let key_id = authority_key_id(&verifying_key);
        let public_key_hex = verifying_key_to_hex(&verifying_key);

        let inner = AuthorityAnchorInner {
            authority_dir: canonical_auth,
            scopes_dir: canonical_scopes,
            signing_key,
            verifying_key,
            key_id,
            public_key_hex,
        };

        // Fail closed on open if any persisted scope log fails cryptographic verification.
        inner.verify_all_strict()?;

        Ok(Self {
            inner: Arc::new(Mutex::new(inner)),
        })
    }

    /// Returns the canonical detached directory backing this authority anchor.
    pub fn authority_dir(&self) -> PathBuf {
        self.inner
            .lock()
            .map(|g| g.authority_dir.clone())
            .unwrap_or_default()
    }

    /// Returns the 16-character lowercase hex Ed25519 key identifier.
    pub fn key_id(&self) -> String {
        self.inner
            .lock()
            .map(|g| g.key_id.clone())
            .unwrap_or_default()
    }

    /// Returns the 64-character lowercase hex Ed25519 public verifying key.
    pub fn public_key_hex(&self) -> String {
        self.inner
            .lock()
            .map(|g| g.public_key_hex.clone())
            .unwrap_or_default()
    }

    /// Returns the pinned Ed25519 [`VerifyingKey`], if the internal mutex is healthy.
    pub fn verifying_key(&self) -> Result<VerifyingKey, WorkdeckError> {
        let guard = self
            .inner
            .lock()
            .map_err(|_| WorkdeckError::Internal("authority anchor lock poisoned".into()))?;
        Ok(guard.verifying_key)
    }

    /// Appends a [`Change::Register`] source event to `scope`, validates the projected
    /// `RevocationGraph`, fsyncs the NDJSON record, and atomically updates the Ed25519-signed head.
    pub fn record_source_register(
        &self,
        scope: &str,
        reference: ScopedReference,
        derives_from: Vec<ScopedReference>,
        replaces: Option<ScopedReference>,
    ) -> Result<SignedAuthorityHead, WorkdeckError> {
        self.append_payload(
            scope,
            AuthorityPayload::SourceChange {
                change: Change::Register {
                    reference,
                    derives_from,
                    replaces,
                },
            },
            true,
        )
    }

    /// Appends a terminal [`Change::Invalidate`] (`Invalidated::Withdrawn`) event to `scope`,
    /// validates the projected `RevocationGraph`, fsyncs the NDJSON record, and atomically
    /// updates the Ed25519-signed head.
    pub fn record_source_withdraw(
        &self,
        scope: &str,
        reference: ScopedReference,
    ) -> Result<SignedAuthorityHead, WorkdeckError> {
        self.append_payload(
            scope,
            AuthorityPayload::SourceChange {
                change: Change::Invalidate {
                    reference,
                    reason: Invalidated::Withdrawn,
                },
            },
            true,
        )
    }

    /// Appends an authoritative owner [`GoalDecisionKind`] event for `key` to `scope`,
    /// fsyncs the NDJSON record, and atomically updates the Ed25519-signed head.
    pub fn record_goal_decision(
        &self,
        scope: &str,
        key: GoalKey,
        decision: GoalDecisionKind,
        actor: &str,
    ) -> Result<SignedAuthorityHead, WorkdeckError> {
        self.append_payload(
            scope,
            AuthorityPayload::GoalDecision {
                key,
                decision,
                actor: actor.to_string(),
            },
            false,
        )
    }

    /// Re-reads and cryptographically verifies the persisted Ed25519 [`SignedAuthorityHead`]
    /// and complete SHA-256 [`AuthorityRecord`] chain for `scope` from disk.
    ///
    /// Returns `Ok(None)` when `scope` has no persisted authority files yet, or `Err` if any
    /// signature, key, scope hash, sequence, or hash-chain invariant fails.
    pub fn load_verified_log(
        &self,
        scope: &str,
    ) -> Result<Option<(AuthorityLog, SignedAuthorityHead)>, WorkdeckError> {
        let guard = self
            .inner
            .lock()
            .map_err(|_| WorkdeckError::Internal("authority anchor lock poisoned".into()))?;
        guard.load_verified_scope_log(scope)
    }

    /// Re-reads, verifies, and checks anti-rollback status for `scope` against an optional
    /// workspace `snapshot_sequence`.
    pub fn scope_status(
        &self,
        scope: &str,
        snapshot_sequence: Option<u64>,
    ) -> AuthorityScopeStatus {
        let Ok(guard) = self.inner.lock() else {
            return AuthorityScopeStatus {
                configured: true,
                verified: false,
                scope: scope.to_string(),
                key_id: String::new(),
                generation: 0,
                sequence: 0,
                head_hash: String::new(),
                rollback_detected: false,
                error: Some("authority anchor lock poisoned".into()),
            };
        };
        guard.scope_status(scope, snapshot_sequence)
    }

    /// Re-reads and cryptographically verifies every persisted scope log under `scopes/`.
    pub fn verify_all(&self) -> AuthorityAuditSummary {
        let Ok(guard) = self.inner.lock() else {
            return AuthorityAuditSummary {
                configured: true,
                all_valid: false,
                key_id: String::new(),
                public_key_hex: String::new(),
                scope_count: 0,
                total_records: 0,
                scopes: Vec::new(),
            };
        };
        guard.verify_all_summary()
    }

    fn append_payload(
        &self,
        scope: &str,
        payload: AuthorityPayload,
        validate_revocation_graph: bool,
    ) -> Result<SignedAuthorityHead, WorkdeckError> {
        let guard = self
            .inner
            .lock()
            .map_err(|_| WorkdeckError::Internal("authority anchor lock poisoned".into()))?;

        // Always re-verify the existing on-disk log before appending so tampering is never masked.
        let mut log = match guard.load_verified_scope_log(scope)? {
            Some((existing, _)) => existing,
            None => AuthorityLog::empty(scope, DEFAULT_GENERATION)?,
        };

        let now = Utc::now();
        let (record, new_head) = log.append(payload, now, &guard.signing_key)?;

        if validate_revocation_graph {
            let _ = log.build_revocation_graph()?;
        }

        let stem = scope_hash(scope);
        let records_path = guard.records_path_for_stem(&stem);
        let head_path = guard.head_path_for_stem(&stem);

        let mut record_line = serde_json::to_string(&record).map_err(|e| {
            WorkdeckError::Internal(format!("failed to serialize authority record: {e}"))
        })?;
        record_line.push('\n');

        let head_bytes = serde_json::to_vec_pretty(&new_head).map_err(|e| {
            WorkdeckError::Internal(format!("failed to serialize authority head: {e}"))
        })?;

        // Record previous length so we can roll back the NDJSON append if atomic head rename fails.
        let prior_records_len = fs::metadata(&records_path).map(|m| m.len()).unwrap_or(0);
        append_line_fsync(&records_path, record_line.as_bytes())?;

        if let Err(err) = write_file_atomic(&head_path, &head_bytes, false) {
            // Best-effort rollback of the uncommitted record line.
            if let Ok(file) = OpenOptions::new().write(true).open(&records_path) {
                let _ = file.set_len(prior_records_len);
                let _ = file.sync_all();
            }
            return Err(err);
        }

        sync_dir(&guard.scopes_dir);
        Ok(new_head)
    }
}

impl AuthorityAnchorInner {
    fn head_path_for_stem(&self, stem: &str) -> PathBuf {
        self.scopes_dir.join(format!("{stem}{HEAD_FILE_SUFFIX}"))
    }

    fn records_path_for_stem(&self, stem: &str) -> PathBuf {
        self.scopes_dir.join(format!("{stem}{RECORDS_FILE_SUFFIX}"))
    }

    fn load_verified_scope_log(
        &self,
        scope: &str,
    ) -> Result<Option<(AuthorityLog, SignedAuthorityHead)>, WorkdeckError> {
        // Validate scope grammar up front via AuthorityLog::empty.
        let _ = AuthorityLog::empty(scope, DEFAULT_GENERATION)?;

        let stem = scope_hash(scope);
        let head_path = self.head_path_for_stem(&stem);
        let records_path = self.records_path_for_stem(&stem);

        let head_exists = head_path.exists();
        let records_exists = records_path.exists();
        if !head_exists && !records_exists {
            return Ok(None);
        }

        let (log, head) = self.load_verified_by_stem(&stem)?;
        if head.scope != scope {
            return Err(WorkdeckError::AuthorityLog(Box::new(
                AuthorityLogError::ScopeMismatch,
            )));
        }
        Ok(Some((log, head)))
    }

    fn load_verified_by_stem(
        &self,
        stem: &str,
    ) -> Result<(AuthorityLog, SignedAuthorityHead), WorkdeckError> {
        if !is_lowercase_hex_64(stem) {
            return Err(WorkdeckError::InvalidInput(format!(
                "invalid scope stem '{stem}' in authority directory"
            )));
        }
        let head_path = self.head_path_for_stem(stem);
        let records_path = self.records_path_for_stem(stem);

        let head_raw = fs::read_to_string(&head_path).map_err(|e| {
            WorkdeckError::Internal(format!(
                "missing or unreadable authority head '{}': {e}",
                head_path.display()
            ))
        })?;
        let head: SignedAuthorityHead = serde_json::from_str(&head_raw).map_err(|e| {
            WorkdeckError::InvalidInput(format!(
                "malformed authority head JSON '{}': {e}",
                head_path.display()
            ))
        })?;

        if scope_hash(&head.scope) != stem {
            return Err(WorkdeckError::AuthorityLog(Box::new(
                AuthorityLogError::ScopeMismatch,
            )));
        }

        // Defense-in-depth key check using verifying_key_from_hex alongside pinned verifying_key.
        let parsed_pk = verifying_key_from_hex(&head.public_key_hex)?;
        if parsed_pk != self.verifying_key {
            return Err(WorkdeckError::AuthorityLog(Box::new(
                AuthorityLogError::InvalidKey,
            )));
        }

        let records = if records_path.exists() {
            read_records_ndjson(&records_path)?
        } else if head.sequence == 0 {
            Vec::new()
        } else {
            return Err(WorkdeckError::AuthorityLog(Box::new(
                AuthorityLogError::SequenceGap {
                    expected: head.sequence,
                    actual: 0,
                },
            )));
        };

        let log = AuthorityLog::verify_and_load(&head, &self.verifying_key, &records)?;
        // Also verify that source-change records project cleanly into a RevocationGraph.
        let _ = log.build_revocation_graph()?;

        Ok((log, head))
    }

    fn discover_scope_stems(&self) -> Result<BTreeSet<String>, WorkdeckError> {
        let mut stems = BTreeSet::new();
        let entries = fs::read_dir(&self.scopes_dir).map_err(|e| {
            WorkdeckError::Internal(format!(
                "failed to scan authority scopes directory '{}': {e}",
                self.scopes_dir.display()
            ))
        })?;
        for entry in entries {
            let entry = entry.map_err(|e| {
                WorkdeckError::Internal(format!("failed to read scopes dir entry: {e}"))
            })?;
            let name = entry.file_name();
            let Some(name_str) = name.to_str() else {
                return Err(WorkdeckError::InvalidInput(
                    "non-UTF-8 filename in authority scopes directory".into(),
                ));
            };
            if name_str.starts_with(".tmp.") {
                continue;
            }
            if let Some(stem) = name_str.strip_suffix(HEAD_FILE_SUFFIX) {
                stems.insert(stem.to_string());
            } else if let Some(stem) = name_str.strip_suffix(RECORDS_FILE_SUFFIX) {
                stems.insert(stem.to_string());
            }
        }
        Ok(stems)
    }

    fn verify_all_strict(&self) -> Result<(), WorkdeckError> {
        let stems = self.discover_scope_stems()?;
        for stem in stems {
            let _ = self.load_verified_by_stem(&stem)?;
        }
        Ok(())
    }

    fn scope_status(&self, scope: &str, snapshot_sequence: Option<u64>) -> AuthorityScopeStatus {
        match self.load_verified_scope_log(scope) {
            Ok(Some((log, head))) => {
                let rollback_err = snapshot_sequence
                    .and_then(|snap_seq| log.check_anti_rollback(log.generation(), snap_seq).err());
                AuthorityScopeStatus {
                    configured: true,
                    verified: true,
                    scope: head.scope,
                    key_id: head.key_id,
                    generation: head.generation,
                    sequence: head.sequence,
                    head_hash: head.head_hash,
                    rollback_detected: rollback_err.is_some(),
                    error: rollback_err.map(|e| e.to_string()),
                }
            }
            Ok(None) => {
                if let Some(snap_seq) = snapshot_sequence.filter(|&s| s > 0) {
                    AuthorityScopeStatus {
                        configured: true,
                        verified: false,
                        scope: scope.to_string(),
                        key_id: self.key_id.clone(),
                        generation: DEFAULT_GENERATION,
                        sequence: 0,
                        head_hash: GENESIS_HASH.to_string(),
                        rollback_detected: true,
                        error: Some(format!(
                            "authority log missing for snapshot claiming sequence {snap_seq}"
                        )),
                    }
                } else {
                    AuthorityScopeStatus {
                        configured: true,
                        verified: true,
                        scope: scope.to_string(),
                        key_id: self.key_id.clone(),
                        generation: DEFAULT_GENERATION,
                        sequence: 0,
                        head_hash: GENESIS_HASH.to_string(),
                        rollback_detected: false,
                        error: None,
                    }
                }
            }
            Err(err) => AuthorityScopeStatus {
                configured: true,
                verified: false,
                scope: scope.to_string(),
                key_id: self.key_id.clone(),
                generation: 0,
                sequence: 0,
                head_hash: String::new(),
                rollback_detected: false,
                error: Some(err.to_string()),
            },
        }
    }

    fn verify_all_summary(&self) -> AuthorityAuditSummary {
        let stems = match self.discover_scope_stems() {
            Ok(stems) => stems,
            Err(err) => {
                return AuthorityAuditSummary {
                    configured: true,
                    all_valid: false,
                    key_id: self.key_id.clone(),
                    public_key_hex: self.public_key_hex.clone(),
                    scope_count: 0,
                    total_records: 0,
                    scopes: vec![AuthorityScopeStatus {
                        configured: true,
                        verified: false,
                        scope: String::new(),
                        key_id: self.key_id.clone(),
                        generation: 0,
                        sequence: 0,
                        head_hash: String::new(),
                        rollback_detected: false,
                        error: Some(err.to_string()),
                    }],
                };
            }
        };

        let mut all_valid = true;
        let mut total_records: u64 = 0;
        let mut scopes_by_name: BTreeMap<String, AuthorityScopeStatus> = BTreeMap::new();

        for stem in stems {
            match self.load_verified_by_stem(&stem) {
                Ok((log, head)) => {
                    total_records = total_records.saturating_add(log.sequence());
                    scopes_by_name.insert(
                        head.scope.clone(),
                        AuthorityScopeStatus {
                            configured: true,
                            verified: true,
                            scope: head.scope,
                            key_id: head.key_id,
                            generation: head.generation,
                            sequence: head.sequence,
                            head_hash: head.head_hash,
                            rollback_detected: false,
                            error: None,
                        },
                    );
                }
                Err(err) => {
                    all_valid = false;
                    let fallback_scope = fs::read_to_string(self.head_path_for_stem(&stem))
                        .ok()
                        .and_then(|raw| serde_json::from_str::<SignedAuthorityHead>(&raw).ok())
                        .map(|h| h.scope)
                        .unwrap_or_else(|| format!("hash:{stem}"));
                    scopes_by_name.insert(
                        format!("{fallback_scope}#{stem}"),
                        AuthorityScopeStatus {
                            configured: true,
                            verified: false,
                            scope: fallback_scope,
                            key_id: self.key_id.clone(),
                            generation: 0,
                            sequence: 0,
                            head_hash: String::new(),
                            rollback_detected: false,
                            error: Some(err.to_string()),
                        },
                    );
                }
            }
        }

        let scopes: Vec<AuthorityScopeStatus> = scopes_by_name.into_values().collect();
        AuthorityAuditSummary {
            configured: true,
            all_valid,
            key_id: self.key_id.clone(),
            public_key_hex: self.public_key_hex.clone(),
            scope_count: scopes.len(),
            total_records,
            scopes,
        }
    }
}

/// Computes the 64-character lowercase hex SHA-256 digest of a scope string for file naming.
pub(crate) fn scope_hash(scope: &str) -> String {
    hex::encode(Sha256::digest(scope.as_bytes()))
}

fn is_lowercase_hex_64(s: &str) -> bool {
    s.len() == 64 && s.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

fn read_records_ndjson(path: &Path) -> Result<Vec<AuthorityRecord>, WorkdeckError> {
    let raw = fs::read_to_string(path).map_err(|e| {
        WorkdeckError::Internal(format!(
            "failed to read authority records '{}': {e}",
            path.display()
        ))
    })?;
    let mut records = Vec::new();
    for (idx, line) in raw.lines().enumerate() {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        let record: AuthorityRecord = serde_json::from_str(trimmed).map_err(|e| {
            WorkdeckError::InvalidInput(format!(
                "corrupt authority record at line {} in '{}': {e}",
                idx + 1,
                path.display()
            ))
        })?;
        records.push(record);
    }
    Ok(records)
}

fn load_or_create_signing_key(key_path: &Path) -> Result<SigningKey, WorkdeckError> {
    if key_path.exists() {
        let meta = fs::symlink_metadata(key_path).map_err(|e| {
            WorkdeckError::Internal(format!(
                "failed to inspect authority key '{}': {e}",
                key_path.display()
            ))
        })?;
        if meta.file_type().is_symlink() || !meta.is_file() {
            return Err(WorkdeckError::InvalidInput(
                "authority.key must be a regular file, not a symbolic link".into(),
            ));
        }
        let raw = fs::read_to_string(key_path).map_err(|e| {
            WorkdeckError::Internal(format!(
                "failed to read authority key '{}': {e}",
                key_path.display()
            ))
        })?;
        let trimmed = raw.trim();
        if !is_lowercase_hex_64(trimmed) {
            return Err(WorkdeckError::AuthorityLog(Box::new(
                AuthorityLogError::InvalidKey,
            )));
        }
        let bytes = hex::decode(trimmed)
            .map_err(|_| WorkdeckError::AuthorityLog(Box::new(AuthorityLogError::InvalidKey)))?;
        let seed: [u8; 32] = bytes
            .try_into()
            .map_err(|_| WorkdeckError::AuthorityLog(Box::new(AuthorityLogError::InvalidKey)))?;
        let key = SigningKey::from_bytes(&seed);
        if key.verifying_key().is_weak() {
            return Err(WorkdeckError::AuthorityLog(Box::new(
                AuthorityLogError::InvalidKey,
            )));
        }
        return Ok(key);
    }

    let key = generate_signing_key();
    let mut encoded = hex::encode(key.to_bytes());
    encoded.push('\n');
    write_file_atomic(key_path, encoded.as_bytes(), true)?;
    if let Some(parent) = key_path.parent() {
        sync_dir(parent);
    }
    Ok(key)
}

fn create_private_dir_all(dir: &Path) -> Result<(), WorkdeckError> {
    let existed = dir.exists();
    fs::create_dir_all(dir).map_err(|e| {
        WorkdeckError::Internal(format!(
            "failed to create authority directory '{}': {e}",
            dir.display()
        ))
    })?;
    #[cfg(unix)]
    if !existed {
        use std::os::unix::fs::PermissionsExt;
        let _ = fs::set_permissions(dir, fs::Permissions::from_mode(0o700));
    }
    #[cfg(not(unix))]
    let _ = existed;
    Ok(())
}

fn append_line_fsync(path: &Path, line_bytes: &[u8]) -> Result<(), WorkdeckError> {
    let mut opts = OpenOptions::new();
    opts.create(true).append(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.mode(0o600);
    }
    let mut file = opts.open(path).map_err(|e| {
        WorkdeckError::Internal(format!(
            "failed to open authority records '{}': {e}",
            path.display()
        ))
    })?;
    file.write_all(line_bytes).map_err(|e| {
        WorkdeckError::Internal(format!(
            "failed to append authority record to '{}': {e}",
            path.display()
        ))
    })?;
    file.sync_all().map_err(|e| {
        WorkdeckError::Internal(format!(
            "failed to fsync authority records '{}': {e}",
            path.display()
        ))
    })?;
    Ok(())
}

fn write_file_atomic(target: &Path, bytes: &[u8], secret_0600: bool) -> Result<(), WorkdeckError> {
    let parent = target.parent().ok_or_else(|| {
        WorkdeckError::InvalidInput(format!(
            "target path '{}' has no parent directory",
            target.display()
        ))
    })?;
    let file_name = target
        .file_name()
        .and_then(|n| n.to_str())
        .ok_or_else(|| WorkdeckError::InvalidInput("invalid target filename".into()))?;
    let tmp_path = parent.join(format!(".tmp.{file_name}.{}", Uuid::new_v4()));

    let mut opts = OpenOptions::new();
    opts.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.mode(if secret_0600 { 0o600 } else { 0o640 });
    }
    #[cfg(not(unix))]
    let _ = secret_0600;

    let write_res = (|| -> Result<(), WorkdeckError> {
        let mut file = opts.open(&tmp_path).map_err(|e| {
            WorkdeckError::Internal(format!(
                "failed to create temp file '{}': {e}",
                tmp_path.display()
            ))
        })?;
        file.write_all(bytes).map_err(|e| {
            WorkdeckError::Internal(format!(
                "failed to write temp file '{}': {e}",
                tmp_path.display()
            ))
        })?;
        file.sync_all().map_err(|e| {
            WorkdeckError::Internal(format!(
                "failed to fsync temp file '{}': {e}",
                tmp_path.display()
            ))
        })?;
        #[cfg(unix)]
        if secret_0600 {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(&tmp_path, fs::Permissions::from_mode(0o600)).map_err(|e| {
                WorkdeckError::Internal(format!(
                    "failed to set 0600 permissions on '{}': {e}",
                    tmp_path.display()
                ))
            })?;
        }
        Ok(())
    })();

    if let Err(err) = write_res {
        let _ = fs::remove_file(&tmp_path);
        return Err(err);
    }

    if let Err(err) = fs::rename(&tmp_path, target) {
        let _ = fs::remove_file(&tmp_path);
        return Err(WorkdeckError::Internal(format!(
            "failed to atomically replace '{}': {err}",
            target.display()
        )));
    }

    Ok(())
}

fn sync_dir(dir: &Path) {
    #[cfg(unix)]
    if let Ok(handle) = fs::File::open(dir) {
        let _ = handle.sync_all();
    }
    #[cfg(not(unix))]
    let _ = dir;
}

fn normalize_path_with_symlinks(path: &Path) -> Result<PathBuf, WorkdeckError> {
    let abs = if path.is_absolute() {
        path.to_path_buf()
    } else {
        std::env::current_dir()
            .map_err(|e| WorkdeckError::Internal(format!("failed to read cwd: {e}")))?
            .join(path)
    };

    let mut lexical = PathBuf::new();
    for comp in abs.components() {
        match comp {
            Component::Prefix(p) => lexical.push(p.as_os_str()),
            Component::RootDir => lexical.push(comp.as_os_str()),
            Component::CurDir => {}
            Component::ParentDir => {
                if !lexical.pop() {
                    return Err(WorkdeckError::InvalidInput(
                        "path escapes filesystem root".into(),
                    ));
                }
            }
            Component::Normal(seg) => lexical.push(seg),
        }
    }

    let mut existing = lexical.as_path();
    let mut tail = Vec::new();
    while !existing.exists() {
        // Also catch broken symlinks along the path.
        if let Ok(meta) = fs::symlink_metadata(existing) {
            if meta.file_type().is_symlink() {
                return Err(WorkdeckError::InvalidInput(
                    "dangling symbolic link is not allowed in authority/workspace path".into(),
                ));
            }
        }
        let Some(name) = existing.file_name() else {
            break;
        };
        tail.push(name.to_os_string());
        match existing.parent() {
            Some(parent) => existing = parent,
            None => break,
        }
    }

    let mut resolved = if existing.exists() {
        fs::canonicalize(existing).map_err(|e| {
            WorkdeckError::Internal(format!(
                "failed to canonicalize '{}': {e}",
                existing.display()
            ))
        })?
    } else {
        existing.to_path_buf()
    };

    for seg in tail.into_iter().rev() {
        resolved.push(seg);
    }

    Ok(resolved)
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used)]
mod tests {
    use super::*;
    use workgraph_schema::{EntityKind, EntityRef};

    struct TempDirGuard(PathBuf);

    impl TempDirGuard {
        fn new(label: &str) -> Self {
            let path =
                std::env::temp_dir().join(format!("workdeck-auth-test-{label}-{}", Uuid::new_v4()));
            fs::create_dir_all(&path).unwrap();
            Self(path)
        }
        fn path(&self) -> &Path {
            &self.0
        }
    }

    impl Drop for TempDirGuard {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    fn note_ref(scope: &str, id: &str, rev: u64) -> ScopedReference {
        ScopedReference {
            entity: EntityRef::new(EntityKind::Note, id).unwrap(),
            scope: scope.into(),
            revision: rev,
            deleted: false,
        }
    }

    #[test]
    fn path_guard_rejects_equal_nested_and_parent_workspace_overlap() {
        let base = TempDirGuard::new("path-guard");
        let ws = base.path().join("workspace");
        let nested = ws.join("authority");
        let sibling = base.path().join("authority-detached");
        fs::create_dir_all(&ws).unwrap();

        assert!(AuthorityAnchorManager::open(&ws, Some(&ws)).is_err());
        assert!(AuthorityAnchorManager::open(&nested, Some(&ws)).is_err());
        assert!(AuthorityAnchorManager::open(base.path(), Some(&ws)).is_err());
        assert!(AuthorityAnchorManager::open(&sibling, Some(&ws)).is_ok());

        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let key_mode = fs::metadata(sibling.join(KEY_FILE_NAME))
                .unwrap()
                .permissions()
                .mode()
                & 0o777;
            assert_eq!(key_mode, 0o600);
        }
    }

    #[test]
    fn persistence_reverify_tamper_rejection_and_anti_rollback() {
        let base = TempDirGuard::new("persist-tamper");
        let ws = base.path().join("workspace");
        let auth_dir = base.path().join("authority");
        fs::create_dir_all(&ws).unwrap();

        let scope = "user-alice";
        let mgr = AuthorityAnchorManager::open(&auth_dir, Some(&ws)).unwrap();
        let original_key_id = mgr.key_id();
        assert_eq!(original_key_id.len(), 16);

        let src = note_ref(scope, "note-1", 2);
        let h1 = mgr
            .record_source_register(scope, src.clone(), vec![], None)
            .unwrap();
        assert_eq!(h1.sequence, 1);
        assert_eq!(h1.key_id, original_key_id);

        let h2 = mgr.record_source_withdraw(scope, src).unwrap();
        assert_eq!(h2.sequence, 2);

        let gkey = GoalKey {
            scope: scope.into(),
            id: Uuid::new_v4().to_string(),
            revision: 1,
        };
        let h3 = mgr
            .record_goal_decision(scope, gkey.clone(), GoalDecisionKind::Approved, scope)
            .unwrap();
        assert_eq!(h3.sequence, 3);

        // Re-open in a fresh manager instance -> key persists & all records verify.
        let reopened = AuthorityAnchorManager::open(&auth_dir, Some(&ws)).unwrap();
        assert_eq!(reopened.key_id(), original_key_id);

        let (log, head) = reopened.load_verified_log(scope).unwrap().unwrap();
        assert_eq!(log.sequence(), 3);
        assert_eq!(head, h3);
        assert_eq!(
            log.latest_goal_decisions().get(&gkey).unwrap().decision,
            GoalDecisionKind::Approved
        );

        let ok_status = reopened.scope_status(scope, Some(3));
        assert!(ok_status.configured);
        assert!(ok_status.verified);
        assert!(!ok_status.rollback_detected);
        assert!(ok_status.error.is_none());

        let rollback_status = reopened.scope_status(scope, Some(1));
        assert!(rollback_status.verified);
        assert!(rollback_status.rollback_detected);
        assert!(rollback_status.error.is_some());

        let audit = reopened.verify_all();
        assert!(audit.configured);
        assert!(audit.all_valid);
        assert_eq!(audit.scope_count, 1);
        assert_eq!(audit.total_records, 3);

        // Tamper with a record on disk -> load_verified_log, verify_all, and open all fail closed!
        let records_path = auth_dir
            .join(SCOPES_DIR_NAME)
            .join(format!("{}{RECORDS_FILE_SUFFIX}", scope_hash(scope)));
        let raw = fs::read_to_string(&records_path).unwrap();
        let tampered = raw.replace("\"approved\"", "\"withdrawn\"");
        assert_ne!(raw, tampered);
        fs::write(&records_path, tampered).unwrap();

        assert!(reopened.load_verified_log(scope).is_err());
        let bad_status = reopened.scope_status(scope, Some(3));
        assert!(!bad_status.verified);
        assert!(bad_status.error.is_some());

        let bad_audit = reopened.verify_all();
        assert!(!bad_audit.all_valid);

        assert!(AuthorityAnchorManager::open(&auth_dir, Some(&ws)).is_err());
    }

    #[test]
    fn signature_tamper_scope_swap_missing_records_and_debug_redaction() {
        let base = TempDirGuard::new("sig-tamper");
        let ws = base.path().join("workspace");
        let auth_dir = base.path().join("authority");
        fs::create_dir_all(&ws).unwrap();

        let scope = "user-alice";
        let mgr = AuthorityAnchorManager::open(&auth_dir, Some(&ws)).unwrap();
        let raw_key_hex = fs::read_to_string(auth_dir.join(KEY_FILE_NAME))
            .unwrap()
            .trim()
            .to_string();
        let dbg = format!("{mgr:?}");
        assert!(!dbg.contains(&raw_key_hex));
        assert!(dbg.contains(&mgr.key_id()));

        let src = note_ref(scope, "note-sig", 1);
        let head = mgr
            .record_source_register(scope, src, vec![], None)
            .unwrap();
        assert_eq!(head.sequence, 1);

        let stem = scope_hash(scope);
        let head_path = auth_dir
            .join(SCOPES_DIR_NAME)
            .join(format!("{stem}{HEAD_FILE_SUFFIX}"));
        let records_path = auth_dir
            .join(SCOPES_DIR_NAME)
            .join(format!("{stem}{RECORDS_FILE_SUFFIX}"));
        let orig_head = fs::read_to_string(&head_path).unwrap();

        // 1. Flip a byte in the Ed25519 signature -> strict verify rejects.
        let mut head_json: SignedAuthorityHead = serde_json::from_str(&orig_head).unwrap();
        let flipped_first = if head_json.signature_hex.starts_with('0') {
            "1"
        } else {
            "0"
        };
        head_json.signature_hex = format!("{flipped_first}{}", &head_json.signature_hex[1..]);
        fs::write(&head_path, serde_json::to_vec_pretty(&head_json).unwrap()).unwrap();
        assert!(mgr.load_verified_log(scope).is_err());

        // Restore valid head, then delete records.ndjson -> missing records rejected.
        fs::write(&head_path, &orig_head).unwrap();
        assert!(mgr.load_verified_log(scope).unwrap().is_some());
        let orig_records = fs::read_to_string(&records_path).unwrap();
        fs::remove_file(&records_path).unwrap();
        assert!(mgr.load_verified_log(scope).is_err());

        // Restore records, then copy head+records under another scope's stem -> scope swap rejected.
        fs::write(&records_path, orig_records).unwrap();
        let other_stem = scope_hash("user-bob");
        fs::copy(
            &head_path,
            auth_dir
                .join(SCOPES_DIR_NAME)
                .join(format!("{other_stem}{HEAD_FILE_SUFFIX}")),
        )
        .unwrap();
        fs::copy(
            &records_path,
            auth_dir
                .join(SCOPES_DIR_NAME)
                .join(format!("{other_stem}{RECORDS_FILE_SUFFIX}")),
        )
        .unwrap();
        assert!(mgr.load_verified_log("user-bob").is_err());
        assert!(!mgr.verify_all().all_valid);
    }
}

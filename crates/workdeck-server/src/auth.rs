//! Session cookie authentication, PBKDF2 demo password bootstrapping, and RBAC
//! `ExecutionContext` derivation for `workdeck-server`.

use std::collections::{BTreeSet, HashMap, VecDeque};
use std::fmt;
use std::sync::Mutex;
use std::time::{Duration, Instant};

use axum::http::{header, HeaderMap};
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use base64::Engine as _;
use chrono::Utc;
use cordon_core::{AgentIdentity, ExecutionContext};
use rand::RngCore;
use sha2::{Digest, Sha256};
use workdeck_core::{
    execution_context_for_user, UserAccount, WorkdeckError, WorkdeckState, DEFAULT_PRINCIPAL_ID,
};
use workdeck_storage::{
    verify_totp_code, PasswordHasher, SessionAuthority, StorageError, TotpSecret,
    PASSWORD_SCHEME_PREFIX,
};

/// Name of the `HttpOnly` session cookie issued upon login, setup, registration, or demo switch.
pub const SESSION_COOKIE_NAME: &str = "workdeck_session";

/// Name of the `HttpOnly` transaction cookie binding an in-flight OIDC PKCE `state` parameter.
pub const OIDC_TX_COOKIE_NAME: &str = "workdeck_oidc_tx";

/// Session cookie lifetime in seconds (7 days).
pub const SESSION_TTL_SECS: i64 = 7 * 24 * 3600;

/// Lifetime of a pending TOTP 2FA setup challenge in seconds (10 minutes).
pub const PENDING_TOTP_TTL_SECS: u64 = 600;

/// Maximum number of concurrent pending TOTP setup entries held in memory.
pub const MAX_PENDING_TOTP_ENTRIES: usize = 1024;

/// Lifetime of an in-flight OIDC PKCE login transaction in seconds (10 minutes).
pub const PENDING_OIDC_TTL_SECS: u64 = 600;

/// Maximum number of concurrent in-flight OIDC transactions held in memory.
pub const MAX_PENDING_OIDC_ENTRIES: usize = 1024;

/// Lifetime of a pending 6-digit email verification or password reset code (15 minutes).
pub const PENDING_EMAIL_CODE_TTL_SECS: u64 = 15 * 60;

/// Maximum number of concurrent pending email verification codes tracked in memory.
pub const MAX_PENDING_EMAIL_CODE_ENTRIES: usize = 2048;

/// Maximum failed verification attempts permitted before a pending email code is invalidated.
pub const MAX_EMAIL_CODE_ATTEMPTS: u32 = 5;

/// Demo-only password assigned to RFC 2606 seeded accounts (`alice@example.com`,
/// `bob@example.com`, `carol@example.com`) when `--demo` mode is active.
///
/// Never used in production (`--demo` disabled); production workspaces require explicit
/// first-run onboarding via `POST /api/auth/setup`.
pub const DEMO_USER_PASSWORD: &str = "workdeck-demo-2026";

/// Faster PBKDF2 iteration count reserved exclusively for ephemeral `--demo` seed users
/// so local demos and integration tests start quickly while still exercising real PBKDF2-SHA256.
const DEMO_PBKDF2_ROUNDS: u32 = 10_000;

/// Default maximum authentication requests permitted per client key within a single window.
pub const DEFAULT_AUTH_RATE_LIMIT_MAX_REQUESTS: usize = 25;

/// Default sliding-window duration in seconds for authentication rate limiting.
pub const DEFAULT_AUTH_RATE_LIMIT_WINDOW_SECS: u64 = 60;

/// Maximum number of distinct rate-limit bucket keys tracked simultaneously in memory.
pub const MAX_AUTH_RATE_LIMIT_KEYS: usize = 4096;

/// Thread-safe, bounded-memory sliding-window rate limiter protecting authentication endpoints
/// (`/api/auth/login`, `/api/auth/register`, `/api/auth/setup`).
#[derive(Debug)]
pub struct AuthRateLimiter {
    max_requests: usize,
    window: Duration,
    max_keys: usize,
    buckets: Mutex<HashMap<String, VecDeque<Instant>>>,
}

impl Default for AuthRateLimiter {
    fn default() -> Self {
        Self::new(
            DEFAULT_AUTH_RATE_LIMIT_MAX_REQUESTS,
            Duration::from_secs(DEFAULT_AUTH_RATE_LIMIT_WINDOW_SECS),
        )
    }
}

impl AuthRateLimiter {
    /// Constructs a new [`AuthRateLimiter`] allowing up to `max_requests` per `window`
    /// per key, capped at [`MAX_AUTH_RATE_LIMIT_KEYS`] tracked keys in memory.
    pub fn new(max_requests: usize, window: Duration) -> Self {
        Self::with_max_keys(max_requests, window, MAX_AUTH_RATE_LIMIT_KEYS)
    }

    /// Constructs a new [`AuthRateLimiter`] with an explicit key-cardinality cap.
    pub fn with_max_keys(max_requests: usize, window: Duration, max_keys: usize) -> Self {
        Self {
            max_requests,
            window,
            max_keys,
            buckets: Mutex::new(HashMap::new()),
        }
    }

    /// Records and checks a request for `key` at the current monotonic instant.
    ///
    /// Returns `Ok(())` when within quota, or `Err(retry_after_secs)` when exceeded.
    pub fn check(&self, key: &str) -> Result<(), u64> {
        self.check_at(key, Instant::now())
    }

    /// Records and checks a request for `key` at an explicit monotonic instant `now`.
    ///
    /// Returns `Ok(())` when within quota, or `Err(retry_after_secs)` when exceeded.
    pub fn check_at(&self, key: &str, now: Instant) -> Result<(), u64> {
        let Ok(mut map) = self.buckets.lock() else {
            return Ok(());
        };

        if let Some(queue) = map.get_mut(key) {
            prune_expired(queue, now, self.window);
            if queue.len() >= self.max_requests {
                let retry_after = queue
                    .front()
                    .map(|oldest| remaining_retry_after_secs(*oldest, now, self.window))
                    .unwrap_or(1);
                return Err(retry_after);
            }
            queue.push_back(now);
            return Ok(());
        }

        if self.max_requests == 0 || self.max_keys == 0 {
            return Err(self.window.as_secs().max(1));
        }

        if map.len() >= self.max_keys {
            map.retain(|_, queue| {
                prune_expired(queue, now, self.window);
                !queue.is_empty()
            });
        }

        while map.len() >= self.max_keys {
            let oldest_key = map
                .iter()
                .min_by_key(|(_, queue)| queue.back().copied())
                .map(|(k, _)| k.clone());
            if let Some(evict) = oldest_key {
                map.remove(&evict);
            } else {
                break;
            }
        }

        let mut queue = VecDeque::with_capacity(self.max_requests.min(32));
        queue.push_back(now);
        map.insert(key.to_string(), queue);
        Ok(())
    }

    /// Returns the number of currently tracked client keys (bounded by `max_keys`).
    pub fn tracked_key_count(&self) -> usize {
        self.buckets.lock().map(|m| m.len()).unwrap_or(0)
    }
}

fn prune_expired(queue: &mut VecDeque<Instant>, now: Instant, window: Duration) {
    while let Some(&oldest) = queue.front() {
        if now.saturating_duration_since(oldest) >= window {
            queue.pop_front();
        } else {
            break;
        }
    }
}

fn remaining_retry_after_secs(oldest: Instant, now: Instant, window: Duration) -> u64 {
    let elapsed = now.saturating_duration_since(oldest);
    let remaining = window.saturating_sub(elapsed);
    let secs = remaining.as_secs();
    if remaining.subsec_nanos() > 0 {
        secs.saturating_add(1)
    } else {
        secs.max(1)
    }
}

/// Extracts the first client hop from `X-Forwarded-For` when present, falling back to `"direct"`.
pub fn extract_client_key(headers: &HeaderMap) -> String {
    let raw = headers
        .get("x-forwarded-for")
        .and_then(|v| v.to_str().ok())
        .and_then(|s| s.split(',').next())
        .map(str::trim)
        .filter(|s| !s.is_empty());

    match raw {
        Some(hop) => hop.chars().take(128).collect(),
        None => "direct".to_string(),
    }
}

/// Builds a composite rate-limit key combining `route_bucket` and the caller's client key.
pub fn auth_rate_limit_key(headers: &HeaderMap, route_bucket: &str) -> String {
    let client = extract_client_key(headers);
    format!("{route_bucket}:{client}")
}

/// Authenticated caller resolved from a verified `workdeck_session` cookie (or demo fallback).
#[derive(Debug, Clone)]
pub struct AuthenticatedUser {
    /// Authoritative server-side user account record (never serialized directly to HTTP).
    pub user: UserAccount,
    /// Verified session identifier when authenticated via `workdeck_session` cookie.
    pub session_id: Option<String>,
    /// `true` when authenticated via `--demo` mode cookie-less fallback to `alice@example.com`.
    pub via_demo_fallback: bool,
}

impl AuthenticatedUser {
    /// Derives a Cordon [`ExecutionContext`] strictly from the authenticated [`UserAccount`].
    pub fn execution_context(&self, agent_id: Option<String>) -> ExecutionContext {
        execution_context_for_user(&self.user, agent_id)
    }

    /// Derives a Cordon [`ExecutionContext`] strictly from the authenticated [`UserAccount`],
    /// optionally narrowing delegated scopes via `requested_scopes` (never widening privileges).
    pub fn execution_context_narrowed(
        &self,
        agent_id: Option<String>,
        requested_scopes: Option<Vec<String>>,
    ) -> ExecutionContext {
        let mut ctx = execution_context_for_user(&self.user, agent_id);
        if let Some(req_list) = requested_scopes {
            let requested: BTreeSet<String> = req_list.into_iter().collect();
            let narrowed: BTreeSet<String> = ctx
                .principal
                .scopes
                .intersection(&requested)
                .cloned()
                .collect();
            if let Some(ref mut agent) = ctx.agent {
                agent.allowed_scopes = narrowed;
            } else {
                ctx.principal.scopes = narrowed;
            }
        }
        ctx
    }

    /// Builds an On-Behalf-Of [`ExecutionContext`] for an external MCP agent inheriting
    /// the authenticated principal's exact scope ceiling (`principal ∩ agent`).
    pub fn mcp_execution_context(&self) -> ExecutionContext {
        let base = execution_context_for_user(&self.user, None);
        let scopes = base.principal.scopes.clone();
        ExecutionContext {
            principal: base.principal,
            agent: Some(AgentIdentity {
                id: "external-mcp-agent".to_string(),
                allowed_scopes: scopes,
            }),
        }
    }

    /// Returns `true` if the authenticated user is active and holds `Owner` or `Admin` role.
    pub const fn is_admin_or_owner(&self) -> bool {
        self.user.active && self.user.role.is_admin_or_owner()
    }

    /// Returns `true` if the authenticated user is active and holds `scope`.
    pub fn has_scope(&self, scope: &str) -> bool {
        self.user.active && self.user.role.scopes().contains(scope)
    }
}

/// Failure reason returned when authenticating an incoming HTTP or WebSocket request.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AuthFailure {
    /// No `workdeck_session` cookie was supplied and demo fallback is disabled.
    MissingSession,
    /// Supplied `workdeck_session` cookie was malformed, expired, revoked, or unknown.
    InvalidSession(String),
    /// The authenticated user account has been deactivated by an administrator.
    AccountDisabled,
}

impl AuthFailure {
    /// Human-readable error summary safe to return in `401 Unauthorized` responses.
    pub fn message(&self) -> &str {
        match self {
            Self::MissingSession => "authentication required: missing workdeck_session cookie",
            Self::InvalidSession(reason) => reason.as_str(),
            Self::AccountDisabled => "user account has been deactivated",
        }
    }
}

/// Ensures every seeded demo account has a real PBKDF2-HMAC-SHA256 password hash when `--demo`
/// mode is enabled, preserving any already-hashed passwords restored from disk.
pub fn ensure_demo_password_hashes(core: &WorkdeckState) -> Result<(), WorkdeckError> {
    let users = core.list_users()?;
    for public_user in users {
        if let Some(account) = core.get_user(&public_user.id)? {
            if !account.password_hash.starts_with(PASSWORD_SCHEME_PREFIX) {
                let hash = PasswordHasher::hash_password_with_rounds(
                    DEMO_USER_PASSWORD,
                    DEMO_PBKDF2_ROUNDS,
                )
                .map_err(|err| {
                    WorkdeckError::Internal(format!(
                        "failed to hash demo password for '{}': {err}",
                        account.email
                    ))
                })?;
                core.update_user_password_hash(&account.id, hash)?;
            }
        }
    }
    Ok(())
}

/// Resolves the authenticated user for an HTTP or WebSocket request, also checking
/// per-user session revocation cutoffs tracked in `registry`.
pub fn resolve_auth_with_registry(
    core: &WorkdeckState,
    sessions: &SessionAuthority,
    registry: Option<&UserSessionRegistry>,
    headers: &HeaderMap,
) -> Result<AuthenticatedUser, AuthFailure> {
    if let Some(token) = extract_session_cookie(headers) {
        let now = Utc::now().timestamp();
        let claims = sessions.verify(&token, now).map_err(|err| match err {
            StorageError::SessionExpired => {
                AuthFailure::InvalidSession("session expired; please sign in again".to_string())
            }
            other => AuthFailure::InvalidSession(other.to_string()),
        })?;

        if let Some(reg) = registry {
            if reg.is_issued_before_revocation(&claims.user_id, claims.issued_at) {
                return Err(AuthFailure::InvalidSession(
                    "session revoked after password reset; please sign in again".to_string(),
                ));
            }
        }

        let user = core
            .get_user(&claims.user_id)
            .map_err(|err| AuthFailure::InvalidSession(err.to_string()))?
            .ok_or_else(|| {
                AuthFailure::InvalidSession("session references unknown user".to_string())
            })?;

        if !user.active {
            return Err(AuthFailure::AccountDisabled);
        }

        return Ok(AuthenticatedUser {
            user,
            session_id: Some(claims.session_id),
            via_demo_fallback: false,
        });
    }

    if core.is_demo() {
        if let Ok(Some(user)) = core.find_user_by_email(DEFAULT_PRINCIPAL_ID) {
            if user.active {
                return Ok(AuthenticatedUser {
                    user,
                    session_id: None,
                    via_demo_fallback: true,
                });
            }
        }
    }

    Err(AuthFailure::MissingSession)
}

/// Resolves the authenticated user for an HTTP or WebSocket request.
///
/// - If a `workdeck_session` cookie is present, verifies its HMAC-SHA256 signature,
///   revocation state, expiration, and active user record.
/// - If no cookie is present and `core.is_demo()` is `true`, falls back seamlessly to
///   demo Admin `alice@example.com` so existing `--demo` clients work untouched.
/// - Otherwise returns [`AuthFailure::MissingSession`].
pub fn resolve_auth(
    core: &WorkdeckState,
    sessions: &SessionAuthority,
    headers: &HeaderMap,
) -> Result<AuthenticatedUser, AuthFailure> {
    resolve_auth_with_registry(core, sessions, None, headers)
}

/// Extracts a named cookie value from HTTP request `Cookie` headers.
pub fn extract_cookie_by_name(headers: &HeaderMap, cookie_name: &str) -> Option<String> {
    for raw_header in headers.get_all(header::COOKIE) {
        let Ok(cookie_str) = raw_header.to_str() else {
            continue;
        };
        for pair in cookie_str.split(';') {
            let trimmed = pair.trim();
            if let Some((name, value)) = trimmed.split_once('=') {
                if name.trim() == cookie_name {
                    let clean = value.trim().trim_matches('"');
                    if !clean.is_empty() {
                        return Some(clean.to_string());
                    }
                }
            }
        }
    }
    None
}

/// Extracts the `workdeck_session` cookie value from HTTP request `Cookie` headers.
pub fn extract_session_cookie(headers: &HeaderMap) -> Option<String> {
    extract_cookie_by_name(headers, SESSION_COOKIE_NAME)
}

/// Returns `true` if a reverse proxy forwarded the request over HTTPS (`X-Forwarded-Proto: https`).
pub fn is_https_request(headers: &HeaderMap) -> bool {
    headers
        .get("x-forwarded-proto")
        .and_then(|v| v.to_str().ok())
        .and_then(|s| s.split(',').next())
        .map(str::trim)
        .is_some_and(|proto| proto.eq_ignore_ascii_case("https"))
}

/// Formats the `Set-Cookie` header value granting a 7-day `HttpOnly; SameSite=Lax` session cookie.
pub fn build_session_set_cookie(token: &str, headers: &HeaderMap) -> String {
    let secure_suffix = if is_https_request(headers) {
        "; Secure"
    } else {
        ""
    };
    format!(
        "{SESSION_COOKIE_NAME}={token}; HttpOnly; SameSite=Lax; Path=/; Max-Age={SESSION_TTL_SECS}{secure_suffix}"
    )
}

/// Formats the `Set-Cookie` header value expiring and clearing the `workdeck_session` cookie.
pub fn build_clear_session_cookie(headers: &HeaderMap) -> String {
    let secure_suffix = if is_https_request(headers) {
        "; Secure"
    } else {
        ""
    };
    format!("{SESSION_COOKIE_NAME}=; HttpOnly; SameSite=Lax; Path=/; Max-Age=0{secure_suffix}")
}

/// Formats the `Set-Cookie` header binding an in-flight OIDC PKCE `state` token for 10 minutes.
pub fn build_oidc_tx_set_cookie(state_token: &str, headers: &HeaderMap) -> String {
    let secure_suffix = if is_https_request(headers) {
        "; Secure"
    } else {
        ""
    };
    format!(
        "{OIDC_TX_COOKIE_NAME}={state_token}; HttpOnly; SameSite=Lax; Path=/; Max-Age={PENDING_OIDC_TTL_SECS}{secure_suffix}"
    )
}

/// Formats the `Set-Cookie` header expiring and clearing the `workdeck_oidc_tx` cookie.
pub fn build_clear_oidc_tx_cookie(headers: &HeaderMap) -> String {
    let secure_suffix = if is_https_request(headers) {
        "; Secure"
    } else {
        ""
    };
    format!("{OIDC_TX_COOKIE_NAME}=; HttpOnly; SameSite=Lax; Path=/; Max-Age=0{secure_suffix}")
}

/// Generates a URL-safe base64url (unpadded) cryptographic token of `num_bytes` OS random bytes.
pub fn generate_oidc_token(num_bytes: usize) -> String {
    let mut raw = vec![0u8; num_bytes];
    rand::rngs::OsRng.fill_bytes(&mut raw);
    URL_SAFE_NO_PAD.encode(raw)
}

/// Computes the RFC 7636 PKCE `S256` code challenge (`BASE64URL(SHA256(code_verifier))`).
pub fn compute_pkce_s256_challenge(code_verifier: &str) -> String {
    let digest = Sha256::digest(code_verifier.as_bytes());
    URL_SAFE_NO_PAD.encode(digest)
}

/// Constant-time comparison of two UTF-8 strings (used for OIDC `state` and `nonce` checks).
pub fn constant_time_str_eq(a: &str, b: &str) -> bool {
    let ab = a.as_bytes();
    let bb = b.as_bytes();
    if ab.len() != bb.len() {
        return false;
    }
    let mut diff = 0u8;
    for (&x, &y) in ab.iter().zip(bb.iter()) {
        diff |= x ^ y;
    }
    diff == 0
}

#[derive(Debug)]
struct PendingTotpEntry {
    secret: TotpSecret,
    created_at: Instant,
}

/// Outcome of verifying a user's pending TOTP setup code against [`PendingTotpStore`].
pub enum PendingTotpVerify {
    /// No pending setup exists for this user or the 10-minute TTL elapsed.
    MissingOrExpired,
    /// Pending setup is active, but the supplied 6-digit code did not match.
    InvalidCode,
    /// Verification succeeded; carries the unpadded Base32 secret to persist on the user account.
    Verified(String),
}

impl fmt::Debug for PendingTotpVerify {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::MissingOrExpired => f.write_str("PendingTotpVerify::MissingOrExpired"),
            Self::InvalidCode => f.write_str("PendingTotpVerify::InvalidCode"),
            Self::Verified(_) => f.write_str("PendingTotpVerify::Verified([REDACTED])"),
        }
    }
}

/// Bounded-memory, TTL-enforced store of pending TOTP 2FA secrets awaiting user confirmation.
#[derive(Debug)]
pub struct PendingTotpStore {
    ttl: Duration,
    max_entries: usize,
    entries: Mutex<HashMap<String, PendingTotpEntry>>,
}

impl Default for PendingTotpStore {
    fn default() -> Self {
        Self::new()
    }
}

impl PendingTotpStore {
    /// Creates a [`PendingTotpStore`] with a 10-minute TTL and 1024-entry capacity cap.
    pub fn new() -> Self {
        Self::with_limits(
            Duration::from_secs(PENDING_TOTP_TTL_SECS),
            MAX_PENDING_TOTP_ENTRIES,
        )
    }

    /// Creates a [`PendingTotpStore`] with custom TTL and capacity bounds.
    pub fn with_limits(ttl: Duration, max_entries: usize) -> Self {
        Self {
            ttl,
            max_entries,
            entries: Mutex::new(HashMap::new()),
        }
    }

    /// Records (or replaces) a pending [`TotpSecret`] for `user_id`, pruning expired entries.
    pub fn insert(&self, user_id: String, secret: TotpSecret) {
        self.insert_at(user_id, secret, Instant::now());
    }

    /// Records a pending [`TotpSecret`] at an explicit monotonic timestamp `now`.
    pub fn insert_at(&self, user_id: String, secret: TotpSecret, now: Instant) {
        let Ok(mut map) = self.entries.lock() else {
            return;
        };
        map.retain(|_, entry| now.saturating_duration_since(entry.created_at) < self.ttl);
        if !map.contains_key(&user_id) && map.len() >= self.max_entries {
            if let Some(oldest_key) = map
                .iter()
                .min_by_key(|(_, entry)| entry.created_at)
                .map(|(k, _)| k.clone())
            {
                map.remove(&oldest_key);
            }
        }
        map.insert(
            user_id,
            PendingTotpEntry {
                secret,
                created_at: now,
            },
        );
    }

    /// Verifies `code` against the pending TOTP secret for `user_id` at `unix_secs` (±1 step).
    /// Consumes and removes the pending entry upon successful verification.
    pub fn verify_and_take(&self, user_id: &str, code: &str, unix_secs: u64) -> PendingTotpVerify {
        self.verify_and_take_at(user_id, code, unix_secs, Instant::now())
    }

    /// Verifies `code` at an explicit monotonic instant `now` and wall-clock `unix_secs`.
    pub fn verify_and_take_at(
        &self,
        user_id: &str,
        code: &str,
        unix_secs: u64,
        now: Instant,
    ) -> PendingTotpVerify {
        let Ok(mut map) = self.entries.lock() else {
            return PendingTotpVerify::MissingOrExpired;
        };
        let expired = map
            .get(user_id)
            .map(|entry| now.saturating_duration_since(entry.created_at) >= self.ttl);
        match expired {
            None => return PendingTotpVerify::MissingOrExpired,
            Some(true) => {
                map.remove(user_id);
                return PendingTotpVerify::MissingOrExpired;
            }
            Some(false) => {}
        }

        let is_valid = map
            .get(user_id)
            .is_some_and(|entry| verify_totp_code(&entry.secret, code, unix_secs, 1));
        if !is_valid {
            return PendingTotpVerify::InvalidCode;
        }

        match map.remove(user_id) {
            Some(entry) => PendingTotpVerify::Verified(entry.secret.to_base32().to_string()),
            None => PendingTotpVerify::MissingOrExpired,
        }
    }
}

/// In-flight OpenID Connect PKCE `S256` authentication transaction (redacted in `Debug`).
#[derive(Clone)]
pub struct OidcTransaction {
    /// High-entropy RFC 7636 PKCE `code_verifier` sent only during server-side token exchange.
    pub code_verifier: String,
    /// Expected OIDC `nonce` claim for replay protection.
    pub nonce: String,
    /// Exact `redirect_uri` sent to the authorization endpoint.
    pub redirect_uri: String,
    /// Monotonic creation instant used to enforce the 10-minute transaction TTL.
    pub created_at: Instant,
}

impl fmt::Debug for OidcTransaction {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("OidcTransaction")
            .field("code_verifier", &"[REDACTED]")
            .field("nonce", &"[REDACTED]")
            .field("redirect_uri", &self.redirect_uri)
            .field("created_at", &self.created_at)
            .finish()
    }
}

/// Bounded-memory, single-use, TTL-enforced store of active OIDC PKCE transactions keyed by `state`.
#[derive(Debug)]
pub struct PendingOidcStore {
    ttl: Duration,
    max_entries: usize,
    entries: Mutex<HashMap<String, OidcTransaction>>,
}

impl Default for PendingOidcStore {
    fn default() -> Self {
        Self::new()
    }
}

impl PendingOidcStore {
    /// Creates a [`PendingOidcStore`] with a 10-minute TTL and 1024-entry capacity cap.
    pub fn new() -> Self {
        Self::with_limits(
            Duration::from_secs(PENDING_OIDC_TTL_SECS),
            MAX_PENDING_OIDC_ENTRIES,
        )
    }

    /// Creates a [`PendingOidcStore`] with custom TTL and capacity bounds.
    pub fn with_limits(ttl: Duration, max_entries: usize) -> Self {
        Self {
            ttl,
            max_entries,
            entries: Mutex::new(HashMap::new()),
        }
    }

    /// Stores an in-flight [`OidcTransaction`] keyed by `state_token`.
    pub fn insert(&self, state_token: String, tx: OidcTransaction) {
        let Ok(mut map) = self.entries.lock() else {
            return;
        };
        let now = tx.created_at;
        map.retain(|_, entry| now.saturating_duration_since(entry.created_at) < self.ttl);
        if map.len() >= self.max_entries {
            if let Some(oldest_key) = map
                .iter()
                .min_by_key(|(_, entry)| entry.created_at)
                .map(|(k, _)| k.clone())
            {
                map.remove(&oldest_key);
            }
        }
        map.insert(state_token, tx);
    }

    /// Atomically removes and returns an unexpired [`OidcTransaction`] matching `state_token`.
    pub fn take(&self, state_token: &str) -> Option<OidcTransaction> {
        self.take_at(state_token, Instant::now())
    }

    /// Atomically removes and returns an unexpired [`OidcTransaction`] at monotonic instant `now`.
    pub fn take_at(&self, state_token: &str, now: Instant) -> Option<OidcTransaction> {
        let Ok(mut map) = self.entries.lock() else {
            return None;
        };
        let tx = map.remove(state_token)?;
        if now.saturating_duration_since(tx.created_at) >= self.ttl {
            return None;
        }
        Some(tx)
    }
}

/// Purpose classification scoping single-use 6-digit email verification codes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum EmailCodePurpose {
    /// Self-registration email ownership verification code.
    Registration,
    /// Password reset verification code.
    PasswordReset,
}

impl EmailCodePurpose {
    const fn tag(&self) -> &'static str {
        match self {
            Self::Registration => "registration",
            Self::PasswordReset => "password_reset",
        }
    }
}

/// Outcome returned when verifying a 6-digit code against [`PendingEmailCodeStore`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EmailCodeVerifyOutcome {
    /// Code matched and was atomically consumed.
    Verified,
    /// No code was issued for this `(purpose, email)` or the 15-minute TTL elapsed.
    MissingOrExpired,
    /// Code did not match; remaining attempts before invalidation are reported.
    InvalidCode {
        /// Remaining verification attempts before lockout.
        remaining_attempts: u32,
    },
    /// Maximum attempts (`5`) reached; the pending code has been invalidated.
    TooManyAttempts,
}

struct PendingEmailCodeEntry {
    code_hash: [u8; 32],
    created_at: Instant,
    attempts: u32,
}

/// Bounded-memory, TTL-enforced (15 min) store of SHA-256-hashed 6-digit email verification
/// and password reset codes with strict 5-attempt lockout and redacted [`fmt::Debug`].
pub struct PendingEmailCodeStore {
    ttl: Duration,
    max_entries: usize,
    max_attempts: u32,
    entries: Mutex<HashMap<(EmailCodePurpose, String), PendingEmailCodeEntry>>,
}

impl fmt::Debug for PendingEmailCodeStore {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let count = self.entries.lock().map(|m| m.len()).unwrap_or(0);
        f.debug_struct("PendingEmailCodeStore")
            .field("ttl_secs", &self.ttl.as_secs())
            .field("max_entries", &self.max_entries)
            .field("max_attempts", &self.max_attempts)
            .field("active_entries", &count)
            .field("entries", &"[REDACTED]")
            .finish()
    }
}

impl Default for PendingEmailCodeStore {
    fn default() -> Self {
        Self::new()
    }
}

impl PendingEmailCodeStore {
    /// Creates a [`PendingEmailCodeStore`] with a 15-minute TTL, 2048-entry cap, and 5-attempt cap.
    pub fn new() -> Self {
        Self::with_limits(
            Duration::from_secs(PENDING_EMAIL_CODE_TTL_SECS),
            MAX_PENDING_EMAIL_CODE_ENTRIES,
            MAX_EMAIL_CODE_ATTEMPTS,
        )
    }

    /// Creates a [`PendingEmailCodeStore`] with custom TTL, capacity, and attempt limits.
    pub fn with_limits(ttl: Duration, max_entries: usize, max_attempts: u32) -> Self {
        Self {
            ttl,
            max_entries,
            max_attempts: max_attempts.max(1),
            entries: Mutex::new(HashMap::new()),
        }
    }

    /// Generates an OS-RNG 6-digit numeric code, stores only its SHA-256 digest in memory,
    /// and returns the plaintext 6-digit code for immediate delivery.
    pub fn issue(&self, purpose: EmailCodePurpose, email: &str) -> String {
        self.issue_at(purpose, email, Instant::now())
    }

    /// Issues a 6-digit code anchored at an explicit monotonic timestamp `now`.
    pub fn issue_at(&self, purpose: EmailCodePurpose, email: &str, now: Instant) -> String {
        let normalized_email = email.trim().to_ascii_lowercase();
        let code = generate_six_digit_os_code();
        let code_hash = hash_email_code(purpose, &normalized_email, &code);

        if let Ok(mut map) = self.entries.lock() {
            map.retain(|_, entry| now.saturating_duration_since(entry.created_at) < self.ttl);
            let key = (purpose, normalized_email);
            if !map.contains_key(&key) && map.len() >= self.max_entries {
                if let Some(oldest_key) = map
                    .iter()
                    .min_by_key(|(_, entry)| entry.created_at)
                    .map(|(k, _)| k.clone())
                {
                    map.remove(&oldest_key);
                }
            }
            map.insert(
                key,
                PendingEmailCodeEntry {
                    code_hash,
                    created_at: now,
                    attempts: 0,
                },
            );
        }

        code
    }

    /// Verifies `candidate_code` in constant time, enforcing TTL and max-5-attempt lockout,
    /// and atomically consumes the entry upon match.
    pub fn verify_and_consume(
        &self,
        purpose: EmailCodePurpose,
        email: &str,
        candidate_code: &str,
    ) -> EmailCodeVerifyOutcome {
        self.verify_and_consume_at(purpose, email, candidate_code, Instant::now())
    }

    /// Verifies `candidate_code` at an explicit monotonic timestamp `now`.
    pub fn verify_and_consume_at(
        &self,
        purpose: EmailCodePurpose,
        email: &str,
        candidate_code: &str,
        now: Instant,
    ) -> EmailCodeVerifyOutcome {
        let normalized_email = email.trim().to_ascii_lowercase();
        let trimmed_code = candidate_code.trim();
        let key = (purpose, normalized_email.clone());

        let Ok(mut map) = self.entries.lock() else {
            return EmailCodeVerifyOutcome::MissingOrExpired;
        };

        let expired = map
            .get(&key)
            .map(|entry| now.saturating_duration_since(entry.created_at) >= self.ttl);
        match expired {
            None => return EmailCodeVerifyOutcome::MissingOrExpired,
            Some(true) => {
                map.remove(&key);
                return EmailCodeVerifyOutcome::MissingOrExpired;
            }
            Some(false) => {}
        }

        let candidate_hash = hash_email_code(purpose, &normalized_email, trimmed_code);
        let matched = map
            .get(&key)
            .is_some_and(|entry| constant_time_bytes_eq(&entry.code_hash, &candidate_hash));

        if matched {
            map.remove(&key);
            return EmailCodeVerifyOutcome::Verified;
        }

        if let Some(entry) = map.get_mut(&key) {
            entry.attempts = entry.attempts.saturating_add(1);
            if entry.attempts >= self.max_attempts {
                map.remove(&key);
                return EmailCodeVerifyOutcome::TooManyAttempts;
            }
            let remaining = self.max_attempts.saturating_sub(entry.attempts);
            return EmailCodeVerifyOutcome::InvalidCode {
                remaining_attempts: remaining,
            };
        }

        EmailCodeVerifyOutcome::MissingOrExpired
    }
}

fn generate_six_digit_os_code() -> String {
    // Rejection sampling avoids modulo bias across the 0..1_000_000 range.
    const UPPER_BOUND: u32 = 4_294_000_000;
    let mut raw = [0u8; 4];
    loop {
        rand::rngs::OsRng.fill_bytes(&mut raw);
        let candidate = u32::from_be_bytes(raw);
        if candidate < UPPER_BOUND {
            return format!("{:06}", candidate % 1_000_000);
        }
    }
}

fn hash_email_code(purpose: EmailCodePurpose, normalized_email: &str, code: &str) -> [u8; 32] {
    let mut hasher = Sha256::new();
    hasher.update(b"workdeck-email-code-v1:");
    hasher.update(purpose.tag().as_bytes());
    hasher.update(b":");
    hasher.update(normalized_email.as_bytes());
    hasher.update(b":");
    hasher.update(code.as_bytes());
    let digest = hasher.finalize();
    let mut out = [0u8; 32];
    out.copy_from_slice(digest.as_slice());
    out
}

fn constant_time_bytes_eq(a: &[u8; 32], b: &[u8; 32]) -> bool {
    let mut diff = 0u8;
    for (&x, &y) in a.iter().zip(b.iter()) {
        diff |= x ^ y;
    }
    diff == 0
}

const MAX_TRACKED_SESSIONS_PER_USER: usize = 64;

#[derive(Default)]
struct UserSessionState {
    active_by_user: HashMap<String, VecDeque<String>>,
    revoked_before_unix: HashMap<String, i64>,
}

/// Bounded in-memory registry tracking issued session IDs per user and password-reset
/// revocation cutoffs so password resets immediately invalidate all active user sessions.
#[derive(Default)]
pub struct UserSessionRegistry {
    inner: Mutex<UserSessionState>,
}

impl fmt::Debug for UserSessionRegistry {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let user_count = self
            .inner
            .lock()
            .map(|s| s.active_by_user.len())
            .unwrap_or(0);
        f.debug_struct("UserSessionRegistry")
            .field("tracked_users", &user_count)
            .field("sessions", &"[REDACTED]")
            .finish()
    }
}

impl UserSessionRegistry {
    /// Creates an empty [`UserSessionRegistry`].
    pub fn new() -> Self {
        Self::default()
    }

    /// Records an active `session_id` issued for `user_id`.
    pub fn register(&self, user_id: &str, session_id: String) {
        let Ok(mut state) = self.inner.lock() else {
            return;
        };
        let queue = state.active_by_user.entry(user_id.to_string()).or_default();
        while queue.len() >= MAX_TRACKED_SESSIONS_PER_USER {
            let _ = queue.pop_front();
        }
        queue.push_back(session_id);
    }

    /// Revokes every currently tracked session for `user_id` inside `sessions` and records
    /// a `revoked_before_unix` cutoff timestamp (`now_unix`).
    pub fn revoke_all_for_user(&self, user_id: &str, sessions: &SessionAuthority, now_unix: i64) {
        let Ok(mut state) = self.inner.lock() else {
            return;
        };
        if let Some(mut queue) = state.active_by_user.remove(user_id) {
            while let Some(sid) = queue.pop_front() {
                sessions.revoke(&sid);
            }
        }
        state
            .revoked_before_unix
            .insert(user_id.to_string(), now_unix);
    }

    /// Returns `true` when `issued_at` is strictly older than a recorded revocation cutoff.
    pub fn is_issued_before_revocation(&self, user_id: &str, issued_at: i64) -> bool {
        let Ok(state) = self.inner.lock() else {
            return false;
        };
        state
            .revoked_before_unix
            .get(user_id)
            .is_some_and(|&cutoff| issued_at < cutoff)
    }
}

#[cfg(test)]
mod tests {
    use axum::http::HeaderValue;
    use workdeck_storage::SessionSecret;

    use super::*;

    #[test]
    fn cookie_extraction_and_https_flags_behave_correctly() -> Result<(), Box<dyn std::error::Error>>
    {
        let mut headers = HeaderMap::new();
        headers.insert(
            header::COOKIE,
            HeaderValue::from_static("theme=dark; workdeck_session=abc.def; other=1"),
        );
        assert_eq!(extract_session_cookie(&headers).as_deref(), Some("abc.def"));

        let plain_cookie = build_session_set_cookie("tok.sig", &headers);
        assert!(plain_cookie.contains("HttpOnly"));
        assert!(plain_cookie.contains("SameSite=Lax"));
        assert!(plain_cookie.contains("Max-Age=604800"));
        assert!(!plain_cookie.contains("; Secure"));

        headers.insert("x-forwarded-proto", HeaderValue::from_static("https, http"));
        let tls_cookie = build_session_set_cookie("tok.sig", &headers);
        assert!(tls_cookie.ends_with("; Secure"));

        let cleared = build_clear_session_cookie(&headers);
        assert!(cleared.contains("Max-Age=0"));
        assert!(cleared.ends_with("; Secure"));
        Ok(())
    }

    #[test]
    fn demo_fallback_and_session_revocation_work() -> Result<(), Box<dyn std::error::Error>> {
        let core = WorkdeckState::with_demo_seed()?;
        ensure_demo_password_hashes(&core)?;
        let sessions = SessionAuthority::new(SessionSecret::generate());

        // Demo mode without cookie falls back to Alice.
        let empty = HeaderMap::new();
        let auth = resolve_auth(&core, &sessions, &empty)
            .map_err(|e| format!("unexpected auth failure: {e:?}"))?;
        assert_eq!(auth.user.email, "alice@example.com");
        assert!(auth.via_demo_fallback);

        // Demo password verifies with PBKDF2-SHA256.
        assert!(PasswordHasher::verify_password(
            DEMO_USER_PASSWORD,
            &auth.user.password_hash
        )?);

        // Issued cookie authenticates Bob and stops working after revocation.
        let (token, claims) = sessions.issue("user-bob", SESSION_TTL_SECS)?;
        let mut bob_headers = HeaderMap::new();
        bob_headers.insert(
            header::COOKIE,
            HeaderValue::from_str(&format!("{SESSION_COOKIE_NAME}={token}"))?,
        );
        let bob = resolve_auth(&core, &sessions, &bob_headers)
            .map_err(|e| format!("unexpected bob auth failure: {e:?}"))?;
        assert_eq!(bob.user.email, "bob@example.com");
        assert!(!bob.via_demo_fallback);

        sessions.revoke(&claims.session_id);
        let revoked = resolve_auth(&core, &sessions, &bob_headers);
        assert!(matches!(revoked, Err(AuthFailure::InvalidSession(_))));
        Ok(())
    }

    #[test]
    fn auth_rate_limiter_enforces_sliding_window_and_bounded_keys() {
        let limiter = AuthRateLimiter::with_max_keys(3, Duration::from_secs(60), 4);
        let t0 = Instant::now();

        // First 3 attempts within the 60s window succeed; 4th is rejected with Retry-After.
        assert!(limiter.check_at("auth_login:203.0.113.10", t0).is_ok());
        assert!(limiter
            .check_at("auth_login:203.0.113.10", t0 + Duration::from_secs(5))
            .is_ok());
        assert!(limiter
            .check_at("auth_login:203.0.113.10", t0 + Duration::from_secs(10))
            .is_ok());
        let blocked = limiter.check_at("auth_login:203.0.113.10", t0 + Duration::from_secs(12));
        assert_eq!(blocked, Err(48));

        // Different route bucket for the same client IP remains independent.
        assert!(limiter
            .check_at("auth_register:203.0.113.10", t0 + Duration::from_secs(12))
            .is_ok());

        // Once the oldest timestamp slides past the 60s window, quota reopens.
        assert!(limiter
            .check_at("auth_login:203.0.113.10", t0 + Duration::from_secs(61))
            .is_ok());

        // Bounded memory: inserting many distinct keys never exceeds max_keys (4).
        for idx in 0..16 {
            let key = format!("auth_login:198.51.100.{idx}");
            assert!(limiter
                .check_at(&key, t0 + Duration::from_secs(62 + idx))
                .is_ok());
            assert!(limiter.tracked_key_count() <= 4);
        }
    }

    #[test]
    fn auth_rate_limit_key_extracts_first_forwarded_hop_or_direct() {
        let mut headers = HeaderMap::new();
        assert_eq!(
            auth_rate_limit_key(&headers, "auth_login"),
            "auth_login:direct"
        );

        headers.insert(
            "x-forwarded-for",
            HeaderValue::from_static("198.51.100.42, 203.0.113.7"),
        );
        assert_eq!(
            auth_rate_limit_key(&headers, "auth_login"),
            "auth_login:198.51.100.42"
        );
    }

    #[test]
    fn pending_totp_and_oidc_stores_enforce_ttl_redaction_and_single_use(
    ) -> Result<(), Box<dyn std::error::Error>> {
        let totp_store = PendingTotpStore::with_limits(Duration::from_secs(600), 8);
        let t0 = Instant::now();
        let secret = TotpSecret::generate();
        let expected_b32 = secret.to_base32().to_string();
        let code = workdeck_storage::generate_totp_code(&secret, 1_700_000_000)?;
        totp_store.insert_at("user-bob".into(), secret, t0);

        // Wrong code leaves entry intact
        assert!(matches!(
            totp_store.verify_and_take_at("user-bob", "000000", 1_700_000_000, t0),
            PendingTotpVerify::InvalidCode
        ));

        // Valid code consumes entry and returns redacted Debug
        let ok = totp_store.verify_and_take_at(
            "user-bob",
            &code,
            1_700_000_000,
            t0 + Duration::from_secs(30),
        );
        assert!(format!("{ok:?}").contains("[REDACTED]"));
        match ok {
            PendingTotpVerify::Verified(b32) => assert_eq!(b32, expected_b32),
            other => return Err(format!("expected Verified, got {other:?}").into()),
        }
        assert!(matches!(
            totp_store.verify_and_take_at("user-bob", &code, 1_700_000_000, t0),
            PendingTotpVerify::MissingOrExpired
        ));

        // OIDC store single-use + Debug redaction + PKCE S256
        let oidc_store = PendingOidcStore::with_limits(Duration::from_secs(600), 8);
        let tx = OidcTransaction {
            code_verifier: "super-secret-verifier-value".into(),
            nonce: "secret-nonce-value".into(),
            redirect_uri: "http://127.0.0.1:8787/api/auth/oidc/callback".into(),
            created_at: t0,
        };
        let tx_dbg = format!("{tx:?}");
        assert!(tx_dbg.contains("[REDACTED]"));
        assert!(!tx_dbg.contains("super-secret-verifier-value"));
        assert!(!tx_dbg.contains("secret-nonce-value"));

        oidc_store.insert("state-1".into(), tx);
        assert!(oidc_store
            .take_at("state-1", t0 + Duration::from_secs(60))
            .is_some());
        assert!(oidc_store
            .take_at("state-1", t0 + Duration::from_secs(61))
            .is_none());

        // RFC 7636 Appendix B test vector for PKCE S256
        let rfc_challenge =
            compute_pkce_s256_challenge("dBjftJeZ4CVP-mB92K27uhbUJU1p1r_wW1gFWFOEjXk");
        assert_eq!(rfc_challenge, "E9Melhoa2OwvFrEMTJguCHaoeK1t8URWbuGJSstw-cM");
        Ok(())
    }

    #[test]
    fn pending_email_code_store_enforces_ttl_attempts_single_use_and_redaction() {
        let store = PendingEmailCodeStore::with_limits(Duration::from_secs(900), 16, 5);
        let t0 = Instant::now();

        let reg_code = store.issue_at(EmailCodePurpose::Registration, "NewUser@Example.com", t0);
        assert_eq!(reg_code.len(), 6);
        assert!(reg_code.bytes().all(|b| b.is_ascii_digit()));

        // Debug output must redact all codes and emails.
        let dbg = format!("{store:?}");
        assert!(dbg.contains("[REDACTED]"));
        assert!(!dbg.contains(&reg_code));
        assert!(!dbg.contains("newuser@example.com"));

        // Purpose separation: registration code cannot satisfy PasswordReset.
        assert_eq!(
            store.verify_and_consume_at(
                EmailCodePurpose::PasswordReset,
                "newuser@example.com",
                &reg_code,
                t0 + Duration::from_secs(10),
            ),
            EmailCodeVerifyOutcome::MissingOrExpired
        );

        // Wrong code decrements remaining attempts; valid code succeeds and consumes single-use entry.
        assert_eq!(
            store.verify_and_consume_at(
                EmailCodePurpose::Registration,
                "newuser@example.com",
                "000000",
                t0 + Duration::from_secs(10),
            ),
            if reg_code == "000000" {
                EmailCodeVerifyOutcome::Verified
            } else {
                EmailCodeVerifyOutcome::InvalidCode {
                    remaining_attempts: 4,
                }
            }
        );

        // Re-issue for deterministic 5-attempt lockout test.
        let reset_code = store.issue_at(EmailCodePurpose::PasswordReset, "alice@example.com", t0);
        let wrong = if reset_code == "123456" {
            "654321"
        } else {
            "123456"
        };
        for expected_rem in [4, 3, 2, 1] {
            assert_eq!(
                store.verify_and_consume_at(
                    EmailCodePurpose::PasswordReset,
                    "alice@example.com",
                    wrong,
                    t0 + Duration::from_secs(5),
                ),
                EmailCodeVerifyOutcome::InvalidCode {
                    remaining_attempts: expected_rem
                }
            );
        }
        // 5th wrong attempt triggers TooManyAttempts and evicts the entry.
        assert_eq!(
            store.verify_and_consume_at(
                EmailCodePurpose::PasswordReset,
                "alice@example.com",
                wrong,
                t0 + Duration::from_secs(6),
            ),
            EmailCodeVerifyOutcome::TooManyAttempts
        );
        assert_eq!(
            store.verify_and_consume_at(
                EmailCodePurpose::PasswordReset,
                "alice@example.com",
                &reset_code,
                t0 + Duration::from_secs(7),
            ),
            EmailCodeVerifyOutcome::MissingOrExpired
        );

        // TTL expiry after 15 minutes.
        let expiring = store.issue_at(EmailCodePurpose::Registration, "ttl@example.com", t0);
        assert_eq!(
            store.verify_and_consume_at(
                EmailCodePurpose::Registration,
                "ttl@example.com",
                &expiring,
                t0 + Duration::from_secs(900),
            ),
            EmailCodeVerifyOutcome::MissingOrExpired
        );
    }
}

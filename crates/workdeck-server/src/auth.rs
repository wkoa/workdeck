//! Session cookie authentication, PBKDF2 demo password bootstrapping, and RBAC
//! `ExecutionContext` derivation for `workdeck-server`.

use std::collections::BTreeSet;

use axum::http::{header, HeaderMap};
use chrono::Utc;
use cordon_core::{AgentIdentity, ExecutionContext};
use workdeck_core::{
    execution_context_for_user, UserAccount, WorkdeckError, WorkdeckState, DEFAULT_PRINCIPAL_ID,
};
use workdeck_storage::{PasswordHasher, SessionAuthority, StorageError, PASSWORD_SCHEME_PREFIX};

/// Name of the `HttpOnly` session cookie issued upon login, setup, registration, or demo switch.
pub const SESSION_COOKIE_NAME: &str = "workdeck_session";

/// Session cookie lifetime in seconds (7 days).
pub const SESSION_TTL_SECS: i64 = 7 * 24 * 3600;

/// Demo-only password assigned to RFC 2606 seeded accounts (`alice@example.com`,
/// `bob@example.com`, `carol@example.com`) when `--demo` mode is active.
///
/// Never used in production (`--demo` disabled); production workspaces require explicit
/// first-run onboarding via `POST /api/auth/setup`.
pub const DEMO_USER_PASSWORD: &str = "workdeck-demo-2026";

/// Faster PBKDF2 iteration count reserved exclusively for ephemeral `--demo` seed users
/// so local demos and integration tests start quickly while still exercising real PBKDF2-SHA256.
const DEMO_PBKDF2_ROUNDS: u32 = 10_000;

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
    if let Some(token) = extract_session_cookie(headers) {
        let now = Utc::now().timestamp();
        let claims = sessions.verify(&token, now).map_err(|err| match err {
            StorageError::SessionExpired => {
                AuthFailure::InvalidSession("session expired; please sign in again".to_string())
            }
            other => AuthFailure::InvalidSession(other.to_string()),
        })?;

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

/// Extracts the `workdeck_session` cookie value from HTTP request `Cookie` headers.
pub fn extract_session_cookie(headers: &HeaderMap) -> Option<String> {
    for raw_header in headers.get_all(header::COOKIE) {
        let Ok(cookie_str) = raw_header.to_str() else {
            continue;
        };
        for pair in cookie_str.split(';') {
            let trimmed = pair.trim();
            if let Some((name, value)) = trimmed.split_once('=') {
                if name.trim() == SESSION_COOKIE_NAME {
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
}

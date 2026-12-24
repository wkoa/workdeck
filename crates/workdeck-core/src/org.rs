//! Organization directory, departments, user accounts, RBAC scope mapping, and invite tokens.

use std::collections::BTreeSet;
use std::fmt;

use chrono::{DateTime, Utc};
use cordon_core::{AgentIdentity, ExecutionContext, Principal};
use rand::RngCore;
use serde::{Deserialize, Serialize};

/// Role-Based Access Control (RBAC) role assigned to an organization member.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum UserRole {
    /// Organization owner with full office, approval, and conference panel administration scopes.
    Owner,
    /// Workspace administrator with full office, approval, and conference panel administration scopes.
    Admin,
    /// Conference room and IT operations engineer with panel administration and approval scopes.
    Operator,
    /// Standard workspace member with office collaboration, approvals, and panel write scopes.
    Member,
    /// Read-only guest with `office:read` and `panel:read` scopes.
    Guest,
}

impl UserRole {
    /// Returns the authoritative set of Cordon capability scopes granted to this role.
    pub fn scopes(&self) -> BTreeSet<String> {
        let raw: &[&str] = match self {
            Self::Owner | Self::Admin => &[
                "office:read",
                "office:write",
                "office:admin",
                "approval:decide",
                "panel:read",
                "panel:write",
                "panel:admin",
                "infra:read",
                "infra:write",
            ],
            Self::Operator => &[
                "office:read",
                "office:write",
                "approval:decide",
                "panel:read",
                "panel:write",
                "panel:admin",
                "infra:read",
            ],
            Self::Member => &[
                "office:read",
                "office:write",
                "approval:decide",
                "panel:read",
                "panel:write",
            ],
            Self::Guest => &["office:read", "panel:read"],
        };
        raw.iter().map(|s| (*s).to_string()).collect()
    }

    /// Alias for [`UserRole::scopes`] returning the default authoritative Cordon scopes for this role.
    pub fn default_scopes(&self) -> BTreeSet<String> {
        self.scopes()
    }

    /// Returns `true` if this role has workspace administration privileges (`Owner` or `Admin`).
    pub const fn is_admin_or_owner(&self) -> bool {
        matches!(self, Self::Owner | Self::Admin)
    }

    /// Returns the canonical lowercase snake_case role label.
    pub const fn as_str(&self) -> &'static str {
        match self {
            Self::Owner => "owner",
            Self::Admin => "admin",
            Self::Operator => "operator",
            Self::Member => "member",
            Self::Guest => "guest",
        }
    }
}

impl fmt::Display for UserRole {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// Organizational department node supporting hierarchical parent chains and a department lead.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Department {
    /// Unique department identifier (e.g., `"dept-eng"`).
    pub id: String,
    /// Human-readable department display name.
    pub name: String,
    /// Optional parent department identifier for nested org charts.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub parent_id: Option<String>,
    /// Optional user identifier of the department lead.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub lead_user_id: Option<String>,
}

/// Internal organization user account record.
///
/// Implements a custom [`fmt::Debug`] that always redacts `password_hash`, `totp_secret_b32`,
/// and `totp_recovery_hashes` to prevent accidental secret leakage into logs or panic traces.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct UserAccount {
    /// Unique user identifier (e.g., `"user-alice"`).
    pub id: String,
    /// Unique RFC 2606 / organizational email address (e.g., `"alice@example.com"`).
    pub email: String,
    /// Human-readable display name.
    pub display_name: String,
    /// Job title or role description.
    pub title: String,
    /// Optional department identifier.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub department_id: Option<String>,
    /// Assigned RBAC role.
    pub role: UserRole,
    /// Salted password hash stored on the server side only (redacted in `Debug` output).
    pub password_hash: String,
    /// Whether this account is currently enabled.
    pub active: bool,
    /// UTC account creation timestamp.
    pub created_at: DateTime<Utc>,
    /// Whether TOTP two-factor authentication is currently enabled for this user.
    #[serde(default)]
    pub totp_enabled: bool,
    /// Base32-encoded TOTP shared secret stored server-side only (redacted in `Debug` output).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub totp_secret_b32: Option<String>,
    /// Hashed single-use TOTP recovery codes stored server-side only (redacted in `Debug` output).
    #[serde(default)]
    pub totp_recovery_hashes: Vec<String>,
    /// Optional external OpenID Connect (OIDC) `sub` claim linked to this account.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub oidc_subject: Option<String>,
}

impl UserAccount {
    /// Converts this internal account record into a secret-free [`PublicUserView`] DTO.
    pub fn to_public_view(&self) -> PublicUserView {
        PublicUserView::from(self)
    }
}

impl fmt::Debug for UserAccount {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("UserAccount")
            .field("id", &self.id)
            .field("email", &self.email)
            .field("display_name", &self.display_name)
            .field("title", &self.title)
            .field("department_id", &self.department_id)
            .field("role", &self.role)
            .field("password_hash", &"[REDACTED]")
            .field("active", &self.active)
            .field("created_at", &self.created_at)
            .field("totp_enabled", &self.totp_enabled)
            .field(
                "totp_secret_b32",
                &self.totp_secret_b32.as_ref().map(|_| "[REDACTED]"),
            )
            .field(
                "totp_recovery_hashes",
                &format!("[REDACTED; {}]", self.totp_recovery_hashes.len()),
            )
            .field("oidc_subject", &self.oidc_subject)
            .finish()
    }
}

/// Public, API-safe user projection guaranteed never to contain `password_hash`,
/// `totp_secret_b32`, or `totp_recovery_hashes`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PublicUserView {
    /// Unique user identifier.
    pub id: String,
    /// User email address.
    pub email: String,
    /// Human-readable display name.
    pub display_name: String,
    /// Job title or role description.
    pub title: String,
    /// Optional department identifier.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub department_id: Option<String>,
    /// Assigned RBAC role.
    pub role: UserRole,
    /// Active Cordon capability scopes derived from `role` (empty when `active == false`).
    pub scopes: Vec<String>,
    /// Whether this account is currently enabled.
    pub active: bool,
    /// UTC account creation timestamp.
    pub created_at: DateTime<Utc>,
    /// Whether TOTP two-factor authentication is currently enabled for this user.
    #[serde(default)]
    pub totp_enabled: bool,
    /// Whether this account is linked to an enterprise OIDC SSO identity.
    #[serde(default)]
    pub sso_linked: bool,
}

impl From<&UserAccount> for PublicUserView {
    fn from(user: &UserAccount) -> Self {
        let scopes = if user.active {
            user.role.scopes().into_iter().collect()
        } else {
            Vec::new()
        };
        Self {
            id: user.id.clone(),
            email: user.email.clone(),
            display_name: user.display_name.clone(),
            title: user.title.clone(),
            department_id: user.department_id.clone(),
            role: user.role,
            scopes,
            active: user.active,
            created_at: user.created_at,
            totp_enabled: user.totp_enabled,
            sso_linked: user
                .oidc_subject
                .as_deref()
                .is_some_and(|s| !s.trim().is_empty()),
        }
    }
}

impl From<UserAccount> for PublicUserView {
    fn from(user: UserAccount) -> Self {
        Self::from(&user)
    }
}

/// Time-limited, usage-bounded workspace invitation token for onboarding new members.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct InviteToken {
    /// Opaque cryptographic invitation code.
    pub code: String,
    /// RBAC role granted to users who redeem this invite.
    pub role: UserRole,
    /// Optional target department for users redeeming this invite.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub department_id: Option<String>,
    /// User identifier or email of the administrator who created the invite.
    pub created_by: String,
    /// UTC timestamp when the invite was created.
    pub created_at: DateTime<Utc>,
    /// UTC timestamp after which this invite can no longer be redeemed.
    pub expires_at: DateTime<Utc>,
    /// Maximum allowed redemptions.
    pub max_uses: u32,
    /// Number of times this invite has already been redeemed.
    pub uses: u32,
}

impl InviteToken {
    /// Returns `true` if this invite token has remaining uses and has not expired at `now`.
    pub fn is_valid_at(&self, now: DateTime<Utc>) -> bool {
        self.uses < self.max_uses && now < self.expires_at
    }
}

/// Maps a [`UserAccount`] and optional delegated agent identifier into a Cordon
/// [`ExecutionContext`] carrying the user's authoritative RBAC scopes.
///
/// Deactivated users (`active == false`) receive an empty scope set so all scoped actions
/// fail closed.
pub fn execution_context_for_user(
    user: &UserAccount,
    agent_id: Option<String>,
) -> ExecutionContext {
    let scopes = if user.active {
        user.role.scopes()
    } else {
        BTreeSet::new()
    };
    ExecutionContext {
        principal: Principal {
            id: user.email.clone(),
            scopes: scopes.clone(),
            device_fingerprint: Some(format!("user:{}", user.id)),
        },
        agent: agent_id.map(|id| AgentIdentity {
            id,
            allowed_scopes: scopes,
        }),
    }
}

/// Generates a URL-safe cryptographic invite code using OS randomness.
pub fn generate_invite_code() -> String {
    let mut bytes = [0u8; 12];
    rand::rngs::OsRng.fill_bytes(&mut bytes);
    format!("wd-inv-{}", hex::encode(bytes))
}

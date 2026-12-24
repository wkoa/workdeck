//! Enterprise integration domain models: pluggable OpenAI-compatible LLM provider
//! configuration and OpenID Connect (OIDC) Single Sign-On configuration with strict
//! secret redaction and endpoint validation.

use std::fmt;
use std::net::IpAddr;

use serde::{Deserialize, Serialize};

use crate::error::WorkdeckError;
use crate::infra::validate_domain_name;
use crate::mail::validate_email_address;
use crate::org::UserRole;
use crate::webhooks::{is_ssrf_forbidden_ipv4, is_ssrf_forbidden_ipv6, parse_http_url};

/// Server-side OpenAI-compatible LLM provider configuration for AI Copilot tool calling.
///
/// Implements a custom [`fmt::Debug`] that always redacts `api_key`.
#[derive(Clone, PartialEq, Serialize, Deserialize)]
pub struct LlmProviderConfig {
    /// Whether external/local LLM completions are enabled for Workdeck Copilot.
    #[serde(default)]
    pub enabled: bool,
    /// Display name of the configured provider (e.g., `"OpenAI"`, `"Ollama"`, `"vLLM"`).
    #[serde(default = "default_llm_provider_name")]
    pub provider_name: String,
    /// OpenAI-compatible API base URL (e.g., `"https://api.example.com/v1"` or `"http://127.0.0.1:11434/v1"`).
    #[serde(default = "default_llm_base_url")]
    pub base_url: String,
    /// Target chat model identifier (e.g., `"gpt-4o-mini"`, `"qwen2.5:14b"`).
    #[serde(default = "default_llm_model")]
    pub model: String,
    /// Optional Bearer API key stored exclusively on the server side (redacted in `Debug`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub api_key: Option<String>,
    /// Sampling temperature in `0.0..=2.0`.
    #[serde(default = "default_llm_temperature")]
    pub temperature: f32,
    /// Maximum completion tokens per turn.
    #[serde(default = "default_llm_max_tokens")]
    pub max_tokens: u32,
}

fn default_llm_provider_name() -> String {
    "OpenAI-Compatible".to_string()
}

fn default_llm_base_url() -> String {
    "https://api.example.com/v1".to_string()
}

fn default_llm_model() -> String {
    "gpt-4o-mini".to_string()
}

fn default_llm_temperature() -> f32 {
    0.2
}

fn default_llm_max_tokens() -> u32 {
    1024
}

impl Default for LlmProviderConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            provider_name: default_llm_provider_name(),
            base_url: default_llm_base_url(),
            model: default_llm_model(),
            api_key: None,
            temperature: default_llm_temperature(),
            max_tokens: default_llm_max_tokens(),
        }
    }
}

impl LlmProviderConfig {
    /// Converts this internal configuration into a secret-free [`PublicLlmConfigView`].
    pub fn to_public_view(&self) -> PublicLlmConfigView {
        PublicLlmConfigView::from(self)
    }
}

impl fmt::Debug for LlmProviderConfig {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("LlmProviderConfig")
            .field("enabled", &self.enabled)
            .field("provider_name", &self.provider_name)
            .field("base_url", &self.base_url)
            .field("model", &self.model)
            .field("api_key", &self.api_key.as_ref().map(|_| "[REDACTED]"))
            .field("temperature", &self.temperature)
            .field("max_tokens", &self.max_tokens)
            .finish()
    }
}

/// Public, API-safe view of [`LlmProviderConfig`] guaranteed never to contain `api_key`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PublicLlmConfigView {
    /// Whether LLM completions are enabled.
    pub enabled: bool,
    /// Provider display name.
    pub provider_name: String,
    /// Configured API base URL.
    pub base_url: String,
    /// Configured model name.
    pub model: String,
    /// Indicates whether a non-empty API key is currently stored on the server.
    pub has_api_key: bool,
    /// Sampling temperature.
    pub temperature: f32,
    /// Maximum completion tokens per turn.
    pub max_tokens: u32,
}

impl From<&LlmProviderConfig> for PublicLlmConfigView {
    fn from(cfg: &LlmProviderConfig) -> Self {
        Self {
            enabled: cfg.enabled,
            provider_name: cfg.provider_name.clone(),
            base_url: cfg.base_url.clone(),
            model: cfg.model.clone(),
            has_api_key: cfg.api_key.as_deref().is_some_and(|k| !k.trim().is_empty()),
            temperature: cfg.temperature,
            max_tokens: cfg.max_tokens,
        }
    }
}

impl From<LlmProviderConfig> for PublicLlmConfigView {
    fn from(cfg: LlmProviderConfig) -> Self {
        Self::from(&cfg)
    }
}

/// Validates an LLM provider base URL.
///
/// Accepts:
/// - `https://...` endpoints (blocking link-local cloud metadata `169.254/16` and `0/8`), OR
/// - loopback `http://127.0.0.1:...` / `http://localhost:...` / `http://[::1]:...` endpoints
///   for local Ollama, vLLM, or LM Studio runtimes.
pub fn validate_llm_base_url(raw: &str) -> Result<(), WorkdeckError> {
    validate_https_or_loopback_http(raw, "LLM base URL")
}

/// Validates a complete [`LlmProviderConfig`] before storing it in workspace state.
pub fn validate_llm_config(config: &LlmProviderConfig) -> Result<(), WorkdeckError> {
    if !config.temperature.is_finite() || !(0.0..=2.0).contains(&config.temperature) {
        return Err(WorkdeckError::InvalidInput(
            "LLM temperature must be a finite number between 0.0 and 2.0".into(),
        ));
    }
    if config.max_tokens == 0 || config.max_tokens > 131_072 {
        return Err(WorkdeckError::InvalidInput(
            "LLM max_tokens must be between 1 and 131072".into(),
        ));
    }
    if config.enabled {
        if config.provider_name.trim().is_empty() {
            return Err(WorkdeckError::InvalidInput(
                "LLM provider_name must not be empty when enabled".into(),
            ));
        }
        if config.model.trim().is_empty() {
            return Err(WorkdeckError::InvalidInput(
                "LLM model must not be empty when enabled".into(),
            ));
        }
        validate_llm_base_url(&config.base_url)?;
    } else if !config.base_url.trim().is_empty() {
        validate_llm_base_url(&config.base_url)?;
    }
    Ok(())
}

/// Server-side OpenID Connect (OIDC) SSO provider configuration.
///
/// Implements a custom [`fmt::Debug`] that always redacts `client_secret`.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct OidcProviderConfig {
    /// Whether OIDC Single Sign-On login is enabled.
    #[serde(default)]
    pub enabled: bool,
    /// Human-readable IdP button label (e.g., `"Okta SSO"`, `"Keycloak"`, `"Entra ID"`).
    #[serde(default = "default_oidc_display_name")]
    pub display_name: String,
    /// OIDC issuer identifier URL.
    #[serde(default)]
    pub issuer_url: String,
    /// OAuth 2.0 / OIDC authorization endpoint URL.
    #[serde(default)]
    pub authorization_endpoint: String,
    /// OAuth 2.0 / OIDC token exchange endpoint URL.
    #[serde(default)]
    pub token_endpoint: String,
    /// OIDC UserInfo endpoint URL.
    #[serde(default)]
    pub userinfo_endpoint: String,
    /// Registered OAuth 2.0 client identifier.
    #[serde(default)]
    pub client_id: String,
    /// Optional confidential client secret stored strictly on the server side (redacted in `Debug`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub client_secret: Option<String>,
    /// Requested OIDC scopes (must include `"openid"` when enabled).
    #[serde(default = "default_oidc_scopes")]
    pub scopes: Vec<String>,
    /// Default RBAC role assigned to newly auto-provisioned SSO users.
    #[serde(default = "default_oidc_role")]
    pub default_role: UserRole,
    /// IdP group names that automatically map to [`UserRole::Admin`].
    #[serde(default)]
    pub admin_groups: Vec<String>,
    /// Whether unknown authenticated OIDC users are automatically provisioned in the directory.
    #[serde(default = "default_oidc_auto_provision")]
    pub auto_provision: bool,
}

fn default_oidc_display_name() -> String {
    "Enterprise SSO".to_string()
}

fn default_oidc_scopes() -> Vec<String> {
    vec![
        "openid".to_string(),
        "email".to_string(),
        "profile".to_string(),
    ]
}

fn default_oidc_role() -> UserRole {
    UserRole::Member
}

fn default_oidc_auto_provision() -> bool {
    true
}

impl Default for OidcProviderConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            display_name: default_oidc_display_name(),
            issuer_url: String::new(),
            authorization_endpoint: String::new(),
            token_endpoint: String::new(),
            userinfo_endpoint: String::new(),
            client_id: String::new(),
            client_secret: None,
            scopes: default_oidc_scopes(),
            default_role: default_oidc_role(),
            admin_groups: Vec::new(),
            auto_provision: default_oidc_auto_provision(),
        }
    }
}

impl OidcProviderConfig {
    /// Converts this internal configuration into a secret-free [`PublicOidcConfigView`].
    pub fn to_public_view(&self) -> PublicOidcConfigView {
        PublicOidcConfigView::from(self)
    }
}

impl fmt::Debug for OidcProviderConfig {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("OidcProviderConfig")
            .field("enabled", &self.enabled)
            .field("display_name", &self.display_name)
            .field("issuer_url", &self.issuer_url)
            .field("authorization_endpoint", &self.authorization_endpoint)
            .field("token_endpoint", &self.token_endpoint)
            .field("userinfo_endpoint", &self.userinfo_endpoint)
            .field("client_id", &self.client_id)
            .field(
                "client_secret",
                &self.client_secret.as_ref().map(|_| "[REDACTED]"),
            )
            .field("scopes", &self.scopes)
            .field("default_role", &self.default_role)
            .field("admin_groups", &self.admin_groups)
            .field("auto_provision", &self.auto_provision)
            .finish()
    }
}

/// Public, API-safe view of [`OidcProviderConfig`] masking `client_secret`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PublicOidcConfigView {
    /// Whether OIDC SSO is enabled.
    pub enabled: bool,
    /// Human-readable IdP display name.
    pub display_name: String,
    /// OIDC issuer URL.
    pub issuer_url: String,
    /// Authorization endpoint URL.
    pub authorization_endpoint: String,
    /// Token endpoint URL.
    pub token_endpoint: String,
    /// UserInfo endpoint URL.
    pub userinfo_endpoint: String,
    /// OAuth 2.0 client identifier.
    pub client_id: String,
    /// Indicates whether a non-empty `client_secret` is configured on the server.
    pub has_client_secret: bool,
    /// Requested OIDC scopes.
    pub scopes: Vec<String>,
    /// Default RBAC role for auto-provisioned users.
    pub default_role: UserRole,
    /// IdP group names mapped to `UserRole::Admin`.
    pub admin_groups: Vec<String>,
    /// Whether automatic user provisioning on first SSO login is enabled.
    pub auto_provision: bool,
}

impl From<&OidcProviderConfig> for PublicOidcConfigView {
    fn from(cfg: &OidcProviderConfig) -> Self {
        Self {
            enabled: cfg.enabled,
            display_name: cfg.display_name.clone(),
            issuer_url: cfg.issuer_url.clone(),
            authorization_endpoint: cfg.authorization_endpoint.clone(),
            token_endpoint: cfg.token_endpoint.clone(),
            userinfo_endpoint: cfg.userinfo_endpoint.clone(),
            client_id: cfg.client_id.clone(),
            has_client_secret: cfg
                .client_secret
                .as_deref()
                .is_some_and(|s| !s.trim().is_empty()),
            scopes: cfg.scopes.clone(),
            default_role: cfg.default_role,
            admin_groups: cfg.admin_groups.clone(),
            auto_provision: cfg.auto_provision,
        }
    }
}

impl From<OidcProviderConfig> for PublicOidcConfigView {
    fn from(cfg: OidcProviderConfig) -> Self {
        Self::from(&cfg)
    }
}

/// Validates an [`OidcProviderConfig`], enforcing required endpoints, HTTPS transport
/// (or loopback HTTP for local development IdPs), and presence of the `"openid"` scope
/// whenever `config.enabled == true`.
pub fn validate_oidc_config(config: &OidcProviderConfig) -> Result<(), WorkdeckError> {
    if config.enabled {
        if config.display_name.trim().is_empty() {
            return Err(WorkdeckError::InvalidInput(
                "OIDC display_name must not be empty when enabled".into(),
            ));
        }
        if config.client_id.trim().is_empty() {
            return Err(WorkdeckError::InvalidInput(
                "OIDC client_id must not be empty when enabled".into(),
            ));
        }
        validate_https_or_loopback_http(&config.issuer_url, "OIDC issuer_url")?;
        validate_https_or_loopback_http(
            &config.authorization_endpoint,
            "OIDC authorization_endpoint",
        )?;
        validate_https_or_loopback_http(&config.token_endpoint, "OIDC token_endpoint")?;
        validate_https_or_loopback_http(&config.userinfo_endpoint, "OIDC userinfo_endpoint")?;

        if !config.scopes.iter().any(|s| s.trim() == "openid") {
            return Err(WorkdeckError::InvalidInput(
                "OIDC scopes must include 'openid'".into(),
            ));
        }
    } else {
        for (label, raw) in [
            ("OIDC issuer_url", &config.issuer_url),
            (
                "OIDC authorization_endpoint",
                &config.authorization_endpoint,
            ),
            ("OIDC token_endpoint", &config.token_endpoint),
            ("OIDC userinfo_endpoint", &config.userinfo_endpoint),
        ] {
            if !raw.trim().is_empty() {
                validate_https_or_loopback_http(raw, label)?;
            }
        }
    }
    Ok(())
}

fn validate_https_or_loopback_http(raw: &str, label: &str) -> Result<(), WorkdeckError> {
    let parsed =
        parse_http_url(raw).map_err(|e| WorkdeckError::InvalidInput(format!("{label}: {e}")))?;
    let is_loopback =
        parsed.host == "127.0.0.1" || parsed.host == "localhost" || parsed.host == "::1";

    if parsed.scheme == "http" {
        if is_loopback {
            return Ok(());
        }
        return Err(WorkdeckError::InvalidInput(format!(
            "{label} must use https:// (http:// is only permitted for loopback 127.0.0.1/localhost)"
        )));
    }

    // For https://, block link-local cloud metadata and unspecified addresses even for admin endpoints.
    if let Ok(ip) = parsed.host.parse::<IpAddr>() {
        let is_metadata_or_unspecified = match ip {
            IpAddr::V4(v4) => {
                v4.is_link_local()
                    || v4.octets()[0] == 0
                    || v4.is_broadcast()
                    || v4.is_multicast()
                    || (!is_loopback && !v4.is_private() && is_ssrf_forbidden_ipv4(v4))
            }
            IpAddr::V6(v6) => {
                v6.is_unspecified()
                    || v6.is_multicast()
                    || (!is_loopback
                        && (v6.segments()[0] & 0xffc0) == 0xfe80
                        && is_ssrf_forbidden_ipv6(v6))
            }
        };
        if is_metadata_or_unspecified {
            return Err(WorkdeckError::InvalidInput(format!(
                "{label} target IP '{}' is not permitted",
                parsed.host
            )));
        }
    } else if parsed.is_ipv6_literal {
        return Err(WorkdeckError::InvalidInput(format!(
            "{label} contains an invalid IPv6 literal"
        )));
    }

    Ok(())
}

/// Self-registration access mode governing how new users may create accounts without an invite.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RegistrationMode {
    /// New accounts require an administrator-issued invitation token (safest default).
    #[default]
    InviteOnly,
    /// Users with email addresses matching [`RegistrationPolicyConfig::allowed_domains`] may self-register.
    DomainAllowlist,
    /// Any valid email address may self-register (optionally gated by email verification).
    Open,
}

/// Workspace self-registration policy configuration.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RegistrationPolicyConfig {
    /// Self-registration access mode (defaults to [`RegistrationMode::InviteOnly`]).
    #[serde(default)]
    pub mode: RegistrationMode,
    /// Allowed lowercase corporate email domains when `mode == RegistrationMode::DomainAllowlist`.
    #[serde(default)]
    pub allowed_domains: Vec<String>,
    /// Whether an email verification code is required before completing self-registration.
    #[serde(default = "default_require_email_verification")]
    pub require_email_verification: bool,
    /// Default RBAC role assigned to newly self-registered users (defaults to [`UserRole::Member`]).
    #[serde(default = "default_registration_role")]
    pub default_role: UserRole,
}

fn default_require_email_verification() -> bool {
    true
}

fn default_registration_role() -> UserRole {
    UserRole::Member
}

impl Default for RegistrationPolicyConfig {
    fn default() -> Self {
        Self {
            mode: RegistrationMode::InviteOnly,
            allowed_domains: Vec::new(),
            require_email_verification: default_require_email_verification(),
            default_role: default_registration_role(),
        }
    }
}

/// Validates a [`RegistrationPolicyConfig`] before storing it in workspace state.
pub fn validate_registration_policy(
    config: &RegistrationPolicyConfig,
) -> Result<(), WorkdeckError> {
    if config.default_role.is_admin_or_owner() {
        return Err(WorkdeckError::InvalidInput(
            "self-registration default_role cannot be Owner or Admin".into(),
        ));
    }

    let mut valid_count = 0usize;
    for raw_domain in &config.allowed_domains {
        let stripped = raw_domain.trim().trim_start_matches('@');
        if stripped.is_empty() {
            return Err(WorkdeckError::InvalidInput(
                "registration allowed_domains must not contain empty entries".into(),
            ));
        }
        let _ = validate_domain_name(stripped)?;
        valid_count += 1;
    }

    if config.mode == RegistrationMode::DomainAllowlist && valid_count == 0 {
        return Err(WorkdeckError::InvalidInput(
            "domain_allowlist registration mode requires at least one valid allowed domain".into(),
        ));
    }

    Ok(())
}

/// Evaluates whether `email` is permitted to self-register under `policy`.
pub fn check_email_allowed_for_self_registration(
    policy: &RegistrationPolicyConfig,
    email: &str,
) -> Result<(), WorkdeckError> {
    let normalized = validate_email_address(email)?;
    let domain = normalized
        .split_once('@')
        .map(|(_, d)| d)
        .unwrap_or_default();

    match policy.mode {
        RegistrationMode::InviteOnly => Err(WorkdeckError::Forbidden(
            "self-registration is disabled; an invitation token is required".into(),
        )),
        RegistrationMode::Open => Ok(()),
        RegistrationMode::DomainAllowlist => {
            let allowed = policy.allowed_domains.iter().any(|entry| {
                let candidate = entry
                    .trim()
                    .trim_start_matches('@')
                    .trim_end_matches('.')
                    .to_ascii_lowercase();
                !candidate.is_empty() && candidate == domain
            });
            if allowed {
                Ok(())
            } else {
                Err(WorkdeckError::Forbidden(format!(
                    "email domain '{domain}' is not allowed for self-registration"
                )))
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn llm_config_redacts_api_key_and_validates_urls() -> Result<(), Box<dyn std::error::Error>> {
        let cfg = LlmProviderConfig {
            enabled: true,
            provider_name: "Local Ollama".into(),
            base_url: "http://127.0.0.1:11434/v1".into(),
            model: "qwen2.5:14b".into(),
            api_key: Some("sk-ephemeral-test-secret-9999".into()),
            temperature: 0.3,
            max_tokens: 2048,
        };
        validate_llm_config(&cfg)?;

        let dbg = format!("{cfg:?}");
        assert!(dbg.contains("[REDACTED]"));
        assert!(!dbg.contains("sk-ephemeral-test-secret-9999"));

        let view = cfg.to_public_view();
        assert!(view.has_api_key);
        let view_json = serde_json::to_string(&view)?;
        assert!(!view_json.contains("sk-ephemeral-test-secret-9999"));
        assert!(!view_json.contains("\"api_key\""));

        // Valid URLs
        assert!(validate_llm_base_url("https://api.example.com/v1").is_ok());
        assert!(validate_llm_base_url("http://127.0.0.1:11434/v1").is_ok());
        assert!(validate_llm_base_url("http://localhost:8000/v1").is_ok());

        // Rejected URLs
        assert!(validate_llm_base_url("http://api.example.com/v1").is_err());
        assert!(validate_llm_base_url("https://169.254.169.254/latest").is_err());
        assert!(validate_llm_base_url("ftp://example.com/v1").is_err());
        Ok(())
    }

    #[test]
    fn oidc_config_redacts_secret_and_validates_fields() -> Result<(), Box<dyn std::error::Error>> {
        let cfg = OidcProviderConfig {
            enabled: true,
            display_name: "Example SSO".into(),
            issuer_url: "https://idp.example.com".into(),
            authorization_endpoint: "https://idp.example.com/oauth2/authorize".into(),
            token_endpoint: "https://idp.example.com/oauth2/token".into(),
            userinfo_endpoint: "https://idp.example.com/oauth2/userinfo".into(),
            client_id: "workdeck-web".into(),
            client_secret: Some("oidc-secret-value-xyz".into()),
            scopes: vec!["openid".into(), "email".into(), "profile".into()],
            default_role: UserRole::Member,
            admin_groups: vec!["workdeck-admins".into()],
            auto_provision: true,
        };
        validate_oidc_config(&cfg)?;

        let dbg = format!("{cfg:?}");
        assert!(dbg.contains("[REDACTED]"));
        assert!(!dbg.contains("oidc-secret-value-xyz"));

        let view = cfg.to_public_view();
        assert!(view.has_client_secret);
        let view_json = serde_json::to_string(&view)?;
        assert!(!view_json.contains("oidc-secret-value-xyz"));
        assert!(!view_json.contains("\"client_secret\""));

        // Missing openid scope rejected
        let mut bad_scope = cfg.clone();
        bad_scope.scopes = vec!["email".into()];
        assert!(validate_oidc_config(&bad_scope).is_err());

        // Remote insecure HTTP rejected
        let mut bad_http = cfg;
        bad_http.token_endpoint = "http://idp.example.com/oauth2/token".into();
        assert!(validate_oidc_config(&bad_http).is_err());
        Ok(())
    }
}

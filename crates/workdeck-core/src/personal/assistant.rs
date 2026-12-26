//! Personal Assistant powered by local loopback oMLX, OpenAI-compatible providers,
//! or organization defaults, plus personal preferences, reminders lifecycle,
//! daily briefing records, and owner-local goal binding verification.

use std::collections::BTreeSet;
use std::fmt;
use std::net::IpAddr;
use std::path::{Component, Path};

use chrono::{DateTime, Duration, NaiveDate, Utc};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use super::opc_crm::{validate_currency_code, CashflowCategory, CashflowKind};
use super::{absent, conflict, field, invalid, Desk, LoadedGoalState, LocalGoalKey, Result};
use crate::webhooks::{
    is_forbidden_internal_hostname, is_ssrf_forbidden_ipv4, is_ssrf_forbidden_ipv6, parse_http_url,
    validate_public_dns_hostname,
};

/// Maximum number of recent [`AssistantRun`] records retained per owner desk.
pub const MAX_ASSISTANT_RUNS: usize = 100;

/// Maximum number of [`Reminder`] records stored per owner desk.
pub const MAX_REMINDERS: usize = 500;

/// Maximum number of recent [`DailyBriefingRecord`] snapshots retained per owner desk.
pub const MAX_BRIEFINGS: usize = 60;

const DEFAULT_OMLX_BASE_URL: &str = "http://127.0.0.1:8000";
const MIN_OMLX_MAX_TOKENS: u32 = 128;
const MAX_OMLX_MAX_TOKENS: u32 = 131_072;
const MAX_OMLX_TEMPERATURE_PCT: u8 = 200;
const MAX_PROVIDER_NAME_CHARS: usize = 80;
const MAX_API_KEY_BYTES: usize = 4096;
const MAX_PROPOSED_ACTIONS_PER_RUN: usize = 25;

fn default_omlx_enabled() -> bool {
    true
}

fn default_omlx_base_url() -> String {
    DEFAULT_OMLX_BASE_URL.to_owned()
}

fn default_kanban_priority() -> String {
    "medium".to_owned()
}

fn default_pref_currency() -> String {
    "CNY".to_owned()
}

fn default_pref_landing_view() -> String {
    "today".to_owned()
}

fn default_briefing_hour() -> u8 {
    9
}

fn plain_bounded(value: &str, max: usize, label: &str) -> Result<()> {
    let trimmed = value.trim();
    if trimmed.is_empty() || value.chars().any(char::is_control) || trimmed.chars().count() > max {
        return Err(invalid(&format!("{label} must be bounded plain text")));
    }
    Ok(())
}

fn optional_multiline_bounded(value: &str, max: usize, label: &str) -> Result<()> {
    if value.contains('\0') || value.chars().count() > max {
        return Err(invalid(&format!("{label} exceeds limit or contains NUL")));
    }
    Ok(())
}

/// Inference provider transport and ownership mode for the Personal Assistant.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ModelProviderMode {
    /// Local loopback-only oMLX HTTP server (`http://127.0.0.1:<port>`, `localhost`, `[::1]`).
    #[default]
    LocalOmlx,
    /// OpenAI-compatible HTTPS API endpoint (SSRF-protected) or explicit loopback gateway,
    /// with optional server-side redacted Bearer API key.
    #[serde(alias = "openai_compatible")]
    OpenAiCompatible,
    /// Inherit the organization's configured company-wide default model without exposing
    /// company API keys to individual users.
    CompanyDefault,
}

/// Model inference configuration for the Personal Assistant (and organization default model).
///
/// Supports three provider modes ([`ModelProviderMode::LocalOmlx`],
/// [`ModelProviderMode::OpenAiCompatible`], and [`ModelProviderMode::CompanyDefault`]).
/// Inference parameters (`max_tokens`, `temperature_pct`) default to `None` so requests
/// follow oMLX or provider-configured defaults unless explicitly overridden.
///
/// Implements a custom [`fmt::Debug`] that always redacts `api_key`. Public API responses
/// MUST use [`OmlxConfig::to_public_view`] or [`OmlxConfig::redacted`] so `api_key` is
/// never serialized back to clients.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct OmlxConfig {
    /// Selected model provider mode (defaults to [`ModelProviderMode::LocalOmlx`]).
    #[serde(default)]
    pub provider_mode: ModelProviderMode,
    /// Whether assistant model inference is enabled.
    #[serde(default = "default_omlx_enabled")]
    pub enabled: bool,
    /// Optional human-readable provider label (e.g. `"oMLX"`, `"OpenAI"`, `"DeepSeek"`,
    /// `"DashScope"`, `"OpenRouter"`, `"Custom"`).
    #[serde(default)]
    pub provider_name: String,
    /// Provider API base URL (default: `"http://127.0.0.1:8000"`).
    #[serde(default = "default_omlx_base_url")]
    pub base_url: String,
    /// Preferred model identifier (empty means auto-pick first discovered model from `/v1/models`).
    #[serde(default)]
    pub model: String,
    /// Optional completion token override (`128..=131_072`; `None` follows provider defaults).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_tokens: Option<u32>,
    /// Optional sampling temperature in integer percent (`0..=200` = `0.00..=2.00`;
    /// `None` follows provider defaults).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub temperature_pct: Option<u8>,
    /// Optional absolute filesystem path to local oMLX `settings.json`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub settings_path: Option<String>,
    /// Optional server-side Bearer API key (redacted in [`fmt::Debug`] and stripped from public views).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub api_key: Option<String>,
}

impl Default for OmlxConfig {
    fn default() -> Self {
        Self {
            provider_mode: ModelProviderMode::LocalOmlx,
            enabled: default_omlx_enabled(),
            provider_name: String::new(),
            base_url: default_omlx_base_url(),
            model: String::new(),
            max_tokens: None,
            temperature_pct: None,
            settings_path: None,
            api_key: None,
        }
    }
}

impl fmt::Debug for OmlxConfig {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("OmlxConfig")
            .field("provider_mode", &self.provider_mode)
            .field("enabled", &self.enabled)
            .field("provider_name", &self.provider_name)
            .field("base_url", &self.base_url)
            .field("model", &self.model)
            .field("max_tokens", &self.max_tokens)
            .field("temperature_pct", &self.temperature_pct)
            .field("settings_path", &self.settings_path)
            .field("api_key", &self.api_key.as_ref().map(|_| "[REDACTED]"))
            .finish()
    }
}

impl OmlxConfig {
    /// Returns `true` when this configuration equals [`OmlxConfig::default`].
    pub fn is_default(&self) -> bool {
        *self == Self::default()
    }

    /// Returns `base_url` without trailing slashes for deterministic endpoint joining.
    pub fn normalized_base_url(&self) -> String {
        self.base_url.trim().trim_end_matches('/').to_owned()
    }

    /// Converts optional `temperature_pct` (`0..=200`) into a floating-point sampling
    /// temperature (`0.0..=2.0`), returning `None` when following provider defaults.
    pub fn temperature(&self) -> Option<f32> {
        self.temperature_pct.map(|p| f32::from(p) / 100.0)
    }

    /// Returns `true` when both `max_tokens` and `temperature_pct` are `None`
    /// (requests omit both parameters and follow oMLX/provider defaults).
    pub fn follow_provider_defaults(&self) -> bool {
        self.max_tokens.is_none() && self.temperature_pct.is_none()
    }

    /// Returns `true` when a non-empty server-side `api_key` is currently stored.
    pub fn api_key_configured(&self) -> bool {
        self.api_key
            .as_deref()
            .is_some_and(|k| !k.trim().is_empty())
    }

    /// Converts this configuration into a secret-free [`PublicOmlxConfigView`].
    pub fn to_public_view(&self) -> PublicOmlxConfigView {
        PublicOmlxConfigView::from(self)
    }

    /// Returns a clone with `api_key` stripped (`None`) for API-safe serialization.
    pub fn redacted(&self) -> Self {
        let mut copy = self.clone();
        copy.api_key = None;
        copy
    }

    /// Strictly validates provider-mode transport rules, SSRF defenses, path safety,
    /// secret hygiene, and optional inference bounds.
    ///
    /// Enforces:
    /// - [`ModelProviderMode::LocalOmlx`]: `base_url` MUST be `http://127.0.0.1:<port>`,
    ///   `http://localhost:<port>`, or `http://[::1]:<port>` (optionally followed by a clean path).
    /// - [`ModelProviderMode::OpenAiCompatible`]: `base_url` MUST pass
    ///   [`validate_openai_compatible_url`] (public `https://` blocking RFC 1918 / link-local /
    ///   CGNAT / unspecified / multicast / internal hosts, or explicit loopback `http://`).
    /// - [`ModelProviderMode::CompanyDefault`]: skips `base_url` check when empty; validates via
    ///   [`validate_openai_compatible_url`] when non-empty.
    /// - Optional `max_tokens` in `128..=131_072`, optional `temperature_pct` in `0..=200`.
    /// - `provider_name` at most 80 characters with no control characters.
    /// - `model` at most 256 characters with no control characters or `..`.
    /// - Optional `settings_path` must be an absolute path without control characters or `..`.
    /// - Optional `api_key` at most 4096 bytes with no control characters.
    pub fn validate(&self) -> Result<()> {
        match self.provider_mode {
            ModelProviderMode::LocalOmlx => validate_omlx_loopback_url(&self.base_url)?,
            ModelProviderMode::OpenAiCompatible => {
                validate_openai_compatible_url(&self.base_url)?;
            }
            ModelProviderMode::CompanyDefault => {
                if !self.base_url.trim().is_empty() {
                    validate_openai_compatible_url(&self.base_url)?;
                }
            }
        }

        if let Some(max_tokens) = self.max_tokens {
            if !(MIN_OMLX_MAX_TOKENS..=MAX_OMLX_MAX_TOKENS).contains(&max_tokens) {
                return Err(invalid("oMLX max_tokens must be between 128 and 131072"));
            }
        }
        if let Some(temperature_pct) = self.temperature_pct {
            if temperature_pct > MAX_OMLX_TEMPERATURE_PCT {
                return Err(invalid("oMLX temperature_pct must be between 0 and 200"));
            }
        }

        if self.provider_name.chars().any(char::is_control)
            || self.provider_name.chars().count() > MAX_PROVIDER_NAME_CHARS
        {
            return Err(invalid(
                "provider_name must be at most 80 characters without control characters",
            ));
        }

        if self.model.chars().any(char::is_control)
            || self.model.contains("..")
            || self.model.chars().count() > 256
        {
            return Err(invalid("invalid oMLX model identifier"));
        }

        if let Some(path_str) = &self.settings_path {
            validate_omlx_settings_path(path_str)?;
        }

        if let Some(key) = &self.api_key {
            if key.len() > MAX_API_KEY_BYTES || key.chars().any(char::is_control) {
                return Err(invalid(
                    "api_key must be at most 4096 bytes without control characters",
                ));
            }
        }

        Ok(())
    }
}

/// Public, API-safe view of [`OmlxConfig`] guaranteed never to expose `api_key`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PublicOmlxConfigView {
    /// Selected model provider mode.
    pub provider_mode: ModelProviderMode,
    /// Whether assistant model inference is enabled.
    pub enabled: bool,
    /// Human-readable provider display name.
    pub provider_name: String,
    /// Configured API base URL.
    pub base_url: String,
    /// Preferred model identifier.
    pub model: String,
    /// Optional completion token override (`None` = follow provider defaults).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_tokens: Option<u32>,
    /// Optional temperature override in integer percent `0..=200` (`None` = follow provider defaults).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub temperature_pct: Option<u8>,
    /// `true` when both `max_tokens` and `temperature_pct` are `None`.
    pub follow_provider_defaults: bool,
    /// Optional absolute filesystem path to local oMLX `settings.json`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub settings_path: Option<String>,
    /// `true` when a non-empty server-side `api_key` is stored.
    pub api_key_configured: bool,
}

impl From<&OmlxConfig> for PublicOmlxConfigView {
    fn from(cfg: &OmlxConfig) -> Self {
        Self {
            provider_mode: cfg.provider_mode,
            enabled: cfg.enabled,
            provider_name: cfg.provider_name.clone(),
            base_url: cfg.base_url.clone(),
            model: cfg.model.clone(),
            max_tokens: cfg.max_tokens,
            temperature_pct: cfg.temperature_pct,
            follow_provider_defaults: cfg.follow_provider_defaults(),
            settings_path: cfg.settings_path.clone(),
            api_key_configured: cfg.api_key_configured(),
        }
    }
}

impl From<OmlxConfig> for PublicOmlxConfigView {
    fn from(cfg: OmlxConfig) -> Self {
        Self::from(&cfg)
    }
}

fn deserialize_double_option<'de, T, D>(
    deserializer: D,
) -> std::result::Result<Option<Option<T>>, D::Error>
where
    T: Deserialize<'de>,
    D: serde::Deserializer<'de>,
{
    Option::<T>::deserialize(deserializer).map(Some)
}

/// Extracts a normalized `(provider_mode, scheme, host, port)` origin tuple used to bind
/// preserved server-side credentials strictly to their original provider endpoint.
pub fn provider_origin_key(
    mode: ModelProviderMode,
    raw_url: &str,
) -> Option<(ModelProviderMode, String, String, u16)> {
    let trimmed = raw_url.trim();
    if trimmed.is_empty() {
        return Some((mode, String::new(), String::new(), 0));
    }
    let parsed = parse_http_url(trimmed).ok()?;
    let default_port = if parsed.scheme == "https" { 443 } else { 80 };
    let port = extract_explicit_port(trimmed).unwrap_or(default_port);
    Some((mode, parsed.scheme, parsed.host, port))
}

fn extract_explicit_port(raw_url: &str) -> Option<u16> {
    let (_, rest) = raw_url.split_once("://")?;
    let authority = rest.split('/').next().unwrap_or(rest);
    if let Some(after_bracket) = authority.strip_prefix('[') {
        let (_, tail) = after_bracket.split_once(']')?;
        tail.strip_prefix(':')?.parse::<u16>().ok()
    } else {
        let (_, port_str) = authority.split_once(':')?;
        port_str.parse::<u16>().ok()
    }
}

/// Returns `true` iff two provider configurations share the exact same provider mode and
/// normalized `(scheme, host, port)` origin.
pub fn same_provider_origin(
    prev_mode: ModelProviderMode,
    prev_url: &str,
    next_mode: ModelProviderMode,
    next_url: &str,
) -> bool {
    match (
        provider_origin_key(prev_mode, prev_url),
        provider_origin_key(next_mode, next_url),
    ) {
        (Some(a), Some(b)) => a == b,
        _ => false,
    }
}

/// Patch update payload for [`OmlxConfig`] supporting non-destructive partial updates,
/// origin-bound `api_key` preservation (clearing automatically on provider/origin change),
/// explicit parameter clearing via JSON `null`, and explicit key removal via `clear_api_key`.
///
/// Implements a custom [`fmt::Debug`] that always redacts `api_key`.
#[derive(Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct OmlxConfigUpdate {
    /// Optional target model provider mode (`None` preserves existing mode).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub provider_mode: Option<ModelProviderMode>,
    /// Optional enabled flag (`None` preserves existing enabled state).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub enabled: Option<bool>,
    /// Optional provider display name (`None` preserves existing display name).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub provider_name: Option<String>,
    /// Optional configured API base URL (`None` preserves existing URL).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub base_url: Option<String>,
    /// Optional preferred model identifier (`None` preserves existing model).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
    /// Tri-state completion token override: field absent = preserve existing;
    /// `null` (`Some(None)`) = follow provider defaults; `Some(Some(n))` = override.
    #[serde(
        default,
        deserialize_with = "deserialize_double_option",
        skip_serializing_if = "Option::is_none"
    )]
    pub max_tokens: Option<Option<u32>>,
    /// Tri-state temperature percent override: field absent = preserve existing;
    /// `null` (`Some(None)`) = follow provider defaults; `Some(Some(p))` = override.
    #[serde(
        default,
        deserialize_with = "deserialize_double_option",
        skip_serializing_if = "Option::is_none"
    )]
    pub temperature_pct: Option<Option<u8>>,
    /// Tri-state local oMLX `settings.json` path: absent = preserve; `null` = clear; `Some(p)` = set.
    #[serde(
        default,
        deserialize_with = "deserialize_double_option",
        skip_serializing_if = "Option::is_none"
    )]
    pub settings_path: Option<Option<String>>,
    /// Optional new Bearer API key; when `None` (or blank) and `!clear_api_key`, preserves
    /// `existing.api_key` ONLY when the provider mode and `(scheme, host, port)` origin remain unchanged.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub api_key: Option<String>,
    /// When `true`, explicitly removes any previously stored server-side `api_key`.
    #[serde(default)]
    pub clear_api_key: bool,
}

/// Type alias for [`OmlxConfigUpdate`] for caller ergonomics.
pub type OmlxConfigUpdateInput = OmlxConfigUpdate;

impl fmt::Debug for OmlxConfigUpdate {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("OmlxConfigUpdate")
            .field("provider_mode", &self.provider_mode)
            .field("enabled", &self.enabled)
            .field("provider_name", &self.provider_name)
            .field("base_url", &self.base_url)
            .field("model", &self.model)
            .field("max_tokens", &self.max_tokens)
            .field("temperature_pct", &self.temperature_pct)
            .field("settings_path", &self.settings_path)
            .field("api_key", &self.api_key.as_ref().map(|_| "[REDACTED]"))
            .field("clear_api_key", &self.clear_api_key)
            .finish()
    }
}

impl OmlxConfigUpdate {
    /// Applies this patch onto `existing`, preserving omitted fields, binding any preserved
    /// `existing.api_key` strictly to the unchanged `(provider_mode, scheme, host, port)` origin
    /// (clearing automatically if origin or provider mode changes without an explicit new key),
    /// and validating the resulting [`OmlxConfig`].
    pub fn apply_onto(&self, existing: &OmlxConfig) -> Result<OmlxConfig> {
        let next_mode = self.provider_mode.unwrap_or(existing.provider_mode);
        let next_enabled = self.enabled.unwrap_or(existing.enabled);
        let next_provider_name = self
            .provider_name
            .clone()
            .unwrap_or_else(|| existing.provider_name.clone());
        let next_base_url = self
            .base_url
            .clone()
            .unwrap_or_else(|| existing.base_url.clone());
        let next_model = self.model.clone().unwrap_or_else(|| existing.model.clone());
        let next_max_tokens = match self.max_tokens {
            Some(v) => v,
            None => existing.max_tokens,
        };
        let next_temperature_pct = match self.temperature_pct {
            Some(v) => v,
            None => existing.temperature_pct,
        };
        let next_settings_path = match &self.settings_path {
            Some(v) => v.clone(),
            None => existing.settings_path.clone(),
        };

        let origin_unchanged = same_provider_origin(
            existing.provider_mode,
            &existing.base_url,
            next_mode,
            &next_base_url,
        );

        let next_api_key = if self.clear_api_key {
            None
        } else if let Some(ref raw_key) = self.api_key {
            if raw_key.len() > MAX_API_KEY_BYTES || raw_key.chars().any(char::is_control) {
                return Err(invalid(
                    "api_key must be at most 4096 bytes without control characters",
                ));
            }
            let trimmed = raw_key.trim();
            if trimmed.is_empty() {
                if origin_unchanged {
                    existing.api_key.clone()
                } else {
                    None
                }
            } else {
                Some(trimmed.to_owned())
            }
        } else if origin_unchanged {
            existing.api_key.clone()
        } else {
            None
        };

        let mut next = OmlxConfig {
            provider_mode: next_mode,
            enabled: next_enabled,
            provider_name: next_provider_name,
            base_url: next_base_url,
            model: next_model,
            max_tokens: next_max_tokens,
            temperature_pct: next_temperature_pct,
            settings_path: next_settings_path,
            api_key: next_api_key,
        };
        next.validate()?;
        next.provider_name = next.provider_name.trim().to_owned();
        next.model = next.model.trim().to_owned();
        if let Some(ref mut path) = next.settings_path {
            *path = path.trim().to_owned();
        }
        Ok(next)
    }
}

/// Owner-local base UI preferences and first-launch onboarding state stored on [`Desk`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PersonalPreferences {
    /// Whether the owner has completed or dismissed first-launch onboarding.
    #[serde(default)]
    pub onboarding_completed: bool,
    /// Preferred 3-letter uppercase ISO currency code (default: `"CNY"`).
    #[serde(default = "default_pref_currency")]
    pub default_currency: String,
    /// Preferred UI language (`""` = inherit organization/browser default, `"zh"`, or `"en"`).
    #[serde(default)]
    pub default_language: String,
    /// Default landing workspace view (`"today"`, `"messenger"`, `"mail"`, `"docs"`, `"tasks"`, `"settings"`).
    #[serde(default = "default_pref_landing_view")]
    pub landing_view: String,
    /// Whether desktop notification alerts are enabled for reminders and briefings.
    #[serde(default)]
    pub desktop_notifications: bool,
    /// Local wall-clock hour (`0..=23`, default `9`) for morning daily briefings.
    #[serde(default = "default_briefing_hour")]
    pub briefing_hour_local: u8,
}

impl Default for PersonalPreferences {
    fn default() -> Self {
        Self {
            onboarding_completed: false,
            default_currency: default_pref_currency(),
            default_language: String::new(),
            landing_view: default_pref_landing_view(),
            desktop_notifications: false,
            briefing_hour_local: default_briefing_hour(),
        }
    }
}

impl PersonalPreferences {
    /// Returns `true` when this preference set equals [`PersonalPreferences::default`].
    pub fn is_default(&self) -> bool {
        *self == Self::default()
    }

    /// Validates currency code, language, landing view, and briefing hour bounds.
    pub fn validate(&self) -> Result<()> {
        validate_currency_code(&self.default_currency)?;
        if !matches!(self.default_language.as_str(), "" | "zh" | "en") {
            return Err(invalid("default_language must be '', 'zh', or 'en'"));
        }
        if !matches!(
            self.landing_view.as_str(),
            "today" | "messenger" | "mail" | "docs" | "tasks" | "settings"
        ) {
            return Err(invalid(
                "landing_view must be one of 'today', 'messenger', 'mail', 'docs', 'tasks', or 'settings'",
            ));
        }
        if self.briefing_hour_local > 23 {
            return Err(invalid("briefing_hour_local must be between 0 and 23"));
        }
        Ok(())
    }
}

fn validate_clean_url_path(path: &str, label: &str) -> Result<()> {
    if path.is_empty() {
        return Ok(());
    }
    if path.contains("..") {
        return Err(invalid(&format!("{label} must not contain path traversal")));
    }
    for segment in path.split('/') {
        if segment == "." || segment == ".." {
            return Err(invalid(&format!(
                "{label} must not contain relative path segments"
            )));
        }
        if !segment.is_empty()
            && !segment
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.'))
        {
            return Err(invalid(&format!(
                "{label} contains invalid path characters"
            )));
        }
    }
    Ok(())
}

/// Validates an OpenAI-compatible provider base URL with strict SSRF protection.
///
/// Accepts:
/// - `https://<public-host>[:port][/clean-path]` (rejecting RFC 1918 private networks,
///   loopback, link-local / cloud metadata `169.254/16`, CGNAT `100.64/10`, unspecified,
///   multicast, unique-local IPv6, internal hostnames `.local`/`.internal`/`localhost`,
///   and non-canonical numeric IP encodings), OR
/// - Explicit loopback gateways `http://127.0.0.1:<port>[/path]`,
///   `http://localhost:<port>[/path]`, or `http://[::1]:<port>[/path]`.
///
/// Rejects embedded credentials (`@`), whitespace, control characters, queries (`?`),
/// fragments (`#`), backslashes (`\`), percent-encoding (`%`), and path traversal (`..`).
pub fn validate_openai_compatible_url(raw: &str) -> Result<()> {
    if raw.is_empty() {
        return Err(invalid("OpenAI-compatible base_url must not be empty"));
    }
    if raw.chars().any(|c| c.is_control() || c.is_whitespace()) {
        return Err(invalid(
            "OpenAI-compatible base_url must not contain control characters or whitespace",
        ));
    }
    if raw.contains('@') {
        return Err(invalid(
            "OpenAI-compatible base_url must not contain credentials",
        ));
    }
    if raw.contains('\\') || raw.contains('?') || raw.contains('#') || raw.contains('%') {
        return Err(invalid(
            "OpenAI-compatible base_url must not contain backslashes, percent-encoding, queries, or fragments",
        ));
    }

    let parsed = parse_http_url(raw)?;
    if parsed.scheme == "http" {
        return validate_omlx_loopback_url(raw);
    }

    // Scheme is guaranteed "https" by parse_http_url.
    let (_, rest) = raw
        .split_once("://")
        .ok_or_else(|| invalid("OpenAI-compatible base_url must include scheme"))?;
    let path = match rest.find('/') {
        Some(idx) => &rest[idx..],
        None => "",
    };
    validate_clean_url_path(path, "OpenAI-compatible base_url")?;

    if is_forbidden_internal_hostname(&parsed.host) {
        return Err(invalid(&format!(
            "OpenAI-compatible host '{}' is blocked by SSRF policy",
            parsed.host
        )));
    }

    if let Ok(ip) = parsed.host.parse::<IpAddr>() {
        let forbidden = match ip {
            IpAddr::V4(v4) => is_ssrf_forbidden_ipv4(v4),
            IpAddr::V6(v6) => is_ssrf_forbidden_ipv6(v6),
        };
        if forbidden {
            return Err(invalid(&format!(
                "OpenAI-compatible IP '{}' is blocked by SSRF policy",
                parsed.host
            )));
        }
        return Ok(());
    }

    if parsed.is_ipv6_literal {
        return Err(invalid(
            "invalid IPv6 literal in OpenAI-compatible base_url",
        ));
    }

    validate_public_dns_hostname(&parsed.host)
}

fn validate_omlx_loopback_url(raw: &str) -> Result<()> {
    if raw.is_empty() {
        return Err(invalid("oMLX base_url must not be empty"));
    }
    if raw.chars().any(|c| c.is_control() || c.is_whitespace()) {
        return Err(invalid(
            "oMLX base_url must not contain control characters or whitespace",
        ));
    }
    if raw.contains('@') {
        return Err(invalid("oMLX base_url must not contain credentials"));
    }
    if raw.contains('\\') || raw.contains('?') || raw.contains('#') || raw.contains('%') {
        return Err(invalid(
            "oMLX base_url must not contain backslashes, percent-encoding, queries, or fragments",
        ));
    }

    let (scheme, rest) = raw
        .split_once("://")
        .ok_or_else(|| invalid("oMLX base_url must include http:// scheme"))?;
    if !scheme.eq_ignore_ascii_case("http") {
        return Err(invalid(
            "oMLX base_url must use loopback http:// (remote https:// endpoints are forbidden)",
        ));
    }

    let (authority, path) = match rest.find('/') {
        Some(idx) => (&rest[..idx], &rest[idx..]),
        None => (rest, ""),
    };

    if authority.is_empty() {
        return Err(invalid(
            "oMLX base_url must specify a loopback host and port",
        ));
    }

    if let Some(after_bracket) = authority.strip_prefix('[') {
        let (host, remainder) = after_bracket
            .split_once(']')
            .ok_or_else(|| invalid("malformed IPv6 literal in oMLX base_url"))?;
        if host != "::1" {
            return Err(invalid(
                "oMLX base_url IPv6 host must be strictly loopback [::1]",
            ));
        }
        let port_str = remainder
            .strip_prefix(':')
            .ok_or_else(|| invalid("oMLX base_url must specify an explicit :<port>"))?;
        validate_nonzero_port(port_str)?;
    } else {
        let (host, port_str) = authority
            .split_once(':')
            .ok_or_else(|| invalid("oMLX base_url must specify an explicit :<port>"))?;
        if port_str.contains(':') {
            return Err(invalid("malformed host:port in oMLX base_url"));
        }
        let host_lower = host.to_ascii_lowercase();
        if host_lower != "127.0.0.1" && host_lower != "localhost" {
            return Err(invalid(
                "oMLX base_url host must be loopback 127.0.0.1, localhost, or [::1]",
            ));
        }
        validate_nonzero_port(port_str)?;
    }

    validate_clean_url_path(path, "oMLX base_url")
}

fn validate_nonzero_port(port_str: &str) -> Result<()> {
    if port_str.is_empty() || !port_str.bytes().all(|b| b.is_ascii_digit()) {
        return Err(invalid("oMLX base_url port must be numeric"));
    }
    let port: u16 = port_str
        .parse()
        .map_err(|_| invalid("oMLX base_url port out of range"))?;
    if port == 0 {
        return Err(invalid("oMLX base_url port must be greater than 0"));
    }
    Ok(())
}

fn validate_omlx_settings_path(path_str: &str) -> Result<()> {
    if path_str.trim().is_empty()
        || path_str.chars().any(char::is_control)
        || path_str.chars().count() > 1024
    {
        return Err(invalid(
            "oMLX settings_path must be a non-empty path without control characters",
        ));
    }
    if path_str.contains("..") {
        return Err(invalid(
            "oMLX settings_path must not contain parent-directory traversal",
        ));
    }
    #[cfg(not(windows))]
    if path_str.contains('\\') {
        return Err(invalid("oMLX settings_path must not contain backslashes"));
    }
    #[cfg(windows)]
    if path_str.starts_with("\\\\") {
        return Err(invalid(
            "oMLX settings_path must not use UNC or device paths",
        ));
    }
    let path = Path::new(path_str);
    if !path.is_absolute() {
        return Err(invalid("oMLX settings_path must be an absolute path"));
    }
    if path
        .components()
        .any(|component| matches!(component, Component::ParentDir))
    {
        return Err(invalid("oMLX settings_path must not traverse parent dirs"));
    }
    Ok(())
}

/// High-level workflow classification for a Personal Assistant run.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AssistantTaskKind {
    DailyBriefing,
    DraftDoc,
    EmailReply,
    MeetingFollowup,
    ResearchMemo,
    OpcDealProposal,
    Custom,
}

/// Workspace and personal references supplied as bounded read context to an assistant run.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct AssistantContextRefs {
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub note_ids: Vec<Uuid>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub mail_ids: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub doc_ids: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub task_ids: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub event_ids: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub deal_ids: Vec<Uuid>,
}

/// Concrete follow-up side effect proposed by an assistant run.
///
/// Proposals are never auto-executed: reminders are classified as `"L1"` and
/// document saves, mail drafts, Kanban tasks, OPC cashflow entries, calendar
/// event creation, and channel message posts are classified as `"L2"` requiring
/// explicit human approval.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum ProposedActionKind {
    CreateReminder {
        title: String,
        due_at: DateTime<Utc>,
        #[serde(default)]
        recurrence: ReminderRecurrence,
    },
    SaveDoc {
        title: String,
        markdown: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        space_id: Option<String>,
    },
    CreateMailDraft {
        to: Vec<String>,
        subject: String,
        body: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        in_reply_to: Option<String>,
    },
    CreateKanbanTask {
        title: String,
        #[serde(default)]
        description: String,
        #[serde(default = "default_kanban_priority")]
        priority: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        due_date: Option<String>,
    },
    RecordOpcCashflow {
        entry_kind: CashflowKind,
        category: CashflowCategory,
        amount_minor: i64,
        currency: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        deal_id: Option<Uuid>,
        #[serde(default)]
        memo: String,
    },
    CreateCalendarEvent {
        title: String,
        start_at: DateTime<Utc>,
        end_at: DateTime<Utc>,
        #[serde(default)]
        location: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        room: Option<String>,
        #[serde(default)]
        description: String,
    },
    PostChannelMessage {
        channel_id: String,
        content: String,
    },
}

impl ProposedActionKind {
    /// Returns the mandatory Cordon-aligned risk tier label (`"L1"` or `"L2"`).
    pub const fn risk_tier(&self) -> &'static str {
        match self {
            Self::CreateReminder { .. } => "L1",
            Self::SaveDoc { .. }
            | Self::CreateMailDraft { .. }
            | Self::CreateKanbanTask { .. }
            | Self::RecordOpcCashflow { .. }
            | Self::CreateCalendarEvent { .. }
            | Self::PostChannelMessage { .. } => "L2",
        }
    }

    /// Validates that the proposed action payload is well-formed and bounded.
    pub fn validate(&self) -> Result<()> {
        match self {
            Self::CreateReminder { title, .. } => plain_bounded(title, 240, "reminder title"),
            Self::SaveDoc {
                title,
                markdown,
                space_id,
            } => {
                plain_bounded(title, 240, "document title")?;
                optional_multiline_bounded(markdown, 128_000, "document markdown")?;
                if markdown.trim().is_empty() {
                    return Err(invalid("document markdown must not be empty"));
                }
                if let Some(space) = space_id {
                    plain_bounded(space, 120, "space_id")?;
                }
                Ok(())
            }
            Self::CreateMailDraft {
                to,
                subject,
                body,
                in_reply_to,
            } => {
                if to.is_empty() || to.len() > 50 {
                    return Err(invalid("mail draft requires 1..=50 recipients"));
                }
                for recipient in to {
                    plain_bounded(recipient, 254, "mail recipient")?;
                }
                plain_bounded(subject, 300, "mail subject")?;
                optional_multiline_bounded(body, 64_000, "mail body")?;
                if body.trim().is_empty() {
                    return Err(invalid("mail body must not be empty"));
                }
                if let Some(reply_id) = in_reply_to {
                    plain_bounded(reply_id, 256, "in_reply_to")?;
                }
                Ok(())
            }
            Self::CreateKanbanTask {
                title,
                description,
                priority,
                due_date,
            } => {
                plain_bounded(title, 240, "task title")?;
                optional_multiline_bounded(description, 16_000, "task description")?;
                plain_bounded(priority, 32, "task priority")?;
                if let Some(due) = due_date {
                    plain_bounded(due, 40, "task due_date")?;
                }
                Ok(())
            }
            Self::RecordOpcCashflow {
                amount_minor,
                currency,
                memo,
                ..
            } => {
                if *amount_minor <= 0 {
                    return Err(invalid("cashflow amount_minor must be strictly positive"));
                }
                validate_currency_code(currency)?;
                optional_multiline_bounded(memo, 1000, "cashflow memo")
            }
            Self::CreateCalendarEvent {
                title,
                start_at,
                end_at,
                location,
                room,
                description,
            } => {
                plain_bounded(title, 240, "calendar event title")?;
                if end_at <= start_at {
                    return Err(invalid(
                        "calendar event end_at must be strictly after start_at",
                    ));
                }
                if location.chars().any(char::is_control) {
                    return Err(invalid(
                        "calendar event location must not contain control characters",
                    ));
                }
                if !location.trim().is_empty() {
                    plain_bounded(location, 240, "calendar event location")?;
                }
                if let Some(room_id) = room {
                    plain_bounded(room_id, 120, "calendar event room")?;
                }
                optional_multiline_bounded(description, 8_000, "calendar event description")
            }
            Self::PostChannelMessage {
                channel_id,
                content,
            } => {
                plain_bounded(channel_id, 120, "channel_id")?;
                optional_multiline_bounded(content, 8_000, "channel message content")?;
                if content.trim().is_empty() {
                    return Err(invalid("channel message content must not be empty"));
                }
                Ok(())
            }
        }
    }
}

/// Lifecycle state of a single [`ProposedAssistantAction`].
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ProposedActionStatus {
    #[default]
    Pending,
    Approved,
    Rejected,
    Failed,
}

/// Reviewable side-effect proposal emitted by an [`AssistantRun`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProposedAssistantAction {
    pub id: Uuid,
    pub risk_tier: String,
    pub summary: String,
    pub action: ProposedActionKind,
    #[serde(default)]
    pub status: ProposedActionStatus,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub receipt_ref: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub decided_at: Option<DateTime<Utc>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    /// Optional owning [`super::AgentThread`] identifier when proposed inside a conversation thread.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub thread_id: Option<String>,
    /// Optional tool-call identifier linking this proposal to a thread event.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub call_id: Option<String>,
}

/// Persisted output and reviewable action proposals from a Personal Assistant run.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AssistantRun {
    pub id: Uuid,
    pub kind: AssistantTaskKind,
    pub instruction: String,
    #[serde(default)]
    pub context_refs: AssistantContextRefs,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub goal_key: Option<LocalGoalKey>,
    #[serde(default)]
    pub goal_verified: bool,
    pub model: String,
    pub title: String,
    pub markdown_body: String,
    pub summary: String,
    #[serde(default)]
    pub key_points: Vec<String>,
    #[serde(default)]
    pub open_questions: Vec<String>,
    #[serde(default)]
    pub proposed_actions: Vec<ProposedAssistantAction>,
    #[serde(default)]
    pub prompt_tokens: u64,
    #[serde(default)]
    pub completion_tokens: u64,
    #[serde(default)]
    pub elapsed_ms: u64,
    #[serde(default)]
    pub fallback_deterministic: bool,
    pub created_at: DateTime<Utc>,
}

/// Recurrence cadence for a personal [`Reminder`].
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ReminderRecurrence {
    #[default]
    Once,
    Daily,
    Weekly,
}

/// Execution state for a personal [`Reminder`].
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ReminderStatus {
    #[default]
    Pending,
    Snoozed,
    Done,
    Dismissed,
}

/// Owner-local personal reminder supporting snooze, recurrence, and single-fire due alerts.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Reminder {
    pub id: Uuid,
    pub title: String,
    #[serde(default)]
    pub notes: String,
    pub due_at: DateTime<Utc>,
    #[serde(default)]
    pub recurrence: ReminderRecurrence,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source_ref: Option<String>,
    #[serde(default)]
    pub status: ReminderStatus,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub snoozed_until: Option<DateTime<Utc>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub notified_at: Option<DateTime<Utc>>,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

impl Reminder {
    /// Returns `true` when this reminder is active and due at `now`.
    pub fn is_due_at(&self, now: DateTime<Utc>) -> bool {
        match self.status {
            ReminderStatus::Pending => self.due_at <= now,
            ReminderStatus::Snoozed => self.snoozed_until.is_some_and(|until| until <= now),
            ReminderStatus::Done | ReminderStatus::Dismissed => false,
        }
    }

    /// Returns the effective trigger timestamp while active (`Pending` or `Snoozed`).
    pub fn active_due_at(&self) -> Option<DateTime<Utc>> {
        match self.status {
            ReminderStatus::Pending => Some(self.due_at),
            ReminderStatus::Snoozed => self.snoozed_until.or(Some(self.due_at)),
            ReminderStatus::Done | ReminderStatus::Dismissed => None,
        }
    }
}

/// Input payload for creating a personal [`Reminder`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CreateReminderInput {
    pub title: String,
    #[serde(default)]
    pub notes: String,
    pub due_at: DateTime<Utc>,
    #[serde(default)]
    pub recurrence: ReminderRecurrence,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source_ref: Option<String>,
}

/// Partial update payload for completing, snoozing, dismissing, or editing a [`Reminder`].
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct UpdateReminderInput {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub notes: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub due_at: Option<DateTime<Utc>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub recurrence: Option<ReminderRecurrence>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub status: Option<ReminderStatus>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub snoozed_until: Option<DateTime<Utc>>,
}

/// Quantitative workspace + personal desk metrics captured alongside a [`DailyBriefingRecord`].
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct DailyBriefingStats {
    #[serde(default)]
    pub overdue_reminders: usize,
    #[serde(default)]
    pub due_today_reminders: usize,
    #[serde(default)]
    pub today_events: usize,
    #[serde(default)]
    pub unread_mails: usize,
    #[serde(default)]
    pub open_tasks: usize,
    #[serde(default)]
    pub pending_approvals: usize,
    #[serde(default)]
    pub active_opc_rounds: usize,
    #[serde(default)]
    pub open_opc_deals: usize,
    #[serde(default)]
    pub due_followups: usize,
}

/// Persisted morning, evening, or ad-hoc daily executive briefing for an owner.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DailyBriefingRecord {
    pub id: Uuid,
    pub date_ymd: String,
    pub mode: String,
    pub generated_by: String,
    pub markdown: String,
    #[serde(default)]
    pub stats: DailyBriefingStats,
    pub created_at: DateTime<Utc>,
}

fn validate_briefing_record(record: &DailyBriefingRecord) -> Result<()> {
    NaiveDate::parse_from_str(&record.date_ymd, "%Y-%m-%d")
        .map_err(|_| invalid("briefing date_ymd must be YYYY-MM-DD"))?;
    if !matches!(record.mode.as_str(), "morning" | "evening" | "adhoc") {
        return Err(invalid(
            "briefing mode must be 'morning', 'evening', or 'adhoc'",
        ));
    }
    plain_bounded(&record.generated_by, 256, "briefing generated_by")?;
    if record.generated_by != "deterministic"
        && !record.generated_by.starts_with("omlx:")
        && !record.generated_by.starts_with("openai:")
        && !record.generated_by.starts_with("company:")
    {
        return Err(invalid(
            "briefing generated_by must be 'deterministic' or prefixed with 'omlx:', 'openai:', or 'company:'",
        ));
    }
    optional_multiline_bounded(&record.markdown, 64_000, "briefing markdown")?;
    if record.markdown.trim().is_empty() {
        return Err(invalid("briefing markdown must not be empty"));
    }
    Ok(())
}

fn normalize_and_validate_run(run: &mut AssistantRun) -> Result<()> {
    if run.id.is_nil() {
        run.id = Uuid::new_v4();
    }
    optional_multiline_bounded(&run.instruction, 16_000, "assistant instruction")?;
    if run.instruction.trim().is_empty() {
        return Err(invalid("assistant instruction must not be empty"));
    }
    plain_bounded(&run.model, 256, "assistant model")?;
    plain_bounded(&run.title, 240, "assistant title")?;
    optional_multiline_bounded(&run.markdown_body, 128_000, "assistant markdown_body")?;
    optional_multiline_bounded(&run.summary, 2_000, "assistant summary")?;
    if run.key_points.len() > 50 {
        return Err(invalid("assistant key_points limit exceeded"));
    }
    for point in &run.key_points {
        optional_multiline_bounded(point, 500, "assistant key_point")?;
    }
    if run.open_questions.len() > 50 {
        return Err(invalid("assistant open_questions limit exceeded"));
    }
    for question in &run.open_questions {
        optional_multiline_bounded(question, 500, "assistant open_question")?;
    }
    if run.proposed_actions.len() > MAX_PROPOSED_ACTIONS_PER_RUN {
        return Err(invalid("assistant proposed_actions limit exceeded"));
    }

    let mut action_ids = BTreeSet::new();
    for action in &mut run.proposed_actions {
        if action.id.is_nil() {
            action.id = Uuid::new_v4();
        }
        if !action_ids.insert(action.id) {
            return Err(invalid("duplicate proposed action ID in assistant run"));
        }
        let expected_tier = action.action.risk_tier();
        if action.risk_tier.is_empty() {
            action.risk_tier = expected_tier.to_owned();
        } else if action.risk_tier != expected_tier {
            return Err(invalid(
                "proposed action risk_tier does not match action kind",
            ));
        }
        plain_bounded(&action.summary, 500, "proposed action summary")?;
        action.action.validate()?;
        if let Some(receipt) = &action.receipt_ref {
            plain_bounded(receipt, 500, "proposed action receipt_ref")?;
        }
        if let Some(err) = &action.error {
            optional_multiline_bounded(err, 1_000, "proposed action error")?;
        }
    }

    Ok(())
}

impl Desk {
    /// Verifies an optional owner-local G0–G5 goal binding before executing or
    /// recording goal-aligned assistant work or OPC deals.
    ///
    /// - Returns `Ok(false)` when `goal_key` is `None`.
    /// - Returns `Ok(true)` when the referenced goal exists, is the latest
    ///   version, is confirmed, is not withdrawn, and every ancestor down to `G0`
    ///   is confirmed and current.
    /// - Returns `Err(WorkdeckError::Conflict)` when the goal or any ancestor is
    ///   pending, stale, or withdrawn (and `Err(WorkdeckError::NotFound)` if absent).
    pub fn verify_optional_goal_binding(
        &self,
        owner: &str,
        goal_key: Option<LocalGoalKey>,
    ) -> Result<bool> {
        let Some(key) = goal_key else {
            return Ok(false);
        };
        let review = self.goal_review(owner, Some(key))?;
        match review.observed_state {
            LoadedGoalState::RecordedConfirmation => Ok(true),
            LoadedGoalState::Pending => Err(conflict("bound goal is pending confirmation")),
            LoadedGoalState::StaleVersion => Err(conflict("bound goal version is stale")),
            LoadedGoalState::StaleParent => Err(conflict(
                "bound goal has a stale, unconfirmed, or withdrawn ancestor",
            )),
            LoadedGoalState::Withdrawn => Err(conflict("bound goal has been withdrawn")),
            LoadedGoalState::Unmodeled => Err(conflict("bound goal is unmodeled")),
        }
    }

    /// Validates, verifies any optional goal binding, and appends an [`AssistantRun`],
    /// retaining at most [`MAX_ASSISTANT_RUNS`] (100) most recent entries.
    pub fn record_assistant_run(
        &mut self,
        owner: &str,
        mut run: AssistantRun,
    ) -> Result<AssistantRun> {
        let goal_verified = self.verify_optional_goal_binding(owner, run.goal_key)?;
        run.goal_verified = goal_verified;
        normalize_and_validate_run(&mut run)?;
        if self
            .assistant_runs
            .iter()
            .any(|existing| existing.id == run.id)
        {
            return Err(conflict("duplicate assistant run ID"));
        }
        self.assistant_runs.push(run.clone());
        if self.assistant_runs.len() > MAX_ASSISTANT_RUNS {
            let excess = self.assistant_runs.len() - MAX_ASSISTANT_RUNS;
            self.assistant_runs.drain(0..excess);
        }
        Ok(run)
    }

    /// Records an explicit approval, rejection, or execution failure decision on a
    /// pending [`ProposedAssistantAction`].
    pub fn decide_assistant_action(
        &mut self,
        run_id: Uuid,
        action_id: Uuid,
        status: ProposedActionStatus,
        receipt_ref: Option<String>,
        error: Option<String>,
    ) -> Result<ProposedAssistantAction> {
        if status == ProposedActionStatus::Pending {
            return Err(invalid(
                "decision status must be approved, rejected, or failed",
            ));
        }
        if let Some(ref receipt) = receipt_ref {
            plain_bounded(receipt, 500, "receipt_ref")?;
        }
        if let Some(ref err_msg) = error {
            optional_multiline_bounded(err_msg, 1_000, "error")?;
        }

        let run = self
            .assistant_runs
            .iter_mut()
            .find(|r| r.id == run_id)
            .ok_or_else(absent)?;
        let action = run
            .proposed_actions
            .iter_mut()
            .find(|a| a.id == action_id)
            .ok_or_else(absent)?;
        if action.status != ProposedActionStatus::Pending {
            return Err(conflict("proposed action has already been decided"));
        }
        action.status = status;
        action.receipt_ref = receipt_ref;
        action.error = error;
        action.decided_at = Some(Utc::now());
        Ok(action.clone())
    }

    /// Creates and stores a new personal [`Reminder`] (capped at [`MAX_REMINDERS`] = 500).
    pub fn add_reminder(&mut self, input: CreateReminderInput) -> Result<Reminder> {
        plain_bounded(&input.title, 240, "reminder title")?;
        optional_multiline_bounded(&input.notes, 4_000, "reminder notes")?;
        if let Some(ref source) = input.source_ref {
            plain_bounded(source, 256, "reminder source_ref")?;
        }
        if self.reminders.len() >= MAX_REMINDERS {
            return Err(conflict("reminder limit reached"));
        }
        let now = Utc::now();
        let reminder = Reminder {
            id: Uuid::new_v4(),
            title: input.title.trim().to_owned(),
            notes: input.notes.trim().to_owned(),
            due_at: input.due_at,
            recurrence: input.recurrence,
            source_ref: input.source_ref.map(|s| s.trim().to_owned()),
            status: ReminderStatus::Pending,
            snoozed_until: None,
            notified_at: None,
            created_at: now,
            updated_at: now,
        };
        self.reminders.push(reminder.clone());
        Ok(reminder)
    }

    /// Updates an existing personal [`Reminder`]: edit title/notes/due_at/recurrence,
    /// snooze until a timestamp, dismiss, reopen, or complete (auto-advancing `due_at`
    /// by 1 day for `Daily` or 7 days for `Weekly` recurrences).
    pub fn update_reminder(&mut self, id: Uuid, update: UpdateReminderInput) -> Result<Reminder> {
        if let Some(ref title) = update.title {
            plain_bounded(title, 240, "reminder title")?;
        }
        if let Some(ref notes) = update.notes {
            optional_multiline_bounded(notes, 4_000, "reminder notes")?;
        }
        if update.status == Some(ReminderStatus::Snoozed) && update.snoozed_until.is_none() {
            return Err(invalid("snoozed reminder requires snoozed_until timestamp"));
        }

        let reminder = self
            .reminders
            .iter_mut()
            .find(|r| r.id == id)
            .ok_or_else(absent)?;

        if let Some(title) = update.title {
            reminder.title = title.trim().to_owned();
        }
        if let Some(notes) = update.notes {
            reminder.notes = notes.trim().to_owned();
        }
        if let Some(recurrence) = update.recurrence {
            reminder.recurrence = recurrence;
        }
        if let Some(due_at) = update.due_at {
            reminder.due_at = due_at;
            reminder.notified_at = None;
        }

        let target_status = match (update.status, update.snoozed_until) {
            (Some(status), _) => Some(status),
            (None, Some(_)) => Some(ReminderStatus::Snoozed),
            (None, None) => None,
        };

        if let Some(status) = target_status {
            match status {
                ReminderStatus::Done => match reminder.recurrence {
                    ReminderRecurrence::Once => {
                        reminder.status = ReminderStatus::Done;
                        reminder.snoozed_until = None;
                    }
                    ReminderRecurrence::Daily => {
                        reminder.due_at += Duration::days(1);
                        reminder.status = ReminderStatus::Pending;
                        reminder.snoozed_until = None;
                        reminder.notified_at = None;
                    }
                    ReminderRecurrence::Weekly => {
                        reminder.due_at += Duration::days(7);
                        reminder.status = ReminderStatus::Pending;
                        reminder.snoozed_until = None;
                        reminder.notified_at = None;
                    }
                },
                ReminderStatus::Snoozed => {
                    reminder.status = ReminderStatus::Snoozed;
                    reminder.snoozed_until = update.snoozed_until;
                    reminder.notified_at = None;
                }
                ReminderStatus::Dismissed => {
                    reminder.status = ReminderStatus::Dismissed;
                    reminder.snoozed_until = None;
                }
                ReminderStatus::Pending => {
                    reminder.status = ReminderStatus::Pending;
                    reminder.snoozed_until = None;
                    reminder.notified_at = None;
                }
            }
        }

        reminder.updated_at = Utc::now();
        Ok(reminder.clone())
    }

    /// Returns all active reminders due at `now` that have not yet been notified for
    /// their current due window.
    pub fn due_reminders_unnotified(&self, now: DateTime<Utc>) -> Vec<Reminder> {
        self.reminders
            .iter()
            .filter(|r| r.is_due_at(now) && r.notified_at.is_none())
            .cloned()
            .collect()
    }

    /// Marks the specified reminders as notified at `now`, returning how many were updated.
    pub fn mark_reminders_notified(&mut self, ids: &[Uuid], now: DateTime<Utc>) -> usize {
        let mut updated = 0usize;
        for reminder in &mut self.reminders {
            if ids.contains(&reminder.id) {
                reminder.notified_at = Some(now);
                reminder.updated_at = now;
                updated += 1;
            }
        }
        updated
    }

    /// Validates and records a [`DailyBriefingRecord`], retaining at most
    /// [`MAX_BRIEFINGS`] (60) most recent records.
    pub fn record_briefing(
        &mut self,
        mut briefing: DailyBriefingRecord,
    ) -> Result<DailyBriefingRecord> {
        if briefing.id.is_nil() {
            briefing.id = Uuid::new_v4();
        }
        validate_briefing_record(&briefing)?;
        if self
            .briefings
            .iter()
            .any(|existing| existing.id == briefing.id)
        {
            return Err(conflict("duplicate daily briefing ID"));
        }
        self.briefings.push(briefing.clone());
        if self.briefings.len() > MAX_BRIEFINGS {
            let excess = self.briefings.len() - MAX_BRIEFINGS;
            self.briefings.drain(0..excess);
        }
        Ok(briefing)
    }

    /// Computes desk-local daily briefing counters at `now` (reminders, OPC rounds, deals, follow-ups).
    pub fn briefing_desk_stats(&self, now: DateTime<Utc>) -> DailyBriefingStats {
        let today = now.date_naive();
        let mut overdue_reminders = 0usize;
        let mut due_today_reminders = 0usize;
        for reminder in &self.reminders {
            if let Some(trigger_at) = reminder.active_due_at() {
                if trigger_at < now {
                    overdue_reminders += 1;
                }
                if trigger_at.date_naive() == today {
                    due_today_reminders += 1;
                }
            }
        }
        let active_opc_rounds = self.rounds.iter().filter(|r| r.closed.is_none()).count();
        let open_opc_deals = self.deals.iter().filter(|d| d.stage.is_open()).count();
        let due_followups = self
            .deals
            .iter()
            .filter(|d| d.stage.is_open() && d.next_followup_at.is_some_and(|t| t <= now))
            .count();

        DailyBriefingStats {
            overdue_reminders,
            due_today_reminders,
            today_events: 0,
            unread_mails: 0,
            open_tasks: 0,
            pending_approvals: 0,
            active_opc_rounds,
            open_opc_deals,
            due_followups,
        }
    }

    pub(super) fn validate_assistant(&self) -> Result<()> {
        self.omlx.validate()?;
        self.preferences.validate()?;

        if self.assistant_runs.len() > MAX_ASSISTANT_RUNS {
            return Err(invalid("too many stored assistant runs"));
        }
        let mut run_ids = BTreeSet::new();
        for run in &self.assistant_runs {
            if run.id.is_nil() || !run_ids.insert(run.id) {
                return Err(invalid("invalid or duplicate assistant run ID"));
            }
            let mut probe = run.clone();
            normalize_and_validate_run(&mut probe)?;
        }

        if self.reminders.len() > MAX_REMINDERS {
            return Err(invalid("too many stored reminders"));
        }
        let mut reminder_ids = BTreeSet::new();
        for reminder in &self.reminders {
            if reminder.id.is_nil() || !reminder_ids.insert(reminder.id) {
                return Err(invalid("invalid or duplicate reminder ID"));
            }
            field(&reminder.title, 240)?;
            optional_multiline_bounded(&reminder.notes, 4_000, "reminder notes")?;
            if reminder.status == ReminderStatus::Snoozed && reminder.snoozed_until.is_none() {
                return Err(invalid("snoozed reminder missing snoozed_until"));
            }
        }

        if self.briefings.len() > MAX_BRIEFINGS {
            return Err(invalid("too many stored daily briefings"));
        }
        let mut briefing_ids = BTreeSet::new();
        for briefing in &self.briefings {
            if briefing.id.is_nil() || !briefing_ids.insert(briefing.id) {
                return Err(invalid("invalid or duplicate daily briefing ID"));
            }
            validate_briefing_record(briefing)?;
        }

        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn omlx_config_enforces_strict_loopback_and_bounds(
    ) -> std::result::Result<(), Box<dyn std::error::Error>> {
        // Default config follows oMLX/provider defaults (max_tokens & temperature_pct are None).
        let default_cfg = OmlxConfig::default();
        assert_eq!(default_cfg.provider_mode, ModelProviderMode::LocalOmlx);
        assert!(default_cfg.enabled);
        assert_eq!(default_cfg.provider_name, "");
        assert_eq!(default_cfg.base_url, "http://127.0.0.1:8000");
        assert_eq!(default_cfg.model, "");
        assert_eq!(default_cfg.max_tokens, None);
        assert_eq!(default_cfg.temperature_pct, None);
        assert_eq!(default_cfg.temperature(), None);
        assert!(default_cfg.follow_provider_defaults());
        assert!(!default_cfg.api_key_configured());
        assert!(default_cfg.settings_path.is_none());
        assert!(default_cfg.api_key.is_none());
        default_cfg.validate()?;

        // Backward compatibility: older snapshots with numeric max_tokens & temperature_pct
        // and no provider_mode / provider_name / api_key deserialize cleanly.
        let legacy: OmlxConfig = serde_json::from_str(
            r#"{"enabled":true,"base_url":"http://127.0.0.1:8000","model":"qwen3","max_tokens":1024,"temperature_pct":20}"#,
        )?;
        assert_eq!(legacy.provider_mode, ModelProviderMode::LocalOmlx);
        assert_eq!(legacy.max_tokens, Some(1024));
        assert_eq!(legacy.temperature_pct, Some(20));
        assert_eq!(legacy.temperature(), Some(0.2));
        assert!(!legacy.follow_provider_defaults());
        legacy.validate()?;

        // Accepted loopback variants.
        for valid_url in [
            "http://127.0.0.1:8000",
            "http://localhost:8000",
            "http://[::1]:8000",
            "http://127.0.0.1:11434/v1",
            "http://localhost:8080/",
        ] {
            let cfg = OmlxConfig {
                base_url: valid_url.to_owned(),
                ..OmlxConfig::default()
            };
            cfg.validate()?;
        }

        // Rejected URLs in LocalOmlx mode: remote, HTTPS, TEST-NET, credentials, control chars, traversal, zero/missing port.
        for invalid_url in [
            "https://api.example.com/v1",
            "https://127.0.0.1:8000",
            "http://198.51.100.1:8000",
            "http://example.com:8000",
            "http://127.0.0.1",
            "http://127.0.0.1:0",
            "http://user:pass@127.0.0.1:8000",
            "http://127.0.0.1:8000/../etc/passwd",
            "http://127.0.0.1:8000/%2e%2e/secret",
            "http://127.0.0.1:8000\r\nX-Inject: 1",
            "http://127.0.0.1:8000?foo=bar",
            "http://[2001:db8::1]:8000",
        ] {
            let cfg = OmlxConfig {
                base_url: invalid_url.to_owned(),
                ..OmlxConfig::default()
            };
            assert!(
                cfg.validate().is_err(),
                "expected invalid oMLX URL to fail: {invalid_url}"
            );
        }

        // Bounds checks on optional max_tokens (128..=131_072), temperature_pct (0..=200),
        // provider_name, api_key, and settings_path.
        assert!(OmlxConfig {
            max_tokens: Some(128),
            temperature_pct: Some(0),
            ..OmlxConfig::default()
        }
        .validate()
        .is_ok());
        assert!(OmlxConfig {
            max_tokens: Some(131_072),
            temperature_pct: Some(200),
            ..OmlxConfig::default()
        }
        .validate()
        .is_ok());
        assert!(OmlxConfig {
            max_tokens: Some(127),
            ..OmlxConfig::default()
        }
        .validate()
        .is_err());
        assert!(OmlxConfig {
            max_tokens: Some(131_073),
            ..OmlxConfig::default()
        }
        .validate()
        .is_err());
        assert!(OmlxConfig {
            temperature_pct: Some(201),
            ..OmlxConfig::default()
        }
        .validate()
        .is_err());
        assert!(OmlxConfig {
            provider_name: "x".repeat(81),
            ..OmlxConfig::default()
        }
        .validate()
        .is_err());
        assert!(OmlxConfig {
            provider_name: "bad\nname".into(),
            ..OmlxConfig::default()
        }
        .validate()
        .is_err());
        assert!(OmlxConfig {
            api_key: Some("k".repeat(4097)),
            ..OmlxConfig::default()
        }
        .validate()
        .is_err());
        assert!(OmlxConfig {
            api_key: Some("sk-bad\r\nheader".into()),
            ..OmlxConfig::default()
        }
        .validate()
        .is_err());
        assert!(OmlxConfig {
            settings_path: Some("relative/settings.json".into()),
            ..OmlxConfig::default()
        }
        .validate()
        .is_err());
        assert!(OmlxConfig {
            settings_path: Some("/tmp/../etc/settings.json".into()),
            ..OmlxConfig::default()
        }
        .validate()
        .is_err());
        let valid_abs_settings = if cfg!(windows) {
            r"C:\Users\example\.omlx\settings.json"
        } else {
            "/Users/example/.omlx/settings.json"
        };
        assert!(OmlxConfig {
            settings_path: Some(valid_abs_settings.into()),
            ..OmlxConfig::default()
        }
        .validate()
        .is_ok());

        Ok(())
    }

    #[test]
    fn openai_compatible_ssrf_and_api_key_redaction_work(
    ) -> std::result::Result<(), Box<dyn std::error::Error>> {
        // Accepted HTTPS public providers & explicit loopback gateways.
        for valid_url in [
            "https://api.example.com/v1",
            "https://gateway.example.org:8443/compatible-mode/v1",
            "https://203.0.113.10/v1",
            "https://[2001:db8::1]:8443/v1",
            "http://127.0.0.1:11434/v1",
            "http://localhost:8000/v1",
            "http://[::1]:8000/v1",
        ] {
            let cfg = OmlxConfig {
                provider_mode: ModelProviderMode::OpenAiCompatible,
                provider_name: "Example AI".into(),
                base_url: valid_url.to_owned(),
                model: "gpt-4o-mini".into(),
                api_key: Some("sk-test-ephemeral-secret-0001".into()),
                ..OmlxConfig::default()
            };
            cfg.validate()?;
        }

        // Rejected SSRF targets, plaintext remote HTTP, credentials, queries, fragments, traversal.
        let rfc1918_10 = format!("https://{}/v1", std::net::Ipv4Addr::new(10, 0, 0, 5));
        let rfc1918_172 = format!("https://{}/v1", std::net::Ipv4Addr::new(172, 16, 0, 1));
        let rfc1918_192 = format!("https://{}/v1", std::net::Ipv4Addr::new(192, 168, 1, 10));
        let rfc1918_v4mapped = format!(
            "https://[::ffff:{}]/v1",
            std::net::Ipv4Addr::new(10, 0, 0, 1)
        );
        for blocked_url in [
            "http://169.254.169.254/latest/meta-data",
            "https://169.254.169.254/latest/meta-data",
            rfc1918_10.as_str(),
            rfc1918_172.as_str(),
            rfc1918_192.as_str(),
            "https://100.64.0.1/v1",
            "https://0.0.0.0/v1",
            "https://224.0.0.1/v1",
            "https://127.0.0.1/v1",
            "https://[::1]/v1",
            "https://[fe80::1]/v1",
            "https://[fc00::1]/v1",
            rfc1918_v4mapped.as_str(),
            "https://localhost/v1",
            "https://metadata.google.internal/v1",
            "https://service.local/v1",
            "http://api.example.com/v1",
            "http://127.0.0.1/v1",
            "https://user:pass@api.example.com/v1",
            "https://api.example.com/v1?api_key=leak",
            "https://api.example.com/v1#frag",
            "https://api.example.com/v1/../secret",
            "https://api.example.com/v1\r\nX-Inject: 1",
            "https://api.example.com /v1",
            "https://0177.0.0.1/v1",
        ] {
            let cfg = OmlxConfig {
                provider_mode: ModelProviderMode::OpenAiCompatible,
                base_url: blocked_url.to_owned(),
                ..OmlxConfig::default()
            };
            assert!(
                cfg.validate().is_err(),
                "expected SSRF/invalid OpenAI-compatible URL to fail: {blocked_url}"
            );
        }

        // CompanyDefault allows empty base_url, and validates if non-empty.
        let company_empty = OmlxConfig {
            provider_mode: ModelProviderMode::CompanyDefault,
            base_url: String::new(),
            ..OmlxConfig::default()
        };
        company_empty.validate()?;

        let company_ssrf = OmlxConfig {
            provider_mode: ModelProviderMode::CompanyDefault,
            base_url: rfc1918_10,
            ..OmlxConfig::default()
        };
        assert!(company_ssrf.validate().is_err());

        // Debug & PublicOmlxConfigView MUST redact/strip api_key.
        let secret_cfg = OmlxConfig {
            provider_mode: ModelProviderMode::OpenAiCompatible,
            provider_name: "OpenRouter".into(),
            base_url: "https://api.example.com/v1".into(),
            model: "qwen/qwen3-32b".into(),
            api_key: Some("sk-test-ephemeral-secret-9999".into()),
            ..OmlxConfig::default()
        };
        let dbg = format!("{secret_cfg:?}");
        assert!(dbg.contains("[REDACTED]"));
        assert!(!dbg.contains("sk-test-ephemeral-secret-9999"));

        let public_view = secret_cfg.to_public_view();
        assert!(public_view.api_key_configured);
        assert!(public_view.follow_provider_defaults);
        let view_json = serde_json::to_string(&public_view)?;
        assert!(!view_json.contains("sk-test-ephemeral-secret-9999"));
        assert!(!view_json.contains("\"api_key\""));

        // OmlxConfigUpdate preserves key on same origin, clears key on origin/mode change,
        // and treats `{}` as a non-destructive patch.
        let noop_patch: OmlxConfigUpdate = serde_json::from_str("{}")?;
        let unchanged = noop_patch.apply_onto(&secret_cfg)?;
        assert_eq!(unchanged, secret_cfg);

        let preserve_update = OmlxConfigUpdate {
            provider_mode: Some(ModelProviderMode::OpenAiCompatible),
            provider_name: Some("OpenRouter".into()),
            base_url: Some("https://api.example.com/v1".into()),
            model: Some("qwen/qwen3-72b".into()),
            max_tokens: Some(Some(1024)),
            api_key: None,
            clear_api_key: false,
            ..OmlxConfigUpdate::default()
        };
        let preserved = preserve_update.apply_onto(&secret_cfg)?;
        assert_eq!(
            preserved.api_key.as_deref(),
            Some("sk-test-ephemeral-secret-9999")
        );
        assert_eq!(preserved.model, "qwen/qwen3-72b");
        assert_eq!(preserved.max_tokens, Some(1024));

        // Explicit JSON `null` clears max_tokens back to follow provider defaults.
        let clear_max: OmlxConfigUpdate = serde_json::from_str(r#"{"max_tokens": null}"#)?;
        let reset_defaults = clear_max.apply_onto(&preserved)?;
        assert_eq!(reset_defaults.max_tokens, None);
        assert!(reset_defaults.follow_provider_defaults());
        assert_eq!(
            reset_defaults.api_key.as_deref(),
            Some("sk-test-ephemeral-secret-9999")
        );

        // Changing base_url origin MUST automatically clear stored api_key to prevent exfiltration!
        let origin_changed = OmlxConfigUpdate {
            base_url: Some("https://other.example.org/v1".into()),
            ..OmlxConfigUpdate::default()
        };
        let exfil_blocked = origin_changed.apply_onto(&preserved)?;
        assert!(exfil_blocked.api_key.is_none());
        assert!(!exfil_blocked.api_key_configured());

        // Switching provider_mode without explicit key MUST also clear stored api_key.
        let mode_changed = OmlxConfigUpdate {
            provider_mode: Some(ModelProviderMode::LocalOmlx),
            base_url: Some("http://127.0.0.1:8000".into()),
            ..OmlxConfigUpdate::default()
        };
        let mode_cleared = mode_changed.apply_onto(&preserved)?;
        assert!(mode_cleared.api_key.is_none());

        let replace_update = OmlxConfigUpdate {
            api_key: Some("sk-test-ephemeral-secret-new".into()),
            ..preserve_update.clone()
        };
        let dbg_update = format!("{replace_update:?}");
        assert!(dbg_update.contains("[REDACTED]"));
        assert!(!dbg_update.contains("sk-test-ephemeral-secret-new"));
        let replaced = replace_update.apply_onto(&preserved)?;
        assert_eq!(
            replaced.api_key.as_deref(),
            Some("sk-test-ephemeral-secret-new")
        );

        let clear_update = OmlxConfigUpdate {
            api_key: None,
            clear_api_key: true,
            ..preserve_update
        };
        let cleared = clear_update.apply_onto(&replaced)?;
        assert!(cleared.api_key.is_none());
        assert!(!cleared.to_public_view().api_key_configured);

        Ok(())
    }

    #[test]
    fn personal_preferences_validation_and_defaults_work(
    ) -> std::result::Result<(), Box<dyn std::error::Error>> {
        let prefs = PersonalPreferences::default();
        assert!(prefs.is_default());
        assert!(!prefs.onboarding_completed);
        assert_eq!(prefs.default_currency, "CNY");
        assert_eq!(prefs.default_language, "");
        assert_eq!(prefs.landing_view, "today");
        assert!(!prefs.desktop_notifications);
        assert_eq!(prefs.briefing_hour_local, 9);
        prefs.validate()?;

        let custom = PersonalPreferences {
            onboarding_completed: true,
            default_currency: "USD".into(),
            default_language: "en".into(),
            landing_view: "tasks".into(),
            desktop_notifications: true,
            briefing_hour_local: 23,
        };
        assert!(!custom.is_default());
        custom.validate()?;

        assert!(PersonalPreferences {
            default_currency: "usd".into(),
            ..PersonalPreferences::default()
        }
        .validate()
        .is_err());
        assert!(PersonalPreferences {
            default_language: "fr".into(),
            ..PersonalPreferences::default()
        }
        .validate()
        .is_err());
        assert!(PersonalPreferences {
            landing_view: "admin_secret".into(),
            ..PersonalPreferences::default()
        }
        .validate()
        .is_err());
        assert!(PersonalPreferences {
            briefing_hour_local: 24,
            ..PersonalPreferences::default()
        }
        .validate()
        .is_err());

        Ok(())
    }

    #[test]
    fn reminder_due_snooze_and_recurring_completion_work(
    ) -> std::result::Result<(), Box<dyn std::error::Error>> {
        let mut desk = Desk::default();
        let t0 = DateTime::parse_from_rfc3339("2026-12-25T09:00:00Z")?.with_timezone(&Utc);

        let daily = desk.add_reminder(CreateReminderInput {
            title: "Morning OPC check".into(),
            notes: "Check overnight bills".into(),
            due_at: t0,
            recurrence: ReminderRecurrence::Daily,
            source_ref: None,
        })?;
        assert!(daily.is_due_at(t0));
        assert!(!daily.is_due_at(t0 - Duration::minutes(1)));
        assert_eq!(desk.due_reminders_unnotified(t0).len(), 1);

        // Mark notified -> no longer returned as unnotified for the same window.
        assert_eq!(desk.mark_reminders_notified(&[daily.id], t0), 1);
        assert!(desk.due_reminders_unnotified(t0).is_empty());

        // Snooze clears notified_at and defers due window.
        let snoozed_until = t0 + Duration::minutes(30);
        let snoozed = desk.update_reminder(
            daily.id,
            UpdateReminderInput {
                status: Some(ReminderStatus::Snoozed),
                snoozed_until: Some(snoozed_until),
                ..UpdateReminderInput::default()
            },
        )?;
        assert_eq!(snoozed.status, ReminderStatus::Snoozed);
        assert!(!snoozed.is_due_at(t0 + Duration::minutes(10)));
        assert!(snoozed.is_due_at(snoozed_until));
        assert_eq!(desk.due_reminders_unnotified(snoozed_until).len(), 1);

        // Completing Daily reminder advances due_at by +1 day and returns to Pending.
        let advanced = desk.update_reminder(
            daily.id,
            UpdateReminderInput {
                status: Some(ReminderStatus::Done),
                ..UpdateReminderInput::default()
            },
        )?;
        assert_eq!(advanced.status, ReminderStatus::Pending);
        assert_eq!(advanced.due_at, t0 + Duration::days(1));
        assert!(advanced.notified_at.is_none());

        // Completing Weekly reminder advances due_at by +7 days.
        let weekly = desk.add_reminder(CreateReminderInput {
            title: "Weekly invoice audit".into(),
            notes: String::new(),
            due_at: t0,
            recurrence: ReminderRecurrence::Weekly,
            source_ref: None,
        })?;
        let weekly_next = desk.update_reminder(
            weekly.id,
            UpdateReminderInput {
                status: Some(ReminderStatus::Done),
                ..UpdateReminderInput::default()
            },
        )?;
        assert_eq!(weekly_next.status, ReminderStatus::Pending);
        assert_eq!(weekly_next.due_at, t0 + Duration::days(7));

        // Completing Once reminder marks Done permanently.
        let once = desk.add_reminder(CreateReminderInput {
            title: "Send contract".into(),
            notes: String::new(),
            due_at: t0,
            recurrence: ReminderRecurrence::Once,
            source_ref: None,
        })?;
        let done = desk.update_reminder(
            once.id,
            UpdateReminderInput {
                status: Some(ReminderStatus::Done),
                ..UpdateReminderInput::default()
            },
        )?;
        assert_eq!(done.status, ReminderStatus::Done);
        assert!(!done.is_due_at(t0 + Duration::days(30)));

        Ok(())
    }

    #[test]
    fn proposed_action_calendar_and_channel_message_are_l2_and_validated(
    ) -> std::result::Result<(), Box<dyn std::error::Error>> {
        let t0 = DateTime::parse_from_rfc3339("2026-12-25T10:00:00Z")?.with_timezone(&Utc);
        let cal = ProposedActionKind::CreateCalendarEvent {
            title: "OPC Weekly Sync".into(),
            start_at: t0,
            end_at: t0 + Duration::hours(1),
            location: "Conference Room 301".into(),
            room: Some("panel-room-301".into()),
            description: "Review deliverables".into(),
        };
        assert_eq!(cal.risk_tier(), "L2");
        cal.validate()?;
        let cal_json = serde_json::to_value(&cal)?;
        assert_eq!(cal_json["kind"], "create_calendar_event");

        // Invalid time range rejected.
        let bad_cal = ProposedActionKind::CreateCalendarEvent {
            title: "Invalid Range".into(),
            start_at: t0,
            end_at: t0,
            location: String::new(),
            room: None,
            description: String::new(),
        };
        assert!(bad_cal.validate().is_err());

        // Control char in location rejected.
        let bad_loc = ProposedActionKind::CreateCalendarEvent {
            title: "Bad Loc".into(),
            start_at: t0,
            end_at: t0 + Duration::minutes(30),
            location: "Room\nInjected".into(),
            room: None,
            description: String::new(),
        };
        assert!(bad_loc.validate().is_err());

        let post = ProposedActionKind::PostChannelMessage {
            channel_id: "general".into(),
            content: "Sprint milestone shipped.".into(),
        };
        assert_eq!(post.risk_tier(), "L2");
        post.validate()?;
        let post_json = serde_json::to_value(&post)?;
        assert_eq!(post_json["kind"], "post_channel_message");

        // Empty content or >8000 chars rejected.
        assert!(ProposedActionKind::PostChannelMessage {
            channel_id: "general".into(),
            content: "   ".into(),
        }
        .validate()
        .is_err());
        assert!(ProposedActionKind::PostChannelMessage {
            channel_id: "general".into(),
            content: "x".repeat(8_001),
        }
        .validate()
        .is_err());

        Ok(())
    }
}

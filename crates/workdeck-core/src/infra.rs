//! In-App Server, Domain & Mail Server Infrastructure Management domain engine.
//!
//! Provides secret-redacted inventory for managed nodes (`WebProxy`, `MailServer`, `TurnRelay`,
//! `Database`, `Custom`), managed domains with pure-Rust MX/SPF/DKIM/DMARC/Web DNS auditing,
//! agent-driven DNS reconciliation, DKIM selector/key rotation, and enterprise mail server
//! transport configuration (`InternalOnly`, `ExternalSmtp`, `ManagedMox`).

use std::fmt;
use std::net::IpAddr;

use chrono::{DateTime, Utc};
use rand::RngCore;
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::error::WorkdeckError;
use crate::integrations::validate_llm_base_url;
use crate::mail::validate_email_address;

/// Allowlisted managed infrastructure services eligible for Cordon `L2HumanConsent` restarts.
pub const ALLOWED_MANAGED_SERVICES: &[&str] = &["caddy", "mox", "coturn", "workdeck"];

/// Default RFC 2606 demo domain managed in `--demo` mode.
pub const DEMO_MANAGED_DOMAIN: &str = "example.com";

/// Default RFC 5737 demo web/proxy host IPv4 address.
pub const DEMO_PRIMARY_HOST_IP: &str = "198.51.100.10";

/// Functional role of a managed Workdeck infrastructure server.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ServerRole {
    /// Edge HTTPS reverse proxy (e.g., Caddy / Workdeck API gateway).
    #[default]
    WebProxy,
    /// Enterprise SMTP/IMAP mail server (e.g., Mox or external relay).
    MailServer,
    /// WebRTC TURN/STUN media relay (e.g., coturn).
    TurnRelay,
    /// Persistent database / storage node.
    Database,
    /// Custom infrastructure service node.
    Custom,
}

/// Last observed reachability and health classification for a [`ManagedServer`].
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ServerHealthStatus {
    /// Health probe has not run yet.
    #[default]
    Unknown,
    /// Node responded within acceptable latency and error thresholds.
    Healthy,
    /// Node is reachable but reporting warnings or elevated latency.
    Degraded,
    /// Node could not be reached during the last probe.
    Unreachable,
}

/// Internal managed server record stored on the server side.
///
/// Implements a custom [`fmt::Debug`] that always redacts `agent_hook_secret`.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ManagedServer {
    /// Unique managed server identifier.
    pub id: String,
    /// Human-readable server display name.
    pub name: String,
    /// Functional infrastructure role.
    pub role: ServerRole,
    /// Hostname or IP address (use RFC 5737 / RFC 2606 placeholders in demos/tests).
    pub host: String,
    /// Primary service TCP/UDP port.
    pub port: u16,
    /// Optional HTTPS (or loopback HTTP) health probe endpoint URL.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub health_url: Option<String>,
    /// Optional HTTPS (or loopback HTTP) maintenance agent webhook URL.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub agent_hook_url: Option<String>,
    /// Optional bearer/HMAC secret for `agent_hook_url` (server-side only; redacted in `Debug`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub agent_hook_secret: Option<String>,
    /// Whether TLS is enabled on this server endpoint.
    #[serde(default)]
    pub tls_enabled: bool,
    /// Last recorded health status.
    #[serde(default)]
    pub status: ServerHealthStatus,
    /// UTC timestamp of the most recent health check or maintenance event.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_checked_at: Option<DateTime<Utc>>,
    /// Most recent health check round-trip latency in milliseconds.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_latency_ms: Option<u64>,
    /// Last health probe summary or maintenance message.
    #[serde(default)]
    pub last_message: String,
    /// Operator maintenance notes.
    #[serde(default)]
    pub notes: String,
    /// UTC creation timestamp.
    pub created_at: DateTime<Utc>,
}

impl ManagedServer {
    /// Projects this internal server record into a secret-free [`PublicManagedServerView`].
    pub fn to_public_view(&self) -> PublicManagedServerView {
        PublicManagedServerView::from(self)
    }
}

impl fmt::Debug for ManagedServer {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ManagedServer")
            .field("id", &self.id)
            .field("name", &self.name)
            .field("role", &self.role)
            .field("host", &self.host)
            .field("port", &self.port)
            .field("health_url", &self.health_url)
            .field("agent_hook_url", &self.agent_hook_url)
            .field(
                "agent_hook_secret",
                &self.agent_hook_secret.as_ref().map(|_| "[REDACTED]"),
            )
            .field("tls_enabled", &self.tls_enabled)
            .field("status", &self.status)
            .field("last_checked_at", &self.last_checked_at)
            .field("last_latency_ms", &self.last_latency_ms)
            .field("last_message", &self.last_message)
            .field("notes", &self.notes)
            .field("created_at", &self.created_at)
            .finish()
    }
}

/// API-safe projection of [`ManagedServer`] guaranteed never to expose `agent_hook_secret`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PublicManagedServerView {
    /// Unique managed server identifier.
    pub id: String,
    /// Human-readable display name.
    pub name: String,
    /// Functional server role.
    pub role: ServerRole,
    /// Hostname or IP address.
    pub host: String,
    /// Primary service port.
    pub port: u16,
    /// Optional health check URL.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub health_url: Option<String>,
    /// Optional maintenance agent hook URL.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub agent_hook_url: Option<String>,
    /// Whether a non-empty `agent_hook_secret` is configured on the server.
    pub has_agent_hook_secret: bool,
    /// Whether TLS is enabled.
    pub tls_enabled: bool,
    /// Last recorded health status.
    pub status: ServerHealthStatus,
    /// UTC timestamp of the most recent health check.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_checked_at: Option<DateTime<Utc>>,
    /// Last health check latency in milliseconds.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_latency_ms: Option<u64>,
    /// Last health or maintenance status message.
    pub last_message: String,
    /// Operator notes.
    pub notes: String,
    /// UTC creation timestamp.
    pub created_at: DateTime<Utc>,
}

impl From<&ManagedServer> for PublicManagedServerView {
    fn from(srv: &ManagedServer) -> Self {
        Self {
            id: srv.id.clone(),
            name: srv.name.clone(),
            role: srv.role,
            host: srv.host.clone(),
            port: srv.port,
            health_url: srv.health_url.clone(),
            agent_hook_url: srv.agent_hook_url.clone(),
            has_agent_hook_secret: srv
                .agent_hook_secret
                .as_deref()
                .is_some_and(|s| !s.trim().is_empty()),
            tls_enabled: srv.tls_enabled,
            status: srv.status,
            last_checked_at: srv.last_checked_at,
            last_latency_ms: srv.last_latency_ms,
            last_message: srv.last_message.clone(),
            notes: srv.notes.clone(),
            created_at: srv.created_at,
        }
    }
}

impl From<ManagedServer> for PublicManagedServerView {
    fn from(srv: ManagedServer) -> Self {
        Self::from(&srv)
    }
}

/// Request payload for registering or updating a [`ManagedServer`].
///
/// Implements a custom [`fmt::Debug`] redacting `agent_hook_secret`.
#[derive(Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct UpsertManagedServerInput {
    /// Existing server ID to update, or `None` to create a new server.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub id: Option<String>,
    /// Human-readable server display name.
    pub name: String,
    /// Functional server role.
    #[serde(default)]
    pub role: ServerRole,
    /// Hostname or IP address.
    pub host: String,
    /// Primary service port (must be `>= 1`).
    pub port: u16,
    /// Optional health check URL (`https://...` or loopback `http://...`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub health_url: Option<String>,
    /// Optional maintenance agent webhook URL (`https://...` or loopback `http://...`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub agent_hook_url: Option<String>,
    /// Optional maintenance agent webhook secret (preserves existing secret when `None` on update).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub agent_hook_secret: Option<String>,
    /// Whether TLS is enabled.
    #[serde(default)]
    pub tls_enabled: bool,
    /// Operator maintenance notes.
    #[serde(default)]
    pub notes: String,
}

impl fmt::Debug for UpsertManagedServerInput {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("UpsertManagedServerInput")
            .field("id", &self.id)
            .field("name", &self.name)
            .field("role", &self.role)
            .field("host", &self.host)
            .field("port", &self.port)
            .field("health_url", &self.health_url)
            .field("agent_hook_url", &self.agent_hook_url)
            .field(
                "agent_hook_secret",
                &self.agent_hook_secret.as_ref().map(|_| "[REDACTED]"),
            )
            .field("tls_enabled", &self.tls_enabled)
            .field("notes", &self.notes)
            .finish()
    }
}

/// DNS provider integration mode for a [`ManagedDomain`].
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DnsProviderKind {
    /// Manual DNS management with copyable zone recommendations.
    #[default]
    Manual,
    /// Cloudflare DNS API integration.
    Cloudflare,
    /// Alibaba Cloud DNS API integration.
    AliyunDns,
    /// Generic HTTPS DNS webhook API integration.
    WebhookApi,
}

/// Supported DNS resource record types audited and reconciled by Workdeck.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "UPPERCASE")]
pub enum DnsRecordType {
    /// IPv4 address record (`A`).
    A,
    /// IPv6 address record (`AAAA`).
    Aaaa,
    /// Canonical name alias (`CNAME`).
    Cname,
    /// Mail exchanger record (`MX`).
    Mx,
    /// Arbitrary text record (`TXT`, e.g., SPF, DKIM, DMARC).
    Txt,
}

/// Specification for a single DNS record inside a [`ManagedDomain`] zone.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DnsRecordSpec {
    /// Unique record specification identifier.
    pub id: String,
    /// DNS record type (`A`, `AAAA`, `CNAME`, `MX`, `TXT`).
    pub record_type: DnsRecordType,
    /// Relative record name (e.g., `"@"`, `"workdeck"`, `"mail"`, `"_dmarc"`, `"workdeck1._domainkey"`).
    pub name: String,
    /// Record rdata value (IP address, target host, or TXT payload).
    pub value: String,
    /// Record TTL in seconds.
    pub ttl: u32,
    /// Optional preference/priority for `MX` records.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub priority: Option<u16>,
    /// Whether this record was created or reconciled by the Workdeck maintenance agent.
    #[serde(default)]
    pub managed_by_agent: bool,
    /// Whether this record has been verified as present/active.
    #[serde(default)]
    pub verified: bool,
}

/// Structured audit report evaluating Web, MX, SPF, DKIM, and DMARC readiness for a domain.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DomainDnsAudit {
    /// Audited lowercase domain name.
    pub domain: String,
    /// UTC timestamp when the audit ran.
    pub audited_at: DateTime<Utc>,
    /// Composite readiness score from `0` to `100` (20 points per passing pillar).
    pub health_score: u8,
    /// Whether a valid `MX` record exists (or mail is disabled).
    pub mx_ok: bool,
    /// Whether a valid `v=spf1` `TXT` record exists (or mail is disabled).
    pub spf_ok: bool,
    /// Whether a valid `v=DKIM1` `TXT` record matches the active selector (or mail is disabled).
    pub dkim_ok: bool,
    /// Whether a valid `v=DMARC1` `TXT` record exists at `_dmarc` (or mail is disabled).
    pub dmarc_ok: bool,
    /// Whether required web/mail host `A`/`AAAA`/`CNAME` records exist.
    pub web_ok: bool,
    /// Exact missing recommended DNS records required to achieve a 100/100 score.
    #[serde(default)]
    pub missing_records: Vec<DnsRecordSpec>,
    /// Human-readable remediation recommendations.
    #[serde(default)]
    pub recommendations: Vec<String>,
}

/// Internal managed domain zone record stored on the server side.
///
/// Implements a custom [`fmt::Debug`] that always redacts `api_token`.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ManagedDomain {
    /// Unique managed domain identifier.
    pub id: String,
    /// Canonical lowercase domain name (e.g., `"example.com"`).
    pub domain: String,
    /// Configured DNS provider type.
    #[serde(default)]
    pub dns_provider: DnsProviderKind,
    /// Optional DNS API base endpoint URL (for custom/webhook providers).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub api_endpoint: Option<String>,
    /// Optional provider zone identifier.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub zone_id: Option<String>,
    /// Optional DNS provider API token (server-side only; redacted in `Debug`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub api_token: Option<String>,
    /// Primary edge server IPv4 or IPv6 address (RFC 5737 in demos).
    pub primary_host_ip: String,
    /// Whether automated ACME TLS provisioning is enabled.
    #[serde(default = "default_true")]
    pub auto_tls: bool,
    /// Whether enterprise mail DNS records (MX/SPF/DKIM/DMARC) are managed for this domain.
    #[serde(default = "default_true")]
    pub mail_enabled: bool,
    /// Active DKIM selector label (e.g., `"workdeck1"`).
    pub dkim_selector: String,
    /// Base64-encoded public key material advertised in the DKIM TXT record.
    pub dkim_public_key_b64: String,
    /// UTC timestamp of the most recent DKIM selector/key rotation.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub dkim_rotated_at: Option<DateTime<Utc>>,
    /// Configured DNS records tracked for this domain.
    #[serde(default)]
    pub records: Vec<DnsRecordSpec>,
    /// Most recent [`DomainDnsAudit`] snapshot.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_audit: Option<DomainDnsAudit>,
    /// UTC creation timestamp.
    pub created_at: DateTime<Utc>,
}

fn default_true() -> bool {
    true
}

impl ManagedDomain {
    /// Projects this internal domain record into a secret-free [`PublicManagedDomainView`].
    pub fn to_public_view(&self) -> PublicManagedDomainView {
        PublicManagedDomainView::from(self)
    }
}

impl fmt::Debug for ManagedDomain {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ManagedDomain")
            .field("id", &self.id)
            .field("domain", &self.domain)
            .field("dns_provider", &self.dns_provider)
            .field("api_endpoint", &self.api_endpoint)
            .field("zone_id", &self.zone_id)
            .field("api_token", &self.api_token.as_ref().map(|_| "[REDACTED]"))
            .field("primary_host_ip", &self.primary_host_ip)
            .field("auto_tls", &self.auto_tls)
            .field("mail_enabled", &self.mail_enabled)
            .field("dkim_selector", &self.dkim_selector)
            .field("dkim_public_key_b64", &self.dkim_public_key_b64)
            .field("dkim_rotated_at", &self.dkim_rotated_at)
            .field("records", &self.records)
            .field("last_audit", &self.last_audit)
            .field("created_at", &self.created_at)
            .finish()
    }
}

/// API-safe projection of [`ManagedDomain`] guaranteed never to expose `api_token`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PublicManagedDomainView {
    /// Unique managed domain identifier.
    pub id: String,
    /// Canonical lowercase domain name.
    pub domain: String,
    /// Configured DNS provider type.
    pub dns_provider: DnsProviderKind,
    /// Optional DNS API base endpoint URL.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub api_endpoint: Option<String>,
    /// Optional provider zone identifier.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub zone_id: Option<String>,
    /// Whether a non-empty DNS provider `api_token` is configured on the server.
    pub has_api_token: bool,
    /// Primary edge server IP address.
    pub primary_host_ip: String,
    /// Whether automated ACME TLS is enabled.
    pub auto_tls: bool,
    /// Whether enterprise mail DNS records are managed.
    pub mail_enabled: bool,
    /// Active DKIM selector label.
    pub dkim_selector: String,
    /// Active Base64-encoded DKIM public key.
    pub dkim_public_key_b64: String,
    /// UTC timestamp of last DKIM rotation.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub dkim_rotated_at: Option<DateTime<Utc>>,
    /// Configured DNS records tracked for this domain.
    pub records: Vec<DnsRecordSpec>,
    /// Most recent [`DomainDnsAudit`] snapshot.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_audit: Option<DomainDnsAudit>,
    /// UTC creation timestamp.
    pub created_at: DateTime<Utc>,
}

impl From<&ManagedDomain> for PublicManagedDomainView {
    fn from(dom: &ManagedDomain) -> Self {
        Self {
            id: dom.id.clone(),
            domain: dom.domain.clone(),
            dns_provider: dom.dns_provider,
            api_endpoint: dom.api_endpoint.clone(),
            zone_id: dom.zone_id.clone(),
            has_api_token: dom
                .api_token
                .as_deref()
                .is_some_and(|t| !t.trim().is_empty()),
            primary_host_ip: dom.primary_host_ip.clone(),
            auto_tls: dom.auto_tls,
            mail_enabled: dom.mail_enabled,
            dkim_selector: dom.dkim_selector.clone(),
            dkim_public_key_b64: dom.dkim_public_key_b64.clone(),
            dkim_rotated_at: dom.dkim_rotated_at,
            records: dom.records.clone(),
            last_audit: dom.last_audit.clone(),
            created_at: dom.created_at,
        }
    }
}

impl From<ManagedDomain> for PublicManagedDomainView {
    fn from(dom: ManagedDomain) -> Self {
        Self::from(&dom)
    }
}

/// Request payload for registering or updating a [`ManagedDomain`].
///
/// Implements a custom [`fmt::Debug`] redacting `api_token`.
#[derive(Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct UpsertManagedDomainInput {
    /// Existing domain ID to update, or `None` to create a new managed domain.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub id: Option<String>,
    /// Domain name (validated and normalized to lowercase).
    pub domain: String,
    /// Configured DNS provider type.
    #[serde(default)]
    pub dns_provider: DnsProviderKind,
    /// Optional DNS provider API endpoint.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub api_endpoint: Option<String>,
    /// Optional DNS provider zone ID.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub zone_id: Option<String>,
    /// Optional DNS provider API token (preserves existing token when `None` on update).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub api_token: Option<String>,
    /// Primary edge IP address (defaults to `198.51.100.10` if empty).
    #[serde(default)]
    pub primary_host_ip: String,
    /// Whether automated ACME TLS is enabled.
    #[serde(default = "default_true")]
    pub auto_tls: bool,
    /// Whether mail DNS records are managed for this domain.
    #[serde(default = "default_true")]
    pub mail_enabled: bool,
    /// Optional explicit DKIM selector (defaults to `"workdeck1"` on creation).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub dkim_selector: Option<String>,
    /// Optional initial DNS record list (preserves existing records on update when `None`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub records: Option<Vec<DnsRecordSpec>>,
}

impl fmt::Debug for UpsertManagedDomainInput {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("UpsertManagedDomainInput")
            .field("id", &self.id)
            .field("domain", &self.domain)
            .field("dns_provider", &self.dns_provider)
            .field("api_endpoint", &self.api_endpoint)
            .field("zone_id", &self.zone_id)
            .field("api_token", &self.api_token.as_ref().map(|_| "[REDACTED]"))
            .field("primary_host_ip", &self.primary_host_ip)
            .field("auto_tls", &self.auto_tls)
            .field("mail_enabled", &self.mail_enabled)
            .field("dkim_selector", &self.dkim_selector)
            .field("records", &self.records)
            .finish()
    }
}

/// Enterprise mail server operating mode.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MailServerMode {
    /// Internal workspace webmail only; no external SMTP relay dispatch.
    #[default]
    InternalOnly,
    /// Relay outbound mail through an external enterprise SMTP server.
    ExternalSmtp,
    /// Co-managed self-hosted Mox enterprise mail server.
    ManagedMox,
}

/// Transport-layer encryption mode for outbound SMTP connections.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SmtpTlsMode {
    /// Explicit STARTTLS upgrade on submission port (e.g., 587).
    #[default]
    StartTls,
    /// Implicit TLS/SMTPS wrapper from byte 0 (e.g., 465).
    ImplicitTls,
    /// Unencrypted loopback-only SMTP (`127.0.0.1`, `localhost`, or `::1`) for local relays.
    PlainLoopback,
}

/// Server-side enterprise mail server configuration (SMTP/IMAP transport + health counters).
///
/// Implements a custom [`fmt::Debug`] that always redacts `smtp_password`.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MailServerConfig {
    /// Mail server operating mode.
    #[serde(default)]
    pub mode: MailServerMode,
    /// Primary mail domain (e.g., `"example.com"`).
    #[serde(default = "default_primary_domain")]
    pub primary_domain: String,
    /// Default system sender email address (e.g., `"noreply@example.com"`).
    #[serde(default = "default_from_address")]
    pub from_address: String,
    /// Default system sender display name.
    #[serde(default = "default_from_name")]
    pub from_name: String,
    /// Outbound SMTP server hostname.
    #[serde(default = "default_smtp_host")]
    pub smtp_host: String,
    /// Outbound SMTP port (typically 587 or 465).
    #[serde(default = "default_smtp_port")]
    pub smtp_port: u16,
    /// Outbound SMTP TLS security mode.
    #[serde(default)]
    pub smtp_tls: SmtpTlsMode,
    /// SMTP authentication username.
    #[serde(default)]
    pub smtp_username: String,
    /// Optional SMTP authentication password (server-side only; redacted in `Debug`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub smtp_password: Option<String>,
    /// Inbound IMAP server hostname.
    #[serde(default = "default_imap_host")]
    pub imap_host: String,
    /// Inbound IMAP port (typically 993).
    #[serde(default = "default_imap_port")]
    pub imap_port: u16,
    /// Whether TLS is enabled on IMAP connections.
    #[serde(default = "default_true")]
    pub imap_tls: bool,
    /// Cumulative successful outbound mail deliveries.
    #[serde(default)]
    pub sent_count: u64,
    /// Cumulative failed outbound mail delivery attempts.
    #[serde(default)]
    pub failed_count: u64,
    /// UTC timestamp of the most recent SMTP connectivity test.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_tested_at: Option<DateTime<Utc>>,
    /// Most recent SMTP delivery or test error summary, if any.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_error: Option<String>,
}

fn default_primary_domain() -> String {
    DEMO_MANAGED_DOMAIN.to_string()
}

fn default_from_address() -> String {
    "noreply@example.com".to_string()
}

fn default_from_name() -> String {
    "Workdeck Mail".to_string()
}

fn default_smtp_host() -> String {
    "mail.example.com".to_string()
}

fn default_smtp_port() -> u16 {
    587
}

fn default_imap_host() -> String {
    "mail.example.com".to_string()
}

fn default_imap_port() -> u16 {
    993
}

impl Default for MailServerConfig {
    fn default() -> Self {
        Self {
            mode: MailServerMode::InternalOnly,
            primary_domain: default_primary_domain(),
            from_address: default_from_address(),
            from_name: default_from_name(),
            smtp_host: default_smtp_host(),
            smtp_port: default_smtp_port(),
            smtp_tls: SmtpTlsMode::StartTls,
            smtp_username: String::new(),
            smtp_password: None,
            imap_host: default_imap_host(),
            imap_port: default_imap_port(),
            imap_tls: true,
            sent_count: 0,
            failed_count: 0,
            last_tested_at: None,
            last_error: None,
        }
    }
}

impl MailServerConfig {
    /// Projects this internal mail server config into a secret-free [`PublicMailServerConfigView`].
    pub fn to_public_view(&self) -> PublicMailServerConfigView {
        PublicMailServerConfigView::from(self)
    }
}

impl fmt::Debug for MailServerConfig {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("MailServerConfig")
            .field("mode", &self.mode)
            .field("primary_domain", &self.primary_domain)
            .field("from_address", &self.from_address)
            .field("from_name", &self.from_name)
            .field("smtp_host", &self.smtp_host)
            .field("smtp_port", &self.smtp_port)
            .field("smtp_tls", &self.smtp_tls)
            .field("smtp_username", &self.smtp_username)
            .field(
                "smtp_password",
                &self.smtp_password.as_ref().map(|_| "[REDACTED]"),
            )
            .field("imap_host", &self.imap_host)
            .field("imap_port", &self.imap_port)
            .field("imap_tls", &self.imap_tls)
            .field("sent_count", &self.sent_count)
            .field("failed_count", &self.failed_count)
            .field("last_tested_at", &self.last_tested_at)
            .field("last_error", &self.last_error)
            .finish()
    }
}

/// API-safe projection of [`MailServerConfig`] guaranteed never to expose `smtp_password`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PublicMailServerConfigView {
    /// Mail server operating mode.
    pub mode: MailServerMode,
    /// Primary mail domain.
    pub primary_domain: String,
    /// Default sender email address.
    pub from_address: String,
    /// Default sender display name.
    pub from_name: String,
    /// Outbound SMTP server hostname.
    pub smtp_host: String,
    /// Outbound SMTP port.
    pub smtp_port: u16,
    /// Outbound SMTP TLS mode.
    pub smtp_tls: SmtpTlsMode,
    /// SMTP authentication username.
    pub smtp_username: String,
    /// Whether a non-empty `smtp_password` is configured on the server.
    pub has_smtp_password: bool,
    /// Inbound IMAP server hostname.
    pub imap_host: String,
    /// Inbound IMAP port.
    pub imap_port: u16,
    /// Whether TLS is enabled on IMAP connections.
    pub imap_tls: bool,
    /// Cumulative successful outbound mail deliveries.
    pub sent_count: u64,
    /// Cumulative failed outbound mail deliveries.
    pub failed_count: u64,
    /// UTC timestamp of the last SMTP test.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_tested_at: Option<DateTime<Utc>>,
    /// Most recent delivery or connectivity error summary.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_error: Option<String>,
}

impl From<&MailServerConfig> for PublicMailServerConfigView {
    fn from(cfg: &MailServerConfig) -> Self {
        Self {
            mode: cfg.mode,
            primary_domain: cfg.primary_domain.clone(),
            from_address: cfg.from_address.clone(),
            from_name: cfg.from_name.clone(),
            smtp_host: cfg.smtp_host.clone(),
            smtp_port: cfg.smtp_port,
            smtp_tls: cfg.smtp_tls,
            smtp_username: cfg.smtp_username.clone(),
            has_smtp_password: cfg
                .smtp_password
                .as_deref()
                .is_some_and(|p| !p.trim().is_empty()),
            imap_host: cfg.imap_host.clone(),
            imap_port: cfg.imap_port,
            imap_tls: cfg.imap_tls,
            sent_count: cfg.sent_count,
            failed_count: cfg.failed_count,
            last_tested_at: cfg.last_tested_at,
            last_error: cfg.last_error.clone(),
        }
    }
}

impl From<MailServerConfig> for PublicMailServerConfigView {
    fn from(cfg: MailServerConfig) -> Self {
        Self::from(&cfg)
    }
}

/// Validates and normalizes an internet domain name (RFC 1035 / RFC 1123 hostname rules).
pub fn validate_domain_name(raw: &str) -> Result<String, WorkdeckError> {
    if raw.contains('\r') || raw.contains('\n') || raw.contains('\0') {
        return Err(WorkdeckError::InvalidInput(
            "domain name must not contain control characters".into(),
        ));
    }
    let normalized = raw.trim().trim_end_matches('.').to_ascii_lowercase();
    if normalized.is_empty() || normalized.len() > 253 {
        return Err(WorkdeckError::InvalidInput(
            "domain name must be between 1 and 253 characters".into(),
        ));
    }
    if normalized.contains('@')
        || normalized.contains('/')
        || normalized.contains(':')
        || normalized.chars().any(char::is_whitespace)
    {
        return Err(WorkdeckError::InvalidInput(format!(
            "domain name '{normalized}' contains invalid characters"
        )));
    }
    let labels: Vec<&str> = normalized.split('.').collect();
    if labels.len() < 2 {
        return Err(WorkdeckError::InvalidInput(format!(
            "domain name '{normalized}' must include at least two dot-separated labels"
        )));
    }
    for label in &labels {
        if label.is_empty()
            || label.len() > 63
            || label.starts_with('-')
            || label.ends_with('-')
            || !label
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'-')
        {
            return Err(WorkdeckError::InvalidInput(format!(
                "domain name '{normalized}' contains invalid label '{label}'"
            )));
        }
    }
    let tld = labels.last().copied().unwrap_or_default();
    let valid_tld = (tld.len() >= 2 && tld.bytes().all(|b| b.is_ascii_alphabetic()))
        || (tld.starts_with("xn--") && tld.len() >= 6);
    if !valid_tld {
        return Err(WorkdeckError::InvalidInput(format!(
            "domain name '{normalized}' has an invalid top-level domain '{tld}'"
        )));
    }
    Ok(normalized)
}

/// Validates a [`MailServerConfig`] before storing it in workspace state.
pub fn validate_mail_server_config(config: &MailServerConfig) -> Result<(), WorkdeckError> {
    if !config.primary_domain.trim().is_empty() {
        let _ = validate_domain_name(&config.primary_domain)?;
    } else if config.mode != MailServerMode::InternalOnly {
        return Err(WorkdeckError::InvalidInput(
            "mail server primary_domain is required when external SMTP or ManagedMox is enabled"
                .into(),
        ));
    }

    let _ = validate_email_address(&config.from_address)?;
    if config.from_name.contains('\r') || config.from_name.contains('\n') {
        return Err(WorkdeckError::InvalidInput(
            "mail server from_name must not contain CR/LF characters".into(),
        ));
    }

    if config.mode != MailServerMode::InternalOnly {
        let host = config.smtp_host.trim().to_ascii_lowercase();
        if host.is_empty() {
            return Err(WorkdeckError::InvalidInput(
                "smtp_host must not be empty when external SMTP or ManagedMox is enabled".into(),
            ));
        }
        if config.smtp_port == 0 {
            return Err(WorkdeckError::InvalidInput(
                "smtp_port must be greater than 0".into(),
            ));
        }
        if config.smtp_tls == SmtpTlsMode::PlainLoopback
            && !matches!(host.as_str(), "127.0.0.1" | "localhost" | "::1")
        {
            return Err(WorkdeckError::InvalidInput(
                "PlainLoopback SMTP mode is only permitted for loopback hosts (127.0.0.1, localhost, ::1)"
                    .into(),
            ));
        }
    }
    Ok(())
}

/// Generates a fresh 32-byte random DKIM public key encoded in standard RFC 4648 Base64.
pub fn generate_dkim_public_key_b64() -> String {
    let mut key_bytes = [0u8; 32];
    rand::rngs::OsRng.fill_bytes(&mut key_bytes);
    encode_base64_standard(&key_bytes)
}

fn encode_base64_standard(input: &[u8]) -> String {
    const TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(input.len().div_ceil(3) * 4);
    for chunk in input.chunks(3) {
        let b0 = u32::from(chunk[0]);
        let b1 = if chunk.len() > 1 {
            u32::from(chunk[1])
        } else {
            0
        };
        let b2 = if chunk.len() > 2 {
            u32::from(chunk[2])
        } else {
            0
        };
        let triple = (b0 << 16) | (b1 << 8) | b2;
        out.push(TABLE[((triple >> 18) & 0x3f) as usize] as char);
        out.push(TABLE[((triple >> 12) & 0x3f) as usize] as char);
        if chunk.len() > 1 {
            out.push(TABLE[((triple >> 6) & 0x3f) as usize] as char);
        } else {
            out.push('=');
        }
        if chunk.len() > 2 {
            out.push(TABLE[(triple & 0x3f) as usize] as char);
        } else {
            out.push('=');
        }
    }
    out
}

/// Generates the full recommended Workdeck web & enterprise mail DNS record set for `domain`:
/// - `A`/`AAAA` for `@`, `workdeck`, and `mail` pointing to `primary_host_ip`
/// - `MX 10 mail.<domain>` at `@`
/// - `TXT` SPF (`v=spf1 mx a ~all`) at `@`
/// - `TXT` DKIM (`v=DKIM1; k=ed25519; p=<dkim_pubkey_b64>`) at `<dkim_selector>._domainkey`
/// - `TXT` DMARC (`v=DMARC1; p=quarantine; rua=mailto:postmaster@<domain>; adkim=s; aspf=s`) at `_dmarc`
pub fn generate_recommended_dns_records(
    domain: &str,
    primary_host_ip: &str,
    dkim_selector: &str,
    dkim_pubkey_b64: &str,
) -> Vec<DnsRecordSpec> {
    let clean_domain = domain.trim().trim_end_matches('.').to_ascii_lowercase();
    let host_ip = if primary_host_ip.trim().is_empty() {
        DEMO_PRIMARY_HOST_IP
    } else {
        primary_host_ip.trim()
    };
    let selector = if dkim_selector.trim().is_empty() {
        "workdeck1"
    } else {
        dkim_selector.trim()
    };
    let addr_type = match host_ip.parse::<IpAddr>() {
        Ok(IpAddr::V6(_)) => DnsRecordType::Aaaa,
        _ => DnsRecordType::A,
    };

    vec![
        DnsRecordSpec {
            id: format!("dns-root-{}", Uuid::new_v4().simple()),
            record_type: addr_type,
            name: "@".into(),
            value: host_ip.to_string(),
            ttl: 300,
            priority: None,
            managed_by_agent: false,
            verified: false,
        },
        DnsRecordSpec {
            id: format!("dns-web-{}", Uuid::new_v4().simple()),
            record_type: addr_type,
            name: "workdeck".into(),
            value: host_ip.to_string(),
            ttl: 300,
            priority: None,
            managed_by_agent: false,
            verified: false,
        },
        DnsRecordSpec {
            id: format!("dns-mail-{}", Uuid::new_v4().simple()),
            record_type: addr_type,
            name: "mail".into(),
            value: host_ip.to_string(),
            ttl: 300,
            priority: None,
            managed_by_agent: false,
            verified: false,
        },
        DnsRecordSpec {
            id: format!("dns-mx-{}", Uuid::new_v4().simple()),
            record_type: DnsRecordType::Mx,
            name: "@".into(),
            value: format!("mail.{clean_domain}"),
            ttl: 300,
            priority: Some(10),
            managed_by_agent: false,
            verified: false,
        },
        DnsRecordSpec {
            id: format!("dns-spf-{}", Uuid::new_v4().simple()),
            record_type: DnsRecordType::Txt,
            name: "@".into(),
            value: "v=spf1 mx a ~all".into(),
            ttl: 300,
            priority: None,
            managed_by_agent: false,
            verified: false,
        },
        DnsRecordSpec {
            id: format!("dns-dkim-{}", Uuid::new_v4().simple()),
            record_type: DnsRecordType::Txt,
            name: format!("{selector}._domainkey"),
            value: format!("v=DKIM1; k=ed25519; p={dkim_pubkey_b64}"),
            ttl: 300,
            priority: None,
            managed_by_agent: false,
            verified: false,
        },
        DnsRecordSpec {
            id: format!("dns-dmarc-{}", Uuid::new_v4().simple()),
            record_type: DnsRecordType::Txt,
            name: "_dmarc".into(),
            value: format!(
                "v=DMARC1; p=quarantine; rua=mailto:postmaster@{clean_domain}; adkim=s; aspf=s"
            ),
            ttl: 300,
            priority: None,
            managed_by_agent: false,
            verified: false,
        },
    ]
}

fn normalize_record_name(raw_name: &str, domain: &str) -> String {
    let trimmed = raw_name.trim().trim_end_matches('.').to_ascii_lowercase();
    let dom = domain.trim().trim_end_matches('.').to_ascii_lowercase();
    if trimmed.is_empty() || trimmed == "@" || trimmed == dom {
        return "@".to_string();
    }
    let suffix = format!(".{dom}");
    if let Some(rel) = trimmed.strip_suffix(&suffix) {
        if rel.is_empty() {
            "@".to_string()
        } else {
            rel.to_string()
        }
    } else {
        trimmed
    }
}

fn has_host_address(records: &[DnsRecordSpec], domain: &str, target: &str) -> bool {
    records.iter().any(|r| {
        matches!(
            r.record_type,
            DnsRecordType::A | DnsRecordType::Aaaa | DnsRecordType::Cname
        ) && normalize_record_name(&r.name, domain) == target
            && !r.value.trim().is_empty()
    })
}

/// Audits a [`ManagedDomain`]'s DNS records across 5 pillars (Web, MX, SPF, DKIM, DMARC),
/// returning a `0..=100` readiness score, exact missing recommended records, and remediation steps.
pub fn audit_domain_records(domain: &ManagedDomain) -> DomainDnsAudit {
    let dom = domain.domain.to_ascii_lowercase();
    let root_ok = has_host_address(&domain.records, &dom, "@");
    let web_sub_ok = has_host_address(&domain.records, &dom, "workdeck");
    let mail_sub_ok = !domain.mail_enabled || has_host_address(&domain.records, &dom, "mail");
    let web_ok = root_ok && web_sub_ok && mail_sub_ok;

    let mx_ok = if !domain.mail_enabled {
        true
    } else {
        domain.records.iter().any(|r| {
            r.record_type == DnsRecordType::Mx
                && normalize_record_name(&r.name, &dom) == "@"
                && !r.value.trim().is_empty()
        })
    };

    let spf_ok = if !domain.mail_enabled {
        true
    } else {
        domain.records.iter().any(|r| {
            r.record_type == DnsRecordType::Txt
                && normalize_record_name(&r.name, &dom) == "@"
                && r.value.trim().to_ascii_lowercase().starts_with("v=spf1")
        })
    };

    let dkim_target = format!("{}._domainkey", domain.dkim_selector.to_ascii_lowercase());
    let dkim_ok = if !domain.mail_enabled {
        true
    } else {
        domain.records.iter().any(|r| {
            let val_lower = r.value.to_ascii_lowercase();
            r.record_type == DnsRecordType::Txt
                && normalize_record_name(&r.name, &dom) == dkim_target
                && val_lower.contains("v=dkim1")
                && val_lower.contains("p=")
        })
    };

    let dmarc_ok = if !domain.mail_enabled {
        true
    } else {
        domain.records.iter().any(|r| {
            r.record_type == DnsRecordType::Txt
                && normalize_record_name(&r.name, &dom) == "_dmarc"
                && r.value.trim().to_ascii_lowercase().starts_with("v=dmarc1")
        })
    };

    let mut score = 0u8;
    if web_ok {
        score += 20;
    }
    if mx_ok {
        score += 20;
    }
    if spf_ok {
        score += 20;
    }
    if dkim_ok {
        score += 20;
    }
    if dmarc_ok {
        score += 20;
    }

    let recommended = generate_recommended_dns_records(
        &dom,
        &domain.primary_host_ip,
        &domain.dkim_selector,
        &domain.dkim_public_key_b64,
    );

    let mut missing_records = Vec::new();
    for rec in recommended {
        let rel = normalize_record_name(&rec.name, &dom);
        let is_mail_only = rec.record_type == DnsRecordType::Mx
            || rel == "mail"
            || rel == "_dmarc"
            || rel.ends_with("._domainkey")
            || (rec.record_type == DnsRecordType::Txt && rel == "@");
        if is_mail_only && !domain.mail_enabled {
            continue;
        }

        let satisfied = match (rec.record_type, rel.as_str()) {
            (DnsRecordType::A | DnsRecordType::Aaaa, target) => {
                has_host_address(&domain.records, &dom, target)
            }
            (DnsRecordType::Mx, "@") => mx_ok,
            (DnsRecordType::Txt, "@") => spf_ok,
            (DnsRecordType::Txt, "_dmarc") => dmarc_ok,
            (DnsRecordType::Txt, target) if target == dkim_target => dkim_ok,
            _ => domain.records.iter().any(|existing| {
                existing.record_type == rec.record_type
                    && normalize_record_name(&existing.name, &dom) == rel
            }),
        };

        if !satisfied {
            missing_records.push(rec);
        }
    }

    let mut recommendations = Vec::new();
    if !web_ok {
        recommendations.push(format!(
            "Add missing host A/AAAA records (@, workdeck.{dom}, mail.{dom}) pointing to {} via infra.domain.apply_dns.",
            domain.primary_host_ip
        ));
    }
    if !mx_ok {
        recommendations.push(format!(
            "Add MX record (@ -> mail.{dom}, priority 10) so inbound enterprise mail can route."
        ));
    }
    if !spf_ok {
        recommendations.push(format!(
            "Publish SPF TXT record on {dom} (`v=spf1 mx a ~all`) to authorize outbound mail servers."
        ));
    }
    if !dkim_ok {
        recommendations.push(format!(
            "Publish DKIM TXT record at {}.{}. ({}) to cryptographically sign outbound messages.",
            domain.dkim_selector, "_domainkey", dom
        ));
    }
    if !dmarc_ok {
        recommendations.push(format!(
            "Publish DMARC TXT record at _dmarc.{dom} (`v=DMARC1; p=quarantine; ...`) via infra.domain.apply_dns or SOP infra-domain-mail-setup."
        ));
    }
    if recommendations.is_empty() {
        recommendations.push(format!(
            "All Web, MX, SPF, DKIM, and DMARC records for {dom} passed verification (100/100)."
        ));
    }

    DomainDnsAudit {
        domain: dom,
        audited_at: Utc::now(),
        health_score: score,
        mx_ok,
        spf_ok,
        dkim_ok,
        dmarc_ok,
        web_ok,
        missing_records,
        recommendations,
    }
}

/// Reconciles missing recommended DNS records on `domain`, marking newly staged/updated
/// records with `managed_by_agent = true` and `verified = true`, refreshes `domain.last_audit`,
/// and returns the list of applied records.
pub fn reconcile_domain_dns(domain: &mut ManagedDomain) -> Vec<DnsRecordSpec> {
    let before = audit_domain_records(domain);
    let dom = domain.domain.to_ascii_lowercase();
    let mut applied = Vec::new();

    for mut missing in before.missing_records {
        missing.managed_by_agent = true;
        missing.verified = true;
        let target_name = normalize_record_name(&missing.name, &dom);

        if let Some(existing) = domain.records.iter_mut().find(|r| {
            r.record_type == missing.record_type
                && normalize_record_name(&r.name, &dom) == target_name
        }) {
            existing.value = missing.value.clone();
            existing.ttl = missing.ttl;
            existing.priority = missing.priority;
            existing.managed_by_agent = true;
            existing.verified = true;
            applied.push(existing.clone());
        } else {
            domain.records.push(missing.clone());
            applied.push(missing);
        }
    }

    domain.last_audit = Some(audit_domain_records(domain));
    applied
}

fn next_dkim_selector(current: &str) -> String {
    let trimmed = current.trim();
    if trimmed.is_empty() {
        return "workdeck1".to_string();
    }
    let split_idx = trimmed
        .rfind(|c: char| !c.is_ascii_digit())
        .map(|i| i + 1)
        .unwrap_or(0);
    let (prefix, digits) = trimmed.split_at(split_idx);
    if !digits.is_empty() {
        if let Ok(num) = digits.parse::<u32>() {
            let next_num = num.saturating_add(1);
            let base = if prefix.is_empty() {
                "workdeck"
            } else {
                prefix
            };
            return format!("{base}{next_num}");
        }
    }
    format!("{trimmed}2")
}

/// Rotates `domain.dkim_selector` (e.g. `workdeck1` -> `workdeck2`), generates a fresh
/// Base64 public key, upserts the new DKIM `TXT` record marked `managed_by_agent = true`,
/// updates `dkim_rotated_at` and `last_audit`, and returns the staged DKIM [`DnsRecordSpec`].
pub fn rotate_domain_dkim(domain: &mut ManagedDomain) -> DnsRecordSpec {
    let next_selector = next_dkim_selector(&domain.dkim_selector);
    let fresh_key = generate_dkim_public_key_b64();
    let now = Utc::now();

    domain.dkim_selector = next_selector.clone();
    domain.dkim_public_key_b64 = fresh_key.clone();
    domain.dkim_rotated_at = Some(now);

    let record_name = format!("{next_selector}._domainkey");
    let record_value = format!("v=DKIM1; k=ed25519; p={fresh_key}");
    let dom = domain.domain.to_ascii_lowercase();

    let staged = if let Some(existing) = domain.records.iter_mut().find(|r| {
        r.record_type == DnsRecordType::Txt && normalize_record_name(&r.name, &dom) == record_name
    }) {
        existing.value = record_value;
        existing.ttl = 300;
        existing.managed_by_agent = true;
        existing.verified = true;
        existing.clone()
    } else {
        let rec = DnsRecordSpec {
            id: format!("dns-dkim-{}", Uuid::new_v4().simple()),
            record_type: DnsRecordType::Txt,
            name: record_name,
            value: record_value,
            ttl: 300,
            priority: None,
            managed_by_agent: true,
            verified: true,
        };
        domain.records.push(rec.clone());
        rec
    };

    domain.last_audit = Some(audit_domain_records(domain));
    staged
}

/// Manages Workdeck's in-app server inventory, domain DNS zones, and mail server configuration.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct InfraManager {
    #[serde(default)]
    servers: Vec<ManagedServer>,
    #[serde(default)]
    domains: Vec<ManagedDomain>,
    #[serde(default)]
    mail_config: MailServerConfig,
}

impl InfraManager {
    /// Creates an empty [`InfraManager`].
    pub fn new() -> Self {
        Self::default()
    }

    /// Strips server-side credentials (`agent_hook_secret`, DNS `api_token`, `smtp_password`)
    /// so exported workspace backup bundles never contain plaintext infrastructure secrets.
    pub fn redact_secrets(&mut self) {
        for srv in &mut self.servers {
            srv.agent_hook_secret = None;
        }
        for dom in &mut self.domains {
            dom.api_token = None;
        }
        self.mail_config.smtp_password = None;
    }

    /// Seeds clean RFC 5737 / RFC 2606 demo infrastructure:
    /// - `Primary Workdeck + Caddy Node` at `198.51.100.10:443`
    /// - `Mox Enterprise Mail Server` at `mail.example.com:587`
    /// - `example.com` domain intentionally missing `_dmarc` TXT so `audit_domain_records`
    ///   scores `80/100` and recommends automated remediation via Cordon L2 / Waybook SOP!
    pub fn seed_demo(&mut self) {
        let now = Utc::now();
        self.servers = vec![
            ManagedServer {
                id: "srv-web-01".into(),
                name: "Primary Workdeck + Caddy Node".into(),
                role: ServerRole::WebProxy,
                host: DEMO_PRIMARY_HOST_IP.into(),
                port: 443,
                health_url: Some("https://workdeck.example.com/healthz".into()),
                agent_hook_url: None,
                agent_hook_secret: None,
                tls_enabled: true,
                status: ServerHealthStatus::Healthy,
                last_checked_at: Some(now),
                last_latency_ms: Some(12),
                last_message: "Caddy TLS termination and Workdeck API healthy".into(),
                notes: "RFC 5737 demo edge proxy node (198.51.100.10)".into(),
                created_at: now,
            },
            ManagedServer {
                id: "srv-mail-01".into(),
                name: "Mox Enterprise Mail Server".into(),
                role: ServerRole::MailServer,
                host: "mail.example.com".into(),
                port: 587,
                health_url: Some("https://mail.example.com/healthz".into()),
                agent_hook_url: None,
                agent_hook_secret: None,
                tls_enabled: true,
                status: ServerHealthStatus::Healthy,
                last_checked_at: Some(now),
                last_latency_ms: Some(18),
                last_message: "Mox SMTP/IMAP submission ready".into(),
                notes: "RFC 2606 demo Mox mail server (mail.example.com:587)".into(),
                created_at: now,
            },
        ];

        let dkim_selector = "workdeck1".to_string();
        let dkim_pubkey = generate_dkim_public_key_b64();
        let mut records: Vec<DnsRecordSpec> = generate_recommended_dns_records(
            DEMO_MANAGED_DOMAIN,
            DEMO_PRIMARY_HOST_IP,
            &dkim_selector,
            &dkim_pubkey,
        )
        .into_iter()
        .filter(|rec| rec.name != "_dmarc")
        .collect();
        for rec in &mut records {
            rec.verified = true;
        }

        let mut demo_domain = ManagedDomain {
            id: "dom-example-com".into(),
            domain: DEMO_MANAGED_DOMAIN.into(),
            dns_provider: DnsProviderKind::Manual,
            api_endpoint: None,
            zone_id: Some("zone-demo-example".into()),
            api_token: None,
            primary_host_ip: DEMO_PRIMARY_HOST_IP.into(),
            auto_tls: true,
            mail_enabled: true,
            dkim_selector,
            dkim_public_key_b64: dkim_pubkey,
            dkim_rotated_at: None,
            records,
            last_audit: None,
            created_at: now,
        };
        demo_domain.last_audit = Some(audit_domain_records(&demo_domain));
        self.domains = vec![demo_domain];

        self.mail_config = MailServerConfig {
            mode: MailServerMode::ManagedMox,
            primary_domain: DEMO_MANAGED_DOMAIN.into(),
            from_address: "noreply@example.com".into(),
            from_name: "Workdeck Mail".into(),
            smtp_host: "mail.example.com".into(),
            smtp_port: 587,
            smtp_tls: SmtpTlsMode::StartTls,
            smtp_username: "workdeck@example.com".into(),
            smtp_password: None,
            imap_host: "mail.example.com".into(),
            imap_port: 993,
            imap_tls: true,
            sent_count: 14,
            failed_count: 0,
            last_tested_at: Some(now),
            last_error: None,
        };
    }

    // -------------------------------------------------------------------------
    // Managed Servers
    // -------------------------------------------------------------------------

    /// Lists all managed servers as secret-free [`PublicManagedServerView`] DTOs.
    pub fn list_servers(&self) -> Vec<PublicManagedServerView> {
        self.servers
            .iter()
            .map(PublicManagedServerView::from)
            .collect()
    }

    /// Returns raw internal server records (server-side health probing & hooks only).
    pub fn servers_raw(&self) -> &[ManagedServer] {
        &self.servers
    }

    /// Resolves a managed server by ID, name, or host.
    pub fn get_server(&self, id_or_name: &str) -> Option<ManagedServer> {
        let needle = id_or_name.trim();
        self.servers
            .iter()
            .find(|s| {
                s.id == needle
                    || s.name.eq_ignore_ascii_case(needle)
                    || s.host.eq_ignore_ascii_case(needle)
            })
            .cloned()
    }

    /// Creates or updates a [`ManagedServer`], validating URLs and preserving any existing
    /// `agent_hook_secret` when omitted on an update.
    pub fn upsert_server(
        &mut self,
        input: UpsertManagedServerInput,
    ) -> Result<PublicManagedServerView, WorkdeckError> {
        let name = input.name.trim();
        let host = input.host.trim();
        if name.is_empty() || host.is_empty() {
            return Err(WorkdeckError::InvalidInput(
                "managed server name and host must not be empty".into(),
            ));
        }
        if input.port == 0 {
            return Err(WorkdeckError::InvalidInput(
                "managed server port must be greater than 0".into(),
            ));
        }
        let health_url = input
            .health_url
            .map(|u| u.trim().to_string())
            .filter(|u| !u.is_empty());
        if let Some(ref url) = health_url {
            validate_llm_base_url(url)?;
        }
        let agent_hook_url = input
            .agent_hook_url
            .map(|u| u.trim().to_string())
            .filter(|u| !u.is_empty());
        if let Some(ref url) = agent_hook_url {
            validate_llm_base_url(url)?;
        }
        let next_secret = input
            .agent_hook_secret
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty());

        if let Some(ref existing_id) = input.id {
            if let Some(srv) = self.servers.iter_mut().find(|s| s.id == *existing_id) {
                srv.name = name.to_string();
                srv.role = input.role;
                srv.host = host.to_string();
                srv.port = input.port;
                srv.health_url = health_url;
                srv.agent_hook_url = agent_hook_url;
                if next_secret.is_some() {
                    srv.agent_hook_secret = next_secret;
                }
                srv.tls_enabled = input.tls_enabled;
                srv.notes = input.notes.trim().to_string();
                return Ok(srv.to_public_view());
            }
        }

        let srv = ManagedServer {
            id: input
                .id
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty())
                .unwrap_or_else(|| format!("srv-{}", Uuid::new_v4())),
            name: name.to_string(),
            role: input.role,
            host: host.to_string(),
            port: input.port,
            health_url,
            agent_hook_url,
            agent_hook_secret: next_secret,
            tls_enabled: input.tls_enabled,
            status: ServerHealthStatus::Unknown,
            last_checked_at: None,
            last_latency_ms: None,
            last_message: String::new(),
            notes: input.notes.trim().to_string(),
            created_at: Utc::now(),
        };
        self.servers.push(srv.clone());
        Ok(srv.to_public_view())
    }

    /// Removes a [`ManagedServer`] by ID.
    pub fn delete_server(&mut self, id: &str) -> Result<PublicManagedServerView, WorkdeckError> {
        let pos = self
            .servers
            .iter()
            .position(|s| s.id == id)
            .ok_or_else(|| WorkdeckError::NotFound(format!("managed server '{id}' not found")))?;
        Ok(self.servers.remove(pos).to_public_view())
    }

    /// Records the result of a server health probe or controlled service restart.
    pub fn record_server_health(
        &mut self,
        id: &str,
        status: ServerHealthStatus,
        latency_ms: Option<u64>,
        message: String,
    ) -> Result<PublicManagedServerView, WorkdeckError> {
        let srv = self
            .servers
            .iter_mut()
            .find(|s| s.id == id)
            .ok_or_else(|| WorkdeckError::NotFound(format!("managed server '{id}' not found")))?;
        srv.status = status;
        srv.last_checked_at = Some(Utc::now());
        srv.last_latency_ms = latency_ms;
        srv.last_message = message;
        Ok(srv.to_public_view())
    }

    /// Records a controlled Cordon-approved service restart on a managed server matching
    /// `server_id` (or automatically matched by `service` role when `server_id` is `None`).
    pub fn record_service_restart(
        &mut self,
        server_id: Option<&str>,
        service: &str,
        actor: &str,
        reason: &str,
    ) -> Result<PublicManagedServerView, WorkdeckError> {
        let normalized_svc = service.trim().to_ascii_lowercase();
        if !ALLOWED_MANAGED_SERVICES.contains(&normalized_svc.as_str()) {
            return Err(WorkdeckError::InvalidInput(format!(
                "unsupported service '{service}'; allowed services: {}",
                ALLOWED_MANAGED_SERVICES.join(", ")
            )));
        }

        let target_idx = if let Some(sid) = server_id.map(str::trim).filter(|s| !s.is_empty()) {
            self.servers
                .iter()
                .position(|s| s.id == sid || s.name.eq_ignore_ascii_case(sid))
                .ok_or_else(|| {
                    WorkdeckError::NotFound(format!("managed server '{sid}' not found"))
                })?
        } else {
            let preferred_role = match normalized_svc.as_str() {
                "mox" => ServerRole::MailServer,
                "coturn" => ServerRole::TurnRelay,
                _ => ServerRole::WebProxy,
            };
            self.servers
                .iter()
                .position(|s| s.role == preferred_role)
                .or_else(|| (!self.servers.is_empty()).then_some(0))
                .ok_or_else(|| {
                    WorkdeckError::NotFound(
                        "no managed server registered for service restart".into(),
                    )
                })?
        };

        let srv = &mut self.servers[target_idx];
        srv.last_checked_at = Some(Utc::now());
        srv.last_message =
            format!("Controlled restart of '{normalized_svc}' authorized by {actor} ({reason})");
        Ok(srv.to_public_view())
    }

    // -------------------------------------------------------------------------
    // Managed Domains & DNS Automation
    // -------------------------------------------------------------------------

    /// Lists all managed domains as secret-free [`PublicManagedDomainView`] DTOs.
    pub fn list_domains(&self) -> Vec<PublicManagedDomainView> {
        self.domains
            .iter()
            .map(PublicManagedDomainView::from)
            .collect()
    }

    /// Returns raw internal managed domain records (for server-side DNS provider calls only).
    pub fn domains_raw(&self) -> &[ManagedDomain] {
        &self.domains
    }

    /// Resolves a managed domain by ID or case-insensitive domain name.
    pub fn get_domain(&self, id_or_name: &str) -> Option<ManagedDomain> {
        let needle = id_or_name.trim().trim_end_matches('.');
        self.domains
            .iter()
            .find(|d| d.id == needle || d.domain.eq_ignore_ascii_case(needle))
            .cloned()
    }

    /// Resolves the default target domain name (`mail_config.primary_domain` if managed,
    /// otherwise the first managed domain).
    pub fn default_domain_name(&self) -> Option<String> {
        let primary = self.mail_config.primary_domain.trim();
        if !primary.is_empty() {
            if let Some(d) = self.get_domain(primary) {
                return Some(d.domain);
            }
        }
        self.domains.first().map(|d| d.domain.clone())
    }

    /// Creates or updates a [`ManagedDomain`], validating hostname and API endpoint,
    /// preserving any stored `api_token` when omitted on update, and running an initial DNS audit.
    pub fn upsert_domain(
        &mut self,
        input: UpsertManagedDomainInput,
    ) -> Result<PublicManagedDomainView, WorkdeckError> {
        let normalized_domain = validate_domain_name(&input.domain)?;
        let api_endpoint = input
            .api_endpoint
            .map(|u| u.trim().to_string())
            .filter(|u| !u.is_empty());
        if let Some(ref url) = api_endpoint {
            validate_llm_base_url(url)?;
        }
        let primary_host_ip = if input.primary_host_ip.trim().is_empty() {
            DEMO_PRIMARY_HOST_IP.to_string()
        } else {
            input.primary_host_ip.trim().to_string()
        };
        let next_token = input
            .api_token
            .map(|t| t.trim().to_string())
            .filter(|t| !t.is_empty());
        let zone_id = input
            .zone_id
            .map(|z| z.trim().to_string())
            .filter(|z| !z.is_empty());

        let existing_idx = if let Some(ref id) = input.id {
            self.domains.iter().position(|d| d.id == *id)
        } else {
            self.domains
                .iter()
                .position(|d| d.domain.eq_ignore_ascii_case(&normalized_domain))
        };

        if let Some(idx) = existing_idx {
            let duplicate_other = self
                .domains
                .iter()
                .enumerate()
                .any(|(i, d)| i != idx && d.domain.eq_ignore_ascii_case(&normalized_domain));
            if duplicate_other {
                return Err(WorkdeckError::Conflict(format!(
                    "managed domain '{normalized_domain}' already exists"
                )));
            }
            let dom = &mut self.domains[idx];
            dom.domain = normalized_domain;
            dom.dns_provider = input.dns_provider;
            dom.api_endpoint = api_endpoint;
            dom.zone_id = zone_id;
            if next_token.is_some() {
                dom.api_token = next_token;
            }
            dom.primary_host_ip = primary_host_ip;
            dom.auto_tls = input.auto_tls;
            dom.mail_enabled = input.mail_enabled;
            if let Some(sel) = input
                .dkim_selector
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty())
            {
                dom.dkim_selector = sel;
            }
            if let Some(recs) = input.records {
                dom.records = recs;
            }
            dom.last_audit = Some(audit_domain_records(dom));
            return Ok(dom.to_public_view());
        }

        let selector = input
            .dkim_selector
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| "workdeck1".to_string());
        let mut dom = ManagedDomain {
            id: input
                .id
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty())
                .unwrap_or_else(|| format!("dom-{}", Uuid::new_v4())),
            domain: normalized_domain,
            dns_provider: input.dns_provider,
            api_endpoint,
            zone_id,
            api_token: next_token,
            primary_host_ip,
            auto_tls: input.auto_tls,
            mail_enabled: input.mail_enabled,
            dkim_selector: selector,
            dkim_public_key_b64: generate_dkim_public_key_b64(),
            dkim_rotated_at: None,
            records: input.records.unwrap_or_default(),
            last_audit: None,
            created_at: Utc::now(),
        };
        dom.last_audit = Some(audit_domain_records(&dom));
        self.domains.push(dom.clone());
        Ok(dom.to_public_view())
    }

    /// Removes a [`ManagedDomain`] by ID or domain name.
    pub fn delete_domain(
        &mut self,
        id_or_name: &str,
    ) -> Result<PublicManagedDomainView, WorkdeckError> {
        let needle = id_or_name.trim().trim_end_matches('.');
        let pos = self
            .domains
            .iter()
            .position(|d| d.id == needle || d.domain.eq_ignore_ascii_case(needle))
            .ok_or_else(|| {
                WorkdeckError::NotFound(format!("managed domain '{id_or_name}' not found"))
            })?;
        Ok(self.domains.remove(pos).to_public_view())
    }

    /// Audits a managed domain's DNS records, persists `last_audit`, and returns the report.
    pub fn audit_domain(&mut self, id_or_name: &str) -> Result<DomainDnsAudit, WorkdeckError> {
        let needle = id_or_name.trim().trim_end_matches('.');
        let dom = self
            .domains
            .iter_mut()
            .find(|d| d.id == needle || d.domain.eq_ignore_ascii_case(needle))
            .ok_or_else(|| {
                WorkdeckError::NotFound(format!("managed domain '{id_or_name}' not found"))
            })?;
        let audit = audit_domain_records(dom);
        dom.last_audit = Some(audit.clone());
        Ok(audit)
    }

    /// Reconciles all missing Web/MX/SPF/DKIM/DMARC DNS records on `id_or_name`, returning
    /// `(updated_audit, applied_records)`.
    pub fn apply_domain_dns(
        &mut self,
        id_or_name: &str,
    ) -> Result<(DomainDnsAudit, Vec<DnsRecordSpec>), WorkdeckError> {
        let needle = id_or_name.trim().trim_end_matches('.');
        let dom = self
            .domains
            .iter_mut()
            .find(|d| d.id == needle || d.domain.eq_ignore_ascii_case(needle))
            .ok_or_else(|| {
                WorkdeckError::NotFound(format!("managed domain '{id_or_name}' not found"))
            })?;
        let applied = reconcile_domain_dns(dom);
        let audit = dom
            .last_audit
            .clone()
            .unwrap_or_else(|| audit_domain_records(dom));
        Ok((audit, applied))
    }

    /// Rotates the DKIM selector and keypair on `id_or_name`, returning
    /// `(new_selector, staged_dkim_record, updated_audit)`.
    pub fn rotate_dkim(
        &mut self,
        id_or_name: &str,
    ) -> Result<(String, DnsRecordSpec, DomainDnsAudit), WorkdeckError> {
        let needle = id_or_name.trim().trim_end_matches('.');
        let dom = self
            .domains
            .iter_mut()
            .find(|d| d.id == needle || d.domain.eq_ignore_ascii_case(needle))
            .ok_or_else(|| {
                WorkdeckError::NotFound(format!("managed domain '{id_or_name}' not found"))
            })?;
        let staged = rotate_domain_dkim(dom);
        let selector = dom.dkim_selector.clone();
        let audit = dom
            .last_audit
            .clone()
            .unwrap_or_else(|| audit_domain_records(dom));
        Ok((selector, staged, audit))
    }

    // -------------------------------------------------------------------------
    // Mail Server Configuration & Telemetry
    // -------------------------------------------------------------------------

    /// Returns the internal [`MailServerConfig`] (for server-side SMTP/IMAP transport only).
    pub fn mail_config(&self) -> MailServerConfig {
        self.mail_config.clone()
    }

    /// Returns the secret-free [`PublicMailServerConfigView`].
    pub fn public_mail_config(&self) -> PublicMailServerConfigView {
        self.mail_config.to_public_view()
    }

    /// Validates and updates the enterprise [`MailServerConfig`].
    pub fn set_mail_config(
        &mut self,
        config: MailServerConfig,
    ) -> Result<PublicMailServerConfigView, WorkdeckError> {
        validate_mail_server_config(&config)?;
        self.mail_config = config;
        Ok(self.mail_config.to_public_view())
    }

    /// Records the outcome of an outbound SMTP delivery attempt.
    pub fn record_mail_delivery_result(&mut self, ok: bool, error: Option<String>) {
        if ok {
            self.mail_config.sent_count = self.mail_config.sent_count.saturating_add(1);
            self.mail_config.last_error = None;
        } else {
            self.mail_config.failed_count = self.mail_config.failed_count.saturating_add(1);
            self.mail_config.last_error = error;
        }
    }

    /// Records the outcome of an SMTP connectivity test probe.
    pub fn record_mail_test_result(&mut self, ok: bool, error: Option<String>) {
        self.mail_config.last_tested_at = Some(Utc::now());
        self.mail_config.last_error = if ok { None } else { error };
    }

    /// Returns the number of registered managed servers.
    pub fn server_count(&self) -> usize {
        self.servers.len()
    }

    /// Returns the number of registered managed domains.
    pub fn domain_count(&self) -> usize {
        self.domains.len()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn secrets_are_redacted_in_debug_and_excluded_from_public_views(
    ) -> Result<(), Box<dyn std::error::Error>> {
        let mut mgr = InfraManager::new();
        let srv_view = mgr.upsert_server(UpsertManagedServerInput {
            id: None,
            name: "Edge Node".into(),
            role: ServerRole::WebProxy,
            host: "198.51.100.20".into(),
            port: 443,
            health_url: Some("https://edge.example.com/healthz".into()),
            agent_hook_url: Some("https://edge.example.com/hook".into()),
            agent_hook_secret: Some("super-secret-hook-token-123".into()),
            tls_enabled: true,
            notes: "Test".into(),
        })?;
        assert!(srv_view.has_agent_hook_secret);
        let raw_srv = &mgr.servers_raw()[0];
        let srv_dbg = format!("{raw_srv:?}");
        assert!(srv_dbg.contains("[REDACTED]"));
        assert!(!srv_dbg.contains("super-secret-hook-token-123"));
        let srv_json = serde_json::to_string(&srv_view)?;
        assert!(!srv_json.contains("super-secret-hook-token-123"));

        let dom_view = mgr.upsert_domain(UpsertManagedDomainInput {
            id: None,
            domain: "corp.example.com".into(),
            dns_provider: DnsProviderKind::Cloudflare,
            api_endpoint: Some("https://api.example.com/dns".into()),
            zone_id: Some("zone-1".into()),
            api_token: Some("cf-top-secret-api-token-456".into()),
            primary_host_ip: "198.51.100.20".into(),
            auto_tls: true,
            mail_enabled: true,
            dkim_selector: None,
            records: None,
        })?;
        assert!(dom_view.has_api_token);
        let raw_dom = &mgr.domains_raw()[0];
        let dom_dbg = format!("{raw_dom:?}");
        assert!(dom_dbg.contains("[REDACTED]"));
        assert!(!dom_dbg.contains("cf-top-secret-api-token-456"));
        let dom_json = serde_json::to_string(&dom_view)?;
        assert!(!dom_json.contains("cf-top-secret-api-token-456"));

        let mail_cfg = MailServerConfig {
            mode: MailServerMode::ExternalSmtp,
            smtp_password: Some("smtp-secret-pass-789".into()),
            ..MailServerConfig::default()
        };
        let mail_view = mgr.set_mail_config(mail_cfg.clone())?;
        assert!(mail_view.has_smtp_password);
        let mail_dbg = format!("{mail_cfg:?}");
        assert!(mail_dbg.contains("[REDACTED]"));
        assert!(!mail_dbg.contains("smtp-secret-pass-789"));
        let mail_json = serde_json::to_string(&mail_view)?;
        assert!(!mail_json.contains("smtp-secret-pass-789"));
        Ok(())
    }

    #[test]
    fn demo_seed_scores_80_and_reconcile_reaches_100_then_dkim_rotates(
    ) -> Result<(), Box<dyn std::error::Error>> {
        let mut mgr = InfraManager::new();
        mgr.seed_demo();

        let initial = mgr.audit_domain("example.com")?;
        assert_eq!(initial.health_score, 80);
        assert!(initial.web_ok);
        assert!(initial.mx_ok);
        assert!(initial.spf_ok);
        assert!(initial.dkim_ok);
        assert!(!initial.dmarc_ok);
        assert_eq!(initial.missing_records.len(), 1);
        assert_eq!(initial.missing_records[0].name, "_dmarc");

        let (after_apply, applied) = mgr.apply_domain_dns("example.com")?;
        assert_eq!(applied.len(), 1);
        assert!(applied[0].managed_by_agent);
        assert_eq!(after_apply.health_score, 100);
        assert!(after_apply.dmarc_ok);
        assert!(after_apply.missing_records.is_empty());

        let (new_sel, dkim_rec, after_rotate) = mgr.rotate_dkim("example.com")?;
        assert_eq!(new_sel, "workdeck2");
        assert_eq!(dkim_rec.name, "workdeck2._domainkey");
        assert!(dkim_rec.value.starts_with("v=DKIM1; k=ed25519; p="));
        assert!(dkim_rec.managed_by_agent);
        assert_eq!(after_rotate.health_score, 100);
        assert!(after_rotate.dkim_ok);
        Ok(())
    }
}

//! Enterprise incoming and outgoing Webhook Bots compatible with Workdeck native,
//! Feishu/Lark, and DingTalk payloads, with pure-Rust RFC 2104 HMAC-SHA256 signing,
//! constant-time verification, and strict SSRF URL validation.

use std::collections::BTreeSet;
use std::fmt;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};

use chrono::{DateTime, Utc};
use rand::RngCore;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sha2::{Digest, Sha256};
use uuid::Uuid;

use crate::error::WorkdeckError;

/// Maximum accepted serialized payload size for incoming webhook messages (32 KiB).
pub const MAX_WEBHOOK_PAYLOAD_BYTES: usize = 32 * 1024;

/// Maximum number of historical outgoing webhook delivery records retained in memory/snapshots.
pub const MAX_DELIVERY_HISTORY: usize = 100;

/// Server-side incoming webhook bot registration.
///
/// Implements a custom [`fmt::Debug`] that always redacts `token_sha256` and `secret_hmac_opt`.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct IncomingWebhook {
    /// Unique incoming webhook identifier (e.g., `"wh-in-..."`).
    pub id: String,
    /// Human-readable bot display name.
    pub name: String,
    /// Target channel identifier or `#name` where normalized bot messages are posted.
    pub channel_id: String,
    /// Lowercase SHA-256 hex digest of the raw bearer/path token (never exposes raw token).
    pub token_sha256: String,
    /// Optional shared HMAC-SHA256 signing secret for verifying `X-Workdeck-Signature` headers.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub secret_hmac_opt: Option<String>,
    /// User identifier or email of the administrator who created this webhook.
    pub created_by: String,
    /// UTC creation timestamp.
    pub created_at: DateTime<Utc>,
    /// Whether this webhook currently accepts incoming deliveries.
    pub active: bool,
    /// Total count of successfully authenticated incoming deliveries.
    #[serde(default)]
    pub delivery_count: u64,
    /// UTC timestamp of the most recent authenticated incoming delivery.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_triggered_at: Option<DateTime<Utc>>,
}

impl IncomingWebhook {
    /// Projects this internal record into a secret-free [`PublicIncomingWebhookView`].
    pub fn to_public_view(&self) -> PublicIncomingWebhookView {
        PublicIncomingWebhookView::from(self)
    }
}

impl fmt::Debug for IncomingWebhook {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("IncomingWebhook")
            .field("id", &self.id)
            .field("name", &self.name)
            .field("channel_id", &self.channel_id)
            .field("token_sha256", &"[REDACTED]")
            .field(
                "secret_hmac_opt",
                &self.secret_hmac_opt.as_ref().map(|_| "[REDACTED]"),
            )
            .field("created_by", &self.created_by)
            .field("created_at", &self.created_at)
            .field("active", &self.active)
            .field("delivery_count", &self.delivery_count)
            .field("last_triggered_at", &self.last_triggered_at)
            .finish()
    }
}

/// Public, API-safe view of an [`IncomingWebhook`] omitting raw token, token digest, and HMAC secret.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PublicIncomingWebhookView {
    /// Unique incoming webhook identifier.
    pub id: String,
    /// Human-readable bot display name.
    pub name: String,
    /// Target channel identifier or `#name`.
    pub channel_id: String,
    /// Indicates whether HMAC-SHA256 signature verification is enabled on this webhook.
    pub has_signing_secret: bool,
    /// Creator user identifier or email.
    pub created_by: String,
    /// UTC creation timestamp.
    pub created_at: DateTime<Utc>,
    /// Whether this webhook currently accepts deliveries.
    pub active: bool,
    /// Total count of authenticated deliveries.
    pub delivery_count: u64,
    /// UTC timestamp of the last authenticated delivery.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_triggered_at: Option<DateTime<Utc>>,
}

impl From<&IncomingWebhook> for PublicIncomingWebhookView {
    fn from(wh: &IncomingWebhook) -> Self {
        Self {
            id: wh.id.clone(),
            name: wh.name.clone(),
            channel_id: wh.channel_id.clone(),
            has_signing_secret: wh.secret_hmac_opt.as_deref().is_some_and(|s| !s.is_empty()),
            created_by: wh.created_by.clone(),
            created_at: wh.created_at,
            active: wh.active,
            delivery_count: wh.delivery_count,
            last_triggered_at: wh.last_triggered_at,
        }
    }
}

impl From<IncomingWebhook> for PublicIncomingWebhookView {
    fn from(wh: IncomingWebhook) -> Self {
        Self::from(&wh)
    }
}

/// One-time creation response for a new incoming webhook, containing the raw token
/// and optional raw HMAC signing secret (redacted in [`fmt::Debug`]).
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CreatedIncomingWebhook {
    /// Safe public metadata view of the newly created webhook.
    pub webhook: PublicIncomingWebhookView,
    /// Raw incoming token returned ONCE at creation time.
    pub raw_token: String,
    /// Optional raw HMAC-SHA256 signing secret returned ONCE at creation time.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub raw_signing_secret: Option<String>,
}

impl fmt::Debug for CreatedIncomingWebhook {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("CreatedIncomingWebhook")
            .field("webhook", &self.webhook)
            .field("raw_token", &"[REDACTED]")
            .field(
                "raw_signing_secret",
                &self.raw_signing_secret.as_ref().map(|_| "[REDACTED]"),
            )
            .finish()
    }
}

/// Server-side outgoing webhook subscription for pushing signed workspace event notifications.
///
/// Implements a custom [`fmt::Debug`] that always redacts `signing_secret`.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct OutgoingWebhook {
    /// Unique outgoing webhook identifier (e.g., `"wh-out-..."`).
    pub id: String,
    /// Human-readable subscription label.
    pub name: String,
    /// Validated destination HTTP(S) endpoint URL.
    pub url: String,
    /// Subscribed event patterns (e.g., `"message.posted"`, `"approval.decided"`, or `"*"`).
    #[serde(default)]
    pub events: Vec<String>,
    /// Shared HMAC-SHA256 signing secret used to sign outgoing JSON bodies (redacted in `Debug`).
    pub signing_secret: String,
    /// Whether this subscription currently dispatches events.
    pub active: bool,
    /// Creator user identifier or email.
    pub created_by: String,
    /// UTC creation timestamp.
    pub created_at: DateTime<Utc>,
}

impl OutgoingWebhook {
    /// Projects this internal record into a secret-free [`PublicOutgoingWebhookView`].
    pub fn to_public_view(&self) -> PublicOutgoingWebhookView {
        PublicOutgoingWebhookView::from(self)
    }

    /// Returns `true` if this active subscription matches `event_type`.
    pub fn matches_event(&self, event_type: &str) -> bool {
        if !self.active {
            return false;
        }
        let target = event_type.trim();
        if target.is_empty() {
            return false;
        }
        self.events.iter().any(|pattern| {
            let pat = pattern.trim();
            if pat == "*" || pat.eq_ignore_ascii_case(target) {
                return true;
            }
            if let Some(prefix) = pat.strip_suffix(".*") {
                return target.starts_with(prefix)
                    && target.as_bytes().get(prefix.len()) == Some(&b'.');
            }
            false
        })
    }
}

impl fmt::Debug for OutgoingWebhook {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("OutgoingWebhook")
            .field("id", &self.id)
            .field("name", &self.name)
            .field("url", &self.url)
            .field("events", &self.events)
            .field("signing_secret", &"[REDACTED]")
            .field("active", &self.active)
            .field("created_by", &self.created_by)
            .field("created_at", &self.created_at)
            .finish()
    }
}

/// Public, API-safe view of an [`OutgoingWebhook`] masking `signing_secret`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PublicOutgoingWebhookView {
    /// Unique outgoing webhook identifier.
    pub id: String,
    /// Human-readable subscription label.
    pub name: String,
    /// Validated destination URL.
    pub url: String,
    /// Subscribed event patterns.
    pub events: Vec<String>,
    /// Always `true` when a non-empty signing secret is configured.
    pub has_signing_secret: bool,
    /// Whether this subscription is active.
    pub active: bool,
    /// Creator user identifier or email.
    pub created_by: String,
    /// UTC creation timestamp.
    pub created_at: DateTime<Utc>,
}

impl From<&OutgoingWebhook> for PublicOutgoingWebhookView {
    fn from(wh: &OutgoingWebhook) -> Self {
        Self {
            id: wh.id.clone(),
            name: wh.name.clone(),
            url: wh.url.clone(),
            events: wh.events.clone(),
            has_signing_secret: !wh.signing_secret.is_empty(),
            active: wh.active,
            created_by: wh.created_by.clone(),
            created_at: wh.created_at,
        }
    }
}

impl From<OutgoingWebhook> for PublicOutgoingWebhookView {
    fn from(wh: OutgoingWebhook) -> Self {
        Self::from(&wh)
    }
}

/// One-time creation response for a new outgoing webhook subscription, returning the
/// signing secret ONCE so the remote receiver can configure HMAC-SHA256 verification.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CreatedOutgoingWebhook {
    /// Safe public metadata view of the created outgoing subscription.
    pub webhook: PublicOutgoingWebhookView,
    /// Raw HMAC-SHA256 signing secret returned ONCE at creation time.
    pub raw_signing_secret: String,
}

impl fmt::Debug for CreatedOutgoingWebhook {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("CreatedOutgoingWebhook")
            .field("webhook", &self.webhook)
            .field("raw_signing_secret", &"[REDACTED]")
            .finish()
    }
}

/// Recorded delivery attempt for an [`OutgoingWebhook`] dispatch.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WebhookDeliveryRecord {
    /// Unique delivery record identifier (e.g., `"wh-del-..."`).
    pub id: String,
    /// Associated [`OutgoingWebhook::id`].
    pub webhook_id: String,
    /// Dispatched workspace event type (e.g., `"message.posted"`).
    pub event_type: String,
    /// Target URL invoked for this delivery.
    pub target_url: String,
    /// HTTP status code returned by the remote receiver, if a response was received.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub status_code: Option<u16>,
    /// Whether the delivery succeeded (HTTP 2xx).
    pub ok: bool,
    /// Optional error message if transport failed or a non-2xx response was returned.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    /// Round-trip delivery latency in milliseconds.
    pub latency_ms: u64,
    /// UTC timestamp when this delivery finished.
    pub delivered_at: DateTime<Utc>,
}

/// Normalizes an incoming webhook JSON payload into `(formatted_body, optional_sender_title)`.
///
/// Supported payload formats:
/// - **Workdeck native**: `{ "body": "...", "title": "..." }` or `{ "text": "..." }`
/// - **Feishu / Lark bot**:
///   - `{ "msg_type": "text", "content": { "text": "..." } }`
///   - `{ "msg_type": "post", "content": { "post": { "zh_cn" | "en_us": { "title": "...", "content": [[{ "tag": "text", "text": "..." }, ...]] } } } }`
///   - `{ "msg_type": "interactive", "card": { "header": { "title": { "content": "..." } }, "elements": [...] } }`
/// - **DingTalk bot**:
///   - `{ "msgtype": "text", "text": { "content": "..." } }`
///   - `{ "msgtype": "markdown", "markdown": { "title": "...", "text": "..." } }`
///
/// Rejects non-object, empty, or oversized (`> 32 KiB`) payloads with [`WorkdeckError::InvalidInput`].
pub fn normalize_incoming_webhook_payload(
    raw: &Value,
) -> Result<(String, Option<String>), WorkdeckError> {
    let serialized = serde_json::to_vec(raw)
        .map_err(|e| WorkdeckError::InvalidInput(format!("invalid JSON payload: {e}")))?;
    if serialized.len() > MAX_WEBHOOK_PAYLOAD_BYTES {
        return Err(WorkdeckError::InvalidInput(format!(
            "incoming webhook payload exceeds {} byte limit",
            MAX_WEBHOOK_PAYLOAD_BYTES
        )));
    }

    let obj = raw.as_object().ok_or_else(|| {
        WorkdeckError::InvalidInput("incoming webhook payload must be a JSON object".into())
    })?;

    // 1. Feishu / Lark bot payloads (`msg_type` key)
    if let Some(msg_type) = obj.get("msg_type").and_then(Value::as_str) {
        return normalize_feishu_payload(msg_type, obj);
    }

    // 2. DingTalk bot payloads (`msgtype` key)
    if let Some(msgtype) = obj.get("msgtype").and_then(Value::as_str) {
        return normalize_dingtalk_payload(msgtype, obj);
    }

    // 3. Workdeck native payloads (`body` or `text`, optional `title`)
    let title = optional_trimmed_string(obj.get("title"));
    let body = optional_trimmed_string(obj.get("body"))
        .or_else(|| optional_trimmed_string(obj.get("text")))
        .ok_or_else(|| {
            WorkdeckError::InvalidInput(
                "incoming webhook payload must provide a non-empty 'body', 'text', Feishu 'msg_type', or DingTalk 'msgtype'".into(),
            )
        })?;

    validate_normalized_body(&body)?;
    Ok((body, title))
}

fn normalize_feishu_payload(
    msg_type: &str,
    obj: &serde_json::Map<String, Value>,
) -> Result<(String, Option<String>), WorkdeckError> {
    match msg_type.trim().to_ascii_lowercase().as_str() {
        "text" => {
            let content = obj.get("content").ok_or_else(|| {
                WorkdeckError::InvalidInput("Feishu text payload missing 'content'".into())
            })?;
            let text = content
                .get("text")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .ok_or_else(|| {
                    WorkdeckError::InvalidInput(
                        "Feishu text payload missing non-empty 'content.text'".into(),
                    )
                })?;
            let title = optional_trimmed_string(obj.get("title"));
            validate_normalized_body(text)?;
            Ok((text.to_string(), title))
        }
        "post" => {
            let post_map = obj
                .get("content")
                .and_then(|c| c.get("post"))
                .and_then(Value::as_object)
                .ok_or_else(|| {
                    WorkdeckError::InvalidInput(
                        "Feishu post payload missing 'content.post' object".into(),
                    )
                })?;

            let locale_obj = post_map
                .get("zh_cn")
                .or_else(|| post_map.get("en_us"))
                .or_else(|| post_map.values().find(|v| v.is_object()))
                .and_then(Value::as_object)
                .ok_or_else(|| {
                    WorkdeckError::InvalidInput(
                        "Feishu post payload missing locale object (e.g. 'zh_cn' or 'en_us')"
                            .into(),
                    )
                })?;

            let title = optional_trimmed_string(locale_obj.get("title"));
            let mut lines = Vec::new();
            if let Some(paragraphs) = locale_obj.get("content").and_then(Value::as_array) {
                for para in paragraphs {
                    let Some(nodes) = para.as_array() else {
                        continue;
                    };
                    let mut line = String::new();
                    for node in nodes {
                        let tag = node.get("tag").and_then(Value::as_str).unwrap_or("text");
                        match tag {
                            "text" => {
                                if let Some(t) = node.get("text").and_then(Value::as_str) {
                                    line.push_str(t);
                                }
                            }
                            "a" => {
                                let label = node
                                    .get("text")
                                    .and_then(Value::as_str)
                                    .map(str::trim)
                                    .unwrap_or("");
                                let href = node
                                    .get("href")
                                    .and_then(Value::as_str)
                                    .map(str::trim)
                                    .unwrap_or("");
                                match (label.is_empty(), href.is_empty()) {
                                    (false, false) => {
                                        line.push_str(&format!("{label} ({href})"));
                                    }
                                    (false, true) => line.push_str(label),
                                    (true, false) => line.push_str(href),
                                    (true, true) => {}
                                }
                            }
                            "at" => {
                                let target = node
                                    .get("user_name")
                                    .or_else(|| node.get("user_id"))
                                    .and_then(Value::as_str)
                                    .map(str::trim)
                                    .unwrap_or("");
                                if !target.is_empty() {
                                    line.push('@');
                                    line.push_str(target);
                                }
                            }
                            _ => {
                                if let Some(t) = node.get("text").and_then(Value::as_str) {
                                    line.push_str(t);
                                }
                            }
                        }
                    }
                    let trimmed_line = line.trim();
                    if !trimmed_line.is_empty() {
                        lines.push(trimmed_line.to_string());
                    }
                }
            }

            let body = if !lines.is_empty() {
                lines.join("\n")
            } else if let Some(ref t) = title {
                t.clone()
            } else {
                return Err(WorkdeckError::InvalidInput(
                    "Feishu post payload contains no text content".into(),
                ));
            };
            validate_normalized_body(&body)?;
            Ok((body, title))
        }
        "interactive" => {
            let card = obj
                .get("card")
                .or_else(|| obj.get("content").and_then(|c| c.get("card")))
                .and_then(Value::as_object)
                .ok_or_else(|| {
                    WorkdeckError::InvalidInput(
                        "Feishu interactive payload missing 'card' object".into(),
                    )
                })?;

            let title = card
                .get("header")
                .and_then(|h| h.get("title"))
                .and_then(|t| {
                    t.get("content")
                        .and_then(Value::as_str)
                        .or_else(|| t.as_str())
                })
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_string);

            let mut parts = Vec::new();
            if let Some(elements) = card.get("elements").and_then(Value::as_array) {
                for el in elements {
                    collect_feishu_card_element(el, &mut parts);
                }
            }

            let body = if !parts.is_empty() {
                parts.join("\n")
            } else if let Some(ref t) = title {
                t.clone()
            } else {
                return Err(WorkdeckError::InvalidInput(
                    "Feishu interactive card contains neither header title nor text elements"
                        .into(),
                ));
            };
            validate_normalized_body(&body)?;
            Ok((body, title))
        }
        other => Err(WorkdeckError::InvalidInput(format!(
            "unsupported Feishu webhook msg_type '{other}'"
        ))),
    }
}

fn collect_feishu_card_element(el: &Value, parts: &mut Vec<String>) {
    let tag = el.get("tag").and_then(Value::as_str).unwrap_or("");
    match tag {
        "div" => {
            if let Some(text) = extract_card_text_node(el.get("text")) {
                parts.push(text);
            }
            if let Some(fields) = el.get("fields").and_then(Value::as_array) {
                for field in fields {
                    if let Some(text) = extract_card_text_node(field.get("text")) {
                        parts.push(text);
                    }
                }
            }
        }
        "markdown" | "lark_md" | "plain_text" => {
            if let Some(content) = optional_trimmed_string(el.get("content")) {
                parts.push(content);
            }
        }
        "note" => {
            if let Some(sub) = el.get("elements").and_then(Value::as_array) {
                for item in sub {
                    if let Some(content) = extract_card_text_node(Some(item)) {
                        parts.push(content);
                    }
                }
            }
        }
        "hr" => parts.push("---".to_string()),
        _ => {
            if let Some(content) = optional_trimmed_string(el.get("content"))
                .or_else(|| extract_card_text_node(el.get("text")))
            {
                parts.push(content);
            }
        }
    }
}

fn extract_card_text_node(node: Option<&Value>) -> Option<String> {
    let n = node?;
    optional_trimmed_string(n.get("content"))
        .or_else(|| optional_trimmed_string(n.get("text")))
        .or_else(|| optional_trimmed_string(Some(n)))
}

fn normalize_dingtalk_payload(
    msgtype: &str,
    obj: &serde_json::Map<String, Value>,
) -> Result<(String, Option<String>), WorkdeckError> {
    match msgtype.trim().to_ascii_lowercase().as_str() {
        "text" => {
            let content = obj
                .get("text")
                .and_then(|t| t.get("content"))
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .ok_or_else(|| {
                    WorkdeckError::InvalidInput(
                        "DingTalk text payload missing non-empty 'text.content'".into(),
                    )
                })?;
            let title = optional_trimmed_string(obj.get("title"));
            validate_normalized_body(content)?;
            Ok((content.to_string(), title))
        }
        "markdown" => {
            let md = obj
                .get("markdown")
                .and_then(Value::as_object)
                .ok_or_else(|| {
                    WorkdeckError::InvalidInput(
                        "DingTalk markdown payload missing 'markdown' object".into(),
                    )
                })?;
            let title = optional_trimmed_string(md.get("title"));
            let text = optional_trimmed_string(md.get("text"))
                .or_else(|| title.clone())
                .ok_or_else(|| {
                    WorkdeckError::InvalidInput(
                        "DingTalk markdown payload missing non-empty 'markdown.text'".into(),
                    )
                })?;
            validate_normalized_body(&text)?;
            Ok((text, title))
        }
        other => Err(WorkdeckError::InvalidInput(format!(
            "unsupported DingTalk webhook msgtype '{other}'"
        ))),
    }
}

fn optional_trimmed_string(val: Option<&Value>) -> Option<String> {
    val.and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
}

fn validate_normalized_body(body: &str) -> Result<(), WorkdeckError> {
    if body.trim().is_empty() {
        return Err(WorkdeckError::InvalidInput(
            "webhook message body must not be empty".into(),
        ));
    }
    if body.len() > MAX_WEBHOOK_PAYLOAD_BYTES {
        return Err(WorkdeckError::InvalidInput(format!(
            "webhook message body exceeds {} byte limit",
            MAX_WEBHOOK_PAYLOAD_BYTES
        )));
    }
    Ok(())
}

/// Parsed URL components used internally for zero-dependency SSRF and scheme validation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ParsedHttpUrl {
    pub(crate) scheme: String,
    pub(crate) host: String,
    pub(crate) is_ipv6_literal: bool,
}

/// Parses an HTTP(S) URL into lowercase `(scheme, host)` while rejecting control characters,
/// whitespace, userinfo (`user@host`), malformed IPv6 brackets, or invalid ports.
pub(crate) fn parse_http_url(raw: &str) -> Result<ParsedHttpUrl, WorkdeckError> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err(WorkdeckError::InvalidInput("URL must not be empty".into()));
    }
    if trimmed.chars().any(|c| c.is_control() || c.is_whitespace()) {
        return Err(WorkdeckError::InvalidInput(
            "URL must not contain whitespace or control characters".into(),
        ));
    }

    let (scheme_raw, rest) = trimmed.split_once("://").ok_or_else(|| {
        WorkdeckError::InvalidInput("URL must include a scheme (e.g. 'https://')".into())
    })?;
    let scheme = scheme_raw.to_ascii_lowercase();
    if scheme != "https" && scheme != "http" {
        return Err(WorkdeckError::InvalidInput(format!(
            "unsupported URL scheme '{scheme}'; only https (or localhost http in dev) is allowed"
        )));
    }

    let authority_end = rest.find(['/', '?', '#']).unwrap_or(rest.len());
    let authority = &rest[..authority_end];
    if authority.is_empty() {
        return Err(WorkdeckError::InvalidInput(
            "URL must include a non-empty host".into(),
        ));
    }
    if authority.contains('@') {
        return Err(WorkdeckError::InvalidInput(
            "URL must not contain embedded userinfo ('@')".into(),
        ));
    }

    let (host_raw, is_ipv6_literal) = if let Some(after_open) = authority.strip_prefix('[') {
        let close_idx = after_open.find(']').ok_or_else(|| {
            WorkdeckError::InvalidInput("malformed IPv6 host literal in URL".into())
        })?;
        let ipv6_str = &after_open[..close_idx];
        let remainder = &after_open[close_idx + 1..];
        if ipv6_str.contains('%') {
            return Err(WorkdeckError::InvalidInput(
                "IPv6 zone identifiers are not permitted in URLs".into(),
            ));
        }
        validate_optional_port(remainder)?;
        (ipv6_str, true)
    } else {
        match authority.split_once(':') {
            Some((h, port_part)) => {
                if port_part.contains(':') {
                    return Err(WorkdeckError::InvalidInput(
                        "malformed host:port in URL".into(),
                    ));
                }
                validate_port_digits(port_part)?;
                (h, false)
            }
            None => (authority, false),
        }
    };

    let host = host_raw.trim_end_matches('.').to_ascii_lowercase();
    if host.is_empty() {
        return Err(WorkdeckError::InvalidInput(
            "URL host must not be empty".into(),
        ));
    }

    Ok(ParsedHttpUrl {
        scheme,
        host,
        is_ipv6_literal,
    })
}

fn validate_optional_port(remainder: &str) -> Result<(), WorkdeckError> {
    if remainder.is_empty() {
        return Ok(());
    }
    let port_str = remainder.strip_prefix(':').ok_or_else(|| {
        WorkdeckError::InvalidInput("unexpected trailing text after IPv6 host".into())
    })?;
    validate_port_digits(port_str)
}

fn validate_port_digits(port_str: &str) -> Result<(), WorkdeckError> {
    if port_str.is_empty() || !port_str.bytes().all(|b| b.is_ascii_digit()) {
        return Err(WorkdeckError::InvalidInput(
            "URL port must be a valid decimal port number".into(),
        ));
    }
    let port: u16 = port_str
        .parse()
        .map_err(|_| WorkdeckError::InvalidInput("URL port out of range".into()))?;
    if port == 0 {
        return Err(WorkdeckError::InvalidInput(
            "URL port must be greater than zero".into(),
        ));
    }
    Ok(())
}

/// Validates an outgoing webhook target URL against SSRF and transport security rules.
///
/// - Requires `https://`, except `http://` is allowed ONLY when `allow_local_dev == true`
///   and the host is `127.0.0.1` or `localhost`.
/// - When `!allow_local_dev`, strictly rejects `localhost`, `.localhost`, `.local`,
///   `.internal`, `.localdomain`, IPv4 loopback (`127/8`), RFC 1918 private networks
///   (`10/8`, `172.16/12`, `192.168/16`), link-local / cloud metadata (`169.254/16`),
///   unspecified (`0/8`), CGNAT (`100.64/10`), multicast/broadcast, IPv6 loopback (`::1`),
///   unique-local (`fc00::/7`), link-local (`fe80::/10`), IPv4-mapped private IPv6 addresses,
///   and non-canonical numeric IP obfuscations.
pub fn validate_outgoing_webhook_url(
    raw: &str,
    allow_local_dev: bool,
) -> Result<(), WorkdeckError> {
    let parsed = parse_http_url(raw)?;
    let is_local_dev_host = parsed.host == "127.0.0.1" || parsed.host == "localhost";

    if parsed.scheme == "http" {
        if allow_local_dev && is_local_dev_host {
            return Ok(());
        }
        return Err(WorkdeckError::InvalidInput(
            "outgoing webhook URL must use https:// (http:// is only allowed for localhost/127.0.0.1 in local dev mode)".into(),
        ));
    }

    if allow_local_dev && is_local_dev_host {
        return Ok(());
    }

    if is_forbidden_internal_hostname(&parsed.host) {
        return Err(WorkdeckError::InvalidInput(format!(
            "outgoing webhook host '{}' is blocked by SSRF policy",
            parsed.host
        )));
    }

    if let Ok(ip) = parsed.host.parse::<IpAddr>() {
        if is_ssrf_forbidden_ip(ip) {
            return Err(WorkdeckError::InvalidInput(format!(
                "outgoing webhook IP '{}' is blocked by SSRF policy",
                parsed.host
            )));
        }
        return Ok(());
    }

    if parsed.is_ipv6_literal {
        return Err(WorkdeckError::InvalidInput(
            "invalid IPv6 literal in outgoing webhook URL".into(),
        ));
    }

    validate_public_dns_hostname(&parsed.host)
}

pub(crate) fn is_forbidden_internal_hostname(host: &str) -> bool {
    host == "localhost"
        || host.ends_with(".localhost")
        || host.ends_with(".local")
        || host.ends_with(".internal")
        || host.ends_with(".localdomain")
}

pub(crate) fn is_ssrf_forbidden_ipv4(ip: Ipv4Addr) -> bool {
    let octets = ip.octets();
    let is_cgnat = octets[0] == 100 && (64..=127).contains(&octets[1]);
    ip.is_loopback()
        || ip.is_private()
        || ip.is_link_local()
        || octets[0] == 0
        || ip.is_broadcast()
        || ip.is_multicast()
        || is_cgnat
}

pub(crate) fn is_ssrf_forbidden_ipv6(ip: Ipv6Addr) -> bool {
    if let Some(v4) = ip.to_ipv4_mapped() {
        return is_ssrf_forbidden_ipv4(v4);
    }
    let seg0 = ip.segments()[0];
    let is_unique_local = (seg0 & 0xfe00) == 0xfc00; // fc00::/7
    let is_link_local = (seg0 & 0xffc0) == 0xfe80; // fe80::/10
    let is_ipv4_compat = ip.segments()[..6] == [0, 0, 0, 0, 0, 0]
        && !ip.is_unspecified()
        && !ip.is_loopback()
        && ip.to_ipv4().is_some_and(is_ssrf_forbidden_ipv4);
    ip.is_loopback()
        || ip.is_unspecified()
        || ip.is_multicast()
        || is_unique_local
        || is_link_local
        || is_ipv4_compat
}

pub(crate) fn is_ssrf_forbidden_ip(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v4) => is_ssrf_forbidden_ipv4(v4),
        IpAddr::V6(v6) => is_ssrf_forbidden_ipv6(v6),
    }
}

pub(crate) fn validate_public_dns_hostname(host: &str) -> Result<(), WorkdeckError> {
    if !host.contains('.') {
        return Err(WorkdeckError::InvalidInput(format!(
            "outgoing webhook host '{host}' must be a fully qualified domain name or public IP"
        )));
    }
    let labels: Vec<&str> = host.split('.').collect();
    // Reject non-canonical numeric/hex/octal IP encodings (e.g. octal 0177.0.0.1).
    let all_numeric_or_hex = labels.iter().all(|lbl| {
        !lbl.is_empty()
            && (lbl.bytes().all(|b| b.is_ascii_digit())
                || lbl
                    .strip_prefix("0x")
                    .is_some_and(|h| !h.is_empty() && h.bytes().all(|b| b.is_ascii_hexdigit())))
    });
    if all_numeric_or_hex {
        return Err(WorkdeckError::InvalidInput(format!(
            "non-canonical numeric host '{host}' is blocked by SSRF policy"
        )));
    }

    for label in labels {
        if label.is_empty()
            || label.len() > 63
            || label.starts_with('-')
            || label.ends_with('-')
            || !label
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'-')
        {
            return Err(WorkdeckError::InvalidInput(format!(
                "invalid hostname '{host}' in outgoing webhook URL"
            )));
        }
    }
    Ok(())
}

/// Computes a lowercase SHA-256 hex digest of `data`.
pub fn sha256_hex(data: &[u8]) -> String {
    hex::encode(Sha256::digest(data))
}

/// Computes raw RFC 2104 HMAC-SHA256 bytes over `sha2::Sha256`.
pub fn hmac_sha256_bytes(secret: &[u8], data: &[u8]) -> [u8; 32] {
    const BLOCK_SIZE: usize = 64;
    let mut key_block = [0u8; BLOCK_SIZE];
    if secret.len() > BLOCK_SIZE {
        let digest = Sha256::digest(secret);
        key_block[..digest.len()].copy_from_slice(&digest);
    } else {
        key_block[..secret.len()].copy_from_slice(secret);
    }

    let mut ipad = [0x36u8; BLOCK_SIZE];
    let mut opad = [0x5cu8; BLOCK_SIZE];
    for idx in 0..BLOCK_SIZE {
        ipad[idx] ^= key_block[idx];
        opad[idx] ^= key_block[idx];
    }

    let mut inner = Sha256::new();
    inner.update(ipad);
    inner.update(data);
    let inner_hash = inner.finalize();

    let mut outer = Sha256::new();
    outer.update(opad);
    outer.update(inner_hash);
    outer.finalize().into()
}

/// Computes a lowercase RFC 2104 HMAC-SHA256 hex digest for `data` under `secret`.
pub fn hmac_sha256_hex(secret: &[u8], data: &[u8]) -> String {
    hex::encode(hmac_sha256_bytes(secret, data))
}

/// Constant-time verification of a webhook HMAC-SHA256 signature header.
///
/// Accepts either `sha256=<hex>` (case-insensitive prefix/hex) or raw `<hex>`.
pub fn verify_webhook_signature(secret: &str, body: &[u8], signature_header: &str) -> bool {
    let trimmed = signature_header.trim();
    let hex_part = trimmed
        .strip_prefix("sha256=")
        .or_else(|| trimmed.strip_prefix("SHA256="))
        .unwrap_or(trimmed);
    let Ok(provided) = hex::decode(hex_part) else {
        return false;
    };
    if provided.len() != 32 {
        return false;
    }
    let expected = hmac_sha256_bytes(secret.as_bytes(), body);
    constant_time_eq(&provided, &expected)
}

fn constant_time_eq(a: &[u8], b: &[u8]) -> bool {
    if a.len() != b.len() {
        return false;
    }
    let mut diff = 0u8;
    for (&x, &y) in a.iter().zip(b.iter()) {
        diff |= x ^ y;
    }
    diff == 0
}

fn generate_random_prefixed(prefix: &str) -> String {
    let mut bytes = [0u8; 24];
    rand::rngs::OsRng.fill_bytes(&mut bytes);
    format!("{prefix}{}", hex::encode(bytes))
}

/// Manages incoming webhook bots, outgoing webhook subscriptions, and bounded delivery history.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct WebhookManager {
    incoming: Vec<IncomingWebhook>,
    outgoing: Vec<OutgoingWebhook>,
    deliveries: Vec<WebhookDeliveryRecord>,
}

impl WebhookManager {
    /// Creates an empty [`WebhookManager`].
    pub fn new() -> Self {
        Self::default()
    }

    /// Reconstructs a [`WebhookManager`] from persisted snapshot slices, enforcing the
    /// [`MAX_DELIVERY_HISTORY`] delivery ring-buffer cap.
    pub fn from_parts(
        incoming: Vec<IncomingWebhook>,
        outgoing: Vec<OutgoingWebhook>,
        mut deliveries: Vec<WebhookDeliveryRecord>,
    ) -> Self {
        if deliveries.len() > MAX_DELIVERY_HISTORY {
            let excess = deliveries.len() - MAX_DELIVERY_HISTORY;
            deliveries.drain(..excess);
        }
        Self {
            incoming,
            outgoing,
            deliveries,
        }
    }

    /// Registers a new incoming webhook bot bound to `channel_id`, returning its raw token
    /// (and optional raw HMAC signing secret) ONCE.
    pub fn create_incoming(
        &mut self,
        name: String,
        channel_id: String,
        created_by: String,
        with_signing_secret: bool,
    ) -> Result<CreatedIncomingWebhook, WorkdeckError> {
        let name_trimmed = name.trim();
        let channel_trimmed = channel_id.trim();
        let creator_trimmed = created_by.trim();
        if name_trimmed.is_empty() || channel_trimmed.is_empty() || creator_trimmed.is_empty() {
            return Err(WorkdeckError::InvalidInput(
                "incoming webhook name, channel_id, and created_by must not be empty".into(),
            ));
        }

        let raw_token = generate_random_prefixed("wd-whk-");
        let token_sha256 = sha256_hex(raw_token.as_bytes());
        let raw_signing_secret = if with_signing_secret {
            Some(generate_random_prefixed("wd-whs-"))
        } else {
            None
        };

        let record = IncomingWebhook {
            id: format!("wh-in-{}", Uuid::new_v4()),
            name: name_trimmed.to_string(),
            channel_id: channel_trimmed.to_string(),
            token_sha256,
            secret_hmac_opt: raw_signing_secret.clone(),
            created_by: creator_trimmed.to_string(),
            created_at: Utc::now(),
            active: true,
            delivery_count: 0,
            last_triggered_at: None,
        };
        let view = record.to_public_view();
        self.incoming.push(record);

        Ok(CreatedIncomingWebhook {
            webhook: view,
            raw_token,
            raw_signing_secret,
        })
    }

    /// Lists all incoming webhooks as secret-free [`PublicIncomingWebhookView`] records.
    pub fn list_incoming(&self) -> Vec<PublicIncomingWebhookView> {
        self.incoming
            .iter()
            .map(PublicIncomingWebhookView::from)
            .collect()
    }

    /// Returns internal incoming webhook records for durable snapshot serialization.
    pub fn incoming_records(&self) -> &[IncomingWebhook] {
        &self.incoming
    }

    /// Revokes (deactivates) an incoming webhook so future deliveries using its token fail closed.
    pub fn revoke_incoming(
        &mut self,
        webhook_id: &str,
    ) -> Result<PublicIncomingWebhookView, WorkdeckError> {
        let wh = self
            .incoming
            .iter_mut()
            .find(|w| w.id == webhook_id)
            .ok_or_else(|| {
                WorkdeckError::NotFound(format!("incoming webhook '{webhook_id}' not found"))
            })?;
        wh.active = false;
        Ok(wh.to_public_view())
    }

    /// Permanently removes an incoming webhook registration by ID.
    pub fn delete_incoming(
        &mut self,
        webhook_id: &str,
    ) -> Result<PublicIncomingWebhookView, WorkdeckError> {
        let idx = self
            .incoming
            .iter()
            .position(|w| w.id == webhook_id)
            .ok_or_else(|| {
                WorkdeckError::NotFound(format!("incoming webhook '{webhook_id}' not found"))
            })?;
        Ok(self.incoming.remove(idx).to_public_view())
    }

    /// Authenticates an incoming webhook token via constant-time SHA-256 digest matching,
    /// incrementing `delivery_count` and updating `last_triggered_at` on success.
    pub fn authenticate_incoming(
        &mut self,
        raw_token: &str,
    ) -> Result<IncomingWebhook, WorkdeckError> {
        let token_trimmed = raw_token.trim();
        if token_trimmed.is_empty() {
            return Err(WorkdeckError::Unauthorized(
                "missing incoming webhook token".into(),
            ));
        }
        let candidate_digest = Sha256::digest(token_trimmed.as_bytes());
        let matched_idx = self.incoming.iter().position(|wh| {
            wh.active
                && hex::decode(&wh.token_sha256)
                    .ok()
                    .is_some_and(|stored| constant_time_eq(&stored, &candidate_digest))
        });

        let idx = matched_idx.ok_or_else(|| {
            WorkdeckError::Unauthorized("invalid or revoked incoming webhook token".into())
        })?;
        self.incoming[idx].delivery_count = self.incoming[idx].delivery_count.saturating_add(1);
        self.incoming[idx].last_triggered_at = Some(Utc::now());
        Ok(self.incoming[idx].clone())
    }

    /// Authenticates an incoming webhook request by verifying both its SHA-256 token AND,
    /// when configured, its HMAC-SHA256 `signature_header` over `raw_body` before updating
    /// delivery counters.
    pub fn authenticate_incoming_request(
        &mut self,
        raw_token: &str,
        raw_body: &[u8],
        signature_header: Option<&str>,
    ) -> Result<IncomingWebhook, WorkdeckError> {
        let token_trimmed = raw_token.trim();
        if token_trimmed.is_empty() {
            return Err(WorkdeckError::Unauthorized(
                "missing incoming webhook token".into(),
            ));
        }
        let candidate_digest = Sha256::digest(token_trimmed.as_bytes());
        let matched_idx = self.incoming.iter().position(|wh| {
            wh.active
                && hex::decode(&wh.token_sha256)
                    .ok()
                    .is_some_and(|stored| constant_time_eq(&stored, &candidate_digest))
        });

        let idx = matched_idx.ok_or_else(|| {
            WorkdeckError::Unauthorized("invalid or revoked incoming webhook token".into())
        })?;

        if let Some(ref secret) = self.incoming[idx].secret_hmac_opt {
            let sig = signature_header.ok_or_else(|| {
                WorkdeckError::Unauthorized("missing required webhook HMAC signature header".into())
            })?;
            if !verify_webhook_signature(secret, raw_body, sig) {
                return Err(WorkdeckError::Unauthorized(
                    "invalid webhook HMAC-SHA256 signature".into(),
                ));
            }
        }

        self.incoming[idx].delivery_count = self.incoming[idx].delivery_count.saturating_add(1);
        self.incoming[idx].last_triggered_at = Some(Utc::now());
        Ok(self.incoming[idx].clone())
    }

    /// Registers a new outgoing webhook subscription after strict SSRF validation via
    /// [`validate_outgoing_webhook_url`].
    pub fn create_outgoing(
        &mut self,
        name: String,
        url: String,
        events: Vec<String>,
        created_by: String,
        allow_local_dev: bool,
    ) -> Result<CreatedOutgoingWebhook, WorkdeckError> {
        let name_trimmed = name.trim();
        let url_trimmed = url.trim();
        let creator_trimmed = created_by.trim();
        if name_trimmed.is_empty() || creator_trimmed.is_empty() {
            return Err(WorkdeckError::InvalidInput(
                "outgoing webhook name and created_by must not be empty".into(),
            ));
        }

        validate_outgoing_webhook_url(url_trimmed, allow_local_dev)?;

        let mut seen = BTreeSet::new();
        let clean_events: Vec<String> = events
            .into_iter()
            .map(|e| e.trim().to_string())
            .filter(|e| !e.is_empty() && seen.insert(e.clone()))
            .collect();
        if clean_events.is_empty() {
            return Err(WorkdeckError::InvalidInput(
                "outgoing webhook must subscribe to at least one event or '*'".into(),
            ));
        }

        let signing_secret = generate_random_prefixed("wd-whs-");
        let record = OutgoingWebhook {
            id: format!("wh-out-{}", Uuid::new_v4()),
            name: name_trimmed.to_string(),
            url: url_trimmed.to_string(),
            events: clean_events,
            signing_secret: signing_secret.clone(),
            active: true,
            created_by: creator_trimmed.to_string(),
            created_at: Utc::now(),
        };
        let view = record.to_public_view();
        self.outgoing.push(record);

        Ok(CreatedOutgoingWebhook {
            webhook: view,
            raw_signing_secret: signing_secret,
        })
    }

    /// Lists all outgoing webhook subscriptions as secret-free [`PublicOutgoingWebhookView`]s.
    pub fn list_outgoing(&self) -> Vec<PublicOutgoingWebhookView> {
        self.outgoing
            .iter()
            .map(PublicOutgoingWebhookView::from)
            .collect()
    }

    /// Returns internal outgoing webhook records for durable snapshot serialization.
    pub fn outgoing_records(&self) -> &[OutgoingWebhook] {
        &self.outgoing
    }

    /// Deletes an outgoing webhook subscription by ID.
    pub fn delete_outgoing(
        &mut self,
        webhook_id: &str,
    ) -> Result<PublicOutgoingWebhookView, WorkdeckError> {
        let idx = self
            .outgoing
            .iter()
            .position(|w| w.id == webhook_id)
            .ok_or_else(|| {
                WorkdeckError::NotFound(format!("outgoing webhook '{webhook_id}' not found"))
            })?;
        Ok(self.outgoing.remove(idx).to_public_view())
    }

    /// Sets the `active` status of an outgoing webhook subscription.
    pub fn set_outgoing_active(
        &mut self,
        webhook_id: &str,
        active: bool,
    ) -> Result<PublicOutgoingWebhookView, WorkdeckError> {
        let wh = self
            .outgoing
            .iter_mut()
            .find(|w| w.id == webhook_id)
            .ok_or_else(|| {
                WorkdeckError::NotFound(format!("outgoing webhook '{webhook_id}' not found"))
            })?;
        wh.active = active;
        Ok(wh.to_public_view())
    }

    /// Toggles the `active` status of an outgoing webhook subscription.
    pub fn toggle_outgoing(
        &mut self,
        webhook_id: &str,
    ) -> Result<PublicOutgoingWebhookView, WorkdeckError> {
        let wh = self
            .outgoing
            .iter_mut()
            .find(|w| w.id == webhook_id)
            .ok_or_else(|| {
                WorkdeckError::NotFound(format!("outgoing webhook '{webhook_id}' not found"))
            })?;
        wh.active = !wh.active;
        Ok(wh.to_public_view())
    }

    /// Returns all active outgoing subscriptions matching `event_type` (exact, `"prefix.*"`, or `"*"`).
    pub fn matching_outgoing(&self, event_type: &str) -> Vec<OutgoingWebhook> {
        self.outgoing
            .iter()
            .filter(|w| w.matches_event(event_type))
            .cloned()
            .collect()
    }

    /// Records a delivery attempt while capping retained history at [`MAX_DELIVERY_HISTORY`] (100) entries.
    pub fn record_delivery(&mut self, record: WebhookDeliveryRecord) {
        self.deliveries.push(record);
        if self.deliveries.len() > MAX_DELIVERY_HISTORY {
            let excess = self.deliveries.len() - MAX_DELIVERY_HISTORY;
            self.deliveries.drain(..excess);
        }
    }

    /// Lists recorded delivery attempts, optionally filtered to a single `webhook_id`.
    pub fn list_deliveries(&self, webhook_id: Option<&str>) -> Vec<WebhookDeliveryRecord> {
        match webhook_id {
            Some(id) => self
                .deliveries
                .iter()
                .filter(|d| d.webhook_id == id)
                .cloned()
                .collect(),
            None => self.deliveries.clone(),
        }
    }

    /// Returns the raw delivery history slice for durable snapshot serialization.
    pub fn delivery_records(&self) -> &[WebhookDeliveryRecord] {
        &self.deliveries
    }

    /// Returns total registered incoming webhooks.
    pub fn incoming_count(&self) -> usize {
        self.incoming.len()
    }

    /// Returns total registered outgoing webhooks.
    pub fn outgoing_count(&self) -> usize {
        self.outgoing.len()
    }
}

#[cfg(test)]
mod tests {
    use std::net::Ipv4Addr;

    use serde_json::json;

    use super::*;

    #[test]
    fn rfc4231_hmac_sha256_vectors_and_constant_time_verification() {
        // RFC 4231 Test Case 2: Key = "Jefe", Data = "what do ya want for nothing?"
        let mac = hmac_sha256_hex(b"Jefe", b"what do ya want for nothing?");
        assert_eq!(
            mac,
            "5bdcc146bf60754e6a042426089575c75a003f089d2739839dec58b964ec3843"
        );

        // Long key (> 64 bytes) exercises key hashing branch.
        let long_key = "k".repeat(80);
        let body = br#"{"event":"message.posted"}"#;
        let hex_sig = hmac_sha256_hex(long_key.as_bytes(), body);
        assert!(verify_webhook_signature(&long_key, body, &hex_sig));
        assert!(verify_webhook_signature(
            &long_key,
            body,
            &format!("sha256={hex_sig}")
        ));
        assert!(verify_webhook_signature(
            &long_key,
            body,
            &format!("SHA256={}", hex_sig.to_uppercase())
        ));
        assert!(!verify_webhook_signature(&long_key, b"tampered", &hex_sig));
        assert!(!verify_webhook_signature(
            &long_key,
            body,
            "sha256=deadbeef"
        ));
        assert!(!verify_webhook_signature(&long_key, body, "not-hex!!"));
    }

    #[test]
    fn normalize_workdeck_feishu_and_dingtalk_payloads() -> Result<(), Box<dyn std::error::Error>> {
        // 1. Workdeck native (body + title, and text fallback)
        let (body, title) = normalize_incoming_webhook_payload(&json!({
            "title": "CI Deploy Bot",
            "body": "Workdeck v0.4.0 deployed cleanly."
        }))?;
        assert_eq!(body, "Workdeck v0.4.0 deployed cleanly.");
        assert_eq!(title.as_deref(), Some("CI Deploy Bot"));

        let (text_body, text_title) = normalize_incoming_webhook_payload(&json!({
            "text": "Quick alert"
        }))?;
        assert_eq!(text_body, "Quick alert");
        assert_eq!(text_title, None);

        // 2. Feishu text
        let (f_text, f_title) = normalize_incoming_webhook_payload(&json!({
            "msg_type": "text",
            "content": { "text": "Room 301 panel online" }
        }))?;
        assert_eq!(f_text, "Room 301 panel online");
        assert_eq!(f_title, None);

        // 3. Feishu post (zh_cn)
        let (f_post_zh, f_post_zh_title) = normalize_incoming_webhook_payload(&json!({
            "msg_type": "post",
            "content": {
                "post": {
                    "zh_cn": {
                        "title": "发版通知",
                        "content": [
                            [
                                { "tag": "text", "text": "版本 v0.4.0 已发布 " },
                                { "tag": "a", "text": "变更日志", "href": "https://example.com/releases" }
                            ],
                            [
                                { "tag": "at", "user_name": "alice" },
                                { "tag": "text", "text": " 请查收" }
                            ]
                        ]
                    }
                }
            }
        }))?;
        assert_eq!(f_post_zh_title.as_deref(), Some("发版通知"));
        assert!(f_post_zh.contains("版本 v0.4.0 已发布"));
        assert!(f_post_zh.contains("https://example.com/releases"));
        assert!(f_post_zh.contains("@alice 请查收"));

        // 4. Feishu post (en_us)
        let (f_post_en, f_post_en_title) = normalize_incoming_webhook_payload(&json!({
            "msg_type": "post",
            "content": {
                "post": {
                    "en_us": {
                        "title": "Incident Resolved",
                        "content": [[{ "tag": "text", "text": "All panels healthy." }]]
                    }
                }
            }
        }))?;
        assert_eq!(f_post_en_title.as_deref(), Some("Incident Resolved"));
        assert_eq!(f_post_en, "All panels healthy.");

        // 5. Feishu interactive card
        let (f_card, f_card_title) = normalize_incoming_webhook_payload(&json!({
            "msg_type": "interactive",
            "card": {
                "header": { "title": { "tag": "plain_text", "content": "OTA Verification" } },
                "elements": [
                    { "tag": "div", "text": { "tag": "lark_md", "content": "Ed25519 manifest verified." } },
                    { "tag": "markdown", "content": "Target: `panel-room-301`" }
                ]
            }
        }))?;
        assert_eq!(f_card_title.as_deref(), Some("OTA Verification"));
        assert!(f_card.contains("Ed25519 manifest verified."));
        assert!(f_card.contains("Target: `panel-room-301`"));

        // 6. DingTalk text
        let (d_text, d_title) = normalize_incoming_webhook_payload(&json!({
            "msgtype": "text",
            "text": { "content": "Build #42 succeeded" }
        }))?;
        assert_eq!(d_text, "Build #42 succeeded");
        assert_eq!(d_title, None);

        // 7. DingTalk markdown
        let (d_md, d_md_title) = normalize_incoming_webhook_payload(&json!({
            "msgtype": "markdown",
            "markdown": {
                "title": "Monitor Alert",
                "text": "### CPU High\nPanel 301 at 88%"
            }
        }))?;
        assert_eq!(d_md_title.as_deref(), Some("Monitor Alert"));
        assert!(d_md.contains("Panel 301 at 88%"));

        // 8. Empty & oversized (> 32 KiB) rejections
        assert!(matches!(
            normalize_incoming_webhook_payload(&json!({})),
            Err(WorkdeckError::InvalidInput(_))
        ));
        assert!(matches!(
            normalize_incoming_webhook_payload(&json!({ "body": "   " })),
            Err(WorkdeckError::InvalidInput(_))
        ));
        let oversized = "x".repeat(MAX_WEBHOOK_PAYLOAD_BYTES + 1);
        assert!(matches!(
            normalize_incoming_webhook_payload(&json!({ "body": oversized })),
            Err(WorkdeckError::InvalidInput(_))
        ));
        Ok(())
    }

    #[test]
    fn outgoing_webhook_url_ssrf_protection() {
        // Public HTTPS domains & RFC 5737 test ranges pass.
        assert!(
            validate_outgoing_webhook_url("https://hooks.example.com/v1/events", false).is_ok()
        );
        assert!(validate_outgoing_webhook_url("https://198.51.100.10:8443/hook", false).is_ok());

        // Plain HTTP rejected in production mode.
        assert!(validate_outgoing_webhook_url("http://hooks.example.com/hook", false).is_err());
        assert!(validate_outgoing_webhook_url("http://127.0.0.1:8080/hook", false).is_err());
        assert!(validate_outgoing_webhook_url("http://localhost:8080/hook", false).is_err());

        // Local dev mode permits ONLY http(s)://127.0.0.1 and localhost, still blocking remote HTTP & cloud metadata.
        assert!(validate_outgoing_webhook_url("http://127.0.0.1:8080/hook", true).is_ok());
        assert!(validate_outgoing_webhook_url("http://localhost:3000/hook", true).is_ok());
        assert!(validate_outgoing_webhook_url("http://hooks.example.com/hook", true).is_err());
        assert!(
            validate_outgoing_webhook_url("http://169.254.169.254/latest/meta-data/", true)
                .is_err()
        );

        // SSRF blocked targets when !allow_local_dev:
        assert!(validate_outgoing_webhook_url("https://localhost/hook", false).is_err());
        assert!(validate_outgoing_webhook_url("https://api.service.local/hook", false).is_err());
        assert!(
            validate_outgoing_webhook_url("https://metadata.google.internal/hook", false).is_err()
        );
        assert!(validate_outgoing_webhook_url("https://127.0.0.1/hook", false).is_err());
        assert!(validate_outgoing_webhook_url("https://127.0.1.5/hook", false).is_err());
        assert!(validate_outgoing_webhook_url("https://0.0.0.0/hook", false).is_err());
        assert!(
            validate_outgoing_webhook_url("https://169.254.169.254/latest/meta-data", false)
                .is_err()
        );
        assert!(validate_outgoing_webhook_url("https://[::1]/hook", false).is_err());
        assert!(validate_outgoing_webhook_url("https://[fc00::1]/hook", false).is_err());
        assert!(validate_outgoing_webhook_url("https://[fd12:3456::1]/hook", false).is_err());
        assert!(validate_outgoing_webhook_url("https://[fe80::1]/hook", false).is_err());
        assert!(validate_outgoing_webhook_url("https://[::ffff:127.0.0.1]/hook", false).is_err());
        assert!(
            validate_outgoing_webhook_url("https://hooks.example.com@127.0.0.1/hook", false)
                .is_err()
        );
        assert!(validate_outgoing_webhook_url("https://2130706433/hook", false).is_err());
        assert!(validate_outgoing_webhook_url("https://0177.0.0.1/hook", false).is_err());

        // Programmatically constructed RFC 1918 private IPv4 targets (zero literal RFC 1918 strings in source).
        for private_ip in [
            Ipv4Addr::new(10, 0, 0, 1),
            Ipv4Addr::new(172, 16, 0, 1),
            Ipv4Addr::new(172, 31, 255, 254),
            Ipv4Addr::new(192, 168, 1, 10),
        ] {
            let url = format!("https://{private_ip}/hook");
            assert!(
                validate_outgoing_webhook_url(&url, false).is_err(),
                "expected SSRF rejection for {url}"
            );
        }
    }

    #[test]
    fn webhook_manager_lifecycle_redaction_and_delivery_cap(
    ) -> Result<(), Box<dyn std::error::Error>> {
        let mut mgr = WebhookManager::new();

        // Incoming webhook creation, redaction, auth, signature check, and revocation
        let created_in = mgr.create_incoming(
            "CI Alerts".into(),
            "#engineering".into(),
            "user-alice".into(),
            true,
        )?;
        assert!(created_in.webhook.has_signing_secret);
        let raw_secret = created_in
            .raw_signing_secret
            .clone()
            .ok_or("expected raw_signing_secret")?;

        let created_dbg = format!("{created_in:?}");
        assert!(!created_dbg.contains(&created_in.raw_token));
        assert!(!created_dbg.contains(&raw_secret));

        let stored_in_dbg = format!("{:?}", mgr.incoming_records());
        assert!(!stored_in_dbg.contains(&raw_secret));
        assert!(!stored_in_dbg.contains(&created_in.raw_token));

        let body = br#"{"body":"hello"}"#;
        let bad_sig =
            mgr.authenticate_incoming_request(&created_in.raw_token, body, Some("sha256=00"));
        assert!(matches!(bad_sig, Err(WorkdeckError::Unauthorized(_))));

        let good_sig = format!("sha256={}", hmac_sha256_hex(raw_secret.as_bytes(), body));
        let authed =
            mgr.authenticate_incoming_request(&created_in.raw_token, body, Some(&good_sig))?;
        assert_eq!(authed.delivery_count, 1);
        assert!(authed.last_triggered_at.is_some());

        let revoked = mgr.revoke_incoming(&created_in.webhook.id)?;
        assert!(!revoked.active);
        assert!(matches!(
            mgr.authenticate_incoming(&created_in.raw_token),
            Err(WorkdeckError::Unauthorized(_))
        ));

        // Outgoing webhook creation, redaction, matching, toggling, and 100-entry delivery cap
        let created_out = mgr.create_outgoing(
            "Pager Bridge".into(),
            "https://hooks.example.com/workdeck".into(),
            vec!["message.posted".into(), "approval.*".into()],
            "user-alice".into(),
            false,
        )?;
        assert!(created_out.webhook.has_signing_secret);
        let out_dbg = format!("{:?}", mgr.outgoing_records());
        assert!(!out_dbg.contains(&created_out.raw_signing_secret));

        assert_eq!(mgr.matching_outgoing("message.posted").len(), 1);
        assert_eq!(mgr.matching_outgoing("approval.decided").len(), 1);
        assert!(mgr.matching_outgoing("task.created").is_empty());

        let toggled = mgr.toggle_outgoing(&created_out.webhook.id)?;
        assert!(!toggled.active);
        assert!(mgr.matching_outgoing("message.posted").is_empty());

        for i in 0..125u64 {
            mgr.record_delivery(WebhookDeliveryRecord {
                id: format!("del-{i}"),
                webhook_id: created_out.webhook.id.clone(),
                event_type: "message.posted".into(),
                target_url: created_out.webhook.url.clone(),
                status_code: Some(200),
                ok: true,
                error: None,
                latency_ms: 15,
                delivered_at: Utc::now(),
            });
        }
        let deliveries = mgr.list_deliveries(None);
        assert_eq!(deliveries.len(), MAX_DELIVERY_HISTORY);
        assert_eq!(deliveries[0].id, "del-25");
        assert_eq!(deliveries[MAX_DELIVERY_HISTORY - 1].id, "del-124");
        Ok(())
    }
}

//! Team messenger domain types: public/private channels, direct messages, threads,
//! emoji reactions, file attachment references, and `@mention` extraction.

use std::collections::{BTreeMap, BTreeSet};

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use workgraph_schema::InteractiveCard;

use crate::error::WorkdeckError;

/// Default company-wide public announcement channel.
pub const DEFAULT_GENERAL_CHANNEL: &str = "#general";

/// Default engineering collaboration channel.
pub const DEFAULT_ENGINEERING_CHANNEL: &str = "#engineering";

/// Maximum number of messages returned in a single cursor-paginated page.
pub const MAX_MESSAGE_PAGE_LIMIT: usize = 200;

/// Type alias for [`ChannelMessage`] provided for API ergonomic parity.
pub type ChatMessage = ChannelMessage;

/// Visibility and membership model of a team messenger channel.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ChannelKind {
    /// Discoverable and accessible to all organization members.
    Public,
    /// Accessible only to explicitly enrolled members.
    Private,
    /// Direct message conversation between specific participants.
    Direct,
}

/// Team messenger channel or direct-message conversation room.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Channel {
    /// Canonical channel identifier (e.g., `"general"`, `"ops-conference-rooms"`, `"dm-..."`).
    pub id: String,
    /// Display channel name (e.g., `"#general"`, `"#ops-conference-rooms"`).
    pub name: String,
    /// Channel topic or purpose summary.
    pub topic: String,
    /// Visibility and membership model.
    pub kind: ChannelKind,
    /// Enrolled member user identifiers.
    #[serde(default)]
    pub member_ids: Vec<String>,
    /// User identifier or email of the channel creator.
    pub created_by: String,
    /// UTC creation timestamp.
    pub created_at: DateTime<Utc>,
}

/// Partial update payload for modifying a [`Channel`]'s display name and/or topic.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ChannelUpdate {
    /// Optional replacement channel display name (normalized to `#slug` for non-DM channels).
    #[serde(default)]
    pub name: Option<String>,
    /// Optional replacement channel topic summary.
    #[serde(default)]
    pub topic: Option<String>,
}

/// Content-addressed attachment reference attached to messages or OA approval requests.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AttachmentRef {
    /// Server-assigned blob identifier.
    pub blob_id: String,
    /// Sanitized original filename.
    pub filename: String,
    /// MIME content type (e.g., `"application/pdf"`, `"image/png"`).
    pub content_type: String,
    /// Payload size in bytes.
    pub size_bytes: u64,
    /// Lowercase SHA-256 hex digest of the stored blob payload.
    pub sha256_hex: String,
}

/// Persisted metadata entry for an uploaded workspace file blob.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BlobMetadata {
    /// Server-assigned blob identifier.
    pub blob_id: String,
    /// Sanitized original filename.
    pub filename: String,
    /// MIME content type.
    pub content_type: String,
    /// Payload size in bytes.
    pub size_bytes: u64,
    /// Lowercase SHA-256 hex digest of the stored blob payload.
    pub sha256_hex: String,
    /// Uploader user identifier or email.
    pub uploaded_by: String,
    /// UTC upload timestamp.
    pub created_at: DateTime<Utc>,
}

impl BlobMetadata {
    /// Projects this metadata record into an [`AttachmentRef`].
    pub fn to_attachment_ref(&self) -> AttachmentRef {
        AttachmentRef {
            blob_id: self.blob_id.clone(),
            filename: self.filename.clone(),
            content_type: self.content_type.clone(),
            size_bytes: self.size_bytes,
            sha256_hex: self.sha256_hex.clone(),
        }
    }
}

/// Structured workspace channel message supporting threads, emoji reactions, file attachments,
/// `@mentions`, edit/soft-delete audit metadata, and validated [`InteractiveCard`] payloads.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ChannelMessage {
    /// Unique message identifier.
    pub id: String,
    /// Channel name or identifier (e.g., `"#ops-conference-rooms"` or `"dm-..."`).
    pub channel: String,
    /// Human or agent author display label (e.g., `"alice@example.com"`).
    pub author: String,
    /// Plain-text message body.
    pub body: String,
    /// UTC creation timestamp.
    pub created_at: DateTime<Utc>,
    /// Optional validated Agent-Native interactive card.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub card: Option<InteractiveCard>,
    /// Optional canonical author user identifier (e.g., `"user-alice"`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub author_id: Option<String>,
    /// Optional root message identifier when this message is a reply in a thread.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub thread_root_id: Option<String>,
    /// Total number of threaded replies attached to this message.
    #[serde(default)]
    pub reply_count: u32,
    /// Map of emoji reaction string to list of reacting user identifiers.
    #[serde(default)]
    pub reactions: BTreeMap<String, Vec<String>>,
    /// Content-addressed file attachments linked to this message.
    #[serde(default)]
    pub attachments: Vec<AttachmentRef>,
    /// Unique `@mention` handles extracted from `body`.
    #[serde(default)]
    pub mentions: Vec<String>,
    /// Optional UTC timestamp when this message was last edited or soft-deleted.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub edited_at: Option<DateTime<Utc>>,
    /// Soft-delete marker preserving thread and audit trail continuity.
    #[serde(default)]
    pub deleted: bool,
    /// Set of user identifiers who have read this message (author auto-inserted on creation).
    #[serde(default)]
    pub read_by: BTreeSet<String>,
}

/// Full input payload for posting a rich team messenger message via
/// [`crate::WorkspaceStore::post_message_full`].
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct PostMessageInput {
    /// Target channel name or ID (e.g., `"#general"` or `"dm-..."`).
    pub channel: String,
    /// Author display label or email.
    pub author: String,
    /// Optional canonical author user ID.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub author_id: Option<String>,
    /// Plain-text message content.
    #[serde(default)]
    pub body: String,
    /// Optional root message ID when posting a threaded reply.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub thread_root_id: Option<String>,
    /// Optional file attachments.
    #[serde(default)]
    pub attachments: Vec<AttachmentRef>,
    /// Optional validated Workgraph interactive card.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub card: Option<InteractiveCard>,
}

/// Normalizes a channel identifier or `#name` into a canonical lowercase lookup key.
pub fn normalize_channel_key(raw: &str) -> String {
    raw.trim().trim_start_matches('#').to_ascii_lowercase()
}

/// Formats a channel identifier into a display name (`#slug` for channels, unchanged for DMs).
pub fn format_channel_display_name(raw: &str, kind: ChannelKind) -> String {
    let trimmed = raw.trim();
    if kind == ChannelKind::Direct || trimmed.starts_with("dm-") || trimmed.starts_with('#') {
        trimmed.to_string()
    } else {
        format!("#{trimmed}")
    }
}

/// Extracts unique `@mention` handles from `body` in order of appearance while ignoring
/// email addresses (where `@` is immediately preceded by an alphanumeric character).
pub fn extract_mentions(body: &str) -> Vec<String> {
    let mut seen = BTreeSet::new();
    let mut out = Vec::new();
    let bytes = body.as_bytes();
    let mut idx = 0usize;

    while idx < bytes.len() {
        if bytes[idx] == b'@' {
            let preceded_by_word = idx > 0
                && (bytes[idx - 1].is_ascii_alphanumeric()
                    || bytes[idx - 1] == b'_'
                    || bytes[idx - 1] == b'.');
            if !preceded_by_word {
                let start = idx + 1;
                let mut end = start;
                while end < bytes.len()
                    && (bytes[end].is_ascii_alphanumeric()
                        || matches!(bytes[end], b'-' | b'_' | b'.'))
                {
                    end += 1;
                }
                let handle = body[start..end].trim_end_matches('.');
                if !handle.is_empty() && seen.insert(handle.to_ascii_lowercase()) {
                    out.push(handle.to_string());
                }
                idx = end;
                continue;
            }
        }
        idx += 1;
    }

    out
}

/// Paginates a chronological slice of [`ChannelMessage`]s backwards from an optional exclusive
/// `before_id` cursor.
///
/// - Clamps `limit` to `1..=MAX_MESSAGE_PAGE_LIMIT` (`1..=200`).
/// - Filters by `channel` (matching exact channel string or normalized `#slug`) when `Some`.
/// - Excludes threaded replies (`thread_root_id.is_some()`) when `top_level_only == true`.
/// - Returns `(page_in_chronological_order, next_cursor)` where `next_cursor` is the oldest
///   returned message ID iff strictly older matching messages remain before the returned page.
pub fn paginate_messages(
    messages: &[ChannelMessage],
    channel: Option<&str>,
    before_id: Option<&str>,
    limit: usize,
    top_level_only: bool,
) -> Result<(Vec<ChannelMessage>, Option<String>), WorkdeckError> {
    let page_limit = limit.clamp(1, MAX_MESSAGE_PAGE_LIMIT);
    let target_key = channel.map(normalize_channel_key);

    let filtered: Vec<&ChannelMessage> = messages
        .iter()
        .filter(|m| {
            if let (Some(ch), Some(ref key)) = (channel, &target_key) {
                if m.channel != ch && normalize_channel_key(&m.channel) != *key {
                    return false;
                }
            }
            !(top_level_only && m.thread_root_id.is_some())
        })
        .collect();

    let eligible = match before_id.map(str::trim).filter(|s| !s.is_empty()) {
        Some(cursor) => {
            let pos = filtered
                .iter()
                .position(|m| m.id == cursor)
                .ok_or_else(|| {
                    WorkdeckError::NotFound(format!("cursor message '{cursor}' not found"))
                })?;
            &filtered[..pos]
        }
        None => &filtered[..],
    };

    if eligible.is_empty() {
        return Ok((Vec::new(), None));
    }

    let start = eligible.len().saturating_sub(page_limit);
    let page: Vec<ChannelMessage> = eligible[start..].iter().map(|m| (*m).clone()).collect();
    let next_cursor = if start > 0 {
        page.first().map(|m| m.id.clone())
    } else {
        None
    };
    Ok((page, next_cursor))
}

/// Marks a [`ChannelMessage`] as read by `user_id` and returns the sorted list of reader IDs.
pub fn mark_message_read_on(
    message: &mut ChannelMessage,
    user_id: &str,
) -> Result<Vec<String>, WorkdeckError> {
    let trimmed = user_id.trim();
    if trimmed.is_empty() {
        return Err(WorkdeckError::InvalidInput(
            "reader user_id must not be empty".into(),
        ));
    }
    message.read_by.insert(trimmed.to_string());
    Ok(message.read_by.iter().cloned().collect())
}

//! Unified owner-scoped notification aggregation domain types.
//!
//! Aggregates actionable unread signals across OA approvals, due personal
//! reminders, pending `L1/L2` agent consent challenges, unread owner mailbox
//! messages, and unread channel `@mentions` while strictly enforcing owner and
//! channel-membership isolation without implicitly mutating read or approval state.

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};

/// Maximum number of notification items returned in a single [`NotificationFeed`].
pub const MAX_NOTIFICATION_ITEMS: usize = 50;

/// Category discriminator for a [`UnifiedNotificationItem`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum NotificationKind {
    /// Pending OA approval stage awaiting the owner's decision.
    Approval,
    /// Personal reminder that is due or overdue at the evaluation timestamp.
    Reminder,
    /// Pending `L1/L2` assistant/agent action awaiting explicit owner consent.
    AgentConsent,
    /// Unread message in the owner's enterprise mailbox inbox.
    Mail,
    /// Unread `@mention` in a workspace channel visible to the owner.
    Mention,
}

/// Visual severity indicator for a [`UnifiedNotificationItem`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum NotificationSeverity {
    /// Informational unread item (e.g. unread mail).
    Info,
    /// Timely action recommended (e.g. due reminder, `L1` consent, or `@mention`).
    Warn,
    /// High-priority owner decision required (e.g. OA approval, `L2` consent, or overdue reminder).
    Urgent,
}

/// Single owner-scoped actionable notification entry inside [`NotificationFeed`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct UnifiedNotificationItem {
    /// Stable deterministic identifier for this notification item.
    pub id: String,
    /// Notification source category (`approval`, `reminder`, `agent_consent`, `mail`, `mention`).
    pub kind: NotificationKind,
    /// Concise human-readable title.
    pub title: String,
    /// Secondary context line (sender, stage, channel excerpt, or risk tier).
    pub subtitle: String,
    /// Target UI route view name (e.g. `"approvals"`, `"today"`, `"mail"`, `"messenger"`).
    pub target_view: String,
    /// Target entity identifier within `target_view`.
    pub target_id: String,
    /// Visual priority (`info`, `warn`, `urgent`).
    pub severity: NotificationSeverity,
    /// UTC timestamp used for newest-first feed ordering.
    pub created_at: DateTime<Utc>,
    /// Unread state (always `true` for actionable unread entries; reading the feed never clears it).
    pub unread: bool,
}

/// Per-category unread notification totals inside [`NotificationFeed`].
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct NotificationCounts {
    /// Pending OA approvals awaiting the owner's active stage decision.
    pub approvals: usize,
    /// Due or overdue personal reminders belonging to the owner.
    pub reminders: usize,
    /// Pending `L1/L2` assistant/agent consent proposals belonging to the owner.
    pub agent_consents: usize,
    /// Unread messages in the owner's mailbox inbox.
    pub unread_mail: usize,
    /// Unread `@mentions` targeting the owner inside channels visible to the owner.
    pub mentions: usize,
}

/// Owner-scoped unified notification feed returned by [`crate::WorkdeckState::list_notifications`].
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct NotificationFeed {
    /// Total unread notifications across all five categories.
    pub total_unread: usize,
    /// Per-category unread counts.
    pub counts: NotificationCounts,
    /// Newest-first actionable notification items (capped at [`MAX_NOTIFICATION_ITEMS`] = 50).
    pub items: Vec<UnifiedNotificationItem>,
}

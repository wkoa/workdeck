//! Calendar scheduling, attendee RSVPs, smart conference room panel conflict checking,
//! and WebRTC meeting room codes.

use chrono::{DateTime, Utc};
use rand::RngCore;
use serde::{Deserialize, Serialize};

/// Attendee RSVP response status for a [`CalendarEvent`].
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RsvpStatus {
    /// Attendee has been invited and has not yet responded.
    #[default]
    Invited,
    /// Attendee accepted the invitation.
    Accepted,
    /// Attendee declined the invitation.
    Declined,
    /// Attendee tentatively accepted the invitation.
    Tentative,
}

/// Attendee RSVP record attached to a [`CalendarEvent`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AttendeeRsvp {
    /// User identifier or email of the invited participant.
    pub user_id: String,
    /// Current RSVP status.
    pub status: RsvpStatus,
}

/// Scheduled meeting event optionally bound to a physical Android conference panel
/// (`room_panel_id`) and a WebRTC `meeting_room_code`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CalendarEvent {
    /// Unique event identifier.
    pub id: String,
    /// Meeting title.
    pub title: String,
    /// Agenda or meeting notes.
    pub description: String,
    /// Organizer user identifier or email.
    pub organizer_id: String,
    /// Invited participants and their RSVP statuses.
    #[serde(default)]
    pub attendees: Vec<AttendeeRsvp>,
    /// Inclusive UTC start timestamp.
    pub start_at: DateTime<Utc>,
    /// Exclusive UTC end timestamp (always strictly greater than `start_at`).
    pub end_at: DateTime<Utc>,
    /// Optional conference room Android panel identifier (e.g., `"panel-room-301"`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub room_panel_id: Option<String>,
    /// Joinable WebRTC meeting room code (e.g., `"MTG-482-915"`).
    pub meeting_room_code: String,
    /// UTC creation timestamp.
    pub created_at: DateTime<Utc>,
}

impl CalendarEvent {
    /// Returns `true` if this event's half-open interval `[start_at, end_at)` overlaps
    /// `[other_start, other_end)`.
    pub fn overlaps(&self, other_start: DateTime<Utc>, other_end: DateTime<Utc>) -> bool {
        self.start_at < other_end && other_start < self.end_at
    }

    /// Returns `true` if this event is actively in progress at `now` (`start_at <= now < end_at`).
    pub fn is_active_at(&self, now: DateTime<Utc>) -> bool {
        self.start_at <= now && now < self.end_at
    }
}

/// Input payload for creating a [`CalendarEvent`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CreateCalendarEventInput {
    /// Non-empty meeting title.
    pub title: String,
    /// Optional meeting agenda or description.
    #[serde(default)]
    pub description: String,
    /// Organizer user identifier or email.
    pub organizer_id: String,
    /// List of attendee user identifiers or emails.
    #[serde(default)]
    pub attendee_ids: Vec<String>,
    /// Inclusive UTC start timestamp.
    pub start_at: DateTime<Utc>,
    /// Exclusive UTC end timestamp (must be strictly after `start_at`).
    pub end_at: DateTime<Utc>,
    /// Optional conference room Android panel ID for overlap-checked room booking.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub room_panel_id: Option<String>,
    /// Optional explicit meeting room code; generated automatically when omitted.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub meeting_room_code: Option<String>,
}

/// Partial update payload for modifying an existing [`CalendarEvent`].
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct CalendarEventUpdate {
    /// Optional replacement meeting title (must be non-empty when provided).
    #[serde(default)]
    pub title: Option<String>,
    /// Optional replacement meeting agenda or description.
    #[serde(default)]
    pub description: Option<String>,
    /// Optional replacement inclusive UTC start timestamp.
    #[serde(default)]
    pub start_at: Option<DateTime<Utc>>,
    /// Optional replacement exclusive UTC end timestamp (must remain strictly after `start_at`).
    #[serde(default)]
    pub end_at: Option<DateTime<Utc>>,
    /// Optional replacement conference room panel ID (`Some(Some(id))` binds; `Some(None)` clears).
    #[serde(default)]
    pub room_panel_id: Option<Option<String>>,
}

/// Generates a human-friendly WebRTC meeting room code (e.g., `"MTG-482-915"`) using OS randomness.
pub fn generate_meeting_room_code() -> String {
    let mut bytes = [0u8; 4];
    rand::rngs::OsRng.fill_bytes(&mut bytes);
    let raw = u32::from_be_bytes(bytes) % 1_000_000;
    let hi = raw / 1_000;
    let lo = raw % 1_000;
    format!("MTG-{hi:03}-{lo:03}")
}

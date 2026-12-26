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

fn escape_ics_text(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    let mut chars = raw.chars().peekable();
    while let Some(ch) = chars.next() {
        match ch {
            '\\' => out.push_str("\\\\"),
            ';' => out.push_str("\\;"),
            ',' => out.push_str("\\,"),
            '\r' => {
                if chars.peek() == Some(&'\n') {
                    let _ = chars.next();
                }
                out.push_str("\\n");
            }
            '\n' => out.push_str("\\n"),
            c if c.is_control() => {}
            other => out.push(other),
        }
    }
    out
}

/// Encodes raw `event_id` UTF-8 bytes into a strictly injective, lossless RFC 5545 `UID`:
/// - RFC-safe ASCII `[A-Za-z0-9._-]` bytes pass through literally.
/// - Every other byte (including `~`, `:`, whitespace, control chars, and multibyte UTF-8 bytes)
///   is escaped as `~xx` lowercase two-digit hex.
/// - The empty string encodes uniquely as `~@workdeck.example` (never colliding with `"~"`,
///   which encodes as `~7e@workdeck.example`).
fn build_injective_ics_uid(event_id: &str) -> String {
    if event_id.is_empty() {
        return "~@workdeck.example".to_owned();
    }
    let mut encoded = String::with_capacity(event_id.len() + 17);
    for &byte in event_id.as_bytes() {
        if byte.is_ascii_alphanumeric() || matches!(byte, b'.' | b'_' | b'-') {
            encoded.push(char::from(byte));
        } else {
            const HEX: &[u8; 16] = b"0123456789abcdef";
            encoded.push('~');
            encoded.push(char::from(HEX[usize::from(byte >> 4)]));
            encoded.push(char::from(HEX[usize::from(byte & 0x0f)]));
        }
    }
    encoded.push_str("@workdeck.example");
    encoded
}

/// Folds a single RFC 5545 content line so every resulting line is at most 75 UTF-8
/// octets long, splitting strictly on valid UTF-8 character boundaries with `\r\n `
/// continuation lines.
fn fold_ics_line(line: &str) -> String {
    const MAX_OCTETS: usize = 75;
    if line.len() <= MAX_OCTETS {
        return line.to_owned();
    }
    let mut out = String::with_capacity(line.len() + (line.len() / 74) * 3);
    let mut current_octets = 0usize;
    let mut min_prefix_octets = 0usize;

    for ch in line.chars() {
        let ch_len = ch.len_utf8();
        if current_octets + ch_len > MAX_OCTETS && current_octets > min_prefix_octets {
            out.push_str("\r\n ");
            current_octets = 1;
            min_prefix_octets = 1;
        }
        out.push(ch);
        current_octets += ch_len;
    }
    out
}

/// Exports a slice of [`CalendarEvent`] records as a standards-compliant RFC 5545
/// `VCALENDAR` (`.ics`) snapshot with CRLF (`\r\n`) line endings, 75-octet UTF-8-safe
/// line folding, strict RFC 5545 escaping (`\\`, `,`, `;`, `\n`, stripping raw
/// control/CR/LF characters to prevent header/property injection), reversible
/// mathematically injective `UID`s, and UTC `DTSTAMP`/`DTSTART`/`DTEND`.
pub fn export_calendar_ics(events: &[CalendarEvent]) -> String {
    let mut ordered: Vec<&CalendarEvent> = events.iter().collect();
    ordered.sort_by(|a, b| a.start_at.cmp(&b.start_at).then_with(|| a.id.cmp(&b.id)));

    let mut lines = vec![
        "BEGIN:VCALENDAR".to_owned(),
        "VERSION:2.0".to_owned(),
        "PRODID:-//Workdeck//Enterprise Calendar//EN".to_owned(),
        "CALSCALE:GREGORIAN".to_owned(),
        "X-WR-CALNAME:Workdeck Calendar".to_owned(),
    ];

    for event in ordered {
        let uid = build_injective_ics_uid(&event.id);
        let dtstamp = event.created_at.format("%Y%m%dT%H%M%SZ");
        let dtstart = event.start_at.format("%Y%m%dT%H%M%SZ");
        let dtend = event.end_at.format("%Y%m%dT%H%M%SZ");
        let description = if event.description.trim().is_empty() {
            format!("Workdeck Meeting Room Code: {}", event.meeting_room_code)
        } else {
            format!(
                "{}\nWorkdeck Meeting Room Code: {}",
                event.description.trim(),
                event.meeting_room_code
            )
        };

        lines.push("BEGIN:VEVENT".to_owned());
        lines.push(format!("UID:{uid}"));
        lines.push(format!("DTSTAMP:{dtstamp}"));
        lines.push(format!("DTSTART:{dtstart}"));
        lines.push(format!("DTEND:{dtend}"));
        lines.push(format!("SUMMARY:{}", escape_ics_text(&event.title)));
        lines.push(format!("DESCRIPTION:{}", escape_ics_text(&description)));
        if let Some(ref room) = event.room_panel_id {
            if !room.trim().is_empty() {
                lines.push(format!("LOCATION:{}", escape_ics_text(room)));
            }
        }
        lines.push("STATUS:CONFIRMED".to_owned());
        lines.push("END:VEVENT".to_owned());
    }

    lines.push("END:VCALENDAR".to_owned());
    let folded: Vec<String> = lines.iter().map(|l| fold_ics_line(l)).collect();
    let mut out = folded.join("\r\n");
    out.push_str("\r\n");
    out
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;

    use super::*;
    use chrono::Duration;

    fn decode_ics_uid(uid: &str) -> Result<String, String> {
        let local = uid
            .strip_suffix("@workdeck.example")
            .ok_or_else(|| format!("missing @workdeck.example suffix in '{uid}'"))?;
        if local == "~" {
            return Ok(String::new());
        }
        let bytes = local.as_bytes();
        let mut decoded = Vec::with_capacity(bytes.len());
        let mut idx = 0usize;
        while idx < bytes.len() {
            if bytes[idx] == b'~' {
                if idx + 2 >= bytes.len() {
                    return Err(format!("truncated ~XX escape in '{uid}'"));
                }
                let hi = (bytes[idx + 1] as char)
                    .to_digit(16)
                    .ok_or_else(|| format!("invalid hex escape in '{uid}'"))?;
                let lo = (bytes[idx + 2] as char)
                    .to_digit(16)
                    .ok_or_else(|| format!("invalid hex escape in '{uid}'"))?;
                decoded.push(((hi << 4) | lo) as u8);
                idx += 3;
            } else {
                decoded.push(bytes[idx]);
                idx += 1;
            }
        }
        String::from_utf8(decoded).map_err(|e| format!("invalid UTF-8 decoded from '{uid}': {e}"))
    }

    #[test]
    fn export_calendar_ics_escapes_specials_omits_method_and_blocks_crlf_injection(
    ) -> Result<(), Box<dyn std::error::Error>> {
        let now = DateTime::parse_from_rfc3339("2026-12-25T10:00:00Z")?.with_timezone(&Utc);
        let ev = CalendarEvent {
            id: "evt-1\r\nSUMMARY:INJECTED".into(),
            title: "Q1 Review, Sync; Plan\\Alpha\r\nX-EVIL:1".into(),
            description: "Line 1\nLine 2; comma, slash\\end".into(),
            organizer_id: "alice@example.com".into(),
            attendees: Vec::new(),
            start_at: now,
            end_at: now + Duration::hours(1),
            room_panel_id: Some("Room 301; Wing A, Floor 3\r\nBEGIN:VEVENT".into()),
            meeting_room_code: "MTG-123-456".into(),
            created_at: now - Duration::minutes(15),
        };

        let ics = export_calendar_ics(&[ev]);
        assert!(ics.ends_with("\r\n"));
        // Every LF must be preceded by CR (strict CRLF line endings).
        let stripped = ics.replace("\r\n", "");
        assert!(!stripped.contains('\n'));
        assert!(!stripped.contains('\r'));
        // Every physical folded line must be <= 75 UTF-8 octets.
        for physical in ics.split("\r\n") {
            assert!(
                physical.len() <= 75,
                "ICS line exceeded 75 octets ({} bytes): {physical}",
                physical.len()
            );
        }

        // Unfold RFC 5545 continuation lines and verify independent hand-written expectations.
        let unfolded = ics.replace("\r\n ", "");
        assert!(!unfolded.contains("METHOD:"));
        assert!(!unfolded.contains("\r\nX-EVIL:1"));
        assert!(!unfolded.contains("\r\nSUMMARY:INJECTED"));
        assert_eq!(unfolded.matches("\r\nBEGIN:VEVENT\r\n").count(), 1);
        assert!(unfolded.contains("UID:evt-1~0d~0aSUMMARY~3aINJECTED@workdeck.example\r\n"));
        assert_eq!(
            decode_ics_uid("evt-1~0d~0aSUMMARY~3aINJECTED@workdeck.example")?,
            "evt-1\r\nSUMMARY:INJECTED"
        );
        assert!(unfolded.contains("DTSTAMP:20261225T094500Z\r\n"));
        assert!(unfolded.contains("DTSTART:20261225T100000Z\r\n"));
        assert!(unfolded.contains("DTEND:20261225T110000Z\r\n"));
        assert!(unfolded.contains("SUMMARY:Q1 Review\\, Sync\\; Plan\\\\Alpha\\nX-EVIL:1\r\n"));
        assert!(unfolded.contains(
            "DESCRIPTION:Line 1\\nLine 2\\; comma\\, slash\\\\end\\nWorkdeck Meeting Room Code: MTG-123-456\r\n"
        ));
        assert!(unfolded.contains("LOCATION:Room 301\\; Wing A\\, Floor 3\\nBEGIN:VEVENT\r\n"));
        Ok(())
    }

    #[test]
    fn export_calendar_ics_uids_roundtrip_injectively_and_folding_handles_boundaries_and_4byte_utf8(
    ) -> Result<(), Box<dyn std::error::Error>> {
        // Independent exact-boundary folding tests (74, 75, 76, 149, 150 octets + 4-byte emoji).
        let line_74 = "a".repeat(74);
        assert_eq!(fold_ics_line(&line_74), line_74);

        let line_75 = "b".repeat(75);
        assert_eq!(fold_ics_line(&line_75), line_75);

        let line_76 = format!("{}Z", "c".repeat(75));
        let folded_76 = fold_ics_line(&line_76);
        assert_eq!(folded_76, format!("{}\r\n Z", "c".repeat(75)));
        assert_eq!(folded_76.replace("\r\n ", ""), line_76);

        let line_149 = format!("{}{}", "d".repeat(75), "e".repeat(74));
        let folded_149 = fold_ics_line(&line_149);
        assert_eq!(folded_149.split("\r\n").count(), 2);
        assert_eq!(folded_149.replace("\r\n ", ""), line_149);

        let line_150 = format!("{}{}X", "d".repeat(75), "e".repeat(74));
        let folded_150 = fold_ics_line(&line_150);
        let parts_150: Vec<&str> = folded_150.split("\r\n").collect();
        assert_eq!(parts_150.len(), 3);
        assert_eq!(parts_150[0].len(), 75);
        assert_eq!(parts_150[1].len(), 75);
        assert_eq!(parts_150[2], " X");
        assert_eq!(folded_150.replace("\r\n ", ""), line_150);

        // 4-byte UTF-8 emoji `🚀` straddling the 75-octet boundary (73 ASCII + 4 = 77 bytes).
        let emoji_boundary = format!("{}🚀end", "x".repeat(73));
        let folded_emoji = fold_ics_line(&emoji_boundary);
        let emoji_parts: Vec<&str> = folded_emoji.split("\r\n").collect();
        assert_eq!(emoji_parts.len(), 2);
        assert_eq!(emoji_parts[0], "x".repeat(73));
        assert_eq!(emoji_parts[1], " 🚀end");
        assert!(emoji_parts.iter().all(|p| p.len() <= 75));
        assert_eq!(folded_emoji.replace("\r\n ", ""), emoji_boundary);

        // Independent exact UID expectations + lossless bijection across tricky IDs.
        let now = DateTime::parse_from_rfc3339("2026-12-25T10:00:00Z")?.with_timezone(&Utc);
        let long_id = format!("{}🚀", "long-event-id-".repeat(8));
        let cases: Vec<(&str, Option<&str>)> = vec![
            ("", Some("~@workdeck.example")),
            ("~", Some("~7e@workdeck.example")),
            ("~3a", Some("~7e3a@workdeck.example")),
            ("ab", Some("ab@workdeck.example")),
            ("a:b", Some("a~3ab@workdeck.example")),
            ("prefix:1", Some("prefix~3a1@workdeck.example")),
            ("prefix/1", Some("prefix~2f1@workdeck.example")),
            ("prefix 1", Some("prefix~201@workdeck.example")),
            ("🚀", Some("~f0~9f~9a~80@workdeck.example")),
            ("会议-🚀-Ω", None),
            (long_id.as_str(), None),
        ];

        let mut events = Vec::with_capacity(cases.len());
        for (idx, (id, _)) in cases.iter().enumerate() {
            events.push(CalendarEvent {
                id: (*id).to_owned(),
                title: format!(
                    "会议 #{idx} 🚀 长期自治工程治理架构评审、逗号,分号;反斜杠\\与超长英文_Workdeck_V4_2026"
                ),
                description: "🚀 详细议程：验证 RFC 5545 75 字节 UTF-8 折叠边界。".repeat(3),
                organizer_id: "alice@example.com".into(),
                attendees: Vec::new(),
                start_at: now + Duration::hours(idx as i64),
                end_at: now + Duration::hours(idx as i64 + 1),
                room_panel_id: None,
                meeting_room_code: format!("MTG-100-{idx:03}"),
                created_at: now,
            });
        }

        let ics = export_calendar_ics(&events);
        for physical in ics.split("\r\n") {
            assert!(
                physical.len() <= 75,
                "folded line exceeded 75 bytes ({}): {physical}",
                physical.len()
            );
        }
        assert!(ics.contains("\r\n "));

        let unfolded = ics.replace("\r\n ", "");
        let emitted_uids: Vec<&str> = unfolded
            .split("\r\n")
            .filter_map(|line| line.strip_prefix("UID:"))
            .collect();
        assert_eq!(emitted_uids.len(), cases.len());

        // Every emitted UID must be strictly distinct and losslessly decode back to its original ID.
        let unique_uids: BTreeSet<&str> = emitted_uids.iter().copied().collect();
        assert_eq!(unique_uids.len(), cases.len());

        for ((raw_id, expected_uid), emitted_uid) in cases.iter().zip(emitted_uids.iter()) {
            if let Some(exact) = expected_uid {
                assert_eq!(emitted_uid, exact);
            }
            assert_eq!(decode_ics_uid(emitted_uid)?, *raw_id);
        }
        Ok(())
    }
}

//! Personal Assistant powered by local loopback oMLX, reminders lifecycle,
//! daily briefing records, and owner-local goal binding verification.

use std::collections::BTreeSet;
use std::path::{Component, Path};

use chrono::{DateTime, Duration, NaiveDate, Utc};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use super::opc_crm::{validate_currency_code, CashflowCategory, CashflowKind};
use super::{absent, conflict, field, invalid, Desk, LoadedGoalState, LocalGoalKey, Result};

/// Maximum number of recent [`AssistantRun`] records retained per owner desk.
pub const MAX_ASSISTANT_RUNS: usize = 100;

/// Maximum number of [`Reminder`] records stored per owner desk.
pub const MAX_REMINDERS: usize = 500;

/// Maximum number of recent [`DailyBriefingRecord`] snapshots retained per owner desk.
pub const MAX_BRIEFINGS: usize = 60;

const DEFAULT_OMLX_BASE_URL: &str = "http://127.0.0.1:8000";
const DEFAULT_OMLX_MAX_TOKENS: u32 = 1024;
const MIN_OMLX_MAX_TOKENS: u32 = 128;
const MAX_OMLX_MAX_TOKENS: u32 = 4096;
const DEFAULT_OMLX_TEMPERATURE_PCT: u8 = 20;
const MAX_PROPOSED_ACTIONS_PER_RUN: usize = 25;

fn default_omlx_enabled() -> bool {
    true
}

fn default_omlx_base_url() -> String {
    DEFAULT_OMLX_BASE_URL.to_owned()
}

fn default_omlx_max_tokens() -> u32 {
    DEFAULT_OMLX_MAX_TOKENS
}

fn default_omlx_temperature_pct() -> u8 {
    DEFAULT_OMLX_TEMPERATURE_PCT
}

fn default_kanban_priority() -> String {
    "medium".to_owned()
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

/// Local loopback oMLX inference configuration for the Personal Assistant.
///
/// API keys are strictly NEVER stored in [`OmlxConfig`]. Only loopback HTTP
/// endpoints (`127.0.0.1`, `localhost`, or `[::1]`) with an explicit port are
/// accepted.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct OmlxConfig {
    /// Whether local oMLX inference is enabled for personal assistant tasks.
    #[serde(default = "default_omlx_enabled")]
    pub enabled: bool,
    /// Loopback-only oMLX HTTP base URL (default: `"http://127.0.0.1:8000"`).
    #[serde(default = "default_omlx_base_url")]
    pub base_url: String,
    /// Preferred model identifier (empty means auto-pick first discovered model from `/v1/models`).
    #[serde(default)]
    pub model: String,
    /// Maximum completion tokens per assistant run (`128..=4096`, default `1024`).
    #[serde(default = "default_omlx_max_tokens")]
    pub max_tokens: u32,
    /// Sampling temperature expressed as an integer percentage (`0..=100`, default `20` = `0.20`).
    #[serde(default = "default_omlx_temperature_pct")]
    pub temperature_pct: u8,
    /// Optional absolute filesystem path to local oMLX `settings.json` (never stores API keys).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub settings_path: Option<String>,
}

impl Default for OmlxConfig {
    fn default() -> Self {
        Self {
            enabled: default_omlx_enabled(),
            base_url: default_omlx_base_url(),
            model: String::new(),
            max_tokens: default_omlx_max_tokens(),
            temperature_pct: default_omlx_temperature_pct(),
            settings_path: None,
        }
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

    /// Converts `temperature_pct` (`0..=100`) into a floating-point sampling temperature (`0.0..=1.0`).
    pub fn temperature(&self) -> f32 {
        f32::from(self.temperature_pct) / 100.0
    }

    /// Strictly validates loopback-only oMLX transport, path safety, and inference bounds.
    ///
    /// Enforces:
    /// - `base_url` MUST be `http://127.0.0.1:<port>`, `http://localhost:<port>`,
    ///   or `http://[::1]:<port>` (optionally followed by a clean path such as `/v1`).
    /// - Rejects remote hosts, non-`http` schemes, missing/zero ports, credentials (`@`),
    ///   control characters, whitespace, query/fragment injection, and path traversal (`..`, `%`, `\`).
    /// - `max_tokens` in `128..=4096`, `temperature_pct` in `0..=100`.
    /// - Optional `settings_path` must be an absolute path without control characters or `..` components.
    pub fn validate(&self) -> Result<()> {
        validate_omlx_loopback_url(&self.base_url)?;

        if !(MIN_OMLX_MAX_TOKENS..=MAX_OMLX_MAX_TOKENS).contains(&self.max_tokens) {
            return Err(invalid("oMLX max_tokens must be between 128 and 4096"));
        }
        if self.temperature_pct > 100 {
            return Err(invalid("oMLX temperature_pct must be between 0 and 100"));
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

        Ok(())
    }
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

    if !path.is_empty() {
        if path.contains("..") {
            return Err(invalid("oMLX base_url must not contain path traversal"));
        }
        for segment in path.split('/') {
            if segment == "." || segment == ".." {
                return Err(invalid(
                    "oMLX base_url must not contain relative path segments",
                ));
            }
            if !segment.is_empty()
                && !segment
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.'))
            {
                return Err(invalid("oMLX base_url contains invalid path characters"));
            }
        }
    }

    Ok(())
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
/// document saves, mail drafts, Kanban tasks, and OPC cashflow entries are
/// classified as `"L2"` requiring explicit human approval.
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
}

impl ProposedActionKind {
    /// Returns the mandatory Cordon-aligned risk tier label (`"L1"` or `"L2"`).
    pub const fn risk_tier(&self) -> &'static str {
        match self {
            Self::CreateReminder { .. } => "L1",
            Self::SaveDoc { .. }
            | Self::CreateMailDraft { .. }
            | Self::CreateKanbanTask { .. }
            | Self::RecordOpcCashflow { .. } => "L2",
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
    if record.generated_by != "deterministic" && !record.generated_by.starts_with("omlx:") {
        return Err(invalid(
            "briefing generated_by must be 'deterministic' or 'omlx:<model>'",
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
        // Default config is valid.
        let default_cfg = OmlxConfig::default();
        assert!(default_cfg.enabled);
        assert_eq!(default_cfg.base_url, "http://127.0.0.1:8000");
        assert_eq!(default_cfg.model, "");
        assert_eq!(default_cfg.max_tokens, 1024);
        assert_eq!(default_cfg.temperature_pct, 20);
        assert!(default_cfg.settings_path.is_none());
        default_cfg.validate()?;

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

        // Rejected URLs: remote, HTTPS, TEST-NET, credentials, control chars, traversal, zero/missing port.
        for invalid_url in [
            "https://api.openai.com",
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

        // Bounds checks on max_tokens, temperature_pct, and settings_path.
        assert!(OmlxConfig {
            max_tokens: 127,
            ..OmlxConfig::default()
        }
        .validate()
        .is_err());
        assert!(OmlxConfig {
            max_tokens: 4097,
            ..OmlxConfig::default()
        }
        .validate()
        .is_err());
        assert!(OmlxConfig {
            temperature_pct: 101,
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
}

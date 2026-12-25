//! V4.0 Charter-aligned multi-turn Conversational Agent Thread runtime domain:
//! append-only SHA-256 hash-chained event logs, hard turn/tool-call ceilings,
//! six owner-scoped `Cordon L0ReadOnly` workspace tools, inline `L1/L2` consent
//! challenge linkage, and deterministic exportable evidence receipts.

use std::collections::BTreeSet;

use chrono::{DateTime, Utc};
use cordon_core::canonical_json_digest;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use uuid::Uuid;

use super::assistant::{
    AssistantContextRefs, AssistantRun, AssistantTaskKind, ProposedActionKind,
    ProposedActionStatus, ProposedAssistantAction, ReminderStatus,
};
use super::{absent, conflict, invalid, Desk, LocalGoalKey, Result};
use crate::webhooks::sha256_hex;
use crate::{TaskStatus, WorkdeckError, WorkdeckState};

/// Genesis `prev_hash` for the first event in every [`AgentThread`].
pub const AGENT_THREAD_GENESIS_HASH: &str = "genesis";

/// Maximum number of retained [`AgentThread`] histories per owner desk.
pub const MAX_AGENT_THREADS: usize = 60;

/// Maximum number of hash-chained [`AgentThreadEvent`] records per thread.
pub const MAX_AGENT_THREAD_EVENTS: usize = 400;

/// Schema version of exported [`ThreadReceiptBundle`] records.
pub const THREAD_RECEIPT_SCHEMA_VERSION: u32 = 1;

const MAX_THREAD_TITLE_CHARS: usize = 200;
const MAX_TOOL_RESULT_ITEMS: usize = 20;

/// Lifecycle state of a multi-turn [`AgentThread`].
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AgentThreadStatus {
    /// Ready for user turns and L0 tool iteration.
    #[default]
    Active,
    /// Suspended awaiting explicit owner `L1/L2` approval or rejection of a proposed action.
    AwaitingConsent,
    /// Closed by owner after completing the objective.
    Completed,
    /// Halted due to budget exhaustion, goal withdrawal, or rollback detection.
    Halted,
}

/// Hard per-thread execution budget enforcing Charter Article 3 ("代价谁承担").
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AgentTurnBudget {
    /// Maximum user/assistant turns allowed in this thread (`1..=100`, default `24`).
    #[serde(default = "default_max_turns")]
    pub max_turns: u16,
    /// Number of turns already executed in this thread.
    #[serde(default)]
    pub used_turns: u16,
    /// Maximum L0 tool calls allowed across this thread (`1..=120`, default `24`).
    #[serde(default = "default_max_tool_calls")]
    pub max_tool_calls: u16,
    /// Number of L0 tool calls already executed in this thread.
    #[serde(default)]
    pub used_tool_calls: u16,
}

fn default_max_turns() -> u16 {
    24
}

fn default_max_tool_calls() -> u16 {
    24
}

impl Default for AgentTurnBudget {
    fn default() -> Self {
        Self {
            max_turns: default_max_turns(),
            used_turns: 0,
            max_tool_calls: default_max_tool_calls(),
            used_tool_calls: 0,
        }
    }
}

impl AgentTurnBudget {
    /// Validates budget bounds (`max_turns` in `1..=100`, `max_tool_calls` in `1..=120`,
    /// and usage counters within their ceilings).
    pub fn validate(&self) -> Result<()> {
        if !(1..=100).contains(&self.max_turns) {
            return Err(invalid("agent thread max_turns must be between 1 and 100"));
        }
        if !(1..=120).contains(&self.max_tool_calls) {
            return Err(invalid(
                "agent thread max_tool_calls must be between 1 and 120",
            ));
        }
        if self.used_turns > self.max_turns {
            return Err(conflict("agent thread turn budget exceeded"));
        }
        if self.used_tool_calls > self.max_tool_calls {
            return Err(conflict("agent thread tool-call budget exceeded"));
        }
        Ok(())
    }

    /// Remaining tool-call capacity in this thread.
    pub fn remaining_tool_calls(&self) -> u16 {
        self.max_tool_calls.saturating_sub(self.used_tool_calls)
    }

    /// Remaining turn capacity in this thread.
    pub fn remaining_turns(&self) -> u16 {
        self.max_turns.saturating_sub(self.used_turns)
    }
}

/// Discriminated payload recorded inside a hash-chained [`AgentThreadEvent`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum AgentEventKind {
    /// Owner prompt submitted to start or continue a turn.
    UserMessage {
        text: String,
        context_digest: String,
    },
    /// Assistant response synthesized by local oMLX, OpenAI-compatible provider, or offline fallback.
    AssistantReply {
        content: String,
        provider_label: String,
        model: String,
        follow_provider_defaults: bool,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        prompt_tokens: Option<u32>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        completion_tokens: Option<u32>,
        /// Always Charter-honest (e.g. `"unknown_local_power_hardware"` or
        /// `"unknown_unbilled_external"` — never claims zero total cost).
        cost_status: String,
    },
    /// Model requested execution of a Cordon-classified tool (`L0ReadOnly` / `L1` / `L2`).
    ToolCallRequested {
        call_id: String,
        tool_name: String,
        risk_tier: String,
        arguments: Value,
        args_digest: String,
    },
    /// Deterministic digested result returned by an executed L0 read tool or approved L1/L2 action.
    ToolResult {
        call_id: String,
        tool_name: String,
        risk_tier: String,
        ok: bool,
        summary: String,
        result_digest: String,
        item_count: usize,
    },
    /// Suspended or resolved `L1/L2` human consent challenge bound to a [`ProposedAssistantAction`].
    ConsentChallenge {
        call_id: String,
        run_id: Uuid,
        action_id: Uuid,
        title: String,
        risk_tier: String,
        status: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        note: Option<String>,
    },
    /// Verification record for an optional `G0–G5` goal chain binding against `--authority-dir`.
    GoalCheck {
        goal_key: LocalGoalKey,
        trust_state: String,
        passed: bool,
        detail: String,
    },
    /// Summary marker closing a single assistant turn.
    TurnCompleted {
        turn_index: u16,
        tool_calls_used: u16,
        fallback_deterministic: bool,
        latency_ms: u64,
    },
}

/// Single tamper-evident SHA-256 hash-chained event within an [`AgentThread`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AgentThreadEvent {
    /// 1-indexed monotonic sequence number.
    pub seq: u64,
    /// Unique event identifier.
    pub id: String,
    /// UTC event creation timestamp.
    pub timestamp: DateTime<Utc>,
    /// SHA-256 hex digest of the preceding event (`"genesis"` for `seq == 1`).
    pub prev_hash: String,
    /// Deterministic SHA-256 hex digest over `(seq, id, timestamp, prev_hash, kind)`.
    pub event_hash: String,
    /// Structured event payload.
    pub kind: AgentEventKind,
}

/// Computes the deterministic SHA-256 hash for an [`AgentThreadEvent`].
pub fn compute_agent_event_hash(
    seq: u64,
    id: &str,
    timestamp: DateTime<Utc>,
    prev_hash: &str,
    kind: &AgentEventKind,
) -> Result<String> {
    let payload = json!({
        "seq": seq,
        "id": id,
        "timestamp": timestamp.to_rfc3339(),
        "prev_hash": prev_hash,
        "kind": kind,
    });
    canonical_json_digest(&payload)
        .map_err(|err| invalid(&format!("failed to digest agent thread event: {err}")))
}

/// Persistent multi-turn Agent Thread owned by a single workspace user.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AgentThread {
    /// Unique thread identifier (`ath-<uuid>`).
    pub id: String,
    /// Owning user identifier (strictly isolated per owner).
    pub owner: String,
    /// Human-readable thread title.
    pub title: String,
    /// Optional bound `G0–G5` owner-local goal key ("目标谁定义").
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub goal_key: Option<LocalGoalKey>,
    /// Current lifecycle status.
    #[serde(default)]
    pub status: AgentThreadStatus,
    /// Hard turn and tool-call execution ceilings ("代价谁承担").
    #[serde(default)]
    pub budget: AgentTurnBudget,
    /// Append-only SHA-256 hash-chained event log ("错了谁发现").
    #[serde(default)]
    pub events: Vec<AgentThreadEvent>,
    /// Latest event SHA-256 hash (`"genesis"` when empty).
    #[serde(default = "default_event_head")]
    pub event_head: String,
    /// UTC creation timestamp.
    pub created_at: DateTime<Utc>,
    /// UTC last modification timestamp.
    pub updated_at: DateTime<Utc>,
}

fn default_event_head() -> String {
    AGENT_THREAD_GENESIS_HASH.to_owned()
}

/// Lightweight list projection of an [`AgentThread`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AgentThreadSummary {
    pub id: String,
    pub title: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub goal_key: Option<LocalGoalKey>,
    pub status: AgentThreadStatus,
    pub budget: AgentTurnBudget,
    pub event_count: usize,
    pub event_head: String,
    pub chain_valid: bool,
    pub pending_consent_count: usize,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

/// Six owner-scoped `Cordon L0ReadOnly` tools callable iteratively by the Agent Thread runtime.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum L0AgentToolKind {
    /// Search private inbox notes and learned categories (`personal.search_notes`).
    PersonalSearchNotes,
    /// Inspect private personal tasks and active OPC rounds (`personal.list_tasks`).
    PersonalListTasks,
    /// Inspect OPC CRM deals and self-recorded cashflow summary (`personal.opc_overview`).
    PersonalOpcOverview,
    /// Inspect pending/due personal reminders and recent daily briefings (`personal.list_reminders`).
    PersonalListReminders,
    /// Search owner's own enterprise mailbox messages (`workspace.search_mail`).
    WorkspaceSearchMail,
    /// Search workspace wiki documents visible in the workspace (`workspace.search_docs`).
    WorkspaceSearchDocs,
}

impl L0AgentToolKind {
    /// Canonical dot-separated tool name exposed to OpenAI-compatible tool schemas.
    pub const fn canonical_name(self) -> &'static str {
        match self {
            Self::PersonalSearchNotes => "personal.search_notes",
            Self::PersonalListTasks => "personal.list_tasks",
            Self::PersonalOpcOverview => "personal.opc_overview",
            Self::PersonalListReminders => "personal.list_reminders",
            Self::WorkspaceSearchMail => "workspace.search_mail",
            Self::WorkspaceSearchDocs => "workspace.search_docs",
        }
    }

    /// Underscore-encoded OpenAI function name alias (for providers restricting `.` in tool names).
    pub const fn openai_function_name(self) -> &'static str {
        match self {
            Self::PersonalSearchNotes => "personal__search_notes",
            Self::PersonalListTasks => "personal__list_tasks",
            Self::PersonalOpcOverview => "personal__opc_overview",
            Self::PersonalListReminders => "personal__list_reminders",
            Self::WorkspaceSearchMail => "workspace__search_mail",
            Self::WorkspaceSearchDocs => "workspace__search_docs",
        }
    }

    /// Parses either canonical (`personal.search_notes`) or encoded (`personal__search_notes`) names.
    pub fn parse(raw: &str) -> Option<Self> {
        match raw.trim() {
            "personal.search_notes" | "personal__search_notes" => Some(Self::PersonalSearchNotes),
            "personal.list_tasks" | "personal__list_tasks" => Some(Self::PersonalListTasks),
            "personal.opc_overview" | "personal__opc_overview" => Some(Self::PersonalOpcOverview),
            "personal.list_reminders" | "personal__list_reminders" => {
                Some(Self::PersonalListReminders)
            }
            "workspace.search_mail" | "workspace__search_mail" => Some(Self::WorkspaceSearchMail),
            "workspace.search_docs" | "workspace__search_docs" => Some(Self::WorkspaceSearchDocs),
            _ => None,
        }
    }

    /// Returns all six built-in `L0ReadOnly` agent tools.
    pub const fn all() -> &'static [Self] {
        &[
            Self::PersonalSearchNotes,
            Self::PersonalListTasks,
            Self::PersonalOpcOverview,
            Self::PersonalListReminders,
            Self::WorkspaceSearchMail,
            Self::WorkspaceSearchDocs,
        ]
    }
}

/// Deterministic result emitted by executing one `Cordon L0ReadOnly` agent tool.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct L0ToolExecutionResult {
    /// Canonical tool identifier (e.g. `"personal.opc_overview"`).
    pub tool_name: String,
    /// Always `"L0ReadOnly"`.
    pub risk_tier: String,
    /// Whether execution succeeded cleanly.
    pub ok: bool,
    /// Concise human-readable summary of what was read.
    pub summary: String,
    /// Count of matched records returned.
    pub item_count: usize,
    /// Deterministic SHA-256 hex digest of `data`.
    pub result_digest: String,
    /// Bounded, secret-free JSON payload fed back to the model and UI.
    pub data: Value,
}

/// Manifest entry in [`ThreadReceiptBundle`] pairing tool requests with digested results.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ThreadToolIoRecord {
    pub seq: u64,
    pub call_id: String,
    pub tool_name: String,
    pub risk_tier: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub args_digest: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub result_digest: Option<String>,
    pub ok: Option<bool>,
    pub summary: String,
}

/// Cryptographically hash-chained, exportable evidence receipt for an [`AgentThread`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ThreadReceiptBundle {
    pub schema_version: u32,
    pub thread_id: String,
    pub owner: String,
    pub title: String,
    pub status: AgentThreadStatus,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub goal_key: Option<LocalGoalKey>,
    pub budget: AgentTurnBudget,
    pub event_count: usize,
    pub event_head: String,
    pub chain_valid: bool,
    pub authority_anchor_active: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub authority_anchor_head: Option<String>,
    pub tool_io_manifest: Vec<ThreadToolIoRecord>,
    pub events: Vec<AgentThreadEvent>,
    /// V4.0 Charter §3.3 notice: local inference power/hardware cost remains `unknown`.
    pub cost_honesty_notice: String,
    /// V4.0 Charter §3.4 notice: internal self-recorded ledger ≠ external verified revenue.
    pub ledger_honesty_notice: String,
    /// V4.0 Charter §4 notice: engineering run receipt ≠ Track B human/commercial sign-off.
    pub human_signoff_status: String,
    pub exported_at: DateTime<Utc>,
}

/// Deterministic read-only chain & invariant verification report for [`AgentThread`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ThreadReplayReport {
    pub thread_id: String,
    pub chain_valid: bool,
    pub verified_events: usize,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub first_invalid_seq: Option<u64>,
    pub l0_tool_calls: usize,
    pub l1_l2_challenges: usize,
    pub approved_actions: usize,
    pub rejected_actions: usize,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub goal_binding_ok: Option<bool>,
    pub detail: String,
}

impl AgentThread {
    /// Creates a new empty [`AgentThread`] with genesis hash head.
    pub fn new(
        owner: &str,
        title: String,
        goal_key: Option<LocalGoalKey>,
        budget: Option<AgentTurnBudget>,
    ) -> Result<Self> {
        let trimmed = title.trim();
        if trimmed.is_empty()
            || trimmed.chars().any(char::is_control)
            || trimmed.chars().count() > MAX_THREAD_TITLE_CHARS
        {
            return Err(invalid(
                "agent thread title must be 1..=200 printable characters",
            ));
        }
        let budget = budget.unwrap_or_default();
        budget.validate()?;
        let now = Utc::now();
        Ok(Self {
            id: format!("ath-{}", Uuid::new_v4().simple()),
            owner: owner.to_owned(),
            title: trimmed.to_owned(),
            goal_key,
            status: AgentThreadStatus::Active,
            budget,
            events: Vec::new(),
            event_head: AGENT_THREAD_GENESIS_HASH.to_owned(),
            created_at: now,
            updated_at: now,
        })
    }

    /// Appends a single SHA-256 hash-chained event to this thread.
    pub fn append_event(&mut self, kind: AgentEventKind) -> Result<&AgentThreadEvent> {
        if self.events.len() >= MAX_AGENT_THREAD_EVENTS {
            return Err(conflict(
                "agent thread reached maximum event history limit; open a new thread",
            ));
        }
        let seq = u64::try_from(self.events.len())
            .map_err(|_| conflict("agent thread sequence overflow"))?
            .saturating_add(1);
        let id = format!("aev-{}", Uuid::new_v4().simple());
        let timestamp = Utc::now();
        let prev_hash = self.event_head.clone();
        let event_hash = compute_agent_event_hash(seq, &id, timestamp, &prev_hash, &kind)?;
        let event = AgentThreadEvent {
            seq,
            id,
            timestamp,
            prev_hash,
            event_hash: event_hash.clone(),
            kind,
        };
        self.event_head = event_hash;
        self.updated_at = timestamp;
        self.events.push(event);
        self.events
            .last()
            .ok_or_else(|| invalid("failed to retrieve appended thread event"))
    }

    /// Recomputes every event's SHA-256 link from `"genesis"` to `event_head`.
    /// Returns `(true, None)` when intact, or `(false, Some(first_bad_seq))` on tampering.
    pub fn verify_chain(&self) -> (bool, Option<u64>) {
        let mut expected_prev = AGENT_THREAD_GENESIS_HASH.to_owned();
        for (idx, event) in self.events.iter().enumerate() {
            let expected_seq = match u64::try_from(idx) {
                Ok(n) => n.saturating_add(1),
                Err(_) => return (false, Some(event.seq)),
            };
            if event.seq != expected_seq || event.prev_hash != expected_prev {
                return (false, Some(event.seq));
            }
            let recomputed = match compute_agent_event_hash(
                event.seq,
                &event.id,
                event.timestamp,
                &event.prev_hash,
                &event.kind,
            ) {
                Ok(h) => h,
                Err(_) => return (false, Some(event.seq)),
            };
            if recomputed != event.event_hash {
                return (false, Some(event.seq));
            }
            expected_prev = event.event_hash.clone();
        }
        if self.event_head != expected_prev {
            let bad_seq = self.events.last().map_or(0, |e| e.seq);
            return (false, Some(bad_seq));
        }
        (true, None)
    }

    /// Validates thread invariants (owner match, budget bounds, and SHA-256 event chain).
    pub fn validate(&self, owner: &str) -> Result<()> {
        if self.owner != owner || self.id.trim().is_empty() {
            return Err(invalid("invalid agent thread owner or id"));
        }
        if self.title.trim().is_empty()
            || self.title.chars().any(char::is_control)
            || self.title.chars().count() > MAX_THREAD_TITLE_CHARS
        {
            return Err(invalid("invalid agent thread title"));
        }
        self.budget.validate()?;
        if self.events.len() > MAX_AGENT_THREAD_EVENTS {
            return Err(invalid("agent thread event count exceeds limit"));
        }
        let (valid, _) = self.verify_chain();
        if !valid {
            return Err(invalid(
                "agent thread SHA-256 event chain verification failed",
            ));
        }
        Ok(())
    }

    /// Counts currently pending (unresolved) `L1/L2` consent challenges in this thread.
    pub fn pending_consent_count(&self) -> usize {
        let mut pending = BTreeSet::new();
        for event in &self.events {
            if let AgentEventKind::ConsentChallenge {
                action_id, status, ..
            } = &event.kind
            {
                if status == "pending" {
                    pending.insert(*action_id);
                } else {
                    pending.remove(action_id);
                }
            }
        }
        pending.len()
    }

    /// Projects this thread into a lightweight [`AgentThreadSummary`].
    pub fn to_summary(&self) -> AgentThreadSummary {
        let (chain_valid, _) = self.verify_chain();
        AgentThreadSummary {
            id: self.id.clone(),
            title: self.title.clone(),
            goal_key: self.goal_key,
            status: self.status,
            budget: self.budget.clone(),
            event_count: self.events.len(),
            event_head: self.event_head.clone(),
            chain_valid,
            pending_consent_count: self.pending_consent_count(),
            created_at: self.created_at,
            updated_at: self.updated_at,
        }
    }

    /// Builds a self-contained, Charter-honest [`ThreadReceiptBundle`] for offline audit export.
    pub fn build_receipt(
        &self,
        authority_anchor_active: bool,
        authority_anchor_head: Option<String>,
    ) -> ThreadReceiptBundle {
        let (chain_valid, _) = self.verify_chain();
        let mut manifest: Vec<ThreadToolIoRecord> = Vec::new();
        for event in &self.events {
            match &event.kind {
                AgentEventKind::ToolCallRequested {
                    call_id,
                    tool_name,
                    risk_tier,
                    args_digest,
                    ..
                } => {
                    manifest.push(ThreadToolIoRecord {
                        seq: event.seq,
                        call_id: call_id.clone(),
                        tool_name: tool_name.clone(),
                        risk_tier: risk_tier.clone(),
                        args_digest: Some(args_digest.clone()),
                        result_digest: None,
                        ok: None,
                        summary: format!("requested {tool_name}"),
                    });
                }
                AgentEventKind::ToolResult {
                    call_id,
                    tool_name,
                    risk_tier,
                    ok,
                    summary,
                    result_digest,
                    ..
                } => {
                    if let Some(existing) =
                        manifest.iter_mut().rev().find(|m| m.call_id == *call_id)
                    {
                        existing.result_digest = Some(result_digest.clone());
                        existing.ok = Some(*ok);
                        existing.summary = summary.clone();
                    } else {
                        manifest.push(ThreadToolIoRecord {
                            seq: event.seq,
                            call_id: call_id.clone(),
                            tool_name: tool_name.clone(),
                            risk_tier: risk_tier.clone(),
                            args_digest: None,
                            result_digest: Some(result_digest.clone()),
                            ok: Some(*ok),
                            summary: summary.clone(),
                        });
                    }
                }
                _ => {}
            }
        }

        ThreadReceiptBundle {
            schema_version: THREAD_RECEIPT_SCHEMA_VERSION,
            thread_id: self.id.clone(),
            owner: self.owner.clone(),
            title: self.title.clone(),
            status: self.status,
            goal_key: self.goal_key,
            budget: self.budget.clone(),
            event_count: self.events.len(),
            event_head: self.event_head.clone(),
            chain_valid,
            authority_anchor_active,
            authority_anchor_head,
            tool_io_manifest: manifest,
            events: self.events.clone(),
            cost_honesty_notice: "Local inference has no cloud API token fee, but power, hardware wear, and unbilled operator time remain unknown (V4.0 Charter §3.3).".to_owned(),
            ledger_honesty_notice: "Internal OPC cashflow entries are self-recorded local ledger records and do not constitute verified external revenue receipts (C04/C12, V4.0 Charter §3.4).".to_owned(),
            human_signoff_status: "unverified_engineering_run_not_track_b_signoff".to_owned(),
            exported_at: Utc::now(),
        }
    }

    /// Runs a deterministic read-only replay and invariant audit of the thread's event chain.
    pub fn replay_report(&self) -> ThreadReplayReport {
        let (chain_valid, first_invalid_seq) = self.verify_chain();
        let mut l0_tool_calls = 0usize;
        let mut challenge_actions = BTreeSet::new();
        let mut approved_actions = 0usize;
        let mut rejected_actions = 0usize;
        let mut goal_binding_ok: Option<bool> = None;

        for event in &self.events {
            match &event.kind {
                AgentEventKind::ToolResult { risk_tier, .. } if risk_tier == "L0ReadOnly" => {
                    l0_tool_calls += 1;
                }
                AgentEventKind::ConsentChallenge {
                    action_id, status, ..
                } => {
                    challenge_actions.insert(*action_id);
                    if status == "approved" {
                        approved_actions += 1;
                    } else if status == "rejected" {
                        rejected_actions += 1;
                    }
                }
                AgentEventKind::GoalCheck { passed, .. } => {
                    goal_binding_ok = Some(*passed);
                }
                _ => {}
            }
        }

        let verified_events = if chain_valid {
            self.events.len()
        } else {
            first_invalid_seq
                .and_then(|s| usize::try_from(s.saturating_sub(1)).ok())
                .unwrap_or(0)
        };
        let detail = if chain_valid {
            format!(
                "Verified {verified_events} hash-chained event(s), {l0_tool_calls} L0 read tool call(s), and {} L1/L2 challenge(s); read-only replay does not mutate workspace state or issue Track B sign-off.",
                challenge_actions.len()
            )
        } else {
            format!(
                "SHA-256 event chain integrity check failed at sequence {}",
                first_invalid_seq.unwrap_or(0)
            )
        };

        ThreadReplayReport {
            thread_id: self.id.clone(),
            chain_valid,
            verified_events,
            first_invalid_seq,
            l0_tool_calls,
            l1_l2_challenges: challenge_actions.len(),
            approved_actions,
            rejected_actions,
            goal_binding_ok,
            detail,
        }
    }
}

impl Desk {
    pub(crate) fn validate_agent_threads(&self, owner: &str) -> Result<()> {
        if self.agent_threads.len() > MAX_AGENT_THREADS {
            return Err(invalid("agent thread count exceeds desk limit"));
        }
        let mut seen = BTreeSet::new();
        for thread in &self.agent_threads {
            if !seen.insert(thread.id.as_str()) {
                return Err(invalid("duplicate agent thread id"));
            }
            thread.validate(owner)?;
        }
        Ok(())
    }
}

fn query_arg(args: &Value) -> String {
    args.get("query")
        .and_then(Value::as_str)
        .unwrap_or("")
        .trim()
        .to_ascii_lowercase()
}

fn limit_arg(args: &Value, default_limit: usize) -> usize {
    args.get("limit")
        .and_then(Value::as_u64)
        .and_then(|n| usize::try_from(n).ok())
        .map_or(default_limit, |n| n.clamp(1, MAX_TOOL_RESULT_ITEMS))
}

fn digest_json_value(value: &Value) -> String {
    canonical_json_digest(value).unwrap_or_else(|_| {
        let fallback = serde_json::to_string(value).unwrap_or_default();
        sha256_hex(fallback.as_bytes())
    })
}

impl WorkdeckState {
    /// Lists summary cards for `owner`'s persisted [`AgentThread`] conversations (most recent first).
    pub fn list_agent_threads(&self, owner: &str) -> Result<Vec<AgentThreadSummary>> {
        let ws = self
            .workspace
            .read()
            .map_err(|_| WorkdeckError::Internal("workspace lock poisoned".into()))?;
        let mut list: Vec<AgentThreadSummary> = ws
            .personal
            .owners
            .get(owner)
            .map(|desk| {
                desk.agent_threads
                    .iter()
                    .map(AgentThread::to_summary)
                    .collect()
            })
            .unwrap_or_default();
        list.sort_by_key(|b| std::cmp::Reverse(b.updated_at));
        Ok(list)
    }

    /// Creates and persists a new [`AgentThread`] for `owner` (verifying optional `G0–G5` goal binding).
    pub fn create_agent_thread(
        &self,
        owner: &str,
        title: String,
        goal_key: Option<LocalGoalKey>,
        budget: Option<AgentTurnBudget>,
        save: impl FnOnce(&crate::PersistedWorkspaceSnapshot) -> Result<()>,
    ) -> Result<AgentThread> {
        self.personal_commit(
            |state| {
                let desk = state.owners.entry(owner.to_owned()).or_default();
                if let Some(key) = goal_key {
                    desk.verify_optional_goal_binding(owner, Some(key))?;
                }
                let thread = AgentThread::new(owner, title, goal_key, budget)?;
                desk.agent_threads.push(thread.clone());
                if desk.agent_threads.len() > MAX_AGENT_THREADS {
                    let excess = desk.agent_threads.len() - MAX_AGENT_THREADS;
                    desk.agent_threads.drain(0..excess);
                }
                Ok(thread)
            },
            save,
        )
    }

    /// Retrieves a single full [`AgentThread`] strictly scoped to `owner`.
    pub fn get_agent_thread(&self, owner: &str, thread_id: &str) -> Result<AgentThread> {
        let ws = self
            .workspace
            .read()
            .map_err(|_| WorkdeckError::Internal("workspace lock poisoned".into()))?;
        ws.personal
            .owners
            .get(owner)
            .and_then(|desk| desk.agent_threads.iter().find(|t| t.id == thread_id))
            .cloned()
            .ok_or_else(absent)
    }

    /// Atomically appends one or more hash-chained events to `owner`'s [`AgentThread`],
    /// enforcing `budget.max_turns` and `budget.max_tool_calls` ceilings.
    #[allow(clippy::too_many_arguments)]
    pub fn append_agent_thread_events(
        &self,
        owner: &str,
        thread_id: &str,
        events: Vec<AgentEventKind>,
        next_status: Option<AgentThreadStatus>,
        inc_turns: u16,
        inc_tool_calls: u16,
        save: impl FnOnce(&crate::PersistedWorkspaceSnapshot) -> Result<()>,
    ) -> Result<AgentThread> {
        self.personal_commit(
            |state| {
                let desk = state.owners.get_mut(owner).ok_or_else(absent)?;
                let thread = desk
                    .agent_threads
                    .iter_mut()
                    .find(|t| t.id == thread_id)
                    .ok_or_else(absent)?;
                let next_turns = thread.budget.used_turns.saturating_add(inc_turns);
                let next_tools = thread.budget.used_tool_calls.saturating_add(inc_tool_calls);
                if next_turns > thread.budget.max_turns {
                    return Err(conflict(
                        "agent thread turn ceiling reached; open a new thread to continue",
                    ));
                }
                if next_tools > thread.budget.max_tool_calls {
                    return Err(conflict(
                        "agent thread tool-call ceiling reached; open a new thread to continue",
                    ));
                }
                thread.budget.used_turns = next_turns;
                thread.budget.used_tool_calls = next_tools;
                for kind in events {
                    thread.append_event(kind)?;
                }
                if let Some(status) = next_status {
                    thread.status = status;
                }
                Ok(thread.clone())
            },
            save,
        )
    }

    /// Registers a thread-spawned `L1/L2` [`ProposedAssistantAction`] inside an [`AssistantRun`]
    /// linked to `thread_id` and appends a `"pending"` [`AgentEventKind::ConsentChallenge`]
    /// event onto the thread's SHA-256 chain.
    #[allow(clippy::too_many_arguments)]
    pub fn register_thread_proposed_action(
        &self,
        owner: &str,
        thread_id: &str,
        call_id: String,
        model_label: String,
        instruction: String,
        summary: String,
        action_kind: ProposedActionKind,
        save: impl FnOnce(&crate::PersistedWorkspaceSnapshot) -> Result<()>,
    ) -> Result<(Uuid, ProposedAssistantAction)> {
        action_kind.validate()?;
        let risk_tier = action_kind.risk_tier().to_owned();
        let clean_summary = summary.trim().to_owned();
        if clean_summary.is_empty() || clean_summary.chars().count() > 300 {
            return Err(invalid("proposed action summary must be 1..=300 chars"));
        }

        self.personal_commit(
            |state| {
                let desk = state.owners.get_mut(owner).ok_or_else(absent)?;
                let goal_key = desk
                    .agent_threads
                    .iter()
                    .find(|t| t.id == thread_id)
                    .ok_or_else(absent)?
                    .goal_key;

                let action = ProposedAssistantAction {
                    id: Uuid::new_v4(),
                    risk_tier: risk_tier.clone(),
                    summary: clean_summary.clone(),
                    action: action_kind,
                    status: ProposedActionStatus::Pending,
                    receipt_ref: None,
                    decided_at: None,
                    error: None,
                    thread_id: Some(thread_id.to_owned()),
                    call_id: Some(call_id.clone()),
                };

                let run = AssistantRun {
                    id: Uuid::new_v4(),
                    kind: AssistantTaskKind::Custom,
                    instruction: if instruction.trim().is_empty() {
                        format!("Agent thread {thread_id} action proposal")
                    } else {
                        instruction.trim().chars().take(1_000).collect()
                    },
                    context_refs: AssistantContextRefs::default(),
                    goal_key,
                    goal_verified: goal_key.is_some(),
                    model: if model_label.trim().is_empty() {
                        "agent-thread".to_owned()
                    } else {
                        model_label.trim().chars().take(200).collect()
                    },
                    title: clean_summary.chars().take(200).collect(),
                    markdown_body: format!(
                        "Proposed via Agent Thread `{thread_id}`: {clean_summary}"
                    ),
                    summary: clean_summary.clone(),
                    key_points: Vec::new(),
                    open_questions: Vec::new(),
                    proposed_actions: vec![action.clone()],
                    prompt_tokens: 0,
                    completion_tokens: 0,
                    elapsed_ms: 0,
                    fallback_deterministic: false,
                    created_at: Utc::now(),
                };
                let saved_run = desk.record_assistant_run(owner, run)?;
                let saved_action = saved_run
                    .proposed_actions
                    .first()
                    .cloned()
                    .ok_or_else(|| invalid("missing saved proposed action"))?;

                if let Some(thread) = desk.agent_threads.iter_mut().find(|t| t.id == thread_id) {
                    thread.append_event(AgentEventKind::ConsentChallenge {
                        call_id,
                        run_id: saved_run.id,
                        action_id: saved_action.id,
                        title: clean_summary,
                        risk_tier,
                        status: "pending".to_owned(),
                        note: None,
                    })?;
                    thread.status = AgentThreadStatus::AwaitingConsent;
                }

                Ok((saved_run.id, saved_action))
            },
            save,
        )
    }

    /// Executes one of the six real owner-scoped `Cordon L0ReadOnly` tools against live
    /// [`WorkdeckState`] without mutating any state or exposing secrets.
    pub fn execute_l0_agent_tool(
        &self,
        owner: &str,
        tool_name: &str,
        args: &Value,
    ) -> Result<L0ToolExecutionResult> {
        let kind = L0AgentToolKind::parse(tool_name)
            .ok_or_else(|| invalid(&format!("unknown or non-L0 agent read tool '{tool_name}'")))?;
        let ws = self
            .workspace
            .read()
            .map_err(|_| WorkdeckError::Internal("workspace lock poisoned".into()))?;
        let now = Utc::now();
        let query = query_arg(args);
        let limit = limit_arg(args, 10);

        let (summary, item_count, data) = match kind {
            L0AgentToolKind::PersonalSearchNotes => {
                let mut items = Vec::new();
                if let Some(desk) = ws.personal.owners.get(owner) {
                    for note in desk.inbox.notes.iter().rev() {
                        if !query.is_empty() && !note.text.to_ascii_lowercase().contains(&query) {
                            continue;
                        }
                        items.push(json!({
                            "id": note.id,
                            "text": note.text.chars().take(400).collect::<String>(),
                            "predicted": note.predicted,
                            "label": note.label,
                            "done": note.done,
                            "at": note.at,
                        }));
                        if items.len() >= limit {
                            break;
                        }
                    }
                }
                let count = items.len();
                let sum = if query.is_empty() {
                    format!("Read {count} recent private note(s)")
                } else {
                    format!("Found {count} private note(s) matching '{query}'")
                };
                (sum, count, json!({ "notes": items }))
            }
            L0AgentToolKind::PersonalListTasks => {
                let status_filter = args
                    .get("status")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .trim()
                    .to_ascii_lowercase();
                let mut private_tasks = Vec::new();
                let mut active_rounds = Vec::new();
                if let Some(desk) = ws.personal.owners.get(owner) {
                    'projects: for project in &desk.projects {
                        for task in &project.tasks {
                            if private_tasks.len() >= limit {
                                break 'projects;
                            }
                            let status_str = format!("{:?}", task.status).to_ascii_lowercase();
                            if !status_filter.is_empty() && status_str != status_filter {
                                continue;
                            }
                            private_tasks.push(json!({
                                "id": task.id,
                                "project": project.name,
                                "title": task.brief.title,
                                "status": task.status,
                                "cancelled": task.cancelled,
                            }));
                        }
                    }
                    for round in desk.rounds.iter().rev().take(5) {
                        active_rounds.push(json!({
                            "id": round.id,
                            "goal": round.goal,
                            "budget": round.attempts.limit,
                            "used": round.attempts.used,
                            "settled": round.closed.is_some(),
                        }));
                    }
                }
                let mut team_tasks = Vec::new();
                for task in ws.list_tasks(None) {
                    if status_filter == "open" && task.status == TaskStatus::Done {
                        continue;
                    }
                    if !query.is_empty()
                        && !task.title.to_ascii_lowercase().contains(&query)
                        && !task.description.to_ascii_lowercase().contains(&query)
                    {
                        continue;
                    }
                    team_tasks.push(json!({
                        "id": task.id,
                        "title": task.title,
                        "status": task.status,
                        "priority": task.priority,
                        "due_date": task.due_date,
                    }));
                    if team_tasks.len() >= limit {
                        break;
                    }
                }
                let count = private_tasks.len() + team_tasks.len();
                let sum = format!(
                    "Listed {} private task(s), {} workspace task(s), and {} operating round(s)",
                    private_tasks.len(),
                    team_tasks.len(),
                    active_rounds.len()
                );
                (
                    sum,
                    count,
                    json!({
                        "private_tasks": private_tasks,
                        "workspace_tasks": team_tasks,
                        "operating_rounds": active_rounds,
                    }),
                )
            }
            L0AgentToolKind::PersonalOpcOverview => {
                let (deals_json, summary_json, deal_count) =
                    if let Some(desk) = ws.personal.owners.get(owner) {
                        let summary = desk.opc_summary(now);
                        let deals: Vec<Value> = desk
                            .deals
                            .iter()
                            .rev()
                            .take(limit)
                            .map(|d| {
                                json!({
                                    "id": d.id,
                                    "client_name": d.client_name,
                                    "project_title": d.project_title,
                                    "stage": d.stage,
                                    "quoted_minor": d.quoted_minor,
                                    "paid_minor": d.paid_minor,
                                    "currency": d.currency,
                                    "next_followup_at": d.next_followup_at,
                                })
                            })
                            .collect();
                        let count = deals.len();
                        (
                            deals,
                            serde_json::to_value(summary).unwrap_or(Value::Null),
                            count,
                        )
                    } else {
                        let summary = Desk::default().opc_summary(now);
                        (
                            Vec::new(),
                            serde_json::to_value(summary).unwrap_or(Value::Null),
                            0,
                        )
                    };
                let sum = format!(
                    "Loaded OPC overview with {deal_count} client deal(s) and self-recorded cashflow summary"
                );
                (
                    sum,
                    deal_count,
                    json!({
                        "deals": deals_json,
                        "self_recorded_summary": summary_json,
                        "ledger_provenance": "self_recorded_internal_not_external_receipt",
                        "cost_honesty": "local_power_and_hardware_cost_unknown",
                    }),
                )
            }
            L0AgentToolKind::PersonalListReminders => {
                let include_completed = args
                    .get("include_completed")
                    .and_then(Value::as_bool)
                    .unwrap_or(false);
                let mut reminders = Vec::new();
                let mut recent_briefings = Vec::new();
                if let Some(desk) = ws.personal.owners.get(owner) {
                    for r in &desk.reminders {
                        if !include_completed
                            && matches!(r.status, ReminderStatus::Done | ReminderStatus::Dismissed)
                        {
                            continue;
                        }
                        reminders.push(json!({
                            "id": r.id,
                            "title": r.title,
                            "due_at": r.due_at,
                            "status": r.status,
                            "recurrence": r.recurrence,
                            "is_due_now": r.is_due_at(now),
                        }));
                        if reminders.len() >= limit {
                            break;
                        }
                    }
                    for b in desk.briefings.iter().rev().take(3) {
                        recent_briefings.push(json!({
                            "id": b.id,
                            "date_ymd": b.date_ymd,
                            "mode": b.mode,
                            "generated_by": b.generated_by,
                        }));
                    }
                }
                let count = reminders.len();
                let sum = format!(
                    "Loaded {count} reminder(s) and {} recent briefing(s)",
                    recent_briefings.len()
                );
                (
                    sum,
                    count,
                    json!({
                        "reminders": reminders,
                        "recent_briefings": recent_briefings,
                    }),
                )
            }
            L0AgentToolKind::WorkspaceSearchMail => {
                let q_opt = if query.is_empty() {
                    None
                } else {
                    Some(query.as_str())
                };
                let messages = ws.list_mail(owner, None, false, false, q_opt);
                let items: Vec<Value> = messages
                    .into_iter()
                    .take(limit)
                    .map(|m| {
                        json!({
                            "id": m.id,
                            "folder": m.folder,
                            "from": m.from_address,
                            "to": m.to,
                            "subject": m.subject,
                            "read": m.read,
                            "snippet": m.body.chars().take(280).collect::<String>(),
                            "created_at": m.created_at,
                        })
                    })
                    .collect();
                let count = items.len();
                let sum = if query.is_empty() {
                    format!("Listed {count} mailbox message(s) for owner")
                } else {
                    format!("Found {count} mailbox message(s) matching '{query}'")
                };
                (sum, count, json!({ "messages": items }))
            }
            L0AgentToolKind::WorkspaceSearchDocs => {
                let mut items = Vec::new();
                for doc in ws.list_documents() {
                    let body = doc.render_markdown();
                    let hay_title = doc.title.to_ascii_lowercase();
                    let hay_body = body.to_ascii_lowercase();
                    if !query.is_empty()
                        && !hay_title.contains(&query)
                        && !hay_body.contains(&query)
                    {
                        continue;
                    }
                    items.push(json!({
                        "id": doc.doc_ref.id.to_string(),
                        "title": doc.title,
                        "revision": doc.revision,
                        "snippet": body.chars().take(320).collect::<String>(),
                    }));
                    if items.len() >= limit {
                        break;
                    }
                }
                let count = items.len();
                let sum = if query.is_empty() {
                    format!("Listed {count} workspace document(s)")
                } else {
                    format!("Found {count} workspace document(s) matching '{query}'")
                };
                (sum, count, json!({ "documents": items }))
            }
        };

        let result_digest = digest_json_value(&data);
        Ok(L0ToolExecutionResult {
            tool_name: kind.canonical_name().to_owned(),
            risk_tier: "L0ReadOnly".to_owned(),
            ok: true,
            summary,
            item_count,
            result_digest,
            data,
        })
    }

    /// Exports a tamper-evident [`ThreadReceiptBundle`] for `owner`'s [`AgentThread`].
    pub fn build_agent_thread_receipt(
        &self,
        owner: &str,
        thread_id: &str,
        authority_anchor_active: bool,
        authority_anchor_head: Option<String>,
    ) -> Result<ThreadReceiptBundle> {
        let thread = self.get_agent_thread(owner, thread_id)?;
        Ok(thread.build_receipt(authority_anchor_active, authority_anchor_head))
    }

    /// Runs a read-only deterministic SHA-256 chain & invariant audit on `owner`'s [`AgentThread`].
    pub fn verify_agent_thread_replay(
        &self,
        owner: &str,
        thread_id: &str,
    ) -> Result<ThreadReplayReport> {
        let thread = self.get_agent_thread(owner, thread_id)?;
        Ok(thread.replay_report())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::personal::{
        CashflowCategory, CashflowKind, CreateOpcDealInput, CreateReminderInput,
        RecordOpcCashflowInput, ReminderRecurrence,
    };
    use crate::{SendMailInput, WorkdeckConfig};

    #[test]
    fn agent_thread_sha256_chain_verifies_and_detects_tampering(
    ) -> std::result::Result<(), Box<dyn std::error::Error>> {
        let mut thread = AgentThread::new(
            "owner-1",
            "OPC Weekly Ops Check".into(),
            None,
            Some(AgentTurnBudget {
                max_turns: 4,
                used_turns: 0,
                max_tool_calls: 6,
                used_tool_calls: 0,
            }),
        )?;
        assert_eq!(thread.event_head, AGENT_THREAD_GENESIS_HASH);
        assert_eq!(thread.verify_chain(), (true, None));

        thread.append_event(AgentEventKind::UserMessage {
            text: "Check my OPC pipeline".into(),
            context_digest: sha256_hex(b"ctx"),
        })?;
        thread.append_event(AgentEventKind::ToolCallRequested {
            call_id: "call-1".into(),
            tool_name: "personal.opc_overview".into(),
            risk_tier: "L0ReadOnly".into(),
            arguments: json!({}),
            args_digest: sha256_hex(b"{}"),
        })?;
        thread.append_event(AgentEventKind::ToolResult {
            call_id: "call-1".into(),
            tool_name: "personal.opc_overview".into(),
            risk_tier: "L0ReadOnly".into(),
            ok: true,
            summary: "Loaded OPC overview".into(),
            result_digest: sha256_hex(b"res"),
            item_count: 1,
        })?;
        thread.append_event(AgentEventKind::AssistantReply {
            content: "Here is your current pipeline.".into(),
            provider_label: "local_omlx".into(),
            model: "Qwen4-35B-A3B".into(),
            follow_provider_defaults: true,
            prompt_tokens: Some(120),
            completion_tokens: Some(40),
            cost_status: "unknown_local_power_hardware".into(),
        })?;
        assert_eq!(thread.verify_chain(), (true, None));

        let receipt = thread.build_receipt(true, Some("anchor-head-1".into()));
        assert!(receipt.chain_valid);
        assert_eq!(receipt.event_count, 4);
        assert_eq!(receipt.tool_io_manifest.len(), 1);
        assert_eq!(
            receipt.human_signoff_status,
            "unverified_engineering_run_not_track_b_signoff"
        );

        let replay = thread.replay_report();
        assert!(replay.chain_valid);
        assert_eq!(replay.verified_events, 4);
        assert_eq!(replay.l0_tool_calls, 1);

        // Tamper with event #2 payload -> verify_chain MUST fail at seq 2.
        let mut tampered = thread.clone();
        if let AgentEventKind::ToolCallRequested {
            ref mut tool_name, ..
        } = tampered.events[1].kind
        {
            *tool_name = "tampered.tool".into();
        }
        assert_eq!(tampered.verify_chain(), (false, Some(2)));
        let bad_replay = tampered.replay_report();
        assert!(!bad_replay.chain_valid);
        assert_eq!(bad_replay.first_invalid_seq, Some(2));
        Ok(())
    }

    #[test]
    fn six_l0_tools_enforce_owner_isolation_and_budget_ceilings(
    ) -> std::result::Result<(), Box<dyn std::error::Error>> {
        let state = WorkdeckState::new(WorkdeckConfig {
            demo_mode: true,
            ..WorkdeckConfig::default()
        })?;
        let owner = "alice@example.com";
        let other = "bob@example.com";

        // Seed owner-private reminder, deal, cashflow, and mailbox item.
        state.create_personal_reminder(
            owner,
            CreateReminderInput {
                title: "Call enterprise prospect".into(),
                notes: "Confirm pilot scope".into(),
                due_at: Utc::now(),
                recurrence: ReminderRecurrence::Once,
                source_ref: None,
            },
            |_| Ok(()),
        )?;
        let deal = state.create_personal_opc_deal(
            owner,
            CreateOpcDealInput {
                client_name: "Example Studio".into(),
                project_title: "OPC Pilot".into(),
                stage: crate::personal::DealStage::Active,
                quoted_minor: 500_000,
                paid_minor: 0,
                currency: "CNY".into(),
                next_followup_at: None,
                notes: String::new(),
                linked_goal_key: None,
            },
            |_| Ok(()),
        )?;
        state.record_personal_opc_cashflow(
            owner,
            RecordOpcCashflowInput {
                kind: CashflowKind::Revenue,
                category: CashflowCategory::ClientPayment,
                amount_minor: 100_000,
                currency: "CNY".into(),
                deal_id: Some(deal.id),
                memo: "Self-recorded deposit".into(),
                recorded_at: None,
            },
            |_| Ok(()),
        )?;
        let _ = state.send_mail(
            owner,
            owner,
            "Alice",
            SendMailInput {
                to: vec![owner.into()],
                subject: "Q1 Architecture Proposal".into(),
                body: "Please review the architecture draft.".into(),
                ..SendMailInput::default()
            },
        );

        // Execute all 6 L0 tools as owner.
        for tool in L0AgentToolKind::all() {
            let res = state.execute_l0_agent_tool(owner, tool.canonical_name(), &json!({}))?;
            assert!(res.ok);
            assert_eq!(res.risk_tier, "L0ReadOnly");
            assert!(!res.result_digest.is_empty());
        }

        // Verify OPC overview honors V4.0 Charter ledger provenance & owner isolation.
        let opc_owner = state.execute_l0_agent_tool(owner, "personal.opc_overview", &json!({}))?;
        assert_eq!(opc_owner.item_count, 1);
        assert_eq!(
            opc_owner.data["ledger_provenance"],
            "self_recorded_internal_not_external_receipt"
        );
        let opc_other = state.execute_l0_agent_tool(other, "personal.opc_overview", &json!({}))?;
        assert_eq!(opc_other.item_count, 0);

        // Verify reminder isolation.
        let rem_other =
            state.execute_l0_agent_tool(other, "personal.list_reminders", &json!({}))?;
        assert_eq!(rem_other.item_count, 0);

        // Verify thread turn & tool budget hard ceilings.
        let thread = state.create_agent_thread(
            owner,
            "Bounded Turn Test".into(),
            None,
            Some(AgentTurnBudget {
                max_turns: 1,
                used_turns: 0,
                max_tool_calls: 2,
                used_tool_calls: 0,
            }),
            |_| Ok(()),
        )?;
        state.append_agent_thread_events(
            owner,
            &thread.id,
            vec![AgentEventKind::TurnCompleted {
                turn_index: 1,
                tool_calls_used: 2,
                fallback_deterministic: false,
                latency_ms: 12,
            }],
            None,
            1,
            2,
            |_| Ok(()),
        )?;
        assert!(state
            .append_agent_thread_events(
                owner,
                &thread.id,
                vec![AgentEventKind::UserMessage {
                    text: "Over ceiling".into(),
                    context_digest: sha256_hex(b"x"),
                }],
                None,
                1,
                0,
                |_| Ok(()),
            )
            .is_err());

        // Cross-owner thread lookup MUST return NotFound.
        assert!(state.get_agent_thread(other, &thread.id).is_err());
        Ok(())
    }
}

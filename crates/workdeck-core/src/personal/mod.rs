//! Private project work, separate from organization-wide tasks and search.
//! Commands are applied to a disposable candidate, saved and only then published.
mod agent_thread;
pub use agent_thread::{
    compute_agent_event_hash, format_minor_currency, AgentEventKind, AgentThread, AgentThreadEvent,
    AgentThreadStatus, AgentThreadSummary, AgentTurnBudget, L0AgentToolKind, L0ToolExecutionResult,
    PilotAnchorStatus, PilotEvidencePack, PilotGoalItem, PilotGoalsSummary, PilotRoundItem,
    PilotRoundsSummary, PilotThreadsSummary, ThreadReceiptBundle, ThreadReplayReport,
    ThreadToolIoRecord, AGENT_THREAD_GENESIS_HASH, MAX_AGENT_THREADS, MAX_AGENT_THREAD_EVENTS,
    PILOT_EVIDENCE_PACK_SCHEMA_VERSION, THREAD_RECEIPT_SCHEMA_VERSION, TRACK_B_TOTAL_NODES,
};
mod assistant;
pub use assistant::{
    provider_origin_key, same_provider_origin, validate_openai_compatible_url,
    AssistantContextRefs, AssistantRun, AssistantTaskKind, CreateReminderInput,
    DailyBriefingRecord, DailyBriefingStats, ModelProviderMode, OmlxConfig, OmlxConfigUpdate,
    OmlxConfigUpdateInput, PersonalPreferences, ProposedActionKind, ProposedActionStatus,
    ProposedAssistantAction, PublicOmlxConfigView, Reminder, ReminderRecurrence, ReminderStatus,
    UpdateReminderInput, MAX_ASSISTANT_RUNS, MAX_BRIEFINGS, MAX_REMINDERS,
};
mod dated;
pub use dated::DatedPreview;
mod evidence;
pub use evidence::{fixture_improvement_preview, ImprovementPreview, RoundComparison};
mod expectations;
pub use expectations::{Expectation, ExpectationReport, ExpectationStatus, ExpectedTask};
mod goals;
pub use goals::{GoalCommand, GoalRecord, GoalReview, LoadedGoalState, LocalGoalKey};
mod governed;
mod opc_crm;
pub use opc_crm::{
    validate_currency_code, verify_cashflow_chain, CashflowCategory, CashflowKind,
    CreateOpcDealInput, CurrencyFinancialTotals, DealStage, OpcCashflowEntry, OpcDeal,
    OpcFinancialSummary, RecordOpcCashflowInput, UpdateOpcDealInput, MAX_OPC_CASHFLOW,
    MAX_OPC_DEALS, OPC_CASHFLOW_GENESIS_HASH,
};
mod planner;
pub use governed::{Assessment, Attestation, Contract, FrozenTask};
mod improvement;
mod inbox;
pub use inbox::{Capture, Inbox, InboxCommand, Intent, Pattern, Replay};
mod release;
mod rounds;
mod source_impact;
pub use improvement::{Outcomes, Proposal, ProposalState, Version};
pub use release::{Brief, Change, Draft, Entry, Group, Language, Rule, Rules, Verification};
pub use rounds::{Review, Round, RoundCommand};
pub use source_impact::{
    fixture_source_impact, FixtureImpact, NoteStatus, RoundSourceImpact, SourceImpact, SourceStatus,
};

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use uuid::Uuid;

use crate::{PersistedWorkspaceSnapshot, TaskStatus, WorkdeckError, WorkdeckState};
type Result<T> = std::result::Result<T, WorkdeckError>;
fn invalid(s: &str) -> WorkdeckError {
    WorkdeckError::InvalidInput(s.to_owned())
}
fn conflict(s: &str) -> WorkdeckError {
    WorkdeckError::Conflict(s.to_owned())
}
fn absent() -> WorkdeckError {
    WorkdeckError::NotFound("private work item".into())
}
fn field(value: &str, max: usize) -> Result<()> {
    if value.trim().is_empty() || value.contains('\0') || value.chars().count() > max {
        return Err(invalid("empty or overlong task field"));
    }
    Ok(())
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Project {
    pub id: Uuid,
    pub name: String,
    pub tasks: Vec<Delegation>,
    /// First version is the built-in, project-local baseline.
    pub versions: Vec<Version>,
    pub proposals: Vec<Proposal>,
    /// Project-level opt-in. Enables offline suggestions only, never activation.
    #[serde(default)]
    pub auto_replay: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ExecutionMode {
    Rules,
    Magpie,
    Cli,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RunStatus {
    Running,
    Review,
    Returned,
    Accepted,
    Cancelled,
    Failed,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Feedback {
    pub reason: String,
    pub change: Option<Rule>,
    pub replay_after_acceptance: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Run {
    pub id: Uuid,
    pub number: u32,
    pub input: Brief,
    pub policy_version: u32,
    pub rules: Rules,
    pub mode: ExecutionMode,
    pub model: Option<String>,
    pub status: RunStatus,
    pub artifact_id: Uuid,
    pub draft: Option<Draft>,
    /// External notes are kept apart from verified material and never become rules.
    pub note: Option<String>,
    pub feedback: Option<Feedback>,
    pub started_at: DateTime<Utc>,
    pub reviewed_at: Option<DateTime<Utc>>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Delegation {
    pub id: Uuid,
    pub owner: String,
    pub brief: Brief,
    pub status: TaskStatus,
    pub cancelled: bool,
    pub runs: Vec<Run>,
}

impl Delegation {
    fn editable(&self) -> Result<()> {
        if self.status != TaskStatus::Backlog || self.cancelled {
            return Err(conflict("task is not editable"));
        }
        Ok(())
    }
    fn new(owner: &str, brief: Brief) -> Result<Self> {
        brief.validate()?;
        Ok(Self {
            id: Uuid::new_v4(),
            owner: owner.into(),
            brief,
            status: TaskStatus::Backlog,
            cancelled: false,
            runs: vec![],
        })
    }
    fn start(
        &mut self,
        version: Version,
        mode: ExecutionMode,
        model: Option<String>,
    ) -> Result<Uuid> {
        self.editable()?;
        match (&mode, &model) {
            (ExecutionMode::Magpie, Some(id)) => field(id, 180)?,
            (ExecutionMode::Rules | ExecutionMode::Cli, None) => (),
            _ => return Err(invalid("invalid executor binding")),
        }
        if self.runs.len() >= 32 {
            return Err(conflict("attempt limit reached"));
        }
        let mut rules = version.rules;
        if let Some(rule) = self
            .runs
            .last()
            .and_then(|r| r.feedback.as_ref())
            .and_then(|f| f.change)
        {
            rules.insert(rule);
        }
        let id = Uuid::new_v4();
        let mut run = Run {
            id,
            number: self.runs.len() as u32 + 1,
            input: self.brief.clone(),
            policy_version: version.version,
            rules,
            mode,
            model,
            status: RunStatus::Running,
            artifact_id: Uuid::new_v4(),
            draft: None,
            note: None,
            feedback: None,
            started_at: Utc::now(),
            reviewed_at: None,
        };
        self.status = TaskStatus::InProgress;
        if mode == ExecutionMode::Rules {
            run.finish(None)?;
            self.status = TaskStatus::InReview;
        }
        self.runs.push(run);
        Ok(id)
    }
}

impl Run {
    fn finish(&mut self, note: Option<String>) -> Result<()> {
        if self.status != RunStatus::Running {
            return Err(conflict("attempt is no longer current"));
        }
        if let Some(v) = &note {
            field(v, 8000)?;
        }
        let draft = release::render(&self.input, &self.rules);
        let checks = release::checks(&self.input, &draft);
        if !checks["coverage"] || !checks["routing"] {
            return Err(conflict("draft failed source verification"));
        }
        self.draft = Some(draft);
        self.status = RunStatus::Review;
        self.note = note;
        Ok(())
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Event {
    pub revision: u64,
    pub action: String,
    pub target: Uuid,
    pub at: DateTime<Utc>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Desk {
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub goals: Vec<GoalRecord>,
    #[serde(default)]
    pub rounds: Vec<Round>,
    #[serde(default)]
    pub inbox: Inbox,
    pub revision: u64,
    pub preferred: bool,
    pub projects: Vec<Project>,
    pub events: Vec<Event>,
    /// Last committed detached authority log sequence observed by this desk snapshot.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub authority_anchor_seq: Option<u64>,
    /// Personal Assistant model configuration (`LocalOmlx`, `OpenAiCompatible`, or `CompanyDefault`).
    /// Server-side `api_key` is redacted before returning `Desk` over public APIs.
    #[serde(default)]
    pub omlx: OmlxConfig,
    /// Owner-local UI preferences and first-launch onboarding state.
    #[serde(default)]
    pub preferences: PersonalPreferences,
    /// Recent personal assistant runs (capped at 100 most recent).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub assistant_runs: Vec<AssistantRun>,
    /// Personal reminders (capped at 500).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub reminders: Vec<Reminder>,
    /// Generated daily briefings (capped at 60 most recent).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub briefings: Vec<DailyBriefingRecord>,
    /// One-Person Company (OPC) client deals pipeline (capped at 500).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub deals: Vec<OpcDeal>,
    /// Tamper-evident SHA-256 hash-chained OPC cashflow ledger (capped at 5000).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub cashflow: Vec<OpcCashflowEntry>,
    /// Multi-turn V4.0-governed conversational Agent Threads (capped at 60).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub agent_threads: Vec<AgentThread>,
}

impl Desk {
    /// Returns a clone of this desk safe for public API serialization with `omlx.api_key` stripped.
    pub fn redacted_for_api(&self) -> Self {
        let mut copy = self.clone();
        copy.omlx.api_key = None;
        copy
    }

    /// Returns a secret-free [`PublicOmlxConfigView`] reflecting whether `omlx.api_key` is stored.
    pub fn to_public_omlx_view(&self) -> PublicOmlxConfigView {
        self.omlx.to_public_view()
    }
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct Receipt {
    pub revision: u64,
    pub target: Uuid,
    pub request_digest: String,
}

/// Internal owner-indexed records. API views return only the current desk.
#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct PersonalState {
    owners: BTreeMap<String, Desk>,
    receipts: BTreeMap<String, BTreeMap<Uuid, Receipt>>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Mutation {
    pub request_id: Uuid,
    pub expected_revision: u64,
    pub command: Command,
}

/// No caller may supply an actor, output, grant, score, published policy, or raw program.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum Command {
    Goal {
        input: GoalCommand,
    },
    Round {
        input: RoundCommand,
    },
    Inbox {
        input: InboxCommand,
    },
    Prefer {
        personal: bool,
    },
    Project {
        name: String,
    },
    Plan {
        project_id: Uuid,
        brief: Brief,
    },
    Edit {
        task_id: Uuid,
        brief: Brief,
    },
    Start {
        task_id: Uuid,
        mode: ExecutionMode,
        #[serde(default)]
        model: Option<String>,
    },
    Cancel {
        task_id: Uuid,
    },
    Return {
        run_id: Uuid,
        artifact_id: Uuid,
        feedback: Feedback,
    },
    Accept {
        run_id: Uuid,
        artifact_id: Uuid,
        confirmed: bool,
    },
    Reflect {
        run_id: Uuid,
        rule: Option<Rule>,
    },
    Decide {
        project_id: Uuid,
        proposal_id: Uuid,
        enable: bool,
    },
    Observe {
        project_id: Uuid,
        enabled: bool,
    },
    Rollback {
        project_id: Uuid,
        version: u32,
    },
}

impl Command {
    pub fn action(&self) -> &'static str {
        match self {
            Self::Goal { input } => input.action(),
            Self::Round { input } => input.action(),
            Self::Inbox { input } => input.action(),
            Self::Prefer { .. } => "personal.layout.set",
            Self::Project { .. } => "personal.project.create",
            Self::Plan { .. } => "personal.delegation.plan",
            Self::Edit { .. } => "personal.delegation.edit",
            Self::Start {
                mode: ExecutionMode::Rules,
                ..
            } => "personal.run.start",
            Self::Start { .. } => "personal.run.delegate",
            Self::Cancel { .. } => "personal.run.cancel",
            Self::Return { .. } => "personal.review.return",
            Self::Accept { .. } => "personal.review.accept",
            Self::Reflect { .. } => "personal.rsi.replay",
            Self::Decide { enable: true, .. } => "personal.rsi.enable",
            Self::Decide { .. } => "personal.rsi.dismiss",
            Self::Observe { enabled: true, .. } => "personal.rsi.observe",
            Self::Observe { enabled: false, .. } => "personal.rsi.pause",
            Self::Rollback { .. } => "personal.rsi.rollback",
        }
    }
}

impl Project {
    fn task_mut(&mut self, id: Uuid) -> Result<&mut Delegation> {
        self.tasks
            .iter_mut()
            .find(|t| t.id == id)
            .ok_or_else(absent)
    }

    fn review(
        &mut self,
        run_id: Uuid,
        artifact_id: Uuid,
        feedback: Option<Feedback>,
    ) -> Result<Uuid> {
        let active = self.current()?.clone();
        let task = self
            .tasks
            .iter_mut()
            .find(|t| t.runs.iter().any(|r| r.id == run_id))
            .ok_or_else(absent)?;
        let previous = task
            .runs
            .iter()
            .rev()
            .nth(1)
            .and_then(|r| r.feedback.clone());
        let run = task.runs.last_mut().ok_or_else(absent)?;
        if run.id != run_id
            || run.artifact_id != artifact_id
            || run.status != RunStatus::Review
            || task.status != TaskStatus::InReview
        {
            return Err(conflict("review targets a stale draft"));
        }
        run.reviewed_at = Some(Utc::now());
        if let Some(f) = feedback {
            field(&f.reason, 500)?;
            if f.replay_after_acceptance && f.change.is_none() {
                return Err(invalid("choose a correction to replay"));
            }
            run.status = RunStatus::Returned;
            run.feedback = Some(f);
            task.status = TaskStatus::Backlog;
            return Ok(run_id);
        }
        run.status = RunStatus::Accepted;
        task.status = TaskStatus::Done;
        let same_version = run.policy_version == active.version;
        if same_version {
            let explicit = previous
                .as_ref()
                .filter(|f| f.replay_after_acceptance)
                .and_then(|f| f.change)
                .filter(|rule| !active.rules.contains(rule));
            // A one-off correction remains one-off even in a subscribed project.
            if let Some(rule) = explicit {
                self.suggest(run_id, rule)?;
            } else if previous.is_none()
                && self.auto_replay
                && !self
                    .proposals
                    .iter()
                    .any(|p| p.state == ProposalState::Pending)
                && self.outcomes().observation
                    != waybook_eval::improvement::Observation::ReviewRegression
            {
                if let Some(rule) = self.best_candidate(run_id, true)? {
                    self.suggest(run_id, rule)?;
                }
            }
        }
        Ok(run_id)
    }

    fn reflect(&mut self, run_id: Uuid, rule: Option<Rule>) -> Result<Uuid> {
        let selected = match rule {
            Some(value) => value,
            None => self
                .best_candidate(run_id, false)?
                .ok_or_else(|| conflict("no further verified improvement for this example"))?,
        };
        self.suggest(run_id, selected)
    }

    fn best_candidate(&self, run_id: Uuid, skip_dismissed: bool) -> Result<Option<Rule>> {
        let run = self
            .tasks
            .iter()
            .flat_map(|t| &t.runs)
            .find(|r| r.id == run_id)
            .ok_or_else(absent)?;
        let current = self.current()?;
        // Evaluate every permitted one-step change. Prefer transferable gains
        // on real examples and holdouts, with a deterministic tie break.
        let mut best = None;
        for rule in [
            Rule::InlineEvidence,
            Rule::RisksFirst,
            Rule::FollowupChecklist,
        ] {
            if current.rules.contains(&rule)
                || (skip_dismissed
                    && self.proposals.iter().any(|trial| {
                        trial.rule == rule
                            && trial.base_version == current.version
                            && trial.state == ProposalState::Dismissed
                    }))
            {
                continue;
            }
            let test = self.experiment(run, rule)?;
            if test.comparison.reviewable() {
                let gain = test
                    .comparison
                    .passed_after
                    .saturating_sub(test.comparison.passed_before);
                if best.is_none_or(|(_, score)| gain > score) {
                    best = Some((rule, gain));
                }
            }
        }
        Ok(best.map(|(rule, _)| rule))
    }
}

impl Desk {
    pub fn project_for_run(&self, id: Uuid) -> Result<&Project> {
        self.projects
            .iter()
            .find(|p| p.tasks.iter().any(|t| t.runs.iter().any(|r| r.id == id)))
            .ok_or_else(absent)
    }

    fn project_mut(&mut self, id: Uuid) -> Result<&mut Project> {
        self.projects
            .iter_mut()
            .find(|p| p.id == id)
            .ok_or_else(absent)
    }
    fn for_task_mut(&mut self, id: Uuid) -> Result<&mut Project> {
        self.projects
            .iter_mut()
            .find(|p| p.tasks.iter().any(|t| t.id == id))
            .ok_or_else(absent)
    }
    fn record(&mut self, action: &str, target: Uuid) -> Result<()> {
        self.revision = self
            .revision
            .checked_add(1)
            .ok_or_else(|| conflict("revision limit"))?;
        self.events.push(Event {
            revision: self.revision,
            action: action.into(),
            target,
            at: Utc::now(),
        });
        Ok(())
    }

    fn apply(&mut self, owner: &str, command: Command) -> Result<Uuid> {
        let action = command.action();
        let target = match command {
            Command::Goal { input } => self.goal(owner, input)?,
            Command::Round { input } => self.round(owner, input)?,
            Command::Inbox { input } => self.intake(owner, input)?,
            Command::Prefer { personal } => {
                self.preferred = personal;
                Uuid::nil()
            }
            Command::Project { name } => {
                field(&name, 90)?;
                if self.projects.len() >= 64 {
                    return Err(conflict("project limit reached"));
                }
                let id = Uuid::new_v4();
                self.projects.push(Project {
                    id,
                    name: name.trim().into(),
                    tasks: vec![],
                    versions: vec![Version::initial(owner)],
                    proposals: vec![],
                    auto_replay: false,
                });
                id
            }
            Command::Plan { project_id, brief } => {
                let p = self.project_mut(project_id)?;
                if p.tasks.len() >= 200 {
                    return Err(conflict("project task limit reached"));
                }
                let task = Delegation::new(owner, brief)?;
                let id = task.id;
                p.tasks.push(task);
                id
            }
            Command::Edit { task_id, brief } => {
                if self.in_governed_round(task_id) {
                    return Err(conflict("brief frozen; settle and approve a new contract"));
                }
                brief.validate()?;
                let t = self.for_task_mut(task_id)?.task_mut(task_id)?;
                t.editable()?;
                t.brief = brief;
                task_id
            }
            Command::Start {
                task_id,
                mode,
                model,
            } => {
                self.reserve_attempt(task_id, mode)?;
                let project = self.for_task_mut(task_id)?;
                let version = project.current()?.clone();
                project.task_mut(task_id)?.start(version, mode, model)?
            }
            Command::Cancel { task_id } => {
                let task = self.for_task_mut(task_id)?.task_mut(task_id)?;
                if task.status == TaskStatus::Done || task.cancelled {
                    return Err(conflict("task already closed"));
                }
                if let Some(r) = task
                    .runs
                    .last_mut()
                    .filter(|r| matches!(r.status, RunStatus::Running | RunStatus::Review))
                {
                    r.status = RunStatus::Cancelled;
                }
                task.cancelled = true;
                task.status = TaskStatus::Backlog;
                task_id
            }
            Command::Return {
                run_id,
                artifact_id,
                feedback,
            } => {
                let project = self.project_for_run(run_id)?;
                if (feedback.change.is_some() || feedback.replay_after_acceptance)
                    && project
                        .tasks
                        .iter()
                        .any(|t| self.was_governed(t.id) && t.runs.iter().any(|r| r.id == run_id))
                {
                    return Err(conflict(
                        "return the governed draft without changing its rules",
                    ));
                }
                let project = project.id;
                self.project_mut(project)?
                    .review(run_id, artifact_id, Some(feedback))?
            }
            Command::Accept {
                run_id,
                artifact_id,
                confirmed,
            } => {
                if !confirmed {
                    return Err(invalid("explicit confirmation required"));
                }
                let project = self.project_for_run(run_id)?;
                if project
                    .tasks
                    .iter()
                    .any(|t| self.was_governed(t.id) && t.runs.iter().any(|r| r.id == run_id))
                {
                    return Err(conflict("governed delivery needs its contract review"));
                }
                let project = project.id;
                self.project_mut(project)?
                    .review(run_id, artifact_id, None)?
            }
            Command::Reflect { run_id, rule } => {
                let project = self.project_for_run(run_id)?.id;
                self.project_mut(project)?.reflect(run_id, rule)?
            }
            Command::Decide {
                project_id,
                proposal_id,
                enable,
            } => {
                self.project_mut(project_id)?
                    .decide(owner, proposal_id, enable)?;
                proposal_id
            }
            Command::Observe {
                project_id,
                enabled,
            } => {
                self.project_mut(project_id)?.auto_replay = enabled;
                project_id
            }
            Command::Rollback {
                project_id,
                version,
            } => {
                self.project_mut(project_id)?.rollback(owner, version)?;
                project_id
            }
        };
        self.record(action, target)?;
        Ok(target)
    }

    fn finish(&mut self, run_id: Uuid, result: std::result::Result<String, String>) -> Result<()> {
        let task = self
            .projects
            .iter_mut()
            .flat_map(|p| &mut p.tasks)
            .find(|t| t.runs.last().is_some_and(|r| r.id == run_id))
            .ok_or_else(absent)?;
        let run = task.runs.last_mut().ok_or_else(absent)?;
        if task.cancelled || run.status != RunStatus::Running {
            return Err(conflict("late output quarantined"));
        }
        let action = match result {
            Ok(note) => {
                run.finish(Some(note))?;
                task.status = TaskStatus::InReview;
                "personal.run.delivered"
            }
            Err(reason) => {
                field(&reason, 240)?;
                run.status = RunStatus::Failed;
                run.note = Some(reason);
                task.status = TaskStatus::Backlog;
                "personal.run.failed"
            }
        };
        self.record(action, run_id)
    }

    fn validate(&self, owner: &str) -> Result<()> {
        if self.events.len() as u64 != self.revision
            || self
                .events
                .iter()
                .enumerate()
                .any(|(i, e)| e.revision != i as u64 + 1)
        {
            return Err(invalid("invalid private event sequence"));
        }
        let mut ids = BTreeSet::new();
        self.inbox.validate(self, &mut ids)?;
        for p in &self.projects {
            if !ids.insert(p.id) {
                return Err(invalid("duplicate project ID"));
            }
            field(&p.name, 90)?;
            p.validate_versions(owner)?;
            for t in &p.tasks {
                if t.owner != owner || !ids.insert(t.id) {
                    return Err(invalid("invalid private task owner or ID"));
                }
                t.brief.validate()?;
                for (i, r) in t.runs.iter().enumerate() {
                    r.input.validate()?;
                    if !ids.insert(r.id)
                        || !ids.insert(r.artifact_id)
                        || r.number as usize != i + 1
                        || !p
                            .versions
                            .iter()
                            .any(|v| v.version == r.policy_version && v.rules.is_subset(&r.rules))
                    {
                        return Err(invalid("inconsistent private run provenance"));
                    }
                    if matches!(
                        r.status,
                        RunStatus::Accepted | RunStatus::Review | RunStatus::Returned
                    ) && r.draft.as_ref() != Some(&release::render(&r.input, &r.rules))
                    {
                        return Err(invalid("invalid release artifact"));
                    }
                }
                let expected = match t.runs.last().map(|r| r.status) {
                    Some(RunStatus::Accepted) => TaskStatus::Done,
                    Some(RunStatus::Review) => TaskStatus::InReview,
                    Some(RunStatus::Running) => TaskStatus::InProgress,
                    _ => TaskStatus::Backlog,
                };
                if expected != t.status || t.cancelled && expected != TaskStatus::Backlog {
                    return Err(invalid("private task state does not match run"));
                }
            }
        }
        self.validate_goals(owner, &mut ids)?;
        self.validate_rounds(owner, &mut ids)?;
        self.validate_assistant()?;
        self.validate_opc_crm()?;
        self.validate_agent_threads(owner)
    }
}

impl PersonalState {
    pub(crate) fn owner_desk(&self, owner: &str) -> Option<&Desk> {
        self.owners.get(owner)
    }

    pub(crate) fn redact_secrets(&mut self) {
        for desk in self.owners.values_mut() {
            desk.omlx.api_key = None;
        }
    }

    pub(crate) fn validate(&self) -> Result<()> {
        for (user, desk) in &self.owners {
            desk.validate(user)?;
        }
        Ok(())
    }

    /// A process that restarted no longer owns any pending external attempt.
    /// Never replay a model call automatically during snapshot recovery.
    pub(crate) fn interrupt(&mut self) -> Result<()> {
        for desk in self.owners.values_mut() {
            let pending: Vec<_> = desk
                .projects
                .iter()
                .flat_map(|p| &p.tasks)
                .filter_map(|t| t.runs.last())
                .filter(|r| r.status == RunStatus::Running)
                .map(|r| r.id)
                .collect();
            for id in pending {
                desk.finish(id, Err("interrupted".into()))?
            }
        }
        Ok(())
    }

    fn submit(&mut self, owner: &str, input: Mutation) -> Result<(Receipt, bool)> {
        if input.request_id.is_nil() {
            return Err(invalid("missing request identifier"));
        }
        let digest = cordon_core::canonical_json_digest(
            &serde_json::to_value(&input).map_err(|_| invalid("invalid command"))?,
        )?;
        let receipts = self.receipts.entry(owner.to_owned()).or_default();
        if let Some(previous) = receipts.get(&input.request_id) {
            if digest != previous.request_digest {
                return Err(conflict("request key reused with different content"));
            }
            return Ok((previous.clone(), true));
        }
        let desk = self.owners.entry(owner.to_owned()).or_default();
        if input.expected_revision != desk.revision {
            return Err(conflict("workspace changed; refresh before continuing"));
        }
        let target = desk.apply(owner, input.command)?;
        let receipt = Receipt {
            revision: desk.revision,
            target,
            request_digest: digest,
        };
        receipts.insert(input.request_id, receipt.clone());
        Ok((receipt, false))
    }
}

impl WorkdeckState {
    /// Bootstrap the owner, opening preference and initial channels in the
    /// same durable write. A failed write must leave first-run setup available.
    pub fn bootstrap_with_preferences(
        &self,
        org: String,
        email: String,
        display: String,
        password_hash: String,
        personal: bool,
        save: impl FnOnce(&PersistedWorkspaceSnapshot) -> Result<()>,
    ) -> Result<crate::UserAccount> {
        let mut ws = self
            .workspace
            .write()
            .map_err(|_| WorkdeckError::Internal("workspace lock poisoned".into()))?;
        let mut candidate = crate::workspace::WorkspaceStore::from_snapshot(ws.to_snapshot())?;
        let owner = candidate.bootstrap_organization(org, email, display, password_hash)?;
        if personal {
            candidate.personal.submit(
                &owner.id,
                Mutation {
                    request_id: Uuid::new_v4(),
                    expected_revision: 0,
                    command: Command::Prefer { personal: true },
                },
            )?;
        }
        let ops = self
            .ops
            .read()
            .map_err(|_| WorkdeckError::Internal("ops lock poisoned".into()))?;
        let mut snapshot = candidate.to_snapshot();
        snapshot.operations = ops.snapshot()?;
        save(&snapshot)?;
        *ws = candidate;
        Ok(owner)
    }

    /// Returns `owner`'s personal [`Desk`] with `omlx.api_key` strictly stripped so
    /// public HTTP responses (such as `GET /api/personal`) can never leak server-side secrets.
    ///
    /// Server runtime inference code should use [`WorkdeckState::personal_omlx_config_secret`]
    /// or [`WorkdeckState::resolve_effective_assistant_model`].
    pub fn personal_desk(&self, owner: &str) -> Result<Desk> {
        let ws = self
            .workspace
            .read()
            .map_err(|_| WorkdeckError::Internal("workspace lock poisoned".into()))?;
        Ok(ws
            .personal
            .owners
            .get(owner)
            .map_or_else(Desk::default, Desk::redacted_for_api))
    }

    /// Explicit alias for [`WorkdeckState::personal_desk`] returning an API-safe redacted [`Desk`].
    pub fn personal_desk_public(&self, owner: &str) -> Result<Desk> {
        self.personal_desk(owner)
    }

    /// Returns the secret-free [`PublicOmlxConfigView`] for `owner`, accurately reporting
    /// `api_key_configured` without ever exposing the raw `api_key`.
    pub fn personal_omlx_config_public(&self, owner: &str) -> Result<PublicOmlxConfigView> {
        let ws = self
            .workspace
            .read()
            .map_err(|_| WorkdeckError::Internal("workspace lock poisoned".into()))?;
        Ok(ws.personal.owners.get(owner).map_or_else(
            || OmlxConfig::default().to_public_view(),
            Desk::to_public_omlx_view,
        ))
    }

    /// Returns the unredacted personal [`OmlxConfig`] for `owner` (server runtime only;
    /// NEVER serialize directly to HTTP responses).
    pub fn personal_omlx_config_secret(&self, owner: &str) -> Result<OmlxConfig> {
        let ws = self
            .workspace
            .read()
            .map_err(|_| WorkdeckError::Internal("workspace lock poisoned".into()))?;
        Ok(ws
            .personal
            .owners
            .get(owner)
            .map_or_else(OmlxConfig::default, |d| d.omlx.clone()))
    }
    pub fn prefer_personal(&self, owner: &str) -> Result<bool> {
        let ws = self
            .workspace
            .read()
            .map_err(|_| WorkdeckError::Internal("workspace lock poisoned".into()))?;
        Ok(ws.personal.owners.get(owner).is_some_and(|d| d.preferred))
    }
    /// Atomically propose, persist and publish. The transaction never awaits a model.
    fn personal_commit<T>(
        &self,
        apply: impl FnOnce(&mut PersonalState) -> Result<T>,
        save: impl FnOnce(&PersistedWorkspaceSnapshot) -> Result<()>,
    ) -> Result<T> {
        let mut ws = self
            .workspace
            .write()
            .map_err(|_| WorkdeckError::Internal("workspace lock poisoned".into()))?;
        let mut snapshot = ws.to_snapshot();
        let result = apply(&mut snapshot.personal)?;
        let ops = self
            .ops
            .read()
            .map_err(|_| WorkdeckError::Internal("ops lock poisoned".into()))?;
        snapshot.operations = ops.snapshot()?;
        save(&snapshot)?;
        ws.personal = snapshot.personal;
        Ok(result)
    }

    pub fn submit_personal(
        &self,
        owner: &str,
        request: Mutation,
        save: impl FnOnce(&PersistedWorkspaceSnapshot) -> Result<()>,
    ) -> Result<(Receipt, bool)> {
        self.personal_commit(|state| state.submit(owner, request), save)
    }

    /// Records the latest committed detached authority anchor sequence observed by `owner`'s desk.
    pub fn record_personal_anchor_seq(
        &self,
        owner: &str,
        sequence: u64,
        save: impl FnOnce(&PersistedWorkspaceSnapshot) -> Result<()>,
    ) -> Result<()> {
        self.personal_commit(
            |state| {
                let desk = state.owners.entry(owner.to_owned()).or_default();
                let next = desk
                    .authority_anchor_seq
                    .map_or(sequence, |prev| prev.max(sequence));
                desk.authority_anchor_seq = Some(next);
                Ok(())
            },
            save,
        )
    }

    /// For a trusted host only. No HTTP endpoint accepts a model-supplied status.
    pub fn finish_personal(
        &self,
        owner: &str,
        run_id: Uuid,
        output: std::result::Result<String, String>,
        save: impl FnOnce(&PersistedWorkspaceSnapshot) -> Result<()>,
    ) -> Result<()> {
        self.personal_commit(
            |state| {
                state
                    .owners
                    .get_mut(owner)
                    .ok_or_else(absent)?
                    .finish(run_id, output)
            },
            save,
        )
    }

    /// Validates, enforces organization `allow_personal_model_override` policy, and persists
    /// the owner's [`OmlxConfig`] (legacy API retained for backward compatibility; returns an
    /// API-safe redacted copy without `api_key`).
    pub fn update_personal_omlx_config(
        &self,
        owner: &str,
        mut config: OmlxConfig,
        save: impl FnOnce(&PersistedWorkspaceSnapshot) -> Result<()>,
    ) -> Result<OmlxConfig> {
        let mut ws = self
            .workspace
            .write()
            .map_err(|_| WorkdeckError::Internal("workspace lock poisoned".into()))?;
        let is_admin = ws
            .get_user(owner)
            .is_some_and(|u| u.active && u.role.is_admin_or_owner());
        if !is_admin
            && !ws.org_defaults().allow_personal_model_override
            && config.provider_mode != ModelProviderMode::CompanyDefault
        {
            return Err(WorkdeckError::Forbidden(
                "organization policy disables personal model overrides; use company_default mode"
                    .into(),
            ));
        }

        config.validate()?;
        config.provider_name = config.provider_name.trim().to_owned();
        config.model = config.model.trim().to_owned();
        if let Some(ref mut path) = config.settings_path {
            *path = path.trim().to_owned();
        }
        let redacted = config.redacted();
        let mut snapshot = ws.to_snapshot();
        let desk = snapshot
            .personal
            .owners
            .entry(owner.to_owned())
            .or_default();
        desk.omlx = config;
        let ops = self
            .ops
            .read()
            .map_err(|_| WorkdeckError::Internal("ops lock poisoned".into()))?;
        snapshot.operations = ops.snapshot()?;
        save(&snapshot)?;
        ws.personal = snapshot.personal;
        Ok(redacted)
    }

    /// Validates, enforces organization `allow_personal_model_override` policy, and atomically
    /// persists `owner`'s [`OmlxConfigUpdate`], returning a secret-free [`PublicOmlxConfigView`].
    ///
    /// When `!is_admin` and `org_defaults.allow_personal_model_override == false`, any resulting
    /// configuration with a mode other than [`ModelProviderMode::CompanyDefault`] fails with
    /// [`WorkdeckError::Forbidden`].
    pub fn update_personal_omlx_config_v2(
        &self,
        owner: &str,
        is_admin: bool,
        update: OmlxConfigUpdate,
        save: impl FnOnce(&PersistedWorkspaceSnapshot) -> Result<()>,
    ) -> Result<PublicOmlxConfigView> {
        let (_, public) =
            self.update_personal_settings_atomic(owner, is_admin, None, Some(update), save)?;
        Ok(public)
    }

    /// Atomically validates and persists `owner`'s optional [`PersonalPreferences`] and optional
    /// [`OmlxConfigUpdate`] in a single snapshot commit, enforcing organization model override
    /// policy before publishing.
    pub fn update_personal_settings_atomic(
        &self,
        owner: &str,
        is_admin: bool,
        preferences: Option<PersonalPreferences>,
        model_update: Option<OmlxConfigUpdate>,
        save: impl FnOnce(&PersistedWorkspaceSnapshot) -> Result<()>,
    ) -> Result<(PersonalPreferences, PublicOmlxConfigView)> {
        if let Some(ref prefs) = preferences {
            prefs.validate()?;
        }

        let mut ws = self
            .workspace
            .write()
            .map_err(|_| WorkdeckError::Internal("workspace lock poisoned".into()))?;
        let allow_override = ws.org_defaults().allow_personal_model_override;
        let mut snapshot = ws.to_snapshot();
        let desk = snapshot
            .personal
            .owners
            .entry(owner.to_owned())
            .or_default();

        if let Some(update) = model_update {
            let next_mode = update.provider_mode.unwrap_or(desk.omlx.provider_mode);
            if !is_admin && !allow_override && next_mode != ModelProviderMode::CompanyDefault {
                return Err(WorkdeckError::Forbidden(
                    "organization policy disables personal model overrides; use company_default mode"
                        .into(),
                ));
            }
            desk.omlx = update.apply_onto(&desk.omlx)?;
        }

        if let Some(prefs) = preferences {
            desk.preferences = prefs;
        }

        let out_prefs = desk.preferences.clone();
        let out_model = desk.omlx.to_public_view();

        let ops = self
            .ops
            .read()
            .map_err(|_| WorkdeckError::Internal("ops lock poisoned".into()))?;
        snapshot.operations = ops.snapshot()?;
        save(&snapshot)?;
        ws.personal = snapshot.personal;
        Ok((out_prefs, out_model))
    }

    /// Validates and atomically persists `owner`'s [`PersonalPreferences`].
    pub fn update_personal_preferences(
        &self,
        owner: &str,
        prefs: PersonalPreferences,
        save: impl FnOnce(&PersistedWorkspaceSnapshot) -> Result<()>,
    ) -> Result<PersonalPreferences> {
        prefs.validate()?;
        self.personal_commit(
            |state| {
                let desk = state.owners.entry(owner.to_owned()).or_default();
                desk.preferences = prefs.clone();
                Ok(prefs)
            },
            save,
        )
    }

    /// Resolves the effective assistant model for `owner` (server runtime only;
    /// NEVER serialize directly — project via [`crate::EffectiveAssistantModel::to_public_summary`]).
    ///
    /// Resolution precedence:
    /// 1. When `!is_admin` and organization `allow_personal_model_override == false`,
    ///    uses `org_defaults.default_model` if enabled (`"company_default"`), else `"unconfigured"`.
    /// 2. When `owner`'s personal mode is [`ModelProviderMode::CompanyDefault`], uses
    ///    `org_defaults.default_model` if both personal and company models are enabled
    ///    (`"company_default"`), else `"unconfigured"`.
    /// 3. Otherwise uses `owner`'s personal model when `enabled == true` (`"personal"`),
    ///    falling back to `org_defaults.default_model` when enabled (`"company_default"`),
    ///    or `"unconfigured"` if neither is enabled.
    pub fn resolve_effective_assistant_model(
        &self,
        owner: &str,
        is_admin: bool,
    ) -> Result<crate::EffectiveAssistantModel> {
        let ws = self
            .workspace
            .read()
            .map_err(|_| WorkdeckError::Internal("workspace lock poisoned".into()))?;
        let org_defaults = ws.org_defaults();
        let personal = ws
            .personal
            .owners
            .get(owner)
            .map_or_else(OmlxConfig::default, |d| d.omlx.clone());

        if !is_admin && !org_defaults.allow_personal_model_override {
            if org_defaults.default_model.enabled {
                return Ok(crate::EffectiveAssistantModel {
                    source: "company_default",
                    config: org_defaults.default_model,
                });
            }
            let mut disabled = org_defaults.default_model.redacted();
            disabled.enabled = false;
            return Ok(crate::EffectiveAssistantModel {
                source: "unconfigured",
                config: disabled,
            });
        }

        if personal.provider_mode == ModelProviderMode::CompanyDefault {
            if personal.enabled && org_defaults.default_model.enabled {
                return Ok(crate::EffectiveAssistantModel {
                    source: "company_default",
                    config: org_defaults.default_model,
                });
            }
            let mut disabled = org_defaults.default_model.redacted();
            disabled.enabled = false;
            return Ok(crate::EffectiveAssistantModel {
                source: "unconfigured",
                config: disabled,
            });
        }

        if personal.enabled {
            return Ok(crate::EffectiveAssistantModel {
                source: "personal",
                config: personal,
            });
        }

        if org_defaults.default_model.enabled {
            return Ok(crate::EffectiveAssistantModel {
                source: "company_default",
                config: org_defaults.default_model,
            });
        }

        Ok(crate::EffectiveAssistantModel {
            source: "unconfigured",
            config: personal.redacted(),
        })
    }

    /// Verifies optional goal binding and persists a new [`AssistantRun`] (capped at 100 most recent).
    pub fn record_personal_assistant_run(
        &self,
        owner: &str,
        run: AssistantRun,
        save: impl FnOnce(&PersistedWorkspaceSnapshot) -> Result<()>,
    ) -> Result<AssistantRun> {
        self.personal_commit(
            |state| {
                let desk = state.owners.entry(owner.to_owned()).or_default();
                desk.record_assistant_run(owner, run)
            },
            save,
        )
    }

    /// Records an explicit approve/reject/fail decision for a pending [`ProposedAssistantAction`].
    #[allow(clippy::too_many_arguments)]
    pub fn decide_personal_assistant_action(
        &self,
        owner: &str,
        run_id: Uuid,
        action_id: Uuid,
        status: ProposedActionStatus,
        receipt_ref: Option<String>,
        error: Option<String>,
        save: impl FnOnce(&PersistedWorkspaceSnapshot) -> Result<()>,
    ) -> Result<ProposedAssistantAction> {
        self.personal_commit(
            |state| {
                state
                    .owners
                    .get_mut(owner)
                    .ok_or_else(absent)?
                    .decide_assistant_action(run_id, action_id, status, receipt_ref, error)
            },
            save,
        )
    }

    /// Creates and persists a personal [`Reminder`] for `owner`.
    pub fn create_personal_reminder(
        &self,
        owner: &str,
        input: CreateReminderInput,
        save: impl FnOnce(&PersistedWorkspaceSnapshot) -> Result<()>,
    ) -> Result<Reminder> {
        self.personal_commit(
            |state| {
                let desk = state.owners.entry(owner.to_owned()).or_default();
                desk.add_reminder(input)
            },
            save,
        )
    }

    /// Updates an existing personal [`Reminder`] (edit, snooze, dismiss, or complete/recur).
    pub fn update_personal_reminder(
        &self,
        owner: &str,
        id: Uuid,
        update: UpdateReminderInput,
        save: impl FnOnce(&PersistedWorkspaceSnapshot) -> Result<()>,
    ) -> Result<Reminder> {
        self.personal_commit(
            |state| {
                state
                    .owners
                    .get_mut(owner)
                    .ok_or_else(absent)?
                    .update_reminder(id, update)
            },
            save,
        )
    }

    /// Atomically scans all owner desks for unnotified due reminders at `now`,
    /// marks `notified_at = Some(now)`, persists via `save`, and returns `(owner_id, reminder)` pairs.
    pub fn claim_due_personal_reminders(
        &self,
        now: DateTime<Utc>,
        save: impl FnOnce(&PersistedWorkspaceSnapshot) -> Result<()>,
    ) -> Result<Vec<(String, Reminder)>> {
        {
            let ws = self
                .workspace
                .read()
                .map_err(|_| WorkdeckError::Internal("workspace lock poisoned".into()))?;
            let any_due = ws.personal.owners.values().any(|desk| {
                desk.reminders
                    .iter()
                    .any(|r| r.is_due_at(now) && r.notified_at.is_none())
            });
            if !any_due {
                return Ok(Vec::new());
            }
        }

        let mut ws = self
            .workspace
            .write()
            .map_err(|_| WorkdeckError::Internal("workspace lock poisoned".into()))?;
        let mut snapshot = ws.to_snapshot();
        let mut claimed = Vec::new();
        for (owner, desk) in &mut snapshot.personal.owners {
            let due = desk.due_reminders_unnotified(now);
            if due.is_empty() {
                continue;
            }
            let ids: Vec<Uuid> = due.iter().map(|r| r.id).collect();
            let _ = desk.mark_reminders_notified(&ids, now);
            for id in ids {
                if let Some(updated) = desk.reminders.iter().find(|r| r.id == id) {
                    claimed.push((owner.clone(), updated.clone()));
                }
            }
        }
        if claimed.is_empty() {
            return Ok(Vec::new());
        }
        let ops = self
            .ops
            .read()
            .map_err(|_| WorkdeckError::Internal("ops lock poisoned".into()))?;
        snapshot.operations = ops.snapshot()?;
        save(&snapshot)?;
        ws.personal = snapshot.personal;
        Ok(claimed)
    }

    /// Validates and persists a [`DailyBriefingRecord`] (capped at 60 most recent).
    pub fn record_personal_briefing(
        &self,
        owner: &str,
        briefing: DailyBriefingRecord,
        save: impl FnOnce(&PersistedWorkspaceSnapshot) -> Result<()>,
    ) -> Result<DailyBriefingRecord> {
        self.personal_commit(
            |state| {
                let desk = state.owners.entry(owner.to_owned()).or_default();
                desk.record_briefing(briefing)
            },
            save,
        )
    }

    /// Computes combined personal-desk and workspace daily briefing counters at `now`.
    pub fn personal_briefing_stats(
        &self,
        owner: &str,
        now: DateTime<Utc>,
    ) -> Result<DailyBriefingStats> {
        let ws = self
            .workspace
            .read()
            .map_err(|_| WorkdeckError::Internal("workspace lock poisoned".into()))?;
        let mut stats = ws
            .personal
            .owners
            .get(owner)
            .map_or_else(DailyBriefingStats::default, |desk| {
                desk.briefing_desk_stats(now)
            });
        let day_start = now.date_naive().and_hms_opt(0, 0, 0).map(|dt| dt.and_utc());
        let day_end = day_start.map(|s| s + chrono::Duration::days(1));
        stats.today_events = ws.list_calendar_events(day_start, day_end, None).len();
        stats.unread_mails = ws
            .list_mail(owner, Some(crate::MailFolder::Inbox), false, true, None)
            .len();
        stats.open_tasks = ws
            .list_tasks(None)
            .into_iter()
            .filter(|t| t.status != TaskStatus::Done)
            .count();
        stats.pending_approvals = ws
            .list_approvals(Some(crate::ApprovalOverallStatus::Pending))
            .len();
        Ok(stats)
    }

    /// Creates and persists an [`OpcDeal`] on `owner`'s personal desk.
    pub fn create_personal_opc_deal(
        &self,
        owner: &str,
        input: CreateOpcDealInput,
        save: impl FnOnce(&PersistedWorkspaceSnapshot) -> Result<()>,
    ) -> Result<OpcDeal> {
        self.personal_commit(
            |state| {
                let desk = state.owners.entry(owner.to_owned()).or_default();
                desk.add_opc_deal(owner, input)
            },
            save,
        )
    }

    /// Updates an existing [`OpcDeal`] on `owner`'s personal desk.
    pub fn update_personal_opc_deal(
        &self,
        owner: &str,
        id: Uuid,
        update: UpdateOpcDealInput,
        save: impl FnOnce(&PersistedWorkspaceSnapshot) -> Result<()>,
    ) -> Result<OpcDeal> {
        self.personal_commit(
            |state| {
                state
                    .owners
                    .get_mut(owner)
                    .ok_or_else(absent)?
                    .update_opc_deal(owner, id, update)
            },
            save,
        )
    }

    /// Appends a SHA-256 hash-chained [`OpcCashflowEntry`] to `owner`'s personal desk,
    /// automatically updating linked same-currency deal payment totals and `Paid` stage.
    pub fn record_personal_opc_cashflow(
        &self,
        owner: &str,
        input: RecordOpcCashflowInput,
        save: impl FnOnce(&PersistedWorkspaceSnapshot) -> Result<()>,
    ) -> Result<OpcCashflowEntry> {
        self.personal_commit(
            |state| {
                let desk = state.owners.entry(owner.to_owned()).or_default();
                desk.record_opc_cashflow(input)
            },
            save,
        )
    }

    /// Computes a deterministic [`OpcFinancialSummary`] for `owner` at `now`.
    pub fn personal_opc_summary(
        &self,
        owner: &str,
        now: DateTime<Utc>,
    ) -> Result<OpcFinancialSummary> {
        let ws = self
            .workspace
            .read()
            .map_err(|_| WorkdeckError::Internal("workspace lock poisoned".into()))?;
        Ok(ws.personal.owners.get(owner).map_or_else(
            || Desk::default().opc_summary(now),
            |desk| desk.opc_summary(now),
        ))
    }
}

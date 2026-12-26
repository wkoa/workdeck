//! Principal-local commands. This registry has no MCP or Copilot projection.
//! It shares the audit log, but does not broadcast private content or put an
//! approval card into an organization-wide channel.
use std::fmt;

use super::*;
use async_trait::async_trait;
use cordon_core::{
    canonical_json_digest, ActionDescriptor, ActionHandler, ActionRegistry, AuditEvent,
    AuditOutcome, ConsentAuthority, ExecutionContext, RiskTier,
};
use cordon_tauri_bridge::{ConsentDecisionRequest, InvokeOutcome, TauriCordonBridge};
use workdeck_core::personal::{
    Brief, Command, ExecutionMode, GoalCommand, InboxCommand, Language, LocalGoalKey, Mutation,
};
use workdeck_core::{
    AssistantContextRefs, AssistantTaskKind, AuthorityAnchorManager, AuthorityScopeStatus,
    CreateOpcDealInput, CreateReminderInput, ModelProviderMode, OmlxConfig, OmlxConfigUpdate,
    OrgDefaultsUpdate, PersonalPreferences, ProposedActionKind, ProposedActionStatus,
    RecordOpcCashflowInput, ReminderStatus, UpdateOpcDealInput, UpdateReminderInput,
};
use workgraph_schema::authority_log::{AuthorityPayload, GoalDecisionKind, SignedAuthorityHead};
use workgraph_schema::goal_chain::GoalKey;
use workgraph_schema::provenance::ScopedReference;
use workgraph_schema::revocation_graph::Change;

pub(super) mod agent_runtime;
mod executors;
mod local;
pub(super) mod omlx_agent;
const SUGGEST: &str = "personal.inbox.suggest";
use executors::Workers;

type ThreadLockMap = std::collections::HashMap<(String, String), Arc<tokio::sync::Mutex<()>>>;

#[derive(Debug, Clone)]
pub(super) struct PersonalService {
    bridge: Arc<TauriCordonBridge>,
    workers: Workers,
    thread_locks: Arc<std::sync::Mutex<ThreadLockMap>>,
}

const OBSERVATIONS: &str = "personal.rsi.workflows";
const READ: &str = "personal.desk.read";
const PREVIEW: &str = "personal.inbox.preview";
const COMPARE: &str = "personal.round.compare";
const IMPROVEMENT: &str = "personal.round.improvement_preview";
const SOURCE_IMPACT: &str = "personal.inbox.source_impact";
const GOAL_REVIEW: &str = "personal.goal.review";
const DATED: &str = "personal.round.dated_preview";
const CATALOG: &str = "personal.magpie.models";
const ESTIMATE: &str = "ops.batch.assess";
const DELEGATE: &str = "personal.run.delegate";
const ACTIONS: &[(&str, &str, RiskTier)] = &[
    (
        DATED,
        "Review dated internal attestations at an explicit instant",
        RiskTier::L0ReadOnly,
    ),
    (
        GOAL_REVIEW,
        "Review owner-local goal declaration and current trust limits",
        RiskTier::L0ReadOnly,
    ),
    (
        "personal.goal.propose",
        "Stage a private goal declaration version",
        RiskTier::L1ReversibleDraft,
    ),
    (
        "personal.goal.approve",
        "Record a specific goal version's owner confirmation without issuing execution authority",
        RiskTier::L2HumanConsent,
    ),
    (
        "personal.goal.withdraw",
        "Record withdrawal of a specific current goal declaration",
        RiskTier::L2HumanConsent,
    ),
    (
        SOURCE_IMPACT,
        "Preview metadata-only source withdrawal impact",
        RiskTier::L0ReadOnly,
    ),
    (
        COMPARE,
        "Read comparable recorded round observations",
        RiskTier::L0ReadOnly,
    ),
    (
        IMPROVEMENT,
        "Read the governed improvement review preview",
        RiskTier::L0ReadOnly,
    ),
    (
        PREVIEW,
        "Preview intent candidates without executing or changing notes",
        RiskTier::L0ReadOnly,
    ),
    (
        "personal.round.account",
        "Approve a governed round and independent registered-work inventory",
        RiskTier::L2HumanConsent,
    ),
    (
        "personal.round.open",
        "Set a private operating goal, tasks and limits",
        RiskTier::L1ReversibleDraft,
    ),
    (
        "personal.round.govern",
        "Approve a frozen internal target, offline executor, evidence and resource limit",
        RiskTier::L2HumanConsent,
    ),
    (
        "personal.round.verify",
        "Attest a concrete internal artifact after comparing its frozen obligations",
        RiskTier::L2HumanConsent,
    ),
    (
        "personal.round.close",
        "Confirm an internal review and freeze outcomes",
        RiskTier::L2HumanConsent,
    ),
    (
        SUGGEST,
        "Suggest a next step for one selected note using a local model",
        RiskTier::L0ReadOnly,
    ),
    (
        "personal.inbox.capture",
        "Save one private note",
        RiskTier::L1ReversibleDraft,
    ),
    (
        "personal.inbox.resolve",
        "Change the completion mark",
        RiskTier::L1ReversibleDraft,
    ),
    (
        "personal.inbox.label",
        "Correct a category or prepare a private rule",
        RiskTier::L1ReversibleDraft,
    ),
    (
        "personal.inbox.opc",
        "Open the internal operating project",
        RiskTier::L1ReversibleDraft,
    ),
    (
        "personal.inbox.forget",
        "Remove the note and dependent preferences",
        RiskTier::L2HumanConsent,
    ),
    (
        "personal.inbox.enable",
        "Enable a replayed categorization rule",
        RiskTier::L2HumanConsent,
    ),
    (
        "personal.inbox.dismiss",
        "Discard an unapproved suggestion",
        RiskTier::L1ReversibleDraft,
    ),
    (
        "personal.inbox.rollback",
        "Undo a categorization rule",
        RiskTier::L2HumanConsent,
    ),
    (
        "personal.rsi.observe",
        "Automatically compare bounded changes after future accepted drafts",
        RiskTier::L2HumanConsent,
    ),
    (
        "personal.rsi.pause",
        "Stop offline suggestions for this project",
        RiskTier::L1ReversibleDraft,
    ),
    (READ, "Read your private desk", RiskTier::L0ReadOnly),
    (
        OBSERVATIONS,
        "Review workflow outcomes without running tools",
        RiskTier::L0ReadOnly,
    ),
    (
        ESTIMATE,
        "Estimate material shortages without committing spend",
        RiskTier::L0ReadOnly,
    ),
    (
        CATALOG,
        "List models on the configured local gateway",
        RiskTier::L0ReadOnly,
    ),
    (
        "personal.layout.set",
        "Change your opening view",
        RiskTier::L1ReversibleDraft,
    ),
    (
        "personal.project.create",
        "Create a private project",
        RiskTier::L1ReversibleDraft,
    ),
    (
        "personal.delegation.plan",
        "Stage a brief for review",
        RiskTier::L1ReversibleDraft,
    ),
    (
        "personal.delegation.edit",
        "Revise your brief",
        RiskTier::L1ReversibleDraft,
    ),
    (
        "personal.run.start",
        "Prepare a private draft offline",
        RiskTier::L1ReversibleDraft,
    ),
    (
        "personal.run.cancel",
        "Cancel an unfinished assignment",
        RiskTier::L1ReversibleDraft,
    ),
    (
        "personal.review.return",
        "Return a draft for revision",
        RiskTier::L1ReversibleDraft,
    ),
    (
        "personal.review.accept",
        "Accept a specific private draft without publishing it",
        RiskTier::L1ReversibleDraft,
    ),
    (
        "personal.rsi.replay",
        "Compare a project rule in an offline replay",
        RiskTier::L1ReversibleDraft,
    ),
    (
        "personal.rsi.dismiss",
        "Dismiss an optional rule",
        RiskTier::L1ReversibleDraft,
    ),
    (
        "personal.rsi.enable",
        "Apply this evaluated rule to future project drafts",
        RiskTier::L2HumanConsent,
    ),
    (
        "personal.rsi.rollback",
        "Restore the chosen project rules as a new version",
        RiskTier::L2HumanConsent,
    ),
    (
        DELEGATE,
        "Send selected material to the chosen executor for this attempt only",
        RiskTier::L2HumanConsent,
    ),
];

impl PersonalService {
    pub fn new(
        core: Arc<WorkdeckState>,
        store: Option<Arc<AtomicJsonStore>>,
        authority_anchor: Option<AuthorityAnchorManager>,
        local: bool,
    ) -> Result<Self, WorkdeckError> {
        let authority = Arc::new(ConsentAuthority::generate());
        let mut registry = ActionRegistry::new(authority.clone(), core.audit_log().clone());
        let workers = Workers::new(local);
        for &(name, label, tier) in ACTIONS {
            let scope = if name == OBSERVATIONS {
                "office:admin"
            } else if tier == RiskTier::L0ReadOnly {
                "office:read"
            } else {
                "office:write"
            };
            let descriptor = ActionDescriptor {
                name: name.into(),
                description: label.into(),
                risk_tier: tier,
                required_scopes: vec![scope.into()],
                input_schema: json!({"type":"object"}),
            };
            registry.register(Arc::new(PrivateAction {
                descriptor,
                core: core.clone(),
                store: store.clone(),
                authority_anchor: authority_anchor.clone(),
                workers: workers.clone(),
            }))?;
        }
        Ok(Self {
            bridge: Arc::new(TauriCordonBridge::try_new(Arc::new(registry), authority)?),
            workers,
            thread_locks: Arc::new(std::sync::Mutex::new(std::collections::HashMap::new())),
        })
    }

    /// Returns a per-`(owner, thread_id)` async mutex used to serialize streaming turns
    /// and inline `L1/L2` consent decisions against concurrent races and double-execution.
    pub(super) fn thread_lock(&self, owner: &str, thread_id: &str) -> Arc<tokio::sync::Mutex<()>> {
        let key = (owner.to_owned(), thread_id.to_owned());
        match self.thread_locks.lock() {
            Ok(mut guard) => {
                if guard.len() > 512 {
                    guard.retain(|_, lock| Arc::strong_count(lock) > 1);
                }
                guard
                    .entry(key)
                    .or_insert_with(|| Arc::new(tokio::sync::Mutex::new(())))
                    .clone()
            }
            Err(_) => Arc::new(tokio::sync::Mutex::new(())),
        }
    }

    pub fn stop_all(&self) {
        self.workers.stop_all();
    }
}

pub(super) fn save(
    store: Option<&AtomicJsonStore>,
    snap: &PersistedWorkspaceSnapshot,
) -> Result<(), WorkdeckError> {
    if let Some(db) = store {
        db.save_snapshot(snap).map_err(storage_init_error)?;
    }
    Ok(())
}

struct PrivateAction {
    descriptor: ActionDescriptor,
    core: Arc<WorkdeckState>,
    store: Option<Arc<AtomicJsonStore>>,
    authority_anchor: Option<AuthorityAnchorManager>,
    workers: Workers,
}

enum AnchorFollowup {
    None,
    RegisterOpc,
    RegisterCapture,
    UpdateNote {
        note_id: Uuid,
        pre_origin: Option<ScopedReference>,
    },
    WithdrawNote {
        pre_origin: Option<ScopedReference>,
    },
    GoalDecision {
        key: GoalKey,
        decision: GoalDecisionKind,
    },
}

fn source_registered_in_anchor(
    anchor: &AuthorityAnchorManager,
    scope: &str,
    reference: &ScopedReference,
) -> Result<bool, WorkdeckError> {
    let Some((log, _)) = anchor.load_verified_log(scope)? else {
        return Ok(false);
    };
    Ok(log.records().iter().any(|rec| {
        matches!(
            &rec.payload,
            AuthorityPayload::SourceChange {
                change: Change::Register {
                    reference: existing,
                    ..
                }
            } if existing == reference
        )
    }))
}

impl PrivateAction {
    fn prepare_anchor_followup(&self, owner: &str, command: &Command) -> AnchorFollowup {
        if self.authority_anchor.is_none() {
            return AnchorFollowup::None;
        }
        match command {
            Command::Inbox {
                input: InboxCommand::OpenOpc,
            } => AnchorFollowup::RegisterOpc,
            Command::Inbox {
                input: InboxCommand::Capture { .. },
            } => AnchorFollowup::RegisterCapture,
            Command::Inbox {
                input: InboxCommand::Resolve { id, .. } | InboxCommand::Label { id, .. },
            } => {
                let pre_origin = self
                    .core
                    .personal_desk(owner)
                    .ok()
                    .and_then(|desk| desk.note_source_origin(owner, *id).ok());
                AnchorFollowup::UpdateNote {
                    note_id: *id,
                    pre_origin,
                }
            }
            Command::Inbox {
                input: InboxCommand::Forget { id },
            } => {
                let pre_origin = self
                    .core
                    .personal_desk(owner)
                    .ok()
                    .and_then(|desk| desk.note_source_origin(owner, *id).ok());
                AnchorFollowup::WithdrawNote { pre_origin }
            }
            Command::Goal {
                input: GoalCommand::Approve { id, version },
            } => AnchorFollowup::GoalDecision {
                key: GoalKey {
                    scope: owner.to_owned(),
                    id: id.to_string(),
                    revision: *version,
                },
                decision: GoalDecisionKind::Approved,
            },
            Command::Goal {
                input: GoalCommand::Withdraw { id, version },
            } => AnchorFollowup::GoalDecision {
                key: GoalKey {
                    scope: owner.to_owned(),
                    id: id.to_string(),
                    revision: *version,
                },
                decision: GoalDecisionKind::Withdrawn,
            },
            _ => AnchorFollowup::None,
        }
    }

    fn apply_anchor_followup(
        &self,
        owner: &str,
        target: Uuid,
        followup: AnchorFollowup,
    ) -> Result<Option<SignedAuthorityHead>, WorkdeckError> {
        let Some(anchor) = &self.authority_anchor else {
            return Ok(None);
        };
        match followup {
            AnchorFollowup::None => Ok(None),
            AnchorFollowup::RegisterOpc => {
                let desk = self.core.personal_desk(owner)?;
                let origin = desk.opc_project_origin(owner)?;
                if source_registered_in_anchor(anchor, owner, &origin)? {
                    Ok(None)
                } else {
                    Ok(Some(anchor.record_source_register(
                        owner,
                        origin,
                        vec![],
                        None,
                    )?))
                }
            }
            AnchorFollowup::RegisterCapture => {
                let desk = self.core.personal_desk(owner)?;
                let origin = desk.note_source_origin(owner, target)?;
                if source_registered_in_anchor(anchor, owner, &origin)? {
                    Ok(None)
                } else {
                    Ok(Some(anchor.record_source_register(
                        owner,
                        origin,
                        vec![],
                        None,
                    )?))
                }
            }
            AnchorFollowup::UpdateNote {
                note_id,
                pre_origin,
            } => {
                let desk = self.core.personal_desk(owner)?;
                let new_origin = desk.note_source_origin(owner, note_id)?;
                if source_registered_in_anchor(anchor, owner, &new_origin)? {
                    return Ok(None);
                }
                let replaces = match pre_origin {
                    Some(prev)
                        if prev.revision < new_origin.revision
                            && source_registered_in_anchor(anchor, owner, &prev)? =>
                    {
                        Some(prev)
                    }
                    _ => None,
                };
                Ok(Some(anchor.record_source_register(
                    owner,
                    new_origin,
                    vec![],
                    replaces,
                )?))
            }
            AnchorFollowup::WithdrawNote { pre_origin } => {
                let Some(origin) = pre_origin else {
                    return Ok(None);
                };
                if !source_registered_in_anchor(anchor, owner, &origin)? {
                    let _ = anchor.record_source_register(owner, origin.clone(), vec![], None)?;
                }
                Ok(Some(anchor.record_source_withdraw(owner, origin)?))
            }
            AnchorFollowup::GoalDecision { key, decision } => Ok(Some(
                anchor.record_goal_decision(owner, key, decision, owner)?,
            )),
        }
    }
}

fn failure(e: WorkdeckError) -> String {
    match e {
        WorkdeckError::Conflict(message) => format!("conflict:{message}"),
        WorkdeckError::NotFound(_) => "missing".into(),
        WorkdeckError::Internal(_) => "storage".into(),
        WorkdeckError::Forbidden(_) => "forbidden".into(),
        WorkdeckError::InvalidInput(msg) => msg,
        _ => "invalid parameters".into(),
    }
}

#[async_trait]
impl ActionHandler for PrivateAction {
    fn descriptor(&self) -> ActionDescriptor {
        self.descriptor.clone()
    }
    async fn execute(&self, ctx: &ExecutionContext, params: Value) -> Result<Value, String> {
        if ctx.agent.is_some() {
            return Err("forbidden".into());
        }
        let owner = &ctx.principal.id;
        let action = self.descriptor.name.as_str();
        if action == OBSERVATIONS {
            return Ok(json!({"workflows":self.core.sop_observations().map_err(failure)?}));
        }
        if action == READ {
            let desk = self.core.personal_desk(owner).map_err(failure)?;
            let is_admin = match self.core.get_user(owner).map_err(failure)? {
                Some(u) => u.active && u.role.is_admin_or_owner(),
                None => ctx.principal.scopes.contains("office:admin"),
            };
            let org_defaults = self.core.org_defaults_public().map_err(failure)?;
            let effective_model = self
                .core
                .resolve_effective_assistant_model(owner, is_admin)
                .map_err(failure)?
                .to_public_summary();
            let model = self
                .core
                .personal_omlx_config_public(owner)
                .map_err(failure)?;
            let can_override_model = is_admin || org_defaults.allow_personal_model_override;
            let preferences = desk.preferences.clone();
            let now = Utc::now();
            let opc_summary = self
                .core
                .personal_opc_summary(owner, now)
                .map_err(failure)?;
            let briefing_stats = self
                .core
                .personal_briefing_stats(owner, now)
                .map_err(failure)?;
            let outcomes: BTreeMap<_, _> =
                desk.projects.iter().map(|p| (p.id, p.outcomes())).collect();
            let authority_anchor = match &self.authority_anchor {
                Some(anchor) => anchor.scope_status(owner, desk.authority_anchor_seq),
                None => AuthorityScopeStatus::unconfigured(owner),
            };
            return Ok(
                json!({"desk":desk,"preferences":preferences,"model":model,"org_defaults":org_defaults,"effective_model":effective_model,"is_admin":is_admin,"can_override_model":can_override_model,"outcomes":outcomes,"governance":desk.governance().map_err(failure)?,"expectations":desk.expectations().map_err(failure)?,"evidence_previews":true,"source_impact_preview":true,"goal_declarations":true,"dated_preview":true,"capabilities":desk.capabilities().map_err(failure)?,"inbox_replay":desk.inbox.replay(&desk.events),
              "authority_anchor":authority_anchor,
              "opc_summary":opc_summary,
              "briefing_stats":briefing_stats,
              "sample":{"zh":Brief::sample(Language::Zh),"en":Brief::sample(Language::En)},
              "can_review_workflows":is_admin,
              "connections":self.workers.options(&self.core,owner),
              "demo":self.core.is_demo(),"persistent":self.store.is_some()}),
            );
        }
        if action == DATED {
            let select: DatedSelection =
                serde_json::from_value(params).map_err(|_| "invalid date selection")?;
            return Ok(json!(self
                .core
                .personal_desk(owner)
                .map_err(failure)?
                .dated_preview(owner, select.round_id, &select.as_of)
                .map_err(failure)?));
        }
        if action == GOAL_REVIEW {
            let select: GoalReviewSelection =
                serde_json::from_value(params).map_err(|_| "invalid goal selection")?;
            let selection = match (select.id, select.version) {
                (None, None) => None,
                (Some(id), Some(version)) => Some(LocalGoalKey { id, version }),
                _ => return Err("select an exact goal version".into()),
            };
            let desk = self.core.personal_desk(owner).map_err(failure)?;
            let review = match &self.authority_anchor {
                Some(anchor) => desk
                    .goal_review_with_anchor(owner, selection, anchor, desk.authority_anchor_seq)
                    .map_err(failure)?,
                None => desk.goal_review(owner, selection).map_err(failure)?,
            };
            return Ok(json!(review));
        }
        if action == SOURCE_IMPACT {
            let selection: SourceSelection =
                serde_json::from_value(params).map_err(|_| "invalid source selection")?;
            let response = match selection {
                SourceSelection::Actual { note_id } => {
                    let desk = self.core.personal_desk(owner).map_err(failure)?;
                    let impact = match &self.authority_anchor {
                        Some(anchor) => desk
                            .source_impact_with_anchor(
                                owner,
                                note_id,
                                anchor,
                                desk.authority_anchor_seq,
                            )
                            .map_err(failure)?,
                        None => desk.source_impact(owner, note_id).map_err(failure)?,
                    };
                    json!(impact)
                }
                SourceSelection::Fixture {} => {
                    json!(workdeck_core::personal::fixture_source_impact().map_err(failure)?)
                }
            };
            return Ok(response);
        }
        if action == COMPARE {
            let selection: CompareSelection =
                serde_json::from_value(params).map_err(|_| "invalid round selection")?;
            let desk = self.core.personal_desk(owner).map_err(failure)?;
            return Ok(json!(desk
                .compare_rounds(selection.before_id, selection.after_id, self.core.is_demo())
                .map_err(failure)?));
        }
        if action == IMPROVEMENT {
            let selection: ImprovementSelection =
                serde_json::from_value(params).map_err(|_| "invalid preview selection")?;
            let preview = match selection {
                ImprovementSelection::Actual { round_id } => self
                    .core
                    .personal_desk(owner)
                    .map_err(failure)?
                    .actual_improvement_preview(round_id, self.core.is_demo()),
                ImprovementSelection::Fixture {} => {
                    workdeck_core::personal::fixture_improvement_preview()
                }
            };
            return Ok(json!(preview.map_err(failure)?));
        }
        if action == PREVIEW {
            let selection: PreviewSelection =
                serde_json::from_value(params).map_err(|_| "invalid note selection")?;
            let desk = self.core.personal_desk(owner).map_err(failure)?;
            let preview = desk
                .plan_preview(owner, selection.note_id)
                .map_err(failure)?;
            if selection
                .expected_source_revision
                .is_some_and(|rev| rev != preview.source.revision)
            {
                return Err("conflict:note source version changed; refresh preview".into());
            }
            return Ok(json!(preview));
        }
        if action == SUGGEST {
            return self.workers.suggest(&self.core, owner, params).await;
        }
        if action == ESTIMATE {
            let input = serde_json::from_value(params).map_err(|_| "invalid batch")?;
            return Ok(json!(self
                .core
                .ops_assess_batch(&input)
                .map_err(failure)?));
        }
        if action == CATALOG {
            return self.workers.models(&self.core, owner).await;
        }
        let m: Mutation = serde_json::from_value(params).map_err(|_| "invalid mutation")?;
        if m.command.action() != action {
            return Err("forbidden".into());
        }
        let cancel = match &m.command {
            Command::Start { mode, .. } if *mode != ExecutionMode::Rules => {
                self.workers.authorize(&self.core, owner, *mode)?;
                None
            }
            Command::Cancel { task_id } => Some(*task_id),
            _ => None,
        };
        let anchor_followup = self.prepare_anchor_followup(owner, &m.command);
        let (receipt, replay) = self
            .core
            .submit_personal(owner, m, |snapshot| save(self.store.as_deref(), snapshot))
            .map_err(failure)?;
        if !replay {
            if let Some(head) = self
                .apply_anchor_followup(owner, receipt.target, anchor_followup)
                .map_err(failure)?
            {
                self.core
                    .record_personal_anchor_seq(owner, head.sequence, |snapshot| {
                        save(self.store.as_deref(), snapshot)
                    })
                    .map_err(failure)?;
            }
            if let Some(id) = cancel {
                self.workers.stop(owner, id)
            }
            if action == DELEGATE {
                self.workers.launch(
                    self.core.clone(),
                    self.store.clone(),
                    owner.clone(),
                    receipt.target,
                )?;
            }
        }
        Ok(json!({"target":receipt.target,"revision":receipt.revision,"replayed":replay}))
    }
}

fn context(state: &ServerState, headers: &HeaderMap) -> Result<ExecutionContext, Response> {
    let auth = require_auth(state, headers)?;
    let mut ctx = auth.execution_context(None);
    // Email can change, and is not the stable workspace owner key.
    ctx.principal.id = auth.user.id;
    Ok(ctx)
}

fn mapped(e: BridgeError) -> Response {
    if let BridgeError::Cordon(CordonError::ExecutionFailed(s)) = &e {
        if let Some(msg) = s.strip_prefix("conflict:") {
            return api_error(StatusCode::CONFLICT, "conflict", msg);
        }
        match s.as_str() {
            "missing" => {
                return api_error(StatusCode::NOT_FOUND, "not_found", "private task not found")
            }
            "forbidden" => {
                return api_error(
                    StatusCode::FORBIDDEN,
                    "personal_forbidden",
                    "not available to this account",
                )
            }
            "storage" => {
                return api_error(
                    StatusCode::INTERNAL_SERVER_ERROR,
                    "storage_error",
                    "could not save changes",
                )
            }
            _ => {}
        }
    }
    map_workdeck_error(e.into())
}

fn private_json(value: Value) -> Response {
    ([(header::CACHE_CONTROL, "private, no-store")], Json(value)).into_response()
}

async fn invoke(state: ServerState, headers: HeaderMap, action: &str, params: Value) -> Response {
    let ctx = match context(&state, &headers) {
        Ok(v) => v,
        Err(resp) => return resp,
    };
    match state
        .personal
        .bridge
        .invoke(&ctx, action.to_owned(), params)
        .await
    {
        Ok(InvokeOutcome::Completed { output, .. }) => private_json(output),
        Ok(InvokeOutcome::ConsentRequired { prompt }) => {
            let mut resp = private_json(json!({"consent":prompt}));
            *resp.status_mut() = StatusCode::ACCEPTED;
            resp
        }
        Err(e) => mapped(e),
    }
}

pub(super) async fn desk(State(state): State<ServerState>, headers: HeaderMap) -> Response {
    invoke(state, headers, READ, json!({})).await
}
pub(super) async fn batch(
    State(state): State<ServerState>,
    headers: HeaderMap,
    Json(value): Json<Value>,
) -> Response {
    invoke(state, headers, ESTIMATE, value).await
}
pub(super) async fn discover(
    State(state): State<ServerState>,
    headers: HeaderMap,
    Json(_): Json<Value>,
) -> Response {
    invoke(state, headers, CATALOG, json!({})).await
}
pub(super) async fn command(
    State(state): State<ServerState>,
    headers: HeaderMap,
    Json(m): Json<Mutation>,
) -> Response {
    let action = m.command.action();
    invoke(state, headers, action, json!(m)).await
}
pub(super) async fn confirm(
    State(state): State<ServerState>,
    headers: HeaderMap,
    Json(decision): Json<ConsentDecisionRequest>,
) -> Response {
    let ctx = match context(&state, &headers) {
        Ok(v) => v,
        Err(resp) => return resp,
    };
    match state.personal.bridge.resolve_consent(&ctx, decision).await {
        Ok(Some(result)) => private_json(result.output),
        Ok(None) => private_json(json!({"declined":true})),
        Err(e) => mapped(e),
    }
}

pub(super) async fn workflows(State(state): State<ServerState>, headers: HeaderMap) -> Response {
    invoke(state, headers, OBSERVATIONS, json!({})).await
}

pub(super) async fn suggest(
    State(state): State<ServerState>,
    headers: HeaderMap,
    Json(value): Json<local::Selection>,
) -> Response {
    invoke(state, headers, SUGGEST, json!(value)).await
}

#[derive(serde::Deserialize, serde::Serialize)]
#[serde(deny_unknown_fields)]
pub(super) struct PreviewSelection {
    note_id: uuid::Uuid,
    expected_source_revision: Option<u64>,
}

pub(super) async fn plan_preview(
    State(state): State<ServerState>,
    headers: HeaderMap,
    Json(value): Json<PreviewSelection>,
) -> Response {
    invoke(state, headers, PREVIEW, json!(value)).await
}

#[derive(serde::Deserialize, serde::Serialize)]
#[serde(deny_unknown_fields)]
pub(super) struct CompareSelection {
    before_id: uuid::Uuid,
    after_id: uuid::Uuid,
}
#[derive(serde::Deserialize, serde::Serialize)]
#[serde(tag = "mode", rename_all = "snake_case", deny_unknown_fields)]
pub(super) enum ImprovementSelection {
    Actual { round_id: uuid::Uuid },
    Fixture {},
}
pub(super) async fn compare_rounds(
    State(state): State<ServerState>,
    headers: HeaderMap,
    Json(value): Json<CompareSelection>,
) -> Response {
    invoke(state, headers, COMPARE, json!(value)).await
}
pub(super) async fn improvement_preview(
    State(state): State<ServerState>,
    headers: HeaderMap,
    Json(value): Json<ImprovementSelection>,
) -> Response {
    invoke(state, headers, IMPROVEMENT, json!(value)).await
}

#[derive(serde::Deserialize, serde::Serialize)]
#[serde(tag = "mode", rename_all = "snake_case", deny_unknown_fields)]
pub(super) enum SourceSelection {
    Actual { note_id: uuid::Uuid },
    Fixture {},
}
pub(super) async fn source_impact(
    State(state): State<ServerState>,
    headers: HeaderMap,
    Json(value): Json<SourceSelection>,
) -> Response {
    invoke(state, headers, SOURCE_IMPACT, json!(value)).await
}

#[derive(serde::Deserialize, serde::Serialize)]
#[serde(deny_unknown_fields)]
pub(super) struct GoalReviewSelection {
    id: Option<uuid::Uuid>,
    version: Option<u64>,
}
pub(super) async fn goal_review(
    State(state): State<ServerState>,
    headers: HeaderMap,
    Json(value): Json<GoalReviewSelection>,
) -> Response {
    invoke(state, headers, GOAL_REVIEW, json!(value)).await
}

#[derive(serde::Deserialize, serde::Serialize)]
#[serde(deny_unknown_fields)]
pub(super) struct DatedSelection {
    round_id: uuid::Uuid,
    as_of: String,
}
pub(super) async fn dated_preview(
    State(state): State<ServerState>,
    headers: HeaderMap,
    Json(value): Json<DatedSelection>,
) -> Response {
    invoke(state, headers, DATED, json!(value)).await
}

// ---------------------------------------------------------------------------
// Stage 5: Local oMLX Personal Assistant, Daily Briefing, Reminders & OPC CRM
// ---------------------------------------------------------------------------

fn private_json_status(status: StatusCode, value: Value) -> Response {
    (
        status,
        [(header::CACHE_CONTROL, "private, no-store")],
        Json(value),
    )
        .into_response()
}

fn record_stage5_audit(
    state: &ServerState,
    principal_id: &str,
    action: &str,
    risk_tier: RiskTier,
    params: &Value,
    outcome: AuditOutcome,
) {
    if let Ok(params_digest) = canonical_json_digest(params) {
        let _ = state.core.audit_log().record_event(AuditEvent {
            principal_id: principal_id.to_owned(),
            agent_id: Some("personal-omlx-assistant".to_owned()),
            action: action.to_owned(),
            risk_tier: Some(risk_tier),
            params_digest,
            consent_nonce: None,
            outcome,
        });
    }
}

fn parse_uuid_path(raw: &str, label: &str) -> Result<Uuid, Response> {
    Uuid::parse_str(raw.trim()).map_err(|_| {
        api_error(
            StatusCode::BAD_REQUEST,
            "invalid_input",
            format!("invalid {label} UUID"),
        )
    })
}

fn normalize_doc_markdown(title: &str, markdown: &str) -> String {
    let clean_title: String = title
        .chars()
        .map(|c| if c.is_control() { ' ' } else { c })
        .collect::<String>()
        .trim()
        .to_owned();
    let effective_title = if clean_title.is_empty() {
        "Personal Assistant Note".to_owned()
    } else {
        clean_title
    };

    let normalized = markdown
        .replace("\r\n", "\n")
        .replace('\r', "\n")
        .chars()
        .filter(|&c| c != '\0')
        .collect::<String>();

    let first_nonempty = normalized.lines().find(|l| !l.trim().is_empty());
    let has_valid_h1 = first_nonempty.is_some_and(|line| {
        line.strip_prefix("# ")
            .is_some_and(|rest| !rest.trim().is_empty() && !rest.chars().any(char::is_control))
    });

    if has_valid_h1 {
        normalized
    } else {
        format!("# {effective_title}\n\n{}", normalized.trim())
    }
}

fn parse_kanban_priority(raw: &str) -> TaskPriority {
    match raw.trim().to_ascii_lowercase().as_str() {
        "low" => TaskPriority::Low,
        "high" => TaskPriority::High,
        "urgent" => TaskPriority::Urgent,
        _ => TaskPriority::Medium,
    }
}

fn same_url_origin(a: &str, b: &str) -> bool {
    let Ok(ua) = a.trim().parse::<hyper::Uri>() else {
        return false;
    };
    let Ok(ub) = b.trim().parse::<hyper::Uri>() else {
        return false;
    };
    let scheme_a = ua.scheme_str().map(str::to_ascii_lowercase);
    let scheme_b = ub.scheme_str().map(str::to_ascii_lowercase);
    if scheme_a.is_none() || scheme_a != scheme_b {
        return false;
    }
    let host_a = ua.host().map(str::to_ascii_lowercase);
    let host_b = ub.host().map(str::to_ascii_lowercase);
    if host_a.is_none() || host_a != host_b {
        return false;
    }
    let default_port = if scheme_a.as_deref() == Some("https") {
        443
    } else {
        80
    };
    let port_a = ua.port_u16().unwrap_or(default_port);
    let port_b = ub.port_u16().unwrap_or(default_port);
    port_a == port_b
}

#[derive(Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct OmlxDiscoverRequest {
    #[serde(default)]
    provider_mode: Option<ModelProviderMode>,
    #[serde(default)]
    base_url: Option<String>,
    #[serde(default)]
    settings_path: Option<String>,
    #[serde(default)]
    api_key: Option<String>,
    #[serde(default)]
    scope: Option<String>,
}

impl fmt::Debug for OmlxDiscoverRequest {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("OmlxDiscoverRequest")
            .field("provider_mode", &self.provider_mode)
            .field("base_url", &self.base_url)
            .field("settings_path", &self.settings_path)
            .field("api_key", &self.api_key.as_ref().map(|_| "[REDACTED]"))
            .field("scope", &self.scope)
            .finish()
    }
}

async fn probe_saved_company_default(state: &ServerState) -> Response {
    let org_defaults = match state.core.org_defaults_internal() {
        Ok(d) => d,
        Err(err) => return map_workdeck_error(err),
    };
    if !org_defaults.default_model.enabled {
        return private_json(json!(omlx_agent::OmlxDiscoveryResult {
            reachable: false,
            provider_mode: org_defaults.default_model.provider_mode,
            base_url: org_defaults.default_model.normalized_base_url(),
            models: Vec::new(),
            selected_model: None,
            settings_file_found: false,
            latency_ms: 0,
            error: Some("company default model is not configured or disabled".into()),
        }));
    }
    if let Err(err) = org_defaults.default_model.validate() {
        return map_workdeck_error(err);
    }
    let result = omlx_agent::discover_model_provider(&org_defaults.default_model).await;
    private_json(json!(result))
}

pub(super) async fn omlx_discover(
    State(state): State<ServerState>,
    headers: HeaderMap,
    Json(req): Json<OmlxDiscoverRequest>,
) -> Response {
    let auth = match require_auth(&state, &headers) {
        Ok(a) => a,
        Err(resp) => return resp,
    };
    if let Err(resp) = require_scope(&auth, "office:read") {
        return resp;
    }

    let scope = req
        .scope
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or("personal");

    let inline_api_key = match req.api_key.as_deref() {
        Some(raw) => {
            if raw.len() > 4096 || raw.chars().any(char::is_control) {
                return api_error(
                    StatusCode::BAD_REQUEST,
                    "invalid_input",
                    "api_key must be at most 4096 bytes without control characters",
                );
            }
            let trimmed = raw.trim();
            (!trimmed.is_empty()).then(|| trimmed.to_owned())
        }
        None => None,
    };

    match scope {
        "company_default" => probe_saved_company_default(&state).await,
        "org_defaults" => {
            if let Err(resp) = require_admin(&auth) {
                return resp;
            }
            let org_defaults = match state.core.org_defaults_internal() {
                Ok(d) => d,
                Err(err) => return map_workdeck_error(err),
            };
            let saved = &org_defaults.default_model;
            let effective_mode = req.provider_mode.unwrap_or(saved.provider_mode);
            if effective_mode == ModelProviderMode::CompanyDefault {
                return api_error(
                    StatusCode::BAD_REQUEST,
                    "invalid_input",
                    "organization default_model cannot use provider_mode 'company_default'",
                );
            }

            let base_url = req
                .base_url
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(ToOwned::to_owned)
                .unwrap_or_else(|| saved.base_url.clone());

            let settings_path = req
                .settings_path
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(ToOwned::to_owned)
                .or_else(|| saved.settings_path.clone());

            let same_origin = same_url_origin(&base_url, &saved.base_url);
            let api_key = inline_api_key.or_else(|| {
                if same_origin {
                    saved.api_key.clone()
                } else {
                    None
                }
            });
            let model = if same_origin {
                saved.model.clone()
            } else {
                String::new()
            };

            let probe_cfg = OmlxConfig {
                provider_mode: effective_mode,
                enabled: true,
                base_url,
                model,
                settings_path,
                api_key,
                ..OmlxConfig::default()
            };
            if let Err(err) = probe_cfg.validate() {
                return map_workdeck_error(err);
            }

            let result = omlx_agent::discover_model_provider(&probe_cfg).await;
            private_json(json!(result))
        }
        "personal" => {
            let org_defaults = match state.core.org_defaults_public() {
                Ok(d) => d,
                Err(err) => return map_workdeck_error(err),
            };
            let can_override_model =
                auth.is_admin_or_owner() || org_defaults.allow_personal_model_override;
            let requested_base_url = req
                .base_url
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty());

            if !can_override_model {
                if requested_base_url.is_some()
                    || req
                        .provider_mode
                        .is_some_and(|m| m != ModelProviderMode::CompanyDefault)
                    || inline_api_key.is_some()
                    || req
                        .settings_path
                        .as_deref()
                        .is_some_and(|s| !s.trim().is_empty())
                {
                    return api_error(
                        StatusCode::FORBIDDEN,
                        "personal_model_override_disabled",
                        "organization policy disables personal model overrides; probe scope 'company_default' instead",
                    );
                }
                return probe_saved_company_default(&state).await;
            }

            let saved = match state.core.personal_omlx_config_secret(&auth.user.id) {
                Ok(c) => c,
                Err(err) => return map_workdeck_error(err),
            };
            let effective_mode = req.provider_mode.unwrap_or(saved.provider_mode);
            if effective_mode == ModelProviderMode::CompanyDefault {
                return probe_saved_company_default(&state).await;
            }

            let base_url = requested_base_url
                .map(ToOwned::to_owned)
                .unwrap_or_else(|| saved.base_url.clone());

            let settings_path = req
                .settings_path
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(ToOwned::to_owned)
                .or_else(|| saved.settings_path.clone());

            let same_origin = same_url_origin(&base_url, &saved.base_url);
            let api_key = inline_api_key.or_else(|| {
                if same_origin {
                    saved.api_key.clone()
                } else {
                    None
                }
            });
            let model = if same_origin {
                saved.model.clone()
            } else {
                String::new()
            };

            let probe_cfg = OmlxConfig {
                provider_mode: effective_mode,
                enabled: true,
                base_url,
                model,
                settings_path,
                api_key,
                ..OmlxConfig::default()
            };
            if let Err(err) = probe_cfg.validate() {
                return map_workdeck_error(err);
            }

            let result = omlx_agent::discover_model_provider(&probe_cfg).await;
            private_json(json!(result))
        }
        _ => api_error(
            StatusCode::BAD_REQUEST,
            "invalid_input",
            "scope must be 'personal', 'company_default', or 'org_defaults'",
        ),
    }
}

pub(super) async fn omlx_config(
    State(state): State<ServerState>,
    headers: HeaderMap,
    Json(update): Json<OmlxConfigUpdate>,
) -> Response {
    let auth = match require_auth(&state, &headers) {
        Ok(a) => a,
        Err(resp) => return resp,
    };
    if let Err(resp) = require_scope(&auth, "office:write") {
        return resp;
    }

    match state.core.update_personal_omlx_config_v2(
        &auth.user.id,
        auth.is_admin_or_owner(),
        update,
        |snap| save(state.snapshot_store.as_deref(), snap),
    ) {
        Ok(updated) => private_json(json!(updated)),
        Err(err) => map_workdeck_error(err),
    }
}

fn build_settings_payload(
    state: &ServerState,
    auth: &AuthenticatedUser,
) -> Result<Value, WorkdeckError> {
    let owner = &auth.user.id;
    let is_admin = auth.is_admin_or_owner();
    let desk = state.core.personal_desk(owner)?;
    let model = state.core.personal_omlx_config_public(owner)?;
    let effective_model = state
        .core
        .resolve_effective_assistant_model(owner, is_admin)?
        .to_public_summary();
    let org_defaults = state.core.org_defaults_public()?;
    let can_override_model = is_admin || org_defaults.allow_personal_model_override;
    let authority_anchor = match &state.authority_anchor {
        Some(anchor) => {
            let scope_status = anchor.scope_status(owner, desk.authority_anchor_seq);
            let entries = if is_admin {
                anchor.verify_all().total_records
            } else {
                scope_status.sequence
            };
            let path = is_admin.then(|| anchor.authority_dir().to_string_lossy().into_owned());
            json!({
                "active": scope_status.configured
                    && scope_status.verified
                    && !scope_status.rollback_detected,
                "detached": true,
                "path": path,
                "entries": entries,
            })
        }
        None => json!({
            "active": false,
            "detached": false,
            "path": Value::Null,
            "entries": 0_u64,
        }),
    };

    Ok(json!({
        "preferences": desk.preferences,
        "model": model,
        "effective_model": effective_model,
        "org_defaults": org_defaults,
        "is_admin": is_admin,
        "can_override_model": can_override_model,
        "demo": state.core.is_demo(),
        "authority_anchor": authority_anchor,
    }))
}

pub(super) async fn settings_get(State(state): State<ServerState>, headers: HeaderMap) -> Response {
    let auth = match require_auth(&state, &headers) {
        Ok(a) => a,
        Err(resp) => return resp,
    };
    if let Err(resp) = require_scope(&auth, "office:read") {
        return resp;
    }

    match build_settings_payload(&state, &auth) {
        Ok(payload) => private_json(payload),
        Err(err) => map_workdeck_error(err),
    }
}

#[derive(Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct PersonalPreferencesPatch {
    #[serde(default)]
    onboarding_completed: Option<bool>,
    #[serde(default)]
    default_currency: Option<String>,
    #[serde(default)]
    default_language: Option<String>,
    #[serde(default)]
    landing_view: Option<String>,
    #[serde(default)]
    desktop_notifications: Option<bool>,
    #[serde(default)]
    briefing_hour_local: Option<u8>,
}

impl PersonalPreferencesPatch {
    fn apply_onto(&self, existing: &PersonalPreferences) -> PersonalPreferences {
        PersonalPreferences {
            onboarding_completed: self
                .onboarding_completed
                .unwrap_or(existing.onboarding_completed),
            default_currency: self
                .default_currency
                .as_ref()
                .map(|s| s.trim().to_owned())
                .unwrap_or_else(|| existing.default_currency.clone()),
            default_language: self
                .default_language
                .as_ref()
                .map(|s| s.trim().to_owned())
                .unwrap_or_else(|| existing.default_language.clone()),
            landing_view: self
                .landing_view
                .as_ref()
                .map(|s| s.trim().to_owned())
                .unwrap_or_else(|| existing.landing_view.clone()),
            desktop_notifications: self
                .desktop_notifications
                .unwrap_or(existing.desktop_notifications),
            briefing_hour_local: self
                .briefing_hour_local
                .unwrap_or(existing.briefing_hour_local),
        }
    }
}

#[derive(Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct PersonalSettingsUpdateRequest {
    #[serde(default)]
    preferences: Option<PersonalPreferencesPatch>,
    #[serde(default)]
    model: Option<OmlxConfigUpdate>,
}

impl fmt::Debug for PersonalSettingsUpdateRequest {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("PersonalSettingsUpdateRequest")
            .field("preferences", &self.preferences)
            .field("model", &self.model)
            .finish()
    }
}

pub(super) async fn settings_personal_update(
    State(state): State<ServerState>,
    headers: HeaderMap,
    Json(req): Json<PersonalSettingsUpdateRequest>,
) -> Response {
    let auth = match require_auth(&state, &headers) {
        Ok(a) => a,
        Err(resp) => return resp,
    };
    if let Err(resp) = require_scope(&auth, "office:write") {
        return resp;
    }

    let next_prefs = if let Some(patch) = &req.preferences {
        let desk = match state.core.personal_desk(&auth.user.id) {
            Ok(d) => d,
            Err(err) => return map_workdeck_error(err),
        };
        Some(patch.apply_onto(&desk.preferences))
    } else {
        None
    };

    if next_prefs.is_some() || req.model.is_some() {
        if let Err(err) = state.core.update_personal_settings_atomic(
            &auth.user.id,
            auth.is_admin_or_owner(),
            next_prefs,
            req.model,
            |snap| save(state.snapshot_store.as_deref(), snap),
        ) {
            return map_workdeck_error(err);
        }
    }

    match build_settings_payload(&state, &auth) {
        Ok(payload) => private_json(payload),
        Err(err) => map_workdeck_error(err),
    }
}

pub(super) async fn settings_org_defaults_update(
    State(state): State<ServerState>,
    headers: HeaderMap,
    Json(update): Json<OrgDefaultsUpdate>,
) -> Response {
    let auth = match require_auth(&state, &headers) {
        Ok(a) => a,
        Err(resp) => return resp,
    };
    if let Err(resp) = require_admin(&auth) {
        return resp;
    }

    let org_defaults = match state.core.update_org_defaults(&auth.user.id, update) {
        Ok(view) => view,
        Err(err) => return map_workdeck_error(err),
    };
    if let Err(err) = state.persist_snapshot() {
        return map_workdeck_error(err);
    }

    let effective_model = match state
        .core
        .resolve_effective_assistant_model(&auth.user.id, true)
    {
        Ok(m) => m.to_public_summary(),
        Err(err) => return map_workdeck_error(err),
    };

    private_json(json!({
        "org_defaults": org_defaults,
        "effective_model": effective_model,
    }))
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct AssistantRunRequest {
    kind: AssistantTaskKind,
    instruction: String,
    #[serde(default)]
    context_refs: AssistantContextRefs,
    #[serde(default)]
    goal_key: Option<LocalGoalKey>,
}

pub(super) async fn assistant_run(
    State(state): State<ServerState>,
    headers: HeaderMap,
    Json(req): Json<AssistantRunRequest>,
) -> Response {
    let auth = match require_auth(&state, &headers) {
        Ok(a) => a,
        Err(resp) => return resp,
    };
    if let Err(resp) = require_scope(&auth, "office:read") {
        return resp;
    }
    if let Err(resp) = require_scope(&auth, "office:write") {
        return resp;
    }

    let run = match omlx_agent::run_assistant_task(
        &state.core,
        state.authority_anchor.as_ref(),
        &auth.user.id,
        auth.is_admin_or_owner(),
        req.kind,
        req.instruction,
        req.context_refs,
        req.goal_key,
    )
    .await
    {
        Ok(r) => r,
        Err(err) => return map_workdeck_error(err),
    };

    let saved = match state
        .core
        .record_personal_assistant_run(&auth.user.id, run, |snap| {
            save(state.snapshot_store.as_deref(), snap)
        }) {
        Ok(r) => r,
        Err(err) => return map_workdeck_error(err),
    };

    record_stage5_audit(
        &state,
        &auth.user.id,
        "personal.assistant.run",
        RiskTier::L0ReadOnly,
        &json!({
            "run_id": saved.id,
            "kind": saved.kind,
            "model": saved.model,
            "goal_verified": saved.goal_verified,
            "fallback_deterministic": saved.fallback_deterministic,
            "proposed_actions_count": saved.proposed_actions.len(),
        }),
        AuditOutcome::Allowed,
    );

    private_json(json!(saved))
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct AssistantActionDecisionRequest {
    run_id: Uuid,
    action_id: Uuid,
    approve: bool,
}

pub(super) async fn assistant_action(
    State(state): State<ServerState>,
    headers: HeaderMap,
    Json(req): Json<AssistantActionDecisionRequest>,
) -> Response {
    let auth = match require_auth(&state, &headers) {
        Ok(a) => a,
        Err(resp) => return resp,
    };
    if let Err(resp) = require_scope(&auth, "office:write") {
        return resp;
    }

    let _run_guard = state
        .personal
        .thread_lock(&auth.user.id, &format!("run:{}", req.run_id))
        .lock_owned()
        .await;

    let desk = match state.core.personal_desk(&auth.user.id) {
        Ok(d) => d,
        Err(err) => return map_workdeck_error(err),
    };

    let Some(run) = desk.assistant_runs.iter().find(|r| r.id == req.run_id) else {
        return api_error(
            StatusCode::NOT_FOUND,
            "not_found",
            "assistant run not found",
        );
    };
    let Some(proposed) = run.proposed_actions.iter().find(|a| a.id == req.action_id) else {
        return api_error(
            StatusCode::NOT_FOUND,
            "not_found",
            "proposed assistant action not found",
        );
    };
    if proposed.status != ProposedActionStatus::Pending {
        return api_error(
            StatusCode::CONFLICT,
            "conflict",
            "proposed action has already been decided",
        );
    }

    let risk_tier = if proposed.action.risk_tier() == "L1" {
        RiskTier::L1ReversibleDraft
    } else {
        RiskTier::L2HumanConsent
    };

    if !req.approve {
        let decided = match state.core.decide_personal_assistant_action(
            &auth.user.id,
            req.run_id,
            req.action_id,
            ProposedActionStatus::Rejected,
            None,
            None,
            |snap| save(state.snapshot_store.as_deref(), snap),
        ) {
            Ok(a) => a,
            Err(err) => return map_workdeck_error(err),
        };
        record_stage5_audit(
            &state,
            &auth.user.id,
            "personal.assistant.action.reject",
            risk_tier,
            &json!({
                "run_id": req.run_id,
                "action_id": req.action_id,
                "risk_tier": decided.risk_tier,
            }),
            AuditOutcome::Denied {
                reason: "rejected by owner".to_owned(),
            },
        );
        return private_json(json!(decided));
    }

    // Fail-closed detached `--authority-dir` + optional bound G0-G5 goal chain re-verification.
    if let Err(err) = agent_runtime::verify_goal_and_anchor_fail_closed(
        &state.core,
        state.authority_anchor.as_ref(),
        &auth.user.id,
        run.goal_key,
        true,
    ) {
        record_stage5_audit(
            &state,
            &auth.user.id,
            "personal.assistant.action.approve",
            risk_tier,
            &json!({
                "run_id": req.run_id,
                "action_id": req.action_id,
                "blocked": true,
            }),
            AuditOutcome::Denied {
                reason: err.to_string(),
            },
        );
        return map_workdeck_error(err);
    }

    let exec_result =
        execute_approved_assistant_action(&state, &auth, req.run_id, &proposed.action);
    match exec_result {
        Ok((receipt_ref, ws_event)) => {
            let decided = match state.core.decide_personal_assistant_action(
                &auth.user.id,
                req.run_id,
                req.action_id,
                ProposedActionStatus::Approved,
                Some(receipt_ref.clone()),
                None,
                |snap| save(state.snapshot_store.as_deref(), snap),
            ) {
                Ok(a) => a,
                Err(err) => return map_workdeck_error(err),
            };
            if let Some(event_payload) = ws_event {
                state.realtime.broadcast_event(&event_payload);
            }
            record_stage5_audit(
                &state,
                &auth.user.id,
                "personal.assistant.action.approve",
                risk_tier,
                &json!({
                    "run_id": req.run_id,
                    "action_id": req.action_id,
                    "risk_tier": decided.risk_tier,
                    "receipt_ref": receipt_ref,
                }),
                AuditOutcome::Allowed,
            );
            private_json(json!(decided))
        }
        Err(exec_err) => {
            let err_msg: String = exec_err.public_message.chars().take(1_000).collect();
            let decided = match state.core.decide_personal_assistant_action(
                &auth.user.id,
                req.run_id,
                req.action_id,
                ProposedActionStatus::Failed,
                None,
                Some(err_msg.clone()),
                |snap| save(state.snapshot_store.as_deref(), snap),
            ) {
                Ok(a) => a,
                Err(err) => return map_workdeck_error(err),
            };
            let audit_outcome = match exec_err.audit_denied_reason {
                Some(reason) => AuditOutcome::Denied { reason },
                None => AuditOutcome::Failed { error: err_msg },
            };
            record_stage5_audit(
                &state,
                &auth.user.id,
                "personal.assistant.action.approve",
                risk_tier,
                &json!({
                    "run_id": req.run_id,
                    "action_id": req.action_id,
                    "risk_tier": decided.risk_tier,
                }),
                audit_outcome,
            );
            private_json(json!(decided))
        }
    }
}

#[derive(Debug, Clone)]
pub(super) struct ApprovedActionFailure {
    pub(super) public_message: String,
    pub(super) audit_denied_reason: Option<String>,
}

impl From<WorkdeckError> for ApprovedActionFailure {
    fn from(err: WorkdeckError) -> Self {
        let audit_denied_reason = match &err {
            WorkdeckError::Forbidden(reason) => Some(reason.clone()),
            _ => None,
        };
        Self {
            public_message: err.to_string(),
            audit_denied_reason,
        }
    }
}

fn resolve_visible_channel_for_post(
    core: &WorkdeckState,
    owner: &str,
    raw_target: &str,
) -> Result<workdeck_core::Channel, ApprovedActionFailure> {
    let target = raw_target.trim();
    if target.is_empty() {
        return Err(WorkdeckError::InvalidInput("channel_id must not be empty".into()).into());
    }
    let all_channels = core.list_all_channels()?;
    let visible = core.list_channels_for_user(owner)?;
    let visible_ids: BTreeSet<&str> = visible.iter().map(|c| c.id.as_str()).collect();

    // 1. Collision-safe exact ID check across all channels first.
    if let Some(exact) = all_channels.iter().find(|c| c.id == target) {
        if visible_ids.contains(exact.id.as_str()) {
            return Ok(exact.clone());
        }
        return Err(ApprovedActionFailure {
            public_message: "channel not found or inaccessible".to_owned(),
            audit_denied_reason: Some("private_or_direct_channel_not_member".to_owned()),
        });
    }

    // 2. Reject empty normalized slugs (e.g. "#" or "###").
    let target_slug = normalize_channel_slug(target);
    if target_slug.is_empty() {
        return Err(WorkdeckError::InvalidInput(
            "channel_id must contain a non-empty channel name or id".into(),
        )
        .into());
    }

    // 3. Collect ALL visible non-ID matches and reject ambiguous matches fail-closed.
    let matches_slug = |c: &&workdeck_core::Channel| {
        let name_slug = normalize_channel_slug(&c.name);
        let id_slug = normalize_channel_slug(&c.id);
        c.name.eq_ignore_ascii_case(target)
            || (!name_slug.is_empty() && name_slug == target_slug)
            || (!id_slug.is_empty() && id_slug == target_slug)
    };
    let visible_matches: Vec<&workdeck_core::Channel> =
        visible.iter().filter(matches_slug).collect();
    if visible_matches.len() > 1 {
        return Err(WorkdeckError::InvalidInput(
            "ambiguous channel target; specify exact channel id".into(),
        )
        .into());
    }
    if let Some(single) = visible_matches.first() {
        return Ok((*single).clone());
    }

    // 4. Indistinguishable external error for nonexistent vs unjoined private/DM channels
    //    (preventing existence probing while recording exact denial reason in server-side Cordon audit).
    let hidden_matched = all_channels
        .iter()
        .filter(|c| !visible_ids.contains(c.id.as_str()))
        .any(|c| matches_slug(&c));
    Err(ApprovedActionFailure {
        public_message: "channel not found or inaccessible".to_owned(),
        audit_denied_reason: hidden_matched
            .then(|| "private_or_direct_channel_not_member".to_owned()),
    })
}

fn execute_approved_assistant_action(
    state: &ServerState,
    auth: &AuthenticatedUser,
    run_id: Uuid,
    action: &ProposedActionKind,
) -> Result<(String, Option<Value>), ApprovedActionFailure> {
    action.validate()?;
    match action {
        ProposedActionKind::CreateReminder {
            title,
            due_at,
            recurrence,
        } => {
            let reminder = state.core.create_personal_reminder(
                &auth.user.id,
                CreateReminderInput {
                    title: title.clone(),
                    notes: format!("Approved from Personal Assistant run {run_id}"),
                    due_at: *due_at,
                    recurrence: *recurrence,
                    source_ref: Some(format!("assistant_run:{run_id}")),
                },
                |snap| save(state.snapshot_store.as_deref(), snap),
            )?;
            Ok((format!("reminder:{}", reminder.id), None))
        }
        ProposedActionKind::SaveDoc {
            title,
            markdown,
            space_id,
        } => {
            let spaces = state.core.list_doc_spaces()?;
            let _resolved_space_id = if let Some(requested) =
                space_id.as_deref().map(str::trim).filter(|s| !s.is_empty())
            {
                if spaces.iter().any(|s| s.id == requested) {
                    requested.to_owned()
                } else if let Some(first) = spaces.first() {
                    first.id.clone()
                } else {
                    state
                        .core
                        .create_doc_space(
                            "Personal Notes".to_owned(),
                            "Personal notes and memos saved by Personal Assistant".to_owned(),
                        )?
                        .id
                }
            } else if let Some(first) = spaces.first() {
                first.id.clone()
            } else {
                state
                    .core
                    .create_doc_space(
                        "Personal Notes".to_owned(),
                        "Personal notes and memos saved by Personal Assistant".to_owned(),
                    )?
                    .id
            };

            let doc_id = format!("doc-assistant-{}", Uuid::new_v4().simple());
            let doc_markdown = normalize_doc_markdown(title, markdown);
            let doc = state.core.import_markdown_with_author(
                &doc_id,
                &doc_markdown,
                &auth.user.email,
                &format!("Saved from Personal Assistant run {run_id}"),
            )?;
            let uri = doc.doc_ref.to_uri();
            let event = json!({
                "type": "doc_updated",
                "action": "imported",
                "doc_id": doc.doc_ref.id,
                "title": doc.title,
                "revision": doc.revision,
            });
            Ok((uri, Some(event)))
        }
        ProposedActionKind::CreateMailDraft {
            to,
            subject,
            body,
            in_reply_to,
        } => {
            // Strictly saves to MailFolder::Drafts; never sends externally.
            let draft = state.core.save_mail_draft(
                &auth.user.id,
                &auth.user.email,
                &auth.user.display_name,
                SendMailInput {
                    to: to.clone(),
                    cc: Vec::new(),
                    bcc: Vec::new(),
                    subject: subject.clone(),
                    body: body.clone(),
                    attachments: Vec::new(),
                    thread_id: in_reply_to.clone(),
                    draft_id: None,
                    ics_content: None,
                },
            )?;
            Ok((format!("mail_draft:{}", draft.id), None))
        }
        ProposedActionKind::CreateKanbanTask {
            title,
            description,
            priority,
            due_date,
        } => {
            let task = state.core.create_task(CreateTaskInput {
                title: title.clone(),
                description: description.clone(),
                status: TaskStatus::Backlog,
                priority: parse_kanban_priority(priority),
                assignee_id: Some(auth.user.id.clone()),
                creator_id: auth.user.id.clone(),
                due_date: due_date.clone(),
                labels: vec!["assistant".to_owned()],
                linked_entities: Vec::new(),
            })?;
            let event = json!({
                "type": "task_updated",
                "action": "created",
                "task_id": task.id,
                "task": task,
            });
            Ok((format!("workgraph://task/{}", task.id), Some(event)))
        }
        ProposedActionKind::RecordOpcCashflow {
            entry_kind,
            category,
            amount_minor,
            currency,
            deal_id,
            memo,
        } => {
            let entry = state.core.record_personal_opc_cashflow(
                &auth.user.id,
                RecordOpcCashflowInput {
                    kind: *entry_kind,
                    category: *category,
                    amount_minor: *amount_minor,
                    currency: currency.clone(),
                    deal_id: *deal_id,
                    memo: memo.clone(),
                    recorded_at: None,
                },
                |snap| save(state.snapshot_store.as_deref(), snap),
            )?;
            Ok((
                format!("opc_cashflow:{}#seq-{}", entry.id, entry.sequence),
                None,
            ))
        }
        ProposedActionKind::CreateCalendarEvent {
            title,
            start_at,
            end_at,
            location,
            room,
            description,
        } => {
            let loc_trimmed = location.trim();
            let desc_trimmed = description.trim();
            let full_description = if loc_trimmed.is_empty() || desc_trimmed.contains(loc_trimmed) {
                desc_trimmed.to_owned()
            } else if desc_trimmed.is_empty() {
                format!("Location: {loc_trimmed}")
            } else {
                format!("Location: {loc_trimmed}\n\n{desc_trimmed}")
            };
            let room_panel_id = room
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(ToOwned::to_owned);

            let event = state.core.create_calendar_event(CreateCalendarEventInput {
                title: title.clone(),
                description: full_description,
                organizer_id: auth.user.id.clone(),
                attendee_ids: Vec::new(),
                start_at: *start_at,
                end_at: *end_at,
                room_panel_id,
                meeting_room_code: None,
            })?;
            let ws_event = json!({
                "type": "calendar_updated",
                "action": "created",
                "event_id": event.id,
                "event": event,
            });
            Ok((format!("calendar_event:{}", event.id), Some(ws_event)))
        }
        ProposedActionKind::PostChannelMessage {
            channel_id,
            content,
        } => {
            let visible_channel =
                resolve_visible_channel_for_post(&state.core, &auth.user.id, channel_id)?;
            let message = state.core.post_message_full(PostMessageInput {
                channel: visible_channel.id.clone(),
                author: auth.user.email.clone(),
                author_id: Some(auth.user.id.clone()),
                body: content.clone(),
                thread_root_id: None,
                attachments: Vec::new(),
                card: None,
            })?;
            let ws_event = (visible_channel.kind == ChannelKind::Public).then(|| {
                json!({
                    "type": "message_created",
                    "channel": message.channel,
                    "message": message,
                })
            });
            Ok((
                format!("message:{}:{}", message.channel, message.id),
                ws_event,
            ))
        }
    }
}

pub(super) async fn briefing_get(State(state): State<ServerState>, headers: HeaderMap) -> Response {
    let auth = match require_auth(&state, &headers) {
        Ok(a) => a,
        Err(resp) => return resp,
    };
    if let Err(resp) = require_scope(&auth, "office:read") {
        return resp;
    }

    match omlx_agent::collect_briefing_snapshot(&state.core, &auth.user.id, Utc::now()) {
        Ok(snapshot) => private_json(json!(snapshot)),
        Err(err) => map_workdeck_error(err),
    }
}

#[derive(Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct BriefingGenerateRequest {
    #[serde(default)]
    mode: Option<String>,
}

pub(super) async fn briefing_generate(
    State(state): State<ServerState>,
    headers: HeaderMap,
    Json(req): Json<BriefingGenerateRequest>,
) -> Response {
    let auth = match require_auth(&state, &headers) {
        Ok(a) => a,
        Err(resp) => return resp,
    };
    if let Err(resp) = require_scope(&auth, "office:read") {
        return resp;
    }
    if let Err(resp) = require_scope(&auth, "office:write") {
        return resp;
    }

    let mode = req
        .mode
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or("morning");

    let record = match omlx_agent::generate_daily_briefing(
        &state.core,
        &auth.user.id,
        auth.is_admin_or_owner(),
        mode,
    )
    .await
    {
        Ok(r) => r,
        Err(err) => return map_workdeck_error(err),
    };

    match state
        .core
        .record_personal_briefing(&auth.user.id, record, |snap| {
            save(state.snapshot_store.as_deref(), snap)
        }) {
        Ok(saved) => private_json(json!(saved)),
        Err(err) => map_workdeck_error(err),
    }
}

pub(super) async fn reminder_create(
    State(state): State<ServerState>,
    headers: HeaderMap,
    Json(input): Json<CreateReminderInput>,
) -> Response {
    let auth = match require_auth(&state, &headers) {
        Ok(a) => a,
        Err(resp) => return resp,
    };
    if let Err(resp) = require_scope(&auth, "office:write") {
        return resp;
    }

    match state
        .core
        .create_personal_reminder(&auth.user.id, input, |snap| {
            save(state.snapshot_store.as_deref(), snap)
        }) {
        Ok(reminder) => private_json_status(StatusCode::CREATED, json!(reminder)),
        Err(err) => map_workdeck_error(err),
    }
}

#[derive(Debug, Default, Deserialize)]
pub(super) struct PatchReminderRequest {
    #[serde(flatten)]
    update: UpdateReminderInput,
    #[serde(default)]
    snooze_minutes: Option<i64>,
}

pub(super) async fn reminder_update(
    State(state): State<ServerState>,
    headers: HeaderMap,
    Path(id): Path<String>,
    Json(mut req): Json<PatchReminderRequest>,
) -> Response {
    let auth = match require_auth(&state, &headers) {
        Ok(a) => a,
        Err(resp) => return resp,
    };
    if let Err(resp) = require_scope(&auth, "office:write") {
        return resp;
    }
    let reminder_id = match parse_uuid_path(&id, "reminder") {
        Ok(v) => v,
        Err(resp) => return resp,
    };

    if let Some(mins) = req.snooze_minutes {
        if !(1..=43_200).contains(&mins) {
            return api_error(
                StatusCode::BAD_REQUEST,
                "invalid_input",
                "snooze_minutes must be between 1 and 43200",
            );
        }
        if req.update.snoozed_until.is_none() {
            req.update.snoozed_until = Some(Utc::now() + chrono::Duration::minutes(mins));
        }
        if req.update.status.is_none() {
            req.update.status = Some(ReminderStatus::Snoozed);
        }
    }

    match state
        .core
        .update_personal_reminder(&auth.user.id, reminder_id, req.update, |snap| {
            save(state.snapshot_store.as_deref(), snap)
        }) {
        Ok(reminder) => private_json(json!(reminder)),
        Err(err) => map_workdeck_error(err),
    }
}

pub(super) async fn opc_deal_create(
    State(state): State<ServerState>,
    headers: HeaderMap,
    Json(input): Json<CreateOpcDealInput>,
) -> Response {
    let auth = match require_auth(&state, &headers) {
        Ok(a) => a,
        Err(resp) => return resp,
    };
    if let Err(resp) = require_scope(&auth, "office:write") {
        return resp;
    }

    match state
        .core
        .create_personal_opc_deal(&auth.user.id, input, |snap| {
            save(state.snapshot_store.as_deref(), snap)
        }) {
        Ok(deal) => private_json_status(StatusCode::CREATED, json!(deal)),
        Err(err) => map_workdeck_error(err),
    }
}

pub(super) async fn opc_deal_update(
    State(state): State<ServerState>,
    headers: HeaderMap,
    Path(id): Path<String>,
    Json(update): Json<UpdateOpcDealInput>,
) -> Response {
    let auth = match require_auth(&state, &headers) {
        Ok(a) => a,
        Err(resp) => return resp,
    };
    if let Err(resp) = require_scope(&auth, "office:write") {
        return resp;
    }
    let deal_id = match parse_uuid_path(&id, "deal") {
        Ok(v) => v,
        Err(resp) => return resp,
    };

    match state
        .core
        .update_personal_opc_deal(&auth.user.id, deal_id, update, |snap| {
            save(state.snapshot_store.as_deref(), snap)
        }) {
        Ok(deal) => private_json(json!(deal)),
        Err(err) => map_workdeck_error(err),
    }
}

pub(super) async fn opc_cashflow_record(
    State(state): State<ServerState>,
    headers: HeaderMap,
    Json(input): Json<RecordOpcCashflowInput>,
) -> Response {
    let auth = match require_auth(&state, &headers) {
        Ok(a) => a,
        Err(resp) => return resp,
    };
    if let Err(resp) = require_scope(&auth, "office:write") {
        return resp;
    }

    match state
        .core
        .record_personal_opc_cashflow(&auth.user.id, input, |snap| {
            save(state.snapshot_store.as_deref(), snap)
        }) {
        Ok(entry) => private_json_status(StatusCode::CREATED, json!(entry)),
        Err(err) => map_workdeck_error(err),
    }
}

pub(super) async fn opc_summary(State(state): State<ServerState>, headers: HeaderMap) -> Response {
    let auth = match require_auth(&state, &headers) {
        Ok(a) => a,
        Err(resp) => return resp,
    };
    if let Err(resp) = require_scope(&auth, "office:read") {
        return resp;
    }

    match state.core.personal_opc_summary(&auth.user.id, Utc::now()) {
        Ok(summary) => private_json(json!(summary)),
        Err(err) => map_workdeck_error(err),
    }
}

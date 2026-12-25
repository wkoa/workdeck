//! Principal-local commands. This registry has no MCP or Copilot projection.
//! It shares the audit log, but does not broadcast private content or put an
//! approval card into an organization-wide channel.
use super::*;
use async_trait::async_trait;
use cordon_core::{
    ActionDescriptor, ActionHandler, ActionRegistry, ConsentAuthority, ExecutionContext, RiskTier,
};
use cordon_tauri_bridge::{ConsentDecisionRequest, InvokeOutcome, TauriCordonBridge};
use workdeck_core::personal::{
    Brief, Command, ExecutionMode, GoalCommand, InboxCommand, Language, LocalGoalKey, Mutation,
};
use workdeck_core::{AuthorityAnchorManager, AuthorityScopeStatus};
use workgraph_schema::authority_log::{AuthorityPayload, GoalDecisionKind, SignedAuthorityHead};
use workgraph_schema::goal_chain::GoalKey;
use workgraph_schema::provenance::ScopedReference;
use workgraph_schema::revocation_graph::Change;

mod executors;
mod local;
const SUGGEST: &str = "personal.inbox.suggest";
use executors::Workers;

#[derive(Debug, Clone)]
pub(super) struct PersonalService {
    bridge: Arc<TauriCordonBridge>,
    workers: Workers,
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
        })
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
            let outcomes: BTreeMap<_, _> =
                desk.projects.iter().map(|p| (p.id, p.outcomes())).collect();
            let authority_anchor = match &self.authority_anchor {
                Some(anchor) => anchor.scope_status(owner, desk.authority_anchor_seq),
                None => AuthorityScopeStatus::unconfigured(owner),
            };
            return Ok(
                json!({"desk":desk,"outcomes":outcomes,"governance":desk.governance().map_err(failure)?,"expectations":desk.expectations().map_err(failure)?,"evidence_previews":true,"source_impact_preview":true,"goal_declarations":true,"dated_preview":true,"capabilities":desk.capabilities().map_err(failure)?,"inbox_replay":desk.inbox.replay(&desk.events),
              "authority_anchor":authority_anchor,
              "sample":{"zh":Brief::sample(Language::Zh),"en":Brief::sample(Language::En)},
              "can_review_workflows":ctx.principal.scopes.contains("office:admin"),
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

//! Executable Android Conference Panel SOPs powered by `waybook-spec`,
//! `waybook-runtime`, `waybook-store`, and `waybook-cordon`.

use std::collections::BTreeMap;
use std::path::Path;
use std::sync::Arc;

use async_trait::async_trait;
use chrono::{Duration, Utc};
use cordon_core::{ActionRegistry, ConsentAuthority, ExecutionContext, RiskTier as CordonRiskTier};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use uuid::Uuid;
use waybook_cordon::{AgentReasoner, CordonStepExecutor};
use waybook_runtime::{
    ExecutionTrace, HumanDecision, RunCheckpoint, RunState, SopRunner, StepInvocation,
};
use waybook_spec::{parse_sop, SopSpec, SopStep, StepKind};
use waybook_store::{CheckpointStore, FsStore, InMemoryStore, StoreError, TraceStore};
use workgraph_schema::{
    ActionStyle, CardAction, CardPayload, EntityKind, EntityRef, InteractiveCard,
};

use crate::error::WorkdeckError;

/// Aggregate-only observations. Raw parameters, approver names and notes
/// remain in the original restricted trace store.
#[derive(Debug, Clone, Serialize)]
pub struct WorkflowObservation {
    pub sop_id: String,
    pub version: String,
    pub runs: usize,
    pub interventions: usize,
    pub rejections: usize,
    pub suggestions: Vec<waybook_eval::SopPatchSuggestion>,
}

/// Clean-room embedded SOP for conference panel triage and consented app restart.
pub const ANDROID_PANEL_TRIAGE_SOP: &str = r#"---
id: android-panel-triage
title: "Android Conference Panel Triage & Safe Recovery"
version: "1.0.0"
owner: "@panel-ops"
review_cycle_days: 60
risk_tier: l2_human_consent
allowed_tools:
  - panel.health.inspect
  - panel.casting.diagnose
  - panel.cache.clear
  - panel.app.restart
triggers:
  - "conference panel unresponsive"
  - "wireless casting degraded"
escalation: "@panel-ops-oncall"
---

# Conference Panel Triage

Clean-room standard operating procedure for conference room Android panels (`198.51.100.0/24`).

## Step inspect_health: Inspect Panel Health Telemetry
- kind: deterministic
- obligation: MUST
- tool: panel.health.inspect

Collect read-only battery, thermal, Device Owner, and display telemetry from the target panel.

## Step diagnose_casting: Diagnose Wireless Casting Pipeline
- kind: deterministic
- obligation: SHOULD
- tool: panel.casting.diagnose

Check active cast receiver status, codec availability, and split-tunnel reachability (`verify.example.com:443`).

## Step clear_cache: Clear Reversible Panel Agent Cache
- kind: deterministic
- obligation: SHOULD
- tool: panel.cache.clear

Clear temporary MediaProjection and UI caches without dropping active room pairing.

## Step summarize_triage: Synthesize Root-Cause Summary
- kind: agentic
- obligation: MUST

Summarize collected health and casting telemetry and recommend whether an application restart is warranted.

## Step approve_restart: Approve Conference Panel App Restart
- kind: human_gate
- obligation: MUST

Confirm with the on-duty operator before restarting the Android conference panel application.

## Step restart_app: Restart Panel Agent Application
- kind: deterministic
- obligation: MUST
- tool: panel.app.restart

Restart the conference panel application using an Ed25519-signed single-use Cordon consent ticket.
"#;

/// Clean-room embedded SOP for Weir-verified silent Device Owner Android APK OTA rollout.
pub const ANDROID_PANEL_OTA_SOP: &str = r#"---
id: android-panel-ota
title: "Android Conference Panel Verified Silent OTA Rollout"
version: "1.0.0"
owner: "@panel-ops"
review_cycle_days: 30
risk_tier: l2_human_consent
allowed_tools:
  - panel.health.inspect
  - panel.ota.verify
  - panel.ota.install
triggers:
  - "scheduled panel agent release"
escalation: "@panel-ops-oncall"
---

# Verified Android Panel Silent OTA

Enforces Weir Ed25519 manifest, channel, monotonic `versionCode`, `min_sdk`, and pinned signing certificate verification prior to Device Owner `PackageInstaller` rollout.

## Step inspect_panel: Check Panel Readiness & Device Owner Status
- kind: deterministic
- obligation: MUST
- tool: panel.health.inspect

Verify the target panel is online, not in an active meeting, and provisioned as Device Owner.

## Step verify_manifest: Cryptographically Verify Weir Android Manifest
- kind: deterministic
- obligation: MUST
- tool: panel.ota.verify

Validate Ed25519 signature, channel pin (`stable`), monotonic `versionCode`, `min_sdk`, and pinned APK certificate SHA-256.

## Step review_ota: Summarize OTA Impact & Compatibility
- kind: agentic
- obligation: MUST

Review the verified manifest version, target ABI, and panel readiness prior to operator approval.

## Step approve_ota: Approve Silent Device Owner APK Install
- kind: human_gate
- obligation: MUST

Confirm explicit human approval to mint a single-use Ed25519 Cordon ticket and trigger silent Device Owner OTA installation.

## Step install_ota: Dispatch Verified Silent OTA Install
- kind: deterministic
- obligation: MUST
- tool: panel.ota.install

Verify and install the signed Android APK (`org.workdeck.panelagent`) via Device Owner MDM.
"#;

/// Clean-room embedded SOP for automated domain & enterprise mail server DNS auditing and
/// human-approved reconciliation.
pub const INFRA_DOMAIN_MAIL_SETUP_SOP: &str = r#"---
id: infra-domain-mail-setup
title: "Enterprise Domain & Mail Server DNS Setup"
version: "1.0.0"
owner: "@infra-ops"
review_cycle_days: 30
risk_tier: l2_human_consent
allowed_tools:
  - infra.domain.audit_dns
  - infra.mail.queue_inspect
  - infra.domain.apply_dns
triggers:
  - "domain DNS audit degraded"
  - "configure enterprise mail domain"
escalation: "@infra-ops-oncall"
---

# Enterprise Domain & Mail Server DNS Auto-Setup

Audits Web, MX, SPF, DKIM, and DMARC records on a managed domain (`example.com`), inspects enterprise mail server transport readiness, and reconciles missing DNS records behind an Ed25519 human approval gate.

## Step audit_dns: Audit Managed Domain DNS Records
- kind: deterministic
- obligation: MUST
- tool: infra.domain.audit_dns

Inspect Web A/AAAA, MX, SPF, DKIM, and DMARC records and compute the domain readiness score.

## Step mail_queue_inspect: Inspect Enterprise Mail Server Transport
- kind: deterministic
- obligation: MUST
- tool: infra.mail.queue_inspect

Verify outbound SMTP/Mox transport settings, sent/failed delivery counters, and error telemetry.

## Step approve_dns_apply: Approve Automated DNS Reconciliation
- kind: human_gate
- obligation: MUST

Confirm explicit Admin approval to mint a single-use Ed25519 Cordon ticket and publish missing DNS records.

## Step apply_dns: Reconcile Missing Domain DNS Records
- kind: deterministic
- obligation: MUST
- tool: infra.domain.apply_dns

Stage and verify all missing Web, MX, SPF, DKIM, and DMARC DNS records on the managed domain.
"#;

/// Clean-room embedded SOP for scheduled enterprise mail DKIM selector and keypair rotation.
pub const INFRA_MAIL_DKIM_ROTATION_SOP: &str = r#"---
id: infra-mail-dkim-rotation
title: "Enterprise Mail DKIM Selector & Key Rotation"
version: "1.0.0"
owner: "@infra-ops"
review_cycle_days: 90
risk_tier: l2_human_consent
allowed_tools:
  - infra.mail.queue_inspect
  - infra.mail.rotate_dkim
triggers:
  - "scheduled DKIM key rotation"
escalation: "@infra-ops-oncall"
---

# Enterprise Mail DKIM Selector Rotation

Inspects mail server queue health before rotating the active DKIM selector and public key record behind an Ed25519 Admin approval gate.

## Step mail_queue_inspect: Inspect Mail Server Delivery Health
- kind: deterministic
- obligation: MUST
- tool: infra.mail.queue_inspect

Confirm the mail transport is healthy with no active outage before rotating DKIM keys.

## Step approve_dkim_rotation: Approve DKIM Selector & Key Rotation
- kind: human_gate
- obligation: MUST

Confirm explicit Admin approval to mint a single-use Ed25519 Cordon ticket and rotate DKIM credentials.

## Step rotate_dkim: Rotate DKIM Selector & Stage DNS Record
- kind: deterministic
- obligation: MUST
- tool: infra.mail.rotate_dkim

Increment the active DKIM selector, generate a fresh public key, and stage the updated TXT record.
"#;

/// Public metadata summary of a registered executable SOP.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SopSummary {
    /// Canonical SOP identifier (e.g., `"android-panel-triage"`).
    pub id: String,
    /// Human-readable SOP title.
    pub title: String,
    /// SemVer string.
    pub version: String,
    /// Owning team or handle.
    pub owner: String,
    /// Governance risk tier label.
    pub risk_tier: String,
    /// Review cycle in days.
    pub review_cycle_days: u32,
    /// Allowlisted Cordon tools permitted by this SOP.
    pub allowed_tools: Vec<String>,
    /// Number of steps in the SOP.
    pub step_count: usize,
    /// Deterministic SHA-256 structural digest bound into run checkpoints.
    pub digest: String,
    /// Ordered step definitions.
    pub steps: Vec<SopStep>,
}

impl From<&SopSpec> for SopSummary {
    fn from(spec: &SopSpec) -> Self {
        Self {
            id: spec.id.clone(),
            title: spec.title.clone(),
            version: spec.version.clone(),
            owner: spec.owner.clone(),
            risk_tier: spec.risk_tier.as_str().to_string(),
            review_cycle_days: spec.review_cycle_days,
            allowed_tools: spec.allowed_tools.clone(),
            step_count: spec.steps.len(),
            digest: spec.digest(),
            steps: spec.steps.clone(),
        }
    }
}

/// Outcome returned when starting or resuming a Waybook SOP run.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SopRunOutcome {
    /// Complete or partial execution trace up to suspension/completion.
    pub trace: ExecutionTrace,
    /// Whether the run is currently suspended at a `human_gate` step.
    pub suspended: bool,
    /// Persisted checkpoint when `suspended == true`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub checkpoint: Option<RunCheckpoint>,
    /// Validated `workgraph_schema::InteractiveCard` (`CardPayload::SopProgress`) posted to the workspace.
    pub card: InteractiveCard,
}

/// Deterministic built-in [`AgentReasoner`] tailored for Android conference panel SOPs.
#[derive(Debug, Default, Clone, Copy)]
pub struct WorkdeckPanelReasoner;

#[async_trait]
impl AgentReasoner for WorkdeckPanelReasoner {
    async fn reason(
        &self,
        invocation: &StepInvocation,
        step: &SopStep,
        context: &Value,
    ) -> Result<Value, String> {
        let panel_id = context
            .get("panel_id")
            .and_then(Value::as_str)
            .unwrap_or("unknown-panel");
        let observed_steps: Vec<String> = context
            .as_object()
            .map(|obj| {
                let mut keys: Vec<String> = obj.keys().cloned().collect();
                keys.sort();
                keys
            })
            .unwrap_or_default();

        let recommendation = if invocation.sop_id == "android-panel-ota" {
            format!(
                "Panel '{panel_id}' passed readiness and Weir Ed25519 manifest checks; ready for operator approval to dispatch silent Device Owner OTA."
            )
        } else if invocation.sop_id.starts_with("infra-") {
            let domain = context
                .get("domain")
                .and_then(Value::as_str)
                .unwrap_or("primary-domain");
            format!(
                "Infrastructure diagnostics for '{domain}' completed; ready for Admin Ed25519 human gate decision."
            )
        } else {
            format!(
                "Panel '{panel_id}' health, casting diagnostics, and reversible cache cleanup completed; ready for operator approval on app restart."
            )
        };

        Ok(json!({
            "run_id": invocation.run_id.to_string(),
            "sop_id": invocation.sop_id,
            "step_id": step.id,
            "panel_id": panel_id,
            "recommendation": recommendation,
            "observed_context_keys": observed_steps,
            "allowed_tools": invocation.allowed_tools,
        }))
    }
}

/// Persistence backend switching cleanly between [`InMemoryStore`] and durable [`FsStore`].
#[derive(Debug)]
pub enum SopStoreBackend {
    /// Volatile in-memory checkpoint & trace store (default).
    Memory(InMemoryStore),
    /// Crash-safe atomic filesystem store (`--data-dir`).
    Fs(FsStore),
}

impl SopStoreBackend {
    /// Creates an in-memory store.
    pub fn memory() -> Self {
        Self::Memory(InMemoryStore::new())
    }

    /// Opens or initializes a durable filesystem store under `dir`.
    pub fn open_fs(dir: &Path) -> Result<Self, StoreError> {
        Ok(Self::Fs(FsStore::open(dir)?))
    }

    /// Saves or replaces a suspended run checkpoint.
    pub fn save_checkpoint(&self, cp: &RunCheckpoint) -> Result<(), StoreError> {
        match self {
            Self::Memory(s) => s.save_checkpoint(cp),
            Self::Fs(s) => s.save_checkpoint(cp),
        }
    }

    /// Atomically claims and removes a pending checkpoint so concurrent resumes cannot double-execute.
    pub fn claim_checkpoint(&self, run_id: Uuid) -> Result<Option<RunCheckpoint>, StoreError> {
        match self {
            Self::Memory(s) => s.claim_checkpoint(run_id),
            Self::Fs(s) => s.claim_checkpoint(run_id),
        }
    }

    /// Lists all currently pending suspended checkpoints.
    pub fn list_checkpoints(&self) -> Result<Vec<RunCheckpoint>, StoreError> {
        match self {
            Self::Memory(s) => s.list_checkpoints(),
            Self::Fs(s) => s.list_checkpoints(),
        }
    }

    /// Appends a completed or escalated trace to the trace log.
    pub fn append_trace(&self, trace: &ExecutionTrace) -> Result<(), StoreError> {
        match self {
            Self::Memory(s) => s.append_trace(trace),
            Self::Fs(s) => s.append_trace(trace),
        }
    }

    /// Loads recorded execution traces for `sop_id`.
    pub fn load_traces(&self, sop_id: &str) -> Result<Vec<ExecutionTrace>, StoreError> {
        match self {
            Self::Memory(s) => s.load_traces(sop_id),
            Self::Fs(s) => s.load_traces(sop_id),
        }
    }
}

/// Manages embedded Waybook SOP definitions, checkpoint persistence, Cordon ticket
/// attachment on human-gate approval, and Workgraph `SopProgress` card generation.
#[derive(Debug)]
pub struct SopManager {
    specs: BTreeMap<String, SopSpec>,
    store: SopStoreBackend,
    registry: Arc<ActionRegistry>,
    consent_authority: Arc<ConsentAuthority>,
}

impl SopManager {
    /// Parses the embedded clean-room Android panel and infrastructure maintenance SOP specs
    /// and initializes the manager.
    pub fn new(
        store: SopStoreBackend,
        registry: Arc<ActionRegistry>,
        consent_authority: Arc<ConsentAuthority>,
    ) -> Result<Self, WorkdeckError> {
        let mut specs = BTreeMap::new();
        for raw in [
            ANDROID_PANEL_TRIAGE_SOP,
            ANDROID_PANEL_OTA_SOP,
            INFRA_DOMAIN_MAIL_SETUP_SOP,
            INFRA_MAIL_DKIM_ROTATION_SOP,
        ] {
            let spec = parse_sop(raw)?;
            specs.insert(spec.id.clone(), spec);
        }
        Ok(Self {
            specs,
            store,
            registry,
            consent_authority,
        })
    }

    /// Lists metadata summaries for all registered SOPs.
    pub fn list_sops(&self) -> Vec<SopSummary> {
        self.specs.values().map(SopSummary::from).collect()
    }

    /// Inspect existing executable workflows in place. Never mutate a spec
    /// or turn a reviewer note into an instruction for a subsequent run.
    pub fn observations(&self) -> Result<Vec<WorkflowObservation>, WorkdeckError> {
        let tools = self
            .registry
            .list()
            .into_iter()
            .filter(|d| d.risk_tier != CordonRiskTier::L3Forbidden)
            .map(|d| d.name)
            .collect();
        self.specs
            .values()
            .map(|spec| {
                let mut traces = self.load_traces(&spec.id)?;
                for step in traces.iter_mut().flat_map(|t| &mut t.steps) {
                    step.intervention_note = None;
                    if let waybook_runtime::StepOutcome::RejectedByHuman { reason, .. } =
                        &mut step.outcome
                    {
                        *reason = "Manual rejection".into();
                    }
                }
                let report = waybook_eval::analyze_drift(spec, &traces, &tools, Default::default())
                    .map_err(|e| WorkdeckError::Internal(e.to_string()))?;
                Ok(WorkflowObservation {
                    sop_id: spec.id.clone(),
                    version: spec.version.clone(),
                    runs: report.total_runs,
                    interventions: report.total_interventions,
                    rejections: report.total_rejections,
                    suggestions: waybook_eval::propose_sop_revisions(spec, &report),
                })
            })
            .collect()
    }

    /// Lists all currently suspended SOP run checkpoints awaiting human decision.
    pub fn list_pending(&self) -> Result<Vec<RunCheckpoint>, WorkdeckError> {
        Ok(self.store.list_checkpoints()?)
    }

    /// Loads completed/escalated execution traces for `sop_id`.
    pub fn load_traces(&self, sop_id: &str) -> Result<Vec<ExecutionTrace>, WorkdeckError> {
        Ok(self.store.load_traces(sop_id)?)
    }

    /// Starts an executable SOP targeting `panel_id` under `ctx`.
    pub async fn start_sop(
        &self,
        sop_id: &str,
        panel_id: &str,
        extra_params: Option<Value>,
        ctx: ExecutionContext,
    ) -> Result<SopRunOutcome, WorkdeckError> {
        let spec = self
            .specs
            .get(sop_id)
            .ok_or_else(|| WorkdeckError::NotFound(format!("SOP '{sop_id}' not found")))?;

        let mut initial_ctx = match extra_params {
            Some(Value::Object(map)) => Value::Object(map),
            Some(Value::Null) | None => json!({}),
            Some(_) => {
                return Err(WorkdeckError::InvalidInput(
                    "SOP initial params must be a JSON object".into(),
                ));
            }
        };
        if let Some(obj) = initial_ctx.as_object_mut() {
            if sop_id.starts_with("infra-") {
                let trimmed = panel_id.trim();
                if !obj.contains_key("domain")
                    && !trimmed.is_empty()
                    && !trimmed.starts_with("panel-")
                {
                    obj.insert("domain".into(), Value::String(trimmed.to_string()));
                }
            } else {
                obj.insert("panel_id".into(), Value::String(panel_id.to_string()));
            }
        }

        let executor =
            CordonStepExecutor::new(Arc::clone(&self.registry), ctx, WorkdeckPanelReasoner);
        let runner = SopRunner::new(executor);
        let (trace, checkpoint) = runner.start(spec, initial_ctx).await?;

        if let Some(ref cp) = checkpoint {
            self.store.save_checkpoint(cp)?;
        } else {
            self.store.append_trace(&trace)?;
        }

        let card = build_sop_progress_card(spec, &trace)?;
        Ok(SopRunOutcome {
            suspended: checkpoint.is_some(),
            trace,
            checkpoint,
            card,
        })
    }

    /// Atomically claims and resumes a suspended SOP run checkpoint with an operator decision.
    ///
    /// When `approved == true`, mints a single-use Ed25519 Cordon [`cordon_core::ConsentTicket`]
    /// bound to the immediately-following `L2HumanConsent` tool step (if any) and attaches it
    /// exclusively to `(run_id, step_id)` via [`CordonStepExecutor::attach_consent_for_step`].
    pub async fn resume_sop(
        &self,
        run_id: Uuid,
        approved: bool,
        note: Option<String>,
        override_applied: bool,
        ctx: ExecutionContext,
    ) -> Result<SopRunOutcome, WorkdeckError> {
        let checkpoint = self.store.claim_checkpoint(run_id)?.ok_or_else(|| {
            WorkdeckError::NotFound(format!("pending SOP run '{run_id}' not found"))
        })?;

        let spec = self.specs.get(&checkpoint.sop_id).ok_or_else(|| {
            WorkdeckError::NotFound(format!("SOP '{}' not found", checkpoint.sop_id))
        })?;

        let executor = CordonStepExecutor::new(
            Arc::clone(&self.registry),
            ctx.clone(),
            WorkdeckPanelReasoner,
        );

        let mut decision = if approved {
            HumanDecision::approve(ctx.principal.id.clone()).with_override(override_applied)
        } else {
            HumanDecision::reject(
                ctx.principal.id.clone(),
                note.clone()
                    .filter(|s| !s.trim().is_empty())
                    .unwrap_or_else(|| "rejected by human operator".into()),
            )
        };
        if approved {
            if let Some(n) = note {
                if !n.trim().is_empty() {
                    decision = decision.with_note(n);
                }
            }
        }
        if let Err(err) = executor.verify_human_decision(&decision) {
            let _ = self.store.save_checkpoint(&checkpoint);
            return Err(err.into());
        }

        // If approved and the immediately following deterministic step invokes an L2HumanConsent
        // Cordon action, mint a single-use Ed25519 ticket bound to the exact checkpoint context
        // and attach it strictly to `(run_id, step_id)`.
        if approved {
            if let Some(next_step) = spec.steps.get(checkpoint.next_step_index + 1) {
                if next_step.kind == StepKind::Deterministic {
                    if let Some(ref tool_name) = next_step.tool {
                        let is_l2 = self
                            .registry
                            .descriptor(tool_name)
                            .is_some_and(|d| d.risk_tier == CordonRiskTier::L2HumanConsent);
                        if is_l2 {
                            let ticket = self.consent_authority.issue_for_agent(
                                tool_name,
                                &checkpoint.context,
                                &ctx.principal.id,
                                ctx.agent_id().map(str::to_string),
                                Duration::seconds(60),
                            )?;
                            executor.attach_consent_for_step(
                                checkpoint.run_id,
                                &next_step.id,
                                ticket,
                            )?;
                        }
                    }
                }
            }
        }

        let runner = SopRunner::new(executor);
        let (trace, next_cp) = match runner.resume(spec, checkpoint.clone(), decision).await {
            Ok(res) => res,
            Err(err) => {
                let _ = self.store.save_checkpoint(&checkpoint);
                return Err(err.into());
            }
        };

        if let Some(ref cp) = next_cp {
            self.store.save_checkpoint(cp)?;
        } else {
            self.store.append_trace(&trace)?;
        }

        let card = build_sop_progress_card(spec, &trace)?;
        Ok(SopRunOutcome {
            suspended: next_cp.is_some(),
            trace,
            checkpoint: next_cp,
            card,
        })
    }
}

/// Builds a validated `workgraph_schema::InteractiveCard` (`CardPayload::SopProgress`)
/// reflecting the latest state of an SOP execution run.
pub fn build_sop_progress_card(
    spec: &SopSpec,
    trace: &ExecutionTrace,
) -> Result<InteractiveCard, WorkdeckError> {
    let run_ref = EntityRef::new(EntityKind::SopRun, trace.run_id.to_string())?;
    let sop_ref = EntityRef::new(EntityKind::Sop, &spec.id)?;
    let total_steps = u32::try_from(spec.steps.len()).unwrap_or(1).max(1);
    let completed_steps = u32::try_from(trace.steps.len())
        .unwrap_or(total_steps)
        .min(total_steps);

    let (suspended_step, status_label, summary, actions) = match &trace.state {
        RunState::Suspended { step_id, prompt } => (
            Some(step_id.clone()),
            "Awaiting Human Gate",
            format!("Paused at step '{step_id}': {prompt}"),
            vec![
                CardAction {
                    id: "approve-gate".into(),
                    label: "Approve & Resume SOP".into(),
                    style: ActionStyle::Primary,
                    action_name: "workdeck.sop.approve".into(),
                    requires_confirmation: true,
                },
                CardAction {
                    id: "reject-gate".into(),
                    label: "Reject & Escalate".into(),
                    style: ActionStyle::Danger,
                    action_name: "workdeck.sop.reject".into(),
                    requires_confirmation: false,
                },
            ],
        ),
        RunState::Completed => (
            None,
            "Completed",
            format!(
                "Completed all {completed_steps}/{total_steps} steps with Cordon SHA-256 audit linkage."
            ),
            Vec::new(),
        ),
        RunState::Escalated { step_id, reason } => (
            None,
            "Escalated",
            format!("Escalated at step '{step_id}': {reason}"),
            Vec::new(),
        ),
    };

    let card_id = format!("sop-{}-{}", trace.run_id, completed_steps);
    let card = InteractiveCard {
        card_id,
        title: format!("SOP {}: {}", spec.title, status_label),
        summary,
        created_at: Utc::now(),
        payload: CardPayload::SopProgress {
            run_ref,
            sop_ref,
            completed_steps,
            total_steps,
            suspended_step,
        },
        actions,
    };
    card.validate()?;
    Ok(card)
}

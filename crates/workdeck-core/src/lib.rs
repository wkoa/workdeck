//! Workdeck Core: clean-room Agent-Native office workspace, wireless casting, and
//! Android conference panel operations domain engine built on `wkoa/trestle`.
//!
//! # Security Architecture
//!
//! - **Privilege-separated Cordon action bus (`L0–L3`)**: Ed25519 [`ConsentAuthority`]
//!   signing keys remain strictly inside Rust (`TauriCordonBridge`), never exposed to UI clients.
//! - **Executable SOPs (`waybook-*`)**: Embedded Android panel SOPs suspend at `human_gate`
//!   checkpoints, emit validated `workgraph_schema::InteractiveCard` updates, and link every
//!   executed step to the tamper-evident SHA-256 [`AuditLog`].
//! - **Weir Android APK OTA verification (`weir-manifest`)**: Enforces Ed25519 signature,
//!   channel pin, monotonic `versionCode`, `min_sdk`, and pinned signing certificate SHA-256.
//! - **Consent-first Telepane panel simulator (`telepane-session` + `telepane-input`)**:
//!   Blocks all remote touch/system input until explicitly approved and cancels held touches
//!   on disconnect.

pub mod actions;
pub mod agent_wire;
pub mod error;
pub mod ota;
pub mod panel;
pub mod sops;
pub mod workspace;

use std::collections::BTreeSet;
use std::path::PathBuf;
use std::sync::{Arc, RwLock};

use cordon_core::{
    ActionDescriptor, ActionRegistry, ActionResponse, AgentIdentity, AuditEntry, AuditLog,
    ConsentAuthority, ExecutionContext, Principal,
};
use cordon_tauri_bridge::{
    ConsentDecisionRequest, InvokeOutcome, PendingConsent, TauriCordonBridge,
};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use uuid::Uuid;
use waybook_runtime::RunCheckpoint;
use workgraph_schema::{Document, DocumentPatch, InteractiveCard};

pub use actions::{
    build_approval_card, register_default_actions, LiveActionOutcome, LivePanelDispatcher,
    NoopLiveDispatcher, PanelRuntime,
};
pub use agent_wire::{
    ActionStatus, AgentCapabilities, AgentToServer, CastReceiverMode, ConsentOutcome,
    PanelTelemetry, ServerToAgent, SessionMode, TelepaneEvent, TouchAction, WireSystemAction,
    WIRE_PROTOCOL_VERSION,
};
pub use error::WorkdeckError;
pub use ota::{
    demo_split_policy, parse_panel_semver, DemoOtaAuthority, OtaVerifyReport, DEMO_ANDROID_ARCH,
    DEMO_ANDROID_CHANNEL, DEMO_ANDROID_PACKAGE, DEMO_OTA_KEY_ID, DEMO_OTA_MIN_SDK,
    DEMO_OTA_VERSION, DEMO_OTA_VERSION_CODE,
};
pub use panel::{
    current_epoch_ms, generate_six_digit_cast_code, CastFrameMeta, PanelRecord,
    SimulatedAndroidPanel, SimulatedScreenSnapshot, SimulatedTouchPoint, MINIMAL_VALID_JPEG,
};
pub use sops::{
    build_sop_progress_card, SopManager, SopRunOutcome, SopStoreBackend, SopSummary,
    WorkdeckPanelReasoner, ANDROID_PANEL_OTA_SOP, ANDROID_PANEL_TRIAGE_SOP,
};
pub use workspace::{
    BacklinksView, ChannelMessage, WorkspaceStore, DEFAULT_OPS_CHANNEL, DEMO_PANEL_ID,
    DEMO_RUNBOOK_DOC_ID,
};

/// Default RFC 2606 principal identifier for local operator sessions.
pub const DEFAULT_PRINCIPAL_ID: &str = "alice@example.com";

/// Default delegated operations agent identifier.
pub const DEFAULT_AGENT_ID: &str = "workdeck-ops-agent";

/// Configuration for initializing a [`WorkdeckState`] engine instance.
#[derive(Debug, Default)]
pub struct WorkdeckConfig {
    /// Whether to seed demo workspace content and the in-process `panel-room-301` simulator.
    pub demo_mode: bool,
    /// Optional durable storage directory for Waybook checkpoints and traces.
    pub data_dir: Option<PathBuf>,
    /// Optional live WebSocket dispatcher for connected physical Android panels.
    pub live_dispatcher: Option<Arc<dyn LivePanelDispatcher>>,
}

/// Outcome returned by [`WorkdeckState::invoke_action`], attaching the automatically posted
/// `ApprovalRequest` interactive card whenever an `L2HumanConsent` action suspends.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "status", rename_all = "snake_case")]
pub enum PanelInvokeOutcome {
    /// Action executed immediately and recorded a hash-chained audit entry.
    Completed {
        /// Handler JSON payload.
        output: Value,
        /// Sequence number in the Cordon SHA-256 audit chain.
        audit_seq: u64,
        /// Entry SHA-256 hash in the audit chain.
        audit_hash: String,
    },
    /// `L2HumanConsent` action paused awaiting human approval inside Rust.
    ConsentRequired {
        /// Server-stored pending consent prompt preview.
        prompt: Box<PendingConsent>,
        /// Validated `workgraph_schema::InteractiveCard` automatically posted to `#ops-conference-rooms`.
        card: Box<InteractiveCard>,
    },
}

/// High-level workspace health & count summary returned by `GET /api/workspace/summary`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WorkspaceSummary {
    /// Whether demo mode (`panel-room-301` simulator + seeded runbook) is active.
    pub demo: bool,
    /// Active default operator principal identifier.
    pub principal_id: String,
    /// Scopes granted to the default operator session.
    pub scopes: Vec<String>,
    /// Number of workspace channel messages.
    pub message_count: usize,
    /// Number of indexed dual-representation Workgraph documents.
    pub document_count: usize,
    /// Number of indexed interactive collaboration cards.
    pub card_count: usize,
    /// Total registered conference panels (live + simulated).
    pub panel_count: usize,
    /// Currently online conference panels.
    pub online_panel_count: usize,
    /// Currently pending L2 HITL consent prompts.
    pub pending_consent_count: usize,
    /// Currently suspended Waybook SOP runs awaiting human gates.
    pub pending_sop_count: usize,
    /// Total entries recorded in the SHA-256 hash-chained audit log.
    pub audit_entry_count: usize,
    /// Result of verifying the complete Cordon audit hash chain.
    pub audit_chain_valid: bool,
    /// Public OTA signing key identifier.
    pub ota_key_id: String,
    /// Public Ed25519 OTA verifying key (lowercase hex; private seed stays inside Rust).
    pub ota_verifying_key_hex: String,
    /// Pinned Android APK signing certificate SHA-256 fingerprint.
    pub pinned_signing_cert_sha256: String,
}

/// Primary domain facade combining Workgraph collaboration, Android conference panel fleet
/// management, Cordon `L0–L3` capability bus + HITL bridge, Waybook SOPs, and Weir OTA.
#[derive(Debug)]
pub struct WorkdeckState {
    demo_mode: bool,
    workspace: RwLock<WorkspaceStore>,
    runtime: Arc<PanelRuntime>,
    audit_log: Arc<AuditLog>,
    bridge: Arc<TauriCordonBridge>,
    sops: Arc<SopManager>,
}

impl WorkdeckState {
    /// Constructs a [`WorkdeckState`] engine from `config`.
    pub fn new(config: WorkdeckConfig) -> Result<Self, WorkdeckError> {
        let ota = Arc::new(DemoOtaAuthority::new()?);
        let dispatcher = config
            .live_dispatcher
            .unwrap_or_else(|| Arc::new(NoopLiveDispatcher));
        let runtime = Arc::new(PanelRuntime::new(config.demo_mode, ota, dispatcher)?);

        let consent_authority = Arc::new(ConsentAuthority::generate());
        let audit_log = Arc::new(AuditLog::new());
        let mut registry =
            ActionRegistry::new(Arc::clone(&consent_authority), Arc::clone(&audit_log));
        register_default_actions(&mut registry, Arc::clone(&runtime))?;
        let registry = Arc::new(registry);

        let bridge = Arc::new(TauriCordonBridge::try_new(
            Arc::clone(&registry),
            Arc::clone(&consent_authority),
        )?);

        let store = match &config.data_dir {
            Some(dir) => SopStoreBackend::open_fs(&dir.join("waybook"))?,
            None => SopStoreBackend::memory(),
        };
        let sops = Arc::new(SopManager::new(
            store,
            Arc::clone(&registry),
            Arc::clone(&consent_authority),
        )?);

        let mut workspace = WorkspaceStore::new();
        if config.demo_mode {
            workspace.seed_demo()?;
        }

        Ok(Self {
            demo_mode: config.demo_mode,
            workspace: RwLock::new(workspace),
            runtime,
            audit_log,
            bridge,
            sops,
        })
    }

    /// Convenience constructor pre-seeded with clean RFC 5737 / RFC 2606 demo workspace data
    /// and the in-process `panel-room-301` Android conference panel simulator.
    pub fn with_demo_seed() -> Result<Self, WorkdeckError> {
        Self::new(WorkdeckConfig {
            demo_mode: true,
            data_dir: None,
            live_dispatcher: None,
        })
    }

    /// Returns whether demo mode is enabled.
    pub fn is_demo(&self) -> bool {
        self.demo_mode
    }

    /// Returns the shared [`PanelRuntime`] holding fleet records, simulator, and OTA authority.
    pub fn panel_runtime(&self) -> &Arc<PanelRuntime> {
        &self.runtime
    }

    /// Returns the ephemeral [`DemoOtaAuthority`] (public verification + demo manifest signer).
    pub fn ota(&self) -> &Arc<DemoOtaAuthority> {
        &self.runtime.ota
    }

    /// Returns the Cordon [`AuditLog`].
    pub fn audit_log(&self) -> &Arc<AuditLog> {
        &self.audit_log
    }

    /// Builds the default authenticated operator [`ExecutionContext`] (`alice@example.com`).
    pub fn default_operator_context(&self) -> ExecutionContext {
        let scopes = BTreeSet::from([
            "panel:read".to_string(),
            "panel:write".to_string(),
            "panel:admin".to_string(),
        ]);
        ExecutionContext {
            principal: Principal {
                id: DEFAULT_PRINCIPAL_ID.to_string(),
                scopes,
                device_fingerprint: Some("workdeck-console-local".into()),
            },
            agent: None,
        }
    }

    /// Builds an On-Behalf-Of delegated agent [`ExecutionContext`] with explicit allowed scopes.
    pub fn delegated_context(
        &self,
        principal_id: &str,
        agent_id: Option<&str>,
        scopes: BTreeSet<String>,
    ) -> ExecutionContext {
        ExecutionContext {
            principal: Principal {
                id: principal_id.to_string(),
                scopes: scopes.clone(),
                device_fingerprint: Some("workdeck-console-local".into()),
            },
            agent: agent_id.map(|id| AgentIdentity {
                id: id.to_string(),
                allowed_scopes: scopes,
            }),
        }
    }

    /// Computes a real-time [`WorkspaceSummary`] snapshot.
    pub fn summary(&self) -> Result<WorkspaceSummary, WorkdeckError> {
        let (message_count, document_count, card_count) = {
            let ws = self
                .workspace
                .read()
                .map_err(|_| WorkdeckError::Internal("workspace lock poisoned".into()))?;
            (ws.message_count(), ws.document_count(), ws.card_count())
        };
        let panels = self.runtime.list_panels()?;
        let online_panel_count = panels.iter().filter(|p| p.online).count();
        let pending_consent_count = self.bridge.pending_consents()?.len();
        let pending_sop_count = self.sops.list_pending()?.len();
        let audit_entry_count = self.audit_log.len()?;
        let audit_chain_valid = self.audit_log.verify_chain()?;
        let default_ctx = self.default_operator_context();

        Ok(WorkspaceSummary {
            demo: self.demo_mode,
            principal_id: default_ctx.principal.id,
            scopes: default_ctx.principal.scopes.into_iter().collect(),
            message_count,
            document_count,
            card_count,
            panel_count: panels.len(),
            online_panel_count,
            pending_consent_count,
            pending_sop_count,
            audit_entry_count,
            audit_chain_valid,
            ota_key_id: self.runtime.ota.key_id().to_string(),
            ota_verifying_key_hex: self.runtime.ota.verifying_key_hex(),
            pinned_signing_cert_sha256: self.runtime.ota.pinned_signing_cert_sha256().to_string(),
        })
    }

    /// Lists workspace messages (all channels or filtered by `channel`).
    pub fn list_messages(
        &self,
        channel: Option<&str>,
    ) -> Result<Vec<ChannelMessage>, WorkdeckError> {
        let ws = self
            .workspace
            .read()
            .map_err(|_| WorkdeckError::Internal("workspace lock poisoned".into()))?;
        Ok(ws.list_messages(channel))
    }

    /// Posts a workspace message (and optional validated [`InteractiveCard`]).
    pub fn post_message(
        &self,
        channel: String,
        author: String,
        body: String,
        card: Option<InteractiveCard>,
    ) -> Result<ChannelMessage, WorkdeckError> {
        let mut ws = self
            .workspace
            .write()
            .map_err(|_| WorkdeckError::Internal("workspace lock poisoned".into()))?;
        ws.post_message(channel, author, body, card)
    }

    /// Lists all indexed dual-representation documents.
    pub fn list_documents(&self) -> Result<Vec<Document>, WorkdeckError> {
        let ws = self
            .workspace
            .read()
            .map_err(|_| WorkdeckError::Internal("workspace lock poisoned".into()))?;
        Ok(ws.list_documents())
    }

    /// Gets a single dual-representation document by ID.
    pub fn get_document(&self, id: &str) -> Result<Document, WorkdeckError> {
        let ws = self
            .workspace
            .read()
            .map_err(|_| WorkdeckError::Internal("workspace lock poisoned".into()))?;
        ws.get_document(id)
    }

    /// Parses and imports Markdown as a validated [`Document`].
    pub fn import_markdown(&self, id: &str, markdown: &str) -> Result<Document, WorkdeckError> {
        let mut ws = self
            .workspace
            .write()
            .map_err(|_| WorkdeckError::Internal("workspace lock poisoned".into()))?;
        ws.import_markdown(id, markdown)
    }

    /// Atomically applies a [`DocumentPatch`] with optimistic revision concurrency.
    pub fn patch_document(
        &self,
        id: &str,
        patch: &DocumentPatch,
    ) -> Result<Document, WorkdeckError> {
        let mut ws = self
            .workspace
            .write()
            .map_err(|_| WorkdeckError::Internal("workspace lock poisoned".into()))?;
        ws.patch_document(id, patch)
    }

    /// Queries bidirectional [`WorkspaceGraph`](workgraph_schema::WorkspaceGraph) backlinks for `uri`.
    pub fn backlinks(&self, uri: &str) -> Result<BacklinksView, WorkdeckError> {
        let ws = self
            .workspace
            .read()
            .map_err(|_| WorkdeckError::Internal("workspace lock poisoned".into()))?;
        ws.backlinks(uri)
    }

    /// Lists all known conference panels.
    pub fn list_panels(&self) -> Result<Vec<PanelRecord>, WorkdeckError> {
        self.runtime.list_panels()
    }

    /// Lists all registered Cordon [`ActionDescriptor`]s.
    pub fn list_actions(&self) -> Vec<ActionDescriptor> {
        self.bridge.list_actions()
    }

    /// Invokes a Cordon action through [`TauriCordonBridge`].
    ///
    /// Whenever `InvokeOutcome::ConsentRequired { prompt }` is returned, this automatically
    /// emits and posts a validated [`InteractiveCard`] (`CardPayload::ApprovalRequest`) into
    /// `#ops-conference-rooms`!
    pub async fn invoke_action(
        &self,
        ctx: &ExecutionContext,
        action: String,
        params: Value,
    ) -> Result<PanelInvokeOutcome, WorkdeckError> {
        match self.bridge.invoke(ctx, action, params).await? {
            InvokeOutcome::Completed {
                output,
                audit_seq,
                audit_hash,
            } => Ok(PanelInvokeOutcome::Completed {
                output,
                audit_seq,
                audit_hash,
            }),
            InvokeOutcome::ConsentRequired { prompt } => {
                let card = build_approval_card(&prompt)?;
                let _ = self.post_message(
                    DEFAULT_OPS_CHANNEL.into(),
                    DEFAULT_AGENT_ID.into(),
                    format!(
                        "Human approval requested for L2 action `{}` (request `{}`).",
                        prompt.action, prompt.request_id
                    ),
                    Some(card.clone()),
                )?;
                Ok(PanelInvokeOutcome::ConsentRequired {
                    prompt: Box::new(prompt),
                    card: Box::new(card),
                })
            }
        }
    }

    /// Lists active pending L2 consent prompts.
    pub fn pending_consents(&self) -> Result<Vec<PendingConsent>, WorkdeckError> {
        Ok(self.bridge.pending_consents()?)
    }

    /// Resolves a pending L2 HITL consent prompt inside Rust using the caller's current
    /// [`ExecutionContext`], minting a single-use Ed25519 ticket on approval.
    pub async fn resolve_consent(
        &self,
        ctx: &ExecutionContext,
        request_id: Uuid,
        approved: bool,
    ) -> Result<Option<ActionResponse>, WorkdeckError> {
        let resp = self
            .bridge
            .resolve_consent(
                ctx,
                ConsentDecisionRequest {
                    request_id,
                    approved,
                },
            )
            .await?;

        let status_word = if approved {
            "approved and executed"
        } else {
            "rejected"
        };
        let _ = self.post_message(
            DEFAULT_OPS_CHANNEL.into(),
            ctx.principal.id.clone(),
            format!("Consent request `{request_id}` was {status_word}."),
            None,
        );
        Ok(resp)
    }

    /// Lists all hash-chained Cordon [`AuditEntry`] records.
    pub fn audit_entries(&self) -> Result<Vec<AuditEntry>, WorkdeckError> {
        Ok(self.bridge.audit_entries()?)
    }

    /// Verifies every link in the Cordon SHA-256 audit hash chain.
    pub fn verify_audit_chain(&self) -> Result<bool, WorkdeckError> {
        Ok(self.bridge.verify_audit_chain()?)
    }

    /// Lists all registered executable Waybook SOP summaries.
    pub fn list_sops(&self) -> Vec<SopSummary> {
        self.sops.list_sops()
    }

    /// Lists all suspended Waybook SOP checkpoints awaiting human gates.
    pub fn list_pending_sops(&self) -> Result<Vec<RunCheckpoint>, WorkdeckError> {
        self.sops.list_pending()
    }

    /// Starts an executable Waybook SOP targeting `panel_id` and posts a `SopProgress` card
    /// to `#ops-conference-rooms`.
    pub async fn run_sop(
        &self,
        sop_id: &str,
        panel_id: &str,
        extra_params: Option<Value>,
        ctx: ExecutionContext,
    ) -> Result<SopRunOutcome, WorkdeckError> {
        let outcome = self
            .sops
            .start_sop(sop_id, panel_id, extra_params, ctx)
            .await?;
        let _ = self.post_message(
            DEFAULT_OPS_CHANNEL.into(),
            DEFAULT_AGENT_ID.into(),
            format!(
                "Started SOP `{sop_id}` on panel `{panel_id}` (run `{}`).",
                outcome.trace.run_id
            ),
            Some(outcome.card.clone()),
        )?;
        Ok(outcome)
    }

    /// Resumes a suspended Waybook SOP run at a `human_gate` and posts the updated `SopProgress` card.
    pub async fn resume_sop(
        &self,
        run_id: Uuid,
        approved: bool,
        note: Option<String>,
        override_applied: bool,
        ctx: ExecutionContext,
    ) -> Result<SopRunOutcome, WorkdeckError> {
        let approver = ctx.principal.id.clone();
        let outcome = self
            .sops
            .resume_sop(run_id, approved, note, override_applied, ctx)
            .await?;
        let verb = if approved { "approved" } else { "rejected" };
        let _ = self.post_message(
            DEFAULT_OPS_CHANNEL.into(),
            approver,
            format!("Human gate for SOP run `{run_id}` was {verb}."),
            Some(outcome.card.clone()),
        )?;
        Ok(outcome)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use cordon_core::CordonError;
    use cordon_tauri_bridge::BridgeError;
    use serde_json::json;
    use waybook_runtime::RunState;

    #[tokio::test]
    async fn full_core_workflow_cordon_l0_l2_l3_sop_and_ota(
    ) -> Result<(), Box<dyn std::error::Error>> {
        let state = WorkdeckState::with_demo_seed()?;
        let ctx = state.default_operator_context();

        // L0 immediate allow
        let l0 = state
            .invoke_action(
                &ctx,
                "panel.health.inspect".into(),
                json!({ "panel_id": DEMO_PANEL_ID }),
            )
            .await?;
        assert!(matches!(l0, PanelInvokeOutcome::Completed { .. }));

        // L2 consent required -> posts ApprovalRequest card -> resolve approves & executes
        let l2 = state
            .invoke_action(
                &ctx,
                "panel.app.restart".into(),
                json!({ "panel_id": DEMO_PANEL_ID }),
            )
            .await?;
        let PanelInvokeOutcome::ConsentRequired { prompt, card } = l2 else {
            return Err("expected ConsentRequired".into());
        };
        assert_eq!(prompt.action, "panel.app.restart");
        assert!(card.validate().is_ok());

        let resolved = state.resolve_consent(&ctx, prompt.request_id, true).await?;
        assert!(resolved.is_some());

        // L3 hard-denied unconditionally
        let l3 = state
            .invoke_action(
                &ctx,
                "panel.factory.reset".into(),
                json!({ "panel_id": DEMO_PANEL_ID }),
            )
            .await;
        assert!(matches!(
            l3,
            Err(WorkdeckError::Bridge(err))
                if matches!(*err, BridgeError::Cordon(CordonError::ForbiddenAction(_)))
        ));

        // Waybook android-panel-triage SOP -> suspends at human_gate -> resumes with audit linkage
        let sop_start = state
            .run_sop("android-panel-triage", DEMO_PANEL_ID, None, ctx.clone())
            .await?;
        assert!(sop_start.suspended);
        assert!(matches!(
            sop_start.trace.state,
            RunState::Suspended { ref step_id, .. } if step_id == "approve_restart"
        ));

        let sop_done = state
            .resume_sop(
                sop_start.trace.run_id,
                true,
                Some("Verified room is unoccupied".into()),
                false,
                ctx.clone(),
            )
            .await?;
        assert!(!sop_done.suspended);
        assert_eq!(sop_done.trace.state, RunState::Completed);
        assert!(sop_done
            .trace
            .steps
            .iter()
            .any(|s| s.consent_nonce.is_some()));

        // Waybook android-panel-ota SOP -> verifies Weir Ed25519 manifest -> installs OTA
        let ota_start = state
            .run_sop("android-panel-ota", DEMO_PANEL_ID, None, ctx.clone())
            .await?;
        assert!(ota_start.suspended);
        let ota_done = state
            .resume_sop(ota_start.trace.run_id, true, None, false, ctx)
            .await?;
        assert_eq!(ota_done.trace.state, RunState::Completed);

        assert!(state.verify_audit_chain()?);
        let panels = state.list_panels()?;
        assert_eq!(panels[0].version_code, DEMO_OTA_VERSION_CODE);
        Ok(())
    }
}

//! Workdeck Core: clean-room Agent-Native office workspace, wireless casting, and
//! Android conference panel operations domain engine built on `wkoa/trestle`.
//!
//! # Security Architecture
//!
//! - **Privilege-separated Cordon action bus (`L0–L3`)**: Ed25519 [`ConsentAuthority`]
//!   signing keys remain strictly inside Rust (`TauriCordonBridge`), never exposed to UI clients.
//! - **RBAC-enforced office collaboration**: Organization roles (`Owner`, `Admin`, `Operator`,
//!   `Member`, `Guest`) map deterministically to Cordon scopes (`office:*`, `approval:decide`,
//!   `panel:*`), governing both direct APIs and [`WorkdeckCopilot`].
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
pub mod approvals;
pub mod calendar;
pub mod copilot;
pub mod error;
pub mod messenger;
pub mod org;
pub mod ota;
pub mod panel;
pub mod snapshot;
pub mod sops;
pub mod tasks;
pub mod workspace;

use std::collections::BTreeSet;
use std::path::PathBuf;
use std::sync::{Arc, RwLock};

use chrono::{DateTime, Utc};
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
    build_approval_card, register_default_actions, register_office_actions, LiveActionOutcome,
    LivePanelDispatcher, NoopLiveDispatcher, PanelRuntime,
};
pub use agent_wire::{
    ActionStatus, AgentCapabilities, AgentToServer, CastReceiverMode, ConsentOutcome,
    PanelTelemetry, ServerToAgent, SessionMode, TelepaneEvent, TouchAction, WireSystemAction,
    WIRE_PROTOCOL_VERSION,
};
pub use approvals::{
    build_oa_approval_card, default_approval_templates, ApprovalCategory, ApprovalInstance,
    ApprovalOverallStatus, ApprovalStage, ApprovalStageInput, ApprovalStageStatus,
    ApprovalTemplate, SubmitApprovalInput, DEFAULT_APPROVALS_CHANNEL,
};
pub use calendar::{
    generate_meeting_room_code, AttendeeRsvp, CalendarEvent, CalendarEventUpdate,
    CreateCalendarEventInput, RsvpStatus,
};
pub use copilot::{CopilotReply, WorkdeckCopilot};
pub use error::WorkdeckError;
pub use messenger::{
    extract_mentions, AttachmentRef, BlobMetadata, Channel, ChannelKind, ChannelUpdate,
    PostMessageInput, DEFAULT_ENGINEERING_CHANNEL, DEFAULT_GENERAL_CHANNEL,
};
pub use org::{
    execution_context_for_user, generate_invite_code, Department, InviteToken, PublicUserView,
    UserAccount, UserRole,
};
pub use ota::{
    demo_split_policy, parse_panel_semver, DemoOtaAuthority, OtaVerifyReport, DEMO_ANDROID_ARCH,
    DEMO_ANDROID_CHANNEL, DEMO_ANDROID_PACKAGE, DEMO_OTA_KEY_ID, DEMO_OTA_MIN_SDK,
    DEMO_OTA_VERSION, DEMO_OTA_VERSION_CODE,
};
pub use panel::{
    current_epoch_ms, generate_six_digit_cast_code, CastFrameMeta, PanelRecord,
    SimulatedAndroidPanel, SimulatedScreenSnapshot, SimulatedTouchPoint, MINIMAL_VALID_JPEG,
};
pub use snapshot::{PersistedWorkspaceSnapshot, SNAPSHOT_SCHEMA_VERSION};
pub use sops::{
    build_sop_progress_card, SopManager, SopRunOutcome, SopStoreBackend, SopSummary,
    WorkdeckPanelReasoner, ANDROID_PANEL_OTA_SOP, ANDROID_PANEL_TRIAGE_SOP,
};
pub use tasks::{CreateTaskInput, TaskFilter, TaskItem, TaskPriority, TaskStatus, TaskUpdate};
pub use workspace::{
    BacklinksView, ChannelMessage, DocComment, DocRevisionRecord, DocSpace, WorkspaceStore,
    DEFAULT_OPS_CHANNEL, DEMO_PANEL_ID, DEMO_ROADMAP_DOC_ID, DEMO_RUNBOOK_DOC_ID,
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
    /// Whether demo mode (`panel-room-301` simulator + seeded workspace) is active.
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
    /// Organization display name.
    #[serde(default)]
    pub organization_name: String,
    /// Whether organization setup has been completed.
    #[serde(default)]
    pub initialized: bool,
    /// Number of organizational departments.
    #[serde(default)]
    pub department_count: usize,
    /// Number of organization users.
    #[serde(default)]
    pub user_count: usize,
    /// Number of messenger channels and DM rooms.
    #[serde(default)]
    pub channel_count: usize,
    /// Number of Kanban tasks.
    #[serde(default)]
    pub task_count: usize,
    /// Number of pending OA approval instances.
    #[serde(default)]
    pub pending_approval_count: usize,
    /// Number of scheduled calendar events.
    #[serde(default)]
    pub calendar_event_count: usize,
}

/// Primary domain facade combining organization directory & RBAC, team messenger,
/// Workgraph documents/tasks, multi-stage OA approvals, calendar & smart room booking,
/// Android conference panel fleet management, Cordon `L0–L3` capability bus + HITL bridge,
/// [`WorkdeckCopilot`], Waybook SOPs, and Weir OTA.
#[derive(Debug)]
pub struct WorkdeckState {
    demo_mode: bool,
    workspace: Arc<RwLock<WorkspaceStore>>,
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

        let mut ws_store = WorkspaceStore::new();
        if config.demo_mode {
            ws_store.seed_demo()?;
        }
        let workspace = Arc::new(RwLock::new(ws_store));

        let consent_authority = Arc::new(ConsentAuthority::generate());
        let audit_log = Arc::new(AuditLog::new());
        let mut registry =
            ActionRegistry::new(Arc::clone(&consent_authority), Arc::clone(&audit_log));
        register_default_actions(&mut registry, Arc::clone(&runtime))?;
        register_office_actions(&mut registry, Arc::clone(&workspace), Arc::clone(&runtime))?;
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

        Ok(Self {
            demo_mode: config.demo_mode,
            workspace,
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

    /// Returns a [`WorkdeckCopilot`] handle wired directly to the Cordon bridge and SOP manager.
    pub fn copilot(&self) -> WorkdeckCopilot {
        WorkdeckCopilot::new(
            Arc::clone(&self.bridge),
            Arc::clone(&self.workspace),
            Arc::clone(&self.sops),
        )
    }

    /// Evaluates a Copilot slash or English/Chinese natural language prompt under `ctx`.
    pub async fn copilot_prompt(
        &self,
        ctx: &ExecutionContext,
        prompt: &str,
    ) -> Result<CopilotReply, WorkdeckError> {
        self.copilot().handle_prompt(ctx, prompt).await
    }

    /// Exports a complete JSON-serializable [`PersistedWorkspaceSnapshot`] for durable storage.
    pub fn export_snapshot(&self) -> Result<PersistedWorkspaceSnapshot, WorkdeckError> {
        let ws = self
            .workspace
            .read()
            .map_err(|_| WorkdeckError::Internal("workspace lock poisoned".into()))?;
        Ok(ws.to_snapshot())
    }

    /// Restores the complete workspace store atomically from a [`PersistedWorkspaceSnapshot`].
    pub fn restore_snapshot(
        &self,
        snapshot: PersistedWorkspaceSnapshot,
    ) -> Result<(), WorkdeckError> {
        let restored = WorkspaceStore::from_snapshot(snapshot)?;
        let mut ws = self
            .workspace
            .write()
            .map_err(|_| WorkdeckError::Internal("workspace lock poisoned".into()))?;
        *ws = restored;
        Ok(())
    }

    /// Builds the default authenticated Admin operator [`ExecutionContext`] (`alice@example.com`).
    pub fn default_operator_context(&self) -> ExecutionContext {
        let scopes = UserRole::Admin.scopes();
        ExecutionContext {
            principal: Principal {
                id: DEFAULT_PRINCIPAL_ID.to_string(),
                scopes,
                device_fingerprint: Some("workdeck-console-local".into()),
            },
            agent: None,
        }
    }

    /// Builds an [`ExecutionContext`] for a stored organization user looked up by ID or email.
    pub fn context_for_user(
        &self,
        id_or_email: &str,
        agent_id: Option<String>,
    ) -> Result<ExecutionContext, WorkdeckError> {
        let user = self
            .get_user(id_or_email)?
            .ok_or_else(|| WorkdeckError::NotFound(format!("user '{id_or_email}' not found")))?;
        Ok(execution_context_for_user(&user, agent_id))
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
        let (
            organization_name,
            initialized,
            department_count,
            user_count,
            channel_count,
            message_count,
            document_count,
            card_count,
            task_count,
            pending_approval_count,
            calendar_event_count,
        ) = {
            let ws = self
                .workspace
                .read()
                .map_err(|_| WorkdeckError::Internal("workspace lock poisoned".into()))?;
            (
                ws.organization_name().to_string(),
                ws.is_initialized(),
                ws.department_count(),
                ws.user_count(),
                ws.channel_count(),
                ws.message_count(),
                ws.document_count(),
                ws.card_count(),
                ws.task_count(),
                ws.pending_approval_count(),
                ws.calendar_event_count(),
            )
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
            organization_name,
            initialized,
            department_count,
            user_count,
            channel_count,
            task_count,
            pending_approval_count,
            calendar_event_count,
        })
    }

    // -------------------------------------------------------------------------
    // Organization Directory, Departments, Users & Invites
    // -------------------------------------------------------------------------

    /// Returns the organization display name.
    pub fn organization_name(&self) -> Result<String, WorkdeckError> {
        let ws = self
            .workspace
            .read()
            .map_err(|_| WorkdeckError::Internal("workspace lock poisoned".into()))?;
        Ok(ws.organization_name().to_string())
    }

    /// Returns whether initial organization onboarding has completed.
    pub fn is_initialized(&self) -> Result<bool, WorkdeckError> {
        let ws = self
            .workspace
            .read()
            .map_err(|_| WorkdeckError::Internal("workspace lock poisoned".into()))?;
        Ok(ws.is_initialized())
    }

    /// Completes first-run organization bootstrap by creating the initial Owner account.
    pub fn bootstrap_organization(
        &self,
        org_name: String,
        owner_email: String,
        owner_display_name: String,
        password_hash: String,
    ) -> Result<UserAccount, WorkdeckError> {
        let mut ws = self
            .workspace
            .write()
            .map_err(|_| WorkdeckError::Internal("workspace lock poisoned".into()))?;
        ws.bootstrap_organization(org_name, owner_email, owner_display_name, password_hash)
    }

    /// Creates a new organizational [`Department`].
    pub fn create_department(
        &self,
        name: String,
        parent_id: Option<String>,
        lead_user_id: Option<String>,
    ) -> Result<Department, WorkdeckError> {
        let mut ws = self
            .workspace
            .write()
            .map_err(|_| WorkdeckError::Internal("workspace lock poisoned".into()))?;
        ws.create_department(name, parent_id, lead_user_id)
    }

    /// Lists all organizational departments.
    pub fn list_departments(&self) -> Result<Vec<Department>, WorkdeckError> {
        let ws = self
            .workspace
            .read()
            .map_err(|_| WorkdeckError::Internal("workspace lock poisoned".into()))?;
        Ok(ws.list_departments())
    }

    /// Creates a new organization [`UserAccount`].
    pub fn create_user(
        &self,
        email: String,
        display_name: String,
        title: String,
        department_id: Option<String>,
        role: UserRole,
        password_hash: String,
    ) -> Result<UserAccount, WorkdeckError> {
        let mut ws = self
            .workspace
            .write()
            .map_err(|_| WorkdeckError::Internal("workspace lock poisoned".into()))?;
        ws.create_user(
            email,
            display_name,
            title,
            department_id,
            role,
            password_hash,
        )
    }

    /// Resolves a [`UserAccount`] by ID or case-insensitive email.
    pub fn get_user(&self, id_or_email: &str) -> Result<Option<UserAccount>, WorkdeckError> {
        let ws = self
            .workspace
            .read()
            .map_err(|_| WorkdeckError::Internal("workspace lock poisoned".into()))?;
        Ok(ws.get_user(id_or_email))
    }

    /// Resolves a [`UserAccount`] by case-insensitive email.
    pub fn find_user_by_email(&self, email: &str) -> Result<Option<UserAccount>, WorkdeckError> {
        let ws = self
            .workspace
            .read()
            .map_err(|_| WorkdeckError::Internal("workspace lock poisoned".into()))?;
        Ok(ws.find_user_by_email(email))
    }

    /// Lists all organization users as safe [`PublicUserView`] projections.
    pub fn list_users(&self) -> Result<Vec<PublicUserView>, WorkdeckError> {
        let ws = self
            .workspace
            .read()
            .map_err(|_| WorkdeckError::Internal("workspace lock poisoned".into()))?;
        Ok(ws.list_users())
    }

    /// Updates a user's RBAC [`UserRole`].
    pub fn update_user_role(
        &self,
        user_id: &str,
        role: UserRole,
    ) -> Result<PublicUserView, WorkdeckError> {
        let mut ws = self
            .workspace
            .write()
            .map_err(|_| WorkdeckError::Internal("workspace lock poisoned".into()))?;
        ws.update_user_role(user_id, role)
    }

    /// Activates or deactivates a user account.
    pub fn set_user_active(
        &self,
        user_id: &str,
        active: bool,
    ) -> Result<PublicUserView, WorkdeckError> {
        let mut ws = self
            .workspace
            .write()
            .map_err(|_| WorkdeckError::Internal("workspace lock poisoned".into()))?;
        ws.set_user_active(user_id, active)
    }

    /// Replaces a user's stored password hash.
    pub fn update_user_password_hash(
        &self,
        user_id: &str,
        password_hash: String,
    ) -> Result<(), WorkdeckError> {
        let mut ws = self
            .workspace
            .write()
            .map_err(|_| WorkdeckError::Internal("workspace lock poisoned".into()))?;
        ws.update_user_password_hash(user_id, password_hash)
    }

    /// Creates a time-limited workspace [`InviteToken`].
    pub fn create_invite(
        &self,
        role: UserRole,
        department_id: Option<String>,
        created_by: String,
        ttl_hours: i64,
        max_uses: u32,
    ) -> Result<InviteToken, WorkdeckError> {
        let mut ws = self
            .workspace
            .write()
            .map_err(|_| WorkdeckError::Internal("workspace lock poisoned".into()))?;
        ws.create_invite(role, department_id, created_by, ttl_hours, max_uses)
    }

    /// Lists all workspace invitation tokens.
    pub fn list_invites(&self) -> Result<Vec<InviteToken>, WorkdeckError> {
        let ws = self
            .workspace
            .read()
            .map_err(|_| WorkdeckError::Internal("workspace lock poisoned".into()))?;
        Ok(ws.list_invites())
    }

    /// Redeems an [`InviteToken`] and creates the invited [`UserAccount`].
    pub fn redeem_invite(
        &self,
        code: &str,
        email: String,
        display_name: String,
        title: String,
        password_hash: String,
    ) -> Result<UserAccount, WorkdeckError> {
        let mut ws = self
            .workspace
            .write()
            .map_err(|_| WorkdeckError::Internal("workspace lock poisoned".into()))?;
        ws.redeem_invite(code, email, display_name, title, password_hash)
    }

    // -------------------------------------------------------------------------
    // Team Messenger (Channels, DMs, Messages, Threads, Reactions)
    // -------------------------------------------------------------------------

    /// Creates a new messenger [`Channel`].
    pub fn create_channel(
        &self,
        name: String,
        topic: String,
        kind: ChannelKind,
        member_ids: Vec<String>,
        created_by: String,
    ) -> Result<Channel, WorkdeckError> {
        let mut ws = self
            .workspace
            .write()
            .map_err(|_| WorkdeckError::Internal("workspace lock poisoned".into()))?;
        ws.create_channel(name, topic, kind, member_ids, created_by)
    }

    /// Updates a messenger [`Channel`]'s name and/or topic when invoked by its creator or an Admin/Owner.
    pub fn update_channel(
        &self,
        channel_id: &str,
        actor_id: &str,
        is_admin: bool,
        name: Option<String>,
        topic: Option<String>,
    ) -> Result<Channel, WorkdeckError> {
        let mut ws = self
            .workspace
            .write()
            .map_err(|_| WorkdeckError::Internal("workspace lock poisoned".into()))?;
        ws.update_channel(channel_id, actor_id, is_admin, name, topic)
    }

    /// Lists messenger channels visible to `user_id`.
    pub fn list_channels_for_user(&self, user_id: &str) -> Result<Vec<Channel>, WorkdeckError> {
        let ws = self
            .workspace
            .read()
            .map_err(|_| WorkdeckError::Internal("workspace lock poisoned".into()))?;
        Ok(ws.list_channels_for_user(user_id))
    }

    /// Lists all messenger channels across the workspace.
    pub fn list_all_channels(&self) -> Result<Vec<Channel>, WorkdeckError> {
        let ws = self
            .workspace
            .read()
            .map_err(|_| WorkdeckError::Internal("workspace lock poisoned".into()))?;
        Ok(ws.list_all_channels())
    }

    /// Creates or retrieves an existing direct-message [`Channel`] between `user_a` and `user_b`.
    pub fn create_or_get_dm(&self, user_a: &str, user_b: &str) -> Result<Channel, WorkdeckError> {
        let mut ws = self
            .workspace
            .write()
            .map_err(|_| WorkdeckError::Internal("workspace lock poisoned".into()))?;
        ws.create_or_get_dm(user_a, user_b)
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

    /// Posts a full team messenger message supporting threads, attachments, and `@mentions`.
    pub fn post_message_full(
        &self,
        input: PostMessageInput,
    ) -> Result<ChannelMessage, WorkdeckError> {
        let mut ws = self
            .workspace
            .write()
            .map_err(|_| WorkdeckError::Internal("workspace lock poisoned".into()))?;
        ws.post_message_full(input)
    }

    /// Lists threaded replies anchored to `thread_root_id`.
    pub fn list_thread_replies(
        &self,
        thread_root_id: &str,
    ) -> Result<Vec<ChannelMessage>, WorkdeckError> {
        let ws = self
            .workspace
            .read()
            .map_err(|_| WorkdeckError::Internal("workspace lock poisoned".into()))?;
        ws.list_thread_replies(thread_root_id)
    }

    /// Toggles an emoji reaction by `user_id` on `message_id`.
    pub fn toggle_reaction(
        &self,
        message_id: &str,
        emoji: &str,
        user_id: &str,
    ) -> Result<ChannelMessage, WorkdeckError> {
        let mut ws = self
            .workspace
            .write()
            .map_err(|_| WorkdeckError::Internal("workspace lock poisoned".into()))?;
        ws.toggle_reaction(message_id, emoji, user_id)
    }

    /// Edits an existing non-deleted message body.
    pub fn edit_message(
        &self,
        message_id: &str,
        editor_id: &str,
        new_body: &str,
        is_admin: bool,
    ) -> Result<ChannelMessage, WorkdeckError> {
        let mut ws = self
            .workspace
            .write()
            .map_err(|_| WorkdeckError::Internal("workspace lock poisoned".into()))?;
        ws.edit_message(message_id, editor_id, new_body, is_admin)
    }

    /// Soft-deletes a message while preserving its audit trail and thread references.
    pub fn delete_message(
        &self,
        message_id: &str,
        actor_id: &str,
        is_admin: bool,
    ) -> Result<ChannelMessage, WorkdeckError> {
        let mut ws = self
            .workspace
            .write()
            .map_err(|_| WorkdeckError::Internal("workspace lock poisoned".into()))?;
        ws.delete_message(message_id, actor_id, is_admin)
    }

    // -------------------------------------------------------------------------
    // Documents, Spaces, Comments, Revision History & Backlinks
    // -------------------------------------------------------------------------

    /// Creates a new collaborative [`DocSpace`].
    pub fn create_doc_space(
        &self,
        name: String,
        description: String,
    ) -> Result<DocSpace, WorkdeckError> {
        let mut ws = self
            .workspace
            .write()
            .map_err(|_| WorkdeckError::Internal("workspace lock poisoned".into()))?;
        ws.create_doc_space(name, description)
    }

    /// Lists all collaborative document spaces.
    pub fn list_doc_spaces(&self) -> Result<Vec<DocSpace>, WorkdeckError> {
        let ws = self
            .workspace
            .read()
            .map_err(|_| WorkdeckError::Internal("workspace lock poisoned".into()))?;
        Ok(ws.list_doc_spaces())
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

    /// Parses and imports Markdown as a validated [`Document`] and records revision history.
    pub fn import_markdown(&self, id: &str, markdown: &str) -> Result<Document, WorkdeckError> {
        let mut ws = self
            .workspace
            .write()
            .map_err(|_| WorkdeckError::Internal("workspace lock poisoned".into()))?;
        ws.import_markdown(id, markdown)
    }

    /// Parses and imports Markdown as a validated [`Document`] with explicit revision author & summary.
    pub fn import_markdown_with_author(
        &self,
        id: &str,
        markdown: &str,
        author: &str,
        summary: &str,
    ) -> Result<Document, WorkdeckError> {
        let mut ws = self
            .workspace
            .write()
            .map_err(|_| WorkdeckError::Internal("workspace lock poisoned".into()))?;
        ws.import_markdown_with_author(id, markdown, author, summary)
    }

    /// Atomically applies a [`DocumentPatch`] with optimistic revision concurrency and records revision history.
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

    /// Appends a collaborative [`DocComment`] to `doc_id`.
    pub fn add_doc_comment(
        &self,
        doc_id: &str,
        author_id: &str,
        body: &str,
    ) -> Result<DocComment, WorkdeckError> {
        let mut ws = self
            .workspace
            .write()
            .map_err(|_| WorkdeckError::Internal("workspace lock poisoned".into()))?;
        ws.add_doc_comment(doc_id, author_id, body)
    }

    /// Lists all collaborative comments on `doc_id`.
    pub fn list_doc_comments(&self, doc_id: &str) -> Result<Vec<DocComment>, WorkdeckError> {
        let ws = self
            .workspace
            .read()
            .map_err(|_| WorkdeckError::Internal("workspace lock poisoned".into()))?;
        ws.list_doc_comments(doc_id)
    }

    /// Lists chronological [`DocRevisionRecord`] entries for `doc_id`.
    pub fn list_doc_history(&self, doc_id: &str) -> Result<Vec<DocRevisionRecord>, WorkdeckError> {
        let ws = self
            .workspace
            .read()
            .map_err(|_| WorkdeckError::Internal("workspace lock poisoned".into()))?;
        ws.list_doc_history(doc_id)
    }

    /// Queries bidirectional [`WorkspaceGraph`](workgraph_schema::WorkspaceGraph) + task backlinks for `uri`.
    pub fn backlinks(&self, uri: &str) -> Result<BacklinksView, WorkdeckError> {
        let ws = self
            .workspace
            .read()
            .map_err(|_| WorkdeckError::Internal("workspace lock poisoned".into()))?;
        ws.backlinks(uri)
    }

    // -------------------------------------------------------------------------
    // Kanban Tasks
    // -------------------------------------------------------------------------

    /// Creates a new Kanban [`TaskItem`] and indexes its Workgraph entity links.
    pub fn create_task(&self, input: CreateTaskInput) -> Result<TaskItem, WorkdeckError> {
        let mut ws = self
            .workspace
            .write()
            .map_err(|_| WorkdeckError::Internal("workspace lock poisoned".into()))?;
        ws.create_task(input)
    }

    /// Lists Kanban tasks optionally filtered by status, priority, assignee, or label.
    pub fn list_tasks(&self, filter: Option<&TaskFilter>) -> Result<Vec<TaskItem>, WorkdeckError> {
        let ws = self
            .workspace
            .read()
            .map_err(|_| WorkdeckError::Internal("workspace lock poisoned".into()))?;
        Ok(ws.list_tasks(filter))
    }

    /// Retrieves a single [`TaskItem`] by ID.
    pub fn get_task(&self, task_id: &str) -> Result<TaskItem, WorkdeckError> {
        let ws = self
            .workspace
            .read()
            .map_err(|_| WorkdeckError::Internal("workspace lock poisoned".into()))?;
        ws.get_task(task_id)
    }

    /// Updates an existing Kanban [`TaskItem`].
    pub fn update_task(
        &self,
        task_id: &str,
        update: TaskUpdate,
    ) -> Result<TaskItem, WorkdeckError> {
        let mut ws = self
            .workspace
            .write()
            .map_err(|_| WorkdeckError::Internal("workspace lock poisoned".into()))?;
        ws.update_task(task_id, update)
    }

    /// Deletes a Kanban [`TaskItem`] and removes its indexed Workgraph entity links.
    pub fn delete_task(&self, task_id: &str) -> Result<TaskItem, WorkdeckError> {
        let mut ws = self
            .workspace
            .write()
            .map_err(|_| WorkdeckError::Internal("workspace lock poisoned".into()))?;
        ws.delete_task(task_id)
    }

    // -------------------------------------------------------------------------
    // Multi-Stage OA Approval Center
    // -------------------------------------------------------------------------

    /// Lists all configured OA [`ApprovalTemplate`] definitions.
    pub fn list_approval_templates(&self) -> Result<Vec<ApprovalTemplate>, WorkdeckError> {
        let ws = self
            .workspace
            .read()
            .map_err(|_| WorkdeckError::Internal("workspace lock poisoned".into()))?;
        Ok(ws.list_approval_templates())
    }

    /// Submits a multi-stage OA approval workflow and posts an interactive card into `#approvals`.
    pub fn submit_approval(
        &self,
        input: SubmitApprovalInput,
    ) -> Result<ApprovalInstance, WorkdeckError> {
        let mut ws = self
            .workspace
            .write()
            .map_err(|_| WorkdeckError::Internal("workspace lock poisoned".into()))?;
        ws.submit_approval(input)
    }

    /// Lists OA approval instances, optionally filtered by aggregate status.
    pub fn list_approvals(
        &self,
        status: Option<ApprovalOverallStatus>,
    ) -> Result<Vec<ApprovalInstance>, WorkdeckError> {
        let ws = self
            .workspace
            .read()
            .map_err(|_| WorkdeckError::Internal("workspace lock poisoned".into()))?;
        Ok(ws.list_approvals(status))
    }

    /// Retrieves a single [`ApprovalInstance`] by ID.
    pub fn get_approval(&self, id: &str) -> Result<ApprovalInstance, WorkdeckError> {
        let ws = self
            .workspace
            .read()
            .map_err(|_| WorkdeckError::Internal("workspace lock poisoned".into()))?;
        ws.get_approval(id)
    }

    /// Approves or rejects the current stage of an OA approval, enforcing current-stage approver
    /// or Admin/Owner authorization, posting the status update into `#approvals`, AND recording
    /// the decision into Cordon's tamper-evident SHA-256 [`AuditLog`].
    pub fn decide_approval(
        &self,
        id: &str,
        approver_id: &str,
        approved: bool,
        comment: Option<String>,
    ) -> Result<ApprovalInstance, WorkdeckError> {
        let (updated, audit_event) = {
            let mut ws = self
                .workspace
                .write()
                .map_err(|_| WorkdeckError::Internal("workspace lock poisoned".into()))?;
            ws.decide_approval_in_store(id, approver_id, approved, comment)?
        };
        let _ = self.audit_log.record_event(audit_event)?;
        Ok(updated)
    }

    /// Cancels a pending OA approval workflow.
    pub fn cancel_approval(
        &self,
        id: &str,
        actor_id: &str,
    ) -> Result<ApprovalInstance, WorkdeckError> {
        let mut ws = self
            .workspace
            .write()
            .map_err(|_| WorkdeckError::Internal("workspace lock poisoned".into()))?;
        ws.cancel_approval(id, actor_id)
    }

    // -------------------------------------------------------------------------
    // Calendar & Conference Room Booking
    // -------------------------------------------------------------------------

    /// Creates a [`CalendarEvent`], rejecting double-booked conference rooms with
    /// [`WorkdeckError::RoomBookingConflict`].
    pub fn create_calendar_event(
        &self,
        input: CreateCalendarEventInput,
    ) -> Result<CalendarEvent, WorkdeckError> {
        let mut ws = self
            .workspace
            .write()
            .map_err(|_| WorkdeckError::Internal("workspace lock poisoned".into()))?;
        ws.create_calendar_event(input)
    }

    /// Lists scheduled calendar events optionally filtered by time range and room panel ID.
    pub fn list_calendar_events(
        &self,
        from: Option<DateTime<Utc>>,
        to: Option<DateTime<Utc>>,
        room_panel_id: Option<&str>,
    ) -> Result<Vec<CalendarEvent>, WorkdeckError> {
        let ws = self
            .workspace
            .read()
            .map_err(|_| WorkdeckError::Internal("workspace lock poisoned".into()))?;
        Ok(ws.list_calendar_events(from, to, room_panel_id))
    }

    /// Records or updates a participant's [`RsvpStatus`] on a calendar event.
    pub fn rsvp_calendar_event(
        &self,
        event_id: &str,
        user_id: &str,
        status: RsvpStatus,
    ) -> Result<CalendarEvent, WorkdeckError> {
        let mut ws = self
            .workspace
            .write()
            .map_err(|_| WorkdeckError::Internal("workspace lock poisoned".into()))?;
        ws.rsvp_calendar_event(event_id, user_id, status)
    }

    /// Updates an existing [`CalendarEvent`] when invoked by its organizer or an Admin/Owner,
    /// re-running conference room overlap checks while excluding `event_id` itself.
    pub fn update_calendar_event(
        &self,
        event_id: &str,
        actor_id: &str,
        is_admin: bool,
        update: CalendarEventUpdate,
    ) -> Result<CalendarEvent, WorkdeckError> {
        let mut ws = self
            .workspace
            .write()
            .map_err(|_| WorkdeckError::Internal("workspace lock poisoned".into()))?;
        ws.update_calendar_event(event_id, actor_id, is_admin, update)
    }

    /// Cancels a scheduled [`CalendarEvent`], freeing any bound conference room slot.
    pub fn cancel_calendar_event(&self, event_id: &str) -> Result<CalendarEvent, WorkdeckError> {
        let mut ws = self
            .workspace
            .write()
            .map_err(|_| WorkdeckError::Internal("workspace lock poisoned".into()))?;
        ws.cancel_calendar_event(event_id)
    }

    /// Checks whether conference room `panel_id` is currently occupied by a scheduled meeting at `now`.
    pub fn is_room_currently_in_meeting(
        &self,
        panel_id: &str,
        now: DateTime<Utc>,
    ) -> Result<bool, WorkdeckError> {
        let ws = self
            .workspace
            .read()
            .map_err(|_| WorkdeckError::Internal("workspace lock poisoned".into()))?;
        Ok(ws.is_room_currently_in_meeting(panel_id, now))
    }

    // -------------------------------------------------------------------------
    // Attachment Blob Metadata
    // -------------------------------------------------------------------------

    /// Registers metadata for an uploaded content-addressed attachment blob.
    pub fn register_blob_meta(&self, meta: BlobMetadata) -> Result<BlobMetadata, WorkdeckError> {
        let mut ws = self
            .workspace
            .write()
            .map_err(|_| WorkdeckError::Internal("workspace lock poisoned".into()))?;
        ws.register_blob_meta(meta)
    }

    /// Looks up uploaded attachment blob metadata by `blob_id`.
    pub fn get_blob_meta(&self, blob_id: &str) -> Result<Option<BlobMetadata>, WorkdeckError> {
        let ws = self
            .workspace
            .read()
            .map_err(|_| WorkdeckError::Internal("workspace lock poisoned".into()))?;
        Ok(ws.get_blob_meta(blob_id))
    }

    /// Lists all registered attachment blob metadata records.
    pub fn list_blobs_meta(&self) -> Result<Vec<BlobMetadata>, WorkdeckError> {
        let ws = self
            .workspace
            .read()
            .map_err(|_| WorkdeckError::Internal("workspace lock poisoned".into()))?;
        Ok(ws.list_blobs_meta())
    }

    // -------------------------------------------------------------------------
    // Conference Panel Fleet, Cordon Action Bus & Waybook SOPs
    // -------------------------------------------------------------------------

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
    use std::collections::BTreeMap;

    use chrono::Duration;
    use cordon_core::CordonError;
    use cordon_tauri_bridge::BridgeError;
    use serde_json::json;
    use waybook_runtime::RunState;
    use workgraph_schema::{EntityKind, EntityRef, PatchOp};

    use super::*;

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

    #[test]
    fn org_roles_scopes_and_password_hash_redaction() -> Result<(), Box<dyn std::error::Error>> {
        let admin_scopes = UserRole::Admin.scopes();
        assert_eq!(UserRole::Owner.scopes(), admin_scopes);
        assert!(admin_scopes.contains("office:admin"));
        assert!(admin_scopes.contains("panel:admin"));
        assert!(admin_scopes.contains("approval:decide"));

        let operator_scopes = UserRole::Operator.scopes();
        assert!(!operator_scopes.contains("office:admin"));
        assert!(operator_scopes.contains("panel:admin"));
        assert!(operator_scopes.contains("approval:decide"));

        let member_scopes = UserRole::Member.scopes();
        assert!(!member_scopes.contains("panel:admin"));
        assert!(member_scopes.contains("panel:write"));
        assert!(member_scopes.contains("office:write"));

        let guest_scopes = UserRole::Guest.scopes();
        assert_eq!(
            guest_scopes,
            BTreeSet::from(["office:read".to_string(), "panel:read".to_string()])
        );

        let mut user = UserAccount {
            id: "user-dave".into(),
            email: "dave@example.com".into(),
            display_name: "Dave Park".into(),
            title: "Security Engineer".into(),
            department_id: None,
            role: UserRole::Operator,
            password_hash: "pbkdf2$sha256$super-secret-hash-material".into(),
            active: true,
            created_at: Utc::now(),
        };
        let dbg = format!("{user:?}");
        assert!(dbg.contains("[REDACTED]"));
        assert!(!dbg.contains("super-secret-hash-material"));

        let public_json = serde_json::to_string(&user.to_public_view())?;
        assert!(!public_json.contains("super-secret-hash-material"));
        assert!(!public_json.contains("password_hash"));

        let active_ctx = execution_context_for_user(&user, Some("copilot".into()));
        assert_eq!(active_ctx.principal.id, "dave@example.com");
        assert!(active_ctx.effective_scopes().contains("panel:admin"));

        // Deactivated users fail closed with zero scopes.
        user.active = false;
        let inactive_ctx = execution_context_for_user(&user, None);
        assert!(inactive_ctx.effective_scopes().is_empty());
        Ok(())
    }

    #[test]
    fn org_bootstrap_departments_users_and_invite_lifecycle(
    ) -> Result<(), Box<dyn std::error::Error>> {
        let state = WorkdeckState::new(WorkdeckConfig::default())?;
        assert!(!state.is_initialized()?);

        let owner = state.bootstrap_organization(
            "Example Corp".into(),
            "owner@example.com".into(),
            "Olivia Owner".into(),
            "hash-owner-1".into(),
        )?;
        assert_eq!(owner.role, UserRole::Owner);
        assert!(state.is_initialized()?);
        assert_eq!(state.organization_name()?, "Example Corp");

        // Second bootstrap must fail with Conflict.
        let dup = state.bootstrap_organization(
            "Other".into(),
            "other@example.com".into(),
            "Other".into(),
            "hash-2".into(),
        );
        assert!(matches!(dup, Err(WorkdeckError::Conflict(_))));

        let dept = state.create_department("Security".into(), None, Some(owner.id.clone()))?;
        let invite = state.create_invite(
            UserRole::Member,
            Some(dept.id.clone()),
            owner.id.clone(),
            24,
            1,
        )?;
        assert!(invite.code.starts_with("wd-inv-"));

        let member = state.redeem_invite(
            &invite.code,
            "eva@example.com".into(),
            "Eva Zhou".into(),
            "Engineer".into(),
            "hash-eva-1".into(),
        )?;
        assert_eq!(member.role, UserRole::Member);
        assert_eq!(member.department_id.as_deref(), Some(dept.id.as_str()));

        // Exceeding max_uses must be rejected.
        let over_used = state.redeem_invite(
            &invite.code,
            "frank@example.com".into(),
            "Frank Li".into(),
            "Engineer".into(),
            "hash-frank-1".into(),
        );
        assert!(matches!(over_used, Err(WorkdeckError::Forbidden(_))));

        // Duplicate email must be rejected.
        let dup_email = state.create_user(
            "EVA@example.com".into(),
            "Duplicate".into(),
            "Eng".into(),
            None,
            UserRole::Guest,
            "hash-dup".into(),
        );
        assert!(matches!(dup_email, Err(WorkdeckError::Conflict(_))));
        Ok(())
    }

    #[test]
    fn messenger_channels_dms_visibility_and_mentions() -> Result<(), Box<dyn std::error::Error>> {
        let state = WorkdeckState::with_demo_seed()?;
        let secret_ch = state.create_channel(
            "exec-sec".into(),
            "Security Incident Coordination".into(),
            ChannelKind::Private,
            vec!["user-alice".into()],
            "user-alice".into(),
        )?;
        assert_eq!(secret_ch.name, "#exec-sec");

        let alice_channels = state.list_channels_for_user("user-alice")?;
        let bob_channels = state.list_channels_for_user("user-bob")?;
        assert!(alice_channels.iter().any(|c| c.id == secret_ch.id));
        assert!(!bob_channels.iter().any(|c| c.id == secret_ch.id));

        // Direct messages are idempotent regardless of participant order.
        let dm1 = state.create_or_get_dm("user-alice", "user-bob")?;
        let dm2 = state.create_or_get_dm("user-bob", "user-alice")?;
        assert_eq!(dm1.id, dm2.id);
        assert_eq!(dm1.kind, ChannelKind::Direct);

        let carol_channels = state.list_channels_for_user("user-carol")?;
        assert!(!carol_channels.iter().any(|c| c.id == dm1.id));

        // Mentions extract @handles while ignoring email addresses like alice@example.com.
        let mentions =
            extract_mentions("Ping @alice and @panel-ops (cc bob@example.com, repeat @alice).");
        assert_eq!(mentions, vec!["alice".to_string(), "panel-ops".to_string()]);
        Ok(())
    }

    #[test]
    fn messenger_threads_reactions_edit_and_soft_delete() -> Result<(), Box<dyn std::error::Error>>
    {
        let state = WorkdeckState::with_demo_seed()?;
        let root = state.post_message_full(PostMessageInput {
            channel: DEFAULT_ENGINEERING_CHANNEL.into(),
            author: "bob@example.com".into(),
            author_id: Some("user-bob".into()),
            body: "Launching thread test with @carol".into(),
            thread_root_id: None,
            attachments: vec![AttachmentRef {
                blob_id: "blob-1".into(),
                filename: "spec.pdf".into(),
                content_type: "application/pdf".into(),
                size_bytes: 2048,
                sha256_hex: "a".repeat(64),
            }],
            card: None,
        })?;
        assert_eq!(root.mentions, vec!["carol".to_string()]);
        assert_eq!(root.attachments.len(), 1);

        let reply = state.post_message_full(PostMessageInput {
            channel: DEFAULT_ENGINEERING_CHANNEL.into(),
            author: "carol@example.com".into(),
            author_id: Some("user-carol".into()),
            body: "Acknowledged @bob!".into(),
            thread_root_id: Some(root.id.clone()),
            attachments: Vec::new(),
            card: None,
        })?;
        assert_eq!(reply.thread_root_id.as_deref(), Some(root.id.as_str()));

        let replies = state.list_thread_replies(&root.id)?;
        assert_eq!(replies.len(), 1);
        assert_eq!(replies[0].id, reply.id);

        let updated_root = state
            .list_messages(Some("engineering"))?
            .into_iter()
            .find(|m| m.id == root.id)
            .ok_or("root missing")?;
        assert_eq!(updated_root.reply_count, 1);

        // Toggle reaction on and off.
        let reacted = state.toggle_reaction(&root.id, "🔥", "user-alice")?;
        assert_eq!(
            reacted.reactions.get("🔥"),
            Some(&vec!["user-alice".to_string()])
        );
        let unreacted = state.toggle_reaction(&root.id, "🔥", "user-alice")?;
        assert!(!unreacted.reactions.contains_key("🔥"));

        // Non-author non-admin cannot edit.
        let forbidden_edit = state.edit_message(&root.id, "user-carol", "hijack", false);
        assert!(matches!(forbidden_edit, Err(WorkdeckError::Forbidden(_))));

        // Author can edit; edited_at and mentions refresh.
        let edited = state.edit_message(&root.id, "user-bob", "Updated body @alice", false)?;
        assert!(edited.edited_at.is_some());
        assert_eq!(edited.mentions, vec!["alice".to_string()]);

        // Soft-delete preserves message ID & reply_count for audit trail.
        let deleted = state.delete_message(&root.id, "user-bob", false)?;
        assert!(deleted.deleted);
        assert_eq!(deleted.reply_count, 1);
        assert!(matches!(
            state.toggle_reaction(&root.id, "👍", "user-alice"),
            Err(WorkdeckError::InvalidInput(_))
        ));
        Ok(())
    }

    #[test]
    fn tasks_kanban_lifecycle_filters_and_workgraph_backlinks(
    ) -> Result<(), Box<dyn std::error::Error>> {
        let state = WorkdeckState::with_demo_seed()?;
        let panel_ref = EntityRef::new(EntityKind::Endpoint, DEMO_PANEL_ID)?;
        let doc_ref = EntityRef::new(EntityKind::Document, DEMO_RUNBOOK_DOC_ID)?;

        let task = state.create_task(CreateTaskInput {
            title: "Calibrate conference room mic array".into(),
            description: "Check echo cancellation on Room 301".into(),
            status: TaskStatus::Backlog,
            priority: TaskPriority::High,
            assignee_id: Some("user-carol".into()),
            creator_id: "user-alice".into(),
            due_date: Some("2026-12-28".into()),
            labels: vec!["audio".into(), "room-301".into()],
            linked_entities: vec![panel_ref.clone()],
        })?;
        let task_uri = format!("workgraph://task/{}", task.id);

        // Task backlinks indexed bidirectionally.
        let panel_links = state.backlinks(&panel_ref.to_uri())?;
        assert!(panel_links.incoming.contains(&task_uri));
        let task_links = state.backlinks(&task_uri)?;
        assert!(task_links.outgoing.contains(&panel_ref.to_uri()));

        // Update status, priority, and linked_entities.
        let updated = state.update_task(
            &task.id,
            TaskUpdate {
                status: Some(TaskStatus::InReview),
                priority: Some(TaskPriority::Urgent),
                linked_entities: Some(vec![doc_ref.clone()]),
                ..TaskUpdate::default()
            },
        )?;
        assert_eq!(updated.status, TaskStatus::InReview);
        assert_eq!(updated.priority, TaskPriority::Urgent);

        // Old panel link removed, new doc link added.
        assert!(!state
            .backlinks(&panel_ref.to_uri())?
            .incoming
            .contains(&task_uri));
        assert!(state
            .backlinks(&doc_ref.to_uri())?
            .incoming
            .contains(&task_uri));

        // Filter tasks by label & status.
        let filtered = state.list_tasks(Some(&TaskFilter {
            status: Some(TaskStatus::InReview),
            label: Some("audio".into()),
            ..TaskFilter::default()
        }))?;
        assert_eq!(filtered.len(), 1);
        assert_eq!(filtered[0].id, task.id);

        // Delete removes task and cleans up backlinks.
        let _ = state.delete_task(&task.id)?;
        assert!(!state
            .backlinks(&doc_ref.to_uri())?
            .incoming
            .contains(&task_uri));
        Ok(())
    }

    #[test]
    fn approvals_multistage_approve_flow_and_cordon_audit_chain(
    ) -> Result<(), Box<dyn std::error::Error>> {
        let state = WorkdeckState::with_demo_seed()?;
        let templates = state.list_approval_templates()?;
        assert_eq!(templates.len(), 4);

        let mut fields = BTreeMap::new();
        fields.insert("leave_type".into(), "Annual".into());
        fields.insert("days".into(), "3".into());
        let appr = state.submit_approval(SubmitApprovalInput {
            template_id: "tpl-leave".into(),
            category: ApprovalCategory::Leave,
            title: "Winter Annual Leave".into(),
            requester_id: "user-bob".into(),
            fields,
            attachments: Vec::new(),
            stages: vec![
                ApprovalStageInput {
                    label: "Operations Lead Review".into(),
                    approver_id: "user-carol".into(),
                },
                ApprovalStageInput {
                    label: "Admin Final Sign-Off".into(),
                    approver_id: "user-alice".into(),
                },
            ],
        })?;
        assert_eq!(appr.status, ApprovalOverallStatus::Pending);
        assert_eq!(appr.current_stage, 0);

        // Verify InteractiveCard posted to #approvals.
        let appr_msgs = state.list_messages(Some(DEFAULT_APPROVALS_CHANNEL))?;
        assert!(appr_msgs.iter().any(|m| m
            .card
            .as_ref()
            .is_some_and(|c| c.card_id == format!("oa-{}", appr.id))));

        // Unauthorized member (Bob) cannot approve Carol's stage.
        let unauth = state.decide_approval(&appr.id, "user-bob", true, None);
        assert!(matches!(unauth, Err(WorkdeckError::Forbidden(_))));

        // Stage 0 approved by Carol -> advances to stage 1.
        let after_s0 = state.decide_approval(
            &appr.id,
            "user-carol",
            true,
            Some("Coverage confirmed".into()),
        )?;
        assert_eq!(after_s0.status, ApprovalOverallStatus::Pending);
        assert_eq!(after_s0.current_stage, 1);
        assert_eq!(after_s0.stages[0].status, ApprovalStageStatus::Approved);

        // Stage 1 approved by Alice -> overall Approved.
        let after_s1 = state.decide_approval(
            &appr.id,
            "alice@example.com",
            true,
            Some("Enjoy your time off".into()),
        )?;
        assert_eq!(after_s1.status, ApprovalOverallStatus::Approved);
        assert_eq!(after_s1.stages[1].status, ApprovalStageStatus::Approved);

        // Both decisions recorded in Cordon SHA-256 audit log and chain remains valid!
        let entries = state.audit_entries()?;
        let oa_entries: Vec<_> = entries
            .iter()
            .filter(|e| e.action == "office.approval.decide")
            .collect();
        assert_eq!(oa_entries.len(), 2);
        assert!(state.verify_audit_chain()?);
        Ok(())
    }

    #[test]
    fn approvals_rejection_skips_remaining_stages_and_admin_override(
    ) -> Result<(), Box<dyn std::error::Error>> {
        let state = WorkdeckState::with_demo_seed()?;
        let appr = state.submit_approval(SubmitApprovalInput {
            template_id: "tpl-expense".into(),
            category: ApprovalCategory::Expense,
            title: "Equipment Purchase Reimbursement".into(),
            requester_id: "user-bob".into(),
            fields: BTreeMap::new(),
            attachments: Vec::new(),
            stages: vec![
                ApprovalStageInput {
                    label: "Stage 1".into(),
                    approver_id: "user-carol".into(),
                },
                ApprovalStageInput {
                    label: "Stage 2".into(),
                    approver_id: "user-alice".into(),
                },
            ],
        })?;

        // Admin (Alice) can override and reject stage 0 cleanly.
        let rejected = state.decide_approval(
            &appr.id,
            "user-alice",
            false,
            Some("Missing invoice attachment".into()),
        )?;
        assert_eq!(rejected.status, ApprovalOverallStatus::Rejected);
        assert_eq!(rejected.stages[0].status, ApprovalStageStatus::Rejected);
        assert_eq!(rejected.stages[1].status, ApprovalStageStatus::Skipped);

        // Deciding a finalized approval returns Conflict.
        assert!(matches!(
            state.decide_approval(&appr.id, "user-alice", true, None),
            Err(WorkdeckError::Conflict(_))
        ));
        assert!(state.verify_audit_chain()?);
        Ok(())
    }

    #[test]
    fn approvals_rejects_empty_stages_and_allows_requester_cancel(
    ) -> Result<(), Box<dyn std::error::Error>> {
        let state = WorkdeckState::with_demo_seed()?;
        let invalid = state.submit_approval(SubmitApprovalInput {
            template_id: "tpl-access".into(),
            category: ApprovalCategory::Access,
            title: "No stages".into(),
            requester_id: "user-bob".into(),
            fields: BTreeMap::new(),
            attachments: Vec::new(),
            stages: Vec::new(),
        });
        assert!(matches!(invalid, Err(WorkdeckError::InvalidInput(_))));

        let valid = state.submit_approval(SubmitApprovalInput {
            template_id: "tpl-access".into(),
            category: ApprovalCategory::Access,
            title: "Temporary Lab Panel Access".into(),
            requester_id: "user-bob".into(),
            fields: BTreeMap::new(),
            attachments: Vec::new(),
            stages: vec![ApprovalStageInput {
                label: "IT Approval".into(),
                approver_id: "user-carol".into(),
            }],
        })?;
        let cancelled = state.cancel_approval(&valid.id, "user-bob")?;
        assert_eq!(cancelled.status, ApprovalOverallStatus::Cancelled);
        assert_eq!(cancelled.stages[0].status, ApprovalStageStatus::Skipped);
        Ok(())
    }

    #[test]
    fn calendar_room_booking_conflict_and_in_meeting_check(
    ) -> Result<(), Box<dyn std::error::Error>> {
        let state = WorkdeckState::new(WorkdeckConfig::default())?;
        let base = Utc::now() + Duration::hours(10);

        // Invalid time order rejected.
        let bad = state.create_calendar_event(CreateCalendarEventInput {
            title: "Invalid".into(),
            description: String::new(),
            organizer_id: "user-alice".into(),
            attendee_ids: Vec::new(),
            start_at: base + Duration::hours(1),
            end_at: base,
            room_panel_id: Some(DEMO_PANEL_ID.into()),
            meeting_room_code: None,
        });
        assert!(matches!(bad, Err(WorkdeckError::InvalidInput(_))));

        // First booking succeeds.
        let ev1 = state.create_calendar_event(CreateCalendarEventInput {
            title: "Design Sprint".into(),
            description: "Architecture sync".into(),
            organizer_id: "user-alice".into(),
            attendee_ids: vec!["user-bob".into()],
            start_at: base,
            end_at: base + Duration::hours(1),
            room_panel_id: Some(DEMO_PANEL_ID.into()),
            meeting_room_code: None,
        })?;
        assert!(ev1.meeting_room_code.starts_with("MTG-"));
        assert!(state.is_room_currently_in_meeting(DEMO_PANEL_ID, base + Duration::minutes(30))?);
        assert!(!state.is_room_currently_in_meeting(DEMO_PANEL_ID, base + Duration::hours(1))?);

        // Overlapping booking on the same panel MUST return RoomBookingConflict.
        let conflict = state.create_calendar_event(CreateCalendarEventInput {
            title: "Overlapping Standup".into(),
            description: String::new(),
            organizer_id: "user-bob".into(),
            attendee_ids: Vec::new(),
            start_at: base + Duration::minutes(30),
            end_at: base + Duration::minutes(90),
            room_panel_id: Some(DEMO_PANEL_ID.into()),
            meeting_room_code: None,
        });
        assert!(matches!(
            conflict,
            Err(WorkdeckError::RoomBookingConflict(_))
        ));

        // Back-to-back non-overlapping booking on same room succeeds.
        let ev2 = state.create_calendar_event(CreateCalendarEventInput {
            title: "Follow-up Sync".into(),
            description: String::new(),
            organizer_id: "user-carol".into(),
            attendee_ids: Vec::new(),
            start_at: base + Duration::hours(1),
            end_at: base + Duration::hours(2),
            room_panel_id: Some(DEMO_PANEL_ID.into()),
            meeting_room_code: None,
        })?;
        assert_eq!(ev2.room_panel_id.as_deref(), Some(DEMO_PANEL_ID));

        // RSVP update succeeds.
        let rsvped = state.rsvp_calendar_event(&ev1.id, "user-bob", RsvpStatus::Accepted)?;
        assert!(rsvped
            .attendees
            .iter()
            .any(|a| a.user_id == "user-bob" && a.status == RsvpStatus::Accepted));

        // Cancelling frees the slot for re-booking.
        let _ = state.cancel_calendar_event(&ev1.id)?;
        let rebooked = state.create_calendar_event(CreateCalendarEventInput {
            title: "Replacement Session".into(),
            description: String::new(),
            organizer_id: "user-bob".into(),
            attendee_ids: Vec::new(),
            start_at: base,
            end_at: base + Duration::hours(1),
            room_panel_id: Some(DEMO_PANEL_ID.into()),
            meeting_room_code: None,
        })?;
        assert_eq!(rebooked.title, "Replacement Session");
        Ok(())
    }

    #[test]
    fn docs_spaces_revision_history_and_comments() -> Result<(), Box<dyn std::error::Error>> {
        let state = WorkdeckState::with_demo_seed()?;
        let space = state.create_doc_space(
            "Security Compliance".into(),
            "Clean-room licensing and audit checklists.".into(),
        )?;
        assert!(state.list_doc_spaces()?.iter().any(|s| s.id == space.id));

        let doc = state.import_markdown(
            "doc-audit-checklist",
            "# Audit Checklist\n\n- [ ] Verify SHA-256 audit log\n",
        )?;
        assert_eq!(doc.revision, 1);

        let patched = state.patch_document(
            "doc-audit-checklist",
            &DocumentPatch {
                expected_revision: 1,
                author: "carol@example.com".into(),
                summary: "Verified hash chain".into(),
                ops: vec![PatchOp::ToggleChecklist {
                    block_id: doc.blocks[0].id.clone(),
                    checked: true,
                }],
            },
        )?;
        assert_eq!(patched.revision, 2);

        let history = state.list_doc_history("doc-audit-checklist")?;
        assert_eq!(history.len(), 2);
        assert_eq!(history[0].revision, 1);
        assert_eq!(history[1].revision, 2);
        assert_eq!(history[1].author, "carol@example.com");
        assert!(history[1].markdown_snapshot.contains("- [x]"));

        let comment = state.add_doc_comment(
            "doc-audit-checklist",
            "user-alice",
            "Looks ready for quarterly sign-off.",
        )?;
        let comments = state.list_doc_comments("doc-audit-checklist")?;
        assert_eq!(comments.len(), 1);
        assert_eq!(comments[0].id, comment.id);
        Ok(())
    }

    #[tokio::test]
    async fn cordon_office_actions_enforce_rbac_scopes() -> Result<(), Box<dyn std::error::Error>> {
        let state = WorkdeckState::with_demo_seed()?;
        let admin_ctx = state.default_operator_context();

        // Admin executes all 5 office.* Cordon actions cleanly.
        let sum = state
            .invoke_action(&admin_ctx, "office.workspace.summary".into(), json!({}))
            .await?;
        assert!(matches!(sum, PanelInvokeOutcome::Completed { .. }));

        let task_out = state
            .invoke_action(
                &admin_ctx,
                "office.task.create".into(),
                json!({ "title": "Cordon Created Task", "priority": "high" }),
            )
            .await?;
        assert!(matches!(task_out, PanelInvokeOutcome::Completed { .. }));

        let doc_out = state
            .invoke_action(
                &admin_ctx,
                "office.doc.create".into(),
                json!({ "title": "Incident Postmortem", "body": "All clear." }),
            )
            .await?;
        assert!(matches!(doc_out, PanelInvokeOutcome::Completed { .. }));

        let mtg_out = state
            .invoke_action(
                &admin_ctx,
                "office.meeting.schedule".into(),
                json!({ "title": "Ops Retro", "duration_minutes": 45 }),
            )
            .await?;
        assert!(matches!(mtg_out, PanelInvokeOutcome::Completed { .. }));

        let post_out = state
            .invoke_action(
                &admin_ctx,
                "office.channel.post".into(),
                json!({ "channel": "#general", "body": "Posted via Cordon bus" }),
            )
            .await?;
        assert!(matches!(post_out, PanelInvokeOutcome::Completed { .. }));

        // Guest can invoke L0 office.workspace.summary (office:read) but is DENIED L1 office.task.create (office:write).
        let guest = state.create_user(
            "guest@example.com".into(),
            "Guest Viewer".into(),
            "External Auditor".into(),
            None,
            UserRole::Guest,
            "hash-guest".into(),
        )?;
        let guest_ctx = execution_context_for_user(&guest, None);
        let guest_read = state
            .invoke_action(&guest_ctx, "office.workspace.summary".into(), json!({}))
            .await?;
        assert!(matches!(guest_read, PanelInvokeOutcome::Completed { .. }));

        let guest_write = state
            .invoke_action(
                &guest_ctx,
                "office.task.create".into(),
                json!({ "title": "Unauthorized Task" }),
            )
            .await;
        assert!(matches!(
            guest_write,
            Err(WorkdeckError::Bridge(err))
                if matches!(*err, BridgeError::Cordon(CordonError::InsufficientScopes { .. }))
        ));
        assert!(state.verify_audit_chain()?);
        Ok(())
    }

    #[tokio::test]
    async fn copilot_slash_commands_and_chinese_natural_language(
    ) -> Result<(), Box<dyn std::error::Error>> {
        let state = WorkdeckState::with_demo_seed()?;
        let ctx = state.default_operator_context();

        let help = state.copilot_prompt(&ctx, "/help").await?;
        assert_eq!(help.status, "info");

        let summary = state.copilot_prompt(&ctx, "/summary").await?;
        assert_eq!(summary.status, "completed");
        assert_eq!(
            summary.action_invoked.as_deref(),
            Some("office.workspace.summary")
        );
        assert!(summary.audit_seq.is_some());

        let task = state
            .copilot_prompt(&ctx, "/task Inspect HDMI cabling --priority urgent")
            .await?;
        assert_eq!(task.status, "completed");
        assert_eq!(task.action_invoked.as_deref(), Some("office.task.create"));

        let zh_task = state
            .copilot_prompt(&ctx, "创建任务：检查会议室投屏延迟")
            .await?;
        assert_eq!(zh_task.status, "completed");
        assert_eq!(
            zh_task.action_invoked.as_deref(),
            Some("office.task.create")
        );

        let zh_doc = state.copilot_prompt(&ctx, "创建文档：周会纪要").await?;
        assert_eq!(zh_doc.status, "completed");
        assert_eq!(zh_doc.action_invoked.as_deref(), Some("office.doc.create"));

        let zh_meeting = state.copilot_prompt(&ctx, "预约会议：架构评审会").await?;
        assert_eq!(zh_meeting.status, "completed");
        assert_eq!(
            zh_meeting.action_invoked.as_deref(),
            Some("office.meeting.schedule")
        );

        let diag = state
            .copilot_prompt(&ctx, "/diagnose panel-room-301")
            .await?;
        assert_eq!(diag.status, "completed");
        assert!(diag.reply.contains("panel-room-301"));

        let zh_summary = state.copilot_prompt(&ctx, "工作区概览").await?;
        assert_eq!(zh_summary.status, "completed");

        assert!(state.verify_audit_chain()?);
        Ok(())
    }

    #[tokio::test]
    async fn copilot_l2_restart_triggers_ed25519_consent_and_l3_denied(
    ) -> Result<(), Box<dyn std::error::Error>> {
        let state = WorkdeckState::with_demo_seed()?;
        let ctx = state.default_operator_context();

        // /restart triggers Cordon L2HumanConsent gate and posts InteractiveCard!
        let restart = state
            .copilot_prompt(&ctx, "/restart panel-room-301")
            .await?;
        assert_eq!(restart.status, "consent_required");
        assert_eq!(restart.action_invoked.as_deref(), Some("panel.app.restart"));
        let prompt = restart
            .pending_consent
            .ok_or("expected pending_consent on L2 copilot action")?;
        let card = restart.card.ok_or("expected approval card")?;
        assert!(card.validate().is_ok());

        // Human approves inside Rust -> Ed25519 single-use ticket minted & executed.
        let resolved = state.resolve_consent(&ctx, prompt.request_id, true).await?;
        assert!(resolved.is_some());

        // /reset triggers Cordon L3Forbidden denial and records audited denial!
        let reset = state.copilot_prompt(&ctx, "/reset panel-room-301").await?;
        assert_eq!(reset.status, "denied");
        assert_eq!(reset.action_invoked.as_deref(), Some("panel.factory.reset"));

        assert!(state.verify_audit_chain()?);
        Ok(())
    }

    #[tokio::test]
    async fn copilot_starts_waybook_sop_and_respects_guest_denial(
    ) -> Result<(), Box<dyn std::error::Error>> {
        let state = WorkdeckState::with_demo_seed()?;
        let admin_ctx = state.default_operator_context();

        let sop_reply = state
            .copilot_prompt(&admin_ctx, "/sop android-panel-triage panel-room-301")
            .await?;
        assert_eq!(sop_reply.status, "sop_started");
        assert!(sop_reply.card.is_some());

        let guest = state.create_user(
            "viewer@example.com".into(),
            "Guest User".into(),
            "Visitor".into(),
            None,
            UserRole::Guest,
            "hash-viewer".into(),
        )?;
        let guest_ctx = execution_context_for_user(&guest, None);
        let denied = state
            .copilot_prompt(&guest_ctx, "/task Attempted guest mutation")
            .await?;
        assert_eq!(denied.status, "denied");
        assert!(state.verify_audit_chain()?);
        Ok(())
    }

    #[test]
    fn snapshot_export_restore_full_roundtrip() -> Result<(), Box<dyn std::error::Error>> {
        let source = WorkdeckState::with_demo_seed()?;
        let _ = source.register_blob_meta(BlobMetadata {
            blob_id: "blob-roundtrip-1".into(),
            filename: "diagram.png".into(),
            content_type: "image/png".into(),
            size_bytes: 4096,
            sha256_hex: "b".repeat(64),
            uploaded_by: "user-alice".into(),
            created_at: Utc::now(),
        })?;
        let _ = source.create_invite(
            UserRole::Member,
            Some("dept-eng".into()),
            "user-alice".into(),
            48,
            3,
        )?;

        let snapshot = source.export_snapshot()?;
        let encoded = serde_json::to_string(&snapshot)?;
        let decoded: PersistedWorkspaceSnapshot = serde_json::from_str(&encoded)?;
        assert_eq!(decoded, snapshot);

        let target = WorkdeckState::new(WorkdeckConfig::default())?;
        target.restore_snapshot(decoded)?;
        let re_exported = target.export_snapshot()?;
        assert_eq!(re_exported, snapshot);

        // Verify backlinks (both Workgraph documents AND Kanban task links) were rebuilt!
        let panel_links = target.backlinks("workgraph://endpoint/panel-room-301")?;
        assert!(panel_links
            .incoming
            .contains(&"workgraph://document/doc-room-301-ops".to_string()));
        assert!(panel_links
            .incoming
            .contains(&"workgraph://task/task-demo-2".to_string()));
        assert!(target.get_blob_meta("blob-roundtrip-1")?.is_some());
        Ok(())
    }

    #[test]
    fn demo_seed_contains_expected_rich_office_entities() -> Result<(), Box<dyn std::error::Error>>
    {
        let state = WorkdeckState::with_demo_seed()?;
        assert_eq!(state.list_departments()?.len(), 3);
        assert_eq!(state.list_users()?.len(), 3);
        assert_eq!(state.list_all_channels()?.len(), 4);
        assert_eq!(state.list_documents()?.len(), 2);
        assert_eq!(state.list_doc_spaces()?.len(), 2);

        let tasks = state.list_tasks(None)?;
        assert_eq!(tasks.len(), 4);
        assert!(tasks.iter().any(|t| t.status == TaskStatus::Backlog));
        assert!(tasks.iter().any(|t| t.status == TaskStatus::InProgress));
        assert!(tasks.iter().any(|t| t.status == TaskStatus::InReview));
        assert!(tasks.iter().any(|t| t.status == TaskStatus::Done));

        assert_eq!(state.list_approval_templates()?.len(), 4);
        assert_eq!(
            state
                .list_approvals(Some(ApprovalOverallStatus::Pending))?
                .len(),
            1
        );

        let events = state.list_calendar_events(None, None, None)?;
        assert_eq!(events.len(), 2);
        assert!(events
            .iter()
            .any(|e| e.room_panel_id.as_deref() == Some(DEMO_PANEL_ID)));

        let general_msgs = state.list_messages(Some("#general"))?;
        assert!(general_msgs.iter().any(|m| m.reply_count >= 1));
        assert!(general_msgs.iter().any(|m| !m.reactions.is_empty()));

        assert_eq!(state.list_panels()?.len(), 1);
        assert_eq!(state.list_actions().len(), 15);
        Ok(())
    }

    #[test]
    fn update_channel_enforces_creator_or_admin_and_duplicate_checks(
    ) -> Result<(), Box<dyn std::error::Error>> {
        let state = WorkdeckState::with_demo_seed()?;
        let created = state.create_channel(
            "release-ops".into(),
            "Initial topic".into(),
            ChannelKind::Public,
            vec!["user-bob".into()],
            "user-bob".into(),
        )?;
        let _ = state.post_message(
            created.name.clone(),
            "bob@example.com".into(),
            "Release checklist posted".into(),
            None,
        )?;

        // Carol (Member, non-creator) cannot update Bob's channel.
        let denied = state.update_channel(
            &created.id,
            "user-carol",
            false,
            Some("hijacked".into()),
            None,
        );
        assert!(matches!(denied, Err(WorkdeckError::Forbidden(_))));

        // Bob (creator) can rename & update topic, migrating existing channel messages cleanly.
        let updated = state.update_channel(
            &created.id,
            "user-bob",
            false,
            Some("release-v03".into()),
            Some("v0.3.0 ship readiness".into()),
        )?;
        assert_eq!(updated.name, "#release-v03");
        assert_eq!(updated.topic, "v0.3.0 ship readiness");
        let msgs = state.list_messages(Some("#release-v03"))?;
        assert_eq!(msgs.len(), 1);
        assert_eq!(msgs[0].body, "Release checklist posted");

        // Admin (Alice) can also update topic, and duplicate rename returns Conflict.
        let admin_updated = state.update_channel(
            &created.id,
            "user-alice",
            true,
            None,
            Some("Updated by admin".into()),
        )?;
        assert_eq!(admin_updated.topic, "Updated by admin");

        let dup = state.update_channel(
            &created.id,
            "user-alice",
            true,
            Some("#general".into()),
            None,
        );
        assert!(matches!(dup, Err(WorkdeckError::Conflict(_))));
        Ok(())
    }

    #[test]
    fn update_calendar_event_supports_self_resize_and_detects_room_overlap(
    ) -> Result<(), Box<dyn std::error::Error>> {
        let state = WorkdeckState::with_demo_seed()?;
        let base = Utc::now() + chrono::Duration::days(10);

        let evt_a = state.create_calendar_event(CreateCalendarEventInput {
            title: "Architecture Sync".into(),
            description: "Review API".into(),
            organizer_id: "user-bob".into(),
            attendee_ids: vec!["user-carol".into()],
            start_at: base,
            end_at: base + chrono::Duration::hours(1),
            room_panel_id: Some(DEMO_PANEL_ID.into()),
            meeting_room_code: None,
        })?;
        let evt_b = state.create_calendar_event(CreateCalendarEventInput {
            title: "Design Critique".into(),
            description: "UI review".into(),
            organizer_id: "user-alice".into(),
            attendee_ids: vec![],
            start_at: base + chrono::Duration::hours(2),
            end_at: base + chrono::Duration::hours(3),
            room_panel_id: Some(DEMO_PANEL_ID.into()),
            meeting_room_code: None,
        })?;

        // Carol (not organizer, not admin) is forbidden from updating Bob's event.
        let denied = state.update_calendar_event(
            &evt_a.id,
            "user-carol",
            false,
            CalendarEventUpdate {
                title: Some("Unauthorized Rename".into()),
                ..CalendarEventUpdate::default()
            },
        );
        assert!(matches!(denied, Err(WorkdeckError::Forbidden(_))));

        // Resizing evt_a into an adjacent window overlapping its own previous slot succeeds!
        let resized = state.update_calendar_event(
            &evt_a.id,
            "user-bob",
            false,
            CalendarEventUpdate {
                title: Some("Architecture Deep Dive".into()),
                description: Some("Extended review".into()),
                start_at: Some(base + chrono::Duration::minutes(30)),
                end_at: Some(base + chrono::Duration::minutes(90)),
                room_panel_id: None,
            },
        )?;
        assert_eq!(resized.title, "Architecture Deep Dive");
        assert_eq!(resized.room_panel_id.as_deref(), Some(DEMO_PANEL_ID));

        // Shifting evt_a so it overlaps evt_b on the same room panel returns Conflict!
        let conflict = state.update_calendar_event(
            &evt_a.id,
            "user-bob",
            false,
            CalendarEventUpdate {
                start_at: Some(base + chrono::Duration::minutes(150)),
                end_at: Some(base + chrono::Duration::minutes(210)),
                ..CalendarEventUpdate::default()
            },
        );
        assert!(matches!(conflict, Err(WorkdeckError::Conflict(_))));

        // Clearing room_panel_id allows moving into the same time slot without conflict!
        let unbooked = state.update_calendar_event(
            &evt_a.id,
            "user-alice",
            true,
            CalendarEventUpdate {
                start_at: Some(evt_b.start_at),
                end_at: Some(evt_b.end_at),
                room_panel_id: Some(None),
                ..CalendarEventUpdate::default()
            },
        )?;
        assert!(unbooked.room_panel_id.is_none());
        Ok(())
    }
}

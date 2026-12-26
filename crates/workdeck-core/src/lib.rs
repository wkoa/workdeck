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
pub mod authority;
pub mod calendar;
pub mod copilot;
pub mod drive;
pub mod error;
pub mod infra;
pub mod integrations;
pub mod lan_drop;
pub mod mail;
pub mod messenger;
pub mod notifications;
pub mod ops;
pub mod org;
pub mod ota;
pub mod panel;
pub mod personal;
pub mod snapshot;
pub mod sops;
pub mod tasks;
pub mod webhooks;
pub mod workspace;

use std::collections::BTreeSet;
use std::path::PathBuf;
use std::sync::{Arc, RwLock};

use chrono::{DateTime, Utc};
use cordon_core::{
    canonical_json_digest, ActionDescriptor, ActionRegistry, ActionResponse, AgentIdentity,
    AuditEntry, AuditEvent, AuditLog, AuditOutcome, ConsentAuthority, ExecutionContext, Principal,
    RiskTier, AUDIT_GENESIS_HASH,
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
    build_approval_card, register_default_actions, register_infra_actions, register_office_actions,
    LiveActionOutcome, LivePanelDispatcher, NoopLiveDispatcher, PanelRuntime,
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
pub use authority::{
    validate_detached_authority_dir, AuthorityAnchorManager, AuthorityAuditSummary,
    AuthorityScopeStatus,
};
pub use calendar::{
    export_calendar_ics, generate_meeting_room_code, AttendeeRsvp, CalendarEvent,
    CalendarEventUpdate, CreateCalendarEventInput, RsvpStatus,
};
pub use copilot::{
    decode_openai_tool_name, encode_openai_tool_name, CopilotReply, WorkdeckCopilot,
};
pub use drive::{
    default_drive_folders, AddDriveFileInput, DriveFile, DriveFolder, DriveScope, DriveStore,
    DEFAULT_COMPANY_SHARED_FOLDER_ID, DEFAULT_IT_RUNBOOKS_FOLDER_ID,
    DEFAULT_MEETING_DECKS_FOLDER_ID,
};
pub use error::WorkdeckError;
pub use infra::{
    audit_domain_records, generate_dkim_public_key_b64, generate_recommended_dns_records,
    reconcile_domain_dns, rotate_domain_dkim, validate_domain_name, validate_mail_server_config,
    DnsProviderKind, DnsRecordSpec, DnsRecordType, DomainDnsAudit, InfraManager, MailServerConfig,
    MailServerMode, ManagedDomain, ManagedServer, PublicMailServerConfigView,
    PublicManagedDomainView, PublicManagedServerView, ServerHealthStatus, ServerRole, SmtpTlsMode,
    UpsertManagedDomainInput, UpsertManagedServerInput, ALLOWED_MANAGED_SERVICES,
    DEMO_MANAGED_DOMAIN, DEMO_PRIMARY_HOST_IP,
};
pub use integrations::{
    check_email_allowed_for_self_registration, validate_llm_base_url, validate_llm_config,
    validate_oidc_config, validate_org_defaults, validate_registration_policy,
    EffectiveAssistantModel, EffectiveAssistantModelView, LlmProviderConfig, OidcProviderConfig,
    OrgDefaultsConfig, OrgDefaultsUpdate, PublicLlmConfigView, PublicOidcConfigView,
    PublicOrgDefaultsView, RegistrationMode, RegistrationPolicyConfig,
};
pub use lan_drop::{LanDropHub, LanDropSnapshot, LanPeerView};
pub use mail::{
    generate_ics_invite, validate_email_address, InboundMailInput, MailDeliveryMode, MailFolder,
    MailMessage, MailStore, SendMailInput, MAX_INBOUND_MAIL_ATTACHMENTS,
    MAX_INBOUND_MAIL_BODY_BYTES, MAX_INBOUND_MAIL_RECIPIENTS, MAX_INBOUND_MAIL_SUBJECT_BYTES,
};
pub use messenger::{
    extract_mentions, mark_message_read_on, paginate_messages, AttachmentRef, BlobMetadata,
    Channel, ChannelKind, ChannelUpdate, ChatMessage, PostMessageInput,
    DEFAULT_ENGINEERING_CHANNEL, DEFAULT_GENERAL_CHANNEL, MAX_MESSAGE_PAGE_LIMIT,
};
pub use notifications::{
    NotificationCounts, NotificationFeed, NotificationKind, NotificationSeverity,
    UnifiedNotificationItem, MAX_NOTIFICATION_ITEMS,
};
pub use ops::{
    register_ops_actions, InventorySource, OpcOpsEngine, OperationsSnapshot, OpsOverview,
    ReceiveStockInput, DEMO_OPC_PRODUCT_SKU, DEMO_OPC_PROJECT_ID,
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
pub use personal::{
    compute_agent_event_hash, format_minor_currency, provider_origin_key, same_provider_origin,
    validate_currency_code, validate_openai_compatible_url, verify_cashflow_chain, AgentEventKind,
    AgentThread, AgentThreadEvent, AgentThreadStatus, AgentThreadSummary, AgentTurnBudget,
    AssistantContextRefs, AssistantRun, AssistantTaskKind, CashflowCategory, CashflowKind,
    CreateOpcDealInput, CreateReminderInput, CurrencyFinancialTotals, DailyBriefingRecord,
    DailyBriefingStats, DealStage, L0AgentToolKind, L0ToolExecutionResult, ModelProviderMode,
    OmlxConfig, OmlxConfigUpdate, OmlxConfigUpdateInput, OpcCashflowEntry, OpcDeal,
    OpcFinancialSummary, PersonalPreferences, PilotAnchorStatus, PilotEvidencePack, PilotGoalItem,
    PilotGoalsSummary, PilotRoundItem, PilotRoundsSummary, PilotThreadsSummary, ProposedActionKind,
    ProposedActionStatus, ProposedAssistantAction, PublicOmlxConfigView, RecordOpcCashflowInput,
    Reminder, ReminderRecurrence, ReminderStatus, ThreadReceiptBundle, ThreadReplayReport,
    ThreadToolIoRecord, UpdateOpcDealInput, UpdateReminderInput, AGENT_THREAD_GENESIS_HASH,
    MAX_AGENT_THREADS, MAX_AGENT_THREAD_EVENTS, MAX_ASSISTANT_RUNS, MAX_BRIEFINGS,
    MAX_OPC_CASHFLOW, MAX_OPC_DEALS, MAX_REMINDERS, OPC_CASHFLOW_GENESIS_HASH,
    PILOT_EVIDENCE_PACK_SCHEMA_VERSION, THREAD_RECEIPT_SCHEMA_VERSION, TRACK_B_TOTAL_NODES,
};
pub use snapshot::{PersistedWorkspaceSnapshot, SNAPSHOT_SCHEMA_VERSION, WORKSPACE_SCHEMA_VERSION};
pub use sops::{
    build_sop_progress_card, SopManager, SopRunOutcome, SopStoreBackend, SopSummary,
    WorkdeckPanelReasoner, ANDROID_PANEL_OTA_SOP, ANDROID_PANEL_TRIAGE_SOP,
    INFRA_DOMAIN_MAIL_SETUP_SOP, INFRA_MAIL_DKIM_ROTATION_SOP,
};
pub use tasks::{CreateTaskInput, TaskFilter, TaskItem, TaskPriority, TaskStatus, TaskUpdate};
pub use webhooks::{
    hmac_sha256_bytes, hmac_sha256_hex, normalize_incoming_webhook_payload, sha256_hex,
    validate_outgoing_webhook_url, verify_webhook_signature, CreatedIncomingWebhook,
    CreatedOutgoingWebhook, IncomingWebhook, OutgoingWebhook, PublicIncomingWebhookView,
    PublicOutgoingWebhookView, WebhookDeliveryRecord, WebhookManager, MAX_DELIVERY_HISTORY,
    MAX_WEBHOOK_PAYLOAD_BYTES,
};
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

/// Detailed cryptographic verification report for the Cordon SHA-256 audit hash chain.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AuditChainVerification {
    /// `true` iff every retained audit record passes sequence, `prev_hash`, and SHA-256 verification.
    pub valid: bool,
    /// Total number of audit entries verified.
    pub total_entries: usize,
    /// SHA-256 hash of the latest audit entry (`None` when the audit log is empty).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub head_hash: Option<String>,
    /// Zero-based index of the first entry where chain verification failed, if any.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub broken_at_index: Option<usize>,
    /// Diagnostic error detail if verification failed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

impl AuditChainVerification {
    /// Cryptographically verifies a slice of [`AuditEntry`] records starting from genesis
    /// (`seq == 1`, `prev_hash == AUDIT_GENESIS_HASH`).
    pub fn verify_entries(entries: &[AuditEntry]) -> Self {
        Self::verify_entries_from(entries, 1, AUDIT_GENESIS_HASH)
    }

    /// Cryptographically verifies a slice of [`AuditEntry`] records starting from an explicit
    /// `(expected_start_seq, expected_prev_hash)` anchor.
    pub fn verify_entries_from(
        entries: &[AuditEntry],
        expected_start_seq: u64,
        expected_prev_hash: &str,
    ) -> Self {
        let total_entries = entries.len();
        let head_hash = entries.last().map(|e| e.entry_hash.clone());
        let mut expected_seq = expected_start_seq;
        let mut expected_prev = expected_prev_hash;

        for (idx, entry) in entries.iter().enumerate() {
            if entry.seq != expected_seq {
                return Self {
                    valid: false,
                    total_entries,
                    head_hash,
                    broken_at_index: Some(idx),
                    error: Some(format!(
                        "audit sequence mismatch at index {idx}: expected {expected_seq}, got {}",
                        entry.seq
                    )),
                };
            }
            if entry.prev_hash != expected_prev {
                return Self {
                    valid: false,
                    total_entries,
                    head_hash,
                    broken_at_index: Some(idx),
                    error: Some(format!(
                        "audit prev_hash link broken at index {idx} (seq {})",
                        entry.seq
                    )),
                };
            }
            match entry.compute_hash() {
                Ok(computed) if computed == entry.entry_hash => {}
                Ok(_) => {
                    return Self {
                        valid: false,
                        total_entries,
                        head_hash,
                        broken_at_index: Some(idx),
                        error: Some(format!(
                            "audit entry_hash mismatch at index {idx} (seq {})",
                            entry.seq
                        )),
                    };
                }
                Err(err) => {
                    return Self {
                        valid: false,
                        total_entries,
                        head_hash,
                        broken_at_index: Some(idx),
                        error: Some(format!(
                            "failed to recompute audit hash at index {idx}: {err}"
                        )),
                    };
                }
            }
            let Some(next_seq) = expected_seq.checked_add(1) else {
                return Self {
                    valid: false,
                    total_entries,
                    head_hash,
                    broken_at_index: Some(idx),
                    error: Some("audit sequence counter overflow".into()),
                };
            };
            expected_seq = next_seq;
            expected_prev = entry.entry_hash.as_str();
        }

        Self {
            valid: true,
            total_entries,
            head_hash,
            broken_at_index: None,
            error: None,
        }
    }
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
    /// Number of stored enterprise mailbox messages.
    #[serde(default)]
    pub mail_message_count: usize,
    /// Number of Shared Team Drive files.
    #[serde(default)]
    pub drive_file_count: usize,
    /// Number of registered managed servers.
    #[serde(default)]
    pub managed_server_count: usize,
    /// Number of registered managed domains.
    #[serde(default)]
    pub managed_domain_count: usize,
}

/// Live workspace observability metrics snapshot suitable for Prometheus scraping (`GET /metrics`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WorkspaceMetricsSnapshot {
    /// Total organization user accounts.
    pub users: usize,
    /// Total organizational departments.
    pub departments: usize,
    /// Total messenger channels and DM rooms.
    pub channels: usize,
    /// Total stored workspace messages.
    pub messages: usize,
    /// Total indexed Workgraph documents.
    pub documents: usize,
    /// Total Kanban tasks.
    pub tasks: usize,
    /// Total OA approval instances.
    pub approvals: usize,
    /// Total scheduled calendar events.
    pub calendar_events: usize,
    /// Total registered conference panels (live + simulated).
    pub panels_total: usize,
    /// Currently online conference panels.
    pub panels_online: usize,
    /// Total registered incoming webhook bots.
    pub incoming_webhooks: usize,
    /// Total registered outgoing webhook subscriptions.
    pub outgoing_webhooks: usize,
    /// Total hash-chained Cordon audit log entries.
    pub audit_entries: usize,
    /// Total stored enterprise mailbox messages.
    #[serde(default)]
    pub mail_messages: usize,
    /// Total Shared Team Drive files.
    #[serde(default)]
    pub drive_files: usize,
    /// Total managed infrastructure servers.
    #[serde(default)]
    pub managed_servers: usize,
    /// Total managed domains.
    #[serde(default)]
    pub managed_domains: usize,
}

impl WorkspaceMetricsSnapshot {
    /// Formats this snapshot in Prometheus text exposition format (`text/plain; version=0.0.4`).
    pub fn to_prometheus_text(&self) -> String {
        format!(
            "# HELP workdeck_users_total Total organization users.\n\
             # TYPE workdeck_users_total gauge\n\
             workdeck_users_total {}\n\
             # HELP workdeck_departments_total Total organizational departments.\n\
             # TYPE workdeck_departments_total gauge\n\
             workdeck_departments_total {}\n\
             # HELP workdeck_channels_total Total messenger channels and DM rooms.\n\
             # TYPE workdeck_channels_total gauge\n\
             workdeck_channels_total {}\n\
             # HELP workdeck_messages_total Total stored messages.\n\
             # TYPE workdeck_messages_total gauge\n\
             workdeck_messages_total {}\n\
             # HELP workdeck_documents_total Total Workgraph documents.\n\
             # TYPE workdeck_documents_total gauge\n\
             workdeck_documents_total {}\n\
             # HELP workdeck_tasks_total Total Kanban tasks.\n\
             # TYPE workdeck_tasks_total gauge\n\
             workdeck_tasks_total {}\n\
             # HELP workdeck_approvals_total Total OA approval workflows.\n\
             # TYPE workdeck_approvals_total gauge\n\
             workdeck_approvals_total {}\n\
             # HELP workdeck_calendar_events_total Total scheduled calendar events.\n\
             # TYPE workdeck_calendar_events_total gauge\n\
             workdeck_calendar_events_total {}\n\
             # HELP workdeck_panels_total Total registered Android conference panels.\n\
             # TYPE workdeck_panels_total gauge\n\
             workdeck_panels_total {}\n\
             # HELP workdeck_panels_online Currently online Android conference panels.\n\
             # TYPE workdeck_panels_online gauge\n\
             workdeck_panels_online {}\n\
             # HELP workdeck_incoming_webhooks_total Registered incoming webhook bots.\n\
             # TYPE workdeck_incoming_webhooks_total gauge\n\
             workdeck_incoming_webhooks_total {}\n\
             # HELP workdeck_outgoing_webhooks_total Registered outgoing webhook subscriptions.\n\
             # TYPE workdeck_outgoing_webhooks_total gauge\n\
             workdeck_outgoing_webhooks_total {}\n\
             # HELP workdeck_mail_messages_total Total stored enterprise mailbox messages.\n\
             # TYPE workdeck_mail_messages_total gauge\n\
             workdeck_mail_messages_total {}\n\
             # HELP workdeck_drive_files_total Total Shared Team Drive files.\n\
             # TYPE workdeck_drive_files_total gauge\n\
             workdeck_drive_files_total {}\n\
             # HELP workdeck_managed_servers_total Total managed infrastructure servers.\n\
             # TYPE workdeck_managed_servers_total gauge\n\
             workdeck_managed_servers_total {}\n\
             # HELP workdeck_managed_domains_total Total managed domains.\n\
             # TYPE workdeck_managed_domains_total gauge\n\
             workdeck_managed_domains_total {}\n\
             # HELP workdeck_audit_entries_total Total Cordon SHA-256 audit log entries.\n\
             # TYPE workdeck_audit_entries_total counter\n\
             workdeck_audit_entries_total {}\n",
            self.users,
            self.departments,
            self.channels,
            self.messages,
            self.documents,
            self.tasks,
            self.approvals,
            self.calendar_events,
            self.panels_total,
            self.panels_online,
            self.incoming_webhooks,
            self.outgoing_webhooks,
            self.mail_messages,
            self.drive_files,
            self.managed_servers,
            self.managed_domains,
            self.audit_entries,
        )
    }
}

/// Primary domain facade combining organization directory & RBAC, team messenger,
/// Workgraph documents/tasks, multi-stage OA approvals, calendar & smart room booking,
/// Android conference panel fleet management, Cordon `L0–L3` capability bus + HITL bridge,
/// [`WorkdeckCopilot`], Waybook SOPs, and Weir OTA.
#[derive(Debug)]
pub struct WorkdeckState {
    demo_mode: bool,
    persistent: bool,
    workspace: Arc<RwLock<WorkspaceStore>>,
    runtime: Arc<PanelRuntime>,
    ops: Arc<RwLock<OpcOpsEngine>>,
    lan_drop: Arc<RwLock<LanDropHub>>,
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
        let persistent = config.data_dir.is_some();
        let mut ops = OpcOpsEngine::new(config.demo_mode)?;
        if persistent {
            ops.lock_writes();
        }
        let ops = Arc::new(RwLock::new(ops));
        let lan_drop = Arc::new(RwLock::new(LanDropHub::new(
            "Workdeck Workspace",
            ferry_proto::DEFAULT_PORT,
        )));

        let consent_authority = Arc::new(ConsentAuthority::generate());
        let audit_log = Arc::new(AuditLog::new());
        let mut registry =
            ActionRegistry::new(Arc::clone(&consent_authority), Arc::clone(&audit_log));
        register_default_actions(&mut registry, Arc::clone(&runtime))?;
        register_office_actions(&mut registry, Arc::clone(&workspace), Arc::clone(&runtime))?;
        register_ops_actions(&mut registry, Arc::clone(&ops))?;
        register_infra_actions(&mut registry, Arc::clone(&workspace))?;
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
            persistent,
            workspace,
            runtime,
            ops,
            lan_drop,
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

    /// Registers all 7 Workdeck infrastructure, domain DNS, and mail server Cordon actions
    /// (`L0–L3`, including `L3Forbidden` `infra.domain.delete_zone`) into `registry`, sharing
    /// this workspace store so external MCP agents can maintain infrastructure safely behind
    /// Cordon scopes and Ed25519 approval gates.
    pub fn register_infra_actions_into(
        &self,
        registry: &mut ActionRegistry,
    ) -> Result<(), WorkdeckError> {
        register_infra_actions(registry, Arc::clone(&self.workspace))
    }

    /// Returns a live snapshot of OPC hardware stock, work orders, serials, and project P&L.
    pub fn ops_overview(&self, currency: &str) -> Result<OpsOverview, WorkdeckError> {
        let guard = self
            .ops
            .read()
            .map_err(|_| WorkdeckError::Internal("ops lock poisoned".into()))?;
        guard.overview(currency)
    }

    /// Imports a KiCad / EDA CSV BOM into the OPC SKU catalog.
    pub fn ops_import_bom_csv(
        &self,
        bom_id: &str,
        product_sku: &str,
        revision: &str,
        csv_text: &str,
    ) -> Result<tallier_bom::BomSpec, WorkdeckError> {
        let mut guard = self
            .ops
            .write()
            .map_err(|_| WorkdeckError::Internal("ops lock poisoned".into()))?;
        guard.import_bom_csv(bom_id, product_sku, revision, csv_text)
    }

    /// Evaluate a batch without reserving stock, changing a budget or posting to the ledger.
    pub fn ops_assess_batch(
        &self,
        input: &ops::BatchInput,
    ) -> Result<ops::BatchAssessment, WorkdeckError> {
        self.ops
            .read()
            .map_err(|_| WorkdeckError::Internal("ops lock poisoned".into()))?
            .assess_batch(input)
    }

    /// Computes MRP-lite BOM shortages against live warehouse stock bins.
    pub fn ops_plan_shortages(
        &self,
        product_sku: &str,
        target_units: i64,
        currency: &str,
    ) -> Result<tallier_bom::ShortageReport, WorkdeckError> {
        let guard = self
            .ops
            .read()
            .map_err(|_| WorkdeckError::Internal("ops lock poisoned".into()))?;
        guard.plan_shortages(product_sku, target_units, currency)
    }

    /// Receives component inventory (and optional BOM expense) into the double-entry ledger.
    pub fn ops_receive_stock(
        &self,
        input: ReceiveStockInput,
    ) -> Result<tallier_core::JournalEntry, WorkdeckError> {
        let mut guard = self
            .ops
            .write()
            .map_err(|_| WorkdeckError::Internal("ops lock poisoned".into()))?;
        guard.receive_stock(input)
    }

    /// Posts a balanced double-entry journal entry into the immutable OPC ledger.
    pub fn ops_post_journal_entry(
        &self,
        draft: tallier_core::JournalDraft,
    ) -> Result<tallier_core::JournalEntry, WorkdeckError> {
        let mut guard = self
            .ops
            .write()
            .map_err(|_| WorkdeckError::Internal("ops lock poisoned".into()))?;
        guard.post_journal_entry(draft)
    }

    /// Computes real-time fixed-point P&L for `project_id` in `currency`.
    pub fn ops_project_pnl(
        &self,
        project_id: &str,
        currency: &str,
    ) -> Result<tallier_core::ProjectPnl, WorkdeckError> {
        let guard = self
            .ops
            .read()
            .map_err(|_| WorkdeckError::Internal("ops lock poisoned".into()))?;
        guard.project_pnl(project_id, currency)
    }

    /// Returns LocalSend v2 device metadata and TOFU-verified LAN peers.
    pub fn lan_drop_snapshot(&self) -> Result<LanDropSnapshot, WorkdeckError> {
        let mut guard = self
            .lan_drop
            .write()
            .map_err(|_| WorkdeckError::Internal("lan_drop lock poisoned".into()))?;
        Ok(guard.snapshot())
    }

    /// Registers or refreshes a LocalSend v2 LAN peer announcement.
    pub fn lan_drop_register_peer(
        &self,
        announcement: ferry_proto::DeviceAnnouncement,
        source_ip: Option<std::net::IpAddr>,
    ) -> Result<bool, WorkdeckError> {
        let mut guard = self
            .lan_drop
            .write()
            .map_err(|_| WorkdeckError::Internal("lan_drop lock poisoned".into()))?;
        guard.register_peer(announcement, source_ip)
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

    /// Returns OpenAI function-calling tool definitions for every `L0`/`L1`/`L2` Cordon action
    /// permitted by `ctx`, strictly excluding [`cordon_core::RiskTier::L3Forbidden`] actions.
    pub fn cordon_openai_tools_for(&self, ctx: &ExecutionContext) -> Vec<Value> {
        self.copilot().cordon_openai_tools_for(ctx)
    }

    /// Executes an LLM function tool call strictly through [`TauriCordonBridge::invoke`],
    /// returning `consent_required` (with [`PendingConsent`] + Workgraph approval card) on `L2`,
    /// `denied` on `L3` or missing scopes, and `completed` with audit linkage on `L0`/`L1`.
    pub async fn execute_llm_tool_call(
        &self,
        ctx: &ExecutionContext,
        action_name: &str,
        params: Value,
    ) -> Result<CopilotReply, WorkdeckError> {
        self.copilot()
            .execute_llm_tool_call(ctx, action_name, params)
            .await
    }

    /// Exports a complete JSON-serializable [`PersistedWorkspaceSnapshot`] for durable storage.
    pub fn export_snapshot(&self) -> Result<PersistedWorkspaceSnapshot, WorkdeckError> {
        self.with_snapshot(Ok)
    }

    /// Hold the same read locks until publishing finishes so an older export
    /// cannot overwrite a more recent committed version on disk.
    pub fn with_snapshot<T>(
        &self,
        publish: impl FnOnce(PersistedWorkspaceSnapshot) -> Result<T, WorkdeckError>,
    ) -> Result<T, WorkdeckError> {
        let ws = self
            .workspace
            .read()
            .map_err(|_| WorkdeckError::Internal("workspace lock poisoned".into()))?;
        let ops = self
            .ops
            .read()
            .map_err(|_| WorkdeckError::Internal("ops lock poisoned".into()))?;
        let mut snap = ws.to_snapshot();
        snap.operations = ops.snapshot()?;
        publish(snap)
    }

    /// Restores all domains together. A missing operations section is never treated as zero stock.
    pub fn restore_snapshot(
        &self,
        snapshot: PersistedWorkspaceSnapshot,
    ) -> Result<(), WorkdeckError> {
        self.install_snapshot(snapshot, |_| Ok(()))
    }

    /// Validate a candidate before storage and publish in memory only after the
    /// host has persisted it. All callers acquire workspace before operations.
    pub fn install_snapshot<T>(
        &self,
        mut snapshot: PersistedWorkspaceSnapshot,
        save: impl FnOnce(&PersistedWorkspaceSnapshot) -> Result<T, WorkdeckError>,
    ) -> Result<T, WorkdeckError> {
        let mut candidate = OpcOpsEngine::from_snapshot(std::mem::take(&mut snapshot.operations))?;
        if self.persistent {
            candidate.lock_writes();
        }
        snapshot.personal.interrupt()?;
        let restored = WorkspaceStore::from_snapshot(snapshot)?;
        let mut ws = self
            .workspace
            .write()
            .map_err(|_| WorkdeckError::Internal("workspace lock poisoned".into()))?;
        let mut ops = self
            .ops
            .write()
            .map_err(|_| WorkdeckError::Internal("ops lock poisoned".into()))?;
        let mut normalized = restored.to_snapshot();
        normalized.operations = candidate.snapshot()?;
        let result = save(&normalized)?;
        *ws = restored;
        *ops = candidate;
        Ok(result)
    }

    /// Hot-swaps the complete workspace state atomically from a [`PersistedWorkspaceSnapshot`].
    pub fn restore_from_snapshot(
        &self,
        snapshot: PersistedWorkspaceSnapshot,
    ) -> Result<(), WorkdeckError> {
        self.restore_snapshot(snapshot)
    }

    /// Captures a live [`WorkspaceMetricsSnapshot`] across workspace entities, panels,
    /// webhooks, and the Cordon SHA-256 audit log.
    pub fn metrics_snapshot(&self) -> Result<WorkspaceMetricsSnapshot, WorkdeckError> {
        let (
            users,
            departments,
            channels,
            messages,
            documents,
            tasks,
            approvals,
            calendar_events,
            incoming_webhooks,
            outgoing_webhooks,
            mail_messages,
            drive_files,
            managed_servers,
            managed_domains,
        ) = {
            let ws = self
                .workspace
                .read()
                .map_err(|_| WorkdeckError::Internal("workspace lock poisoned".into()))?;
            (
                ws.user_count(),
                ws.department_count(),
                ws.channel_count(),
                ws.message_count(),
                ws.document_count(),
                ws.task_count(),
                ws.approval_count(),
                ws.calendar_event_count(),
                ws.incoming_webhook_count(),
                ws.outgoing_webhook_count(),
                ws.mail_message_count(),
                ws.drive_file_count(),
                ws.managed_server_count(),
                ws.managed_domain_count(),
            )
        };
        let panels = self.runtime.list_panels()?;
        let panels_total = panels.len();
        let panels_online = panels.iter().filter(|p| p.online).count();
        let audit_entries = self.audit_log.len()?;

        Ok(WorkspaceMetricsSnapshot {
            users,
            departments,
            channels,
            messages,
            documents,
            tasks,
            approvals,
            calendar_events,
            panels_total,
            panels_online,
            incoming_webhooks,
            outgoing_webhooks,
            audit_entries,
            mail_messages,
            drive_files,
            managed_servers,
            managed_domains,
        })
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
            mail_message_count,
            drive_file_count,
            managed_server_count,
            managed_domain_count,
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
                ws.mail_message_count(),
                ws.drive_file_count(),
                ws.managed_server_count(),
                ws.managed_domain_count(),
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
            mail_message_count,
            drive_file_count,
            managed_server_count,
            managed_domain_count,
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

    /// Registers a new user directly without an invite token (for domain-allowlist or open
    /// email-verified self-registration).
    pub fn register_user_direct(
        &self,
        email: String,
        display_name: String,
        password_hash: String,
        role: UserRole,
        department_id: Option<String>,
    ) -> Result<UserAccount, WorkdeckError> {
        let mut ws = self
            .workspace
            .write()
            .map_err(|_| WorkdeckError::Internal("workspace lock poisoned".into()))?;
        ws.register_user_direct(email, display_name, password_hash, role, department_id)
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

    /// Resolves a [`UserAccount`] by external OIDC `sub` identifier.
    pub fn find_user_by_oidc_subject(
        &self,
        subject: &str,
    ) -> Result<Option<UserAccount>, WorkdeckError> {
        let ws = self
            .workspace
            .read()
            .map_err(|_| WorkdeckError::Internal("workspace lock poisoned".into()))?;
        Ok(ws.find_user_by_oidc_subject(subject))
    }

    /// Enables TOTP 2FA on `user_id` with its Base32 secret and hashed recovery codes.
    pub fn set_user_totp(
        &self,
        user_id: &str,
        secret_b32: String,
        recovery_hashes: Vec<String>,
    ) -> Result<PublicUserView, WorkdeckError> {
        let mut ws = self
            .workspace
            .write()
            .map_err(|_| WorkdeckError::Internal("workspace lock poisoned".into()))?;
        ws.set_user_totp(user_id, secret_b32, recovery_hashes)
    }

    /// Disables TOTP 2FA on `user_id` and clears its stored secret and recovery hashes.
    pub fn disable_user_totp(&self, user_id: &str) -> Result<PublicUserView, WorkdeckError> {
        let mut ws = self
            .workspace
            .write()
            .map_err(|_| WorkdeckError::Internal("workspace lock poisoned".into()))?;
        ws.disable_user_totp(user_id)
    }

    /// Replaces a user's remaining TOTP recovery hashes after one code is consumed.
    pub fn consume_user_recovery_hash(
        &self,
        user_id: &str,
        remaining_hashes: Vec<String>,
    ) -> Result<PublicUserView, WorkdeckError> {
        let mut ws = self
            .workspace
            .write()
            .map_err(|_| WorkdeckError::Internal("workspace lock poisoned".into()))?;
        ws.consume_user_recovery_hash(user_id, remaining_hashes)
    }

    /// Links an existing user account or auto-provisions a new active [`UserAccount`] from
    /// verified OpenID Connect claims, mapping `config.admin_groups` to [`UserRole::Admin`].
    pub fn provision_or_link_oidc_user(
        &self,
        subject: &str,
        email: &str,
        display_name: &str,
        groups: &[String],
        config: &OidcProviderConfig,
    ) -> Result<UserAccount, WorkdeckError> {
        let mut ws = self
            .workspace
            .write()
            .map_err(|_| WorkdeckError::Internal("workspace lock poisoned".into()))?;
        ws.provision_or_link_oidc_user(subject, email, display_name, groups, config)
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

    /// Returns a cursor-paginated chronological page of workspace messages together with
    /// `next_cursor` (the oldest returned message ID when older messages remain).
    pub fn list_messages_paginated(
        &self,
        channel_id: Option<&str>,
        before_id: Option<&str>,
        limit: usize,
        top_level_only: bool,
    ) -> Result<(Vec<ChatMessage>, Option<String>), WorkdeckError> {
        let ws = self
            .workspace
            .read()
            .map_err(|_| WorkdeckError::Internal("workspace lock poisoned".into()))?;
        ws.list_messages_paginated(channel_id, before_id, limit, top_level_only)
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

    /// Marks `message_id` as read by `user_id` and returns the updated sorted reader list.
    pub fn mark_message_read(
        &self,
        message_id: &str,
        user_id: &str,
    ) -> Result<Vec<String>, WorkdeckError> {
        let mut ws = self
            .workspace
            .write()
            .map_err(|_| WorkdeckError::Internal("workspace lock poisoned".into()))?;
        ws.mark_message_read(message_id, user_id)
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

    /// Exports all scheduled workspace calendar events as an RFC 5545 `VCALENDAR` (`.ics`) payload.
    pub fn export_calendar_ics(&self) -> Result<String, WorkdeckError> {
        let ws = self
            .workspace
            .read()
            .map_err(|_| WorkdeckError::Internal("workspace lock poisoned".into()))?;
        let events = ws.list_calendar_events(None, None, None);
        Ok(export_calendar_ics(&events))
    }

    /// Aggregates owner-scoped actionable unread notifications across OA approvals,
    /// due personal reminders, pending `L1/L2` agent consents, unread owner mailbox
    /// messages, and unread `@mentions` in channels visible to `owner`.
    pub fn list_notifications(
        &self,
        owner: &str,
        now: DateTime<Utc>,
    ) -> Result<NotificationFeed, WorkdeckError> {
        let ws = self
            .workspace
            .read()
            .map_err(|_| WorkdeckError::Internal("workspace lock poisoned".into()))?;
        Ok(ws.list_notifications(owner, now))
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
    // Enterprise Webhook Bots (Incoming & Outgoing)
    // -------------------------------------------------------------------------

    /// Registers a new incoming webhook bot, returning its raw token once.
    pub fn create_incoming_webhook(
        &self,
        name: String,
        channel_id: String,
        created_by: String,
        with_signing_secret: bool,
    ) -> Result<CreatedIncomingWebhook, WorkdeckError> {
        let mut ws = self
            .workspace
            .write()
            .map_err(|_| WorkdeckError::Internal("workspace lock poisoned".into()))?;
        ws.create_incoming_webhook(name, channel_id, created_by, with_signing_secret)
    }

    /// Lists all incoming webhook bots as secret-free public views.
    pub fn list_incoming_webhooks(&self) -> Result<Vec<PublicIncomingWebhookView>, WorkdeckError> {
        let ws = self
            .workspace
            .read()
            .map_err(|_| WorkdeckError::Internal("workspace lock poisoned".into()))?;
        Ok(ws.list_incoming_webhooks())
    }

    /// Revokes (deactivates) an incoming webhook bot by ID.
    pub fn revoke_incoming_webhook(
        &self,
        webhook_id: &str,
    ) -> Result<PublicIncomingWebhookView, WorkdeckError> {
        let mut ws = self
            .workspace
            .write()
            .map_err(|_| WorkdeckError::Internal("workspace lock poisoned".into()))?;
        ws.revoke_incoming_webhook(webhook_id)
    }

    /// Permanently deletes an incoming webhook bot by ID.
    pub fn delete_incoming_webhook(
        &self,
        webhook_id: &str,
    ) -> Result<PublicIncomingWebhookView, WorkdeckError> {
        let mut ws = self
            .workspace
            .write()
            .map_err(|_| WorkdeckError::Internal("workspace lock poisoned".into()))?;
        ws.delete_incoming_webhook(webhook_id)
    }

    /// Authenticates an incoming webhook token via constant-time SHA-256 comparison.
    pub fn authenticate_incoming_webhook(
        &self,
        raw_token: &str,
    ) -> Result<IncomingWebhook, WorkdeckError> {
        let mut ws = self
            .workspace
            .write()
            .map_err(|_| WorkdeckError::Internal("workspace lock poisoned".into()))?;
        ws.authenticate_incoming_webhook(raw_token)
    }

    /// Authenticates an incoming webhook request (SHA-256 token + optional HMAC-SHA256 signature).
    pub fn authenticate_incoming_webhook_request(
        &self,
        raw_token: &str,
        raw_body: &[u8],
        signature_header: Option<&str>,
    ) -> Result<IncomingWebhook, WorkdeckError> {
        let mut ws = self
            .workspace
            .write()
            .map_err(|_| WorkdeckError::Internal("workspace lock poisoned".into()))?;
        ws.authenticate_incoming_webhook_request(raw_token, raw_body, signature_header)
    }

    /// Registers a new outgoing webhook subscription with SSRF URL validation.
    pub fn create_outgoing_webhook(
        &self,
        name: String,
        url: String,
        events: Vec<String>,
        created_by: String,
        allow_local_dev: bool,
    ) -> Result<CreatedOutgoingWebhook, WorkdeckError> {
        let mut ws = self
            .workspace
            .write()
            .map_err(|_| WorkdeckError::Internal("workspace lock poisoned".into()))?;
        ws.create_outgoing_webhook(name, url, events, created_by, allow_local_dev)
    }

    /// Lists all outgoing webhook subscriptions as secret-free public views.
    pub fn list_outgoing_webhooks(&self) -> Result<Vec<PublicOutgoingWebhookView>, WorkdeckError> {
        let ws = self
            .workspace
            .read()
            .map_err(|_| WorkdeckError::Internal("workspace lock poisoned".into()))?;
        Ok(ws.list_outgoing_webhooks())
    }

    /// Deletes an outgoing webhook subscription by ID.
    pub fn delete_outgoing_webhook(
        &self,
        webhook_id: &str,
    ) -> Result<PublicOutgoingWebhookView, WorkdeckError> {
        let mut ws = self
            .workspace
            .write()
            .map_err(|_| WorkdeckError::Internal("workspace lock poisoned".into()))?;
        ws.delete_outgoing_webhook(webhook_id)
    }

    /// Sets an outgoing webhook subscription's active flag.
    pub fn set_outgoing_webhook_active(
        &self,
        webhook_id: &str,
        active: bool,
    ) -> Result<PublicOutgoingWebhookView, WorkdeckError> {
        let mut ws = self
            .workspace
            .write()
            .map_err(|_| WorkdeckError::Internal("workspace lock poisoned".into()))?;
        ws.set_outgoing_webhook_active(webhook_id, active)
    }

    /// Toggles an outgoing webhook subscription's active flag.
    pub fn toggle_outgoing_webhook(
        &self,
        webhook_id: &str,
    ) -> Result<PublicOutgoingWebhookView, WorkdeckError> {
        let mut ws = self
            .workspace
            .write()
            .map_err(|_| WorkdeckError::Internal("workspace lock poisoned".into()))?;
        ws.toggle_outgoing_webhook(webhook_id)
    }

    /// Lists active outgoing webhook subscriptions matching `event_type`.
    pub fn matching_outgoing_webhooks(
        &self,
        event_type: &str,
    ) -> Result<Vec<OutgoingWebhook>, WorkdeckError> {
        let ws = self
            .workspace
            .read()
            .map_err(|_| WorkdeckError::Internal("workspace lock poisoned".into()))?;
        Ok(ws.matching_outgoing_webhooks(event_type))
    }

    /// Records a bounded outgoing webhook delivery attempt (max 100 entries).
    pub fn record_webhook_delivery(
        &self,
        record: WebhookDeliveryRecord,
    ) -> Result<(), WorkdeckError> {
        let mut ws = self
            .workspace
            .write()
            .map_err(|_| WorkdeckError::Internal("workspace lock poisoned".into()))?;
        ws.record_webhook_delivery(record);
        Ok(())
    }

    /// Lists recorded outgoing webhook deliveries, optionally filtered by `webhook_id`.
    pub fn list_webhook_deliveries(
        &self,
        webhook_id: Option<&str>,
    ) -> Result<Vec<WebhookDeliveryRecord>, WorkdeckError> {
        let ws = self
            .workspace
            .read()
            .map_err(|_| WorkdeckError::Internal("workspace lock poisoned".into()))?;
        Ok(ws.list_webhook_deliveries(webhook_id))
    }

    // -------------------------------------------------------------------------
    // Admin Integrations: LLM Provider & OIDC SSO Configuration
    // -------------------------------------------------------------------------

    /// Returns the internal [`LlmProviderConfig`] for server-side LLM calls.
    pub fn llm_config(&self) -> Result<LlmProviderConfig, WorkdeckError> {
        let ws = self
            .workspace
            .read()
            .map_err(|_| WorkdeckError::Internal("workspace lock poisoned".into()))?;
        Ok(ws.llm_config())
    }

    /// Returns the secret-free [`PublicLlmConfigView`].
    pub fn public_llm_config(&self) -> Result<PublicLlmConfigView, WorkdeckError> {
        let ws = self
            .workspace
            .read()
            .map_err(|_| WorkdeckError::Internal("workspace lock poisoned".into()))?;
        Ok(ws.public_llm_config())
    }

    /// Validates and persists the workspace [`LlmProviderConfig`].
    pub fn set_llm_config(
        &self,
        config: LlmProviderConfig,
    ) -> Result<PublicLlmConfigView, WorkdeckError> {
        let mut ws = self
            .workspace
            .write()
            .map_err(|_| WorkdeckError::Internal("workspace lock poisoned".into()))?;
        ws.set_llm_config(config)
    }

    /// Rotate a server-managed provider binding without serializing credentials
    /// into the shared workspace. A failing save leaves the previous binding live.
    pub fn bind_llm(
        &self,
        config: LlmProviderConfig,
        binding: Option<Uuid>,
        save: impl FnOnce(&PersistedWorkspaceSnapshot) -> Result<(), WorkdeckError>,
    ) -> Result<(PublicLlmConfigView, Option<Uuid>), WorkdeckError> {
        validate_llm_config(&config)?;
        if binding.is_some() != config.api_key.is_some() {
            return Err(WorkdeckError::InvalidInput(
                "invalid local model binding".into(),
            ));
        }
        let mut ws = self
            .workspace
            .write()
            .map_err(|_| WorkdeckError::Internal("workspace lock poisoned".into()))?;
        let ops = self
            .ops
            .read()
            .map_err(|_| WorkdeckError::Internal("ops lock poisoned".into()))?;
        let mut candidate = ws.to_snapshot();
        candidate.llm_config = LlmProviderConfig {
            api_key: None,
            ..config.clone()
        };
        candidate.llm_binding = binding;
        candidate.operations = ops.snapshot()?;
        save(&candidate)?;
        let old = ws.llm_binding;
        let public = ws.set_llm_config(config)?;
        ws.llm_binding = binding;
        Ok((public, old))
    }

    /// Returns the internal [`OidcProviderConfig`] for server-side OIDC exchanges.
    pub fn oidc_config(&self) -> Result<OidcProviderConfig, WorkdeckError> {
        let ws = self
            .workspace
            .read()
            .map_err(|_| WorkdeckError::Internal("workspace lock poisoned".into()))?;
        Ok(ws.oidc_config())
    }

    /// Returns the secret-free [`PublicOidcConfigView`].
    pub fn public_oidc_config(&self) -> Result<PublicOidcConfigView, WorkdeckError> {
        let ws = self
            .workspace
            .read()
            .map_err(|_| WorkdeckError::Internal("workspace lock poisoned".into()))?;
        Ok(ws.public_oidc_config())
    }

    /// Validates and persists the workspace [`OidcProviderConfig`].
    pub fn set_oidc_config(
        &self,
        config: OidcProviderConfig,
    ) -> Result<PublicOidcConfigView, WorkdeckError> {
        let mut ws = self
            .workspace
            .write()
            .map_err(|_| WorkdeckError::Internal("workspace lock poisoned".into()))?;
        ws.set_oidc_config(config)
    }

    /// Returns the workspace [`RegistrationPolicyConfig`].
    pub fn registration_policy(&self) -> Result<RegistrationPolicyConfig, WorkdeckError> {
        let ws = self
            .workspace
            .read()
            .map_err(|_| WorkdeckError::Internal("workspace lock poisoned".into()))?;
        Ok(ws.registration_policy())
    }

    /// Validates and persists the workspace [`RegistrationPolicyConfig`].
    pub fn set_registration_policy(
        &self,
        config: RegistrationPolicyConfig,
    ) -> Result<RegistrationPolicyConfig, WorkdeckError> {
        let mut ws = self
            .workspace
            .write()
            .map_err(|_| WorkdeckError::Internal("workspace lock poisoned".into()))?;
        ws.set_registration_policy(config)
    }

    /// Returns the secret-free [`PublicOrgDefaultsView`] for API responses.
    pub fn org_defaults_public(&self) -> Result<PublicOrgDefaultsView, WorkdeckError> {
        let ws = self
            .workspace
            .read()
            .map_err(|_| WorkdeckError::Internal("workspace lock poisoned".into()))?;
        Ok(ws.public_org_defaults())
    }

    /// Returns the internal [`OrgDefaultsConfig`] (server runtime only; may contain
    /// a server-side `default_model.api_key` — never serialize directly over HTTP).
    pub fn org_defaults_internal(&self) -> Result<OrgDefaultsConfig, WorkdeckError> {
        let ws = self
            .workspace
            .read()
            .map_err(|_| WorkdeckError::Internal("workspace lock poisoned".into()))?;
        Ok(ws.org_defaults())
    }

    /// Enforces Admin/Owner authorization, validates and updates organization defaults
    /// (preserving or clearing `default_model.api_key` safely), and records a tamper-evident
    /// Cordon [`AuditLog`] entry without including any secret material.
    pub fn update_org_defaults(
        &self,
        actor_id: &str,
        update: OrgDefaultsUpdate,
    ) -> Result<PublicOrgDefaultsView, WorkdeckError> {
        let (public, audit_event) = {
            let mut ws = self
                .workspace
                .write()
                .map_err(|_| WorkdeckError::Internal("workspace lock poisoned".into()))?;
            ws.update_org_defaults(actor_id, update)?
        };
        let _ = self.audit_log.record_event(audit_event)?;
        Ok(public)
    }

    // -------------------------------------------------------------------------
    // Enterprise Webmail & Workspace Bridges
    // -------------------------------------------------------------------------

    /// Lists enterprise mail messages owned by `user_id`, sorted newest first.
    pub fn list_mail(
        &self,
        user_id: &str,
        folder: Option<MailFolder>,
        starred_only: bool,
        unread_only: bool,
        query: Option<&str>,
    ) -> Result<Vec<MailMessage>, WorkdeckError> {
        let ws = self
            .workspace
            .read()
            .map_err(|_| WorkdeckError::Internal("workspace lock poisoned".into()))?;
        Ok(ws.list_mail(user_id, folder, starred_only, unread_only, query))
    }

    /// Retrieves a single [`MailMessage`] owned by `user_id`.
    pub fn get_mail(&self, user_id: &str, mail_id: &str) -> Result<MailMessage, WorkdeckError> {
        let ws = self
            .workspace
            .read()
            .map_err(|_| WorkdeckError::Internal("workspace lock poisoned".into()))?;
        ws.get_mail(user_id, mail_id)
    }

    /// Counts unread Inbox mail messages for `user_id`.
    pub fn unread_mail_count(&self, user_id: &str) -> Result<usize, WorkdeckError> {
        let ws = self
            .workspace
            .read()
            .map_err(|_| WorkdeckError::Internal("workspace lock poisoned".into()))?;
        Ok(ws.unread_mail_count(user_id))
    }

    /// Saves or updates a draft message in `user_id`'s [`MailFolder::Drafts`] folder.
    pub fn save_mail_draft(
        &self,
        user_id: &str,
        from_address: &str,
        from_name: &str,
        input: SendMailInput,
    ) -> Result<MailMessage, WorkdeckError> {
        let mut ws = self
            .workspace
            .write()
            .map_err(|_| WorkdeckError::Internal("workspace lock poisoned".into()))?;
        ws.save_mail_draft(user_id, from_address, from_name, input)
    }

    /// Sends an email internally to active workspace recipients and returns
    /// `(sent_message, external_recipients)` for optional outbound SMTP relay.
    pub fn send_mail(
        &self,
        sender_user_id: &str,
        from_address: &str,
        from_name: &str,
        input: SendMailInput,
    ) -> Result<(MailMessage, Vec<String>), WorkdeckError> {
        let mut ws = self
            .workspace
            .write()
            .map_err(|_| WorkdeckError::Internal("workspace lock poisoned".into()))?;
        ws.send_mail(sender_user_id, from_address, from_name, input)
    }

    /// Validates and delivers an inbound enterprise email into matching active local recipient
    /// mailboxes, deduplicating per recipient by `message_id`, preserving conversation threads
    /// via `in_reply_to`, and recording a hash-chained Cordon audit entry.
    pub fn deliver_inbound_mail(
        &self,
        input: InboundMailInput,
    ) -> Result<Vec<MailMessage>, WorkdeckError> {
        let audit_from = input.from_address.trim().to_ascii_lowercase();
        let audit_message_id = input.message_id.clone();
        let delivered = {
            let mut ws = self
                .workspace
                .write()
                .map_err(|_| WorkdeckError::Internal("workspace lock poisoned".into()))?;
            ws.deliver_inbound_mail(input)?
        };

        let recipient_ids: Vec<&str> = delivered
            .iter()
            .map(|msg| msg.owner_user_id.as_str())
            .collect();
        let params_digest = canonical_json_digest(&serde_json::json!({
            "from_address": audit_from,
            "message_id": audit_message_id,
            "delivered_count": delivered.len(),
            "recipient_user_ids": recipient_ids,
        }))?;
        let principal_id = delivered
            .first()
            .map(|m| m.from_address.clone())
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| {
                if audit_from.is_empty() {
                    "mail-inbound".to_string()
                } else {
                    audit_from
                }
            });
        let _ = self.audit_log.record_event(AuditEvent {
            principal_id,
            agent_id: Some("mail-inbound-gateway".into()),
            action: "office.mail.deliver_inbound".into(),
            risk_tier: Some(RiskTier::L1ReversibleDraft),
            params_digest,
            consent_nonce: None,
            outcome: AuditOutcome::Allowed,
        })?;

        Ok(delivered)
    }

    /// Delivers a system-generated email (verification codes, password resets, or `.ics` invites).
    pub fn deliver_system_mail(
        &self,
        recipient_user_id: Option<&str>,
        from_address: &str,
        to_address: &str,
        subject: &str,
        body: &str,
        ics_content: Option<String>,
    ) -> Result<MailMessage, WorkdeckError> {
        let mut ws = self
            .workspace
            .write()
            .map_err(|_| WorkdeckError::Internal("workspace lock poisoned".into()))?;
        Ok(ws.deliver_system_mail(
            recipient_user_id,
            from_address,
            to_address,
            subject,
            body,
            ics_content,
        ))
    }

    /// Updates read, starred, or folder flags on a mail message owned by `user_id`.
    pub fn update_mail_flags(
        &self,
        user_id: &str,
        mail_id: &str,
        read: Option<bool>,
        starred: Option<bool>,
        folder: Option<MailFolder>,
    ) -> Result<MailMessage, WorkdeckError> {
        let mut ws = self
            .workspace
            .write()
            .map_err(|_| WorkdeckError::Internal("workspace lock poisoned".into()))?;
        ws.update_mail_flags(user_id, mail_id, read, starred, folder)
    }

    /// Moves a mail message to Trash (`Ok(false)`) or permanently deletes it if already in Trash (`Ok(true)`).
    pub fn delete_mail(&self, user_id: &str, mail_id: &str) -> Result<bool, WorkdeckError> {
        let mut ws = self
            .workspace
            .write()
            .map_err(|_| WorkdeckError::Internal("workspace lock poisoned".into()))?;
        ws.delete_mail(user_id, mail_id)
    }

    /// Updates the transport delivery mode and status text on `mail_id`.
    pub fn update_mail_delivery_status(
        &self,
        mail_id: &str,
        mode: MailDeliveryMode,
        status: String,
    ) -> Result<(), WorkdeckError> {
        let mut ws = self
            .workspace
            .write()
            .map_err(|_| WorkdeckError::Internal("workspace lock poisoned".into()))?;
        ws.update_mail_delivery_status(mail_id, mode, status);
        Ok(())
    }

    /// Converts an email owned by `user_id` into a Kanban [`TaskItem`] referencing
    /// `workgraph://mail/<id>` and sets `linked_task_id` on the source email.
    pub fn mail_to_task(&self, user_id: &str, mail_id: &str) -> Result<TaskItem, WorkdeckError> {
        let mut ws = self
            .workspace
            .write()
            .map_err(|_| WorkdeckError::Internal("workspace lock poisoned".into()))?;
        ws.mail_to_task(user_id, mail_id)
    }

    /// Forwards an email owned by `user_id` into a team messenger channel.
    pub fn forward_mail_to_channel(
        &self,
        user_id: &str,
        mail_id: &str,
        channel_id: &str,
    ) -> Result<ChannelMessage, WorkdeckError> {
        let mut ws = self
            .workspace
            .write()
            .map_err(|_| WorkdeckError::Internal("workspace lock poisoned".into()))?;
        ws.forward_mail_to_channel(user_id, mail_id, channel_id)
    }

    // -------------------------------------------------------------------------
    // Shared Team Drive
    // -------------------------------------------------------------------------

    /// Creates a new Shared Team Drive folder.
    pub fn create_drive_folder(
        &self,
        name: String,
        parent_id: Option<String>,
        scope: DriveScope,
        department_id: Option<String>,
        owner_id: String,
    ) -> Result<DriveFolder, WorkdeckError> {
        let mut ws = self
            .workspace
            .write()
            .map_err(|_| WorkdeckError::Internal("workspace lock poisoned".into()))?;
        ws.create_drive_folder(name, parent_id, scope, department_id, owner_id)
    }

    /// Lists Shared Team Drive folders optionally filtered by scope and/or parent folder.
    pub fn list_drive_folders(
        &self,
        scope: Option<DriveScope>,
        parent_id: Option<&str>,
    ) -> Result<Vec<DriveFolder>, WorkdeckError> {
        let ws = self
            .workspace
            .read()
            .map_err(|_| WorkdeckError::Internal("workspace lock poisoned".into()))?;
        Ok(ws.list_drive_folders(scope, parent_id))
    }

    /// Renames a Shared Team Drive folder after validating `1..=120` printable characters
    /// and enforcing active member/owner permissions, recording a Cordon SHA-256 audit entry
    /// atomically (rolling back the rename if audit recording fails).
    pub fn rename_drive_folder(
        &self,
        actor_id: &str,
        folder_id: &str,
        new_name: String,
    ) -> Result<DriveFolder, WorkdeckError> {
        let mut ws = self
            .workspace
            .write()
            .map_err(|_| WorkdeckError::Internal("workspace lock poisoned".into()))?;
        let (updated, previous_name, principal_id) =
            ws.rename_drive_folder(actor_id, folder_id, new_name)?;
        let params_digest = match canonical_json_digest(&serde_json::json!({
            "folder_id": updated.id,
            "previous_name": previous_name,
            "new_name": updated.name,
            "scope": updated.scope,
        })) {
            Ok(digest) => digest,
            Err(err) => {
                ws.rollback_drive_folder_name(&updated.id, previous_name);
                return Err(err.into());
            }
        };
        if let Err(err) = self.audit_log.record_event(AuditEvent {
            principal_id,
            agent_id: None,
            action: "office.drive.folder.rename".into(),
            risk_tier: Some(RiskTier::L1ReversibleDraft),
            params_digest,
            consent_nonce: None,
            outcome: AuditOutcome::Allowed,
        }) {
            ws.rollback_drive_folder_name(&updated.id, previous_name);
            return Err(err.into());
        }
        Ok(updated)
    }

    /// Deletes an empty Shared Team Drive folder.
    pub fn delete_drive_folder(&self, folder_id: &str) -> Result<DriveFolder, WorkdeckError> {
        let mut ws = self
            .workspace
            .write()
            .map_err(|_| WorkdeckError::Internal("workspace lock poisoned".into()))?;
        ws.delete_drive_folder(folder_id)
    }

    /// Adds a file entry inside a Shared Team Drive folder.
    pub fn add_drive_file(&self, input: AddDriveFileInput) -> Result<DriveFile, WorkdeckError> {
        let mut ws = self
            .workspace
            .write()
            .map_err(|_| WorkdeckError::Internal("workspace lock poisoned".into()))?;
        ws.add_drive_file(input)
    }

    /// Lists Shared Team Drive files optionally filtered by folder and substring query.
    pub fn list_drive_files(
        &self,
        folder_id: Option<&str>,
        query: Option<&str>,
    ) -> Result<Vec<DriveFile>, WorkdeckError> {
        let ws = self
            .workspace
            .read()
            .map_err(|_| WorkdeckError::Internal("workspace lock poisoned".into()))?;
        Ok(ws.list_drive_files(folder_id, query))
    }

    /// Retrieves a Shared Team Drive file by ID.
    pub fn get_drive_file(&self, file_id: &str) -> Result<DriveFile, WorkdeckError> {
        let ws = self
            .workspace
            .read()
            .map_err(|_| WorkdeckError::Internal("workspace lock poisoned".into()))?;
        ws.get_drive_file(file_id)
    }

    /// Moves a Shared Team Drive file into `target_folder_id`.
    pub fn move_drive_file(
        &self,
        file_id: &str,
        target_folder_id: &str,
    ) -> Result<DriveFile, WorkdeckError> {
        let mut ws = self
            .workspace
            .write()
            .map_err(|_| WorkdeckError::Internal("workspace lock poisoned".into()))?;
        ws.move_drive_file(file_id, target_folder_id)
    }

    /// Edit one file without replacing other domains from a stale snapshot.
    pub fn describe_drive_file(
        &self,
        id: &str,
        description: String,
    ) -> Result<DriveFile, WorkdeckError> {
        self.workspace
            .write()
            .map_err(|_| WorkdeckError::Internal("workspace lock poisoned".into()))?
            .describe_drive_file(id, description)
    }

    /// Deletes a Shared Team Drive file entry.
    pub fn delete_drive_file(&self, file_id: &str) -> Result<DriveFile, WorkdeckError> {
        let mut ws = self
            .workspace
            .write()
            .map_err(|_| WorkdeckError::Internal("workspace lock poisoned".into()))?;
        ws.delete_drive_file(file_id)
    }

    /// Increments the download counter on `file_id`.
    pub fn increment_drive_file_download(&self, file_id: &str) -> Result<DriveFile, WorkdeckError> {
        let mut ws = self
            .workspace
            .write()
            .map_err(|_| WorkdeckError::Internal("workspace lock poisoned".into()))?;
        ws.increment_drive_file_download(file_id)
    }

    // -------------------------------------------------------------------------
    // In-App Server, Domain & Mail Server Management
    // -------------------------------------------------------------------------

    /// Lists all managed servers as secret-free public views.
    pub fn list_managed_servers(&self) -> Result<Vec<PublicManagedServerView>, WorkdeckError> {
        let ws = self
            .workspace
            .read()
            .map_err(|_| WorkdeckError::Internal("workspace lock poisoned".into()))?;
        Ok(ws.list_managed_servers())
    }

    /// Returns raw internal managed server records (server-side health/hook operations only).
    pub fn managed_servers_raw(&self) -> Result<Vec<ManagedServer>, WorkdeckError> {
        let ws = self
            .workspace
            .read()
            .map_err(|_| WorkdeckError::Internal("workspace lock poisoned".into()))?;
        Ok(ws.managed_servers_raw())
    }

    /// Resolves a managed server by ID, name, or host.
    pub fn get_managed_server(
        &self,
        id_or_name: &str,
    ) -> Result<Option<ManagedServer>, WorkdeckError> {
        let ws = self
            .workspace
            .read()
            .map_err(|_| WorkdeckError::Internal("workspace lock poisoned".into()))?;
        Ok(ws.get_managed_server(id_or_name))
    }

    /// Creates or updates a managed server.
    pub fn upsert_managed_server(
        &self,
        input: UpsertManagedServerInput,
    ) -> Result<PublicManagedServerView, WorkdeckError> {
        let mut ws = self
            .workspace
            .write()
            .map_err(|_| WorkdeckError::Internal("workspace lock poisoned".into()))?;
        ws.upsert_managed_server(input)
    }

    /// Deletes a managed server by ID.
    pub fn delete_managed_server(
        &self,
        id: &str,
    ) -> Result<PublicManagedServerView, WorkdeckError> {
        let mut ws = self
            .workspace
            .write()
            .map_err(|_| WorkdeckError::Internal("workspace lock poisoned".into()))?;
        ws.delete_managed_server(id)
    }

    /// Records health check telemetry for a managed server.
    pub fn record_server_health(
        &self,
        id: &str,
        status: ServerHealthStatus,
        latency_ms: Option<u64>,
        message: String,
    ) -> Result<PublicManagedServerView, WorkdeckError> {
        let mut ws = self
            .workspace
            .write()
            .map_err(|_| WorkdeckError::Internal("workspace lock poisoned".into()))?;
        ws.record_server_health(id, status, latency_ms, message)
    }

    /// Lists all managed domains as secret-free public views.
    pub fn list_managed_domains(&self) -> Result<Vec<PublicManagedDomainView>, WorkdeckError> {
        let ws = self
            .workspace
            .read()
            .map_err(|_| WorkdeckError::Internal("workspace lock poisoned".into()))?;
        Ok(ws.list_managed_domains())
    }

    /// Returns raw internal managed domain records (server-side DNS provider API calls only).
    pub fn managed_domains_raw(&self) -> Result<Vec<ManagedDomain>, WorkdeckError> {
        let ws = self
            .workspace
            .read()
            .map_err(|_| WorkdeckError::Internal("workspace lock poisoned".into()))?;
        Ok(ws.managed_domains_raw())
    }

    /// Resolves a managed domain by ID or domain name.
    pub fn get_managed_domain(
        &self,
        id_or_name: &str,
    ) -> Result<Option<ManagedDomain>, WorkdeckError> {
        let ws = self
            .workspace
            .read()
            .map_err(|_| WorkdeckError::Internal("workspace lock poisoned".into()))?;
        Ok(ws.get_managed_domain(id_or_name))
    }

    /// Creates or updates a managed domain.
    pub fn upsert_managed_domain(
        &self,
        input: UpsertManagedDomainInput,
    ) -> Result<PublicManagedDomainView, WorkdeckError> {
        let mut ws = self
            .workspace
            .write()
            .map_err(|_| WorkdeckError::Internal("workspace lock poisoned".into()))?;
        ws.upsert_managed_domain(input)
    }

    /// Deletes a managed domain by ID or name.
    pub fn delete_managed_domain(
        &self,
        id_or_name: &str,
    ) -> Result<PublicManagedDomainView, WorkdeckError> {
        let mut ws = self
            .workspace
            .write()
            .map_err(|_| WorkdeckError::Internal("workspace lock poisoned".into()))?;
        ws.delete_managed_domain(id_or_name)
    }

    /// Audits a managed domain's DNS records and stores `last_audit`.
    pub fn audit_managed_domain(&self, id_or_name: &str) -> Result<DomainDnsAudit, WorkdeckError> {
        let mut ws = self
            .workspace
            .write()
            .map_err(|_| WorkdeckError::Internal("workspace lock poisoned".into()))?;
        ws.audit_managed_domain(id_or_name)
    }

    /// Reconciles missing Web/MX/SPF/DKIM/DMARC records on a managed domain.
    pub fn apply_managed_domain_dns(
        &self,
        id_or_name: &str,
    ) -> Result<(DomainDnsAudit, Vec<DnsRecordSpec>), WorkdeckError> {
        let mut ws = self
            .workspace
            .write()
            .map_err(|_| WorkdeckError::Internal("workspace lock poisoned".into()))?;
        ws.apply_managed_domain_dns(id_or_name)
    }

    /// Rotates DKIM selector and keypair on a managed domain.
    pub fn rotate_managed_domain_dkim(
        &self,
        id_or_name: &str,
    ) -> Result<(String, DnsRecordSpec, DomainDnsAudit), WorkdeckError> {
        let mut ws = self
            .workspace
            .write()
            .map_err(|_| WorkdeckError::Internal("workspace lock poisoned".into()))?;
        ws.rotate_managed_domain_dkim(id_or_name)
    }

    /// Returns the internal [`MailServerConfig`] (server-side SMTP/IMAP transport only).
    pub fn mail_server_config(&self) -> Result<MailServerConfig, WorkdeckError> {
        let ws = self
            .workspace
            .read()
            .map_err(|_| WorkdeckError::Internal("workspace lock poisoned".into()))?;
        Ok(ws.mail_server_config())
    }

    /// Returns the secret-free [`PublicMailServerConfigView`].
    pub fn public_mail_server_config(&self) -> Result<PublicMailServerConfigView, WorkdeckError> {
        let ws = self
            .workspace
            .read()
            .map_err(|_| WorkdeckError::Internal("workspace lock poisoned".into()))?;
        Ok(ws.public_mail_server_config())
    }

    /// Validates and persists the workspace [`MailServerConfig`].
    pub fn set_mail_server_config(
        &self,
        config: MailServerConfig,
    ) -> Result<PublicMailServerConfigView, WorkdeckError> {
        let mut ws = self
            .workspace
            .write()
            .map_err(|_| WorkdeckError::Internal("workspace lock poisoned".into()))?;
        ws.set_mail_server_config(config)
    }

    /// Records the result of an outbound SMTP relay attempt.
    pub fn record_mail_delivery_result(
        &self,
        ok: bool,
        error: Option<String>,
    ) -> Result<(), WorkdeckError> {
        let mut ws = self
            .workspace
            .write()
            .map_err(|_| WorkdeckError::Internal("workspace lock poisoned".into()))?;
        ws.record_mail_delivery_result(ok, error);
        Ok(())
    }

    /// Records the result of an SMTP connectivity probe.
    pub fn record_mail_test_result(
        &self,
        ok: bool,
        error: Option<String>,
    ) -> Result<(), WorkdeckError> {
        let mut ws = self
            .workspace
            .write()
            .map_err(|_| WorkdeckError::Internal("workspace lock poisoned".into()))?;
        ws.record_mail_test_result(ok, error);
        Ok(())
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

    /// Performs a full cryptographic integrity audit of the Cordon SHA-256 [`AuditLog`]
    /// and returns a structured [`AuditChainVerification`] report.
    pub fn verify_audit_chain_detailed(&self) -> AuditChainVerification {
        let entries = match self.audit_log.entries() {
            Ok(entries) => entries,
            Err(err) => {
                return AuditChainVerification {
                    valid: false,
                    total_entries: 0,
                    head_hash: None,
                    broken_at_index: None,
                    error: Some(err.to_string()),
                };
            }
        };
        let mut report = AuditChainVerification::verify_entries(&entries);
        if report.valid {
            match self.audit_log.verify_chain() {
                Ok(true) => {}
                Ok(false) => {
                    report.valid = false;
                    report.error = Some("internal audit log head state mismatch".into());
                }
                Err(err) => {
                    report.valid = false;
                    report.error = Some(err.to_string());
                }
            }
        }
        report
    }

    /// Evaluate completed runs of the currently installed SOP versions.
    pub fn sop_observations(&self) -> Result<Vec<sops::WorkflowObservation>, WorkdeckError> {
        self.sops.observations()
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
            totp_enabled: true,
            totp_secret_b32: Some("JBSWY3DPEHPK3PXP".into()),
            totp_recovery_hashes: vec!["recovery-hash-secret-1".into()],
            oidc_subject: Some("oidc-sub-dave".into()),
        };
        let dbg = format!("{user:?}");
        assert!(dbg.contains("[REDACTED]"));
        assert!(!dbg.contains("super-secret-hash-material"));
        assert!(!dbg.contains("JBSWY3DPEHPK3PXP"));
        assert!(!dbg.contains("recovery-hash-secret-1"));

        let public_view = user.to_public_view();
        assert!(public_view.totp_enabled);
        assert!(public_view.sso_linked);
        let public_json = serde_json::to_string(&public_view)?;
        assert!(!public_json.contains("super-secret-hash-material"));
        assert!(!public_json.contains("password_hash"));
        assert!(!public_json.contains("JBSWY3DPEHPK3PXP"));
        assert!(!public_json.contains("recovery-hash-secret-1"));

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
        assert_eq!(state.list_actions().len(), 27);
        assert_eq!(state.list_sops().len(), 4);
        assert_eq!(state.list_managed_servers()?.len(), 2);
        assert_eq!(state.list_managed_domains()?.len(), 1);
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

    #[test]
    fn totp_lifecycle_and_oidc_auto_provisioning_with_admin_groups(
    ) -> Result<(), Box<dyn std::error::Error>> {
        let state = WorkdeckState::with_demo_seed()?;

        // TOTP enable, consume recovery hash, and disable
        let enabled_view = state.set_user_totp(
            "user-bob",
            "JBSWY3DPEHPK3PXP".into(),
            vec!["hash-r1".into(), "hash-r2".into()],
        )?;
        assert!(enabled_view.totp_enabled);
        let bob = state.get_user("user-bob")?.ok_or("bob missing")?;
        assert_eq!(bob.totp_recovery_hashes.len(), 2);

        let _ = state.consume_user_recovery_hash("user-bob", vec!["hash-r2".into()])?;
        let bob_after = state.get_user("user-bob")?.ok_or("bob missing")?;
        assert_eq!(bob_after.totp_recovery_hashes, vec!["hash-r2".to_string()]);

        let disabled_view = state.disable_user_totp("user-bob")?;
        assert!(!disabled_view.totp_enabled);
        let bob_disabled = state.get_user("user-bob")?.ok_or("bob missing")?;
        assert!(bob_disabled.totp_secret_b32.is_none());
        assert!(bob_disabled.totp_recovery_hashes.is_empty());

        // OIDC config + auto-provisioning with admin_groups mapping
        let oidc_cfg = OidcProviderConfig {
            enabled: true,
            display_name: "Corp IdP".into(),
            issuer_url: "https://idp.example.com".into(),
            authorization_endpoint: "https://idp.example.com/authorize".into(),
            token_endpoint: "https://idp.example.com/token".into(),
            userinfo_endpoint: "https://idp.example.com/userinfo".into(),
            client_id: "workdeck-client".into(),
            client_secret: Some("oidc-top-secret".into()),
            scopes: vec!["openid".into(), "email".into(), "profile".into()],
            default_role: UserRole::Member,
            admin_groups: vec!["platform-admins".into()],
            auto_provision: true,
        };
        let pub_oidc = state.set_oidc_config(oidc_cfg.clone())?;
        assert!(pub_oidc.has_client_secret);

        // 1. Auto-provision new admin user via admin_groups
        let sso_admin = state.provision_or_link_oidc_user(
            "sub-sso-001",
            "dana@example.com",
            "Dana Xu",
            &["engineering".into(), "Platform-Admins".into()],
            &oidc_cfg,
        )?;
        assert_eq!(sso_admin.role, UserRole::Admin);
        assert_eq!(sso_admin.oidc_subject.as_deref(), Some("sub-sso-001"));
        assert!(sso_admin.to_public_view().sso_linked);

        // 2. Auto-provision regular member user
        let sso_member = state.provision_or_link_oidc_user(
            "sub-sso-002",
            "evan@example.com",
            "Evan Zhou",
            &["product".into()],
            &oidc_cfg,
        )?;
        assert_eq!(sso_member.role, UserRole::Member);

        // 3. Link existing user by email and reject conflicting subject takeover
        let linked_bob = state.provision_or_link_oidc_user(
            "sub-bob-001",
            "bob@example.com",
            "Bob Lin",
            &[],
            &oidc_cfg,
        )?;
        assert_eq!(linked_bob.id, "user-bob");
        assert!(linked_bob.to_public_view().sso_linked);

        let hijack = state.provision_or_link_oidc_user(
            "sub-attacker-999",
            "bob@example.com",
            "Attacker",
            &[],
            &oidc_cfg,
        );
        assert!(matches!(hijack, Err(WorkdeckError::Conflict(_))));

        // 4. Reject unknown user when auto_provision == false
        let mut strict_cfg = oidc_cfg;
        strict_cfg.auto_provision = false;
        let denied = state.provision_or_link_oidc_user(
            "sub-unknown",
            "stranger@example.com",
            "Stranger",
            &[],
            &strict_cfg,
        );
        assert!(matches!(denied, Err(WorkdeckError::Forbidden(_))));
        Ok(())
    }

    #[test]
    fn list_messages_paginated_cursor_walking_and_top_level_filter(
    ) -> Result<(), Box<dyn std::error::Error>> {
        let state = WorkdeckState::new(WorkdeckConfig::default())?;
        let ch = state.create_channel(
            "pagination-test".into(),
            "Cursor walking".into(),
            ChannelKind::Public,
            vec!["user-alice".into()],
            "user-alice".into(),
        )?;

        let mut posted_ids = Vec::new();
        for i in 1..=5 {
            let m = state.post_message(
                ch.name.clone(),
                "alice@example.com".into(),
                format!("Message #{i}"),
                None,
            )?;
            posted_ids.push(m.id);
        }
        // Attach a threaded reply to message #3
        let reply = state.post_message_full(PostMessageInput {
            channel: ch.name.clone(),
            author: "bob@example.com".into(),
            author_id: Some("user-bob".into()),
            body: "Threaded reply to #3".into(),
            thread_root_id: Some(posted_ids[2].clone()),
            attachments: Vec::new(),
            card: None,
        })?;

        // Page 1 (top_level_only = true, limit = 2) -> [#4, #5], next_cursor = #4
        let (p1, c1) = state.list_messages_paginated(Some(&ch.id), None, 2, true)?;
        assert_eq!(p1.len(), 2);
        assert_eq!(p1[0].body, "Message #4");
        assert_eq!(p1[1].body, "Message #5");
        assert_eq!(c1.as_deref(), Some(posted_ids[3].as_str()));

        // Page 2 -> [#2, #3], next_cursor = #2
        let (p2, c2) = state.list_messages_paginated(Some(&ch.id), c1.as_deref(), 2, true)?;
        assert_eq!(p2.len(), 2);
        assert_eq!(p2[0].body, "Message #2");
        assert_eq!(p2[1].body, "Message #3");
        assert_eq!(c2.as_deref(), Some(posted_ids[1].as_str()));

        // Page 3 -> [#1], next_cursor = None
        let (p3, c3) = state.list_messages_paginated(Some(&ch.id), c2.as_deref(), 2, true)?;
        assert_eq!(p3.len(), 1);
        assert_eq!(p3[0].body, "Message #1");
        assert!(c3.is_none());

        // top_level_only = false includes the threaded reply (6 total)
        let (all_page, all_cursor) =
            state.list_messages_paginated(Some(&ch.name), None, 500, false)?;
        assert_eq!(all_page.len(), 6);
        assert_eq!(all_page[5].id, reply.id);
        assert!(all_cursor.is_none());

        // Limit = 0 clamps to 1
        let (clamped, clamped_cursor) =
            state.list_messages_paginated(Some(&ch.name), None, 0, true)?;
        assert_eq!(clamped.len(), 1);
        assert_eq!(clamped[0].body, "Message #5");
        assert_eq!(clamped_cursor.as_deref(), Some(posted_ids[4].as_str()));
        Ok(())
    }

    #[test]
    fn restore_from_snapshot_roundtrip_with_webhooks_integrations_and_metrics(
    ) -> Result<(), Box<dyn std::error::Error>> {
        let source = WorkdeckState::with_demo_seed()?;
        let created_in = source.create_incoming_webhook(
            "Feishu Alert Bot".into(),
            "#ops-conference-rooms".into(),
            "user-alice".into(),
            true,
        )?;
        let created_out = source.create_outgoing_webhook(
            "Incident Relay".into(),
            "https://hooks.example.com/incidents".into(),
            vec!["*".into()],
            "user-alice".into(),
            false,
        )?;
        source.record_webhook_delivery(WebhookDeliveryRecord {
            id: "wh-del-1".into(),
            webhook_id: created_out.webhook.id.clone(),
            event_type: "message.posted".into(),
            target_url: created_out.webhook.url.clone(),
            status_code: Some(200),
            ok: true,
            error: None,
            latency_ms: 42,
            delivered_at: Utc::now(),
        })?;
        let _ = source.set_llm_config(LlmProviderConfig {
            enabled: true,
            provider_name: "Local Ollama".into(),
            base_url: "http://127.0.0.1:11434/v1".into(),
            model: "qwen2.5:14b".into(),
            api_key: Some("ephemeral-llm-key".into()),
            temperature: 0.25,
            max_tokens: 2048,
        })?;
        let _ = source.set_oidc_config(OidcProviderConfig {
            enabled: true,
            display_name: "Enterprise OIDC".into(),
            issuer_url: "https://idp.example.com".into(),
            authorization_endpoint: "https://idp.example.com/auth".into(),
            token_endpoint: "https://idp.example.com/token".into(),
            userinfo_endpoint: "https://idp.example.com/userinfo".into(),
            client_id: "workdeck-web".into(),
            client_secret: Some("ephemeral-oidc-secret".into()),
            scopes: vec!["openid".into(), "email".into()],
            default_role: UserRole::Member,
            admin_groups: vec!["admins".into()],
            auto_provision: true,
        })?;

        let snap = source.export_snapshot()?;
        let json_blob = serde_json::to_string(&snap)?;
        let parsed: PersistedWorkspaceSnapshot = serde_json::from_str(&json_blob)?;
        assert_eq!(parsed, snap);

        let target = WorkdeckState::new(WorkdeckConfig::default())?;
        target.restore_from_snapshot(parsed)?;

        assert_eq!(target.list_incoming_webhooks()?.len(), 1);
        assert_eq!(target.list_outgoing_webhooks()?.len(), 1);
        assert_eq!(target.list_webhook_deliveries(None)?.len(), 1);
        assert!(target.public_llm_config()?.has_api_key);
        assert!(target.public_oidc_config()?.has_client_secret);

        // Incoming webhook token continues authenticating cleanly after hot-swap restore!
        let authed = target.authenticate_incoming_webhook(&created_in.raw_token)?;
        assert_eq!(authed.id, created_in.webhook.id);

        // Metrics snapshot reflects live counts accurately and renders Prometheus format.
        let metrics = target.metrics_snapshot()?;
        assert_eq!(metrics.users, 3);
        assert_eq!(metrics.departments, 3);
        assert_eq!(metrics.channels, 4);
        assert_eq!(metrics.incoming_webhooks, 1);
        assert_eq!(metrics.outgoing_webhooks, 1);
        let prom = metrics.to_prometheus_text();
        assert!(prom.contains("workdeck_incoming_webhooks_total 1"));
        assert!(prom.contains("workdeck_outgoing_webhooks_total 1"));

        // Backward compatibility: older v0.3.0 snapshot missing v0.4.0 fields restores cleanly.
        let legacy_json = json!({
            "schema_version": 1,
            "organization_name": "Legacy Org",
            "initialized": true
        })
        .to_string();
        let legacy_snap: PersistedWorkspaceSnapshot = serde_json::from_str(&legacy_json)?;
        target.restore_from_snapshot(legacy_snap)?;
        assert_eq!(target.organization_name()?, "Legacy Org");
        assert!(target.list_incoming_webhooks()?.is_empty());
        assert!(!target.public_llm_config()?.enabled);
        Ok(())
    }

    #[tokio::test]
    async fn cordon_openai_tools_hide_l3_and_execute_llm_tool_call_enforces_tiers(
    ) -> Result<(), Box<dyn std::error::Error>> {
        let state = WorkdeckState::with_demo_seed()?;
        let admin_ctx = state.default_operator_context();

        // Admin sees all L0/L1/L2 actions (25 of 27), strictly EXCLUDING L3Forbidden actions
        // (panel.factory.reset and infra.domain.delete_zone).
        let admin_tools = state.cordon_openai_tools_for(&admin_ctx);
        assert_eq!(admin_tools.len(), 25);
        let serialized_tools = serde_json::to_string(&admin_tools)?;
        assert!(!serialized_tools.contains("factory.reset"));
        assert!(!serialized_tools.contains("factory__reset"));
        assert!(!serialized_tools.contains("delete_zone"));
        assert!(admin_tools.iter().all(|t| t["type"] == "function"));
        assert!(admin_tools
            .iter()
            .any(|t| { t["function"]["name"] == encode_openai_tool_name("office.task.create") }));
        assert!(admin_tools
            .iter()
            .any(|t| { t["function"]["name"] == encode_openai_tool_name("panel.app.restart") }));

        // Guest only sees L0 read-only tools matching office:read / panel:read.
        let guest = state.create_user(
            "llm-guest@example.com".into(),
            "LLM Guest".into(),
            "Auditor".into(),
            None,
            UserRole::Guest,
            "hash-llm-guest".into(),
        )?;
        let guest_ctx = execution_context_for_user(&guest, Some("llm-copilot".into()));
        let guest_tools = state.cordon_openai_tools_for(&guest_ctx);
        assert!(guest_tools.iter().any(|t| {
            t["function"]["name"] == encode_openai_tool_name("office.workspace.summary")
        }));
        assert!(!guest_tools
            .iter()
            .any(|t| { t["function"]["name"] == encode_openai_tool_name("office.task.create") }));
        assert!(!guest_tools
            .iter()
            .any(|t| { t["function"]["name"] == encode_openai_tool_name("panel.app.restart") }));

        // L0 tool call succeeds with audit seq & hash (accepts OpenAI __ name or dotted name).
        let l0_reply = state
            .execute_llm_tool_call(&admin_ctx, "office__workspace__summary", Value::Null)
            .await?;
        assert_eq!(l0_reply.status, "completed");
        assert_eq!(
            l0_reply.action_invoked.as_deref(),
            Some("office.workspace.summary")
        );
        assert!(l0_reply.audit_seq.is_some());
        assert!(l0_reply.audit_hash.is_some());

        // L1 tool call succeeds for admin, denied for guest.
        let l1_reply = state
            .execute_llm_tool_call(
                &admin_ctx,
                "office__task__create",
                json!({ "title": "LLM created task", "priority": "high" }),
            )
            .await?;
        assert_eq!(l1_reply.status, "completed");
        assert!(l1_reply.audit_seq.is_some());

        let guest_denied = state
            .execute_llm_tool_call(
                &guest_ctx,
                "office__task__create",
                json!({ "title": "Unauthorized LLM task" }),
            )
            .await?;
        assert_eq!(guest_denied.status, "denied");

        // L2 tool call pauses for Ed25519 human consent and emits a validated Workgraph card!
        let l2_reply = state
            .execute_llm_tool_call(
                &admin_ctx,
                "panel__app__restart",
                json!({ "panel_id": DEMO_PANEL_ID }),
            )
            .await?;
        assert_eq!(l2_reply.status, "consent_required");
        assert_eq!(
            l2_reply.action_invoked.as_deref(),
            Some("panel.app.restart")
        );
        assert!(l2_reply.pending_consent.is_some());
        let card = l2_reply.card.ok_or("expected Workgraph approval card")?;
        assert!(card.validate().is_ok());

        // L3 tool call is unconditionally hard-denied even if LLM hallucinates the action name directly!
        let l3_reply = state
            .execute_llm_tool_call(
                &admin_ctx,
                "panel.factory.reset",
                json!({ "panel_id": DEMO_PANEL_ID }),
            )
            .await?;
        assert_eq!(l3_reply.status, "denied");
        assert_eq!(
            l3_reply.action_invoked.as_deref(),
            Some("panel.factory.reset")
        );

        assert!(state.verify_audit_chain()?);
        Ok(())
    }

    #[test]
    fn enterprise_mail_draft_send_delivery_folders_ics_and_bridges(
    ) -> Result<(), Box<dyn std::error::Error>> {
        let state = WorkdeckState::with_demo_seed()?;

        // 1. Reject invalid recipients & CRLF header injection
        let bad_crlf = state.send_mail(
            "user-alice",
            "alice@example.com",
            "Alice Chen",
            SendMailInput {
                to: vec!["bob@example.com\r\nBcc: evil@example.com".into()],
                subject: "Injection test".into(),
                body: "Blocked".into(),
                ..SendMailInput::default()
            },
        );
        assert!(matches!(bad_crlf, Err(WorkdeckError::InvalidInput(_))));

        let empty_rcpt = state.send_mail(
            "user-alice",
            "alice@example.com",
            "Alice Chen",
            SendMailInput {
                subject: "No recipients".into(),
                body: "Body".into(),
                ..SendMailInput::default()
            },
        );
        assert!(matches!(empty_rcpt, Err(WorkdeckError::InvalidInput(_))));

        // 2. Save draft, update draft in place, then send with internal + external recipients & BCC
        let draft = state.save_mail_draft(
            "user-alice",
            "alice@example.com",
            "Alice Chen",
            SendMailInput {
                to: vec!["bob@example.com".into()],
                subject: "Draft Q2 Release".into(),
                body: "Initial draft".into(),
                ..SendMailInput::default()
            },
        )?;
        assert_eq!(draft.folder, MailFolder::Drafts);

        let updated_draft = state.save_mail_draft(
            "user-alice",
            "alice@example.com",
            "Alice Chen",
            SendMailInput {
                to: vec!["bob@example.com".into()],
                cc: vec!["external@example.org".into()],
                bcc: vec!["carol@example.com".into()],
                subject: "Final Q2 Release Plan".into(),
                body: "Please review Q2 release tasks.".into(),
                draft_id: Some(draft.id.clone()),
                attachments: vec![AttachmentRef {
                    blob_id: "blob-release-notes".into(),
                    filename: "release-v05.pdf".into(),
                    content_type: "application/pdf".into(),
                    size_bytes: 1024,
                    sha256_hex: "c".repeat(64),
                }],
                ..SendMailInput::default()
            },
        )?;
        assert_eq!(updated_draft.id, draft.id);

        let bob_unread_before = state.unread_mail_count("user-bob")?;
        let (sent, external_recipients) = state.send_mail(
            "user-alice",
            "alice@example.com",
            "Alice Chen",
            SendMailInput {
                to: vec!["bob@example.com".into()],
                cc: vec!["external@example.org".into()],
                bcc: vec!["carol@example.com".into()],
                subject: "Final Q2 Release Plan".into(),
                body: "Please review Q2 release tasks.".into(),
                draft_id: Some(draft.id.clone()),
                attachments: updated_draft.attachments.clone(),
                ..SendMailInput::default()
            },
        )?;

        // Draft deleted, Sent saved, external recipient returned, internal users delivered without leaking BCC
        assert!(state
            .list_mail("user-alice", Some(MailFolder::Drafts), false, false, None)?
            .is_empty());
        assert_eq!(sent.folder, MailFolder::Sent);
        assert_eq!(
            external_recipients,
            vec!["external@example.org".to_string()]
        );
        assert_eq!(state.unread_mail_count("user-bob")?, bob_unread_before + 1);

        let bob_inbox = state.list_mail(
            "user-bob",
            Some(MailFolder::Inbox),
            false,
            true,
            Some("Release Plan"),
        )?;
        assert_eq!(bob_inbox.len(), 1);
        assert!(bob_inbox[0].bcc.is_empty());
        assert_eq!(bob_inbox[0].subject, "Final Q2 Release Plan");

        let carol_inbox = state.list_mail(
            "user-carol",
            Some(MailFolder::Inbox),
            false,
            true,
            Some("Release Plan"),
        )?;
        assert_eq!(carol_inbox.len(), 1);
        assert!(carol_inbox[0].bcc.is_empty());

        // 3. Flags, archive, soft-trash then permanent delete
        let starred =
            state.update_mail_flags("user-bob", &bob_inbox[0].id, Some(true), Some(true), None)?;
        assert!(starred.read);
        assert!(starred.starred);
        assert_eq!(state.unread_mail_count("user-bob")?, bob_unread_before);

        let moved_trash = state.delete_mail("user-carol", &carol_inbox[0].id)?;
        assert!(!moved_trash);
        let purged = state.delete_mail("user-carol", &carol_inbox[0].id)?;
        assert!(purged);

        // 4. System outbox mail delivery (works even without user account)
        let sys = state.deliver_system_mail(
            None,
            "noreply@example.com",
            "newcomer@example.com",
            "Verify your Workdeck email",
            "Verification code: 482910",
            None,
        )?;
        assert_eq!(sys.owner_user_id, "system");
        assert_eq!(sys.delivery_mode, MailDeliveryMode::SystemOutbox);

        // 5. RFC 5545 .ics calendar invite generator
        let events = state.list_calendar_events(None, None, None)?;
        let ics = generate_ics_invite(&events[0], "alice@example.com");
        assert!(ics.contains("BEGIN:VCALENDAR\r\n"));
        assert!(ics.contains("BEGIN:VEVENT\r\n"));
        assert!(ics.contains("DTSTART:"));
        assert!(ics.contains("DTEND:"));
        assert!(ics.contains("ORGANIZER:mailto:alice@example.com\r\n"));
        assert!(ics.contains("END:VCALENDAR\r\n"));

        // 6. Mail-to-Task & Mail-to-Channel bridges
        let task = state.mail_to_task("user-bob", &bob_inbox[0].id)?;
        assert_eq!(task.title, "Final Q2 Release Plan");
        assert_eq!(task.linked_entities[0].kind, EntityKind::Mail);
        let mut old = state.export_snapshot()?;
        let migrated = WorkdeckState::new(WorkdeckConfig::default())?;
        let src = old
            .tasks
            .iter_mut()
            .find(|t| t.id == task.id)
            .ok_or("test task")?;
        src.linked_entities[0].kind = EntityKind::Message;
        migrated.restore_snapshot(old)?;
        let reloaded = migrated.list_tasks(None)?;
        let recovered = reloaded
            .iter()
            .find(|t| t.id == task.id)
            .ok_or("missing task")?;
        assert_eq!(recovered.linked_entities, task.linked_entities);
        assert!(task
            .description
            .contains(&format!("workgraph://mail/{}", bob_inbox[0].id)));
        let linked_mail = state.get_mail("user-bob", &bob_inbox[0].id)?;
        assert_eq!(
            linked_mail.linked_task_id.as_deref(),
            Some(task.id.as_str())
        );

        let forwarded =
            state.forward_mail_to_channel("user-bob", &bob_inbox[0].id, "#engineering")?;
        assert_eq!(forwarded.channel, "#engineering");
        assert!(forwarded
            .body
            .contains(&format!("workgraph://mail/{}", bob_inbox[0].id)));
        assert_eq!(forwarded.attachments.len(), 1);
        Ok(())
    }

    #[test]
    fn shared_team_drive_and_message_read_receipts() -> Result<(), Box<dyn std::error::Error>> {
        let state = WorkdeckState::with_demo_seed()?;

        // Default 3 root folders exist
        let roots = state.list_drive_folders(None, None)?;
        assert_eq!(roots.len(), 3);
        assert!(roots.iter().any(|f| f.name == "Company Shared"));
        assert!(roots.iter().any(|f| f.name == "IT & Ops Runbooks"));
        assert!(roots.iter().any(|f| f.name == "Meeting Decks"));

        // Create subfolder, add file, protect non-empty folder from deletion
        let sub = state.create_drive_folder(
            "Security Audits".into(),
            Some(DEFAULT_COMPANY_SHARED_FOLDER_ID.into()),
            DriveScope::Company,
            None,
            "user-alice".into(),
        )?;
        let file = state.add_drive_file(AddDriveFileInput {
            folder_id: sub.id.clone(),
            blob_id: "blob-audit-2026".into(),
            filename: "Workdeck-Audit-2026.pdf".into(),
            content_type: "application/pdf".into(),
            size_bytes: 8192,
            sha256_hex: "d".repeat(64),
            description: "Annual clean-room security audit".into(),
            uploaded_by: "user-alice".into(),
        })?;
        assert_eq!(file.downloads, 0);

        // Non-empty folder cannot be deleted
        assert!(matches!(
            state.delete_drive_folder(&sub.id),
            Err(WorkdeckError::Conflict(_))
        ));

        // Download counter increments and file moves cleanly
        let downloaded = state.increment_drive_file_download(&file.id)?;
        assert_eq!(downloaded.downloads, 1);

        let moved = state.move_drive_file(&file.id, DEFAULT_MEETING_DECKS_FOLDER_ID)?;
        assert_eq!(moved.folder_id, DEFAULT_MEETING_DECKS_FOLDER_ID);

        // Now empty subfolder deletes cleanly
        let deleted_folder = state.delete_drive_folder(&sub.id)?;
        assert_eq!(deleted_folder.id, sub.id);

        let deleted_file = state.delete_drive_file(&file.id)?;
        assert_eq!(deleted_file.id, file.id);

        // Message read receipts: author auto-inserted, mark_message_read appends readers idempotently
        let msg = state.post_message_full(PostMessageInput {
            channel: DEFAULT_GENERAL_CHANNEL.into(),
            author: "alice@example.com".into(),
            author_id: Some("user-alice".into()),
            body: "Read receipt verification message".into(),
            thread_root_id: None,
            attachments: Vec::new(),
            card: None,
        })?;
        assert!(msg.read_by.contains("user-alice"));
        assert_eq!(msg.read_by.len(), 1);

        let readers_1 = state.mark_message_read(&msg.id, "user-bob")?;
        assert_eq!(
            readers_1,
            vec!["user-alice".to_string(), "user-bob".to_string()]
        );
        let readers_2 = state.mark_message_read(&msg.id, "carol@example.com")?;
        assert_eq!(
            readers_2,
            vec![
                "user-alice".to_string(),
                "user-bob".to_string(),
                "user-carol".to_string()
            ]
        );
        Ok(())
    }

    #[test]
    fn registration_policy_modes_and_direct_registration_lifecycle(
    ) -> Result<(), Box<dyn std::error::Error>> {
        let state = WorkdeckState::with_demo_seed()?;

        // Default is InviteOnly
        let default_policy = state.registration_policy()?;
        assert_eq!(default_policy.mode, RegistrationMode::InviteOnly);
        assert!(default_policy.require_email_verification);
        assert_eq!(default_policy.default_role, UserRole::Member);
        assert!(matches!(
            check_email_allowed_for_self_registration(&default_policy, "new@example.com"),
            Err(WorkdeckError::Forbidden(_))
        ));

        // Admin/Owner rejected as self-registration default_role
        let bad_role = RegistrationPolicyConfig {
            mode: RegistrationMode::Open,
            allowed_domains: Vec::new(),
            require_email_verification: true,
            default_role: UserRole::Admin,
        };
        assert!(matches!(
            state.set_registration_policy(bad_role),
            Err(WorkdeckError::InvalidInput(_))
        ));

        // DomainAllowlist requires at least one valid domain
        let empty_allowlist = RegistrationPolicyConfig {
            mode: RegistrationMode::DomainAllowlist,
            allowed_domains: Vec::new(),
            require_email_verification: true,
            default_role: UserRole::Member,
        };
        assert!(matches!(
            state.set_registration_policy(empty_allowlist),
            Err(WorkdeckError::InvalidInput(_))
        ));

        // Configure DomainAllowlist for example.com
        let allow_policy = state.set_registration_policy(RegistrationPolicyConfig {
            mode: RegistrationMode::DomainAllowlist,
            allowed_domains: vec!["example.com".into()],
            require_email_verification: true,
            default_role: UserRole::Member,
        })?;
        assert!(
            check_email_allowed_for_self_registration(&allow_policy, "frank@example.com").is_ok()
        );
        assert!(matches!(
            check_email_allowed_for_self_registration(&allow_policy, "outsider@example.org"),
            Err(WorkdeckError::Forbidden(_))
        ));

        // Direct self-registration without invite token + password update
        let created = state.register_user_direct(
            "frank@example.com".into(),
            "Frank Lin".into(),
            "pbkdf2$initial".into(),
            allow_policy.default_role,
            Some("dept-eng".into()),
        )?;
        assert_eq!(created.role, UserRole::Member);
        state.update_user_password_hash(&created.id, "pbkdf2$rotated".into())?;
        let fetched = state.get_user(&created.id)?.ok_or("frank missing")?;
        assert_eq!(fetched.password_hash, "pbkdf2$rotated");

        // Open mode permits any valid email domain
        let open_policy = state.set_registration_policy(RegistrationPolicyConfig {
            mode: RegistrationMode::Open,
            allowed_domains: Vec::new(),
            require_email_verification: false,
            default_role: UserRole::Guest,
        })?;
        assert!(
            check_email_allowed_for_self_registration(&open_policy, "anyone@example.net").is_ok()
        );
        Ok(())
    }

    #[tokio::test]
    async fn infra_cordon_l0_l2_l3_waybook_sops_and_chinese_copilot(
    ) -> Result<(), Box<dyn std::error::Error>> {
        let state = WorkdeckState::with_demo_seed()?;
        let admin_ctx = state.default_operator_context();
        let operator = state.get_user("user-carol")?.ok_or("carol missing")?;
        let operator_ctx = execution_context_for_user(&operator, None);

        // Verify RBAC scopes for infra
        assert!(UserRole::Admin.default_scopes().contains("infra:read"));
        assert!(UserRole::Admin.default_scopes().contains("infra:write"));
        assert!(UserRole::Operator.default_scopes().contains("infra:read"));
        assert!(!UserRole::Operator.default_scopes().contains("infra:write"));
        assert!(!UserRole::Member.default_scopes().contains("infra:read"));

        // L0 infra.domain.audit_dns works for Operator & scores 80 on demo example.com (missing DMARC)
        let audit_out = state
            .invoke_action(
                &operator_ctx,
                "infra.domain.audit_dns".into(),
                json!({ "domain": "example.com" }),
            )
            .await?;
        let PanelInvokeOutcome::Completed { output, .. } = audit_out else {
            return Err("expected Completed for L0 infra.domain.audit_dns".into());
        };
        assert_eq!(output["health_score"], 80);
        assert_eq!(output["dmarc_ok"], false);

        // Operator lacks infra:write so L2 infra.domain.apply_dns is DENIED
        let op_apply = state
            .invoke_action(
                &operator_ctx,
                "infra.domain.apply_dns".into(),
                json!({ "domain": "example.com" }),
            )
            .await;
        assert!(matches!(
            op_apply,
            Err(WorkdeckError::Bridge(err))
                if matches!(*err, BridgeError::Cordon(CordonError::InsufficientScopes { .. }))
        ));

        // L2 infra.domain.apply_dns pauses for Ed25519 human consent -> reaches 100/100 on approval!
        let apply_l2 = state
            .invoke_action(
                &admin_ctx,
                "infra.domain.apply_dns".into(),
                json!({ "domain": "example.com" }),
            )
            .await?;
        let PanelInvokeOutcome::ConsentRequired { prompt, card } = apply_l2 else {
            return Err("expected ConsentRequired for L2 infra.domain.apply_dns".into());
        };
        assert!(card.validate().is_ok());
        let applied_resp = state
            .resolve_consent(&admin_ctx, prompt.request_id, true)
            .await?
            .ok_or("expected ActionResponse after L2 approval")?;
        assert_eq!(applied_resp.output["audit"]["health_score"], 100);
        assert_eq!(applied_resp.output["audit"]["dmarc_ok"], true);

        // L2 infra.mail.rotate_dkim rotates selector workdeck1 -> workdeck2 behind Ed25519 approval!
        let dkim_l2 = state
            .invoke_action(
                &admin_ctx,
                "infra.mail.rotate_dkim".into(),
                json!({ "domain": "example.com" }),
            )
            .await?;
        let PanelInvokeOutcome::ConsentRequired { prompt, .. } = dkim_l2 else {
            return Err("expected ConsentRequired for L2 infra.mail.rotate_dkim".into());
        };
        let rotated_resp = state
            .resolve_consent(&admin_ctx, prompt.request_id, true)
            .await?
            .ok_or("expected ActionResponse after DKIM approval")?;
        assert_eq!(rotated_resp.output["new_selector"], "workdeck2");

        // L3 infra.domain.delete_zone is permanently hard-denied & hidden from OpenAI tools!
        let l3_direct = state
            .invoke_action(
                &admin_ctx,
                "infra.domain.delete_zone".into(),
                json!({ "domain": "example.com" }),
            )
            .await;
        assert!(matches!(
            l3_direct,
            Err(WorkdeckError::Bridge(err))
                if matches!(*err, BridgeError::Cordon(CordonError::ForbiddenAction(_)))
        ));
        let l3_llm = state
            .execute_llm_tool_call(
                &admin_ctx,
                "infra__domain__delete_zone",
                json!({ "domain": "example.com" }),
            )
            .await?;
        assert_eq!(l3_llm.status, "denied");

        // Waybook SOP infra-domain-mail-setup: add a fresh domain with score 0 -> SOP suspends -> resumes to 100/100!
        let _ = state.upsert_managed_domain(UpsertManagedDomainInput {
            id: None,
            domain: "mailops.example.com".into(),
            dns_provider: DnsProviderKind::Cloudflare,
            api_endpoint: None,
            zone_id: Some("zone-mailops".into()),
            api_token: Some("cf-ephemeral-token".into()),
            primary_host_ip: "198.51.100.25".into(),
            auto_tls: true,
            mail_enabled: true,
            dkim_selector: None,
            records: Some(Vec::new()),
        })?;
        let sop_start = state
            .run_sop(
                "infra-domain-mail-setup",
                "mailops.example.com",
                None,
                admin_ctx.clone(),
            )
            .await?;
        assert!(sop_start.suspended);
        assert!(matches!(
            sop_start.trace.state,
            RunState::Suspended { ref step_id, .. } if step_id == "approve_dns_apply"
        ));
        let sop_done = state
            .resume_sop(
                sop_start.trace.run_id,
                true,
                Some("Approved DNS setup".into()),
                false,
                admin_ctx.clone(),
            )
            .await?;
        assert_eq!(sop_done.trace.state, RunState::Completed);
        assert!(sop_done
            .trace
            .steps
            .iter()
            .any(|s| s.consent_nonce.is_some()));
        let post_audit = state.audit_managed_domain("mailops.example.com")?;
        assert_eq!(post_audit.health_score, 100);

        // Waybook SOP infra-mail-dkim-rotation suspends & resumes cleanly
        let dkim_sop = state
            .run_sop(
                "infra-mail-dkim-rotation",
                "mailops.example.com",
                None,
                admin_ctx.clone(),
            )
            .await?;
        assert!(dkim_sop.suspended);
        let dkim_done = state
            .resume_sop(dkim_sop.trace.run_id, true, None, false, admin_ctx.clone())
            .await?;
        assert_eq!(dkim_done.trace.state, RunState::Completed);
        let updated_dom = state
            .get_managed_domain("mailops.example.com")?
            .ok_or("mailops domain missing")?;
        assert_eq!(updated_dom.dkim_selector, "workdeck2");

        // Bilingual Chinese & English Copilot infra commands
        let zh_dns = state
            .copilot_prompt(&admin_ctx, "检查域名 example.com")
            .await?;
        assert_eq!(zh_dns.status, "completed");
        assert_eq!(
            zh_dns.action_invoked.as_deref(),
            Some("infra.domain.audit_dns")
        );

        let zh_mail = state.copilot_prompt(&admin_ctx, "诊断邮件服务器").await?;
        assert_eq!(zh_mail.status, "completed");
        assert_eq!(
            zh_mail.action_invoked.as_deref(),
            Some("infra.mail.queue_inspect")
        );

        let zh_srv = state.copilot_prompt(&admin_ctx, "服务器巡检").await?;
        assert_eq!(zh_srv.status, "completed");
        assert_eq!(
            zh_srv.action_invoked.as_deref(),
            Some("infra.server.diagnose")
        );

        let zh_fix = state
            .copilot_prompt(&admin_ctx, "修复域名解析 example.com")
            .await?;
        assert_eq!(zh_fix.status, "consent_required");
        assert_eq!(
            zh_fix.action_invoked.as_deref(),
            Some("infra.domain.apply_dns")
        );

        let zh_dkim = state
            .copilot_prompt(&admin_ctx, "轮换DKIM example.com")
            .await?;
        assert_eq!(zh_dkim.status, "consent_required");
        assert_eq!(
            zh_dkim.action_invoked.as_deref(),
            Some("infra.mail.rotate_dkim")
        );

        let zh_restart = state.copilot_prompt(&admin_ctx, "重启邮件服务器").await?;
        assert_eq!(zh_restart.status, "consent_required");
        assert_eq!(
            zh_restart.action_invoked.as_deref(),
            Some("infra.server.restart_service")
        );

        let slash_sop = state
            .copilot_prompt(&admin_ctx, "/sop infra-domain-mail-setup example.com")
            .await?;
        assert_eq!(slash_sop.status, "sop_started");
        assert!(slash_sop.card.is_some());

        // Snapshot roundtrip preserves mail, drive, registration_policy, and infra!
        let _ = state.set_registration_policy(RegistrationPolicyConfig {
            mode: RegistrationMode::DomainAllowlist,
            allowed_domains: vec!["example.com".into()],
            require_email_verification: true,
            default_role: UserRole::Member,
        })?;
        let snap = state.export_snapshot()?;
        let encoded = serde_json::to_string(&snap)?;
        let decoded: PersistedWorkspaceSnapshot = serde_json::from_str(&encoded)?;
        let restored = WorkdeckState::new(WorkdeckConfig::default())?;
        restored.restore_snapshot(decoded)?;

        assert_eq!(
            restored.registration_policy()?.mode,
            RegistrationMode::DomainAllowlist
        );
        assert_eq!(restored.list_managed_servers()?.len(), 2);
        assert_eq!(restored.list_managed_domains()?.len(), 2);
        assert!(restored.list_drive_files(None, None)?.len() >= 2);
        assert!(!restored
            .list_mail("user-bob", None, false, false, None)?
            .is_empty());

        let metrics = restored.metrics_snapshot()?;
        assert_eq!(metrics.managed_servers, 2);
        assert_eq!(metrics.managed_domains, 2);
        let prom = metrics.to_prometheus_text();
        assert!(prom.contains("workdeck_mail_messages_total"));
        assert!(prom.contains("workdeck_drive_files_total"));
        assert!(prom.contains("workdeck_managed_servers_total 2"));
        assert!(prom.contains("workdeck_managed_domains_total 2"));

        assert!(state.verify_audit_chain()?);
        Ok(())
    }

    #[test]
    fn inbound_mail_delivery_dedup_reply_threading_validation_and_audit(
    ) -> Result<(), Box<dyn std::error::Error>> {
        let state = WorkdeckState::with_demo_seed()?;
        let initial_audit_len = state.audit_entries()?.len();

        // 1. Multi-recipient delivery (To + Cc) to local active users.
        let delivered = state.deliver_inbound_mail(InboundMailInput {
            from_address: "partner@example.org".into(),
            to_addresses: vec!["alice@example.com".into(), "outside@example.net".into()],
            cc_addresses: vec!["bob@example.com".into()],
            subject: "Q4 Hardware Delivery Schedule".into(),
            body: "Attached is the confirmed batch manifest.".into(),
            message_id: Some("<msg-001@example.org>".into()),
            in_reply_to: None,
            attachments: vec![AttachmentRef {
                blob_id: "blob-manifest".into(),
                filename: "manifest.pdf".into(),
                content_type: "application/pdf".into(),
                size_bytes: 4096,
                sha256_hex: "b".repeat(64),
            }],
        })?;
        assert_eq!(delivered.len(), 2);
        assert!(delivered
            .iter()
            .all(|m| m.folder == MailFolder::Inbox
                && m.delivery_mode == MailDeliveryMode::SmtpInbound));
        let alice_msg = delivered
            .iter()
            .find(|m| m.owner_user_id == "user-alice")
            .ok_or("missing alice copy")?;
        let bob_msg = delivered
            .iter()
            .find(|m| m.owner_user_id == "user-bob")
            .ok_or("missing bob copy")?;
        assert_eq!(alice_msg.thread_id, bob_msg.thread_id);
        assert_eq!(
            alice_msg.message_id.as_deref(),
            Some("<msg-001@example.org>")
        );

        // 2. Duplicate Message-ID per recipient is idempotently deduplicated (case/bracket insensitive).
        let duplicate = state.deliver_inbound_mail(InboundMailInput {
            from_address: "partner@example.org".into(),
            to_addresses: vec!["alice@example.com".into()],
            cc_addresses: vec!["bob@example.com".into()],
            subject: "Q4 Hardware Delivery Schedule".into(),
            body: "Duplicate retry payload.".into(),
            message_id: Some("MSG-001@EXAMPLE.ORG".into()),
            in_reply_to: None,
            attachments: Vec::new(),
        })?;
        assert!(duplicate.is_empty());

        // 3. In-Reply-To links follow-up message into the existing thread_id!
        let replies = state.deliver_inbound_mail(InboundMailInput {
            from_address: "partner@example.org".into(),
            to_addresses: vec!["alice@example.com".into()],
            cc_addresses: Vec::new(),
            subject: "Re: Q4 Hardware Delivery Schedule".into(),
            body: "Shipment cleared customs.".into(),
            message_id: Some("<msg-002@example.org>".into()),
            in_reply_to: Some("<msg-001@example.org>".into()),
            attachments: Vec::new(),
        })?;
        assert_eq!(replies.len(), 1);
        assert_eq!(replies[0].thread_id, alice_msg.thread_id);
        assert_eq!(
            replies[0].in_reply_to.as_deref(),
            Some("<msg-001@example.org>")
        );

        // 4. Unknown local recipient returns NotFound.
        let unknown = state.deliver_inbound_mail(InboundMailInput {
            from_address: "partner@example.org".into(),
            to_addresses: vec!["nobody-here@example.org".into()],
            cc_addresses: Vec::new(),
            subject: "Hello".into(),
            body: "Body".into(),
            message_id: None,
            in_reply_to: None,
            attachments: Vec::new(),
        });
        assert!(matches!(unknown, Err(WorkdeckError::NotFound(_))));

        // 5. Validation rejects empty subject, empty body, CRLF injection, and oversized body.
        assert!(matches!(
            state.deliver_inbound_mail(InboundMailInput {
                from_address: "partner@example.org".into(),
                to_addresses: vec!["alice@example.com".into()],
                cc_addresses: Vec::new(),
                subject: "   ".into(),
                body: "Body".into(),
                message_id: None,
                in_reply_to: None,
                attachments: Vec::new(),
            }),
            Err(WorkdeckError::InvalidInput(_))
        ));
        assert!(matches!(
            state.deliver_inbound_mail(InboundMailInput {
                from_address: "partner@example.org".into(),
                to_addresses: vec!["alice@example.com".into()],
                cc_addresses: Vec::new(),
                subject: "Valid".into(),
                body: " \t\n ".into(),
                message_id: None,
                in_reply_to: None,
                attachments: Vec::new(),
            }),
            Err(WorkdeckError::InvalidInput(_))
        ));
        assert!(matches!(
            state.deliver_inbound_mail(InboundMailInput {
                from_address: "partner@example.org".into(),
                to_addresses: vec!["alice@example.com".into()],
                cc_addresses: Vec::new(),
                subject: "Oversized".into(),
                body: "x".repeat(MAX_INBOUND_MAIL_BODY_BYTES + 1),
                message_id: None,
                in_reply_to: None,
                attachments: Vec::new(),
            }),
            Err(WorkdeckError::InvalidInput(_))
        ));

        // 6. Inbound mail deliveries recorded valid SHA-256 Cordon audit entries.
        let report = state.verify_audit_chain_detailed();
        assert!(report.valid);
        assert!(report.total_entries >= initial_audit_len + 2);
        assert!(report.head_hash.is_some());
        assert!(report.broken_at_index.is_none());
        assert!(report.error.is_none());
        Ok(())
    }

    #[tokio::test]
    async fn verify_audit_chain_detailed_reports_valid_and_detects_tampering(
    ) -> Result<(), Box<dyn std::error::Error>> {
        let state = WorkdeckState::with_demo_seed()?;
        let empty_report = state.verify_audit_chain_detailed();
        assert!(empty_report.valid);
        assert_eq!(empty_report.total_entries, 0);
        assert!(empty_report.head_hash.is_none());

        let ctx = state.default_operator_context();
        let _ = state
            .invoke_action(
                &ctx,
                "panel.health.inspect".into(),
                json!({ "panel_id": DEMO_PANEL_ID }),
            )
            .await?;
        let _ = state
            .invoke_action(
                &ctx,
                "panel.health.inspect".into(),
                json!({ "panel_id": DEMO_PANEL_ID }),
            )
            .await?;

        let report = state.verify_audit_chain_detailed();
        assert!(report.valid);
        assert_eq!(report.total_entries, 2);
        assert!(report.head_hash.as_deref().is_some_and(|h| h.len() == 64));
        assert!(report.broken_at_index.is_none());
        assert!(report.error.is_none());

        // Tamper a cloned entry slice and confirm AuditChainVerification pinpoints broken_at_index.
        let mut tampered = state.audit_entries()?;
        tampered[1].action = "tampered.action".into();
        let bad = AuditChainVerification::verify_entries(&tampered);
        assert!(!bad.valid);
        assert_eq!(bad.total_entries, 2);
        assert_eq!(bad.broken_at_index, Some(1));
        assert!(bad.error.is_some());
        Ok(())
    }

    #[test]
    fn snapshot_schema_version_compat_with_v050_and_future_rejection(
    ) -> Result<(), Box<dyn std::error::Error>> {
        let state = WorkdeckState::with_demo_seed()?;
        let exported = state.export_snapshot()?;
        assert_eq!(exported.schema_version, WORKSPACE_SCHEMA_VERSION);
        assert_eq!(WORKSPACE_SCHEMA_VERSION, SNAPSHOT_SCHEMA_VERSION);

        // v0.5.0 snapshot completely lacking `schema_version` field restores cleanly.
        let v050_missing_json = json!({
            "organization_name": "Migrated v0.5.0 Org",
            "initialized": true
        })
        .to_string();
        let parsed_missing: PersistedWorkspaceSnapshot = serde_json::from_str(&v050_missing_json)?;
        let target = WorkdeckState::new(WorkdeckConfig::default())?;
        target.restore_from_snapshot(parsed_missing)?;
        assert_eq!(target.organization_name()?, "Migrated v0.5.0 Org");

        // Explicit schema_version: 0 also restores cleanly.
        let v0_json = json!({
            "schema_version": 0,
            "organization_name": "Zero Schema Org",
            "initialized": true
        })
        .to_string();
        let parsed_v0: PersistedWorkspaceSnapshot = serde_json::from_str(&v0_json)?;
        assert_eq!(parsed_v0.schema_version, 0);
        target.restore_from_snapshot(parsed_v0)?;
        assert_eq!(target.organization_name()?, "Zero Schema Org");

        // Unsupported future schema_version: 99 is rejected without mutating live state.
        let future_json = json!({
            "schema_version": 99,
            "organization_name": "Future Rejected Org",
            "initialized": true
        })
        .to_string();
        let parsed_future: PersistedWorkspaceSnapshot = serde_json::from_str(&future_json)?;
        assert!(matches!(
            target.restore_from_snapshot(parsed_future),
            Err(WorkdeckError::InvalidInput(_))
        ));
        assert_eq!(target.organization_name()?, "Zero Schema Org");
        Ok(())
    }

    #[test]
    fn org_defaults_persistence_admin_guard_and_audit_chain(
    ) -> Result<(), Box<dyn std::error::Error>> {
        let state = WorkdeckState::with_demo_seed()?;
        let initial = state.org_defaults_public()?;
        assert_eq!(initial.default_language, "zh");
        assert_eq!(initial.default_currency, "CNY");
        assert_eq!(initial.default_landing_view, "today");
        assert!(initial.allow_personal_model_override);
        assert!(!initial.default_model.enabled);
        assert!(initial.default_model.follow_provider_defaults);
        assert!(!initial.default_model.api_key_configured);

        // Non-admin Member (`user-bob`) MUST be forbidden from updating org defaults.
        let update = OrgDefaultsUpdate {
            default_language: Some("en".into()),
            default_currency: Some("USD".into()),
            default_landing_view: Some("messenger".into()),
            allow_personal_model_override: Some(false),
            default_model: Some(OmlxConfigUpdate {
                provider_mode: Some(ModelProviderMode::OpenAiCompatible),
                enabled: Some(true),
                provider_name: Some("Example Cloud".into()),
                base_url: Some("https://api.example.com/v1".into()),
                model: Some("qwen3-max".into()),
                max_tokens: None,
                temperature_pct: None,
                settings_path: None,
                api_key: Some("sk-test-company-secret-4242".into()),
                clear_api_key: false,
            }),
        };
        assert!(matches!(
            state.update_org_defaults("user-bob", update.clone()),
            Err(WorkdeckError::Forbidden(_))
        ));

        // Unknown actor MUST also be forbidden.
        assert!(matches!(
            state.update_org_defaults("nobody@example.com", update.clone()),
            Err(WorkdeckError::Forbidden(_))
        ));

        // Active Admin (`user-alice`) succeeds and records a valid Cordon audit entry.
        let audit_before = state.audit_log().len()?;
        let updated = state.update_org_defaults("user-alice", update)?;
        assert_eq!(updated.default_language, "en");
        assert_eq!(updated.default_currency, "USD");
        assert_eq!(updated.default_landing_view, "messenger");
        assert!(!updated.allow_personal_model_override);
        assert!(updated.default_model.enabled);
        assert!(updated.default_model.api_key_configured);
        assert!(updated.default_model.follow_provider_defaults);

        let audit_entries = state.audit_log().entries()?;
        assert_eq!(audit_entries.len(), audit_before + 1);
        let last_entry = audit_entries.last().ok_or("missing audit entry")?;
        assert_eq!(last_entry.action, "office.org_defaults.update");
        assert_eq!(last_entry.principal_id, "alice@example.com");
        assert!(state.audit_log().verify_chain()?);

        // Preserving api_key when updating without passing a new key on the SAME origin.
        let preserve = OrgDefaultsUpdate {
            default_language: Some("zh".into()),
            default_currency: Some("CNY".into()),
            default_landing_view: Some("today".into()),
            allow_personal_model_override: Some(false),
            default_model: Some(OmlxConfigUpdate {
                provider_mode: Some(ModelProviderMode::OpenAiCompatible),
                enabled: Some(true),
                provider_name: Some("Example Cloud".into()),
                base_url: Some("https://api.example.com/v1".into()),
                model: Some("qwen3-plus".into()),
                api_key: None,
                clear_api_key: false,
                ..OmlxConfigUpdate::default()
            }),
        };
        let preserved = state.update_org_defaults("user-alice", preserve)?;
        assert!(preserved.default_model.api_key_configured);
        assert_eq!(preserved.default_model.model, "qwen3-plus");

        // Snapshot roundtrip preserves org_defaults including internal api_key,
        // while `redacted_for_backup()` strips all plaintext secrets!
        let snap = state.export_snapshot()?;
        let redacted_backup_json = serde_json::to_string(&snap.redacted_for_backup())?;
        assert!(!redacted_backup_json.contains("sk-test-company-secret-4242"));
        let snap_json = serde_json::to_string(&snap)?;
        let decoded: PersistedWorkspaceSnapshot = serde_json::from_str(&snap_json)?;
        let restored = WorkdeckState::new(WorkdeckConfig::default())?;
        restored.restore_from_snapshot(decoded)?;

        let restored_public = restored.org_defaults_public()?;
        assert_eq!(restored_public, preserved);
        let restored_internal = restored.org_defaults_internal()?;
        assert_eq!(
            restored_internal.default_model.api_key.as_deref(),
            Some("sk-test-company-secret-4242")
        );

        Ok(())
    }

    #[test]
    fn personal_model_override_policy_and_effective_model_precedence(
    ) -> Result<(), Box<dyn std::error::Error>> {
        let state = WorkdeckState::with_demo_seed()?;
        let noop_save = |_: &PersistedWorkspaceSnapshot| Ok(());

        // 1. Initially org default is disabled & overrides are allowed -> personal default LocalOmlx wins.
        let initial_bob = state.resolve_effective_assistant_model("user-bob", false)?;
        assert_eq!(initial_bob.source, "personal");
        assert_eq!(
            initial_bob.config.provider_mode,
            ModelProviderMode::LocalOmlx
        );
        assert!(initial_bob.config.follow_provider_defaults());

        // 2. Member configures personal OpenAiCompatible model with secret api_key.
        let bob_public = state.update_personal_omlx_config_v2(
            "user-bob",
            false,
            OmlxConfigUpdate {
                provider_mode: Some(ModelProviderMode::OpenAiCompatible),
                enabled: Some(true),
                provider_name: Some("DeepSeek".into()),
                base_url: Some("https://api.example.com/v1".into()),
                model: Some("deepseek-chat".into()),
                max_tokens: Some(Some(4096)),
                temperature_pct: Some(Some(70)),
                api_key: Some("sk-test-bob-personal-key-0001".into()),
                ..OmlxConfigUpdate::default()
            },
            noop_save,
        )?;
        assert!(bob_public.api_key_configured);
        assert!(!bob_public.follow_provider_defaults);

        // Defense-in-depth: `personal_desk` and `redacted_for_backup` MUST NOT leak Bob's api_key,
        // while `personal_omlx_config_secret` and `personal_omlx_config_public` work accurately!
        let bob_desk = state.personal_desk("user-bob")?;
        assert!(bob_desk.omlx.api_key.is_none());
        let desk_json = serde_json::to_string(&bob_desk)?;
        assert!(!desk_json.contains("sk-test-bob-personal-key-0001"));
        let backup_json = serde_json::to_string(&state.export_snapshot()?.redacted_for_backup())?;
        assert!(!backup_json.contains("sk-test-bob-personal-key-0001"));
        assert!(
            state
                .personal_omlx_config_public("user-bob")?
                .api_key_configured
        );
        assert_eq!(
            state
                .personal_omlx_config_secret("user-bob")?
                .api_key
                .as_deref(),
            Some("sk-test-bob-personal-key-0001")
        );

        let eff_bob_personal = state.resolve_effective_assistant_model("user-bob", false)?;
        assert_eq!(eff_bob_personal.source, "personal");
        assert_eq!(eff_bob_personal.config.model, "deepseek-chat");
        assert_eq!(
            eff_bob_personal.config.api_key.as_deref(),
            Some("sk-test-bob-personal-key-0001")
        );
        let eff_dbg = format!("{eff_bob_personal:?}");
        assert!(eff_dbg.contains("[REDACTED]"));
        assert!(!eff_dbg.contains("sk-test-bob-personal-key-0001"));
        let eff_summary = eff_bob_personal.to_public_summary();
        assert_eq!(eff_summary.source, "personal");
        assert!(eff_summary.api_key_configured);
        let summary_json = serde_json::to_string(&eff_summary)?;
        assert!(!summary_json.contains("sk-test-bob-personal-key-0001"));

        // 3. Admin configures enabled company default model (overrides still allowed).
        let _ = state.update_org_defaults(
            "user-alice",
            OrgDefaultsUpdate {
                allow_personal_model_override: Some(true),
                default_model: Some(OmlxConfigUpdate {
                    provider_mode: Some(ModelProviderMode::OpenAiCompatible),
                    enabled: Some(true),
                    provider_name: Some("Corp Gateway".into()),
                    base_url: Some("https://corp-ai.example.org/v1".into()),
                    model: Some("corp-qwen3".into()),
                    api_key: Some("sk-test-corp-secret-7777".into()),
                    ..OmlxConfigUpdate::default()
                }),
                ..OrgDefaultsUpdate::default()
            },
        )?;

        // Bob's explicit personal config still takes precedence while overrides are allowed.
        assert_eq!(
            state
                .resolve_effective_assistant_model("user-bob", false)?
                .source,
            "personal"
        );

        // If Bob switches to CompanyDefault mode, he resolves to company_default with corp key internally.
        let _ = state.update_personal_omlx_config_v2(
            "user-bob",
            false,
            OmlxConfigUpdate {
                provider_mode: Some(ModelProviderMode::CompanyDefault),
                enabled: Some(true),
                base_url: Some(String::new()),
                ..OmlxConfigUpdate::default()
            },
            noop_save,
        )?;
        let eff_company = state.resolve_effective_assistant_model("user-bob", false)?;
        assert_eq!(eff_company.source, "company_default");
        assert_eq!(eff_company.config.model, "corp-qwen3");
        assert_eq!(
            eff_company.config.api_key.as_deref(),
            Some("sk-test-corp-secret-7777")
        );
        let corp_summary_json = serde_json::to_string(&eff_company.to_public_summary())?;
        assert!(!corp_summary_json.contains("sk-test-corp-secret-7777"));

        // If Bob disables his personal LocalOmlx (enabled=false), fallback resolves to company_default!
        let _ = state.update_personal_omlx_config_v2(
            "user-bob",
            false,
            OmlxConfigUpdate {
                provider_mode: Some(ModelProviderMode::LocalOmlx),
                enabled: Some(false),
                base_url: Some("http://127.0.0.1:8000".into()),
                ..OmlxConfigUpdate::default()
            },
            noop_save,
        )?;
        assert_eq!(
            state
                .resolve_effective_assistant_model("user-bob", false)?
                .source,
            "company_default"
        );

        // 4. Admin locks down `allow_personal_model_override = false`.
        let _ = state.update_org_defaults(
            "user-alice",
            OrgDefaultsUpdate {
                allow_personal_model_override: Some(false),
                default_model: Some(OmlxConfigUpdate {
                    provider_mode: Some(ModelProviderMode::OpenAiCompatible),
                    enabled: Some(true),
                    provider_name: Some("Corp Gateway".into()),
                    base_url: Some("https://corp-ai.example.org/v1".into()),
                    model: Some("corp-qwen3".into()),
                    api_key: None,
                    clear_api_key: false,
                    ..OmlxConfigUpdate::default()
                }),
                ..OrgDefaultsUpdate::default()
            },
        )?;

        // Non-admin Bob is forbidden from saving LocalOmlx or OpenAiCompatible overrides
        // via BOTH v2 AND legacy `update_personal_omlx_config`!
        assert!(matches!(
            state.update_personal_omlx_config_v2(
                "user-bob",
                false,
                OmlxConfigUpdate {
                    provider_mode: Some(ModelProviderMode::LocalOmlx),
                    enabled: Some(true),
                    base_url: Some("http://127.0.0.1:8000".into()),
                    ..OmlxConfigUpdate::default()
                },
                noop_save,
            ),
            Err(WorkdeckError::Forbidden(_))
        ));
        assert!(matches!(
            state.update_personal_omlx_config(
                "user-bob",
                OmlxConfig {
                    provider_mode: ModelProviderMode::LocalOmlx,
                    ..OmlxConfig::default()
                },
                noop_save,
            ),
            Err(WorkdeckError::Forbidden(_))
        ));

        // Non-admin Bob CAN still save CompanyDefault mode & preferences atomically.
        let (atomic_prefs, atomic_model) = state.update_personal_settings_atomic(
            "user-bob",
            false,
            Some(PersonalPreferences {
                onboarding_completed: true,
                ..PersonalPreferences::default()
            }),
            Some(OmlxConfigUpdate {
                provider_mode: Some(ModelProviderMode::CompanyDefault),
                enabled: Some(true),
                base_url: Some(String::new()),
                ..OmlxConfigUpdate::default()
            }),
            noop_save,
        )?;
        assert!(atomic_prefs.onboarding_completed);
        assert_eq!(
            atomic_model.provider_mode,
            ModelProviderMode::CompanyDefault
        );

        // Admin Alice CAN still save her own personal override even when policy is locked!
        let alice_view = state.update_personal_omlx_config_v2(
            "user-alice",
            true,
            OmlxConfigUpdate {
                provider_mode: Some(ModelProviderMode::LocalOmlx),
                enabled: Some(true),
                provider_name: Some("oMLX".into()),
                base_url: Some("http://127.0.0.1:8000".into()),
                model: Some("qwen3-8b".into()),
                ..OmlxConfigUpdate::default()
            },
            noop_save,
        )?;
        assert_eq!(alice_view.provider_mode, ModelProviderMode::LocalOmlx);
        assert_eq!(
            state
                .resolve_effective_assistant_model("user-alice", true)?
                .source,
            "personal"
        );

        // Non-admin Carol (even without touching her desk) resolves to company_default under lock.
        let eff_carol = state.resolve_effective_assistant_model("user-carol", false)?;
        assert_eq!(eff_carol.source, "company_default");
        assert_eq!(eff_carol.config.model, "corp-qwen3");

        // If company default is disabled while override is locked, non-admin resolves to unconfigured.
        let _ = state.update_org_defaults(
            "user-alice",
            OrgDefaultsUpdate {
                allow_personal_model_override: Some(false),
                default_model: Some(OmlxConfigUpdate {
                    provider_mode: Some(ModelProviderMode::OpenAiCompatible),
                    enabled: Some(false),
                    provider_name: Some("Corp Gateway".into()),
                    base_url: Some("https://corp-ai.example.org/v1".into()),
                    model: Some("corp-qwen3".into()),
                    api_key: None,
                    clear_api_key: false,
                    ..OmlxConfigUpdate::default()
                }),
                ..OrgDefaultsUpdate::default()
            },
        )?;
        let eff_unconfigured = state.resolve_effective_assistant_model("user-carol", false)?;
        assert_eq!(eff_unconfigured.source, "unconfigured");
        assert!(!eff_unconfigured.config.enabled);
        assert!(eff_unconfigured.config.api_key.is_none());

        Ok(())
    }

    #[test]
    fn personal_preferences_and_onboarding_persist_across_snapshots(
    ) -> Result<(), Box<dyn std::error::Error>> {
        let state = WorkdeckState::with_demo_seed()?;
        let default_desk = state.personal_desk("user-bob")?;
        assert!(!default_desk.preferences.onboarding_completed);
        assert_eq!(default_desk.preferences.default_currency, "CNY");
        assert_eq!(default_desk.preferences.landing_view, "today");
        assert_eq!(default_desk.preferences.briefing_hour_local, 9);

        let updated_prefs = state.update_personal_preferences(
            "user-bob",
            PersonalPreferences {
                onboarding_completed: true,
                default_currency: "EUR".into(),
                default_language: "en".into(),
                landing_view: "mail".into(),
                desktop_notifications: true,
                briefing_hour_local: 8,
            },
            |_| Ok(()),
        )?;
        assert!(updated_prefs.onboarding_completed);
        assert_eq!(updated_prefs.default_currency, "EUR");
        assert_eq!(updated_prefs.briefing_hour_local, 8);

        // Invalid preferences are rejected without mutating stored state.
        assert!(matches!(
            state.update_personal_preferences(
                "user-bob",
                PersonalPreferences {
                    briefing_hour_local: 25,
                    ..PersonalPreferences::default()
                },
                |_| Ok(()),
            ),
            Err(WorkdeckError::InvalidInput(_))
        ));

        // Roundtrip through JSON snapshot.
        let snap_json = serde_json::to_string(&state.export_snapshot()?)?;
        let decoded: PersistedWorkspaceSnapshot = serde_json::from_str(&snap_json)?;
        let restored = WorkdeckState::new(WorkdeckConfig::default())?;
        restored.restore_from_snapshot(decoded)?;

        let restored_desk = restored.personal_desk("user-bob")?;
        assert_eq!(restored_desk.preferences, updated_prefs);
        Ok(())
    }

    #[test]
    fn notifications_feed_enforces_owner_and_private_channel_isolation_and_read_only(
    ) -> Result<(), Box<dyn std::error::Error>> {
        let state = WorkdeckState::with_demo_seed()?;
        let now = Utc::now();
        let alice = "user-alice";
        let bob = "user-bob";

        // 1. Approval awaiting Alice.
        let appr = state.submit_approval(SubmitApprovalInput {
            template_id: "tpl-expense".into(),
            category: ApprovalCategory::Expense,
            title: "Server Rack PSU Reimbursement".into(),
            requester_id: bob.into(),
            fields: std::collections::BTreeMap::from([("amount".into(), "900".into())]),
            attachments: Vec::new(),
            stages: vec![ApprovalStageInput {
                label: "Owner Sign-off".into(),
                approver_id: alice.into(),
            }],
        })?;

        // 2. Due personal reminder for Alice.
        let rem = state.create_personal_reminder(
            alice,
            CreateReminderInput {
                title: "Submit quarterly tax filing".into(),
                notes: "Due today".into(),
                due_at: now - chrono::Duration::hours(2),
                recurrence: ReminderRecurrence::Once,
                source_ref: None,
            },
            |_| Ok(()),
        )?;

        // 3. Pending L2 agent consent on Alice's thread.
        let thread =
            state.create_agent_thread(alice, "Daily Ops".into(), None, None, |_| Ok(()))?;
        let _ = state.register_thread_proposed_action(
            alice,
            &thread.id,
            "call-cal-1".into(),
            "local_omlx".into(),
            "Schedule review".into(),
            "Create calendar event: Pilot Review".into(),
            ProposedActionKind::CreateCalendarEvent {
                title: "Pilot Review".into(),
                start_at: now + chrono::Duration::hours(2),
                end_at: now + chrono::Duration::hours(3),
                location: "Room 301".into(),
                room: None,
                description: "Agenda".into(),
            },
            |_| Ok(()),
        )?;

        // 4. Unread mail delivered to Alice.
        let _ = state.deliver_system_mail(
            Some(alice),
            "noreply@example.com",
            "alice@example.com",
            "Unread Invoice Notice",
            "Please review your invoice.",
            None,
        )?;

        // 5. Public mention for Alice, plus a private-channel mention targeting @bob where Bob is NOT a member.
        let _ = state.post_message(
            DEFAULT_GENERAL_CHANNEL.into(),
            "bob@example.com".into(),
            "Hey @alice please check the roadmap!".into(),
            None,
        )?;
        let secret_ch = state.create_channel(
            "secret-exec".into(),
            "Alice only".into(),
            ChannelKind::Private,
            vec![alice.into()],
            alice.into(),
        )?;
        let _ = state.post_message(
            secret_ch.name.clone(),
            "alice@example.com".into(),
            "Discussing @bob confidentially without Bob".into(),
            None,
        )?;

        let feed_a1 = state.list_notifications(alice, now)?;
        assert!(feed_a1.counts.approvals >= 1);
        assert_eq!(feed_a1.counts.reminders, 1);
        assert_eq!(feed_a1.counts.agent_consents, 1);
        assert!(feed_a1.counts.unread_mail >= 1);
        assert!(feed_a1.counts.mentions >= 1);
        assert_eq!(
            feed_a1.total_unread,
            feed_a1.counts.approvals
                + feed_a1.counts.reminders
                + feed_a1.counts.agent_consents
                + feed_a1.counts.unread_mail
                + feed_a1.counts.mentions
        );
        assert!(feed_a1.items.len() <= MAX_NOTIFICATION_ITEMS);
        assert!(feed_a1
            .items
            .iter()
            .any(|i| i.kind == NotificationKind::Approval && i.target_id == appr.id));
        assert!(feed_a1
            .items
            .iter()
            .any(|i| i.kind == NotificationKind::Reminder && i.target_id == rem.id.to_string()));
        assert!(feed_a1
            .items
            .iter()
            .any(|i| i.kind == NotificationKind::AgentConsent && i.target_id == thread.id));

        // Reading notifications must NEVER implicitly mark anything read or approved.
        let feed_a2 = state.list_notifications(alice, now)?;
        assert_eq!(feed_a1, feed_a2);

        // Bob must NEVER see Alice's reminder, agent consent, mail, or private-channel mention!
        let feed_bob = state.list_notifications(bob, now)?;
        assert_eq!(feed_bob.counts.reminders, 0);
        assert_eq!(feed_bob.counts.agent_consents, 0);
        let bob_json = serde_json::to_string(&feed_bob)?;
        assert!(!bob_json.contains("Submit quarterly tax filing"));
        assert!(!bob_json.contains("Create calendar event: Pilot Review"));
        assert!(!bob_json.contains("Unread Invoice Notice"));
        assert!(!bob_json.contains("Discussing @bob confidentially"));
        assert!(!bob_json.contains(&secret_ch.id));
        Ok(())
    }

    #[test]
    fn calendar_ics_batch_export_and_drive_folder_rename_enforce_permissions_and_audit(
    ) -> Result<(), Box<dyn std::error::Error>> {
        let state = WorkdeckState::with_demo_seed()?;
        let ics = state.export_calendar_ics()?;
        assert!(ics.starts_with("BEGIN:VCALENDAR\r\n"));
        assert!(ics.ends_with("END:VCALENDAR\r\n"));
        assert!(ics.contains("BEGIN:VEVENT\r\n"));

        // Active member/owner can rename a Company folder and emits a Cordon audit event.
        let before_audit = state.audit_log().len()?;
        let folder = state.create_drive_folder(
            "Q1 Specs".into(),
            None,
            DriveScope::Company,
            None,
            "user-alice".into(),
        )?;
        let renamed =
            state.rename_drive_folder("user-alice", &folder.id, "Q1 Final Specs".into())?;
        assert_eq!(renamed.name, "Q1 Final Specs");
        assert_eq!(state.audit_log().len()?, before_audit + 1);
        assert!(state.audit_log().verify_chain()?);

        // Validation: empty, control chars, >120 chars, and duplicate sibling rejected.
        assert!(matches!(
            state.rename_drive_folder("user-alice", &folder.id, "   ".into()),
            Err(WorkdeckError::InvalidInput(_))
        ));
        assert!(matches!(
            state.rename_drive_folder("user-alice", &folder.id, "Bad\nName".into()),
            Err(WorkdeckError::InvalidInput(_))
        ));
        assert!(matches!(
            state.rename_drive_folder("user-alice", &folder.id, "a".repeat(121)),
            Err(WorkdeckError::InvalidInput(_))
        ));
        assert!(matches!(
            state.rename_drive_folder("user-alice", &folder.id, "Company Shared".into()),
            Err(WorkdeckError::Conflict(_))
        ));

        // Personal folder isolation: neither a Member nor an Admin non-owner can rename another user's Personal folder.
        let bob = state.create_user(
            "carol-member@example.com".into(),
            "Carol Member".into(),
            "Engineer".into(),
            None,
            UserRole::Member,
            "test-hash".into(),
        )?;
        let other_admin = state.create_user(
            "dan-admin@example.com".into(),
            "Dan Admin".into(),
            "Administrator".into(),
            None,
            UserRole::Admin,
            "test-hash".into(),
        )?;
        let guest = state.create_user(
            "guest-user@example.com".into(),
            "Guest User".into(),
            "External Guest".into(),
            None,
            UserRole::Guest,
            "test-hash".into(),
        )?;
        let alice_personal = state.create_drive_folder(
            "Alice Private".into(),
            None,
            DriveScope::Personal,
            None,
            "user-alice".into(),
        )?;
        assert!(matches!(
            state.rename_drive_folder(&bob.id, &alice_personal.id, "Hijacked".into()),
            Err(WorkdeckError::Forbidden(_))
        ));
        assert!(matches!(
            state.rename_drive_folder(&other_admin.id, &alice_personal.id, "Admin Hijack".into()),
            Err(WorkdeckError::Forbidden(_))
        ));
        assert!(matches!(
            state.rename_drive_folder(&guest.id, &folder.id, "Guest Rename".into()),
            Err(WorkdeckError::Forbidden(_))
        ));
        let own_renamed = state.rename_drive_folder(
            "user-alice",
            &alice_personal.id,
            "Alice Private 2026".into(),
        )?;
        assert_eq!(own_renamed.name, "Alice Private 2026");
        Ok(())
    }

    #[test]
    fn colliding_private_channel_id_never_leaks_mentions_or_recent_messages_into_visible_channel(
    ) -> Result<(), Box<dyn std::error::Error>> {
        let state = WorkdeckState::with_demo_seed()?;
        let alice = "user-alice";
        let bob = "user-bob";

        // Simulate a snapshot where a non-visible private channel has an exact `id` colliding
        // with a visible public channel's normalized slug/name (`#collision-slug`).
        let mut snap = state.export_snapshot()?;
        let now = Utc::now();
        snap.channels.push(Channel {
            id: "pub-collision".into(),
            name: "#collision-slug".into(),
            topic: "Public channel".into(),
            kind: ChannelKind::Public,
            member_ids: vec![alice.into(), bob.into()],
            created_by: alice.into(),
            created_at: now,
        });
        snap.channels.push(Channel {
            id: "collision-slug".into(),
            name: "#private-collision-only".into(),
            topic: "Private Alice-only channel".into(),
            kind: ChannelKind::Private,
            member_ids: vec![alice.into()],
            created_by: alice.into(),
            created_at: now,
        });
        snap.messages.push(ChannelMessage {
            id: "msg-private-collision".into(),
            channel: "collision-slug".into(),
            author: "alice@example.com".into(),
            body: "Secret @bob private collision payload".into(),
            created_at: now,
            card: None,
            author_id: Some(alice.into()),
            thread_root_id: None,
            reply_count: 0,
            reactions: std::collections::BTreeMap::new(),
            attachments: Vec::new(),
            mentions: vec!["bob".into()],
            edited_at: None,
            deleted: false,
            read_by: std::collections::BTreeSet::from([alice.to_owned()]),
        });
        state.restore_from_snapshot(snap)?;

        // Bob MUST NOT receive a notification for the private channel's @mention.
        let bob_notifs = state.list_notifications(bob, now)?;
        let bob_notifs_json = serde_json::to_string(&bob_notifs)?;
        assert!(!bob_notifs_json.contains("Secret @bob private collision payload"));
        assert!(!bob_notifs_json.contains("msg-private-collision"));

        // Bob MUST NOT see the private channel's message inside `#collision-slug` via workspace.list_channels!
        let bob_channels = state.execute_l0_agent_tool(
            bob,
            "workspace.list_channels",
            &serde_json::json!({ "limit": 20, "include_recent_messages": true }),
        )?;
        let bob_ch_json = serde_json::to_string(&bob_channels.data)?;
        assert!(!bob_ch_json.contains("Secret @bob private collision payload"));
        assert!(!bob_ch_json.contains("msg-private-collision"));

        // Alice (member of the private channel) still sees it strictly on the private channel.
        let alice_channels = state.execute_l0_agent_tool(
            alice,
            "workspace.list_channels",
            &serde_json::json!({ "limit": 20, "include_recent_messages": true }),
        )?;
        let priv_ch = alice_channels.data["channels"]
            .as_array()
            .into_iter()
            .flatten()
            .find(|c| c["id"] == "collision-slug");
        assert_eq!(
            priv_ch.and_then(|c| c["recent_messages"][0]["id"].as_str()),
            Some("msg-private-collision")
        );
        let pub_ch = alice_channels.data["channels"]
            .as_array()
            .into_iter()
            .flatten()
            .find(|c| c["id"] == "pub-collision");
        assert_eq!(
            pub_ch.and_then(|c| c["recent_messages"].as_array().map(Vec::len)),
            Some(0)
        );
        Ok(())
    }
}

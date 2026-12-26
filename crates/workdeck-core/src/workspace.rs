//! Agent-Native office workspace collaboration store uniting organization directory,
//! team messenger, dual-representation Workgraph documents with revision history & comments,
//! Kanban tasks, multi-stage OA approvals, calendar & conference room booking, and snapshots.

use std::collections::{BTreeMap, BTreeSet};

use chrono::{DateTime, Duration, Utc};
use cordon_core::{canonical_json_digest, AuditEvent, AuditOutcome, RiskTier};
use serde::{Deserialize, Serialize};
use serde_json::json;
use uuid::Uuid;
use workgraph_schema::{
    Block, BlockKind, CalloutTone, Document, DocumentPatch, EntityKind, EntityRef, InteractiveCard,
    WorkspaceGraph,
};

use crate::approvals::{
    build_oa_approval_card, default_approval_templates, ApprovalCategory, ApprovalInstance,
    ApprovalOverallStatus, ApprovalStage, ApprovalStageInput, ApprovalStageStatus,
    ApprovalTemplate, SubmitApprovalInput, DEFAULT_APPROVALS_CHANNEL,
};
use crate::calendar::{
    generate_meeting_room_code, AttendeeRsvp, CalendarEvent, CalendarEventUpdate,
    CreateCalendarEventInput, RsvpStatus,
};
use crate::drive::{
    AddDriveFileInput, DriveFile, DriveFolder, DriveScope, DriveStore,
    DEFAULT_IT_RUNBOOKS_FOLDER_ID, DEFAULT_MEETING_DECKS_FOLDER_ID,
};
use crate::error::WorkdeckError;
use crate::infra::{
    DnsRecordSpec, DomainDnsAudit, InfraManager, MailServerConfig, ManagedDomain, ManagedServer,
    PublicMailServerConfigView, PublicManagedDomainView, PublicManagedServerView,
    ServerHealthStatus, UpsertManagedDomainInput, UpsertManagedServerInput,
};
use crate::integrations::{
    validate_llm_config, validate_oidc_config, validate_org_defaults, validate_registration_policy,
    LlmProviderConfig, OidcProviderConfig, OrgDefaultsConfig, OrgDefaultsUpdate,
    PublicLlmConfigView, PublicOidcConfigView, PublicOrgDefaultsView, RegistrationPolicyConfig,
};
use crate::mail::{
    generate_ics_invite, InboundMailInput, MailDeliveryMode, MailFolder, MailMessage, MailStore,
    SendMailInput,
};
use crate::messenger::{
    extract_mentions, format_channel_display_name, mark_message_read_on, normalize_channel_key,
    paginate_messages, BlobMetadata, Channel, ChannelKind, PostMessageInput,
    DEFAULT_ENGINEERING_CHANNEL, DEFAULT_GENERAL_CHANNEL,
};
use crate::notifications::{
    NotificationCounts, NotificationFeed, NotificationKind, NotificationSeverity,
    UnifiedNotificationItem, MAX_NOTIFICATION_ITEMS,
};
use crate::org::{
    generate_invite_code, Department, InviteToken, PublicUserView, UserAccount, UserRole,
};
use crate::personal::{AgentEventKind, ProposedActionStatus};
use crate::snapshot::{PersistedWorkspaceSnapshot, SNAPSHOT_SCHEMA_VERSION};
use crate::tasks::{CreateTaskInput, TaskFilter, TaskItem, TaskPriority, TaskStatus, TaskUpdate};
use crate::webhooks::{
    CreatedIncomingWebhook, CreatedOutgoingWebhook, IncomingWebhook, OutgoingWebhook,
    PublicIncomingWebhookView, PublicOutgoingWebhookView, WebhookDeliveryRecord, WebhookManager,
};

pub use crate::messenger::ChannelMessage;

/// Default office operations channel seeded in demo mode.
pub const DEFAULT_OPS_CHANNEL: &str = "#ops-conference-rooms";

/// Default seeded conference room runbook document identifier.
pub const DEMO_RUNBOOK_DOC_ID: &str = "doc-room-301-ops";

/// Secondary seeded collaborative product roadmap document identifier.
pub const DEMO_ROADMAP_DOC_ID: &str = "doc-q2-workspace-roadmap";

/// Default simulated conference panel identifier.
pub const DEMO_PANEL_ID: &str = "panel-room-301";

/// Collaborative wiki / document space organizing workspace documents.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DocSpace {
    /// Unique space identifier (e.g., `"space-ops"`).
    pub id: String,
    /// Display name of the document space.
    pub name: String,
    /// Brief description of the space's contents.
    pub description: String,
}

/// Collaborative comment anchored to a workspace [`Document`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DocComment {
    /// Unique comment identifier.
    pub id: String,
    /// Target document identifier (e.g., `"doc-room-301-ops"`).
    pub doc_id: String,
    /// Author user identifier or email.
    pub author_id: String,
    /// Comment text body.
    pub body: String,
    /// UTC creation timestamp.
    pub created_at: DateTime<Utc>,
}

/// Immutable historical revision record captured on every document import or patch.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DocRevisionRecord {
    /// Monotonic document revision number matching [`Document::revision`].
    pub revision: u64,
    /// Author who created or patched this revision.
    pub author: String,
    /// Human-readable change summary.
    pub summary: String,
    /// Full rendered Markdown snapshot at this revision.
    pub markdown_snapshot: String,
    /// UTC timestamp when this revision was recorded.
    pub created_at: DateTime<Utc>,
}

/// Bidirectional backlink snapshot for a canonical `workgraph://<kind>/<id>` URI.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BacklinksView {
    /// Canonical URI queried.
    pub uri: String,
    /// Entities (documents, interactive cards, and tasks) linking TO `uri`.
    pub incoming: Vec<String>,
    /// Entities directly referenced BY `uri`.
    pub outgoing: Vec<String>,
}

/// In-memory Agent-Native office workspace store managing organization directory, channels,
/// threaded messages, documents (with spaces, comments, and revision history), Kanban tasks,
/// multi-stage OA approvals, calendar/room bookings, blob metadata, and [`WorkspaceGraph`]
/// bidirectional backlinks.
#[derive(Debug)]
pub struct WorkspaceStore {
    pub(crate) personal: crate::personal::PersonalState,
    organization_name: String,
    initialized: bool,
    departments: Vec<Department>,
    users: Vec<UserAccount>,
    invites: Vec<InviteToken>,
    channels: Vec<Channel>,
    graph: WorkspaceGraph,
    document_ids: BTreeSet<String>,
    doc_spaces: Vec<DocSpace>,
    doc_comments: Vec<DocComment>,
    doc_history: BTreeMap<String, Vec<DocRevisionRecord>>,
    messages: Vec<ChannelMessage>,
    tasks: Vec<TaskItem>,
    task_outgoing: BTreeMap<EntityRef, BTreeSet<EntityRef>>,
    task_incoming: BTreeMap<EntityRef, BTreeSet<EntityRef>>,
    approval_templates: Vec<ApprovalTemplate>,
    approvals: Vec<ApprovalInstance>,
    calendar_events: Vec<CalendarEvent>,
    blobs_meta: Vec<BlobMetadata>,
    webhooks: WebhookManager,
    llm_config: LlmProviderConfig,
    pub(crate) llm_binding: Option<Uuid>,
    oidc_config: OidcProviderConfig,
    mail: MailStore,
    drive: DriveStore,
    registration_policy: RegistrationPolicyConfig,
    org_defaults: OrgDefaultsConfig,
    infra: InfraManager,
}

impl Default for WorkspaceStore {
    fn default() -> Self {
        Self {
            organization_name: "Workdeck Workspace".to_string(),
            personal: Default::default(),
            initialized: false,
            departments: Vec::new(),
            users: Vec::new(),
            invites: Vec::new(),
            channels: Vec::new(),
            graph: WorkspaceGraph::new(),
            document_ids: BTreeSet::new(),
            doc_spaces: Vec::new(),
            doc_comments: Vec::new(),
            doc_history: BTreeMap::new(),
            messages: Vec::new(),
            tasks: Vec::new(),
            task_outgoing: BTreeMap::new(),
            task_incoming: BTreeMap::new(),
            approval_templates: default_approval_templates(),
            approvals: Vec::new(),
            calendar_events: Vec::new(),
            blobs_meta: Vec::new(),
            webhooks: WebhookManager::new(),
            llm_config: LlmProviderConfig::default(),
            llm_binding: None,
            oidc_config: OidcProviderConfig::default(),
            mail: MailStore::new(),
            drive: DriveStore::new(),
            registration_policy: RegistrationPolicyConfig::default(),
            org_defaults: OrgDefaultsConfig::default(),
            infra: InfraManager::new(),
        }
    }
}

impl WorkspaceStore {
    /// Creates an empty [`WorkspaceStore`] pre-seeded with the 4 standard OA approval templates.
    pub fn new() -> Self {
        Self::default()
    }

    /// Exports the complete workspace state as a JSON-serializable [`PersistedWorkspaceSnapshot`].
    pub fn to_snapshot(&self) -> PersistedWorkspaceSnapshot {
        PersistedWorkspaceSnapshot {
            schema_version: SNAPSHOT_SCHEMA_VERSION,
            operations: Default::default(),
            personal: self.personal.clone(),
            organization_name: self.organization_name.clone(),
            initialized: self.initialized,
            departments: self.departments.clone(),
            users: self.users.clone(),
            invites: self.invites.clone(),
            channels: self.channels.clone(),
            messages: self.messages.clone(),
            doc_spaces: self.doc_spaces.clone(),
            documents: self.list_documents(),
            doc_comments: self.doc_comments.clone(),
            doc_history: self.doc_history.clone(),
            tasks: self.tasks.clone(),
            approval_templates: self.approval_templates.clone(),
            approvals: self.approvals.clone(),
            calendar_events: self.calendar_events.clone(),
            blobs_meta: self.blobs_meta.clone(),
            incoming_webhooks: self.webhooks.incoming_records().to_vec(),
            outgoing_webhooks: self.webhooks.outgoing_records().to_vec(),
            webhook_deliveries: self.webhooks.delivery_records().to_vec(),
            llm_config: if self.llm_binding.is_some() {
                LlmProviderConfig {
                    api_key: None,
                    ..self.llm_config.clone()
                }
            } else {
                self.llm_config.clone()
            },
            llm_binding: self.llm_binding,
            oidc_config: self.oidc_config.clone(),
            mail_messages: self.mail.all_messages().to_vec(),
            drive_folders: self.drive.folders().to_vec(),
            drive_files: self.drive.files().to_vec(),
            registration_policy: self.registration_policy.clone(),
            org_defaults: self.org_defaults.clone(),
            infra: self.infra.clone(),
        }
    }

    /// Reconstructs a [`WorkspaceStore`] from a [`PersistedWorkspaceSnapshot`], rebuilding
    /// the [`WorkspaceGraph`] document/card indexes and bidirectional task link tables.
    pub fn from_snapshot(snapshot: PersistedWorkspaceSnapshot) -> Result<Self, WorkdeckError> {
        if snapshot.schema_version > SNAPSHOT_SCHEMA_VERSION {
            return Err(WorkdeckError::InvalidInput(format!(
                "unsupported workspace snapshot version {} (maximum supported: {})",
                snapshot.schema_version, SNAPSHOT_SCHEMA_VERSION
            )));
        }
        snapshot.personal.validate()?;
        validate_org_defaults(&snapshot.org_defaults)?;
        let mut store = Self {
            personal: snapshot.personal,
            organization_name: snapshot.organization_name,
            initialized: snapshot.initialized,
            departments: snapshot.departments,
            users: snapshot.users,
            invites: snapshot.invites,
            channels: snapshot.channels,
            graph: WorkspaceGraph::new(),
            document_ids: BTreeSet::new(),
            doc_spaces: snapshot.doc_spaces,
            doc_comments: snapshot.doc_comments,
            doc_history: snapshot.doc_history,
            messages: snapshot.messages,
            tasks: Vec::new(),
            task_outgoing: BTreeMap::new(),
            task_incoming: BTreeMap::new(),
            approval_templates: snapshot.approval_templates,
            approvals: snapshot.approvals,
            calendar_events: snapshot.calendar_events,
            blobs_meta: snapshot.blobs_meta,
            webhooks: WebhookManager::from_parts(
                snapshot.incoming_webhooks,
                snapshot.outgoing_webhooks,
                snapshot.webhook_deliveries,
            ),
            llm_config: snapshot.llm_config,
            llm_binding: snapshot.llm_binding,
            oidc_config: snapshot.oidc_config,
            mail: MailStore::from_messages(snapshot.mail_messages),
            drive: DriveStore::from_parts(snapshot.drive_folders, snapshot.drive_files),
            registration_policy: snapshot.registration_policy,
            org_defaults: snapshot.org_defaults,
            infra: snapshot.infra,
        };

        for doc in snapshot.documents {
            let id = doc.doc_ref.id.clone();
            store.graph.insert_document(doc)?;
            store.document_ids.insert(id);
        }

        for msg in &store.messages {
            if let Some(ref card) = msg.card {
                store.graph.insert_card(card.clone())?;
            }
        }

        // Old exports used chat-message references for mail. Only upgrade
        // an unambiguous pair with the original source URI and reverse link.
        let mail_links: BTreeSet<_> = store
            .mail
            .all_messages()
            .iter()
            .filter_map(|m| m.linked_task_id.as_ref().map(|t| (t.clone(), m.id.clone())))
            .collect();
        for mut task in snapshot.tasks {
            if let Some(id) = task
                .description
                .lines()
                .next()
                .and_then(|s| s.strip_prefix("Source: workgraph://mail/"))
            {
                if mail_links.contains(&(task.id.clone(), id.to_string()))
                    && !store.messages.iter().any(|m| m.id == id)
                {
                    for source in &mut task.linked_entities {
                        if source.kind == EntityKind::Message && source.id == id {
                            *source = EntityRef::new(EntityKind::Mail, id)?;
                        }
                    }
                }
            }
            let task_ref = task.entity_ref()?;
            let targets: BTreeSet<EntityRef> = task.linked_entities.iter().cloned().collect();
            store.update_task_edges(&task_ref, targets);
            store.tasks.push(task);
        }

        Ok(store)
    }

    /// Populates rich, clean RFC 5737 / RFC 2606 demo workspace content:
    /// - 3 departments (`Engineering`, `IT Operations`, `Product`)
    /// - 3 demo users (`alice@example.com` Admin, `bob@example.com` Member, `carol@example.com` Operator)
    /// - 4 channels (`general`, `engineering`, `ops-conference-rooms`, `approvals`)
    /// - Threaded demo discussions & emoji reactions
    /// - 2 document spaces, 2 collaborative documents (with revision history & comments)
    /// - 4 Kanban tasks spanning all 4 columns (`Backlog`, `InProgress`, `InReview`, `Done`)
    /// - 4 OA approval templates + 1 pending 2-stage OA approval posted to `#approvals`
    /// - 2 calendar meetings (one bound to `panel-room-301`)
    pub fn seed_demo(&mut self) -> Result<(), WorkdeckError> {
        let now = Utc::now();
        self.organization_name = "Workdeck Demo Workspace".to_string();
        self.initialized = true;
        if self.approval_templates.is_empty() {
            self.approval_templates = default_approval_templates();
        }

        // 1. Departments
        self.departments = vec![
            Department {
                id: "dept-eng".into(),
                name: "Engineering".into(),
                parent_id: None,
                lead_user_id: Some("user-alice".into()),
            },
            Department {
                id: "dept-it-ops".into(),
                name: "IT Operations".into(),
                parent_id: None,
                lead_user_id: Some("user-carol".into()),
            },
            Department {
                id: "dept-product".into(),
                name: "Product".into(),
                parent_id: None,
                lead_user_id: Some("user-bob".into()),
            },
        ];

        // 2. Demo users (RFC 2606 @example.com placeholders)
        self.users = vec![
            UserAccount {
                id: "user-alice".into(),
                email: "alice@example.com".into(),
                display_name: "Alice Chen".into(),
                title: "VP of Engineering".into(),
                department_id: Some("dept-eng".into()),
                role: UserRole::Admin,
                password_hash: "demo-seed-placeholder-hash".into(),
                active: true,
                created_at: now - Duration::days(30),
                totp_enabled: false,
                totp_secret_b32: None,
                totp_recovery_hashes: Vec::new(),
                oidc_subject: None,
            },
            UserAccount {
                id: "user-bob".into(),
                email: "bob@example.com".into(),
                display_name: "Bob Lin".into(),
                title: "Staff Product Manager".into(),
                department_id: Some("dept-product".into()),
                role: UserRole::Member,
                password_hash: "demo-seed-placeholder-hash".into(),
                active: true,
                created_at: now - Duration::days(24),
                totp_enabled: false,
                totp_secret_b32: None,
                totp_recovery_hashes: Vec::new(),
                oidc_subject: None,
            },
            UserAccount {
                id: "user-carol".into(),
                email: "carol@example.com".into(),
                display_name: "Carol Wu".into(),
                title: "Lead IT Operations Engineer".into(),
                department_id: Some("dept-it-ops".into()),
                role: UserRole::Operator,
                password_hash: "demo-seed-placeholder-hash".into(),
                active: true,
                created_at: now - Duration::days(20),
                totp_enabled: false,
                totp_secret_b32: None,
                totp_recovery_hashes: Vec::new(),
                oidc_subject: None,
            },
        ];

        let all_members = vec![
            "user-alice".to_string(),
            "user-bob".to_string(),
            "user-carol".to_string(),
        ];

        // 3. Channels (general, engineering, ops-conference-rooms, approvals)
        self.channels = vec![
            Channel {
                id: "general".into(),
                name: DEFAULT_GENERAL_CHANNEL.into(),
                topic: "Company-wide announcements and daily sync".into(),
                kind: ChannelKind::Public,
                member_ids: all_members.clone(),
                created_by: "user-alice".into(),
                created_at: now - Duration::days(30),
            },
            Channel {
                id: "engineering".into(),
                name: DEFAULT_ENGINEERING_CHANNEL.into(),
                topic: "Architecture reviews, RFCs, and release engineering".into(),
                kind: ChannelKind::Public,
                member_ids: vec!["user-alice".into(), "user-carol".into()],
                created_by: "user-alice".into(),
                created_at: now - Duration::days(28),
            },
            Channel {
                id: "ops-conference-rooms".into(),
                name: DEFAULT_OPS_CHANNEL.into(),
                topic: "Android conference panel fleet health, wireless casting, and Waybook SOPs"
                    .into(),
                kind: ChannelKind::Public,
                member_ids: all_members.clone(),
                created_by: "user-carol".into(),
                created_at: now - Duration::days(25),
            },
            Channel {
                id: "approvals".into(),
                name: DEFAULT_APPROVALS_CHANNEL.into(),
                topic: "Multi-stage OA approval cards and Cordon L2 HITL audit notifications"
                    .into(),
                kind: ChannelKind::Public,
                member_ids: all_members,
                created_by: "user-alice".into(),
                created_at: now - Duration::days(25),
            },
        ];

        // 4. Document spaces & 2 collaborative documents
        self.doc_spaces = vec![
            DocSpace {
                id: "space-ops".into(),
                name: "IT & Panel Operations".into(),
                description: "Conference room runbooks, Weir OTA guides, and Waybook SOPs.".into(),
            },
            DocSpace {
                id: "space-eng".into(),
                name: "Engineering Wiki".into(),
                description: "Architecture decisions, quarterly roadmaps, and API contracts."
                    .into(),
            },
        ];

        let panel_ref = EntityRef::new(EntityKind::Endpoint, DEMO_PANEL_ID)?;
        let runbook = Document::new(
            DEMO_RUNBOOK_DOC_ID,
            "Conference Room 301 Panel Operations Runbook",
            vec![
                Block::new(
                    "b1",
                    BlockKind::Heading {
                        level: 2,
                        text: "Daily Verification Checklist".into(),
                    },
                )?,
                Block::new(
                    "b2",
                    BlockKind::ChecklistItem {
                        checked: false,
                        text: "Inspect panel thermal, battery, and Device Owner telemetry".into(),
                    },
                )?,
                Block::new(
                    "b3",
                    BlockKind::ChecklistItem {
                        checked: false,
                        text: "Verify 6-digit wireless casting receiver pairing flow".into(),
                    },
                )?,
                Block::new(
                    "b4",
                    BlockKind::ChecklistItem {
                        checked: false,
                        text: "Verify signed Weir Ed25519 APK manifest prior to OTA install".into(),
                    },
                )?,
                Block::new(
                    "b5",
                    BlockKind::Callout {
                        tone: CalloutTone::Warning,
                        text: "L2 actions (app restart, OTA install, reboot) require explicit human approval.\nL3 factory reset is permanently hard-denied.".into(),
                    },
                )?,
                Block::new(
                    "b6",
                    BlockKind::CodeFence {
                        language: "text".into(),
                        code: "Split-tunnel probe: verify.example.com:443\nAllowed prefixes: 198.51.100.0/24, 203.0.113.0/24\nOTA package: org.workdeck.panelagent".into(),
                    },
                )?,
                Block::new(
                    "b7",
                    BlockKind::EntityEmbed {
                        target: panel_ref.clone(),
                        caption: "Conference Room 301 Android Panel".into(),
                    },
                )?,
            ],
        )?;
        let runbook_ref = self.insert_document_with_history(
            runbook,
            "alice@example.com",
            "Seeded Conference Room 301 operations runbook",
        )?;

        let roadmap = Document::new(
            DEMO_ROADMAP_DOC_ID,
            "Q2 Agent-Native Office Workspace Roadmap",
            vec![
                Block::new(
                    "r1",
                    BlockKind::Heading {
                        level: 2,
                        text: "Core Collaboration Milestones".into(),
                    },
                )?,
                Block::new(
                    "r2",
                    BlockKind::ChecklistItem {
                        checked: true,
                        text: "Unified Cordon L0-L3 policy engine and SHA-256 audit chain".into(),
                    },
                )?,
                Block::new(
                    "r3",
                    BlockKind::ChecklistItem {
                        checked: false,
                        text: "Expand multi-stage OA approval center and smart room scheduling"
                            .into(),
                    },
                )?,
                Block::new(
                    "r4",
                    BlockKind::Callout {
                        tone: CalloutTone::Info,
                        text: "Every workspace mutation issued by Workdeck Copilot routes through the same Cordon consent bus.".into(),
                    },
                )?,
                Block::new(
                    "r5",
                    BlockKind::EntityEmbed {
                        target: runbook_ref.clone(),
                        caption: "Linked Conference Room 301 Operations Runbook".into(),
                    },
                )?,
            ],
        )?;
        let _ = self.insert_document_with_history(
            roadmap,
            "bob@example.com",
            "Published Q2 office workspace roadmap",
        )?;

        self.add_doc_comment(
            DEMO_RUNBOOK_DOC_ID,
            "user-carol",
            "Verified split-tunnel diagnostics against verify.example.com:443 on Room 301.",
        )?;

        // 5. Team messenger demo discussions (threads + reactions + mentions)
        let welcome = self.post_message_full(PostMessageInput {
            channel: DEFAULT_GENERAL_CHANNEL.into(),
            author: "alice@example.com".into(),
            author_id: Some("user-alice".into()),
            body: "Welcome to Workdeck! @bob and @carol, please review Q2 workspace milestones before standup.".into(),
            thread_root_id: None,
            attachments: Vec::new(),
            card: None,
        })?;
        let _ = self.post_message_full(PostMessageInput {
            channel: DEFAULT_GENERAL_CHANNEL.into(),
            author: "bob@example.com".into(),
            author_id: Some("user-bob".into()),
            body: "On it @alice! Roadmap doc and Kanban board are updated for Q2.".into(),
            thread_root_id: Some(welcome.id.clone()),
            attachments: Vec::new(),
            card: None,
        })?;
        let _ = self.toggle_reaction(&welcome.id, "🚀", "user-bob")?;
        let _ = self.toggle_reaction(&welcome.id, "👍", "user-carol")?;

        let _ = self.post_message_full(PostMessageInput {
            channel: DEFAULT_ENGINEERING_CHANNEL.into(),
            author: "carol@example.com".into(),
            author_id: Some("user-carol".into()),
            body: "Weir Ed25519 manifest signing key rotated cleanly; Room 301 OTA v2.0.4 is ready for dry-run.".into(),
            thread_root_id: None,
            attachments: Vec::new(),
            card: None,
        })?;

        let ops_root = self.post_message_full(PostMessageInput {
            channel: DEFAULT_OPS_CHANNEL.into(),
            author: "alice@example.com".into(),
            author_id: Some("user-alice".into()),
            body: "Morning check-in: Conference Room 301 panel (workgraph://endpoint/panel-room-301) is online in demo mode. Runbook linked at workgraph://document/doc-room-301-ops.".into(),
            thread_root_id: None,
            attachments: Vec::new(),
            card: None,
        })?;
        let _ = self.toggle_reaction(&ops_root.id, "👍", "user-carol")?;

        let _ = self.post_message_full(PostMessageInput {
            channel: DEFAULT_OPS_CHANNEL.into(),
            author: "workdeck-ops-agent".into(),
            author_id: None,
            body: "Standing by on #ops-conference-rooms. Ready to run L0 health/casting diagnostics, Waybook SOPs, and Weir OTA verification.".into(),
            thread_root_id: None,
            attachments: Vec::new(),
            card: None,
        })?;

        // 6. 4 Kanban tasks across all 4 columns
        self.insert_seeded_task(TaskItem {
            id: "task-demo-1".into(),
            title: "Draft Q2 conference room expansion checklist".into(),
            description: "Prepare onboarding criteria for Floor 4 Android conference panels."
                .into(),
            status: TaskStatus::Backlog,
            priority: TaskPriority::Medium,
            assignee_id: Some("user-bob".into()),
            creator_id: "user-alice".into(),
            due_date: Some("2026-12-30".into()),
            labels: vec!["product".into(), "planning".into()],
            linked_entities: vec![EntityRef::new(EntityKind::Document, DEMO_ROADMAP_DOC_ID)?],
            created_at: now - Duration::days(3),
            updated_at: now - Duration::days(1),
        })?;
        self.insert_seeded_task(TaskItem {
            id: "task-demo-2".into(),
            title: "Roll out Weir Ed25519 OTA v2.0.4 to Room 301".into(),
            description:
                "Verify signed APK manifest, obtain L2 operator consent, and confirm versionCode 204."
                    .into(),
            status: TaskStatus::InProgress,
            priority: TaskPriority::High,
            assignee_id: Some("user-carol".into()),
            creator_id: "user-alice".into(),
            due_date: Some("2026-12-26".into()),
            labels: vec!["ota".into(), "panel-ops".into()],
            linked_entities: vec![panel_ref, runbook_ref],
            created_at: now - Duration::days(2),
            updated_at: now - Duration::hours(4),
        })?;
        self.insert_seeded_task(TaskItem {
            id: "task-demo-3".into(),
            title: "Review Cordon L2 HITL audit log retention policy".into(),
            description: "Audit SHA-256 chain export rotation and approver identity verification."
                .into(),
            status: TaskStatus::InReview,
            priority: TaskPriority::Urgent,
            assignee_id: Some("user-alice".into()),
            creator_id: "user-carol".into(),
            due_date: Some("2026-12-25".into()),
            labels: vec!["security".into(), "audit".into()],
            linked_entities: Vec::new(),
            created_at: now - Duration::days(4),
            updated_at: now - Duration::hours(2),
        })?;
        self.insert_seeded_task(TaskItem {
            id: "task-demo-4".into(),
            title: "Verify RFC 5737 split-tunnel casting diagnostics".into(),
            description: "Confirmed verify.example.com:443 reachability across 198.51.100.0/24."
                .into(),
            status: TaskStatus::Done,
            priority: TaskPriority::Low,
            assignee_id: Some("user-carol".into()),
            creator_id: "user-carol".into(),
            due_date: Some("2026-12-22".into()),
            labels: vec!["networking".into(), "casting".into()],
            linked_entities: Vec::new(),
            created_at: now - Duration::days(5),
            updated_at: now - Duration::days(1),
        })?;

        // 7. 1 pending multi-stage OA approval posted to #approvals
        let mut proc_fields = BTreeMap::new();
        proc_fields.insert(
            "item_name".into(),
            "USB-C Conference Room Speakerphone".into(),
        );
        proc_fields.insert("quantity".into(), "2".into());
        proc_fields.insert("estimated_cost".into(), "680 USD".into());
        proc_fields.insert("vendor".into(), "OpenAudio Hardware".into());
        proc_fields.insert(
            "justification".into(),
            "Upgrade Conference Room 301 hybrid meeting audio capture.".into(),
        );
        let _ = self.submit_approval(SubmitApprovalInput {
            template_id: "tpl-procurement".into(),
            category: ApprovalCategory::Procurement,
            title: "Conference Room 301 Audio Hardware Upgrade".into(),
            requester_id: "user-bob".into(),
            fields: proc_fields,
            attachments: Vec::new(),
            stages: vec![
                ApprovalStageInput {
                    label: "IT Operations Compatibility Check".into(),
                    approver_id: "user-carol".into(),
                },
                ApprovalStageInput {
                    label: "Engineering Budget Sign-Off".into(),
                    approver_id: "user-alice".into(),
                },
            ],
        })?;

        // 8. 2 calendar meetings (one bound to panel-room-301)
        let room_meeting = self.create_calendar_event(CreateCalendarEventInput {
            title: "Weekly Architecture & Panel Ops Sync".into(),
            description:
                "Review Room 301 OTA rollout readiness, casting latency, and Q2 milestones.".into(),
            organizer_id: "user-alice".into(),
            attendee_ids: vec!["user-alice".into(), "user-bob".into(), "user-carol".into()],
            start_at: now + Duration::hours(1),
            end_at: now + Duration::hours(2),
            room_panel_id: Some(DEMO_PANEL_ID.into()),
            meeting_room_code: Some("MTG-301-100".into()),
        })?;
        let _ = self.create_calendar_event(CreateCalendarEventInput {
            title: "Q2 Product Design Review".into(),
            description: "Walk through OA approval workflows and Kanban UX refinements.".into(),
            organizer_id: "user-bob".into(),
            attendee_ids: vec!["user-bob".into(), "user-alice".into()],
            start_at: now + Duration::hours(3),
            end_at: now + Duration::hours(4),
            room_panel_id: None,
            meeting_room_code: Some("MTG-204-880".into()),
        })?;

        // 9. Enterprise Webmail demo messages (including RFC 5545 .ics calendar invite)
        let ics_payload = generate_ics_invite(&room_meeting, "alice@example.com");
        let _ = self.send_mail(
            "user-alice",
            "alice@example.com",
            "Alice Chen",
            SendMailInput {
                to: vec!["bob@example.com".into(), "carol@example.com".into()],
                cc: Vec::new(),
                bcc: Vec::new(),
                subject: "Invite: Weekly Architecture & Panel Ops Sync".into(),
                body: "Please join us in Conference Room 301 (MTG-301-100) to review OTA v2.0.4 and Q2 milestones.".into(),
                attachments: Vec::new(),
                thread_id: None,
                draft_id: None,
                ics_content: Some(ics_payload),
            },
        )?;
        let _ = self.send_mail(
            "user-carol",
            "carol@example.com",
            "Carol Wu",
            SendMailInput {
                to: vec!["alice@example.com".into()],
                cc: vec!["bob@example.com".into()],
                bcc: Vec::new(),
                subject: "DNS Audit Notice: example.com missing DMARC TXT record".into(),
                body: "Hi Alice, example.com currently scores 80/100 on the DNS audit because _dmarc.example.com is not published yet. Ready to approve infra-domain-mail-setup when convenient.".into(),
                attachments: Vec::new(),
                thread_id: None,
                draft_id: None,
                ics_content: None,
            },
        )?;

        // 10. Shared Team Drive demo files
        let _ = self.drive.add_file(AddDriveFileInput {
            folder_id: DEFAULT_IT_RUNBOOKS_FOLDER_ID.into(),
            blob_id: "blob-demo-runbook".into(),
            filename: "Room-301-Panel-Runbook.pdf".into(),
            content_type: "application/pdf".into(),
            size_bytes: 184_320,
            sha256_hex: "1".repeat(64),
            description: "Conference Room 301 Android panel checklist and Weir OTA guide.".into(),
            uploaded_by: "user-carol".into(),
        })?;
        let _ = self.drive.add_file(AddDriveFileInput {
            folder_id: DEFAULT_MEETING_DECKS_FOLDER_ID.into(),
            blob_id: "blob-demo-q2-deck".into(),
            filename: "Q2-Workdeck-Roadmap-Deck.pdf".into(),
            content_type: "application/pdf".into(),
            size_bytes: 512_000,
            sha256_hex: "2".repeat(64),
            description: "Q2 Agent-Native office workspace architecture review slides.".into(),
            uploaded_by: "user-bob".into(),
        })?;

        // 11. In-app Server, Domain & Mail Server demo infrastructure (RFC 5737 / RFC 2606)
        self.infra.seed_demo();

        Ok(())
    }

    // -------------------------------------------------------------------------
    // Organization Directory, Departments, Users, RBAC & Invite Tokens
    // -------------------------------------------------------------------------

    /// Returns the organization display name.
    pub fn organization_name(&self) -> &str {
        &self.organization_name
    }

    /// Updates the organization display name.
    pub fn set_organization_name(&mut self, name: impl Into<String>) -> Result<(), WorkdeckError> {
        let trimmed = name.into().trim().to_string();
        if trimmed.is_empty() {
            return Err(WorkdeckError::InvalidInput(
                "organization name must not be empty".into(),
            ));
        }
        self.organization_name = trimmed;
        Ok(())
    }

    /// Returns `true` if initial organization onboarding/setup has been completed.
    pub fn is_initialized(&self) -> bool {
        self.initialized
    }

    /// Marks the organization initialization status.
    pub fn set_initialized(&mut self, initialized: bool) {
        self.initialized = initialized;
    }

    /// Completes first-run organization bootstrap by creating the initial [`UserRole::Owner`]
    /// account, default `#general` and `#approvals` channels, and marking the workspace initialized.
    pub fn bootstrap_organization(
        &mut self,
        org_name: String,
        owner_email: String,
        owner_display_name: String,
        password_hash: String,
    ) -> Result<UserAccount, WorkdeckError> {
        if self.initialized {
            return Err(WorkdeckError::Conflict(
                "organization is already initialized".into(),
            ));
        }
        self.set_organization_name(org_name)?;
        let owner = self.create_user(
            owner_email,
            owner_display_name,
            "Workspace Owner".into(),
            None,
            UserRole::Owner,
            password_hash,
        )?;
        if self.channels.is_empty() {
            let _ = self.create_channel(
                "general".into(),
                "Company-wide announcements".into(),
                ChannelKind::Public,
                vec![owner.id.clone()],
                owner.id.clone(),
            )?;
            let _ = self.create_channel(
                "ops-conference-rooms".into(),
                "Conference room panel operations".into(),
                ChannelKind::Public,
                vec![owner.id.clone()],
                owner.id.clone(),
            )?;
            let _ = self.create_channel(
                "approvals".into(),
                "OA approval workflows".into(),
                ChannelKind::Public,
                vec![owner.id.clone()],
                owner.id.clone(),
            )?;
        }
        self.initialized = true;
        Ok(owner)
    }

    /// Creates a new organizational [`Department`].
    pub fn create_department(
        &mut self,
        name: String,
        parent_id: Option<String>,
        lead_user_id: Option<String>,
    ) -> Result<Department, WorkdeckError> {
        let trimmed = name.trim();
        if trimmed.is_empty() {
            return Err(WorkdeckError::InvalidInput(
                "department name must not be empty".into(),
            ));
        }
        if let Some(ref pid) = parent_id {
            if !self.departments.iter().any(|d| d.id == *pid) {
                return Err(WorkdeckError::NotFound(format!(
                    "parent department '{pid}' not found"
                )));
            }
        }
        let dept = Department {
            id: format!("dept-{}", Uuid::new_v4()),
            name: trimmed.to_string(),
            parent_id,
            lead_user_id,
        };
        self.departments.push(dept.clone());
        Ok(dept)
    }

    /// Lists all organizational departments.
    pub fn list_departments(&self) -> Vec<Department> {
        self.departments.clone()
    }

    /// Creates a new [`UserAccount`], enforcing unique case-insensitive email addresses.
    pub fn create_user(
        &mut self,
        email: String,
        display_name: String,
        title: String,
        department_id: Option<String>,
        role: UserRole,
        password_hash: String,
    ) -> Result<UserAccount, WorkdeckError> {
        let email_norm = email.trim().to_ascii_lowercase();
        let display_trimmed = display_name.trim();
        if email_norm.is_empty() || !email_norm.contains('@') {
            return Err(WorkdeckError::InvalidInput(
                "valid user email is required".into(),
            ));
        }
        if display_trimmed.is_empty() {
            return Err(WorkdeckError::InvalidInput(
                "user display_name must not be empty".into(),
            ));
        }
        if password_hash.trim().is_empty() {
            return Err(WorkdeckError::InvalidInput(
                "password_hash must not be empty".into(),
            ));
        }
        if self
            .users
            .iter()
            .any(|u| u.email.eq_ignore_ascii_case(&email_norm))
        {
            return Err(WorkdeckError::Conflict(format!(
                "user with email '{email_norm}' already exists"
            )));
        }
        if let Some(ref dept_id) = department_id {
            if !self.departments.iter().any(|d| d.id == *dept_id) {
                return Err(WorkdeckError::NotFound(format!(
                    "department '{dept_id}' not found"
                )));
            }
        }

        let user = UserAccount {
            id: format!("user-{}", Uuid::new_v4()),
            email: email_norm,
            display_name: display_trimmed.to_string(),
            title: title.trim().to_string(),
            department_id,
            role,
            password_hash,
            active: true,
            created_at: Utc::now(),
            totp_enabled: false,
            totp_secret_b32: None,
            totp_recovery_hashes: Vec::new(),
            oidc_subject: None,
        };
        self.users.push(user.clone());
        Ok(user)
    }

    /// Registers a new user directly without an invite token (used for domain-allowlist or
    /// open email-verified self-registration after policy verification).
    pub fn register_user_direct(
        &mut self,
        email: String,
        display_name: String,
        password_hash: String,
        role: UserRole,
        department_id: Option<String>,
    ) -> Result<UserAccount, WorkdeckError> {
        self.create_user(
            email,
            display_name,
            "Workspace Member".into(),
            department_id,
            role,
            password_hash,
        )
    }

    /// Resolves a user account by exact `id` or case-insensitive `email`.
    pub fn get_user(&self, id_or_email: &str) -> Option<UserAccount> {
        self.users
            .iter()
            .find(|u| u.id == id_or_email || u.email.eq_ignore_ascii_case(id_or_email))
            .cloned()
    }

    /// Resolves a user account by case-insensitive `email`.
    pub fn find_user_by_email(&self, email: &str) -> Option<UserAccount> {
        let norm = email.trim();
        self.users
            .iter()
            .find(|u| u.email.eq_ignore_ascii_case(norm))
            .cloned()
    }

    /// Lists all organization users as safe [`PublicUserView`] projections (no password hashes).
    pub fn list_users(&self) -> Vec<PublicUserView> {
        self.users.iter().map(PublicUserView::from).collect()
    }

    /// Updates a user's RBAC [`UserRole`] and returns the updated [`PublicUserView`].
    pub fn update_user_role(
        &mut self,
        user_id: &str,
        role: UserRole,
    ) -> Result<PublicUserView, WorkdeckError> {
        let user = self
            .users
            .iter_mut()
            .find(|u| u.id == user_id || u.email.eq_ignore_ascii_case(user_id))
            .ok_or_else(|| WorkdeckError::NotFound(format!("user '{user_id}' not found")))?;
        user.role = role;
        Ok(user.to_public_view())
    }

    /// Activates or deactivates a user account and returns the updated [`PublicUserView`].
    pub fn set_user_active(
        &mut self,
        user_id: &str,
        active: bool,
    ) -> Result<PublicUserView, WorkdeckError> {
        let user = self
            .users
            .iter_mut()
            .find(|u| u.id == user_id || u.email.eq_ignore_ascii_case(user_id))
            .ok_or_else(|| WorkdeckError::NotFound(format!("user '{user_id}' not found")))?;
        user.active = active;
        Ok(user.to_public_view())
    }

    /// Replaces a user's stored password hash.
    pub fn update_user_password_hash(
        &mut self,
        user_id: &str,
        password_hash: String,
    ) -> Result<(), WorkdeckError> {
        if password_hash.trim().is_empty() {
            return Err(WorkdeckError::InvalidInput(
                "password_hash must not be empty".into(),
            ));
        }
        let user = self
            .users
            .iter_mut()
            .find(|u| u.id == user_id || u.email.eq_ignore_ascii_case(user_id))
            .ok_or_else(|| WorkdeckError::NotFound(format!("user '{user_id}' not found")))?;
        user.password_hash = password_hash;
        Ok(())
    }

    /// Resolves a user account by external OIDC `sub` identifier.
    pub fn find_user_by_oidc_subject(&self, subject: &str) -> Option<UserAccount> {
        let sub = subject.trim();
        if sub.is_empty() {
            return None;
        }
        self.users
            .iter()
            .find(|u| u.oidc_subject.as_deref() == Some(sub))
            .cloned()
    }

    /// Enables TOTP two-factor authentication for `user_id` with its Base32 secret and hashed
    /// single-use recovery codes.
    pub fn set_user_totp(
        &mut self,
        user_id: &str,
        secret_b32: String,
        recovery_hashes: Vec<String>,
    ) -> Result<PublicUserView, WorkdeckError> {
        let trimmed_secret = secret_b32.trim();
        if trimmed_secret.is_empty() {
            return Err(WorkdeckError::InvalidInput(
                "totp secret_b32 must not be empty".into(),
            ));
        }
        let user = self
            .users
            .iter_mut()
            .find(|u| u.id == user_id || u.email.eq_ignore_ascii_case(user_id))
            .ok_or_else(|| WorkdeckError::NotFound(format!("user '{user_id}' not found")))?;
        user.totp_enabled = true;
        user.totp_secret_b32 = Some(trimmed_secret.to_string());
        user.totp_recovery_hashes = recovery_hashes;
        Ok(user.to_public_view())
    }

    /// Disables TOTP two-factor authentication for `user_id`, clearing its stored secret and
    /// recovery code hashes.
    pub fn disable_user_totp(&mut self, user_id: &str) -> Result<PublicUserView, WorkdeckError> {
        let user = self
            .users
            .iter_mut()
            .find(|u| u.id == user_id || u.email.eq_ignore_ascii_case(user_id))
            .ok_or_else(|| WorkdeckError::NotFound(format!("user '{user_id}' not found")))?;
        user.totp_enabled = false;
        user.totp_secret_b32 = None;
        user.totp_recovery_hashes.clear();
        Ok(user.to_public_view())
    }

    /// Persists the updated remaining hashed recovery codes after a user consumes one recovery code.
    pub fn consume_user_recovery_hash(
        &mut self,
        user_id: &str,
        remaining_hashes: Vec<String>,
    ) -> Result<PublicUserView, WorkdeckError> {
        let user = self
            .users
            .iter_mut()
            .find(|u| u.id == user_id || u.email.eq_ignore_ascii_case(user_id))
            .ok_or_else(|| WorkdeckError::NotFound(format!("user '{user_id}' not found")))?;
        user.totp_recovery_hashes = remaining_hashes;
        Ok(user.to_public_view())
    }

    /// Links an existing user account or auto-provisions a new active [`UserAccount`] from
    /// verified OpenID Connect claims according to `config`.
    ///
    /// - Matching `config.admin_groups` maps (or promotes non-Owner users) to [`UserRole::Admin`].
    /// - Links an existing account with matching email if not already bound to another `subject`.
    /// - Auto-provisions a new active account when `config.auto_provision == true`.
    pub fn provision_or_link_oidc_user(
        &mut self,
        subject: &str,
        email: &str,
        display_name: &str,
        groups: &[String],
        config: &OidcProviderConfig,
    ) -> Result<UserAccount, WorkdeckError> {
        let sub = subject.trim();
        let email_norm = email.trim().to_ascii_lowercase();
        let display_trimmed = display_name.trim();
        if sub.is_empty() {
            return Err(WorkdeckError::InvalidInput(
                "OIDC subject must not be empty".into(),
            ));
        }
        if email_norm.is_empty() || !email_norm.contains('@') {
            return Err(WorkdeckError::InvalidInput(
                "valid email is required for OIDC user provisioning".into(),
            ));
        }

        let is_admin_group = !config.admin_groups.is_empty()
            && groups.iter().any(|group| {
                let g = group.trim();
                config
                    .admin_groups
                    .iter()
                    .any(|admin_g| g.eq_ignore_ascii_case(admin_g.trim()))
            });

        // 1. Existing user already linked by OIDC subject
        if let Some(idx) = self
            .users
            .iter()
            .position(|u| u.oidc_subject.as_deref() == Some(sub))
        {
            if !self.users[idx].active {
                return Err(WorkdeckError::Forbidden(
                    "OIDC-linked user account is deactivated".into(),
                ));
            }
            if is_admin_group && !self.users[idx].role.is_admin_or_owner() {
                self.users[idx].role = UserRole::Admin;
            }
            return Ok(self.users[idx].clone());
        }

        // 2. Existing user matched by email -> link subject if unbound
        if let Some(idx) = self
            .users
            .iter()
            .position(|u| u.email.eq_ignore_ascii_case(&email_norm))
        {
            if let Some(ref existing_sub) = self.users[idx].oidc_subject {
                if existing_sub != sub {
                    return Err(WorkdeckError::Conflict(
                        "email is already linked to a different OIDC subject".into(),
                    ));
                }
            }
            if !self.users[idx].active {
                return Err(WorkdeckError::Forbidden(
                    "matched user account is deactivated".into(),
                ));
            }
            self.users[idx].oidc_subject = Some(sub.to_string());
            if is_admin_group && !self.users[idx].role.is_admin_or_owner() {
                self.users[idx].role = UserRole::Admin;
            }
            return Ok(self.users[idx].clone());
        }

        // 3. Provision a brand-new active SSO user when allowed
        if !config.auto_provision {
            return Err(WorkdeckError::Forbidden(
                "OIDC auto-provisioning is disabled and no matching user exists".into(),
            ));
        }

        let resolved_name = if display_trimmed.is_empty() {
            email_norm
                .split('@')
                .next()
                .filter(|s| !s.is_empty())
                .unwrap_or("SSO User")
                .to_string()
        } else {
            display_trimmed.to_string()
        };
        let role = if is_admin_group {
            UserRole::Admin
        } else {
            config.default_role
        };

        let user = UserAccount {
            id: format!("user-{}", Uuid::new_v4()),
            email: email_norm,
            display_name: resolved_name,
            title: "SSO Member".to_string(),
            department_id: None,
            role,
            password_hash: format!("oidc-sso-only${}", Uuid::new_v4()),
            active: true,
            created_at: Utc::now(),
            totp_enabled: false,
            totp_secret_b32: None,
            totp_recovery_hashes: Vec::new(),
            oidc_subject: Some(sub.to_string()),
        };
        self.users.push(user.clone());
        Ok(user)
    }

    /// Issues a time-limited, usage-bounded [`InviteToken`].
    pub fn create_invite(
        &mut self,
        role: UserRole,
        department_id: Option<String>,
        created_by: String,
        ttl_hours: i64,
        max_uses: u32,
    ) -> Result<InviteToken, WorkdeckError> {
        if created_by.trim().is_empty() {
            return Err(WorkdeckError::InvalidInput(
                "invite created_by must not be empty".into(),
            ));
        }
        if ttl_hours <= 0 || max_uses == 0 {
            return Err(WorkdeckError::InvalidInput(
                "invite ttl_hours and max_uses must be positive".into(),
            ));
        }
        if let Some(ref dept_id) = department_id {
            if !self.departments.iter().any(|d| d.id == *dept_id) {
                return Err(WorkdeckError::NotFound(format!(
                    "department '{dept_id}' not found"
                )));
            }
        }
        let now = Utc::now();
        let token = InviteToken {
            code: generate_invite_code(),
            role,
            department_id,
            created_by: created_by.trim().to_string(),
            created_at: now,
            expires_at: now + Duration::hours(ttl_hours),
            max_uses,
            uses: 0,
        };
        self.invites.push(token.clone());
        Ok(token)
    }

    /// Lists all workspace invitation tokens.
    pub fn list_invites(&self) -> Vec<InviteToken> {
        self.invites.clone()
    }

    /// Validates and redeems an [`InviteToken`], creating the invited [`UserAccount`].
    pub fn redeem_invite(
        &mut self,
        code: &str,
        email: String,
        display_name: String,
        title: String,
        password_hash: String,
    ) -> Result<UserAccount, WorkdeckError> {
        let now = Utc::now();
        let idx = self
            .invites
            .iter()
            .position(|inv| inv.code == code)
            .ok_or_else(|| WorkdeckError::NotFound(format!("invite code '{code}' not found")))?;

        if !self.invites[idx].is_valid_at(now) {
            return Err(WorkdeckError::Forbidden(
                "invite token has expired or reached its usage limit".into(),
            ));
        }

        let role = self.invites[idx].role;
        let department_id = self.invites[idx].department_id.clone();
        let user = self.create_user(
            email,
            display_name,
            title,
            department_id,
            role,
            password_hash,
        )?;
        self.invites[idx].uses = self.invites[idx].uses.saturating_add(1);
        Ok(user)
    }

    // -------------------------------------------------------------------------
    // Team Messenger (Channels, DMs, Threads, Reactions, Edits, Soft-Deletes)
    // -------------------------------------------------------------------------

    /// Creates a new public, private, or direct [`Channel`].
    pub fn create_channel(
        &mut self,
        name: String,
        topic: String,
        kind: ChannelKind,
        mut member_ids: Vec<String>,
        created_by: String,
    ) -> Result<Channel, WorkdeckError> {
        let slug = normalize_channel_key(&name);
        if slug.is_empty() || created_by.trim().is_empty() {
            return Err(WorkdeckError::InvalidInput(
                "channel name and created_by must not be empty".into(),
            ));
        }
        if kind != ChannelKind::Direct
            && self.channels.iter().any(|c| {
                normalize_channel_key(&c.id) == slug || normalize_channel_key(&c.name) == slug
            })
        {
            return Err(WorkdeckError::Conflict(format!(
                "channel '{slug}' already exists"
            )));
        }

        let creator = created_by.trim().to_string();
        if !member_ids.iter().any(|m| m == &creator) {
            member_ids.push(creator.clone());
        }
        dedup_preserve_order(&mut member_ids);

        let id = if kind == ChannelKind::Direct {
            format!("dm-{}", Uuid::new_v4())
        } else {
            slug.clone()
        };
        let display_name = format_channel_display_name(&slug, kind);

        let channel = Channel {
            id,
            name: display_name,
            topic: topic.trim().to_string(),
            kind,
            member_ids,
            created_by: creator,
            created_at: Utc::now(),
        };
        self.channels.push(channel.clone());
        Ok(channel)
    }

    /// Updates an existing [`Channel`]'s display name and/or topic when invoked by the channel
    /// creator or an administrator/owner.
    pub fn update_channel(
        &mut self,
        channel_id: &str,
        actor_id: &str,
        is_admin: bool,
        name: Option<String>,
        topic: Option<String>,
    ) -> Result<Channel, WorkdeckError> {
        let trimmed_id = channel_id.trim();
        let lookup_key = normalize_channel_key(trimmed_id);
        let idx = self
            .channels
            .iter()
            .position(|c| c.id == trimmed_id)
            .or_else(|| {
                if lookup_key.is_empty() {
                    None
                } else {
                    self.channels.iter().position(|c| {
                        normalize_channel_key(&c.id) == lookup_key
                            || normalize_channel_key(&c.name) == lookup_key
                    })
                }
            })
            .ok_or_else(|| WorkdeckError::NotFound(format!("channel '{channel_id}' not found")))?;

        let caller_user = self.get_user(actor_id);
        if !can_modify_channel(
            &self.channels[idx],
            actor_id,
            caller_user.as_ref(),
            is_admin,
        ) {
            return Err(WorkdeckError::Forbidden(
                "only the channel creator or an administrator can update this channel".into(),
            ));
        }

        let kind = self.channels[idx].kind;
        let old_name = self.channels[idx].name.clone();
        let old_name_key = normalize_channel_key(&old_name);

        let next_name = match name {
            Some(raw_name) => {
                if kind == ChannelKind::Direct {
                    let trimmed = raw_name.trim();
                    if trimmed.is_empty() {
                        return Err(WorkdeckError::InvalidInput(
                            "channel name must not be empty".into(),
                        ));
                    }
                    trimmed.to_string()
                } else {
                    let slug = normalize_channel_key(&raw_name);
                    if slug.is_empty() {
                        return Err(WorkdeckError::InvalidInput(
                            "channel name must not be empty".into(),
                        ));
                    }
                    if self.channels.iter().enumerate().any(|(i, c)| {
                        i != idx
                            && c.kind != ChannelKind::Direct
                            && (normalize_channel_key(&c.id) == slug
                                || normalize_channel_key(&c.name) == slug)
                    }) {
                        return Err(WorkdeckError::Conflict(format!(
                            "channel '{slug}' already exists"
                        )));
                    }
                    format_channel_display_name(&slug, kind)
                }
            }
            None => old_name.clone(),
        };

        let next_topic = match topic {
            Some(raw_topic) => raw_topic.trim().to_string(),
            None => self.channels[idx].topic.clone(),
        };

        self.channels[idx].name = next_name.clone();
        self.channels[idx].topic = next_topic;

        if next_name != old_name {
            for msg in &mut self.messages {
                if kind == ChannelKind::Direct {
                    if msg.channel == old_name {
                        msg.channel = next_name.clone();
                    }
                } else if msg.channel == old_name
                    || normalize_channel_key(&msg.channel) == old_name_key
                {
                    msg.channel = next_name.clone();
                }
            }
        }

        Ok(self.channels[idx].clone())
    }

    /// Lists all channels visible to `user_id`: all [`ChannelKind::Public`] channels plus any
    /// [`ChannelKind::Private`] or [`ChannelKind::Direct`] channel where `user_id` is a member.
    pub fn list_channels_for_user(&self, user_id: &str) -> Vec<Channel> {
        let resolved_user = self.get_user(user_id);
        self.channels
            .iter()
            .filter(|ch| {
                if ch.kind == ChannelKind::Public {
                    return true;
                }
                ch.member_ids.iter().any(|member| {
                    member == user_id
                        || resolved_user.as_ref().is_some_and(|u| {
                            member == &u.id || member.eq_ignore_ascii_case(&u.email)
                        })
                })
            })
            .cloned()
            .collect()
    }

    /// Resolves the canonical [`Channel`] to which `msg_channel` belongs across ALL
    /// workspace channels (public, private, and direct).
    ///
    /// Exact `channel.id` matches take strict precedence over display-name/slug fallback
    /// so a message addressed to a private or DM channel ID can never collide with or leak
    /// into a visible channel sharing a similar name or normalized slug.
    pub(crate) fn resolve_message_channel(&self, msg_channel: &str) -> Option<&Channel> {
        if let Some(exact_id) = self.channels.iter().find(|ch| ch.id == msg_channel) {
            return Some(exact_id);
        }
        if let Some(exact_name) = self.channels.iter().find(|ch| ch.name == msg_channel) {
            return Some(exact_name);
        }
        let msg_key = normalize_channel_key(msg_channel);
        self.channels.iter().find(|ch| {
            normalize_channel_key(&ch.id) == msg_key || normalize_channel_key(&ch.name) == msg_key
        })
    }

    /// Lists all channels across the workspace (for administrators and snapshots).
    pub fn list_all_channels(&self) -> Vec<Channel> {
        self.channels.clone()
    }

    /// Returns an existing direct-message channel between `user_a` and `user_b`, or creates one
    /// idempotently if none exists yet.
    pub fn create_or_get_dm(
        &mut self,
        user_a: &str,
        user_b: &str,
    ) -> Result<Channel, WorkdeckError> {
        let a = user_a.trim();
        let b = user_b.trim();
        if a.is_empty() || b.is_empty() {
            return Err(WorkdeckError::InvalidInput(
                "DM participants must not be empty".into(),
            ));
        }

        let mut target_members: Vec<String> = if a == b {
            vec![a.to_string()]
        } else {
            let mut pair = vec![a.to_string(), b.to_string()];
            pair.sort();
            pair
        };

        if let Some(existing) = self.channels.iter().find(|ch| {
            if ch.kind != ChannelKind::Direct {
                return false;
            }
            let mut sorted = ch.member_ids.clone();
            sorted.sort();
            sorted == target_members
        }) {
            return Ok(existing.clone());
        }

        let id = format!("dm-{}", Uuid::new_v4());
        let display_name = if target_members.len() == 1 {
            format!("DM: {}", target_members[0])
        } else {
            format!("DM: {} & {}", target_members[0], target_members[1])
        };
        let channel = Channel {
            id,
            name: display_name,
            topic: "Direct Message".into(),
            kind: ChannelKind::Direct,
            member_ids: std::mem::take(&mut target_members),
            created_by: a.to_string(),
            created_at: Utc::now(),
        };
        self.channels.push(channel.clone());
        Ok(channel)
    }

    /// Posts a message (and optional validated [`InteractiveCard`]) into a workspace channel.
    ///
    /// Preserves 100% backwards compatibility with earlier Workdeck callers while also
    /// extracting `@mentions` automatically.
    pub fn post_message(
        &mut self,
        channel: String,
        author: String,
        body: String,
        card: Option<InteractiveCard>,
    ) -> Result<ChannelMessage, WorkdeckError> {
        let author_id = self.get_user(&author).map(|u| u.id);
        self.post_message_full(PostMessageInput {
            channel,
            author,
            author_id,
            body,
            thread_root_id: None,
            attachments: Vec::new(),
            card,
        })
    }

    /// Posts a full team messenger message supporting threads (`thread_root_id`), attachments,
    /// `@mentions` extraction, and validated [`InteractiveCard`] payloads.
    ///
    /// When `input.thread_root_id` is `Some`, validates that the parent message exists and
    /// atomically increments the parent's `reply_count`.
    pub fn post_message_full(
        &mut self,
        input: PostMessageInput,
    ) -> Result<ChannelMessage, WorkdeckError> {
        let channel_trimmed = input.channel.trim();
        let author_trimmed = input.author.trim();
        let body_trimmed = input.body.trim();
        if channel_trimmed.is_empty() || author_trimmed.is_empty() {
            return Err(WorkdeckError::InvalidInput(
                "message channel and author must not be empty".into(),
            ));
        }
        if body_trimmed.is_empty() && input.card.is_none() && input.attachments.is_empty() {
            return Err(WorkdeckError::InvalidInput(
                "message body must not be empty when no card or attachments are provided".into(),
            ));
        }

        let parent_index = match input.thread_root_id {
            Some(ref root_id) => {
                let idx = self
                    .messages
                    .iter()
                    .position(|m| m.id == *root_id)
                    .ok_or_else(|| {
                        WorkdeckError::NotFound(format!(
                            "thread root message '{root_id}' not found"
                        ))
                    })?;
                Some(idx)
            }
            None => None,
        };

        if let Some(ref c) = input.card {
            self.graph.insert_card(c.clone())?;
        }

        if let Some(idx) = parent_index {
            self.messages[idx].reply_count = self.messages[idx].reply_count.saturating_add(1);
        }

        let mentions = extract_mentions(body_trimmed);
        let mut read_by = BTreeSet::new();
        if let Some(ref aid) = input.author_id {
            if !aid.trim().is_empty() {
                read_by.insert(aid.trim().to_string());
            }
        } else {
            read_by.insert(author_trimmed.to_string());
        }
        let msg = ChannelMessage {
            id: format!("msg-{}", Uuid::new_v4()),
            channel: channel_trimmed.to_string(),
            author: author_trimmed.to_string(),
            body: body_trimmed.to_string(),
            created_at: Utc::now(),
            card: input.card,
            author_id: input.author_id,
            thread_root_id: input.thread_root_id,
            reply_count: 0,
            reactions: BTreeMap::new(),
            attachments: input.attachments,
            mentions,
            edited_at: None,
            deleted: false,
            read_by,
        };
        self.messages.push(msg.clone());
        Ok(msg)
    }

    /// Marks `message_id` as read by `user_id` and returns the updated sorted reader list.
    pub fn mark_message_read(
        &mut self,
        message_id: &str,
        user_id: &str,
    ) -> Result<Vec<String>, WorkdeckError> {
        let canonical_reader = self
            .get_user(user_id)
            .map(|u| u.id)
            .unwrap_or_else(|| user_id.trim().to_string());
        let msg = self
            .messages
            .iter_mut()
            .find(|m| m.id == message_id)
            .ok_or_else(|| WorkdeckError::NotFound(format!("message '{message_id}' not found")))?;
        mark_message_read_on(msg, &canonical_reader)
    }

    /// Lists messages across all channels or filtered to a specific channel name/ID.
    pub fn list_messages(&self, channel: Option<&str>) -> Vec<ChannelMessage> {
        match channel {
            Some(ch) => {
                let target_key = normalize_channel_key(ch);
                self.messages
                    .iter()
                    .filter(|m| m.channel == ch || normalize_channel_key(&m.channel) == target_key)
                    .cloned()
                    .collect()
            }
            None => self.messages.clone(),
        }
    }

    /// Returns a cursor-paginated chronological slice of messages together with `next_cursor`
    /// (the oldest returned message ID when older messages remain).
    ///
    /// Clamps `limit` to `1..=200`. When `top_level_only == true`, threaded replies are excluded.
    pub fn list_messages_paginated(
        &self,
        channel_id: Option<&str>,
        before_id: Option<&str>,
        limit: usize,
        top_level_only: bool,
    ) -> Result<(Vec<ChannelMessage>, Option<String>), WorkdeckError> {
        let resolved_channel = channel_id.map(|raw| {
            self.channels
                .iter()
                .find(|c| c.id == raw)
                .map(|c| {
                    if c.kind == ChannelKind::Direct {
                        raw
                    } else {
                        c.name.as_str()
                    }
                })
                .unwrap_or(raw)
        });
        paginate_messages(
            &self.messages,
            resolved_channel,
            before_id,
            limit,
            top_level_only,
        )
    }

    /// Lists all chronological replies belonging to `thread_root_id`.
    pub fn list_thread_replies(
        &self,
        thread_root_id: &str,
    ) -> Result<Vec<ChannelMessage>, WorkdeckError> {
        if !self.messages.iter().any(|m| m.id == thread_root_id) {
            return Err(WorkdeckError::NotFound(format!(
                "thread root message '{thread_root_id}' not found"
            )));
        }
        Ok(self
            .messages
            .iter()
            .filter(|m| m.thread_root_id.as_deref() == Some(thread_root_id))
            .cloned()
            .collect())
    }

    /// Toggles an emoji reaction by `user_id` on `message_id`.
    pub fn toggle_reaction(
        &mut self,
        message_id: &str,
        emoji: &str,
        user_id: &str,
    ) -> Result<ChannelMessage, WorkdeckError> {
        let emoji_trimmed = emoji.trim();
        let user_trimmed = user_id.trim();
        if emoji_trimmed.is_empty() || user_trimmed.is_empty() {
            return Err(WorkdeckError::InvalidInput(
                "reaction emoji and user_id must not be empty".into(),
            ));
        }

        let msg = self
            .messages
            .iter_mut()
            .find(|m| m.id == message_id)
            .ok_or_else(|| WorkdeckError::NotFound(format!("message '{message_id}' not found")))?;
        if msg.deleted {
            return Err(WorkdeckError::InvalidInput(
                "cannot react to a deleted message".into(),
            ));
        }

        let entry = msg.reactions.entry(emoji_trimmed.to_string()).or_default();
        if let Some(pos) = entry.iter().position(|u| u == user_trimmed) {
            entry.remove(pos);
            if entry.is_empty() {
                msg.reactions.remove(emoji_trimmed);
            }
        } else {
            entry.push(user_trimmed.to_string());
        }

        Ok(msg.clone())
    }

    /// Edits the body of an existing non-deleted message, refreshing `@mentions` and `edited_at`.
    pub fn edit_message(
        &mut self,
        message_id: &str,
        editor_id: &str,
        new_body: &str,
        is_admin: bool,
    ) -> Result<ChannelMessage, WorkdeckError> {
        let trimmed = new_body.trim();
        if trimmed.is_empty() {
            return Err(WorkdeckError::InvalidInput(
                "edited message body must not be empty".into(),
            ));
        }
        let caller_user = self.get_user(editor_id);
        let msg = self
            .messages
            .iter_mut()
            .find(|m| m.id == message_id)
            .ok_or_else(|| WorkdeckError::NotFound(format!("message '{message_id}' not found")))?;
        if msg.deleted {
            return Err(WorkdeckError::InvalidInput(
                "cannot edit a deleted message".into(),
            ));
        }
        if !can_modify_message(msg, editor_id, caller_user.as_ref(), is_admin) {
            return Err(WorkdeckError::Forbidden(
                "only the message author or an administrator can edit this message".into(),
            ));
        }

        msg.body = trimmed.to_string();
        msg.mentions = extract_mentions(trimmed);
        msg.edited_at = Some(Utc::now());
        Ok(msg.clone())
    }

    /// Soft-deletes a message while preserving its ID, thread hierarchy, and audit metadata.
    pub fn delete_message(
        &mut self,
        message_id: &str,
        actor_id: &str,
        is_admin: bool,
    ) -> Result<ChannelMessage, WorkdeckError> {
        let caller_user = self.get_user(actor_id);
        let msg = self
            .messages
            .iter_mut()
            .find(|m| m.id == message_id)
            .ok_or_else(|| WorkdeckError::NotFound(format!("message '{message_id}' not found")))?;
        if !can_modify_message(msg, actor_id, caller_user.as_ref(), is_admin) {
            return Err(WorkdeckError::Forbidden(
                "only the message author or an administrator can delete this message".into(),
            ));
        }
        msg.deleted = true;
        msg.body = "[Message deleted]".to_string();
        msg.mentions.clear();
        msg.edited_at = Some(Utc::now());
        Ok(msg.clone())
    }

    // -------------------------------------------------------------------------
    // Documents, Spaces, Comments, Revision History & Backlinks
    // -------------------------------------------------------------------------

    /// Creates a new collaborative [`DocSpace`].
    pub fn create_doc_space(
        &mut self,
        name: String,
        description: String,
    ) -> Result<DocSpace, WorkdeckError> {
        let trimmed = name.trim();
        if trimmed.is_empty() {
            return Err(WorkdeckError::InvalidInput(
                "document space name must not be empty".into(),
            ));
        }
        let space = DocSpace {
            id: format!("space-{}", Uuid::new_v4()),
            name: trimmed.to_string(),
            description: description.trim().to_string(),
        };
        self.doc_spaces.push(space.clone());
        Ok(space)
    }

    /// Lists all collaborative document spaces.
    pub fn list_doc_spaces(&self) -> Vec<DocSpace> {
        self.doc_spaces.clone()
    }

    /// Inserts or replaces a validated [`Document`] in the [`WorkspaceGraph`] and records a
    /// [`DocRevisionRecord`].
    pub fn insert_document(&mut self, doc: Document) -> Result<EntityRef, WorkdeckError> {
        self.insert_document_with_history(doc, "system", "Document saved")
    }

    /// Inserts or replaces a validated [`Document`] with explicit revision author and summary.
    pub fn insert_document_with_history(
        &mut self,
        doc: Document,
        author: &str,
        summary: &str,
    ) -> Result<EntityRef, WorkdeckError> {
        let id = doc.doc_ref.id.clone();
        let revision = doc.revision;
        let markdown_snapshot = doc.render_markdown();
        let doc_ref = self.graph.insert_document(doc)?;
        self.document_ids.insert(id.clone());
        self.doc_history
            .entry(id)
            .or_default()
            .push(DocRevisionRecord {
                revision,
                author: author.to_string(),
                summary: summary.to_string(),
                markdown_snapshot,
                created_at: Utc::now(),
            });
        Ok(doc_ref)
    }

    /// Parses Markdown into a validated [`Document`], indexes it in [`WorkspaceGraph`],
    /// and automatically records a [`DocRevisionRecord`].
    pub fn import_markdown(&mut self, id: &str, markdown: &str) -> Result<Document, WorkdeckError> {
        self.import_markdown_with_author(id, markdown, "system", "Imported Markdown document")
    }

    /// Parses Markdown into a validated [`Document`] with explicit author and revision summary.
    pub fn import_markdown_with_author(
        &mut self,
        id: &str,
        markdown: &str,
        author: &str,
        summary: &str,
    ) -> Result<Document, WorkdeckError> {
        let doc = Document::from_markdown(id, markdown)?;
        self.insert_document_with_history(doc.clone(), author, summary)?;
        Ok(doc)
    }

    /// Returns all indexed [`Document`]s sorted by canonical document identifier.
    pub fn list_documents(&self) -> Vec<Document> {
        self.document_ids
            .iter()
            .filter_map(|id| {
                EntityRef::new(EntityKind::Document, id)
                    .ok()
                    .and_then(|r| self.graph.get_document(&r).cloned())
            })
            .collect()
    }

    /// Retrieves a [`Document`] by its bare document identifier (e.g., `"doc-room-301-ops"`).
    pub fn get_document(&self, id: &str) -> Result<Document, WorkdeckError> {
        let doc_ref = EntityRef::new(EntityKind::Document, id)?;
        self.graph
            .get_document(&doc_ref)
            .cloned()
            .ok_or_else(|| WorkdeckError::NotFound(format!("document '{id}' not found")))
    }

    /// Atomically applies a [`DocumentPatch`] with optimistic revision concurrency, refreshes
    /// [`WorkspaceGraph`] backlinks, and appends a [`DocRevisionRecord`].
    pub fn patch_document(
        &mut self,
        id: &str,
        patch: &DocumentPatch,
    ) -> Result<Document, WorkdeckError> {
        let doc_ref = EntityRef::new(EntityKind::Document, id)?;
        let _next_rev = self.graph.apply_document_patch(&doc_ref, patch)?;
        let updated = self
            .graph
            .get_document(&doc_ref)
            .cloned()
            .ok_or_else(|| WorkdeckError::NotFound(format!("document '{id}' not found")))?;
        self.doc_history
            .entry(id.to_string())
            .or_default()
            .push(DocRevisionRecord {
                revision: updated.revision,
                author: patch.author.clone(),
                summary: patch.summary.clone(),
                markdown_snapshot: updated.render_markdown(),
                created_at: Utc::now(),
            });
        Ok(updated)
    }

    /// Appends a collaborative [`DocComment`] to an existing document.
    pub fn add_doc_comment(
        &mut self,
        doc_id: &str,
        author_id: &str,
        body: &str,
    ) -> Result<DocComment, WorkdeckError> {
        let _ = self.get_document(doc_id)?;
        let author_trimmed = author_id.trim();
        let body_trimmed = body.trim();
        if author_trimmed.is_empty() || body_trimmed.is_empty() {
            return Err(WorkdeckError::InvalidInput(
                "document comment author_id and body must not be empty".into(),
            ));
        }
        let comment = DocComment {
            id: format!("dcom-{}", Uuid::new_v4()),
            doc_id: doc_id.to_string(),
            author_id: author_trimmed.to_string(),
            body: body_trimmed.to_string(),
            created_at: Utc::now(),
        };
        self.doc_comments.push(comment.clone());
        Ok(comment)
    }

    /// Lists all comments anchored to `doc_id`.
    pub fn list_doc_comments(&self, doc_id: &str) -> Result<Vec<DocComment>, WorkdeckError> {
        let _ = self.get_document(doc_id)?;
        Ok(self
            .doc_comments
            .iter()
            .filter(|c| c.doc_id == doc_id)
            .cloned()
            .collect())
    }

    /// Lists the chronological revision history for `doc_id`.
    pub fn list_doc_history(&self, doc_id: &str) -> Result<Vec<DocRevisionRecord>, WorkdeckError> {
        let _ = self.get_document(doc_id)?;
        Ok(self.doc_history.get(doc_id).cloned().unwrap_or_default())
    }

    /// Queries incoming and outgoing backlinks for any canonical `workgraph://<kind>/<id>` URI,
    /// combining document embeds, interactive cards, and indexed Kanban task links.
    pub fn backlinks(&self, uri: &str) -> Result<BacklinksView, WorkdeckError> {
        let target = EntityRef::parse_uri(uri)?;
        let mut incoming_set: BTreeSet<String> = self
            .graph
            .incoming_refs(&target)
            .into_iter()
            .map(|r| r.to_uri())
            .collect();
        if let Some(task_in) = self.task_incoming.get(&target) {
            for r in task_in {
                incoming_set.insert(r.to_uri());
            }
        }

        let mut outgoing_set: BTreeSet<String> = self
            .graph
            .outgoing_refs(&target)
            .into_iter()
            .map(|r| r.to_uri())
            .collect();
        if let Some(task_out) = self.task_outgoing.get(&target) {
            for r in task_out {
                outgoing_set.insert(r.to_uri());
            }
        }

        Ok(BacklinksView {
            uri: target.to_uri(),
            incoming: incoming_set.into_iter().collect(),
            outgoing: outgoing_set.into_iter().collect(),
        })
    }

    // -------------------------------------------------------------------------
    // Kanban Tasks (Feishu Tasks) + Workgraph Entity Link Indexing
    // -------------------------------------------------------------------------

    /// Creates a new Kanban [`TaskItem`] and indexes its `workgraph://task/<id>` entity links.
    pub fn create_task(&mut self, input: CreateTaskInput) -> Result<TaskItem, WorkdeckError> {
        let title_trimmed = input.title.trim();
        let creator_trimmed = input.creator_id.trim();
        if title_trimmed.is_empty() || creator_trimmed.is_empty() {
            return Err(WorkdeckError::InvalidInput(
                "task title and creator_id must not be empty".into(),
            ));
        }

        let now = Utc::now();
        let id = format!("task-{}", Uuid::new_v4());
        let task = TaskItem {
            id,
            title: title_trimmed.to_string(),
            description: input.description.trim().to_string(),
            status: input.status,
            priority: input.priority,
            assignee_id: input.assignee_id.filter(|s| !s.trim().is_empty()),
            creator_id: creator_trimmed.to_string(),
            due_date: input.due_date.filter(|s| !s.trim().is_empty()),
            labels: normalize_labels(input.labels),
            linked_entities: input.linked_entities,
            created_at: now,
            updated_at: now,
        };

        let task_ref = task.entity_ref()?;
        let targets: BTreeSet<EntityRef> = task.linked_entities.iter().cloned().collect();
        self.update_task_edges(&task_ref, targets);
        self.tasks.push(task.clone());
        Ok(task)
    }

    /// Lists Kanban tasks optionally filtered by status, priority, assignee, or label.
    pub fn list_tasks(&self, filter: Option<&TaskFilter>) -> Vec<TaskItem> {
        self.tasks
            .iter()
            .filter(|task| {
                let Some(f) = filter else {
                    return true;
                };
                if let Some(st) = f.status {
                    if task.status != st {
                        return false;
                    }
                }
                if let Some(pr) = f.priority {
                    if task.priority != pr {
                        return false;
                    }
                }
                if let Some(ref assignee) = f.assignee_id {
                    if task.assignee_id.as_deref() != Some(assignee.as_str()) {
                        return false;
                    }
                }
                if let Some(ref lbl) = f.label {
                    if !task.labels.iter().any(|l| l.eq_ignore_ascii_case(lbl)) {
                        return false;
                    }
                }
                true
            })
            .cloned()
            .collect()
    }

    /// Retrieves a single [`TaskItem`] by ID.
    pub fn get_task(&self, task_id: &str) -> Result<TaskItem, WorkdeckError> {
        self.tasks
            .iter()
            .find(|t| t.id == task_id)
            .cloned()
            .ok_or_else(|| WorkdeckError::NotFound(format!("task '{task_id}' not found")))
    }

    /// Updates fields on an existing [`TaskItem`] and refreshes indexed entity links.
    pub fn update_task(
        &mut self,
        task_id: &str,
        update: TaskUpdate,
    ) -> Result<TaskItem, WorkdeckError> {
        let idx = self
            .tasks
            .iter()
            .position(|t| t.id == task_id)
            .ok_or_else(|| WorkdeckError::NotFound(format!("task '{task_id}' not found")))?;

        if let Some(ref title) = update.title {
            if title.trim().is_empty() {
                return Err(WorkdeckError::InvalidInput(
                    "task title must not be empty".into(),
                ));
            }
            self.tasks[idx].title = title.trim().to_string();
        }
        if let Some(desc) = update.description {
            self.tasks[idx].description = desc.trim().to_string();
        }
        if let Some(status) = update.status {
            self.tasks[idx].status = status;
        }
        if let Some(priority) = update.priority {
            self.tasks[idx].priority = priority;
        }
        if let Some(assignee_opt) = update.assignee_id {
            self.tasks[idx].assignee_id = assignee_opt.filter(|s| !s.trim().is_empty());
        }
        if let Some(due_opt) = update.due_date {
            self.tasks[idx].due_date = due_opt.filter(|s| !s.trim().is_empty());
        }
        if let Some(labels) = update.labels {
            self.tasks[idx].labels = normalize_labels(labels);
        }
        if let Some(linked) = update.linked_entities {
            let task_ref = self.tasks[idx].entity_ref()?;
            let targets: BTreeSet<EntityRef> = linked.iter().cloned().collect();
            self.tasks[idx].linked_entities = linked;
            self.update_task_edges(&task_ref, targets);
        }

        self.tasks[idx].updated_at = Utc::now();
        Ok(self.tasks[idx].clone())
    }

    /// Deletes a Kanban [`TaskItem`] and removes all of its indexed Workgraph entity links.
    pub fn delete_task(&mut self, task_id: &str) -> Result<TaskItem, WorkdeckError> {
        let idx = self
            .tasks
            .iter()
            .position(|t| t.id == task_id)
            .ok_or_else(|| WorkdeckError::NotFound(format!("task '{task_id}' not found")))?;
        let removed = self.tasks.remove(idx);
        if let Ok(task_ref) = removed.entity_ref() {
            self.update_task_edges(&task_ref, BTreeSet::new());
        }
        Ok(removed)
    }

    fn insert_seeded_task(&mut self, task: TaskItem) -> Result<(), WorkdeckError> {
        let task_ref = task.entity_ref()?;
        let targets: BTreeSet<EntityRef> = task.linked_entities.iter().cloned().collect();
        self.update_task_edges(&task_ref, targets);
        self.tasks.push(task);
        Ok(())
    }

    fn update_task_edges(&mut self, source: &EntityRef, new_targets: BTreeSet<EntityRef>) {
        if let Some(old_targets) = self.task_outgoing.remove(source) {
            for old_target in old_targets {
                let remove_key = if let Some(backlinks) = self.task_incoming.get_mut(&old_target) {
                    backlinks.remove(source);
                    backlinks.is_empty()
                } else {
                    false
                };
                if remove_key {
                    self.task_incoming.remove(&old_target);
                }
            }
        }

        if !new_targets.is_empty() {
            for target in &new_targets {
                self.task_incoming
                    .entry(target.clone())
                    .or_default()
                    .insert(source.clone());
            }
            self.task_outgoing.insert(source.clone(), new_targets);
        }
    }

    // -------------------------------------------------------------------------
    // Multi-Stage OA Approval Center
    // -------------------------------------------------------------------------

    /// Lists all configured OA approval templates.
    pub fn list_approval_templates(&self) -> Vec<ApprovalTemplate> {
        self.approval_templates.clone()
    }

    /// Submits a new multi-stage OA approval workflow (validating `>= 1` stage) and posts
    /// a validated Workgraph [`InteractiveCard`] into `#approvals`.
    pub fn submit_approval(
        &mut self,
        input: SubmitApprovalInput,
    ) -> Result<ApprovalInstance, WorkdeckError> {
        let title_trimmed = input.title.trim();
        let requester_trimmed = input.requester_id.trim();
        if title_trimmed.is_empty() || requester_trimmed.is_empty() {
            return Err(WorkdeckError::InvalidInput(
                "approval title and requester_id must not be empty".into(),
            ));
        }
        if input.stages.is_empty() {
            return Err(WorkdeckError::InvalidInput(
                "approval workflow requires at least one stage".into(),
            ));
        }

        let mut stages = Vec::with_capacity(input.stages.len());
        for (idx, st) in input.stages.into_iter().enumerate() {
            let label = st.label.trim();
            let approver = st.approver_id.trim();
            if label.is_empty() || approver.is_empty() {
                return Err(WorkdeckError::InvalidInput(format!(
                    "approval stage {} must have non-empty label and approver_id",
                    idx + 1
                )));
            }
            stages.push(ApprovalStage {
                stage_index: idx,
                label: label.to_string(),
                approver_id: approver.to_string(),
                status: ApprovalStageStatus::Pending,
                comment: None,
                decided_at: None,
            });
        }

        let now = Utc::now();
        let instance = ApprovalInstance {
            id: format!("appr-{}", Uuid::new_v4()),
            template_id: input.template_id.trim().to_string(),
            category: input.category,
            title: title_trimmed.to_string(),
            requester_id: requester_trimmed.to_string(),
            fields: input.fields,
            attachments: input.attachments,
            stages,
            current_stage: 0,
            status: ApprovalOverallStatus::Pending,
            created_at: now,
            updated_at: now,
        };

        let card = build_oa_approval_card(&instance)?;
        let author_id = self.get_user(requester_trimmed).map(|u| u.id);
        let first_approver = instance
            .stages
            .first()
            .map(|s| s.approver_id.as_str())
            .unwrap_or("approver");
        let _ = self.post_message_full(PostMessageInput {
            channel: DEFAULT_APPROVALS_CHANNEL.into(),
            author: requester_trimmed.to_string(),
            author_id,
            body: format!(
                "New OA approval submitted: \"{}\" (id: {}, current approver: {}).",
                instance.title, instance.id, first_approver
            ),
            thread_root_id: None,
            attachments: instance.attachments.clone(),
            card: Some(card),
        })?;

        self.approvals.push(instance.clone());
        Ok(instance)
    }

    /// Lists all OA approval instances, optionally filtered by status.
    pub fn list_approvals(&self, status: Option<ApprovalOverallStatus>) -> Vec<ApprovalInstance> {
        match status {
            Some(st) => self
                .approvals
                .iter()
                .filter(|a| a.status == st)
                .cloned()
                .collect(),
            None => self.approvals.clone(),
        }
    }

    /// Retrieves a single [`ApprovalInstance`] by ID.
    pub fn get_approval(&self, id: &str) -> Result<ApprovalInstance, WorkdeckError> {
        self.approvals
            .iter()
            .find(|a| a.id == id)
            .cloned()
            .ok_or_else(|| WorkdeckError::NotFound(format!("approval '{id}' not found")))
    }

    /// Evaluates an OA approval decision inside [`WorkspaceStore`], enforcing that ONLY the
    /// current stage's approver or an active `Admin`/`Owner` can decide, updating workflow
    /// state, posting a status update to `#approvals`, and returning the [`AuditEvent`] to be
    /// appended into Cordon's SHA-256 [`cordon_core::AuditLog`].
    pub fn decide_approval_in_store(
        &mut self,
        id: &str,
        approver_id: &str,
        approved: bool,
        comment: Option<String>,
    ) -> Result<(ApprovalInstance, AuditEvent), WorkdeckError> {
        let approver_trimmed = approver_id.trim();
        if approver_trimmed.is_empty() {
            return Err(WorkdeckError::InvalidInput(
                "approver_id must not be empty".into(),
            ));
        }

        let caller_user = self.get_user(approver_trimmed);
        let is_admin_override = caller_user
            .as_ref()
            .is_some_and(|u| u.active && u.role.is_admin_or_owner());

        let idx = self
            .approvals
            .iter()
            .position(|a| a.id == id)
            .ok_or_else(|| WorkdeckError::NotFound(format!("approval '{id}' not found")))?;

        if self.approvals[idx].status != ApprovalOverallStatus::Pending {
            return Err(WorkdeckError::Conflict(format!(
                "approval '{id}' is already finalized ({:?})",
                self.approvals[idx].status
            )));
        }

        let stage_idx = self.approvals[idx].current_stage;
        let expected_approver = self.approvals[idx]
            .stages
            .get(stage_idx)
            .ok_or_else(|| {
                WorkdeckError::Internal(format!("approval '{id}' has invalid stage index"))
            })?
            .approver_id
            .clone();

        let matches_stage_approver = expected_approver == approver_trimmed
            || caller_user.as_ref().is_some_and(|u| {
                u.active
                    && (expected_approver == u.id
                        || expected_approver.eq_ignore_ascii_case(&u.email))
            });

        if !matches_stage_approver && !is_admin_override {
            return Err(WorkdeckError::Forbidden(format!(
                "actor '{approver_trimmed}' is not authorized to decide stage {} (expected '{expected_approver}' or an Admin/Owner)",
                stage_idx + 1
            )));
        }

        let now = Utc::now();
        let clean_comment = comment
            .map(|c| c.trim().to_string())
            .filter(|c| !c.is_empty());

        let total_stages = self.approvals[idx].stages.len();
        let stage_label = self.approvals[idx].stages[stage_idx].label.clone();

        {
            let stage = &mut self.approvals[idx].stages[stage_idx];
            stage.comment = clean_comment.clone();
            stage.decided_at = Some(now);
            stage.status = if approved {
                ApprovalStageStatus::Approved
            } else {
                ApprovalStageStatus::Rejected
            };
        }

        if approved {
            if stage_idx + 1 < total_stages {
                self.approvals[idx].current_stage = stage_idx + 1;
                self.approvals[idx].status = ApprovalOverallStatus::Pending;
            } else {
                self.approvals[idx].status = ApprovalOverallStatus::Approved;
            }
        } else {
            for remaining in self.approvals[idx].stages.iter_mut().skip(stage_idx + 1) {
                remaining.status = ApprovalStageStatus::Skipped;
            }
            self.approvals[idx].status = ApprovalOverallStatus::Rejected;
        }
        self.approvals[idx].updated_at = now;

        let updated = self.approvals[idx].clone();
        let principal_label = caller_user
            .as_ref()
            .map(|u| u.email.clone())
            .unwrap_or_else(|| approver_trimmed.to_string());
        let author_id = caller_user.as_ref().map(|u| u.id.clone());

        let note_suffix = clean_comment
            .as_ref()
            .map(|c| format!(" Note: {c}"))
            .unwrap_or_default();
        let status_body = match updated.status {
            ApprovalOverallStatus::Approved => format!(
                "OA approval \"{}\" ({}) APPROVED at final stage {}/{} ({stage_label}) by {principal_label}.{note_suffix}",
                updated.title,
                updated.id,
                stage_idx + 1,
                total_stages
            ),
            ApprovalOverallStatus::Rejected => format!(
                "OA approval \"{}\" ({}) REJECTED at stage {}/{} ({stage_label}) by {principal_label}.{note_suffix}",
                updated.title,
                updated.id,
                stage_idx + 1,
                total_stages
            ),
            ApprovalOverallStatus::Pending => {
                let next_approver = updated
                    .stages
                    .get(updated.current_stage)
                    .map(|s| s.approver_id.as_str())
                    .unwrap_or("next-approver");
                format!(
                    "OA approval \"{}\" ({}) stage {}/{} ({stage_label}) approved by {principal_label}; advanced to stage {}/{} (approver: {next_approver}).{note_suffix}",
                    updated.title,
                    updated.id,
                    stage_idx + 1,
                    total_stages,
                    updated.current_stage + 1,
                    total_stages
                )
            }
            ApprovalOverallStatus::Cancelled => format!(
                "OA approval \"{}\" ({}) was cancelled.",
                updated.title, updated.id
            ),
        };

        let _ = self.post_message_full(PostMessageInput {
            channel: DEFAULT_APPROVALS_CHANNEL.into(),
            author: principal_label.clone(),
            author_id,
            body: status_body,
            thread_root_id: None,
            attachments: Vec::new(),
            card: None,
        })?;

        let params_digest = canonical_json_digest(&json!({
            "approval_id": updated.id,
            "stage_index": stage_idx,
            "approved": approved,
            "comment": clean_comment,
            "overall_status": updated.status,
        }))?;
        let audit_event = AuditEvent {
            principal_id: principal_label,
            agent_id: None,
            action: "office.approval.decide".to_string(),
            risk_tier: Some(RiskTier::L2HumanConsent),
            params_digest,
            consent_nonce: None,
            outcome: if approved {
                AuditOutcome::Allowed
            } else {
                AuditOutcome::Denied {
                    reason: clean_comment
                        .unwrap_or_else(|| "rejected by OA stage approver".to_string()),
                }
            },
        };

        Ok((updated, audit_event))
    }

    /// Cancels a pending OA approval (permitted for the requester or an active Admin/Owner).
    pub fn cancel_approval(
        &mut self,
        id: &str,
        actor_id: &str,
    ) -> Result<ApprovalInstance, WorkdeckError> {
        let caller = self.get_user(actor_id);
        let is_admin = caller
            .as_ref()
            .is_some_and(|u| u.active && u.role.is_admin_or_owner());
        let idx = self
            .approvals
            .iter()
            .position(|a| a.id == id)
            .ok_or_else(|| WorkdeckError::NotFound(format!("approval '{id}' not found")))?;
        if self.approvals[idx].status != ApprovalOverallStatus::Pending {
            return Err(WorkdeckError::Conflict(format!(
                "approval '{id}' is already finalized"
            )));
        }
        let is_requester = self.approvals[idx].requester_id == actor_id
            || caller.as_ref().is_some_and(|u| {
                self.approvals[idx].requester_id == u.id
                    || self.approvals[idx]
                        .requester_id
                        .eq_ignore_ascii_case(&u.email)
            });
        if !is_requester && !is_admin {
            return Err(WorkdeckError::Forbidden(
                "only the requester or an Admin/Owner can cancel a pending approval".into(),
            ));
        }

        for stage in &mut self.approvals[idx].stages {
            if stage.status == ApprovalStageStatus::Pending {
                stage.status = ApprovalStageStatus::Skipped;
            }
        }
        self.approvals[idx].status = ApprovalOverallStatus::Cancelled;
        self.approvals[idx].updated_at = Utc::now();
        Ok(self.approvals[idx].clone())
    }

    // -------------------------------------------------------------------------
    // Calendar & Conference Room Booking
    // -------------------------------------------------------------------------

    /// Creates a [`CalendarEvent`], validating `end_at > start_at` and rejecting double-booked
    /// conference room panels with [`WorkdeckError::RoomBookingConflict`].
    pub fn create_calendar_event(
        &mut self,
        input: CreateCalendarEventInput,
    ) -> Result<CalendarEvent, WorkdeckError> {
        let title_trimmed = input.title.trim();
        let organizer_trimmed = input.organizer_id.trim();
        if title_trimmed.is_empty() || organizer_trimmed.is_empty() {
            return Err(WorkdeckError::InvalidInput(
                "calendar event title and organizer_id must not be empty".into(),
            ));
        }
        if input.end_at <= input.start_at {
            return Err(WorkdeckError::InvalidInput(
                "calendar event end_at must be strictly after start_at".into(),
            ));
        }

        let room_panel_id = input
            .room_panel_id
            .map(|r| r.trim().to_string())
            .filter(|r| !r.is_empty());

        if let Some(ref panel_id) = room_panel_id {
            if let Some(conflict) = self.calendar_events.iter().find(|ev| {
                ev.room_panel_id.as_deref() == Some(panel_id.as_str())
                    && ev.overlaps(input.start_at, input.end_at)
            }) {
                return Err(WorkdeckError::RoomBookingConflict(format!(
                    "conference panel '{panel_id}' is already booked by '{}' ({} to {})",
                    conflict.title, conflict.start_at, conflict.end_at
                )));
            }
        }

        let mut attendees = Vec::new();
        let mut seen = BTreeSet::new();
        seen.insert(organizer_trimmed.to_string());
        attendees.push(AttendeeRsvp {
            user_id: organizer_trimmed.to_string(),
            status: RsvpStatus::Accepted,
        });
        for att in input.attendee_ids {
            let trimmed = att.trim();
            if !trimmed.is_empty() && seen.insert(trimmed.to_string()) {
                attendees.push(AttendeeRsvp {
                    user_id: trimmed.to_string(),
                    status: RsvpStatus::Invited,
                });
            }
        }

        let meeting_room_code = input
            .meeting_room_code
            .map(|c| c.trim().to_string())
            .filter(|c| !c.is_empty())
            .unwrap_or_else(generate_meeting_room_code);

        let event = CalendarEvent {
            id: format!("evt-{}", Uuid::new_v4()),
            title: title_trimmed.to_string(),
            description: input.description.trim().to_string(),
            organizer_id: organizer_trimmed.to_string(),
            attendees,
            start_at: input.start_at,
            end_at: input.end_at,
            room_panel_id,
            meeting_room_code,
            created_at: Utc::now(),
        };
        self.calendar_events.push(event.clone());
        Ok(event)
    }

    /// Lists scheduled calendar events sorted by `start_at`, optionally filtered by time window
    /// and/or bound conference room `room_panel_id`.
    pub fn list_calendar_events(
        &self,
        from: Option<DateTime<Utc>>,
        to: Option<DateTime<Utc>>,
        room_panel_id: Option<&str>,
    ) -> Vec<CalendarEvent> {
        let mut out: Vec<CalendarEvent> = self
            .calendar_events
            .iter()
            .filter(|ev| {
                if let Some(f) = from {
                    if ev.end_at <= f {
                        return false;
                    }
                }
                if let Some(t) = to {
                    if ev.start_at >= t {
                        return false;
                    }
                }
                if let Some(panel_id) = room_panel_id {
                    if ev.room_panel_id.as_deref() != Some(panel_id) {
                        return false;
                    }
                }
                true
            })
            .cloned()
            .collect();
        out.sort_by_key(|ev| ev.start_at);
        out
    }

    /// Updates or records a participant's [`RsvpStatus`] on a scheduled calendar event.
    pub fn rsvp_calendar_event(
        &mut self,
        event_id: &str,
        user_id: &str,
        status: RsvpStatus,
    ) -> Result<CalendarEvent, WorkdeckError> {
        let user_trimmed = user_id.trim();
        if user_trimmed.is_empty() {
            return Err(WorkdeckError::InvalidInput(
                "RSVP user_id must not be empty".into(),
            ));
        }
        let event = self
            .calendar_events
            .iter_mut()
            .find(|ev| ev.id == event_id)
            .ok_or_else(|| {
                WorkdeckError::NotFound(format!("calendar event '{event_id}' not found"))
            })?;

        if let Some(existing) = event
            .attendees
            .iter_mut()
            .find(|a| a.user_id == user_trimmed)
        {
            existing.status = status;
        } else {
            event.attendees.push(AttendeeRsvp {
                user_id: user_trimmed.to_string(),
                status,
            });
        }

        Ok(event.clone())
    }

    /// Updates fields on a scheduled [`CalendarEvent`] when invoked by the event organizer
    /// or an administrator/owner, re-checking conference room panel overlap against all other
    /// events (excluding `event_id` itself) and returning [`WorkdeckError::Conflict`] on overlap.
    pub fn update_calendar_event(
        &mut self,
        event_id: &str,
        actor_id: &str,
        is_admin: bool,
        update: CalendarEventUpdate,
    ) -> Result<CalendarEvent, WorkdeckError> {
        let caller_user = self.get_user(actor_id);
        let idx = self
            .calendar_events
            .iter()
            .position(|ev| ev.id == event_id)
            .ok_or_else(|| {
                WorkdeckError::NotFound(format!("calendar event '{event_id}' not found"))
            })?;

        if !can_modify_calendar_event(
            &self.calendar_events[idx],
            actor_id,
            caller_user.as_ref(),
            is_admin,
        ) {
            return Err(WorkdeckError::Forbidden(
                "only the event organizer or an administrator can update this calendar event"
                    .into(),
            ));
        }

        let next_title = match update.title {
            Some(raw) => {
                let trimmed = raw.trim();
                if trimmed.is_empty() {
                    return Err(WorkdeckError::InvalidInput(
                        "calendar event title must not be empty".into(),
                    ));
                }
                trimmed.to_string()
            }
            None => self.calendar_events[idx].title.clone(),
        };

        let next_description = match update.description {
            Some(raw) => raw.trim().to_string(),
            None => self.calendar_events[idx].description.clone(),
        };

        let next_start = update
            .start_at
            .unwrap_or(self.calendar_events[idx].start_at);
        let next_end = update.end_at.unwrap_or(self.calendar_events[idx].end_at);
        if next_end <= next_start {
            return Err(WorkdeckError::InvalidInput(
                "calendar event end_at must be strictly after start_at".into(),
            ));
        }

        let next_room_panel_id = match update.room_panel_id {
            Some(inner) => inner
                .map(|r| r.trim().to_string())
                .filter(|r| !r.is_empty()),
            None => self.calendar_events[idx].room_panel_id.clone(),
        };

        if let Some(ref panel_id) = next_room_panel_id {
            if let Some(conflict) = self.calendar_events.iter().find(|ev| {
                ev.id != event_id
                    && ev.room_panel_id.as_deref() == Some(panel_id.as_str())
                    && ev.overlaps(next_start, next_end)
            }) {
                return Err(WorkdeckError::Conflict(format!(
                    "conference panel '{panel_id}' is already booked by '{}' ({} to {})",
                    conflict.title, conflict.start_at, conflict.end_at
                )));
            }
        }

        let event = &mut self.calendar_events[idx];
        event.title = next_title;
        event.description = next_description;
        event.start_at = next_start;
        event.end_at = next_end;
        event.room_panel_id = next_room_panel_id;
        Ok(event.clone())
    }

    /// Cancels and removes a scheduled [`CalendarEvent`], releasing any bound conference room slot.
    pub fn cancel_calendar_event(
        &mut self,
        event_id: &str,
    ) -> Result<CalendarEvent, WorkdeckError> {
        let idx = self
            .calendar_events
            .iter()
            .position(|ev| ev.id == event_id)
            .ok_or_else(|| {
                WorkdeckError::NotFound(format!("calendar event '{event_id}' not found"))
            })?;
        Ok(self.calendar_events.remove(idx))
    }

    /// Returns `true` if `panel_id` has an active meeting scheduled at `now` (`start_at <= now < end_at`).
    pub fn is_room_currently_in_meeting(&self, panel_id: &str, now: DateTime<Utc>) -> bool {
        self.calendar_events
            .iter()
            .any(|ev| ev.room_panel_id.as_deref() == Some(panel_id) && ev.is_active_at(now))
    }

    // -------------------------------------------------------------------------
    // Attachment Blob Metadata
    // -------------------------------------------------------------------------

    /// Registers uploaded content-addressed blob metadata so it is included in snapshots.
    pub fn register_blob_meta(
        &mut self,
        meta: BlobMetadata,
    ) -> Result<BlobMetadata, WorkdeckError> {
        if meta.blob_id.trim().is_empty() || meta.filename.trim().is_empty() {
            return Err(WorkdeckError::InvalidInput(
                "blob_id and filename must not be empty".into(),
            ));
        }
        if let Some(existing) = self
            .blobs_meta
            .iter_mut()
            .find(|b| b.blob_id == meta.blob_id)
        {
            *existing = meta.clone();
        } else {
            self.blobs_meta.push(meta.clone());
        }
        Ok(meta)
    }

    /// Looks up uploaded blob metadata by `blob_id`.
    pub fn get_blob_meta(&self, blob_id: &str) -> Option<BlobMetadata> {
        self.blobs_meta
            .iter()
            .find(|b| b.blob_id == blob_id)
            .cloned()
    }

    /// Lists all registered attachment blob metadata records.
    pub fn list_blobs_meta(&self) -> Vec<BlobMetadata> {
        self.blobs_meta.clone()
    }

    // -------------------------------------------------------------------------
    // Enterprise Webhook Bots (Incoming & Outgoing)
    // -------------------------------------------------------------------------

    /// Registers a new incoming webhook bot, returning its raw token once.
    pub fn create_incoming_webhook(
        &mut self,
        name: String,
        channel_id: String,
        created_by: String,
        with_signing_secret: bool,
    ) -> Result<CreatedIncomingWebhook, WorkdeckError> {
        self.webhooks
            .create_incoming(name, channel_id, created_by, with_signing_secret)
    }

    /// Lists all incoming webhooks as secret-free public views.
    pub fn list_incoming_webhooks(&self) -> Vec<PublicIncomingWebhookView> {
        self.webhooks.list_incoming()
    }

    /// Revokes (deactivates) an incoming webhook by ID.
    pub fn revoke_incoming_webhook(
        &mut self,
        webhook_id: &str,
    ) -> Result<PublicIncomingWebhookView, WorkdeckError> {
        self.webhooks.revoke_incoming(webhook_id)
    }

    /// Permanently deletes an incoming webhook registration by ID.
    pub fn delete_incoming_webhook(
        &mut self,
        webhook_id: &str,
    ) -> Result<PublicIncomingWebhookView, WorkdeckError> {
        self.webhooks.delete_incoming(webhook_id)
    }

    /// Authenticates an incoming webhook token via constant-time SHA-256 comparison.
    pub fn authenticate_incoming_webhook(
        &mut self,
        raw_token: &str,
    ) -> Result<IncomingWebhook, WorkdeckError> {
        self.webhooks.authenticate_incoming(raw_token)
    }

    /// Authenticates an incoming webhook token and optional HMAC-SHA256 signature header.
    pub fn authenticate_incoming_webhook_request(
        &mut self,
        raw_token: &str,
        raw_body: &[u8],
        signature_header: Option<&str>,
    ) -> Result<IncomingWebhook, WorkdeckError> {
        self.webhooks
            .authenticate_incoming_request(raw_token, raw_body, signature_header)
    }

    /// Registers a new outgoing webhook subscription with SSRF URL validation.
    pub fn create_outgoing_webhook(
        &mut self,
        name: String,
        url: String,
        events: Vec<String>,
        created_by: String,
        allow_local_dev: bool,
    ) -> Result<CreatedOutgoingWebhook, WorkdeckError> {
        self.webhooks
            .create_outgoing(name, url, events, created_by, allow_local_dev)
    }

    /// Lists all outgoing webhooks as secret-free public views.
    pub fn list_outgoing_webhooks(&self) -> Vec<PublicOutgoingWebhookView> {
        self.webhooks.list_outgoing()
    }

    /// Deletes an outgoing webhook subscription by ID.
    pub fn delete_outgoing_webhook(
        &mut self,
        webhook_id: &str,
    ) -> Result<PublicOutgoingWebhookView, WorkdeckError> {
        self.webhooks.delete_outgoing(webhook_id)
    }

    /// Sets an outgoing webhook subscription's active flag.
    pub fn set_outgoing_webhook_active(
        &mut self,
        webhook_id: &str,
        active: bool,
    ) -> Result<PublicOutgoingWebhookView, WorkdeckError> {
        self.webhooks.set_outgoing_active(webhook_id, active)
    }

    /// Toggles an outgoing webhook subscription's active flag.
    pub fn toggle_outgoing_webhook(
        &mut self,
        webhook_id: &str,
    ) -> Result<PublicOutgoingWebhookView, WorkdeckError> {
        self.webhooks.toggle_outgoing(webhook_id)
    }

    /// Lists active outgoing webhook subscriptions matching `event_type`.
    pub fn matching_outgoing_webhooks(&self, event_type: &str) -> Vec<OutgoingWebhook> {
        self.webhooks.matching_outgoing(event_type)
    }

    /// Records a bounded outgoing webhook delivery result (max 100 entries).
    pub fn record_webhook_delivery(&mut self, record: WebhookDeliveryRecord) {
        self.webhooks.record_delivery(record);
    }

    /// Lists outgoing webhook delivery records, optionally filtered by `webhook_id`.
    pub fn list_webhook_deliveries(&self, webhook_id: Option<&str>) -> Vec<WebhookDeliveryRecord> {
        self.webhooks.list_deliveries(webhook_id)
    }

    // -------------------------------------------------------------------------
    // Admin Integrations: LLM Provider & OIDC SSO Configuration
    // -------------------------------------------------------------------------

    /// Returns the internal [`LlmProviderConfig`] (for server-side completions only).
    pub fn llm_config(&self) -> LlmProviderConfig {
        self.llm_config.clone()
    }

    /// Returns the secret-free [`PublicLlmConfigView`].
    pub fn public_llm_config(&self) -> PublicLlmConfigView {
        self.llm_config.to_public_view()
    }

    /// Validates and updates the workspace [`LlmProviderConfig`].
    pub fn set_llm_config(
        &mut self,
        config: LlmProviderConfig,
    ) -> Result<PublicLlmConfigView, WorkdeckError> {
        validate_llm_config(&config)?;
        self.llm_binding = None;
        self.llm_config = config;
        Ok(self.llm_config.to_public_view())
    }

    /// Returns the internal [`OidcProviderConfig`] (for server-side OIDC exchanges only).
    pub fn oidc_config(&self) -> OidcProviderConfig {
        self.oidc_config.clone()
    }

    /// Returns the secret-free [`PublicOidcConfigView`].
    pub fn public_oidc_config(&self) -> PublicOidcConfigView {
        self.oidc_config.to_public_view()
    }

    /// Validates and updates the workspace [`OidcProviderConfig`].
    pub fn set_oidc_config(
        &mut self,
        config: OidcProviderConfig,
    ) -> Result<PublicOidcConfigView, WorkdeckError> {
        validate_oidc_config(&config)?;
        self.oidc_config = config;
        Ok(self.oidc_config.to_public_view())
    }

    /// Returns the workspace [`RegistrationPolicyConfig`].
    pub fn registration_policy(&self) -> RegistrationPolicyConfig {
        self.registration_policy.clone()
    }

    /// Validates and updates the workspace [`RegistrationPolicyConfig`].
    pub fn set_registration_policy(
        &mut self,
        config: RegistrationPolicyConfig,
    ) -> Result<RegistrationPolicyConfig, WorkdeckError> {
        validate_registration_policy(&config)?;
        self.registration_policy = config;
        Ok(self.registration_policy.clone())
    }

    /// Returns the internal [`OrgDefaultsConfig`] (server runtime only; may contain
    /// a server-side `default_model.api_key` — use [`WorkspaceStore::public_org_defaults`]
    /// for public API responses).
    pub fn org_defaults(&self) -> OrgDefaultsConfig {
        self.org_defaults.clone()
    }

    /// Returns the secret-free [`PublicOrgDefaultsView`].
    pub fn public_org_defaults(&self) -> PublicOrgDefaultsView {
        self.org_defaults.to_public_view()
    }

    /// Enforces Admin/Owner authorization, applies and validates `update` onto
    /// `self.org_defaults` (safely preserving or clearing `default_model.api_key`),
    /// and returns `(PublicOrgDefaultsView, AuditEvent)` for Cordon audit recording.
    pub fn update_org_defaults(
        &mut self,
        actor_id: &str,
        update: OrgDefaultsUpdate,
    ) -> Result<(PublicOrgDefaultsView, AuditEvent), WorkdeckError> {
        let actor_trimmed = actor_id.trim();
        if actor_trimmed.is_empty() {
            return Err(WorkdeckError::InvalidInput(
                "actor_id must not be empty".into(),
            ));
        }
        let actor = self
            .get_user(actor_trimmed)
            .filter(|u| u.active && u.role.is_admin_or_owner())
            .ok_or_else(|| {
                WorkdeckError::Forbidden(
                    "only active workspace Admins or Owners may update organization defaults"
                        .into(),
                )
            })?;

        let next = update.apply_onto(&self.org_defaults)?;
        let public = next.to_public_view();
        let params_value = serde_json::to_value(&public).map_err(|err| {
            WorkdeckError::Internal(format!(
                "failed to serialize org defaults audit view: {err}"
            ))
        })?;
        let params_digest = canonical_json_digest(&params_value)?;
        let audit_event = AuditEvent {
            principal_id: actor.email,
            agent_id: None,
            action: "office.org_defaults.update".to_string(),
            risk_tier: Some(RiskTier::L2HumanConsent),
            params_digest,
            consent_nonce: None,
            outcome: AuditOutcome::Allowed,
        };

        self.org_defaults = next;
        Ok((public, audit_event))
    }

    // -------------------------------------------------------------------------
    // Enterprise Webmail & Bridges (Mail-to-Task, Mail-to-Channel)
    // -------------------------------------------------------------------------

    fn canonical_user_id(&self, user_id: &str) -> String {
        self.get_user(user_id)
            .map(|u| u.id)
            .unwrap_or_else(|| user_id.trim().to_string())
    }

    /// Lists enterprise mail messages owned by `user_id`, sorted newest first.
    pub fn list_mail(
        &self,
        user_id: &str,
        folder: Option<MailFolder>,
        starred_only: bool,
        unread_only: bool,
        query: Option<&str>,
    ) -> Vec<MailMessage> {
        let uid = self.canonical_user_id(user_id);
        self.mail
            .list_mail(&uid, folder, starred_only, unread_only, query)
    }

    /// Retrieves a single [`MailMessage`] owned by `user_id`.
    pub fn get_mail(&self, user_id: &str, mail_id: &str) -> Result<MailMessage, WorkdeckError> {
        let uid = self.canonical_user_id(user_id);
        self.mail.get_mail(&uid, mail_id)
    }

    /// Counts unread Inbox messages for `user_id`.
    pub fn unread_mail_count(&self, user_id: &str) -> usize {
        let uid = self.canonical_user_id(user_id);
        self.mail.unread_count(&uid)
    }

    /// Saves or updates a draft in `user_id`'s [`MailFolder::Drafts`] folder.
    pub fn save_mail_draft(
        &mut self,
        user_id: &str,
        from_address: &str,
        from_name: &str,
        input: SendMailInput,
    ) -> Result<MailMessage, WorkdeckError> {
        let uid = self.canonical_user_id(user_id);
        self.mail.save_draft(&uid, from_address, from_name, input)
    }

    /// Sends an email: saves a `Sent` copy, delivers immediately into matching active
    /// internal users' `Inbox`, and returns `(sent_message, external_recipients)`.
    pub fn send_mail(
        &mut self,
        sender_user_id: &str,
        from_address: &str,
        from_name: &str,
        input: SendMailInput,
    ) -> Result<(MailMessage, Vec<String>), WorkdeckError> {
        let uid = self.canonical_user_id(sender_user_id);
        self.mail
            .send_mail(&uid, from_address, from_name, input, &self.users)
    }

    /// Delivers an inbound email into matching active local user mailboxes, deduplicating
    /// per recipient by `message_id` and linking replies via `in_reply_to`.
    pub fn deliver_inbound_mail(
        &mut self,
        input: InboundMailInput,
    ) -> Result<Vec<MailMessage>, WorkdeckError> {
        self.mail.deliver_inbound_mail(input, &self.users)
    }

    /// Delivers a system-generated email (verification code, reset notice, or `.ics` invite).
    pub fn deliver_system_mail(
        &mut self,
        recipient_user_id: Option<&str>,
        from_address: &str,
        to_address: &str,
        subject: &str,
        body: &str,
        ics_content: Option<String>,
    ) -> MailMessage {
        let resolved_uid = recipient_user_id
            .map(|id| self.canonical_user_id(id))
            .or_else(|| self.find_user_by_email(to_address).map(|u| u.id));
        self.mail.deliver_system_mail(
            resolved_uid.as_deref(),
            from_address,
            to_address,
            subject,
            body,
            ics_content,
        )
    }

    /// Updates read, starred, or folder flags on a mail message owned by `user_id`.
    pub fn update_mail_flags(
        &mut self,
        user_id: &str,
        mail_id: &str,
        read: Option<bool>,
        starred: Option<bool>,
        folder: Option<MailFolder>,
    ) -> Result<MailMessage, WorkdeckError> {
        let uid = self.canonical_user_id(user_id);
        self.mail
            .update_mail_flags(&uid, mail_id, read, starred, folder)
    }

    /// Moves a mail message to Trash (`Ok(false)`) or permanently purges it if already in Trash (`Ok(true)`).
    pub fn delete_mail(&mut self, user_id: &str, mail_id: &str) -> Result<bool, WorkdeckError> {
        let uid = self.canonical_user_id(user_id);
        self.mail.delete_mail(&uid, mail_id)
    }

    /// Updates transport delivery mode and status text on `mail_id`.
    pub fn update_mail_delivery_status(
        &mut self,
        mail_id: &str,
        mode: MailDeliveryMode,
        status: String,
    ) {
        self.mail.update_delivery_status(mail_id, mode, status);
    }

    /// Bridges an email message owned by `user_id` into a Kanban [`TaskItem`], linking
    /// `workgraph://mail/<id>` in the task description, indexing a Workgraph reference, and
    /// storing `linked_task_id` on the source [`MailMessage`].
    pub fn mail_to_task(
        &mut self,
        user_id: &str,
        mail_id: &str,
    ) -> Result<TaskItem, WorkdeckError> {
        let uid = self.canonical_user_id(user_id);
        let mail = self.mail.get_mail(&uid, mail_id)?;
        let title = if mail.subject.trim().is_empty() {
            format!("Follow up on email {}", mail.id)
        } else {
            mail.subject.clone()
        };
        let description = format!(
            "Source: workgraph://mail/{}\nFrom: {} <{}>\nTo: {}\n\n{}",
            mail.id,
            mail.from_name,
            mail.from_address,
            mail.to.join(", "),
            mail.body.trim()
        );
        let mut linked_entities = Vec::new();
        if let Ok(msg_ref) = EntityRef::new(EntityKind::Mail, &mail.id) {
            linked_entities.push(msg_ref);
        }
        let task = self.create_task(CreateTaskInput {
            title,
            description,
            status: TaskStatus::Backlog,
            priority: TaskPriority::Medium,
            assignee_id: Some(uid.clone()),
            creator_id: uid.clone(),
            due_date: None,
            labels: vec!["mail".into()],
            linked_entities,
        })?;
        let _ = self.mail.set_linked_task(&uid, &mail.id, task.id.clone())?;
        Ok(task)
    }

    /// Forwards an email owned by `user_id` into a team messenger channel, preserving
    /// attachments and citing `workgraph://mail/<id>`.
    pub fn forward_mail_to_channel(
        &mut self,
        user_id: &str,
        mail_id: &str,
        channel_id: &str,
    ) -> Result<ChannelMessage, WorkdeckError> {
        let uid = self.canonical_user_id(user_id);
        let mail = self.mail.get_mail(&uid, mail_id)?;
        let channel_trimmed = channel_id.trim();
        if channel_trimmed.is_empty() {
            return Err(WorkdeckError::InvalidInput(
                "target channel_id must not be empty".into(),
            ));
        }
        let target_channel = self
            .channels
            .iter()
            .find(|c| {
                c.id == channel_trimmed
                    || normalize_channel_key(&c.id) == normalize_channel_key(channel_trimmed)
                    || normalize_channel_key(&c.name) == normalize_channel_key(channel_trimmed)
            })
            .map(|c| {
                if c.kind == ChannelKind::Direct {
                    c.id.clone()
                } else {
                    c.name.clone()
                }
            })
            .unwrap_or_else(|| channel_trimmed.to_string());

        let author_label = self
            .get_user(&uid)
            .map(|u| u.email)
            .unwrap_or_else(|| uid.clone());
        let body = format!(
            "[Forwarded Mail: {}] (workgraph://mail/{})\nFrom: {} <{}>\n\n{}",
            mail.subject,
            mail.id,
            mail.from_name,
            mail.from_address,
            mail.body.trim()
        );
        self.post_message_full(PostMessageInput {
            channel: target_channel,
            author: author_label,
            author_id: Some(uid),
            body,
            thread_root_id: None,
            attachments: mail.attachments,
            card: None,
        })
    }

    /// Returns aggregate mailbox transport counts `(total, queued_external, system_outbox)`.
    pub fn mail_queue_stats(&self) -> (usize, usize, usize) {
        let all = self.mail.all_messages();
        let queued_external = all
            .iter()
            .filter(|m| {
                m.delivery_mode == MailDeliveryMode::SmtpOutbound
                    && m.delivery_status == "queued_external"
            })
            .count();
        let system_outbox = all
            .iter()
            .filter(|m| m.delivery_mode == MailDeliveryMode::SystemOutbox)
            .count();
        (all.len(), queued_external, system_outbox)
    }

    // -------------------------------------------------------------------------
    // Shared Team Drive (Folders & Files)
    // -------------------------------------------------------------------------

    /// Creates a Shared Team Drive folder.
    pub fn create_drive_folder(
        &mut self,
        name: String,
        parent_id: Option<String>,
        scope: DriveScope,
        department_id: Option<String>,
        owner_id: String,
    ) -> Result<DriveFolder, WorkdeckError> {
        let owner = self.canonical_user_id(&owner_id);
        self.drive
            .create_folder(name, parent_id, scope, department_id, owner)
    }

    /// Lists Shared Team Drive folders optionally filtered by scope and/or parent folder.
    pub fn list_drive_folders(
        &self,
        scope: Option<DriveScope>,
        parent_id: Option<&str>,
    ) -> Vec<DriveFolder> {
        self.drive.list_folders(scope, parent_id)
    }

    /// Renames a Shared Team Drive folder after verifying active member/owner permissions.
    ///
    /// Returns `(updated_folder, previous_name, audit_principal_id)`.
    pub fn rename_drive_folder(
        &mut self,
        actor_id: &str,
        folder_id: &str,
        new_name: String,
    ) -> Result<(DriveFolder, String, String), WorkdeckError> {
        let actor_trimmed = actor_id.trim();
        if actor_trimmed.is_empty() {
            return Err(WorkdeckError::InvalidInput(
                "actor_id must not be empty".into(),
            ));
        }

        let existing = self.drive.get_folder(folder_id)?;
        let previous_name = existing.name.clone();
        let actor_user = self.get_user(actor_trimmed);

        let principal_id = if !self.users.is_empty() {
            let Some(user) = actor_user else {
                return Err(WorkdeckError::Forbidden(
                    "unknown actor cannot rename drive folders".into(),
                ));
            };
            if !user.active {
                return Err(WorkdeckError::Forbidden(
                    "inactive user cannot rename drive folders".into(),
                ));
            }
            if user.role == UserRole::Guest {
                return Err(WorkdeckError::Forbidden(
                    "guests cannot rename drive folders".into(),
                ));
            }
            if existing.scope == DriveScope::Personal {
                let is_owner = existing.owner_id == user.id
                    || existing.owner_id.eq_ignore_ascii_case(&user.email);
                if !is_owner {
                    return Err(WorkdeckError::Forbidden(
                        "cannot rename another user's personal drive folder".into(),
                    ));
                }
            }
            user.id
        } else {
            if existing.scope == DriveScope::Personal && existing.owner_id != actor_trimmed {
                return Err(WorkdeckError::Forbidden(
                    "cannot rename another user's personal drive folder".into(),
                ));
            }
            actor_trimmed.to_owned()
        };

        let updated = self.drive.rename_folder(folder_id, new_name)?;
        Ok((updated, previous_name, principal_id))
    }

    pub(crate) fn rollback_drive_folder_name(&mut self, folder_id: &str, previous_name: String) {
        self.drive.restore_folder_name(folder_id, previous_name);
    }

    /// Aggregates owner-scoped actionable unread notifications across OA approvals,
    /// due personal reminders, pending `L1/L2` agent consent proposals, unread owner
    /// mailbox messages, and unread `@mentions` in channels visible to `owner`.
    ///
    /// Strictly read-only: never mutates read state or approval state, and never
    /// leaks private channels or other users' personal data.
    pub fn list_notifications(&self, owner: &str, now: DateTime<Utc>) -> NotificationFeed {
        let owner_trimmed = owner.trim();
        if owner_trimmed.is_empty() {
            return NotificationFeed::default();
        }
        let user = self.get_user(owner_trimmed);

        let matches_principal = |candidate: &str| -> bool {
            candidate == owner_trimmed
                || user
                    .as_ref()
                    .is_some_and(|u| candidate == u.id || candidate.eq_ignore_ascii_case(&u.email))
        };

        let matches_mention = |handle: &str| -> bool {
            let h = handle.trim().to_ascii_lowercase();
            if h.is_empty() {
                return false;
            }
            if h == owner_trimmed.to_ascii_lowercase() {
                return true;
            }
            if owner_trimmed
                .split_once('@')
                .is_some_and(|(local, _)| !local.is_empty() && h == local.to_ascii_lowercase())
            {
                return true;
            }
            if let Some(ref u) = user {
                if h == u.id.to_ascii_lowercase()
                    || h == u.email.to_ascii_lowercase()
                    || u.email.split_once('@').is_some_and(|(local, _)| {
                        !local.is_empty() && h == local.to_ascii_lowercase()
                    })
                    || (!u.display_name.trim().is_empty()
                        && u.display_name.trim().eq_ignore_ascii_case(&h))
                {
                    return true;
                }
            }
            false
        };

        let mut counts = NotificationCounts::default();
        let mut items = Vec::new();

        // 1. Pending OA approvals where the owner is the active stage approver.
        for appr in self.list_approvals(Some(ApprovalOverallStatus::Pending)) {
            if let Some(stage) = appr.stages.get(appr.current_stage) {
                if matches_principal(&stage.approver_id) {
                    counts.approvals += 1;
                    items.push(UnifiedNotificationItem {
                        id: format!("notif-approval-{}", appr.id),
                        kind: NotificationKind::Approval,
                        title: appr.title.clone(),
                        subtitle: format!(
                            "Stage {}/{}: {} · {}",
                            appr.current_stage + 1,
                            appr.stages.len(),
                            stage.label,
                            appr.requester_id
                        ),
                        target_view: "approvals".to_owned(),
                        target_id: appr.id,
                        severity: NotificationSeverity::Urgent,
                        created_at: appr.updated_at,
                        unread: true,
                    });
                }
            }
        }

        // 2 & 3. Owner-private personal desk: due reminders and pending L1/L2 agent consents.
        let personal_desk = self
            .personal
            .owner_desk(owner_trimmed)
            .or_else(|| user.as_ref().and_then(|u| self.personal.owner_desk(&u.id)));

        if let Some(desk) = personal_desk {
            for rem in &desk.reminders {
                if rem.is_due_at(now) {
                    counts.reminders += 1;
                    let trigger_at = rem.active_due_at().unwrap_or(rem.due_at);
                    let severity = if trigger_at <= now - Duration::hours(1) {
                        NotificationSeverity::Urgent
                    } else {
                        NotificationSeverity::Warn
                    };
                    let subtitle = if rem.notes.trim().is_empty() {
                        format!("Due {}", trigger_at.format("%Y-%m-%d %H:%M UTC"))
                    } else {
                        rem.notes.trim().chars().take(120).collect()
                    };
                    items.push(UnifiedNotificationItem {
                        id: format!("notif-reminder-{}", rem.id),
                        kind: NotificationKind::Reminder,
                        title: rem.title.clone(),
                        subtitle,
                        target_view: "today".to_owned(),
                        target_id: rem.id.to_string(),
                        severity,
                        created_at: trigger_at,
                        unread: true,
                    });
                }
            }

            let mut seen_consent_actions = BTreeSet::new();
            for run in &desk.assistant_runs {
                for action in &run.proposed_actions {
                    if action.status == ProposedActionStatus::Pending
                        && seen_consent_actions.insert(action.id)
                    {
                        counts.agent_consents += 1;
                        let severity = if action.risk_tier.starts_with("L2") {
                            NotificationSeverity::Urgent
                        } else {
                            NotificationSeverity::Warn
                        };
                        items.push(UnifiedNotificationItem {
                            id: format!("notif-consent-{}", action.id),
                            kind: NotificationKind::AgentConsent,
                            title: action.summary.clone(),
                            subtitle: format!(
                                "{} consent awaiting your approval",
                                action.risk_tier
                            ),
                            target_view: "today".to_owned(),
                            target_id: action
                                .thread_id
                                .clone()
                                .unwrap_or_else(|| run.id.to_string()),
                            severity,
                            created_at: run.created_at,
                            unread: true,
                        });
                    }
                }
            }

            // Pick up any pending ConsentChallenge directly on threads not already represented.
            for thread in &desk.agent_threads {
                let mut pending_in_thread: BTreeMap<Uuid, (String, String, DateTime<Utc>)> =
                    BTreeMap::new();
                for ev in &thread.events {
                    if let AgentEventKind::ConsentChallenge {
                        action_id,
                        title,
                        risk_tier,
                        status,
                        ..
                    } = &ev.kind
                    {
                        if status == "pending" {
                            pending_in_thread.insert(
                                *action_id,
                                (title.clone(), risk_tier.clone(), ev.timestamp),
                            );
                        } else {
                            pending_in_thread.remove(action_id);
                        }
                    }
                }
                for (action_id, (title, risk_tier, ts)) in pending_in_thread {
                    if seen_consent_actions.insert(action_id) {
                        counts.agent_consents += 1;
                        let severity = if risk_tier.starts_with("L2") {
                            NotificationSeverity::Urgent
                        } else {
                            NotificationSeverity::Warn
                        };
                        items.push(UnifiedNotificationItem {
                            id: format!("notif-consent-{action_id}"),
                            kind: NotificationKind::AgentConsent,
                            title,
                            subtitle: format!("{risk_tier} consent awaiting your approval"),
                            target_view: "today".to_owned(),
                            target_id: thread.id.clone(),
                            severity,
                            created_at: ts,
                            unread: true,
                        });
                    }
                }
            }
        }

        // 4. Unread mailbox inbox messages owned by `owner`.
        for msg in self.list_mail(owner_trimmed, Some(MailFolder::Inbox), false, true, None) {
            counts.unread_mail += 1;
            items.push(UnifiedNotificationItem {
                id: format!("notif-mail-{}", msg.id),
                kind: NotificationKind::Mail,
                title: msg.subject,
                subtitle: format!("From {}", msg.from_address),
                target_view: "mail".to_owned(),
                target_id: msg.id,
                severity: NotificationSeverity::Info,
                created_at: msg.created_at,
                unread: true,
            });
        }

        // 5. Unread @mentions strictly inside channels visible to `owner`.
        // Resolve each message's canonical owning channel across ALL workspace channels first
        // (exact `id` match takes strict precedence) so a non-visible private/DM channel can
        // never collide with or leak into a visible channel sharing a similar name/slug.
        let visible_channels = self.list_channels_for_user(owner_trimmed);
        let visible_by_id: BTreeMap<&str, &Channel> = visible_channels
            .iter()
            .map(|ch| (ch.id.as_str(), ch))
            .collect();
        for msg in &self.messages {
            if msg.deleted || msg.mentions.is_empty() {
                continue;
            }
            if matches_principal(&msg.author)
                || msg.author_id.as_deref().is_some_and(&matches_principal)
            {
                continue;
            }
            if msg.read_by.iter().any(|reader| matches_principal(reader)) {
                continue;
            }
            if !msg.mentions.iter().any(|h| matches_mention(h)) {
                continue;
            }
            let Some(resolved) = self.resolve_message_channel(&msg.channel) else {
                continue;
            };
            let Some(channel) = visible_by_id.get(resolved.id.as_str()) else {
                // Message belongs to a private/DM channel this owner cannot see: never expose!
                continue;
            };
            counts.mentions += 1;
            items.push(UnifiedNotificationItem {
                id: format!("notif-mention-{}", msg.id),
                kind: NotificationKind::Mention,
                title: format!("{} mentioned you in {}", msg.author, channel.name),
                subtitle: msg.body.trim().chars().take(140).collect(),
                target_view: "messenger".to_owned(),
                target_id: channel.id.clone(),
                severity: NotificationSeverity::Warn,
                created_at: msg.created_at,
                unread: true,
            });
        }

        let total_unread = counts.approvals
            + counts.reminders
            + counts.agent_consents
            + counts.unread_mail
            + counts.mentions;

        items.sort_by(|a, b| {
            b.created_at
                .cmp(&a.created_at)
                .then_with(|| a.id.cmp(&b.id))
        });
        items.truncate(MAX_NOTIFICATION_ITEMS);

        NotificationFeed {
            total_unread,
            counts,
            items,
        }
    }

    /// Deletes an empty Shared Team Drive folder.
    pub fn delete_drive_folder(&mut self, folder_id: &str) -> Result<DriveFolder, WorkdeckError> {
        self.drive.delete_folder(folder_id)
    }

    /// Registers a file entry inside a Shared Team Drive folder.
    pub fn add_drive_file(
        &mut self,
        mut input: AddDriveFileInput,
    ) -> Result<DriveFile, WorkdeckError> {
        input.uploaded_by = self.canonical_user_id(&input.uploaded_by);
        self.drive.add_file(input)
    }

    /// Lists Shared Team Drive files optionally filtered by folder and substring query.
    pub fn list_drive_files(&self, folder_id: Option<&str>, query: Option<&str>) -> Vec<DriveFile> {
        self.drive.list_files(folder_id, query)
    }

    /// Retrieves a single Shared Team Drive file by ID.
    pub fn get_drive_file(&self, file_id: &str) -> Result<DriveFile, WorkdeckError> {
        self.drive.get_file(file_id)
    }

    /// Moves a Shared Team Drive file into another folder.
    pub fn move_drive_file(
        &mut self,
        file_id: &str,
        target_folder_id: &str,
    ) -> Result<DriveFile, WorkdeckError> {
        self.drive.move_file(file_id, target_folder_id)
    }

    pub(crate) fn describe_drive_file(
        &mut self,
        id: &str,
        description: String,
    ) -> Result<DriveFile, WorkdeckError> {
        self.drive.describe(id, description)
    }

    /// Permanently deletes a Shared Team Drive file entry.
    pub fn delete_drive_file(&mut self, file_id: &str) -> Result<DriveFile, WorkdeckError> {
        self.drive.delete_file(file_id)
    }

    /// Increments the download counter for a Shared Team Drive file.
    pub fn increment_drive_file_download(
        &mut self,
        file_id: &str,
    ) -> Result<DriveFile, WorkdeckError> {
        self.drive.increment_download(file_id)
    }

    // -------------------------------------------------------------------------
    // In-App Server, Domain & Mail Server Management
    // -------------------------------------------------------------------------

    /// Lists all managed servers as secret-free public views.
    pub fn list_managed_servers(&self) -> Vec<PublicManagedServerView> {
        self.infra.list_servers()
    }

    /// Returns raw internal managed server records (server-side health/hook operations only).
    pub fn managed_servers_raw(&self) -> Vec<ManagedServer> {
        self.infra.servers_raw().to_vec()
    }

    /// Resolves a managed server by ID, name, or host.
    pub fn get_managed_server(&self, id_or_name: &str) -> Option<ManagedServer> {
        self.infra.get_server(id_or_name)
    }

    /// Creates or updates a managed server.
    pub fn upsert_managed_server(
        &mut self,
        input: UpsertManagedServerInput,
    ) -> Result<PublicManagedServerView, WorkdeckError> {
        self.infra.upsert_server(input)
    }

    /// Deletes a managed server by ID.
    pub fn delete_managed_server(
        &mut self,
        id: &str,
    ) -> Result<PublicManagedServerView, WorkdeckError> {
        self.infra.delete_server(id)
    }

    /// Records the latest health check telemetry for a managed server.
    pub fn record_server_health(
        &mut self,
        id: &str,
        status: ServerHealthStatus,
        latency_ms: Option<u64>,
        message: String,
    ) -> Result<PublicManagedServerView, WorkdeckError> {
        self.infra
            .record_server_health(id, status, latency_ms, message)
    }

    /// Records a Cordon-authorized controlled service restart on a managed server.
    pub fn record_service_restart(
        &mut self,
        server_id: Option<&str>,
        service: &str,
        actor: &str,
        reason: &str,
    ) -> Result<PublicManagedServerView, WorkdeckError> {
        self.infra
            .record_service_restart(server_id, service, actor, reason)
    }

    /// Lists all managed domains as secret-free public views.
    pub fn list_managed_domains(&self) -> Vec<PublicManagedDomainView> {
        self.infra.list_domains()
    }

    /// Returns raw internal managed domain records (server-side DNS provider calls only).
    pub fn managed_domains_raw(&self) -> Vec<ManagedDomain> {
        self.infra.domains_raw().to_vec()
    }

    /// Resolves a managed domain by ID or domain name.
    pub fn get_managed_domain(&self, id_or_name: &str) -> Option<ManagedDomain> {
        self.infra.get_domain(id_or_name)
    }

    /// Resolves the default target managed domain name.
    pub fn default_managed_domain_name(&self) -> Option<String> {
        self.infra.default_domain_name()
    }

    /// Creates or updates a managed domain.
    pub fn upsert_managed_domain(
        &mut self,
        input: UpsertManagedDomainInput,
    ) -> Result<PublicManagedDomainView, WorkdeckError> {
        self.infra.upsert_domain(input)
    }

    /// Deletes a managed domain by ID or domain name.
    pub fn delete_managed_domain(
        &mut self,
        id_or_name: &str,
    ) -> Result<PublicManagedDomainView, WorkdeckError> {
        self.infra.delete_domain(id_or_name)
    }

    /// Audits a managed domain's DNS records and stores `last_audit`.
    pub fn audit_managed_domain(
        &mut self,
        id_or_name: &str,
    ) -> Result<DomainDnsAudit, WorkdeckError> {
        self.infra.audit_domain(id_or_name)
    }

    /// Reconciles missing Web/MX/SPF/DKIM/DMARC records on a managed domain.
    pub fn apply_managed_domain_dns(
        &mut self,
        id_or_name: &str,
    ) -> Result<(DomainDnsAudit, Vec<DnsRecordSpec>), WorkdeckError> {
        self.infra.apply_domain_dns(id_or_name)
    }

    /// Rotates DKIM selector and keypair on a managed domain.
    pub fn rotate_managed_domain_dkim(
        &mut self,
        id_or_name: &str,
    ) -> Result<(String, DnsRecordSpec, DomainDnsAudit), WorkdeckError> {
        self.infra.rotate_dkim(id_or_name)
    }

    /// Returns the internal [`MailServerConfig`] (server-side SMTP/IMAP transport only).
    pub fn mail_server_config(&self) -> MailServerConfig {
        self.infra.mail_config()
    }

    /// Returns the secret-free [`PublicMailServerConfigView`].
    pub fn public_mail_server_config(&self) -> PublicMailServerConfigView {
        self.infra.public_mail_config()
    }

    /// Validates and persists the workspace [`MailServerConfig`].
    pub fn set_mail_server_config(
        &mut self,
        config: MailServerConfig,
    ) -> Result<PublicMailServerConfigView, WorkdeckError> {
        self.infra.set_mail_config(config)
    }

    /// Records the result of an outbound SMTP relay attempt.
    pub fn record_mail_delivery_result(&mut self, ok: bool, error: Option<String>) {
        self.infra.record_mail_delivery_result(ok, error);
    }

    /// Records the result of an SMTP connectivity probe.
    pub fn record_mail_test_result(&mut self, ok: bool, error: Option<String>) {
        self.infra.record_mail_test_result(ok, error);
    }

    // -------------------------------------------------------------------------
    // Aggregate Counters
    // -------------------------------------------------------------------------

    /// Returns the number of stored messages.
    pub fn message_count(&self) -> usize {
        self.messages.len()
    }

    /// Returns the number of indexed documents.
    pub fn document_count(&self) -> usize {
        self.graph.document_count()
    }

    /// Returns the number of indexed interactive cards.
    pub fn card_count(&self) -> usize {
        self.graph.card_count()
    }

    /// Returns the number of departments.
    pub fn department_count(&self) -> usize {
        self.departments.len()
    }

    /// Returns the number of organization users.
    pub fn user_count(&self) -> usize {
        self.users.len()
    }

    /// Returns the number of channels.
    pub fn channel_count(&self) -> usize {
        self.channels.len()
    }

    /// Returns the number of Kanban tasks.
    pub fn task_count(&self) -> usize {
        self.tasks.len()
    }

    /// Returns the total number of OA approval instances across all statuses.
    pub fn approval_count(&self) -> usize {
        self.approvals.len()
    }

    /// Returns the number of pending OA approvals.
    pub fn pending_approval_count(&self) -> usize {
        self.approvals
            .iter()
            .filter(|a| a.status == ApprovalOverallStatus::Pending)
            .count()
    }

    /// Returns the number of scheduled calendar events.
    pub fn calendar_event_count(&self) -> usize {
        self.calendar_events.len()
    }

    /// Returns the number of registered incoming webhook bots.
    pub fn incoming_webhook_count(&self) -> usize {
        self.webhooks.incoming_count()
    }

    /// Returns the number of registered outgoing webhook subscriptions.
    pub fn outgoing_webhook_count(&self) -> usize {
        self.webhooks.outgoing_count()
    }

    /// Returns the total number of stored enterprise mailbox messages.
    pub fn mail_message_count(&self) -> usize {
        self.mail.total_count()
    }

    /// Returns the total number of Shared Team Drive files.
    pub fn drive_file_count(&self) -> usize {
        self.drive.file_count()
    }

    /// Returns the number of registered managed infrastructure servers.
    pub fn managed_server_count(&self) -> usize {
        self.infra.server_count()
    }

    /// Returns the number of registered managed domains.
    pub fn managed_domain_count(&self) -> usize {
        self.infra.domain_count()
    }
}

fn is_actor_match(owner: &str, actor_id: &str, caller_user: Option<&UserAccount>) -> bool {
    owner == actor_id
        || caller_user.is_some_and(|u| owner == u.id || owner.eq_ignore_ascii_case(&u.email))
}

fn can_modify_channel(
    channel: &Channel,
    actor_id: &str,
    caller_user: Option<&UserAccount>,
    is_admin: bool,
) -> bool {
    is_admin
        || caller_user.is_some_and(|u| u.active && u.role.is_admin_or_owner())
        || is_actor_match(&channel.created_by, actor_id, caller_user)
}

fn can_modify_calendar_event(
    event: &CalendarEvent,
    actor_id: &str,
    caller_user: Option<&UserAccount>,
    is_admin: bool,
) -> bool {
    is_admin
        || caller_user.is_some_and(|u| u.active && u.role.is_admin_or_owner())
        || is_actor_match(&event.organizer_id, actor_id, caller_user)
}

fn can_modify_message(
    msg: &ChannelMessage,
    actor_id: &str,
    caller_user: Option<&UserAccount>,
    is_admin: bool,
) -> bool {
    if is_admin {
        return true;
    }
    if caller_user.is_some_and(|u| u.active && u.role.is_admin_or_owner()) {
        return true;
    }
    if msg.author == actor_id || msg.author_id.as_deref() == Some(actor_id) {
        return true;
    }
    if let Some(user) = caller_user {
        if msg.author_id.as_deref() == Some(user.id.as_str())
            || msg.author.eq_ignore_ascii_case(&user.email)
        {
            return true;
        }
    }
    false
}

fn dedup_preserve_order(items: &mut Vec<String>) {
    let mut seen = BTreeSet::new();
    items.retain(|item| seen.insert(item.clone()));
}

fn normalize_labels(labels: Vec<String>) -> Vec<String> {
    let mut out: Vec<String> = labels
        .into_iter()
        .map(|l| l.trim().to_string())
        .filter(|l| !l.is_empty())
        .collect();
    dedup_preserve_order(&mut out);
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use workgraph_schema::PatchOp;

    #[test]
    fn demo_seed_indexes_runbook_backlinks_and_patches_atomically(
    ) -> Result<(), Box<dyn std::error::Error>> {
        let mut store = WorkspaceStore::new();
        store.seed_demo()?;

        let links = store.backlinks("workgraph://endpoint/panel-room-301")?;
        assert!(links
            .incoming
            .contains(&"workgraph://document/doc-room-301-ops".to_string()));
        assert!(links
            .incoming
            .contains(&"workgraph://task/task-demo-2".to_string()));

        let patched = store.patch_document(
            DEMO_RUNBOOK_DOC_ID,
            &DocumentPatch {
                expected_revision: 1,
                author: "alice@example.com".into(),
                summary: "Complete health verification step".into(),
                ops: vec![PatchOp::ToggleChecklist {
                    block_id: "b2".into(),
                    checked: true,
                }],
            },
        )?;
        assert_eq!(patched.revision, 2);
        assert!(patched.render_markdown().contains("- [x] Inspect panel"));

        let history = store.list_doc_history(DEMO_RUNBOOK_DOC_ID)?;
        assert_eq!(history.len(), 2);
        assert_eq!(history[1].revision, 2);
        assert_eq!(history[1].author, "alice@example.com");
        Ok(())
    }
}

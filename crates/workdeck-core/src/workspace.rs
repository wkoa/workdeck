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
use crate::error::WorkdeckError;
use crate::integrations::{
    validate_llm_config, validate_oidc_config, LlmProviderConfig, OidcProviderConfig,
    PublicLlmConfigView, PublicOidcConfigView,
};
use crate::messenger::{
    extract_mentions, format_channel_display_name, normalize_channel_key, paginate_messages,
    BlobMetadata, Channel, ChannelKind, PostMessageInput, DEFAULT_ENGINEERING_CHANNEL,
    DEFAULT_GENERAL_CHANNEL,
};
use crate::org::{
    generate_invite_code, Department, InviteToken, PublicUserView, UserAccount, UserRole,
};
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
    oidc_config: OidcProviderConfig,
}

impl Default for WorkspaceStore {
    fn default() -> Self {
        Self {
            organization_name: "Workdeck Workspace".to_string(),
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
            oidc_config: OidcProviderConfig::default(),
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
            llm_config: self.llm_config.clone(),
            oidc_config: self.oidc_config.clone(),
        }
    }

    /// Reconstructs a [`WorkspaceStore`] from a [`PersistedWorkspaceSnapshot`], rebuilding
    /// the [`WorkspaceGraph`] document/card indexes and bidirectional task link tables.
    pub fn from_snapshot(snapshot: PersistedWorkspaceSnapshot) -> Result<Self, WorkdeckError> {
        let mut store = Self {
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
            oidc_config: snapshot.oidc_config,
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

        for task in snapshot.tasks {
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
        let _ = self.create_calendar_event(CreateCalendarEventInput {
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
        };
        self.messages.push(msg.clone());
        Ok(msg)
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

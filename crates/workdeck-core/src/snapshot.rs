//! Serializable full-workspace persistence snapshot decoupled from `workdeck-storage`.
//!
//! `workdeck-server` uses [`PersistedWorkspaceSnapshot`] alongside
//! [`crate::WorkdeckState::export_snapshot`] and [`crate::WorkdeckState::restore_snapshot`]
//! to persist and reload complete workspace state cleanly.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use workgraph_schema::Document;

use crate::approvals::{ApprovalInstance, ApprovalTemplate};
use crate::calendar::CalendarEvent;
use crate::drive::{DriveFile, DriveFolder};
use crate::infra::InfraManager;
use crate::integrations::{
    LlmProviderConfig, OidcProviderConfig, OrgDefaultsConfig, RegistrationPolicyConfig,
};
use crate::mail::MailMessage;
use crate::messenger::{BlobMetadata, Channel, ChannelMessage};
use crate::org::{Department, InviteToken, UserAccount};
use crate::tasks::TaskItem;
use crate::webhooks::{IncomingWebhook, OutgoingWebhook, WebhookDeliveryRecord};
use crate::workspace::{DocComment, DocRevisionRecord, DocSpace};

/// Current serialization format version for [`PersistedWorkspaceSnapshot`].
pub const SNAPSHOT_SCHEMA_VERSION: u32 = 2;

/// Canonical workspace snapshot schema version alias (equal to [`SNAPSHOT_SCHEMA_VERSION`]).
pub const WORKSPACE_SCHEMA_VERSION: u32 = SNAPSHOT_SCHEMA_VERSION;

fn default_schema_version() -> u32 {
    1 // Before v2, snapshots could omit the version and operations entirely.
}

fn default_org_name() -> String {
    "Workdeck Workspace".to_string()
}

/// Complete JSON-serializable snapshot of a Workdeck office workspace.
///
/// Deliberately contains zero database/storage handles so `workdeck-core` stays decoupled
/// from `workdeck-storage` while supporting atomic snapshot persistence.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PersistedWorkspaceSnapshot {
    /// Snapshot schema format version (currently [`SNAPSHOT_SCHEMA_VERSION`]).
    #[serde(default = "default_schema_version")]
    pub schema_version: u32,
    /// Legacy exports carry no evidence of stock or journal history.
    #[serde(default)]
    pub operations: crate::ops::OperationsSnapshot,
    /// Private project data is excluded from shared task and document indexes.
    #[serde(default)]
    pub personal: crate::personal::PersonalState,
    /// Human-readable organization display name.
    #[serde(default = "default_org_name")]
    pub organization_name: String,
    /// Whether initial organization setup / onboarding has completed.
    #[serde(default)]
    pub initialized: bool,
    /// Organizational departments.
    #[serde(default)]
    pub departments: Vec<Department>,
    /// Organization user accounts (including server-side password hashes and TOTP/OIDC fields).
    #[serde(default)]
    pub users: Vec<UserAccount>,
    /// Active and historical workspace invite tokens.
    #[serde(default)]
    pub invites: Vec<InviteToken>,
    /// Public, private, and direct-message channels.
    #[serde(default)]
    pub channels: Vec<Channel>,
    /// Chronological channel and thread messages.
    #[serde(default)]
    pub messages: Vec<ChannelMessage>,
    /// Collaborative document spaces / wikis.
    #[serde(default)]
    pub doc_spaces: Vec<DocSpace>,
    /// Dual-representation Workgraph documents.
    #[serde(default)]
    pub documents: Vec<Document>,
    /// Collaborative document comments.
    #[serde(default)]
    pub doc_comments: Vec<DocComment>,
    /// Document revision history snapshots keyed by document ID.
    #[serde(default)]
    pub doc_history: BTreeMap<String, Vec<DocRevisionRecord>>,
    /// Kanban tasks indexed into the Workgraph entity graph.
    #[serde(default)]
    pub tasks: Vec<TaskItem>,
    /// Available OA approval workflow templates.
    #[serde(default)]
    pub approval_templates: Vec<ApprovalTemplate>,
    /// Submitted OA approval workflow instances.
    #[serde(default)]
    pub approvals: Vec<ApprovalInstance>,
    /// Scheduled calendar events and conference room bookings.
    #[serde(default)]
    pub calendar_events: Vec<CalendarEvent>,
    /// Metadata for uploaded content-addressed attachment blobs.
    #[serde(default)]
    pub blobs_meta: Vec<BlobMetadata>,
    /// Registered incoming webhook bots (Feishu/DingTalk/Workdeck compatible).
    #[serde(default)]
    pub incoming_webhooks: Vec<IncomingWebhook>,
    /// Registered outgoing webhook subscriptions.
    #[serde(default)]
    pub outgoing_webhooks: Vec<OutgoingWebhook>,
    /// Bounded history of recent outgoing webhook deliveries (max 100).
    #[serde(default)]
    pub webhook_deliveries: Vec<WebhookDeliveryRecord>,
    /// Pluggable OpenAI-compatible LLM provider configuration.
    #[serde(default)]
    pub llm_config: LlmProviderConfig,
    /// Opaque reference resolved only during local startup, never on backup import.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub llm_binding: Option<uuid::Uuid>,
    /// Enterprise OpenID Connect (OIDC) SSO configuration.
    #[serde(default)]
    pub oidc_config: OidcProviderConfig,
    /// Enterprise mailbox messages across all workspace users and folders.
    #[serde(default)]
    pub mail_messages: Vec<MailMessage>,
    /// Shared Team Drive folders.
    #[serde(default)]
    pub drive_folders: Vec<DriveFolder>,
    /// Shared Team Drive files.
    #[serde(default)]
    pub drive_files: Vec<DriveFile>,
    /// Workspace self-registration policy configuration.
    #[serde(default)]
    pub registration_policy: RegistrationPolicyConfig,
    /// Organization/company-wide default settings (language, currency, landing view,
    /// personal model override policy, and shared company default AI model).
    #[serde(default)]
    pub org_defaults: OrgDefaultsConfig,
    /// Managed infrastructure servers, domains, and enterprise mail server configuration.
    #[serde(default)]
    pub infra: InfraManager,
}

impl Default for PersistedWorkspaceSnapshot {
    fn default() -> Self {
        Self {
            schema_version: SNAPSHOT_SCHEMA_VERSION,
            operations: Default::default(),
            personal: Default::default(),
            organization_name: default_org_name(),
            initialized: false,
            departments: Vec::new(),
            users: Vec::new(),
            invites: Vec::new(),
            channels: Vec::new(),
            messages: Vec::new(),
            doc_spaces: Vec::new(),
            documents: Vec::new(),
            doc_comments: Vec::new(),
            doc_history: BTreeMap::new(),
            tasks: Vec::new(),
            approval_templates: Vec::new(),
            approvals: Vec::new(),
            calendar_events: Vec::new(),
            blobs_meta: Vec::new(),
            incoming_webhooks: Vec::new(),
            outgoing_webhooks: Vec::new(),
            webhook_deliveries: Vec::new(),
            llm_config: LlmProviderConfig::default(),
            llm_binding: None,
            oidc_config: OidcProviderConfig::default(),
            mail_messages: Vec::new(),
            drive_folders: Vec::new(),
            drive_files: Vec::new(),
            registration_policy: RegistrationPolicyConfig::default(),
            org_defaults: OrgDefaultsConfig::default(),
            infra: InfraManager::default(),
        }
    }
}

impl PersistedWorkspaceSnapshot {
    /// Returns a cloned snapshot with plaintext external integration and provider secrets
    /// redacted (`omlx.api_key`, `org_defaults.default_model.api_key`, `llm_config.api_key`,
    /// `oidc_config.client_secret`, webhook signing secrets, and infrastructure tokens/passwords)
    /// for safe download via verified backup export endpoints.
    pub fn redacted_for_backup(&self) -> Self {
        let mut copy = self.clone();
        copy.personal.redact_secrets();
        copy.org_defaults.default_model.api_key = None;
        copy.llm_config.api_key = None;
        copy.llm_binding = None;
        copy.oidc_config.client_secret = None;
        copy.infra.redact_secrets();
        for hook in &mut copy.incoming_webhooks {
            hook.secret_hmac_opt = None;
        }
        for hook in &mut copy.outgoing_webhooks {
            hook.signing_secret.clear();
        }
        copy
    }
}

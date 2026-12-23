//! Multi-stage DingTalk-style OA Approval Center domain types, built-in templates,
//! and Workgraph [`InteractiveCard`] generation.

use std::collections::BTreeMap;

use chrono::{DateTime, Duration, Utc};
use cordon_core::canonical_json_digest;
use serde::{Deserialize, Serialize};
use serde_json::json;
use workgraph_schema::{
    ActionStyle, CardAction, CardPayload, EntityKind, EntityRef, InteractiveCard,
};

use crate::error::WorkdeckError;
use crate::messenger::AttachmentRef;
use crate::org::UserRole;

/// Default office channel receiving OA approval interactive cards and status updates.
pub const DEFAULT_APPROVALS_CHANNEL: &str = "#approvals";

/// Category of an enterprise OA approval workflow.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ApprovalCategory {
    /// Employee leave / PTO request.
    Leave,
    /// Expense reimbursement request.
    Expense,
    /// Hardware, software, or vendor procurement request.
    Procurement,
    /// System, repository, or conference panel access request.
    Access,
    /// General ad-hoc administrative approval.
    General,
}

impl ApprovalCategory {
    /// Returns the canonical lowercase snake_case category identifier.
    pub const fn as_str(&self) -> &'static str {
        match self {
            Self::Leave => "leave",
            Self::Expense => "expense",
            Self::Procurement => "procurement",
            Self::Access => "access",
            Self::General => "general",
        }
    }
}

/// Decision state of a single stage within an [`ApprovalInstance`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ApprovalStageStatus {
    /// Stage has not yet been decided.
    Pending,
    /// Stage was approved by an authorized approver.
    Approved,
    /// Stage was rejected, halting the workflow.
    Rejected,
    /// Stage was skipped because an earlier stage rejected or cancelled the workflow.
    Skipped,
}

/// Overall lifecycle status of an [`ApprovalInstance`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ApprovalOverallStatus {
    /// Workflow is active and awaiting one or more stage decisions.
    Pending,
    /// Every stage was approved.
    Approved,
    /// At least one stage was rejected.
    Rejected,
    /// Workflow was withdrawn by the requester or an administrator.
    Cancelled,
}

/// Reusable OA approval form template defining expected fields and default approver roles.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ApprovalTemplate {
    /// Stable template identifier (e.g., `"tpl-leave"`).
    pub id: String,
    /// Human-readable bilingual template name.
    pub name: String,
    /// Workflow category.
    pub category: ApprovalCategory,
    /// Guidance shown to requesters filling out this template.
    pub description: String,
    /// Default ordered chain of approver RBAC roles.
    pub default_approver_roles: Vec<UserRole>,
    /// Ordered form field keys collected by this template.
    pub fields: Vec<String>,
}

/// Single approval stage inside a multi-stage [`ApprovalInstance`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ApprovalStage {
    /// Zero-based index of this stage in the workflow.
    pub stage_index: usize,
    /// Human-readable stage title (e.g., `"IT Operations Review"`).
    pub label: String,
    /// Designated approver user ID or email for this stage.
    pub approver_id: String,
    /// Current decision state for this stage.
    pub status: ApprovalStageStatus,
    /// Optional approver note or rejection rationale.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub comment: Option<String>,
    /// UTC timestamp when this stage was decided.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub decided_at: Option<DateTime<Utc>>,
}

/// Concrete multi-stage OA approval workflow instance.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ApprovalInstance {
    /// Canonical lowercase approval ID addressable as `workgraph://approval/<id>`.
    pub id: String,
    /// Source [`ApprovalTemplate::id`].
    pub template_id: String,
    /// Workflow category.
    pub category: ApprovalCategory,
    /// Concise single-line approval title.
    pub title: String,
    /// Requester user identifier or email.
    pub requester_id: String,
    /// Structured form field values submitted by the requester.
    #[serde(default)]
    pub fields: BTreeMap<String, String>,
    /// Supporting file attachments.
    #[serde(default)]
    pub attachments: Vec<AttachmentRef>,
    /// Ordered multi-stage approval chain (`len() >= 1`).
    pub stages: Vec<ApprovalStage>,
    /// Zero-based index of the currently active pending stage.
    pub current_stage: usize,
    /// Aggregate workflow status.
    pub status: ApprovalOverallStatus,
    /// UTC submission timestamp.
    pub created_at: DateTime<Utc>,
    /// UTC last-updated timestamp.
    pub updated_at: DateTime<Utc>,
}

/// Stage specification supplied when submitting a new OA approval.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ApprovalStageInput {
    /// Stage display label (e.g., `"Department Lead Review"`).
    pub label: String,
    /// Designated approver user ID or email.
    pub approver_id: String,
}

/// Submission payload for creating a new multi-stage [`ApprovalInstance`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SubmitApprovalInput {
    /// Template ID (`"tpl-leave"`, `"tpl-expense"`, `"tpl-procurement"`, `"tpl-access"`, or custom).
    pub template_id: String,
    /// Approval workflow category.
    pub category: ApprovalCategory,
    /// Single-line title summarizing the request.
    pub title: String,
    /// Requester user ID or email.
    pub requester_id: String,
    /// Structured form field values.
    #[serde(default)]
    pub fields: BTreeMap<String, String>,
    /// Supporting file attachments.
    #[serde(default)]
    pub attachments: Vec<AttachmentRef>,
    /// Ordered approval stages (must contain at least 1 stage).
    pub stages: Vec<ApprovalStageInput>,
}

/// Returns the 4 built-in bilingual OA approval templates:
/// Leave (`请假`), Expense (`报销`), Procurement (`采购`), and System Access (`权限申请`).
pub fn default_approval_templates() -> Vec<ApprovalTemplate> {
    vec![
        ApprovalTemplate {
            id: "tpl-leave".into(),
            name: "Leave Request / 请假申请".into(),
            category: ApprovalCategory::Leave,
            description: "Annual, sick, or personal leave request with team lead approval.".into(),
            default_approver_roles: vec![UserRole::Operator, UserRole::Admin],
            fields: vec![
                "leave_type".into(),
                "start_date".into(),
                "end_date".into(),
                "days".into(),
                "reason".into(),
            ],
        },
        ApprovalTemplate {
            id: "tpl-expense".into(),
            name: "Expense Reimbursement / 报销申请".into(),
            category: ApprovalCategory::Expense,
            description: "Travel, equipment, or operational expense reimbursement claim.".into(),
            default_approver_roles: vec![UserRole::Admin],
            fields: vec![
                "expense_type".into(),
                "amount".into(),
                "currency".into(),
                "date".into(),
                "notes".into(),
            ],
        },
        ApprovalTemplate {
            id: "tpl-procurement".into(),
            name: "Procurement Request / 采购申请".into(),
            category: ApprovalCategory::Procurement,
            description: "Conference room hardware, SaaS license, or supply purchase request."
                .into(),
            default_approver_roles: vec![UserRole::Operator, UserRole::Admin],
            fields: vec![
                "item_name".into(),
                "quantity".into(),
                "estimated_cost".into(),
                "vendor".into(),
                "justification".into(),
            ],
        },
        ApprovalTemplate {
            id: "tpl-access".into(),
            name: "System Access Request / 权限申请".into(),
            category: ApprovalCategory::Access,
            description: "Scoped workspace, repository, or conference panel admin access grant."
                .into(),
            default_approver_roles: vec![UserRole::Operator, UserRole::Admin],
            fields: vec![
                "resource".into(),
                "requested_role".into(),
                "duration".into(),
                "justification".into(),
            ],
        },
    ]
}

/// Builds a validated `workgraph_schema::InteractiveCard` (`CardPayload::ApprovalRequest`)
/// for an OA [`ApprovalInstance`] posted into `#approvals`.
pub fn build_oa_approval_card(
    instance: &ApprovalInstance,
) -> Result<InteractiveCard, WorkdeckError> {
    let approval_ref = EntityRef::new(EntityKind::Approval, &instance.id)?;
    let card_id = format!("oa-{}", instance.id);
    let clean_title = instance.title.replace(['\n', '\r'], " ");
    let active_approver = instance
        .stages
        .get(instance.current_stage)
        .map(|s| s.approver_id.clone())
        .unwrap_or_else(|| instance.requester_id.clone());

    let digest_payload = json!({
        "approval_id": instance.id,
        "template_id": instance.template_id,
        "category": instance.category,
        "title": clean_title,
        "requester_id": instance.requester_id,
        "fields": instance.fields,
    });
    let params_digest = canonical_json_digest(&digest_payload)?;

    let stage_summary = instance
        .stages
        .get(instance.current_stage)
        .map(|s| {
            format!(
                "Stage {}/{}: {} (approver: {})",
                s.stage_index + 1,
                instance.stages.len(),
                s.label,
                s.approver_id
            )
        })
        .unwrap_or_else(|| format!("{} stage(s)", instance.stages.len()));

    let created_at = instance.created_at;
    let expires_at = created_at + Duration::days(7);

    let card = InteractiveCard {
        card_id,
        title: format!("OA Approval: {clean_title}"),
        summary: format!(
            "Submitted by {} ({:?}) — {}",
            instance.requester_id, instance.category, stage_summary
        ),
        created_at,
        payload: CardPayload::ApprovalRequest {
            approval_ref,
            action: format!("office.approval.{}", instance.category.as_str()),
            risk_tier: "l2_human_consent".into(),
            params_digest,
            principal_id: active_approver,
            expires_at,
        },
        actions: vec![
            CardAction {
                id: "approve".into(),
                label: "Approve Stage".into(),
                style: ActionStyle::Primary,
                action_name: "workdeck.oa_approval.approve".into(),
                requires_confirmation: true,
            },
            CardAction {
                id: "reject".into(),
                label: "Reject".into(),
                style: ActionStyle::Danger,
                action_name: "workdeck.oa_approval.reject".into(),
                requires_confirmation: false,
            },
        ],
    };
    card.validate()?;
    Ok(card)
}

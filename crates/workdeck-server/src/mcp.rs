//! External Model Context Protocol (MCP) JSON-RPC 2.0 gateway backed by [`cordon_mcp::McpServer`]
//! and [`cordon_core::ActionRegistry`].
//!
//! Shares the exact [`cordon_core::AuditLog`] and [`workdeck_core::PanelRuntime`] owned by
//! [`workdeck_core::WorkdeckState`], enforcing `L0–L3` capability risk tiers, strict
//! `principal ∩ agent` On-Behalf-Of scope intersection, and zero-disclosure `tools/list`
//! filtering (hiding `L3Forbidden` tools and unauthorized scopes).

use std::sync::Arc;

use async_trait::async_trait;
use chrono::{DateTime, Duration, Utc};
use cordon_core::{
    ActionDescriptor, ActionHandler, ActionRegistry, ConsentAuthority, ExecutionContext, RiskTier,
};
use cordon_mcp::McpServer;
use serde_json::{json, Value};
use uuid::Uuid;
use workdeck_core::{
    register_default_actions, CreateCalendarEventInput, CreateTaskInput, PostMessageInput,
    TaskPriority, TaskStatus, WorkdeckError, WorkdeckState,
};
use workgraph_schema::{EntityKind, EntityRef};

/// Builds a [`cordon_mcp::McpServer`] wired to the Workdeck panel fleet, office workspace
/// capabilities, and shared SHA-256 hash-chained [`cordon_core::AuditLog`].
pub fn build_mcp_server(core: Arc<WorkdeckState>) -> Result<McpServer, WorkdeckError> {
    let consent_authority = Arc::new(ConsentAuthority::generate());
    let mut registry = ActionRegistry::new(consent_authority, Arc::clone(core.audit_log()));

    // Register all 10 Android conference panel actions (L0..L3, including L3Forbidden factory reset).
    register_default_actions(&mut registry, Arc::clone(core.panel_runtime()))?;

    // Register all 7 infrastructure, domain DNS, and mail server actions (L0..L3, including L3Forbidden delete_zone).
    core.register_infra_actions_into(&mut registry)?;

    // Register all 5 office collaboration actions (L0/L1) backed directly by WorkdeckState.
    let office_handlers: Vec<Arc<dyn ActionHandler>> = vec![
        Arc::new(McpOfficeWorkspaceSummary {
            core: Arc::clone(&core),
        }),
        Arc::new(McpOfficeTaskCreate {
            core: Arc::clone(&core),
        }),
        Arc::new(McpOfficeDocCreate {
            core: Arc::clone(&core),
        }),
        Arc::new(McpOfficeMeetingSchedule {
            core: Arc::clone(&core),
        }),
        Arc::new(McpOfficeChannelPost { core }),
    ];

    for handler in office_handlers {
        registry.register(handler)?;
    }

    Ok(McpServer::new(
        "workdeck-mcp",
        env!("CARGO_PKG_VERSION"),
        Arc::new(registry),
    ))
}

struct McpOfficeWorkspaceSummary {
    core: Arc<WorkdeckState>,
}

#[async_trait]
impl ActionHandler for McpOfficeWorkspaceSummary {
    fn descriptor(&self) -> ActionDescriptor {
        ActionDescriptor {
            name: "office.workspace.summary".into(),
            description:
                "Inspect read-only office workspace counts (users, channels, docs, tasks, approvals, meetings, panels)".into(),
            risk_tier: RiskTier::L0ReadOnly,
            required_scopes: vec!["office:read".into()],
            input_schema: json!({
                "type": "object",
                "properties": {}
            }),
        }
    }

    async fn execute(&self, _ctx: &ExecutionContext, _params: Value) -> Result<Value, String> {
        let s = self.core.summary().map_err(|e| e.to_string())?;
        Ok(json!({
            "organization_name": s.organization_name,
            "initialized": s.initialized,
            "department_count": s.department_count,
            "user_count": s.user_count,
            "channel_count": s.channel_count,
            "message_count": s.message_count,
            "document_count": s.document_count,
            "card_count": s.card_count,
            "task_count": s.task_count,
            "pending_approval_count": s.pending_approval_count,
            "calendar_event_count": s.calendar_event_count,
            "panel_count": s.panel_count,
            "online_panel_count": s.online_panel_count,
        }))
    }
}

struct McpOfficeTaskCreate {
    core: Arc<WorkdeckState>,
}

#[async_trait]
impl ActionHandler for McpOfficeTaskCreate {
    fn descriptor(&self) -> ActionDescriptor {
        ActionDescriptor {
            name: "office.task.create".into(),
            description: "Create a reversible Kanban task in the Workdeck task board".into(),
            risk_tier: RiskTier::L1ReversibleDraft,
            required_scopes: vec!["office:write".into()],
            input_schema: json!({
                "type": "object",
                "required": ["title"],
                "properties": {
                    "title": { "type": "string" },
                    "description": { "type": "string" },
                    "status": { "type": "string" },
                    "priority": { "type": "string" },
                    "assignee_id": { "type": "string" },
                    "due_date": { "type": "string" },
                    "labels": { "type": "array", "items": { "type": "string" } },
                    "linked_entities": { "type": "array", "items": { "type": "string" } }
                }
            }),
        }
    }

    async fn execute(&self, ctx: &ExecutionContext, params: Value) -> Result<Value, String> {
        let title = required_non_empty_string(&params, "title")?;
        let description = params
            .get("description")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_string();
        let status = match params.get("status").and_then(Value::as_str) {
            Some("in_progress") => TaskStatus::InProgress,
            Some("in_review") => TaskStatus::InReview,
            Some("done") => TaskStatus::Done,
            _ => TaskStatus::Backlog,
        };
        let priority = match params.get("priority").and_then(Value::as_str) {
            Some("low") => TaskPriority::Low,
            Some("high") => TaskPriority::High,
            Some("urgent") => TaskPriority::Urgent,
            _ => TaskPriority::Medium,
        };
        let assignee_id = optional_non_empty_string(&params, "assignee_id");
        let due_date = optional_non_empty_string(&params, "due_date");
        let labels: Vec<String> = params
            .get("labels")
            .and_then(Value::as_array)
            .map(|arr| {
                arr.iter()
                    .filter_map(Value::as_str)
                    .map(str::to_string)
                    .collect()
            })
            .unwrap_or_default();
        let mut linked_entities = Vec::new();
        if let Some(arr) = params.get("linked_entities").and_then(Value::as_array) {
            for item in arr {
                if let Some(uri) = item.as_str() {
                    let parsed = EntityRef::parse_uri(uri)
                        .map_err(|e| format!("invalid linked entity URI '{uri}': {e}"))?;
                    linked_entities.push(parsed);
                }
            }
        }

        let creator_id = self
            .core
            .get_user(&ctx.principal.id)
            .map_err(|e| e.to_string())?
            .map(|u| u.id)
            .unwrap_or_else(|| ctx.principal.id.clone());

        let task = self
            .core
            .create_task(CreateTaskInput {
                title,
                description,
                status,
                priority,
                assignee_id,
                creator_id,
                due_date,
                labels,
                linked_entities,
            })
            .map_err(|e| e.to_string())?;
        serde_json::to_value(&task).map_err(|e| e.to_string())
    }
}

struct McpOfficeDocCreate {
    core: Arc<WorkdeckState>,
}

#[async_trait]
impl ActionHandler for McpOfficeDocCreate {
    fn descriptor(&self) -> ActionDescriptor {
        ActionDescriptor {
            name: "office.doc.create".into(),
            description: "Create a collaborative dual-representation Workgraph document".into(),
            risk_tier: RiskTier::L1ReversibleDraft,
            required_scopes: vec!["office:write".into()],
            input_schema: json!({
                "type": "object",
                "required": ["title"],
                "properties": {
                    "id": { "type": "string" },
                    "title": { "type": "string" },
                    "body": { "type": "string" },
                    "markdown": { "type": "string" },
                    "summary": { "type": "string" }
                }
            }),
        }
    }

    async fn execute(&self, ctx: &ExecutionContext, params: Value) -> Result<Value, String> {
        let raw_title = required_non_empty_string(&params, "title")?;
        let clean_title = raw_title.replace(['\n', '\r'], " ");
        let doc_id = match optional_non_empty_string(&params, "id") {
            Some(explicit) => {
                let _ = EntityRef::new(EntityKind::Document, &explicit)
                    .map_err(|e| format!("invalid document id '{explicit}': {e}"))?;
                explicit
            }
            None => slugify_doc_id(&clean_title),
        };

        let markdown = if let Some(md) = optional_non_empty_string(&params, "markdown") {
            if md.starts_with("# ") {
                md
            } else {
                format!("# {clean_title}\n\n{md}")
            }
        } else if let Some(body) = optional_non_empty_string(&params, "body") {
            format!("# {clean_title}\n\n{body}")
        } else {
            format!("# {clean_title}\n\nDraft document created via Workdeck MCP gateway.")
        };

        let summary = optional_non_empty_string(&params, "summary")
            .unwrap_or_else(|| "Created via office.doc.create (MCP)".into());

        let doc = self
            .core
            .import_markdown_with_author(&doc_id, &markdown, &ctx.principal.id, &summary)
            .map_err(|e| e.to_string())?;
        serde_json::to_value(&doc).map_err(|e| e.to_string())
    }
}

struct McpOfficeMeetingSchedule {
    core: Arc<WorkdeckState>,
}

#[async_trait]
impl ActionHandler for McpOfficeMeetingSchedule {
    fn descriptor(&self) -> ActionDescriptor {
        ActionDescriptor {
            name: "office.meeting.schedule".into(),
            description:
                "Schedule a calendar meeting with optional conflict-checked conference room booking"
                    .into(),
            risk_tier: RiskTier::L1ReversibleDraft,
            required_scopes: vec!["office:write".into()],
            input_schema: json!({
                "type": "object",
                "required": ["title"],
                "properties": {
                    "title": { "type": "string" },
                    "description": { "type": "string" },
                    "start_at": { "type": "string" },
                    "end_at": { "type": "string" },
                    "duration_minutes": { "type": "integer" },
                    "attendees": { "type": "array", "items": { "type": "string" } },
                    "room_panel_id": { "type": "string" }
                }
            }),
        }
    }

    async fn execute(&self, ctx: &ExecutionContext, params: Value) -> Result<Value, String> {
        let title = required_non_empty_string(&params, "title")?;
        let description = params
            .get("description")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_string();
        let duration_mins = params
            .get("duration_minutes")
            .and_then(Value::as_i64)
            .filter(|&m| (5..=480).contains(&m))
            .unwrap_or(30);

        let start_at = match params.get("start_at").and_then(Value::as_str) {
            Some(raw) => DateTime::parse_from_rfc3339(raw)
                .map(|dt| dt.with_timezone(&Utc))
                .map_err(|e| format!("invalid start_at RFC3339 timestamp: {e}"))?,
            None => Utc::now() + Duration::minutes(15),
        };
        let end_at = match params.get("end_at").and_then(Value::as_str) {
            Some(raw) => DateTime::parse_from_rfc3339(raw)
                .map(|dt| dt.with_timezone(&Utc))
                .map_err(|e| format!("invalid end_at RFC3339 timestamp: {e}"))?,
            None => start_at + Duration::minutes(duration_mins),
        };
        let attendee_ids: Vec<String> = params
            .get("attendees")
            .and_then(Value::as_array)
            .map(|arr| {
                arr.iter()
                    .filter_map(Value::as_str)
                    .map(str::to_string)
                    .collect()
            })
            .unwrap_or_default();
        let room_panel_id = optional_non_empty_string(&params, "room_panel_id");

        let organizer_id = self
            .core
            .get_user(&ctx.principal.id)
            .map_err(|e| e.to_string())?
            .map(|u| u.id)
            .unwrap_or_else(|| ctx.principal.id.clone());

        let event = self
            .core
            .create_calendar_event(CreateCalendarEventInput {
                title,
                description,
                organizer_id,
                attendee_ids,
                start_at,
                end_at,
                room_panel_id,
                meeting_room_code: None,
            })
            .map_err(|e| e.to_string())?;
        serde_json::to_value(&event).map_err(|e| e.to_string())
    }
}

struct McpOfficeChannelPost {
    core: Arc<WorkdeckState>,
}

#[async_trait]
impl ActionHandler for McpOfficeChannelPost {
    fn descriptor(&self) -> ActionDescriptor {
        ActionDescriptor {
            name: "office.channel.post".into(),
            description: "Post a message or threaded reply to a workspace messenger channel".into(),
            risk_tier: RiskTier::L1ReversibleDraft,
            required_scopes: vec!["office:write".into()],
            input_schema: json!({
                "type": "object",
                "required": ["channel", "body"],
                "properties": {
                    "channel": { "type": "string" },
                    "body": { "type": "string" },
                    "thread_root_id": { "type": "string" }
                }
            }),
        }
    }

    async fn execute(&self, ctx: &ExecutionContext, params: Value) -> Result<Value, String> {
        let channel = required_non_empty_string(&params, "channel")?;
        let body = required_non_empty_string(&params, "body")?;
        let thread_root_id = optional_non_empty_string(&params, "thread_root_id");

        let author_id = self
            .core
            .get_user(&ctx.principal.id)
            .map_err(|e| e.to_string())?
            .map(|u| u.id);

        let msg = self
            .core
            .post_message_full(PostMessageInput {
                channel,
                author: ctx.principal.id.clone(),
                author_id,
                body,
                thread_root_id,
                attachments: Vec::new(),
                card: None,
            })
            .map_err(|e| e.to_string())?;
        serde_json::to_value(&msg).map_err(|e| e.to_string())
    }
}

fn required_non_empty_string(params: &Value, field: &str) -> Result<String, String> {
    optional_non_empty_string(params, field)
        .ok_or_else(|| format!("missing required non-empty string parameter '{field}'"))
}

fn optional_non_empty_string(params: &Value, field: &str) -> Option<String> {
    params
        .get(field)
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
}

fn slugify_doc_id(title: &str) -> String {
    let mut slug = String::new();
    let mut prev_dash = false;
    for ch in title.chars() {
        if ch.is_ascii_alphanumeric() {
            slug.push(ch.to_ascii_lowercase());
            prev_dash = false;
        } else if !prev_dash && !slug.is_empty() {
            slug.push('-');
            prev_dash = true;
        }
        if slug.len() >= 32 {
            break;
        }
    }
    let clean = slug.trim_matches('-');
    let suffix = &Uuid::new_v4().simple().to_string()[..8];
    if clean.is_empty() {
        format!("doc-{suffix}")
    } else {
        format!("doc-{clean}-{suffix}")
    }
}

//! OpenAPI 3.1.0 discovery document for the Workdeck 1.0.0 GA HTTP control plane.

use serde_json::{json, Map, Value};
use workdeck_core::{WIRE_PROTOCOL_VERSION, WORKSPACE_SCHEMA_VERSION};

/// Builds the Workdeck OpenAPI 3.1.0 specification JSON served at `GET /api/openapi.json`.
pub(super) fn openapi_document() -> Value {
    let mut paths = Map::new();
    add_health_and_discovery_paths(&mut paths);
    add_auth_paths(&mut paths);
    add_workspace_and_messenger_paths(&mut paths);
    add_mail_paths(&mut paths);
    add_drive_and_files_paths(&mut paths);
    add_docs_and_graph_paths(&mut paths);
    add_tasks_approvals_calendar_paths(&mut paths);
    add_panels_and_infra_paths(&mut paths);
    add_personal_v4_paths(&mut paths);
    add_admin_audit_and_copilot_paths(&mut paths);

    json!({
        "openapi": "3.1.0",
        "info": {
            "title": "Workdeck Control Plane API",
            "version": env!("CARGO_PKG_VERSION"),
            "summary": "Workdeck 1.0.0 GA Agent-Native Office Workspace, Personal V4 Detached Authority, Wireless Casting, and Conference Panel API.",
            "description": format!(
                "Open-source MIT OR Apache-2.0 HTTP REST + WebSocket control plane (workspace schema v{}, panel wire protocol v{}).",
                WORKSPACE_SCHEMA_VERSION,
                WIRE_PROTOCOL_VERSION
            ),
            "license": {
                "name": "MIT OR Apache-2.0"
            }
        },
        "servers": [
            {
                "url": "/",
                "description": "Current Workdeck server origin"
            }
        ],
        "tags": [
            { "name": "Health & Discovery", "description": "Service health, version diagnostics, OpenAPI schema, and Prometheus metrics." },
            { "name": "Authentication", "description": "Session cookies, first-run setup, TOTP 2FA, password lifecycle, and OIDC PKCE S256 SSO." },
            { "name": "Workspace & Messenger", "description": "Workspace summary, global search, channels, DMs, threads, reactions, and read receipts." },
            { "name": "Enterprise Mail", "description": "Webmail folders, outbound SMTP relay, drafts, and authenticated inbound mail delivery." },
            { "name": "Drive & Files", "description": "Shared team drive folders and content-addressed blob storage with HTTP Range support." },
            { "name": "Docs & Graph", "description": "Collaborative spaces, revision-checked document patches, comments, history, and backlinks." },
            { "name": "Tasks", "description": "Workspace Kanban tasks." },
            { "name": "OA Approvals", "description": "Multi-stage approval templates, submissions, and decisions." },
            { "name": "Calendar", "description": "Events, smart room conflict checks, RSVP updates, and RFC 5545 ICS export." },
            { "name": "Panels & Casting", "description": "Conference panel fleet management, Cordon L0-L3 consent, Waybook SOPs, and Weir OTA verification." },
            { "name": "Infrastructure & Ops", "description": "Domain DNS/DKIM management, managed servers, Tallier ledger, BOM/MRP, and LAN Drop." },
            { "name": "Personal V4", "description": "Principal-local desk, inbox, governed rounds, G0-G5 goal chains, detached authority verification, local oMLX Personal Assistant, proactive reminders, daily briefings, and OPC CRM/cashflow." },
            { "name": "Admin & Audit", "description": "Cryptographic Cordon & detached authority audit verification/export, backup/restore, and admin configuration." },
            { "name": "Copilot & MCP", "description": "AI Copilot gateway and Model Context Protocol (MCP) JSON-RPC 2.0 endpoint." }
        ],
        "components": openapi_components(),
        "paths": Value::Object(paths)
    })
}

fn openapi_components() -> Value {
    let mut schemas = Map::new();
    add_core_and_audit_schemas(&mut schemas);
    add_personal_and_agent_schemas(&mut schemas);
    add_office_and_pilot_schemas(&mut schemas);

    json!({
        "securitySchemes": {
            "sessionCookie": {
                "type": "apiKey",
                "in": "cookie",
                "name": "workdeck_session",
                "description": "HMAC-SHA256 signed HttpOnly session cookie issued by /api/auth/*."
            },
            "inboundMailToken": {
                "type": "apiKey",
                "in": "header",
                "name": "X-Workdeck-Inbound-Token",
                "description": "Shared secret token matching WORKDECK_INBOUND_MAIL_TOKEN compared in constant time."
            }
        },
        "schemas": Value::Object(schemas)
    })
}

fn add_core_and_audit_schemas(schemas: &mut Map<String, Value>) {
    schemas.insert(
        "ApiError".into(),
        json!({
            "type": "object",
            "required": ["code", "error"],
            "properties": {
                "code": { "type": "string" },
                "error": { "type": "string" }
            }
        }),
    );
    schemas.insert(
        "InboundMailInput".into(),
        json!({
            "type": "object",
            "required": ["from_address", "to_addresses", "subject", "body"],
            "properties": {
                "from_address": { "type": "string", "format": "email" },
                "to_addresses": { "type": "array", "items": { "type": "string", "format": "email" } },
                "cc_addresses": { "type": "array", "items": { "type": "string", "format": "email" } },
                "subject": { "type": "string" },
                "body": { "type": "string" },
                "message_id": { "type": ["string", "null"] },
                "in_reply_to": { "type": ["string", "null"] },
                "attachments": { "type": "array", "items": { "type": "object" } }
            }
        }),
    );
    schemas.insert(
        "AuditVerifyResponse".into(),
        json!({
            "type": "object",
            "required": ["server_version", "verified_at", "cordon_audit", "authority_anchor"],
            "properties": {
                "server_version": { "type": "string" },
                "verified_at": { "type": "string", "format": "date-time" },
                "cordon_audit": {
                    "type": "object",
                    "required": ["valid", "total_entries"],
                    "properties": {
                        "valid": { "type": "boolean" },
                        "total_entries": { "type": "integer", "minimum": 0 },
                        "head_hash": { "type": ["string", "null"] },
                        "broken_at_index": { "type": ["integer", "null"] },
                        "error": { "type": ["string", "null"] }
                    }
                },
                "authority_anchor": {
                    "type": "object",
                    "required": ["configured", "all_valid", "scope_count", "total_records", "scopes"],
                    "properties": {
                        "configured": { "type": "boolean" },
                        "all_valid": { "type": "boolean" },
                        "key_id": { "type": "string" },
                        "public_key_hex": { "type": "string" },
                        "scope_count": { "type": "integer", "minimum": 0 },
                        "total_records": { "type": "integer", "minimum": 0 },
                        "scopes": { "type": "array", "items": { "type": "object" } }
                    }
                }
            }
        }),
    );
}

fn add_personal_and_agent_schemas(schemas: &mut Map<String, Value>) {
    schemas.insert(
        "PersonalMutation".into(),
        json!({
            "type": "object",
            "required": ["request_id", "expected_revision", "command"],
            "properties": {
                "request_id": { "type": "string", "format": "uuid" },
                "expected_revision": { "type": "integer", "minimum": 0 },
                "command": { "type": "object" }
            }
        }),
    );
    schemas.insert(
        "SourceImpactSelection".into(),
        json!({
            "type": "object",
            "required": ["mode"],
            "properties": {
                "mode": { "type": "string", "enum": ["actual", "fixture"] },
                "note_id": { "type": "string", "format": "uuid" }
            }
        }),
    );
    schemas.insert(
        "GoalReviewSelection".into(),
        json!({
            "type": "object",
            "properties": {
                "id": { "type": ["string", "null"], "format": "uuid" },
                "version": { "type": ["integer", "null"], "minimum": 1 }
            }
        }),
    );
    schemas.insert(
        "OmlxConfig".into(),
        json!({
            "type": "object",
            "properties": {
                "provider_mode": { "type": "string", "enum": ["local_omlx", "open_ai_compatible", "company_default"], "description": "Provider mode (also accepts alias 'openai_compatible')." },
                "enabled": { "type": "boolean" },
                "provider_name": { "type": "string" },
                "base_url": { "type": "string", "description": "Loopback http:// for local_omlx, or SSRF-protected https:// (or loopback http://) for open_ai_compatible." },
                "model": { "type": "string" },
                "max_tokens": { "type": ["integer", "null"], "minimum": 128, "maximum": 131072, "description": "Optional token limit override (null follows provider default)." },
                "temperature_pct": { "type": ["integer", "null"], "minimum": 0, "maximum": 200, "description": "Optional temperature override in integer percent 0..=200 (null follows provider default)." },
                "settings_path": { "type": ["string", "null"] },
                "api_key": { "type": ["string", "null"], "writeOnly": true, "description": "Optional Bearer API key stored server-side and never returned." },
                "clear_api_key": { "type": "boolean", "description": "Set true to clear any stored server-side API key." }
            }
        }),
    );
    schemas.insert(
        "PersonalPreferences".into(),
        json!({
            "type": "object",
            "properties": {
                "onboarding_completed": { "type": "boolean" },
                "default_currency": { "type": "string", "description": "3-letter uppercase ISO currency code (e.g. CNY, USD)." },
                "default_language": { "type": "string", "enum": ["", "zh", "en"] },
                "landing_view": { "type": "string", "enum": ["today", "messenger", "mail", "docs", "tasks", "settings"] },
                "desktop_notifications": { "type": "boolean" },
                "briefing_hour_local": { "type": "integer", "minimum": 0, "maximum": 23 }
            }
        }),
    );
    schemas.insert(
        "PersonalSettingsUpdateRequest".into(),
        json!({
            "type": "object",
            "properties": {
                "preferences": { "$ref": "#/components/schemas/PersonalPreferences" },
                "model": { "$ref": "#/components/schemas/OmlxConfig" }
            }
        }),
    );
    schemas.insert(
        "OrgDefaultsUpdate".into(),
        json!({
            "type": "object",
            "properties": {
                "default_language": { "type": "string", "enum": ["zh", "en"] },
                "default_currency": { "type": "string" },
                "default_landing_view": { "type": "string", "enum": ["today", "messenger"] },
                "allow_personal_model_override": { "type": "boolean" },
                "default_model": { "$ref": "#/components/schemas/OmlxConfig" }
            }
        }),
    );
    schemas.insert(
        "AssistantRunRequest".into(),
        json!({
            "type": "object",
            "required": ["kind", "instruction"],
            "properties": {
                "kind": { "type": "string", "enum": ["daily_briefing", "draft_doc", "email_reply", "meeting_followup", "research_memo", "opc_deal_proposal", "custom"] },
                "instruction": { "type": "string" },
                "context_refs": { "type": "object" },
                "goal_key": { "$ref": "#/components/schemas/GoalReviewSelection" }
            }
        }),
    );
    schemas.insert(
        "AssistantActionDecisionRequest".into(),
        json!({
            "type": "object",
            "required": ["run_id", "action_id", "approve"],
            "properties": {
                "run_id": { "type": "string", "format": "uuid" },
                "action_id": { "type": "string", "format": "uuid" },
                "approve": { "type": "boolean" }
            }
        }),
    );
    schemas.insert(
        "CreateAgentThreadRequest".into(),
        json!({
            "type": "object",
            "properties": {
                "title": { "type": ["string", "null"] },
                "goal_key": { "$ref": "#/components/schemas/GoalReviewSelection" },
                "max_turns": { "type": ["integer", "null"], "minimum": 1, "maximum": 100 },
                "max_tool_calls": { "type": ["integer", "null"], "minimum": 1, "maximum": 120 }
            }
        }),
    );
    schemas.insert(
        "UpdateAgentThreadRequest".into(),
        json!({
            "type": "object",
            "properties": {
                "title": { "type": ["string", "null"], "description": "Updated thread title (1..=200 printable characters)." },
                "status": { "type": ["string", "null"], "enum": ["active", "completed", "halted", null], "description": "Updated thread lifecycle status." }
            }
        }),
    );
    schemas.insert(
        "AgentThreadTurnRequest".into(),
        json!({
            "type": "object",
            "required": ["message"],
            "properties": {
                "message": { "type": "string" },
                "max_tool_steps": { "type": ["integer", "null"], "minimum": 0, "maximum": 6 }
            }
        }),
    );
    schemas.insert(
        "ThreadActionDecisionRequest".into(),
        json!({
            "type": "object",
            "required": ["decision"],
            "properties": {
                "decision": { "type": "string", "enum": ["approve", "reject"] },
                "note": { "type": ["string", "null"] }
            }
        }),
    );
}

fn add_office_and_pilot_schemas(schemas: &mut Map<String, Value>) {
    schemas.insert(
        "RenameDriveFolderRequest".into(),
        json!({
            "type": "object",
            "additionalProperties": false,
            "required": ["name"],
            "properties": {
                "name": { "type": "string", "minLength": 1, "maxLength": 120, "description": "Updated printable folder name." }
            }
        }),
    );
    schemas.insert(
        "UnifiedNotificationItem".into(),
        json!({
            "type": "object",
            "additionalProperties": false,
            "required": [
                "id",
                "kind",
                "title",
                "subtitle",
                "target_view",
                "target_id",
                "severity",
                "created_at",
                "unread"
            ],
            "properties": {
                "id": { "type": "string" },
                "kind": {
                    "type": "string",
                    "enum": ["approval", "reminder", "agent_consent", "mail", "mention"]
                },
                "title": { "type": "string" },
                "subtitle": { "type": "string" },
                "target_view": { "type": "string" },
                "target_id": { "type": "string" },
                "severity": {
                    "type": "string",
                    "enum": ["info", "warn", "urgent"]
                },
                "created_at": { "type": "string", "format": "date-time" },
                "unread": { "type": "boolean" }
            }
        }),
    );
    schemas.insert(
        "NotificationFeed".into(),
        json!({
            "type": "object",
            "additionalProperties": false,
            "required": ["total_unread", "counts", "items"],
            "properties": {
                "total_unread": { "type": "integer", "minimum": 0 },
                "counts": {
                    "type": "object",
                    "additionalProperties": false,
                    "required": ["approvals", "reminders", "agent_consents", "unread_mail", "mentions"],
                    "properties": {
                        "approvals": { "type": "integer", "minimum": 0 },
                        "reminders": { "type": "integer", "minimum": 0 },
                        "agent_consents": { "type": "integer", "minimum": 0 },
                        "unread_mail": { "type": "integer", "minimum": 0 },
                        "mentions": { "type": "integer", "minimum": 0 }
                    }
                },
                "items": {
                    "type": "array",
                    "maxItems": 50,
                    "items": { "$ref": "#/components/schemas/UnifiedNotificationItem" }
                }
            }
        }),
    );
    schemas.insert(
        "PilotEvidencePack".into(),
        json!({
            "type": "object",
            "required": [
                "schema_version",
                "owner",
                "exported_at",
                "pack_digest",
                "track_b_signoff_count",
                "track_b_total_nodes",
                "blocking_gates",
                "goals",
                "rounds",
                "threads",
                "authority_anchor",
                "cost_honesty_notice",
                "ledger_honesty_notice",
                "human_signoff_status"
            ],
            "properties": {
                "schema_version": { "type": "integer", "const": 1 },
                "owner": { "type": "string" },
                "exported_at": { "type": "string", "format": "date-time" },
                "pack_digest": { "type": "string", "description": "Deterministic SHA-256 hex digest over evidence fields." },
                "track_b_signoff_count": { "type": "integer", "const": 0 },
                "track_b_total_nodes": { "type": "integer", "const": 217 },
                "blocking_gates": { "type": "array", "items": { "type": "string" } },
                "goals": { "type": "object" },
                "rounds": { "type": "object" },
                "threads": { "type": "object" },
                "authority_anchor": { "type": "object" },
                "cost_honesty_notice": { "type": "string" },
                "ledger_honesty_notice": { "type": "string" },
                "human_signoff_status": { "type": "string", "const": "unverified_engineering_evidence_pack_not_track_b_signoff" }
            }
        }),
    );
}

fn op(tag: &str, summary: &str, secured: bool, status: &str, desc: &str) -> Value {
    let mut obj = Map::new();
    obj.insert("tags".into(), json!([tag]));
    obj.insert("summary".into(), json!(summary));
    if secured {
        obj.insert("security".into(), json!([{ "sessionCookie": [] }]));
    }
    let mut responses = Map::new();
    responses.insert(status.into(), json!({ "description": desc }));
    obj.insert("responses".into(), Value::Object(responses));
    Value::Object(obj)
}

fn add_path(paths: &mut Map<String, Value>, route: &str, methods: Value) {
    paths.insert(route.into(), methods);
}

fn add_health_and_discovery_paths(paths: &mut Map<String, Value>) {
    let tag = "Health & Discovery";
    add_path(
        paths,
        "/api/health",
        json!({ "get": op(tag, "Liveness and version health check", false, "200", "Server healthy") }),
    );
    add_path(
        paths,
        "/api/version",
        json!({ "get": op(tag, "Server version, protocol, schema, persistence, and uptime diagnostics", false, "200", "Version metadata") }),
    );
    add_path(
        paths,
        "/api/openapi.json",
        json!({ "get": op(tag, "OpenAPI 3.1.0 API discovery document", false, "200", "OpenAPI 3.1.0 JSON document") }),
    );
    add_path(
        paths,
        "/metrics",
        json!({ "get": op(tag, "Prometheus text exposition metrics", false, "200", "Prometheus metrics payload") }),
    );
}

fn add_auth_paths(paths: &mut Map<String, Value>) {
    let tag = "Authentication";
    add_path(
        paths,
        "/api/auth/status",
        json!({ "get": op(tag, "Return initialization, OIDC, registration policy, and current session status", false, "200", "Auth status") }),
    );
    add_path(
        paths,
        "/api/auth/setup",
        json!({ "post": op(tag, "Initialize workspace and first Owner account", false, "201", "Workspace initialized") }),
    );
    add_path(
        paths,
        "/api/auth/login",
        json!({ "post": op(tag, "Authenticate with email, password, and optional TOTP/recovery code", false, "200", "Session cookie issued") }),
    );
    add_path(
        paths,
        "/api/auth/logout",
        json!({ "post": op(tag, "Revoke current session, clear session cookie, and emit Clear-Site-Data", true, "200", "Logged out") }),
    );
    add_path(
        paths,
        "/api/auth/register/request-code",
        json!({ "post": op(tag, "Request 6-digit self-registration verification code", false, "200", "Verification code issued") }),
    );
    add_path(
        paths,
        "/api/auth/register",
        json!({ "post": op(tag, "Complete account registration via invite or verified email code", false, "201", "Account created") }),
    );
    add_path(
        paths,
        "/api/auth/password/request-reset",
        json!({ "post": op(tag, "Request password reset code", false, "200", "Reset request accepted") }),
    );
    add_path(
        paths,
        "/api/auth/password/reset",
        json!({ "post": op(tag, "Reset password and revoke prior user sessions", false, "200", "Password reset") }),
    );
    add_path(
        paths,
        "/api/auth/password/change",
        json!({ "post": op(tag, "Change authenticated user password", true, "200", "Password updated") }),
    );
    add_path(
        paths,
        "/api/auth/totp/setup",
        json!({ "post": op(tag, "Generate pending TOTP 2FA secret and otpauth URI", true, "200", "Pending TOTP secret") }),
    );
    add_path(
        paths,
        "/api/auth/totp/enable",
        json!({ "post": op(tag, "Verify TOTP code, enable 2FA, and return one-time recovery codes", true, "200", "TOTP enabled") }),
    );
    add_path(
        paths,
        "/api/auth/totp/disable",
        json!({ "post": op(tag, "Disable TOTP 2FA for authenticated account", true, "200", "TOTP disabled") }),
    );
    add_path(
        paths,
        "/api/auth/oidc/start",
        json!({ "get": op(tag, "Initiate OIDC Authorization Code + PKCE S256 login flow", false, "302", "Redirect to OIDC identity provider") }),
    );
    add_path(
        paths,
        "/api/auth/oidc/callback",
        json!({ "get": op(tag, "Complete OIDC PKCE callback and issue Workdeck session cookie", false, "302", "Authenticated redirect to workspace") }),
    );
}

fn add_workspace_and_messenger_paths(paths: &mut Map<String, Value>) {
    let tag = "Workspace & Messenger";
    add_path(
        paths,
        "/api/workspace/summary",
        json!({ "get": op(tag, "Fetch workspace summary metrics and counts", true, "200", "Workspace summary") }),
    );
    add_path(
        paths,
        "/api/notifications",
        json!({
            "get": {
                "tags": [tag],
                "summary": "Fetch owner-scoped and channel-membership-isolated unified notification feed (OA approvals, due reminders, pending L1/L2 agent consents, unread mail, and channel mentions)",
                "security": [{ "sessionCookie": [] }],
                "responses": {
                    "200": {
                        "description": "Read-only owner-isolated NotificationFeed",
                        "content": {
                            "application/json": {
                                "schema": { "$ref": "#/components/schemas/NotificationFeed" }
                            }
                        }
                    },
                    "401": { "description": "Missing or expired session cookie" },
                    "403": { "description": "Missing office:read scope" }
                }
            }
        }),
    );
    add_path(
        paths,
        "/api/search",
        json!({ "get": op(tag, "Global full-text search across workspace entities", true, "200", "Search results") }),
    );
    add_path(
        paths,
        "/api/channels",
        json!({
            "get": op(tag, "List workspace channels", true, "200", "Channel list"),
            "post": op(tag, "Create a workspace channel", true, "201", "Channel created")
        }),
    );
    add_path(
        paths,
        "/api/channels/dm",
        json!({ "post": op(tag, "Create or retrieve a direct message channel", true, "200", "Direct message channel") }),
    );
    add_path(
        paths,
        "/api/channels/{id}",
        json!({ "patch": op(tag, "Update channel topic or metadata", true, "200", "Channel updated") }),
    );
    add_path(
        paths,
        "/api/messages",
        json!({
            "get": op(tag, "List channel messages with cursor pagination", true, "200", "Message page"),
            "post": op(tag, "Post a channel or thread message", true, "201", "Message created")
        }),
    );
    add_path(
        paths,
        "/api/messages/{id}",
        json!({
            "patch": op(tag, "Edit an existing message", true, "200", "Message edited"),
            "delete": op(tag, "Delete a message", true, "200", "Message deleted")
        }),
    );
    add_path(
        paths,
        "/api/messages/{id}/replies",
        json!({ "get": op(tag, "List thread replies for a message", true, "200", "Thread replies") }),
    );
    add_path(
        paths,
        "/api/messages/{id}/reactions",
        json!({ "post": op(tag, "Toggle an emoji reaction on a message", true, "200", "Updated reactions") }),
    );
    add_path(
        paths,
        "/api/messages/{id}/read",
        json!({ "post": op(tag, "Record a message read receipt", true, "200", "Read receipt recorded") }),
    );
}

fn add_mail_paths(paths: &mut Map<String, Value>) {
    let tag = "Enterprise Mail";
    add_path(
        paths,
        "/api/mail",
        json!({ "get": op(tag, "List mail messages in user mailbox folders", true, "200", "Mailbox listing and unread count") }),
    );
    add_path(
        paths,
        "/api/mail/send",
        json!({ "post": op(tag, "Send internal or SMTP-relayed enterprise email", true, "201", "Email sent") }),
    );
    add_path(
        paths,
        "/api/mail/drafts",
        json!({ "post": op(tag, "Save an email draft", true, "201", "Draft saved") }),
    );
    add_path(
        paths,
        "/api/mail/inbound",
        json!({
            "post": {
                "tags": [tag],
                "summary": "Deliver inbound email via X-Workdeck-Inbound-Token or Admin/Owner session",
                "security": [{ "inboundMailToken": [] }, { "sessionCookie": [] }],
                "requestBody": {
                    "required": true,
                    "content": {
                        "application/json": {
                            "schema": { "$ref": "#/components/schemas/InboundMailInput" }
                        }
                    }
                },
                "responses": {
                    "201": { "description": "Inbound email delivered (deduplicated per recipient Message-ID)" },
                    "401": { "description": "Missing or invalid inbound token" },
                    "404": { "description": "No matching active local mailbox recipient" },
                    "503": { "description": "Inbound mail webhook token not configured" }
                }
            }
        }),
    );
    add_path(
        paths,
        "/api/mail/{id}",
        json!({
            "patch": op(tag, "Update mail read/starred/folder flags", true, "200", "Mail updated"),
            "delete": op(tag, "Delete a mail message", true, "200", "Mail deleted")
        }),
    );
    add_path(
        paths,
        "/api/mail/{id}/to-task",
        json!({ "post": op(tag, "Convert an email into a workspace Kanban task", true, "201", "Task created from email") }),
    );
    add_path(
        paths,
        "/api/mail/{id}/forward-channel",
        json!({ "post": op(tag, "Forward an email summary into a workspace channel", true, "201", "Forwarded to channel") }),
    );
}

fn add_drive_and_files_paths(paths: &mut Map<String, Value>) {
    let tag = "Drive & Files";
    add_path(
        paths,
        "/api/drive/folders",
        json!({
            "get": op(tag, "List team drive folders", true, "200", "Folders"),
            "post": op(tag, "Create a team drive folder", true, "201", "Folder created")
        }),
    );
    add_path(
        paths,
        "/api/drive/folders/{id}",
        json!({
            "patch": {
                "tags": [tag],
                "summary": "Rename a team or personal Drive folder (1..=120 printable chars, Cordon audited)",
                "security": [{ "sessionCookie": [] }],
                "requestBody": {
                    "required": true,
                    "content": {
                        "application/json": {
                            "schema": { "$ref": "#/components/schemas/RenameDriveFolderRequest" }
                        }
                    }
                },
                "responses": {
                    "200": { "description": "Renamed DriveFolder" },
                    "400": { "description": "Invalid folder name" },
                    "401": { "description": "Missing or expired session cookie" },
                    "403": { "description": "Insufficient permission or another user's personal folder" },
                    "404": { "description": "Drive folder not found" },
                    "409": { "description": "Duplicate sibling folder name" }
                }
            },
            "delete": op(tag, "Delete a team drive folder", true, "200", "Folder deleted")
        }),
    );
    add_path(
        paths,
        "/api/drive/files",
        json!({
            "get": op(tag, "List drive files", true, "200", "Drive files"),
            "post": op(tag, "Register a content-addressed file in Drive", true, "201", "Drive file registered")
        }),
    );
    add_path(
        paths,
        "/api/drive/files/{id}",
        json!({
            "patch": op(tag, "Rename or move a drive file", true, "200", "Drive file updated"),
            "delete": op(tag, "Delete a drive file record", true, "200", "Drive file deleted")
        }),
    );
    add_path(
        paths,
        "/api/files",
        json!({ "post": op(tag, "Upload a base64-encoded content-addressed blob", true, "201", "Blob uploaded") }),
    );
    add_path(
        paths,
        "/api/files/stream",
        json!({ "post": op(tag, "Stream-upload a raw binary content-addressed blob", true, "201", "Blob uploaded") }),
    );
    add_path(
        paths,
        "/api/files/{blob_id}",
        json!({ "get": op(tag, "Download a content-addressed blob with HTTP Range 206 support", true, "200", "Blob content") }),
    );
}

fn add_docs_and_graph_paths(paths: &mut Map<String, Value>) {
    let tag = "Docs & Graph";
    add_path(
        paths,
        "/api/docs/spaces",
        json!({
            "get": op(tag, "List document spaces", true, "200", "Spaces"),
            "post": op(tag, "Create a document space", true, "201", "Space created")
        }),
    );
    add_path(
        paths,
        "/api/docs",
        json!({ "get": op(tag, "List documents", true, "200", "Documents") }),
    );
    add_path(
        paths,
        "/api/docs/import-markdown",
        json!({ "post": op(tag, "Import Markdown into a Workgraph document", true, "201", "Document imported") }),
    );
    add_path(
        paths,
        "/api/docs/{id}",
        json!({ "get": op(tag, "Get document content and metadata", true, "200", "Document") }),
    );
    add_path(
        paths,
        "/api/docs/{id}/export",
        json!({
            "get": {
                "tags": [tag],
                "summary": "Export document as Markdown (.md) attachment with sanitized ASCII fallback and RFC 5987 filename*",
                "security": [{ "sessionCookie": [] }],
                "responses": {
                    "200": { "description": "text/markdown attachment" },
                    "401": { "description": "Missing or expired session cookie" },
                    "403": { "description": "Missing office:read scope" },
                    "404": { "description": "Document not found" }
                }
            }
        }),
    );
    add_path(
        paths,
        "/api/docs/{id}/patch",
        json!({ "post": op(tag, "Apply an optimistic-concurrency document patch", true, "200", "Document patched") }),
    );
    add_path(
        paths,
        "/api/docs/{id}/comments",
        json!({
            "get": op(tag, "List comments on a document", true, "200", "Comments"),
            "post": op(tag, "Add a comment to a document", true, "201", "Comment added")
        }),
    );
    add_path(
        paths,
        "/api/docs/{id}/history",
        json!({ "get": op(tag, "List document revision history", true, "200", "Revision history") }),
    );
    add_path(
        paths,
        "/api/graph/backlinks",
        json!({ "get": op(tag, "Resolve Workgraph backlinks for an entity reference", true, "200", "Backlinks") }),
    );
}

fn add_tasks_approvals_calendar_paths(paths: &mut Map<String, Value>) {
    add_path(
        paths,
        "/api/tasks",
        json!({
            "get": op("Tasks", "List workspace Kanban tasks", true, "200", "Task list"),
            "post": op("Tasks", "Create a workspace Kanban task", true, "201", "Task created")
        }),
    );
    add_path(
        paths,
        "/api/tasks/{id}",
        json!({
            "patch": op("Tasks", "Update task status, assignee, or fields", true, "200", "Task updated"),
            "delete": op("Tasks", "Delete a workspace task", true, "200", "Task deleted")
        }),
    );
    add_path(
        paths,
        "/api/approvals/templates",
        json!({ "get": op("OA Approvals", "List OA approval templates", true, "200", "Approval templates") }),
    );
    add_path(
        paths,
        "/api/approvals",
        json!({
            "get": op("OA Approvals", "List OA approval instances", true, "200", "Approvals"),
            "post": op("OA Approvals", "Submit a multi-stage OA approval request", true, "201", "Approval submitted")
        }),
    );
    add_path(
        paths,
        "/api/approvals/{id}/decide",
        json!({ "post": op("OA Approvals", "Approve or reject an active OA approval stage", true, "200", "Stage decided") }),
    );
    add_path(
        paths,
        "/api/approvals/{id}/cancel",
        json!({ "post": op("OA Approvals", "Cancel a pending OA approval request", true, "200", "Approval cancelled") }),
    );
    add_path(
        paths,
        "/api/calendar/export.ics",
        json!({
            "get": {
                "tags": ["Calendar"],
                "summary": "Export all workspace calendar events as a batch RFC 5545 .ics calendar attachment",
                "security": [{ "sessionCookie": [] }],
                "responses": {
                    "200": { "description": "text/calendar RFC 5545 ICS file" },
                    "401": { "description": "Missing or expired session cookie" },
                    "403": { "description": "Missing office:read scope" }
                }
            }
        }),
    );
    add_path(
        paths,
        "/api/calendar/events",
        json!({
            "get": op("Calendar", "List calendar events", true, "200", "Events"),
            "post": op("Calendar", "Create a calendar event with room conflict validation", true, "201", "Event created")
        }),
    );
    add_path(
        paths,
        "/api/calendar/events/{id}",
        json!({
            "patch": op("Calendar", "Update a calendar event", true, "200", "Event updated"),
            "delete": op("Calendar", "Delete a calendar event", true, "200", "Event deleted")
        }),
    );
    add_path(
        paths,
        "/api/calendar/events/{id}/rsvp",
        json!({ "post": op("Calendar", "Record an attendee RSVP for a calendar event", true, "200", "RSVP updated") }),
    );
    add_path(
        paths,
        "/api/calendar/events/{id}/ics",
        json!({ "get": op("Calendar", "Export an RFC 5545 ICS calendar invite", true, "200", "text/calendar ICS file") }),
    );
}

fn add_panels_and_infra_paths(paths: &mut Map<String, Value>) {
    let panels = "Panels & Casting";
    add_path(
        paths,
        "/api/panels",
        json!({ "get": op(panels, "List managed conference panels and live telemetry", true, "200", "Panels") }),
    );
    add_path(
        paths,
        "/api/panels/provisioning-bundle",
        json!({ "post": op(panels, "Generate a conference panel provisioning bundle", true, "200", "Provisioning bundle") }),
    );
    add_path(
        paths,
        "/api/actions",
        json!({ "get": op(panels, "List registered Cordon L0-L3 actions and risk tiers", true, "200", "Action catalog") }),
    );
    add_path(
        paths,
        "/api/panels/{id}/invoke",
        json!({ "post": op(panels, "Invoke a Cordon-gated panel or casting action", true, "200", "Executed or L2 consent prompt") }),
    );
    add_path(
        paths,
        "/api/consents",
        json!({ "get": op(panels, "List pending Cordon L2 human consent requests", true, "200", "Pending consents") }),
    );
    add_path(
        paths,
        "/api/consents/{request_id}/resolve",
        json!({ "post": op(panels, "Approve or reject a pending Cordon L2 consent prompt", true, "200", "Consent resolved") }),
    );
    add_path(
        paths,
        "/api/sops",
        json!({ "get": op(panels, "List registered Waybook SOP definitions", true, "200", "SOP catalog") }),
    );
    add_path(
        paths,
        "/api/sops/run",
        json!({ "post": op(panels, "Execute a global Waybook SOP", true, "200", "SOP run result") }),
    );
    add_path(
        paths,
        "/api/panels/{id}/sop/run",
        json!({ "post": op(panels, "Execute a Waybook SOP targeting a conference panel", true, "200", "SOP run result") }),
    );
    add_path(
        paths,
        "/api/sop/pending",
        json!({ "get": op(panels, "List paused Waybook SOP checkpoints", true, "200", "Pending SOP runs") }),
    );
    add_path(
        paths,
        "/api/sop/runs/{run_id}/resume",
        json!({ "post": op(panels, "Resume a paused Waybook SOP run", true, "200", "SOP resumed") }),
    );
    add_path(
        paths,
        "/api/ota/demo-manifest",
        json!({ "get": op(panels, "Fetch signed Weir OTA release manifest", true, "200", "Signed OTA manifest") }),
    );
    add_path(
        paths,
        "/api/ota/verify",
        json!({ "post": op(panels, "Verify Ed25519 signature, anti-rollback, and split-APK policy on a Weir OTA manifest", true, "200", "OTA verification report") }),
    );

    let infra = "Infrastructure & Ops";
    add_path(
        paths,
        "/api/infra/domains",
        json!({
            "get": op(infra, "List managed mail/workspace domains", true, "200", "Managed domains"),
            "post": op(infra, "Create or update a managed domain", true, "201", "Domain upserted")
        }),
    );
    add_path(
        paths,
        "/api/infra/domains/{id}",
        json!({ "delete": op(infra, "Delete a managed domain", true, "200", "Domain deleted") }),
    );
    add_path(
        paths,
        "/api/infra/domains/{id}/audit",
        json!({ "post": op(infra, "Audit MX/SPF/DKIM/DMARC DNS records", true, "200", "DNS audit report") }),
    );
    add_path(
        paths,
        "/api/infra/domains/{id}/apply-dns",
        json!({ "post": op(infra, "Apply recommended DNS records", true, "200", "DNS reconciliation result") }),
    );
    add_path(
        paths,
        "/api/infra/domains/{id}/rotate-dkim",
        json!({ "post": op(infra, "Rotate DKIM selector and keypair", true, "200", "DKIM rotated") }),
    );
    add_path(
        paths,
        "/api/infra/servers",
        json!({
            "get": op(infra, "List managed infrastructure servers", true, "200", "Managed servers"),
            "post": op(infra, "Create or update a managed server", true, "201", "Server upserted")
        }),
    );
    add_path(
        paths,
        "/api/infra/servers/{id}",
        json!({ "delete": op(infra, "Delete a managed server", true, "200", "Server deleted") }),
    );
    add_path(
        paths,
        "/api/infra/servers/{id}/probe",
        json!({ "post": op(infra, "Probe server health endpoint", true, "200", "Probe result") }),
    );
    add_path(
        paths,
        "/api/infra/servers/{id}/restart-service",
        json!({ "post": op(infra, "Trigger allowlisted service restart hook", true, "200", "Restart hook outcome") }),
    );
    add_path(
        paths,
        "/api/infra/invoke",
        json!({ "post": op(infra, "Invoke a Cordon-gated infrastructure action", true, "200", "Executed or L2 consent") }),
    );
    add_path(
        paths,
        "/api/ops/overview",
        json!({ "get": op(infra, "Get Tallier ledger, BOM/MRP, and OPC operations overview", true, "200", "Ops overview") }),
    );
    add_path(
        paths,
        "/api/ops/bom/import-csv",
        json!({ "post": op(infra, "Import BOM CSV rows into Tallier BOM engine", true, "200", "BOM imported") }),
    );
    add_path(
        paths,
        "/api/ops/bom/plan-shortages",
        json!({ "post": op(infra, "Calculate BOM material shortages", true, "200", "Shortage plan") }),
    );
    add_path(
        paths,
        "/api/ops/stock/receive",
        json!({ "post": op(infra, "Record stock receipt into inventory", true, "200", "Stock received") }),
    );
    add_path(
        paths,
        "/api/ops/ledger/entries",
        json!({ "post": op(infra, "Post a balanced double-entry journal entry", true, "200", "Journal posted") }),
    );
    add_path(
        paths,
        "/api/ops/projects/{project_id}/pnl",
        json!({ "get": op(infra, "Compute integer-minor-unit project profit & loss report", true, "200", "Project P&L") }),
    );
}

fn add_personal_v4_paths(paths: &mut Map<String, Value>) {
    let tag = "Personal V4";
    add_path(
        paths,
        "/api/personal",
        json!({ "get": op(tag, "Read owner-local Personal V4 desk including detached authority anchor status", true, "200", "Owner-local desk state and AuthorityScopeStatus") }),
    );
    add_path(
        paths,
        "/api/personal/commands",
        json!({
            "post": {
                "tags": [tag],
                "summary": "Submit an idempotent Personal V4 mutation (returns 202 when L2 consent is required)",
                "security": [{ "sessionCookie": [] }],
                "requestBody": {
                    "required": true,
                    "content": {
                        "application/json": {
                            "schema": { "$ref": "#/components/schemas/PersonalMutation" }
                        }
                    }
                },
                "responses": {
                    "200": { "description": "Mutation committed" },
                    "202": { "description": "L2 human consent prompt" }
                }
            }
        }),
    );
    add_path(
        paths,
        "/api/personal/confirm",
        json!({ "post": op(tag, "Approve or decline a pending Personal V4 L2 consent prompt", true, "200", "Decision executed or declined") }),
    );
    add_path(
        paths,
        "/api/personal/source-impact",
        json!({
            "post": {
                "tags": [tag],
                "summary": "Evaluate metadata-only source withdrawal impact and detached anti-rollback verification",
                "security": [{ "sessionCookie": [] }],
                "requestBody": {
                    "required": true,
                    "content": {
                        "application/json": {
                            "schema": { "$ref": "#/components/schemas/SourceImpactSelection" }
                        }
                    }
                },
                "responses": { "200": { "description": "SourceImpact report" } }
            }
        }),
    );
    add_path(
        paths,
        "/api/personal/goal-review",
        json!({
            "post": {
                "tags": [tag],
                "summary": "Review owner-local G0-G5 goal chain against detached cryptographic authority anchor (never grants execution authority)",
                "security": [{ "sessionCookie": [] }],
                "requestBody": {
                    "required": true,
                    "content": {
                        "application/json": {
                            "schema": { "$ref": "#/components/schemas/GoalReviewSelection" }
                        }
                    }
                },
                "responses": { "200": { "description": "GoalReview report" } }
            }
        }),
    );
    add_path(
        paths,
        "/api/personal/plan-preview",
        json!({ "post": op(tag, "Read-only intent candidate preview for a captured note", true, "200", "Intent preview") }),
    );
    add_path(
        paths,
        "/api/personal/dated-preview",
        json!({ "post": op(tag, "Evaluate dated internal round attestations at an explicit RFC 3339 instant", true, "200", "Dated preview") }),
    );
    add_path(
        paths,
        "/api/personal/compare-rounds",
        json!({ "post": op(tag, "Compare two recorded personal rounds", true, "200", "Round comparison") }),
    );
    add_path(
        paths,
        "/api/personal/improvement-preview",
        json!({ "post": op(tag, "Read governed improvement review preview", true, "200", "Improvement preview") }),
    );
    add_path(
        paths,
        "/api/personal/workflows",
        json!({ "get": op(tag, "Inspect workflow observations (admin scope required)", true, "200", "Workflow observations") }),
    );
    add_path(
        paths,
        "/api/personal/suggest",
        json!({ "post": op(tag, "Request a read-only local model suggestion for a note", true, "200", "Local suggestion") }),
    );
    add_path(
        paths,
        "/api/personal/magpie",
        json!({ "post": op(tag, "List available local gateway models", true, "200", "Model catalog") }),
    );
    add_path(
        paths,
        "/api/personal/batch",
        json!({ "post": op(tag, "Estimate batch material shortages without committing spend", true, "200", "Batch estimate") }),
    );
    add_path(
        paths,
        "/api/settings",
        json!({ "get": op(tag, "Fetch unified personal preferences, redacted model settings, effective resolved model, org defaults, permissions, and authority anchor status", true, "200", "Unified settings payload") }),
    );
    add_path(
        paths,
        "/api/settings/personal",
        json!({
            "post": {
                "tags": [tag],
                "summary": "Update personal UI preferences and/or personal assistant model configuration",
                "security": [{ "sessionCookie": [] }],
                "requestBody": {
                    "required": true,
                    "content": {
                        "application/json": {
                            "schema": { "$ref": "#/components/schemas/PersonalSettingsUpdateRequest" }
                        }
                    }
                },
                "responses": {
                    "200": { "description": "Updated unified settings payload" },
                    "400": { "description": "Invalid preference or model configuration" },
                    "403": { "description": "Organization policy disables personal model overrides for non-admins" }
                }
            }
        }),
    );
    add_path(
        paths,
        "/api/settings/org-defaults",
        json!({
            "post": {
                "tags": [tag],
                "summary": "Update organization-wide default UI settings, personal model override policy, and shared company default AI model (Admin/Owner only)",
                "security": [{ "sessionCookie": [] }],
                "requestBody": {
                    "required": true,
                    "content": {
                        "application/json": {
                            "schema": { "$ref": "#/components/schemas/OrgDefaultsUpdate" }
                        }
                    }
                },
                "responses": {
                    "200": { "description": "Updated PublicOrgDefaultsView and EffectiveAssistantModelView" },
                    "400": { "description": "Invalid org defaults or recursive company_default model" },
                    "403": { "description": "Admin or Owner role required" }
                }
            }
        }),
    );
    add_path(
        paths,
        "/api/personal/omlx/discover",
        json!({ "post": op(tag, "Probe local oMLX, OpenAI-compatible, or company-default model endpoint (/models or /v1/models) and return discovered models", true, "200", "OmlxDiscoveryResult") }),
    );
    add_path(
        paths,
        "/api/personal/omlx/config",
        json!({
            "post": {
                "tags": [tag],
                "summary": "Validate and persist owner-local assistant model configuration (returns secret-free PublicOmlxConfigView)",
                "security": [{ "sessionCookie": [] }],
                "requestBody": {
                    "required": true,
                    "content": {
                        "application/json": {
                            "schema": { "$ref": "#/components/schemas/OmlxConfig" }
                        }
                    }
                },
                "responses": {
                    "200": { "description": "Persisted PublicOmlxConfigView" },
                    "400": { "description": "Invalid URL, SSRF violation, or out-of-range settings" },
                    "403": { "description": "Personal model override disabled by organization policy" }
                }
            }
        }),
    );
    add_path(
        paths,
        "/api/personal/assistant/run",
        json!({
            "post": {
                "tags": [tag],
                "summary": "Run the local oMLX Personal Assistant with bounded multi-module context, goal verification, and honest offline fallback",
                "security": [{ "sessionCookie": [] }],
                "requestBody": {
                    "required": true,
                    "content": {
                        "application/json": {
                            "schema": { "$ref": "#/components/schemas/AssistantRunRequest" }
                        }
                    }
                },
                "responses": {
                    "200": { "description": "Persisted AssistantRun with reviewable pending action proposals" },
                    "409": { "description": "Bound goal unconfirmed, stale, withdrawn, or detached authority rollback detected" }
                }
            }
        }),
    );
    add_path(
        paths,
        "/api/personal/assistant/action",
        json!({
            "post": {
                "tags": [tag],
                "summary": "Explicitly approve (and execute with audit receipt) or reject a pending Assistant proposed action",
                "security": [{ "sessionCookie": [] }],
                "requestBody": {
                    "required": true,
                    "content": {
                        "application/json": {
                            "schema": { "$ref": "#/components/schemas/AssistantActionDecisionRequest" }
                        }
                    }
                },
                "responses": {
                    "200": { "description": "Updated ProposedAssistantAction with decision status and receipt_ref" },
                    "404": { "description": "Assistant run or proposed action not found" },
                    "409": { "description": "Proposed action already decided" }
                }
            }
        }),
    );
    add_path(
        paths,
        "/api/personal/briefing",
        json!({ "get": op(tag, "Fetch live daily briefing stats, due/upcoming reminders, today events, unread mails, open tasks, open OPC deals, OPC summary, and recent briefings", true, "200", "Daily briefing overview") }),
    );
    add_path(
        paths,
        "/api/personal/briefing/generate",
        json!({ "post": op(tag, "Generate and persist a morning, evening, or ad-hoc daily briefing via local oMLX or deterministic fallback", true, "200", "DailyBriefingRecord") }),
    );
    add_path(
        paths,
        "/api/personal/reminders",
        json!({ "post": op(tag, "Create a personal reminder", true, "201", "Created Reminder") }),
    );
    add_path(
        paths,
        "/api/personal/reminders/{id}",
        json!({ "patch": op(tag, "Update, snooze, dismiss, or complete (with recurrence advancement) a personal reminder", true, "200", "Updated Reminder") }),
    );
    add_path(
        paths,
        "/api/personal/opc/deals",
        json!({ "post": op(tag, "Create an owner-local OPC CRM client deal", true, "201", "Created OpcDeal") }),
    );
    add_path(
        paths,
        "/api/personal/opc/deals/{id}",
        json!({ "patch": op(tag, "Update an existing owner-local OPC CRM client deal", true, "200", "Updated OpcDeal") }),
    );
    add_path(
        paths,
        "/api/personal/opc/cashflow",
        json!({ "post": op(tag, "Append a tamper-evident SHA-256 hash-chained OPC cashflow entry", true, "201", "Created OpcCashflowEntry") }),
    );
    add_path(
        paths,
        "/api/personal/opc/summary",
        json!({ "get": op(tag, "Compute multi-currency OPC financial totals, receivables, hash-chain verification, and oMLX token totals", true, "200", "OpcFinancialSummary") }),
    );
    add_path(
        paths,
        "/api/personal/agent/threads",
        json!({
            "get": op(
                tag,
                "List owner-local Agent Threads and all ten Cordon L0ReadOnly workspace tools (personal.search_notes, personal.list_tasks, personal.opc_overview, personal.list_reminders, workspace.search_mail, workspace.search_docs, workspace.list_calendar, workspace.list_approvals, personal.pilot_status, workspace.list_channels)",
                true,
                "200",
                "Agent thread summaries and 10-tool L0ReadOnly catalog"
            ),
            "post": {
                "tags": [tag],
                "summary": "Create a multi-turn SHA-256 hash-chained Agent Thread with optional detached-authority G0-G5 goal binding",
                "security": [{ "sessionCookie": [] }],
                "requestBody": {
                    "required": true,
                    "content": {
                        "application/json": {
                            "schema": { "$ref": "#/components/schemas/CreateAgentThreadRequest" }
                        }
                    }
                },
                "responses": {
                    "201": { "description": "Created AgentThread" },
                    "400": { "description": "Invalid title or turn/tool budget" },
                    "409": { "description": "Bound goal unconfirmed, withdrawn, stale, or detached authority rollback detected" }
                }
            }
        }),
    );
    add_path(
        paths,
        "/api/personal/agent/threads/{id}",
        json!({
            "get": op(tag, "Inspect an owner-local Agent Thread, its SHA-256 chain validity, and pending L1/L2 consent actions", true, "200", "AgentThread detail"),
            "patch": {
                "tags": [tag],
                "summary": "Rename or update lifecycle status (active, completed, halted) of an owner-local Agent Thread",
                "security": [{ "sessionCookie": [] }],
                "requestBody": {
                    "required": true,
                    "content": {
                        "application/json": {
                            "schema": { "$ref": "#/components/schemas/UpdateAgentThreadRequest" }
                        }
                    }
                },
                "responses": {
                    "200": { "description": "Updated AgentThread" },
                    "400": { "description": "Invalid title or status" },
                    "404": { "description": "Agent thread not found" },
                    "409": { "description": "Thread busy with running turn or unresolved pending L1/L2 consents" }
                }
            },
            "delete": {
                "tags": [tag],
                "summary": "Delete an owner-local Agent Thread (refuses 409 Conflict when busy or pending L1/L2 consents remain)",
                "security": [{ "sessionCookie": [] }],
                "responses": {
                    "200": { "description": "Thread deleted confirmation ({ deleted: true, thread_id })" },
                    "404": { "description": "Agent thread not found" },
                    "409": { "description": "Thread busy with running turn or unresolved pending L1/L2 consents" }
                }
            }
        }),
    );
    add_path(
        paths,
        "/api/personal/agent/threads/{id}/turns",
        json!({
            "post": {
                "tags": [tag],
                "summary": "Execute one multi-turn streaming Agent Thread turn with live SSE token deltas, 10 iterative L0ReadOnly tools, and inline L1/L2 consent challenges across all 7 reviewable actions (create_reminder [L1], save_doc, create_mail_draft, create_kanban_task, record_opc_cashflow, create_calendar_event, post_channel_message [L2])",
                "security": [{ "sessionCookie": [] }],
                "requestBody": {
                    "required": true,
                    "content": {
                        "application/json": {
                            "schema": { "$ref": "#/components/schemas/AgentThreadTurnRequest" }
                        }
                    }
                },
                "responses": {
                    "200": {
                        "description": "Server-Sent Events stream (turn_start, goal_check, tool_call, tool_result, delta, consent_required, turn_end)",
                        "content": {
                            "text/event-stream": {
                                "schema": { "type": "string" }
                            }
                        }
                    },
                    "404": { "description": "Agent thread not found" },
                    "409": { "description": "Thread halted/completed or turn budget exceeded" }
                }
            }
        }),
    );
    add_path(
        paths,
        "/api/personal/agent/threads/{id}/actions/{action_id}/decision",
        json!({
            "post": {
                "tags": [tag],
                "summary": "Approve (after fail-closed detached authority re-verification) or reject a pending thread L1/L2 proposed action",
                "security": [{ "sessionCookie": [] }],
                "requestBody": {
                    "required": true,
                    "content": {
                        "application/json": {
                            "schema": { "$ref": "#/components/schemas/ThreadActionDecisionRequest" }
                        }
                    }
                },
                "responses": {
                    "200": { "description": "Decided ProposedAssistantAction and updated AgentThread" },
                    "404": { "description": "Thread or proposed action not found" },
                    "409": { "description": "Already decided or blocked fail-closed by detached authority / goal verification" }
                }
            }
        }),
    );
    add_path(
        paths,
        "/api/personal/agent/threads/{id}/receipt",
        json!({ "get": op(tag, "Export tamper-evident SHA-256 ThreadReceiptBundle including live detached authority anchor status", true, "200", "ThreadReceiptBundle") }),
    );
    add_path(
        paths,
        "/api/personal/agent/threads/{id}/replay",
        json!({ "post": op(tag, "Run read-only deterministic SHA-256 chain and invariant verification on an Agent Thread", true, "200", "ThreadReplayReport") }),
    );
    add_path(
        paths,
        "/api/personal/pilot/evidence-pack",
        json!({
            "get": {
                "tags": [tag],
                "summary": "Export secret-free Guided V4.0 Self-Use Pilot Engineering Evidence Pack (supports ?download=1 attachment)",
                "security": [{ "sessionCookie": [] }],
                "parameters": [
                    {
                        "name": "download",
                        "in": "query",
                        "required": false,
                        "schema": { "type": "string", "enum": ["1", "true"] },
                        "description": "When set to '1', adds Content-Disposition attachment header for workdeck-pilot-evidence-pack.json."
                    }
                ],
                "responses": {
                    "200": {
                        "description": "Secret-free PilotEvidencePack JSON with Track B 0 / 217 Charter honesty metadata",
                        "content": {
                            "application/json": {
                                "schema": { "$ref": "#/components/schemas/PilotEvidencePack" }
                            }
                        }
                    }
                }
            }
        }),
    );
}

fn add_admin_audit_and_copilot_paths(paths: &mut Map<String, Value>) {
    let admin = "Admin & Audit";
    add_path(
        paths,
        "/api/audit",
        json!({ "get": op(admin, "List Cordon SHA-256 hash-chained audit entries", true, "200", "Audit entries") }),
    );
    add_path(
        paths,
        "/api/audit/verify",
        json!({ "get": op(admin, "Verify Cordon audit hash chain integrity", true, "200", "Verification status") }),
    );
    add_path(
        paths,
        "/api/admin/audit/verify",
        json!({
            "get": {
                "tags": [admin],
                "summary": "Cryptographically verify both Cordon SHA-256 audit log and detached Ed25519 authority anchor (Admin/Owner only)",
                "security": [{ "sessionCookie": [] }],
                "responses": {
                    "200": {
                        "description": "Detailed cryptographic verification report",
                        "content": {
                            "application/json": {
                                "schema": { "$ref": "#/components/schemas/AuditVerifyResponse" }
                            }
                        }
                    },
                    "403": { "description": "Admin or Owner role required" }
                }
            }
        }),
    );
    add_path(
        paths,
        "/api/admin/audit/export",
        json!({
            "get": {
                "tags": [admin],
                "summary": "Export full Cordon audit entries plus trailing verification_summary line as NDJSON (Admin/Owner only)",
                "security": [{ "sessionCookie": [] }],
                "responses": {
                    "200": {
                        "description": "NDJSON audit export stream",
                        "content": {
                            "application/x-ndjson": {
                                "schema": { "type": "string" }
                            }
                        }
                    },
                    "403": { "description": "Admin or Owner role required" }
                }
            }
        }),
    );
    add_path(
        paths,
        "/api/admin/export",
        json!({ "get": op(admin, "Export SHA-256 verified workspace backup bundle (Admin/Owner only)", true, "200", "VerifiedBackupBundle") }),
    );
    add_path(
        paths,
        "/api/admin/restore",
        json!({ "post": op(admin, "Verify and restore a workspace backup bundle (Admin/Owner only)", true, "200", "Workspace restored") }),
    );
    add_path(
        paths,
        "/api/admin/compact",
        json!({ "post": op(admin, "Compact workspace storage journal (Admin/Owner only)", true, "200", "Storage compacted") }),
    );
    add_path(
        paths,
        "/api/admin/storage",
        json!({ "get": op(admin, "Inspect workspace storage and blob metrics (Admin/Owner only)", true, "200", "Storage statistics") }),
    );
    add_path(
        paths,
        "/api/admin/sso",
        json!({
            "get": op(admin, "Read OIDC SSO configuration", true, "200", "OIDC config"),
            "put": op(admin, "Update OIDC SSO configuration", true, "200", "OIDC config updated")
        }),
    );
    add_path(
        paths,
        "/api/admin/registration",
        json!({
            "get": op(admin, "Read self-registration policy", true, "200", "Registration policy"),
            "put": op(admin, "Update self-registration policy", true, "200", "Policy updated")
        }),
    );
    add_path(
        paths,
        "/api/admin/mail-server",
        json!({
            "get": op(admin, "Read enterprise mail server configuration", true, "200", "Mail server config"),
            "put": op(admin, "Update enterprise mail server configuration", true, "200", "Mail server config updated")
        }),
    );
    add_path(
        paths,
        "/api/admin/mail-server/test",
        json!({ "post": op(admin, "Probe configured outbound SMTP server", true, "200", "SMTP probe report") }),
    );
    add_path(
        paths,
        "/api/admin/llm",
        json!({
            "get": op(admin, "Read LLM Copilot provider configuration", true, "200", "LLM provider config"),
            "put": op(admin, "Update LLM Copilot provider configuration", true, "200", "LLM config updated")
        }),
    );
    add_path(
        paths,
        "/api/admin/llm/test",
        json!({ "post": op(admin, "Test configured LLM Copilot endpoint", true, "200", "LLM probe report") }),
    );

    let copilot = "Copilot & MCP";
    add_path(
        paths,
        "/api/copilot/status",
        json!({ "get": op(copilot, "Get AI Copilot availability and configuration status", true, "200", "Copilot status") }),
    );
    add_path(
        paths,
        "/api/copilot/chat",
        json!({ "post": op(copilot, "Send a message to the Workdeck AI Copilot", true, "200", "Copilot reply") }),
    );
    add_path(
        paths,
        "/api/mcp",
        json!({ "post": op(copilot, "Model Context Protocol (MCP) JSON-RPC 2.0 gateway", true, "200", "JSON-RPC 2.0 response") }),
    );
}

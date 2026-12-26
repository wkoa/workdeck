//! HTTP REST API, session cookie authentication, durable snapshot/blob persistence,
//! CSP-nonce HTML delivery, security-header middleware, external MCP gateway, and
//! WebSocket router for `workdeck-server`.

use std::collections::{BTreeMap, BTreeSet};
use std::io::Cursor;
use std::net::SocketAddr;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::Instant;

mod openapi;
mod personal;

use axum::body::{Body, Bytes};
use axum::extract::{DefaultBodyLimit, Path, State, WebSocketUpgrade};
use axum::http::{header, HeaderMap, HeaderName, HeaderValue, Request, StatusCode, Uri};
use axum::middleware::{self, Next};
use axum::response::{IntoResponse, Response};
use axum::routing::{delete, get, patch, post};
use axum::{Json, Router};
use base64::engine::general_purpose::{STANDARD as BASE64, URL_SAFE_NO_PAD};
use base64::Engine as _;
use chrono::{DateTime, Utc};
use cordon_core::CordonError;
use cordon_mcp::{parse_jsonrpc_line, McpServer};
use cordon_tauri_bridge::BridgeError;
use ferry_proto::DeviceAnnouncement;
use rand::RngCore;
use serde::{Deserialize, Deserializer, Serialize};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use tallier_core::JournalDraft;
use tokio::net::TcpListener;
use uuid::Uuid;
use weir_manifest::{SemVer, SignedReleaseManifest};
use workdeck_core::{
    check_email_allowed_for_self_registration, generate_ics_invite,
    generate_recommended_dns_records, normalize_incoming_webhook_payload, paginate_messages,
    parse_panel_semver, validate_email_address, validate_oidc_config, AddDriveFileInput,
    ApprovalCategory, ApprovalOverallStatus, ApprovalStageInput, AttachmentRef,
    AuthorityAnchorManager, AuthorityAuditSummary, BlobMetadata, CalendarEventUpdate, ChannelKind,
    CopilotReply, CreateCalendarEventInput, CreateTaskInput, DnsRecordSpec, DriveScope,
    InboundMailInput, LlmProviderConfig, MailDeliveryMode, MailFolder, MailServerConfig,
    MailServerMode, OidcProviderConfig, PanelInvokeOutcome, PersistedWorkspaceSnapshot,
    PostMessageInput, PublicUserView, ReceiveStockInput, RegistrationMode,
    RegistrationPolicyConfig, RsvpStatus, SendMailInput, SmtpTlsMode, SubmitApprovalInput,
    TaskFilter, TaskPriority, TaskStatus, TaskUpdate, UpsertManagedDomainInput,
    UpsertManagedServerInput, UserRole, WorkdeckConfig, WorkdeckError, WorkdeckState,
    ALLOWED_MANAGED_SERVICES, DEFAULT_OPS_CHANNEL, DEMO_ANDROID_ARCH, DEMO_ANDROID_CHANNEL,
    DEMO_ANDROID_PACKAGE, MAX_WEBHOOK_PAYLOAD_BYTES, WIRE_PROTOCOL_VERSION,
    WORKSPACE_SCHEMA_VERSION,
};
use workdeck_storage::{
    build_otpauth_uri, content_disposition_for, generate_recovery_codes, normalize_content_type,
    parse_single_byte_range, search_documents, verify_and_consume_recovery_code, verify_totp_code,
    AtomicJsonStore, BlobStore, PasswordHasher, SearchDocument, SessionAuthority, SessionSecret,
    StorageError, StorageStats, TotpSecret, VerifiedBackupBundle, MAX_BLOB_BYTES,
    MAX_STREAM_BLOB_BYTES, MIN_PASSWORD_CHARS,
};
use workgraph_schema::{Document, DocumentPatch, EntityRef, SchemaError};

use crate::auth::{
    auth_rate_limit_key, build_clear_oidc_tx_cookie, build_clear_session_cookie,
    build_oidc_tx_set_cookie, build_session_set_cookie, compute_pkce_s256_challenge,
    constant_time_str_eq, ensure_demo_password_hashes, extract_cookie_by_name,
    extract_session_cookie, generate_oidc_token, is_https_request, resolve_auth_with_registry,
    AuthRateLimiter, AuthenticatedUser, EmailCodePurpose, EmailCodeVerifyOutcome, OidcTransaction,
    PendingEmailCodeStore, PendingOidcStore, PendingTotpStore, PendingTotpVerify,
    UserSessionRegistry, OIDC_TX_COOKIE_NAME, SESSION_TTL_SECS,
};
use crate::infra_ops::{
    probe_managed_server, push_dns_records_to_provider, trigger_server_service_hook,
};
use crate::mcp::build_mcp_server;
use crate::outbound::{
    call_openai_compatible_chat, deliver_single_outgoing_webhook, dispatch_outgoing_webhooks,
    send_http_request, LlmChatOutcome, DEFAULT_OUTBOUND_TIMEOUT,
};
use crate::realtime::{
    handle_meeting_socket, handle_workspace_socket, is_valid_meeting_id, MeetingSignalingHub,
    WorkspaceRealtimeHub,
};
use crate::smtp::{send_smtp_email, test_smtp_connection};
use crate::ws::{handle_agent_socket, handle_console_socket, validate_console_origin, PanelWsHub};

/// Max JSON request body size accepted by `POST /api/files` (allows 10 MiB binary base64-encoded).
const MAX_FILE_UPLOAD_BODY_BYTES: usize = 16 * 1024 * 1024;
/// Max JSON request body size accepted by `POST /api/admin/restore`.
const MAX_BACKUP_RESTORE_BODY_BYTES: usize = 16 * 1024 * 1024;
const DEFAULT_SEARCH_LIMIT: usize = 25;
const MAX_SEARCH_LIMIT: usize = 100;
const DEFAULT_MESSAGE_PAGE_LIMIT: usize = 50;
const TOTP_RECOVERY_CODE_COUNT: usize = 8;

const EMBEDDED_INDEX_HTML: &str = include_str!(concat!(env!("OUT_DIR"), "/web/index.html"));
const EMBEDDED_STYLES_CSS: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/web/styles.css"));
const EMBEDDED_APP_JS: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/web/app.js"));
const EMBEDDED_SW_JS: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/web/sw.js"));
const EMBEDDED_SETTINGS_JS: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/web/settings.js"));
const EMBEDDED_AGENT_THREAD_JS: &[u8] =
    include_bytes!(concat!(env!("OUT_DIR"), "/web/agent_thread.js"));
const EMBEDDED_MANIFEST_WEBMANIFEST: &[u8] =
    include_bytes!(concat!(env!("OUT_DIR"), "/web/manifest.webmanifest"));
const EMBEDDED_ICON_SVG: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/web/icon.svg"));

/// Configuration for running `workdeck-server`.
#[derive(Debug, Clone)]
pub struct ServerConfig {
    /// Socket address to bind (e.g., `127.0.0.1:8787` or `127.0.0.1:0` in tests).
    pub bind_addr: SocketAddr,
    /// Directory containing `index.html`, `styles.css`, and `app.js`.
    pub web_dir: PathBuf,
    /// Enable clean-room RFC 5737/2606 demo workspace seed and simulated `panel-room-301`.
    pub demo: bool,
    /// Optional durable storage directory for workspace snapshots, blobs, session key, and Waybook traces.
    pub data_dir: Option<PathBuf>,
    /// Optional physically detached directory for Ed25519-signed authority anchors and SHA-256 logs.
    pub authority_dir: Option<PathBuf>,
    /// Additional explicitly trusted browser WebSocket `Origin` values.
    pub allowed_origins: Vec<String>,
    /// Permit outgoing webhook targets on `http://127.0.0.1` / `localhost` for local dev/testing (default `false`).
    pub allow_local_webhooks: bool,
}

impl Default for ServerConfig {
    fn default() -> Self {
        Self {
            bind_addr: SocketAddr::from(([127, 0, 0, 1], 8787)),
            web_dir: PathBuf::from("web"),
            demo: true,
            data_dir: None,
            authority_dir: None,
            allowed_origins: Vec::new(),
            allow_local_webhooks: false,
        }
    }
}

/// Shared application state injected into Axum handlers.
#[derive(Debug, Clone)]
pub struct ServerState {
    /// Core Workdeck domain engine (Org/RBAC + Messenger + Docs + Tasks + OA Approvals + Calendar + Cordon + Waybook + Weir + Panel fleet).
    pub core: Arc<WorkdeckState>,
    /// Live WebSocket hub bridging Android panel agents and browser operator consoles.
    pub hub: Arc<PanelWsHub>,
    /// Real-time workspace presence & event fan-out hub (`/ws/workspace`).
    pub realtime: Arc<WorkspaceRealtimeHub>,
    /// Multi-party WebRTC meeting signaling hub (`/ws/meeting/{meeting_id}`).
    pub meetings: Arc<MeetingSignalingHub>,
    /// External Model Context Protocol (MCP) JSON-RPC 2.0 server (`POST /api/mcp`).
    pub mcp: Arc<McpServer>,
    personal: personal::PersonalService,
    /// Optional physically detached cryptographic authority anchor (`--authority-dir`).
    pub authority_anchor: Option<AuthorityAnchorManager>,
    /// Optional crash-safe atomic JSON snapshot store (`--data-dir`).
    pub snapshot_store: Option<Arc<AtomicJsonStore>>,
    /// Content-addressed attachment blob store (disk-backed or in-memory).
    pub blobs: Arc<BlobStore>,
    /// Tamper-proof HMAC-SHA256 session cookie authority.
    pub sessions: Arc<SessionAuthority>,
    /// Sliding-window rate limiter guarding authentication and public webhook ingress endpoints.
    pub auth_rate_limiter: Arc<AuthRateLimiter>,
    /// Bounded TTL store of pending TOTP 2FA setup secrets awaiting verification.
    pub pending_totp: Arc<PendingTotpStore>,
    /// Bounded TTL store of in-flight OIDC PKCE `S256` login transactions.
    pub pending_oidc: Arc<PendingOidcStore>,
    /// Bounded TTL store of SHA-256-hashed 6-digit registration & password reset codes.
    pub pending_email_codes: Arc<PendingEmailCodeStore>,
    /// Per-user session registry supporting immediate bulk session revocation on password reset.
    pub user_sessions: Arc<UserSessionRegistry>,
    /// Static web asset directory (checked before `<exe_dir>/web` and compiled-in assets).
    pub web_dir: PathBuf,
    /// Explicitly configured allowed `Origin` header values for browser WebSockets.
    pub allowed_origins: Vec<String>,
    /// Whether outgoing webhooks may target loopback (`127.0.0.1`/`localhost`) endpoints.
    pub allow_local_webhooks: bool,
    /// Bound port used for strict loopback CSWSH `Origin` validation (when known).
    pub bound_port: Option<u16>,
    /// Monotonic server startup timestamp for `/api/version` and `/metrics` uptime reporting.
    pub started_at: Instant,
    /// Cumulative HTTP requests served by `workdeck-server` (exposed via `/metrics`).
    pub http_requests_total: Arc<AtomicU64>,
    /// Currently active WebSocket connections across all WS endpoints (exposed via `/metrics`).
    pub ws_connections_active: Arc<AtomicUsize>,
}

impl ServerState {
    /// Initializes [`ServerState`] from [`ServerConfig`] and optional bound port,
    /// restoring any persisted snapshot from `data_dir` when present.
    pub fn from_config(
        config: &ServerConfig,
        bound_port: Option<u16>,
    ) -> Result<Self, WorkdeckError> {
        let hub = Arc::new(PanelWsHub::new());
        let core = Arc::new(WorkdeckState::new(WorkdeckConfig {
            demo_mode: config.demo,
            data_dir: config.data_dir.clone(),
            live_dispatcher: Some(hub.clone()),
        })?);

        let (snapshot_store, blobs, sessions) = match &config.data_dir {
            Some(dir) => {
                let store = AtomicJsonStore::open(dir).map_err(storage_init_error)?;
                let blob_store = BlobStore::open(dir).map_err(storage_init_error)?;
                let session_auth = SessionAuthority::from_key_file(&dir.join("session.key"))
                    .map_err(storage_init_error)?;
                (
                    Some(Arc::new(store)),
                    Arc::new(blob_store),
                    Arc::new(session_auth),
                )
            }
            None => (
                None,
                Arc::new(BlobStore::in_memory()),
                Arc::new(SessionAuthority::new(SessionSecret::generate())),
            ),
        };

        if let Some(ref store) = snapshot_store {
            if let Some(mut snap) = store
                .load_snapshot::<PersistedWorkspaceSnapshot>()
                .map_err(storage_init_error)?
            {
                let legacy = snap.schema_version == 1;
                if legacy {
                    store
                        .preserve_legacy_snapshot()
                        .map_err(storage_init_error)?;
                }
                let inline = snap.llm_config.api_key.is_some();
                if let Some(key) = snap.llm_config.api_key.as_deref() {
                    snap.llm_binding = Some(
                        store
                            .create_model_binding(&snap.llm_config.base_url, key)
                            .map_err(storage_init_error)?,
                    );
                } else if let Some(id) = snap.llm_binding {
                    snap.llm_config.api_key = store
                        .model_binding(id, &snap.llm_config.base_url)
                        .map_err(storage_init_error)?;
                    if snap.llm_config.api_key.is_none() {
                        snap.llm_binding = None;
                        snap.llm_config.enabled = false;
                    }
                }
                core.install_snapshot(snap, |clean| {
                    if inline || legacy {
                        store.save_snapshot(clean).map_err(storage_init_error)?;
                    }
                    Ok(())
                })?;
            }
        }

        if config.demo {
            ensure_demo_password_hashes(&core)?;
        }

        let authority_anchor = if !config.demo {
            match &config.authority_dir {
                Some(dir) => Some(AuthorityAnchorManager::open(
                    dir,
                    config.data_dir.as_deref(),
                )?),
                None => None,
            }
        } else {
            None
        };

        let mcp = Arc::new(build_mcp_server(Arc::clone(&core))?);
        let personal = personal::PersonalService::new(
            core.clone(),
            snapshot_store.clone(),
            authority_anchor.clone(),
            config.bind_addr.ip().is_loopback() && !config.demo,
        )?;

        Ok(Self {
            core,
            hub,
            realtime: Arc::new(WorkspaceRealtimeHub::new()),
            meetings: Arc::new(MeetingSignalingHub::new()),
            mcp,
            personal,
            authority_anchor,
            snapshot_store,
            blobs,
            sessions,
            auth_rate_limiter: Arc::new(AuthRateLimiter::default()),
            pending_totp: Arc::new(PendingTotpStore::new()),
            pending_oidc: Arc::new(PendingOidcStore::new()),
            pending_email_codes: Arc::new(PendingEmailCodeStore::new()),
            user_sessions: Arc::new(UserSessionRegistry::new()),
            web_dir: config.web_dir.clone(),
            allowed_origins: config.allowed_origins.clone(),
            allow_local_webhooks: config.allow_local_webhooks,
            bound_port: bound_port.or_else(|| {
                let p = config.bind_addr.port();
                (p != 0).then_some(p)
            }),
            started_at: Instant::now(),
            http_requests_total: Arc::new(AtomicU64::new(0)),
            ws_connections_active: Arc::new(AtomicUsize::new(0)),
        })
    }

    /// Atomically persists the complete workspace snapshot to disk when `data_dir` is configured.
    pub fn persist_snapshot(&self) -> Result<(), WorkdeckError> {
        if let Some(ref store) = self.snapshot_store {
            self.core
                .with_snapshot(|snap| store.save_snapshot(&snap).map_err(storage_init_error))?;
        }
        Ok(())
    }

    /// Issues a signed HMAC-SHA256 session token for `user_id` and tracks its `session_id`
    /// in [`UserSessionRegistry`] so password resets immediately revoke all active sessions.
    pub fn issue_session(&self, user_id: &str) -> Result<String, StorageError> {
        let (token, claims) = self.sessions.issue(user_id, SESSION_TTL_SECS)?;
        self.user_sessions.register(user_id, claims.session_id);
        Ok(token)
    }
}

fn storage_init_error(err: StorageError) -> WorkdeckError {
    WorkdeckError::Internal(format!("storage initialization error: {err}"))
}

/// Builds the complete hardened Axum [`Router`] with security-header middleware,
/// auth & persistence endpoints, TOTP 2FA & OIDC SSO, incoming/outgoing webhooks,
/// pluggable LLM Copilot gateway, Prometheus metrics, full office collaboration APIs,
/// external MCP gateway, conference panel operations, and CSWSH-protected WebSockets.
pub fn build_router(state: ServerState) -> Router {
    let file_upload_route = Router::new()
        .route("/api/files", post(api_upload_file))
        .layer(DefaultBodyLimit::max(MAX_FILE_UPLOAD_BODY_BYTES));
    let stream_upload_route = Router::new()
        .route("/api/files/stream", post(api_upload_file_stream))
        .layer(DefaultBodyLimit::max(MAX_STREAM_BLOB_BYTES + 1024));
    let restore_route = Router::new()
        .route("/api/admin/restore", post(api_admin_restore))
        .layer(DefaultBodyLimit::max(MAX_BACKUP_RESTORE_BODY_BYTES));

    Router::new()
        // Static Web Console assets (CSP nonce on HTML; disk -> <exe_dir>/web -> embedded)
        .route("/", get(serve_index))
        .route("/index.html", get(serve_index))
        .route("/styles.css", get(serve_styles))
        .route("/app.js", get(serve_app_js))
        .route("/sw.js", get(serve_sw_js))
        .route("/personal.js", get(serve_personal_js))
        .route("/personal.css", get(serve_personal_css))
        .route("/settings.js", get(serve_settings_js))
        .route("/agent_thread.js", get(serve_agent_thread_js))
        .route("/manifest.webmanifest", get(serve_manifest))
        .route("/icon.svg", get(serve_icon_svg))
        .route("/favicon.ico", get(serve_favicon))
        // Health, Version, OpenAPI 3.1, Prometheus Metrics & Authentication (Session + TOTP 2FA + OIDC SSO)
        .route("/api/health", get(api_health))
        .route("/api/version", get(api_version))
        .route("/api/openapi.json", get(api_openapi_json))
        .route("/metrics", get(api_metrics))
        .route("/api/auth/status", get(api_auth_status))
        .route("/api/auth/setup", post(api_auth_setup))
        .route("/api/auth/login", post(api_auth_login))
        .route(
            "/api/auth/register/request-code",
            post(api_auth_register_request_code),
        )
        .route("/api/auth/register", post(api_auth_register))
        .route(
            "/api/auth/password/request-reset",
            post(api_auth_password_request_reset),
        )
        .route("/api/auth/password/reset", post(api_auth_password_reset))
        .route("/api/auth/password/change", post(api_auth_password_change))
        .route("/api/auth/logout", post(api_auth_logout))
        .route("/api/auth/demo-switch", post(api_auth_demo_switch))
        .route("/api/auth/totp/setup", post(api_totp_setup))
        .route("/api/auth/totp/enable", post(api_totp_enable))
        .route("/api/auth/totp/disable", post(api_totp_disable))
        .route("/api/auth/oidc/start", get(api_oidc_start))
        .route("/api/auth/oidc/callback", get(api_oidc_callback))
        // Workspace Overview, Unified Notifications & Global Search
        .route("/api/workspace/summary", get(api_workspace_summary))
        .route("/api/notifications", get(api_list_notifications))
        .route("/api/search", get(api_search))
        // Organization Directory, Admin Integrations, Backup/Restore & Storage Compaction
        .route(
            "/api/org/departments",
            get(api_list_departments).post(api_create_department),
        )
        .route("/api/org/members", get(api_list_members))
        .route("/api/org/members/{id}/role", patch(api_update_member_role))
        .route(
            "/api/org/members/{id}/active",
            patch(api_update_member_active),
        )
        .route(
            "/api/org/invites",
            get(api_list_invites).post(api_create_invite),
        )
        .route("/api/admin/export", get(api_admin_export))
        .merge(restore_route)
        .route("/api/admin/compact", post(api_admin_compact))
        .route("/api/admin/storage", get(api_admin_storage))
        .route("/api/admin/audit/verify", get(api_admin_audit_verify))
        .route("/api/admin/audit/export", get(api_admin_audit_export))
        .route(
            "/api/admin/sso",
            get(api_admin_get_sso).put(api_admin_put_sso),
        )
        .route(
            "/api/admin/registration",
            get(api_admin_get_registration).put(api_admin_put_registration),
        )
        .route(
            "/api/admin/mail-server",
            get(api_admin_get_mail_server).put(api_admin_put_mail_server),
        )
        .route(
            "/api/admin/mail-server/test",
            post(api_admin_test_mail_server),
        )
        .route(
            "/api/admin/llm",
            get(api_admin_get_llm).put(api_admin_put_llm),
        )
        .route("/api/admin/llm/test", post(api_admin_test_llm))
        // Enterprise Incoming & Outgoing Webhooks (Workdeck / Feishu / DingTalk compatible)
        .route(
            "/api/webhooks/incoming",
            get(api_list_incoming_webhooks).post(api_create_incoming_webhook),
        )
        .route(
            "/api/webhooks/incoming/{id}",
            delete(api_delete_incoming_webhook),
        )
        .route("/api/hooks/in/{token}", post(api_hook_in))
        .route(
            "/api/webhooks/outgoing",
            get(api_list_outgoing_webhooks).post(api_create_outgoing_webhook),
        )
        .route(
            "/api/webhooks/outgoing/{id}",
            delete(api_delete_outgoing_webhook),
        )
        .route(
            "/api/webhooks/outgoing/{id}/test",
            post(api_test_outgoing_webhook),
        )
        // Team Messenger (Channels, DMs, Messages, Cursor Pagination, Threads, Reactions, Edits/Deletes)
        .route(
            "/api/channels",
            get(api_list_channels).post(api_create_channel),
        )
        .route("/api/channels/dm", post(api_create_or_get_dm))
        .route("/api/channels/{id}", patch(api_update_channel))
        .route(
            "/api/messages",
            get(api_list_messages).post(api_post_message),
        )
        .route("/api/messages/{id}/replies", get(api_list_message_replies))
        .route(
            "/api/messages/{id}/reactions",
            post(api_toggle_message_reaction),
        )
        .route("/api/messages/{id}/read", post(api_mark_message_read))
        .route(
            "/api/messages/{id}",
            patch(api_edit_message).delete(api_delete_message),
        )
        // Enterprise Mail (Webmail, Drafts, Inbound Webhook, Mail-to-Task & Channel Forward)
        .route("/api/mail", get(api_list_mail))
        .route("/api/mail/send", post(api_send_mail))
        .route("/api/mail/drafts", post(api_save_mail_draft))
        .route("/api/mail/inbound", post(api_inbound_mail))
        .route(
            "/api/mail/{id}",
            patch(api_update_mail).delete(api_delete_mail),
        )
        .route("/api/mail/{id}/to-task", post(api_mail_to_task))
        .route(
            "/api/mail/{id}/forward-channel",
            post(api_mail_forward_channel),
        )
        // Shared Team Drive (Folders & Content-Addressed Files)
        .route(
            "/api/drive/folders",
            get(api_list_drive_folders).post(api_create_drive_folder),
        )
        .route(
            "/api/drive/folders/{id}",
            patch(api_rename_drive_folder).delete(api_delete_drive_folder),
        )
        .route(
            "/api/drive/files",
            get(api_list_drive_files).post(api_add_drive_file),
        )
        .route(
            "/api/drive/files/{id}",
            patch(api_update_drive_file).delete(api_delete_drive_file),
        )
        // Safe Content-Addressed File Attachments (JSON + Streaming Upload + HTTP Range 206)
        .merge(file_upload_route)
        .merge(stream_upload_route)
        .route("/api/files/{blob_id}", get(api_download_file))
        // Collaborative Docs, Spaces, Comments, Revision History & Backlinks
        .route(
            "/api/docs/spaces",
            get(api_list_doc_spaces).post(api_create_doc_space),
        )
        .route("/api/docs", get(api_list_docs))
        .route("/api/docs/import-markdown", post(api_import_markdown))
        .route("/api/docs/{id}", get(api_get_doc))
        .route("/api/docs/{id}/export", get(api_export_doc_markdown))
        .route("/api/docs/{id}/patch", post(api_patch_doc))
        .route(
            "/api/docs/{id}/comments",
            get(api_list_doc_comments).post(api_add_doc_comment),
        )
        .route("/api/docs/{id}/history", get(api_doc_history))
        .route("/api/graph/backlinks", get(api_backlinks))
        // Kanban Tasks
        .route("/api/tasks", get(api_list_tasks).post(api_create_task))
        .route(
            "/api/tasks/{id}",
            patch(api_update_task).delete(api_delete_task),
        )
        // Multi-Stage OA Approvals
        .route("/api/approvals/templates", get(api_list_approval_templates))
        .route(
            "/api/approvals",
            get(api_list_approvals).post(api_submit_approval),
        )
        .route("/api/approvals/{id}/decide", post(api_decide_approval))
        .route("/api/approvals/{id}/cancel", post(api_cancel_approval))
        // Calendar & Smart Room Booking
        .route("/api/calendar/export.ics", get(api_export_calendar_ics))
        .route(
            "/api/calendar/events",
            get(api_list_calendar_events).post(api_create_calendar_event),
        )
        .route(
            "/api/calendar/events/{id}/rsvp",
            post(api_rsvp_calendar_event),
        )
        .route("/api/calendar/events/{id}/ics", get(api_calendar_event_ics))
        .route(
            "/api/calendar/events/{id}",
            patch(api_update_calendar_event).delete(api_delete_calendar_event),
        )
        // AI Copilot (Deterministic + Pluggable OpenAI-Compatible LLM) & External MCP Gateway
        .route("/api/copilot/status", get(api_copilot_status))
        .route("/api/copilot/chat", post(api_copilot_chat))
        .route("/api/mcp", post(api_mcp_rpc))
        .route("/api/personal", get(personal::desk))
        .route("/api/personal/workflows", get(personal::workflows))
        .route("/api/personal/commands", post(personal::command))
        .route("/api/personal/confirm", post(personal::confirm))
        .route("/api/personal/suggest", post(personal::suggest))
        .route("/api/personal/plan-preview", post(personal::plan_preview))
        .route("/api/personal/source-impact", post(personal::source_impact))
        .route("/api/personal/goal-review", post(personal::goal_review))
        .route("/api/personal/dated-preview", post(personal::dated_preview))
        .route(
            "/api/personal/compare-rounds",
            post(personal::compare_rounds),
        )
        .route(
            "/api/personal/improvement-preview",
            post(personal::improvement_preview),
        )
        .route("/api/personal/magpie", post(personal::discover))
        .route("/api/personal/batch", post(personal::batch))
        // Unified Settings Center & Organization Defaults
        .route("/api/settings", get(personal::settings_get))
        .route(
            "/api/settings/personal",
            post(personal::settings_personal_update),
        )
        .route(
            "/api/settings/org-defaults",
            post(personal::settings_org_defaults_update),
        )
        // Stage 5: Local oMLX Personal Assistant, Proactive Reminders, Daily Briefing & OPC CRM
        .route("/api/personal/omlx/discover", post(personal::omlx_discover))
        .route("/api/personal/omlx/config", post(personal::omlx_config))
        .route("/api/personal/assistant/run", post(personal::assistant_run))
        .route(
            "/api/personal/assistant/action",
            post(personal::assistant_action),
        )
        .route("/api/personal/briefing", get(personal::briefing_get))
        .route(
            "/api/personal/briefing/generate",
            post(personal::briefing_generate),
        )
        .route("/api/personal/reminders", post(personal::reminder_create))
        .route(
            "/api/personal/reminders/{id}",
            patch(personal::reminder_update),
        )
        .route("/api/personal/opc/deals", post(personal::opc_deal_create))
        .route(
            "/api/personal/opc/deals/{id}",
            patch(personal::opc_deal_update),
        )
        .route(
            "/api/personal/opc/cashflow",
            post(personal::opc_cashflow_record),
        )
        .route("/api/personal/opc/summary", get(personal::opc_summary))
        // V4.0 Multi-Turn Streaming Agent Thread Runtime
        .route(
            "/api/personal/agent/threads",
            get(personal::agent_runtime::agent_threads_list)
                .post(personal::agent_runtime::agent_threads_create),
        )
        .route(
            "/api/personal/agent/threads/{id}",
            get(personal::agent_runtime::agent_thread_get)
                .patch(personal::agent_runtime::agent_thread_update)
                .delete(personal::agent_runtime::agent_thread_delete),
        )
        .route(
            "/api/personal/agent/threads/{id}/turns",
            post(personal::agent_runtime::agent_thread_turn),
        )
        .route(
            "/api/personal/agent/threads/{id}/actions/{action_id}/decision",
            post(personal::agent_runtime::agent_thread_action_decision),
        )
        .route(
            "/api/personal/agent/threads/{id}/receipt",
            get(personal::agent_runtime::agent_thread_receipt),
        )
        .route(
            "/api/personal/agent/threads/{id}/replay",
            post(personal::agent_runtime::agent_thread_replay),
        )
        .route(
            "/api/personal/pilot/evidence-pack",
            get(personal::agent_runtime::pilot_evidence_pack_get),
        )
        // Conference Panel Operations, Provisioning Bundle, Cordon L0-L3, Waybook SOPs, Weir OTA
        .route("/api/panels", get(api_list_panels))
        .route(
            "/api/panels/provisioning-bundle",
            post(api_panel_provisioning_bundle),
        )
        .route("/api/actions", get(api_list_actions))
        .route("/api/panels/{id}/invoke", post(api_invoke_panel_action))
        .route("/api/consents", get(api_list_consents))
        .route(
            "/api/consents/{request_id}/resolve",
            post(api_resolve_consent),
        )
        .route("/api/audit", get(api_list_audit))
        .route("/api/audit/verify", get(api_verify_audit))
        .route("/api/sops", get(api_list_sops))
        .route("/api/sops/run", post(api_run_global_sop))
        .route("/api/panels/{id}/sop/run", post(api_run_sop))
        .route("/api/sop/pending", get(api_list_pending_sops))
        .route("/api/sop/runs/{run_id}/resume", post(api_resume_sop))
        // In-App Server, Domain & Mail Infrastructure Operations
        .route(
            "/api/infra/domains",
            get(api_list_infra_domains).post(api_upsert_infra_domain),
        )
        .route("/api/infra/domains/{id}", delete(api_delete_infra_domain))
        .route(
            "/api/infra/domains/{id}/audit",
            post(api_audit_infra_domain),
        )
        .route(
            "/api/infra/domains/{id}/apply-dns",
            post(api_apply_infra_domain_dns),
        )
        .route(
            "/api/infra/domains/{id}/rotate-dkim",
            post(api_rotate_infra_domain_dkim),
        )
        .route(
            "/api/infra/servers",
            get(api_list_infra_servers).post(api_upsert_infra_server),
        )
        .route("/api/infra/servers/{id}", delete(api_delete_infra_server))
        .route(
            "/api/infra/servers/{id}/probe",
            post(api_probe_infra_server),
        )
        .route(
            "/api/infra/servers/{id}/restart-service",
            post(api_restart_infra_server_service),
        )
        .route("/api/infra/invoke", post(api_invoke_infra_action))
        .route("/api/ota/demo-manifest", get(api_ota_demo_manifest))
        .route("/api/ota/verify", post(api_ota_verify))
        // OPC Hardware + Algorithm Operations (Tallier Ledger, BOM/MRP, Serial Lineage)
        .route("/api/ops/overview", get(api_ops_overview))
        .route("/api/ops/bom/import-csv", post(api_ops_import_bom_csv))
        .route("/api/ops/bom/plan-shortages", post(api_ops_plan_shortages))
        .route("/api/ops/stock/receive", post(api_ops_receive_stock))
        .route("/api/ops/ledger/entries", post(api_ops_post_journal))
        .route(
            "/api/ops/projects/{project_id}/pnl",
            get(api_ops_project_pnl),
        )
        // LocalSend v2 Compatible LAN Drop Discovery Hub (Ferry)
        .route("/api/lan-drop/info", get(api_lan_drop_info))
        .route("/api/lan-drop/peers", post(api_lan_drop_register_peer))
        // Real-Time WebSocket Endpoints
        .route("/ws/agent/{panel_id}", get(ws_agent_upgrade))
        .route("/ws/console/{panel_id}", get(ws_console_upgrade))
        .route("/ws/workspace", get(ws_workspace_upgrade))
        .route("/ws/meeting/{meeting_id}", get(ws_meeting_upgrade))
        .layer(middleware::from_fn_with_state(
            state.clone(),
            security_headers_middleware,
        ))
        .with_state(state)
}

/// Binds a TCP listener for `config.bind_addr`, builds the hardened router, and returns the
/// bound [`SocketAddr`], [`Router`], and [`TcpListener`].
pub async fn bind_and_prepare(
    config: ServerConfig,
) -> Result<(SocketAddr, Router, TcpListener), WorkdeckError> {
    let listener = TcpListener::bind(config.bind_addr).await.map_err(|err| {
        WorkdeckError::Internal(format!("failed to bind {}: {err}", config.bind_addr))
    })?;
    let local_addr = listener
        .local_addr()
        .map_err(|err| WorkdeckError::Internal(format!("failed to read local_addr: {err}")))?;
    let state = ServerState::from_config(&config, Some(local_addr.port()))?;
    let router = build_router(state);
    Ok((local_addr, router, listener))
}

/// Scans all owner personal desks for unnotified due reminders, atomically marks them
/// notified, persists the snapshot, and broadcasts `assistant_reminder_due` events via
/// [`WorkspaceRealtimeHub`].
pub fn dispatch_due_personal_reminders(state: &ServerState) -> usize {
    let Ok(claimed) = state.core.claim_due_personal_reminders(Utc::now(), |snap| {
        personal::save(state.snapshot_store.as_deref(), snap)
    }) else {
        return 0;
    };
    let count = claimed.len();
    for (owner, reminder) in claimed {
        state.realtime.broadcast_event(&json!({
            "type": "assistant_reminder_due",
            "owner": owner,
            "reminder": reminder,
        }));
    }
    count
}

fn spawn_reminder_ticker(
    state: ServerState,
    mut shutdown_rx: tokio::sync::watch::Receiver<bool>,
) -> tokio::task::JoinHandle<()> {
    tokio::spawn(async move {
        let mut ticker = tokio::time::interval(std::time::Duration::from_secs(30));
        ticker.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
        loop {
            tokio::select! {
                changed = shutdown_rx.changed() => {
                    if changed.is_err() || *shutdown_rx.borrow() {
                        break;
                    }
                }
                _ = ticker.tick() => {
                    let _ = dispatch_due_personal_reminders(&state);
                }
            }
        }
    })
}

/// Runs the Workdeck HTTP + WebSocket server until `Ctrl-C` or `SIGTERM` graceful shutdown.
pub async fn serve(config: ServerConfig) -> Result<(), WorkdeckError> {
    let listener = TcpListener::bind(config.bind_addr).await.map_err(|err| {
        WorkdeckError::Internal(format!("failed to bind {}: {err}", config.bind_addr))
    })?;
    let local_addr = listener
        .local_addr()
        .map_err(|err| WorkdeckError::Internal(format!("failed to read local_addr: {err}")))?;
    let state = ServerState::from_config(&config, Some(local_addr.port()))?;
    let (reminder_shutdown_tx, reminder_shutdown_rx) = tokio::sync::watch::channel(false);
    let reminder_task = spawn_reminder_ticker(state.clone(), reminder_shutdown_rx);
    let shutdown_state = state.clone();
    let router = build_router(state);
    eprintln!("Workdeck server listening on http://{local_addr}");
    let result = axum::serve(listener, router)
        .with_graceful_shutdown(shutdown_signal())
        .await
        .map_err(|err| WorkdeckError::Internal(format!("server error: {err}")));
    let _ = reminder_shutdown_tx.send(true);
    let _ = reminder_task.await;
    shutdown_state.personal.stop_all();
    result
}

async fn shutdown_signal() {
    let ctrl_c = async {
        let _ = tokio::signal::ctrl_c().await;
    };

    #[cfg(unix)]
    let terminate = async {
        match tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate()) {
            Ok(mut stream) => {
                let _ = stream.recv().await;
            }
            Err(_) => std::future::pending::<()>().await,
        }
    };

    #[cfg(not(unix))]
    let terminate = std::future::pending::<()>();

    tokio::select! {
        () = ctrl_c => {}
        () = terminate => {}
    }
}

/// Security-header & request-counter middleware applied to EVERY HTTP response
/// (Modern Web Guidance & AGENTS.md III.3).
async fn security_headers_middleware(
    State(state): State<ServerState>,
    req: Request<Body>,
    next: Next,
) -> Response {
    state.http_requests_total.fetch_add(1, Ordering::Relaxed);
    let is_https = is_https_request(req.headers());
    let mut resp = next.run(req).await;
    let headers = resp.headers_mut();
    headers.insert(
        header::X_CONTENT_TYPE_OPTIONS,
        HeaderValue::from_static("nosniff"),
    );
    headers.insert(header::X_FRAME_OPTIONS, HeaderValue::from_static("DENY"));
    headers.insert(
        header::REFERRER_POLICY,
        HeaderValue::from_static("strict-origin-when-cross-origin"),
    );
    headers.insert(
        HeaderName::from_static("cross-origin-opener-policy"),
        HeaderValue::from_static("same-origin-allow-popups"),
    );
    headers.insert(
        HeaderName::from_static("cross-origin-resource-policy"),
        HeaderValue::from_static("same-origin"),
    );
    headers.insert(
        HeaderName::from_static("permissions-policy"),
        HeaderValue::from_static(
            "camera=(self), microphone=(self), display-capture=(self), geolocation=()",
        ),
    );
    if is_https {
        headers.insert(
            header::STRICT_TRANSPORT_SECURITY,
            HeaderValue::from_static("max-age=31536000; includeSubDomains"),
        );
    }
    resp
}

fn generate_csp_nonce() -> String {
    let mut raw = [0u8; 16];
    rand::rngs::OsRng.fill_bytes(&mut raw);
    BASE64.encode(raw)
}

fn exe_web_asset_path(filename: &str) -> Option<PathBuf> {
    std::env::current_exe()
        .ok()
        .and_then(|exe| exe.parent().map(|dir| dir.join("web").join(filename)))
}

async fn resolve_web_asset_source(state: &ServerState) -> &'static str {
    let primary = state.web_dir.join("index.html");
    if tokio::fs::metadata(&primary)
        .await
        .is_ok_and(|m| m.is_file())
    {
        return "disk";
    }
    if let Some(exe_path) = exe_web_asset_path("index.html") {
        if tokio::fs::metadata(&exe_path)
            .await
            .is_ok_and(|m| m.is_file())
        {
            return "disk";
        }
    }
    "embedded"
}

async fn resolve_index_template(state: &ServerState) -> String {
    if let Ok(content) = tokio::fs::read_to_string(state.web_dir.join("index.html")).await {
        return content;
    }
    if let Some(exe_path) = exe_web_asset_path("index.html") {
        if let Ok(content) = tokio::fs::read_to_string(exe_path).await {
            return content;
        }
    }
    EMBEDDED_INDEX_HTML.to_string()
}

async fn resolve_static_bytes(
    state: &ServerState,
    filename: &str,
    embedded: &'static [u8],
) -> Vec<u8> {
    if let Ok(bytes) = tokio::fs::read(state.web_dir.join(filename)).await {
        return bytes;
    }
    if let Some(exe_path) = exe_web_asset_path(filename) {
        if let Ok(bytes) = tokio::fs::read(exe_path).await {
            return bytes;
        }
    }
    embedded.to_vec()
}

fn compute_asset_etag(bytes: &[u8]) -> String {
    let digest = Sha256::digest(bytes);
    let prefix = hex::encode(&digest[..12]);
    format!("\"{prefix}\"")
}

fn strip_weak_etag_prefix(tag: &str) -> &str {
    let trimmed = tag.trim();
    trimmed.strip_prefix("W/").unwrap_or(trimmed).trim()
}

fn if_none_match_matches(headers: &HeaderMap, etag: &str) -> bool {
    let target = strip_weak_etag_prefix(etag);
    for raw in headers.get_all(header::IF_NONE_MATCH) {
        let Ok(value) = raw.to_str() else {
            continue;
        };
        for candidate in value.split(',') {
            let trimmed = candidate.trim();
            if trimmed == "*" || strip_weak_etag_prefix(trimmed) == target {
                return true;
            }
        }
    }
    false
}

async fn serve_index(State(state): State<ServerState>) -> Response {
    let nonce = generate_csp_nonce();
    let template = resolve_index_template(&state).await;
    let rendered = template.replace("{{CSP_NONCE}}", &nonce);

    let csp = format!(
        "default-src 'self'; script-src 'nonce-{nonce}' 'strict-dynamic'; style-src 'self'; img-src 'self' data: blob:; media-src 'self' blob:; connect-src 'self' ws: wss:; object-src 'none'; base-uri 'none'; frame-ancestors 'none'; form-action 'self'"
    );

    let mut resp = (StatusCode::OK, rendered).into_response();
    let headers = resp.headers_mut();
    headers.insert(
        header::CONTENT_TYPE,
        HeaderValue::from_static("text/html; charset=utf-8"),
    );
    headers.insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    if let Ok(val) = HeaderValue::from_str(&csp) {
        headers.insert(header::CONTENT_SECURITY_POLICY, val);
    }
    resp
}

async fn serve_styles(State(state): State<ServerState>, headers: HeaderMap) -> Response {
    serve_static_asset(
        &state,
        &headers,
        "styles.css",
        "text/css; charset=utf-8",
        EMBEDDED_STYLES_CSS,
    )
    .await
}

async fn serve_app_js(State(state): State<ServerState>, headers: HeaderMap) -> Response {
    serve_static_asset(
        &state,
        &headers,
        "app.js",
        "application/javascript; charset=utf-8",
        EMBEDDED_APP_JS,
    )
    .await
}

async fn serve_sw_js(State(state): State<ServerState>, headers: HeaderMap) -> Response {
    let bytes = resolve_static_bytes(&state, "sw.js", EMBEDDED_SW_JS).await;
    let etag = compute_asset_etag(&bytes);
    let cache_control = HeaderValue::from_static("no-cache");
    let sw_allowed = HeaderName::from_static("service-worker-allowed");
    let sw_scope = HeaderValue::from_static("/");

    if if_none_match_matches(&headers, &etag) {
        let mut resp = StatusCode::NOT_MODIFIED.into_response();
        let resp_headers = resp.headers_mut();
        resp_headers.insert(header::CACHE_CONTROL, cache_control);
        resp_headers.insert(sw_allowed, sw_scope);
        if let Ok(val) = HeaderValue::from_str(&etag) {
            resp_headers.insert(header::ETAG, val);
        }
        return resp;
    }

    let mut resp = (StatusCode::OK, bytes).into_response();
    let resp_headers = resp.headers_mut();
    resp_headers.insert(
        header::CONTENT_TYPE,
        HeaderValue::from_static("application/javascript; charset=utf-8"),
    );
    resp_headers.insert(header::CACHE_CONTROL, cache_control);
    resp_headers.insert(sw_allowed, sw_scope);
    if let Ok(val) = HeaderValue::from_str(&etag) {
        resp_headers.insert(header::ETAG, val);
    }
    resp
}

async fn serve_personal_js(State(state): State<ServerState>, headers: HeaderMap) -> Response {
    serve_static_asset(
        &state,
        &headers,
        "personal.js",
        "application/javascript; charset=utf-8",
        include_bytes!(concat!(env!("OUT_DIR"), "/web/personal.js")),
    )
    .await
}
async fn serve_personal_css(State(state): State<ServerState>, headers: HeaderMap) -> Response {
    serve_static_asset(
        &state,
        &headers,
        "personal.css",
        "text/css; charset=utf-8",
        include_bytes!(concat!(env!("OUT_DIR"), "/web/personal.css")),
    )
    .await
}

async fn serve_settings_js(State(state): State<ServerState>, headers: HeaderMap) -> Response {
    serve_static_asset(
        &state,
        &headers,
        "settings.js",
        "application/javascript; charset=utf-8",
        EMBEDDED_SETTINGS_JS,
    )
    .await
}

async fn serve_agent_thread_js(State(state): State<ServerState>, headers: HeaderMap) -> Response {
    serve_static_asset(
        &state,
        &headers,
        "agent_thread.js",
        "application/javascript; charset=utf-8",
        EMBEDDED_AGENT_THREAD_JS,
    )
    .await
}

async fn serve_manifest(State(state): State<ServerState>, headers: HeaderMap) -> Response {
    serve_static_asset(
        &state,
        &headers,
        "manifest.webmanifest",
        "application/manifest+json; charset=utf-8",
        EMBEDDED_MANIFEST_WEBMANIFEST,
    )
    .await
}

async fn serve_icon_svg(State(state): State<ServerState>, headers: HeaderMap) -> Response {
    serve_static_asset(
        &state,
        &headers,
        "icon.svg",
        "image/svg+xml; charset=utf-8",
        EMBEDDED_ICON_SVG,
    )
    .await
}

async fn serve_favicon(State(state): State<ServerState>, headers: HeaderMap) -> Response {
    serve_static_asset(
        &state,
        &headers,
        "icon.svg",
        "image/svg+xml; charset=utf-8",
        EMBEDDED_ICON_SVG,
    )
    .await
}

async fn serve_static_asset(
    state: &ServerState,
    req_headers: &HeaderMap,
    filename: &str,
    content_type: &'static str,
    embedded: &'static [u8],
) -> Response {
    let bytes = resolve_static_bytes(state, filename, embedded).await;
    let etag = compute_asset_etag(&bytes);
    let cache_control = HeaderValue::from_static("public, max-age=300");

    if if_none_match_matches(req_headers, &etag) {
        let mut resp = StatusCode::NOT_MODIFIED.into_response();
        resp.headers_mut()
            .insert(header::CACHE_CONTROL, cache_control);
        if let Ok(val) = HeaderValue::from_str(&etag) {
            resp.headers_mut().insert(header::ETAG, val);
        }
        return resp;
    }

    let mut resp = (StatusCode::OK, bytes).into_response();
    let headers = resp.headers_mut();
    headers.insert(header::CONTENT_TYPE, HeaderValue::from_static(content_type));
    headers.insert(header::CACHE_CONTROL, cache_control);
    if let Ok(val) = HeaderValue::from_str(&etag) {
        headers.insert(header::ETAG, val);
    }
    resp
}

// ---------------------------------------------------------------------------
// Error & Auth Helpers
// ---------------------------------------------------------------------------

#[derive(Debug, Serialize)]
struct ApiErrorBody {
    code: &'static str,
    error: String,
}

fn api_error(status: StatusCode, code: &'static str, message: impl Into<String>) -> Response {
    (
        status,
        Json(ApiErrorBody {
            code,
            error: message.into(),
        }),
    )
        .into_response()
}

fn require_auth(state: &ServerState, headers: &HeaderMap) -> Result<AuthenticatedUser, Response> {
    resolve_auth_with_registry(
        &state.core,
        &state.sessions,
        Some(&state.user_sessions),
        headers,
    )
    .map_err(|failure| api_error(StatusCode::UNAUTHORIZED, "unauthorized", failure.message()))
}

fn require_admin(auth: &AuthenticatedUser) -> Result<(), Response> {
    if auth.is_admin_or_owner() {
        Ok(())
    } else {
        Err(api_error(
            StatusCode::FORBIDDEN,
            "admin_required",
            "administrator or owner role is required for this operation",
        ))
    }
}

fn require_operator_or_admin(auth: &AuthenticatedUser) -> Result<(), Response> {
    if auth.user.active
        && matches!(
            auth.user.role,
            UserRole::Owner | UserRole::Admin | UserRole::Operator
        )
    {
        Ok(())
    } else {
        Err(api_error(
            StatusCode::FORBIDDEN,
            "operator_or_admin_required",
            "owner, administrator, or operator role is required for this operation",
        ))
    }
}

fn require_scope(auth: &AuthenticatedUser, scope: &'static str) -> Result<(), Response> {
    if auth.has_scope(scope) {
        Ok(())
    } else {
        Err(api_error(
            StatusCode::FORBIDDEN,
            "insufficient_scopes",
            format!("missing required scope '{scope}'"),
        ))
    }
}

fn map_storage_error(err: StorageError) -> Response {
    match err {
        StorageError::BlobTooLarge { size, max } => api_error(
            StatusCode::PAYLOAD_TOO_LARGE,
            "blob_too_large",
            format!("blob size {size} bytes exceeds maximum allowed {max} bytes"),
        ),
        StorageError::BlobNotFound(msg) => api_error(StatusCode::NOT_FOUND, "blob_not_found", msg),
        StorageError::InvalidIdentifier(msg) => {
            api_error(StatusCode::BAD_REQUEST, "invalid_identifier", msg)
        }
        StorageError::InvalidCredential(msg) => {
            api_error(StatusCode::BAD_REQUEST, "invalid_credential", msg)
        }
        StorageError::SessionExpired => api_error(
            StatusCode::UNAUTHORIZED,
            "session_expired",
            "session expired",
        ),
        StorageError::SessionInvalid(msg) => {
            api_error(StatusCode::UNAUTHORIZED, "session_invalid", msg)
        }
        other => api_error(
            StatusCode::INTERNAL_SERVER_ERROR,
            "storage_error",
            other.to_string(),
        ),
    }
}

fn map_workdeck_error(err: WorkdeckError) -> Response {
    match err {
        WorkdeckError::NotFound(msg) => api_error(StatusCode::NOT_FOUND, "not_found", msg),
        WorkdeckError::InvalidInput(msg) => {
            api_error(StatusCode::BAD_REQUEST, "invalid_input", msg)
        }
        WorkdeckError::Conflict(msg) => api_error(StatusCode::CONFLICT, "conflict", msg),
        WorkdeckError::RoomBookingConflict(msg) => {
            api_error(StatusCode::CONFLICT, "room_booking_conflict", msg)
        }
        WorkdeckError::Forbidden(msg) => api_error(StatusCode::FORBIDDEN, "forbidden", msg),
        WorkdeckError::Unauthorized(msg) => {
            api_error(StatusCode::UNAUTHORIZED, "unauthorized", msg)
        }
        WorkdeckError::Schema(schema_err) => match *schema_err {
            SchemaError::DocumentNotFound(msg) => {
                api_error(StatusCode::NOT_FOUND, "document_not_found", msg)
            }
            SchemaError::RevisionConflict { expected, actual } => api_error(
                StatusCode::CONFLICT,
                "revision_conflict",
                format!("revision conflict: expected {expected}, actual {actual}"),
            ),
            other => api_error(StatusCode::BAD_REQUEST, "schema_error", other.to_string()),
        },
        WorkdeckError::Bridge(bridge_err) => match *bridge_err {
            BridgeError::ConsentNotFound(id) => {
                api_error(StatusCode::NOT_FOUND, "consent_not_found", id.to_string())
            }
            BridgeError::ConsentExpired(id) => {
                api_error(StatusCode::GONE, "consent_expired", id.to_string())
            }
            BridgeError::ApproverMismatch { expected, actual } => api_error(
                StatusCode::FORBIDDEN,
                "approver_mismatch",
                format!("approver '{actual}' does not match principal '{expected}'"),
            ),
            BridgeError::Cordon(cordon_err) => map_cordon_error(cordon_err),
            other => api_error(StatusCode::BAD_REQUEST, "bridge_error", other.to_string()),
        },
        WorkdeckError::Cordon(cordon_err) => map_cordon_error(*cordon_err),
        other => api_error(StatusCode::BAD_REQUEST, "domain_error", other.to_string()),
    }
}

fn map_cordon_error(err: CordonError) -> Response {
    match err {
        CordonError::ActionNotFound(name) => api_error(
            StatusCode::NOT_FOUND,
            "action_not_found",
            format!("action '{name}' not found"),
        ),
        CordonError::ForbiddenAction(name) => api_error(
            StatusCode::FORBIDDEN,
            "forbidden_action",
            format!("action '{name}' is permanently forbidden at L3"),
        ),
        CordonError::InsufficientScopes { action, required } => api_error(
            StatusCode::FORBIDDEN,
            "insufficient_scopes",
            format!("action '{action}' requires scopes {required:?}"),
        ),
        CordonError::InvalidParams(msg) => {
            api_error(StatusCode::BAD_REQUEST, "invalid_params", msg)
        }
        CordonError::ExecutionFailed(msg) => {
            api_error(StatusCode::UNPROCESSABLE_ENTITY, "execution_failed", msg)
        }
        other => api_error(StatusCode::BAD_REQUEST, "cordon_error", other.to_string()),
    }
}

fn attach_session_cookie_response(
    status: StatusCode,
    body: Value,
    token: &str,
    req_headers: &HeaderMap,
) -> Response {
    let mut resp = (status, Json(body)).into_response();
    let cookie = build_session_set_cookie(token, req_headers);
    if let Ok(val) = HeaderValue::from_str(&cookie) {
        resp.headers_mut().insert(header::SET_COOKIE, val);
    }
    resp.headers_mut()
        .insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    resp
}

fn check_auth_rate_limit(
    state: &ServerState,
    headers: &HeaderMap,
    route_bucket: &str,
) -> Result<(), Response> {
    let key = auth_rate_limit_key(headers, route_bucket);
    if let Err(retry_after_secs) = state.auth_rate_limiter.check(&key) {
        let mut resp = (
            StatusCode::TOO_MANY_REQUESTS,
            Json(json!({
                "error": "rate_limited",
                "message": "Too many authentication attempts. Please retry later.",
                "retry_after_secs": retry_after_secs,
            })),
        )
            .into_response();
        if let Ok(val) = HeaderValue::from_str(&retry_after_secs.to_string()) {
            resp.headers_mut().insert(header::RETRY_AFTER, val);
        }
        resp.headers_mut()
            .insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
        return Err(resp);
    }
    Ok(())
}

// ---------------------------------------------------------------------------
// Health, Version & Authentication Endpoints
// ---------------------------------------------------------------------------

async fn api_health(State(state): State<ServerState>) -> impl IntoResponse {
    Json(json!({
        "status": "ok",
        "service": "workdeck-server",
        "version": env!("CARGO_PKG_VERSION"),
        "demo": state.core.is_demo(),
        "timestamp": Utc::now(),
    }))
}

async fn api_version(State(state): State<ServerState>) -> Response {
    let web_asset_source = resolve_web_asset_source(&state).await;
    let mut resp = Json(json!({
        "name": "workdeck-server",
        "version": env!("CARGO_PKG_VERSION"),
        "schema_version": WORKSPACE_SCHEMA_VERSION,
        "wire_protocol_version": WIRE_PROTOCOL_VERSION,
        "demo": state.core.is_demo(),
        "persistent": state.snapshot_store.is_some(),
        "authority_anchor_configured": state.authority_anchor.is_some(),
        "web_asset_source": web_asset_source,
        "uptime_secs": state.started_at.elapsed().as_secs(),
    }))
    .into_response();
    resp.headers_mut()
        .insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    resp
}

async fn api_openapi_json() -> Response {
    let mut resp = Json(openapi::openapi_document()).into_response();
    resp.headers_mut().insert(
        header::CACHE_CONTROL,
        HeaderValue::from_static("public, max-age=300"),
    );
    resp
}

async fn api_metrics(State(state): State<ServerState>) -> Response {
    let snapshot = match state.core.metrics_snapshot() {
        Ok(m) => m,
        Err(err) => return map_workdeck_error(err),
    };
    let mut body = snapshot.to_prometheus_text();
    let uptime = state.started_at.elapsed().as_secs();
    let http_reqs = state.http_requests_total.load(Ordering::Relaxed);
    let ws_active = state.ws_connections_active.load(Ordering::Relaxed);
    body.push_str(&format!(
        "# HELP workdeck_uptime_seconds Server process uptime in seconds.\n\
         # TYPE workdeck_uptime_seconds gauge\n\
         workdeck_uptime_seconds {uptime}\n\
         # HELP workdeck_http_requests_total Total HTTP requests handled by workdeck-server.\n\
         # TYPE workdeck_http_requests_total counter\n\
         workdeck_http_requests_total {http_reqs}\n\
         # HELP workdeck_ws_connections_active Currently active WebSocket connections.\n\
         # TYPE workdeck_ws_connections_active gauge\n\
         workdeck_ws_connections_active {ws_active}\n"
    ));

    let mut resp = (StatusCode::OK, body).into_response();
    resp.headers_mut().insert(
        header::CONTENT_TYPE,
        HeaderValue::from_static("text/plain; version=0.0.4; charset=utf-8"),
    );
    resp.headers_mut()
        .insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    resp
}

async fn api_auth_status(State(state): State<ServerState>, headers: HeaderMap) -> Response {
    let initialized = match state.core.is_initialized() {
        Ok(v) => v,
        Err(err) => return map_workdeck_error(err),
    };
    let organization_name = match state.core.organization_name() {
        Ok(v) => v,
        Err(err) => return map_workdeck_error(err),
    };
    let oidc = match state.core.public_oidc_config() {
        Ok(v) => v,
        Err(err) => return map_workdeck_error(err),
    };
    let reg_policy = match state.core.registration_policy() {
        Ok(v) => v,
        Err(err) => return map_workdeck_error(err),
    };
    let demo = state.core.is_demo();
    let auth = resolve_auth_with_registry(
        &state.core,
        &state.sessions,
        Some(&state.user_sessions),
        &headers,
    )
    .ok();
    let user: Option<PublicUserView> = auth.as_ref().map(|a| a.user.to_public_view());
    let demo_users: Vec<PublicUserView> = if demo {
        state
            .core
            .list_users()
            .unwrap_or_default()
            .into_iter()
            .filter(|u| u.active)
            .collect()
    } else {
        Vec::new()
    };

    let mut resp = Json(json!({
        "initialized": initialized,
        "demo": demo,
        "organization_name": organization_name,
        "authenticated": user.is_some(),
        "personal": user.as_ref().is_some_and(|u|state.core.prefer_personal(&u.id).unwrap_or(false)),
        "user": user,
        "demo_users": demo_users,
        "oidc_enabled": oidc.enabled,
        "oidc_display_name": oidc.display_name,
        "registration_mode": reg_policy.mode,
        "allowed_domains": reg_policy.allowed_domains,
        "require_email_verification": reg_policy.require_email_verification,
    }))
    .into_response();
    resp.headers_mut()
        .insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    resp
}

#[derive(Debug, Deserialize)]
struct AuthSetupRequest {
    #[serde(default)]
    personal: bool,
    #[serde(default)]
    organization_name: String,
    email: String,
    display_name: String,
    password: String,
}

async fn api_auth_setup(
    State(state): State<ServerState>,
    headers: HeaderMap,
    Json(req): Json<AuthSetupRequest>,
) -> Response {
    if let Err(resp) = check_auth_rate_limit(&state, &headers, "auth_setup") {
        return resp;
    }

    match state.core.is_initialized() {
        Ok(true) => {
            return api_error(
                StatusCode::CONFLICT,
                "already_initialized",
                "organization has already been initialized",
            );
        }
        Ok(false) => {}
        Err(err) => return map_workdeck_error(err),
    }

    let password_hash = match PasswordHasher::hash_password(&req.password) {
        Ok(h) => h,
        Err(err) => return map_storage_error(err),
    };

    let owner = match state.core.bootstrap_with_preferences(
        if req.personal && req.organization_name.trim().is_empty() {
            req.display_name.clone()
        } else {
            req.organization_name
        },
        req.email,
        req.display_name,
        password_hash,
        req.personal,
        |snap| personal::save(state.snapshot_store.as_deref(), snap),
    ) {
        Ok(owner) => owner,
        Err(e) => return map_workdeck_error(e),
    };

    let token = match state.issue_session(&owner.id) {
        Ok(t) => t,
        Err(err) => return map_storage_error(err),
    };

    let org_name = state.core.organization_name().unwrap_or_default();
    attach_session_cookie_response(
        StatusCode::CREATED,
        json!({
            "organization_name": org_name,
            "user": owner.to_public_view(),
        }),
        &token,
        &headers,
    )
}

#[derive(Debug, Deserialize)]
struct AuthLoginRequest {
    email: String,
    password: String,
    #[serde(default)]
    totp_code: Option<String>,
}

async fn api_auth_login(
    State(state): State<ServerState>,
    headers: HeaderMap,
    Json(req): Json<AuthLoginRequest>,
) -> Response {
    if let Err(resp) = check_auth_rate_limit(&state, &headers, "auth_login") {
        return resp;
    }

    let email_trimmed = req.email.trim();
    if email_trimmed.is_empty() || req.password.is_empty() {
        return api_error(
            StatusCode::UNAUTHORIZED,
            "invalid_credentials",
            "invalid email or password",
        );
    }

    let user = match state.core.find_user_by_email(email_trimmed) {
        Ok(Some(u)) if u.active => u,
        Ok(_) => {
            return api_error(
                StatusCode::UNAUTHORIZED,
                "invalid_credentials",
                "invalid email or password",
            );
        }
        Err(err) => return map_workdeck_error(err),
    };

    let verified =
        PasswordHasher::verify_password(&req.password, &user.password_hash).unwrap_or(false);
    if !verified {
        return api_error(
            StatusCode::UNAUTHORIZED,
            "invalid_credentials",
            "invalid email or password",
        );
    }

    if user.totp_enabled {
        let code_opt = req
            .totp_code
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty());
        let Some(code) = code_opt else {
            let mut resp = (
                StatusCode::UNAUTHORIZED,
                Json(json!({
                    "error": "totp_required",
                    "totp_required": true,
                    "message": "Two-factor authentication code required.",
                })),
            )
                .into_response();
            resp.headers_mut()
                .insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
            return resp;
        };

        let now_secs = u64::try_from(Utc::now().timestamp()).unwrap_or(0);
        let totp_ok = user
            .totp_secret_b32
            .as_deref()
            .and_then(|b32| TotpSecret::from_base32(b32).ok())
            .is_some_and(|secret| verify_totp_code(&secret, code, now_secs, 1));

        if !totp_ok {
            let mut remaining = user.totp_recovery_hashes.clone();
            if verify_and_consume_recovery_code(&mut remaining, code) {
                if let Err(err) = state.core.consume_user_recovery_hash(&user.id, remaining) {
                    return map_workdeck_error(err);
                }
                if let Err(err) = state.persist_snapshot() {
                    return map_workdeck_error(err);
                }
            } else {
                return api_error(
                    StatusCode::UNAUTHORIZED,
                    "invalid_totp_code",
                    "invalid two-factor authentication or recovery code",
                );
            }
        }
    }

    let token = match state.issue_session(&user.id) {
        Ok(t) => t,
        Err(err) => return map_storage_error(err),
    };

    attach_session_cookie_response(
        StatusCode::OK,
        json!({ "user": user.to_public_view() }),
        &token,
        &headers,
    )
}

fn is_placeholder_example_host(host: &str) -> bool {
    let lower = host.trim().trim_end_matches('.').to_ascii_lowercase();
    matches!(
        lower.as_str(),
        "example.com" | "example.org" | "example.net"
    ) || lower.ends_with(".example.com")
        || lower.ends_with(".example.org")
        || lower.ends_with(".example.net")
}

fn validate_password_length_before_consume(password: &str) -> Result<(), Response> {
    if password.contains('\0') {
        return Err(api_error(
            StatusCode::BAD_REQUEST,
            "invalid_credential",
            "password must not contain NUL bytes",
        ));
    }
    let len = password.chars().count();
    if len < MIN_PASSWORD_CHARS {
        return Err(api_error(
            StatusCode::BAD_REQUEST,
            "invalid_credential",
            format!("password must be at least {MIN_PASSWORD_CHARS} characters"),
        ));
    }
    if len > 256 {
        return Err(api_error(
            StatusCode::BAD_REQUEST,
            "invalid_credential",
            "password must not exceed 256 characters",
        ));
    }
    Ok(())
}

async fn dispatch_auth_code_email(
    state: &ServerState,
    recipient_user_id: Option<&str>,
    recipient_email: &str,
    subject: &str,
    body: &str,
) -> Result<&'static str, Response> {
    let mail_cfg = match state.core.mail_server_config() {
        Ok(c) => c,
        Err(err) => return Err(map_workdeck_error(err)),
    };

    let should_try_smtp = mail_cfg.mode != MailServerMode::InternalOnly
        && !(state.core.is_demo() && is_placeholder_example_host(&mail_cfg.smtp_host));

    let delivery_mode = if should_try_smtp {
        match send_smtp_email(
            &mail_cfg,
            &[recipient_email.to_string()],
            subject,
            body,
            None,
        )
        .await
        {
            Ok(_) => {
                let _ = state.core.record_mail_delivery_result(true, None);
                "smtp"
            }
            Err(err) => {
                let _ = state
                    .core
                    .record_mail_delivery_result(false, Some(err.clone()));
                if state.core.is_demo() {
                    let _ = state.core.deliver_system_mail(
                        recipient_user_id,
                        &mail_cfg.from_address,
                        recipient_email,
                        subject,
                        body,
                        None,
                    );
                    "system_outbox"
                } else {
                    let _ = state.persist_snapshot();
                    return Err(api_error(
                        StatusCode::BAD_GATEWAY,
                        "smtp_delivery_failed",
                        format!("failed to dispatch verification email via SMTP: {err}"),
                    ));
                }
            }
        }
    } else {
        let _ = state.core.deliver_system_mail(
            recipient_user_id,
            &mail_cfg.from_address,
            recipient_email,
            subject,
            body,
            None,
        );
        "system_outbox"
    };

    let _ = state.persist_snapshot();
    Ok(delivery_mode)
}

#[derive(Debug, Deserialize)]
struct RequestEmailCodeBody {
    email: String,
}

#[derive(Debug, Serialize)]
struct RequestRegCodeResponse {
    sent: bool,
    delivery_mode: &'static str,
    #[serde(skip_serializing_if = "Option::is_none")]
    demo_code: Option<String>,
}

async fn api_auth_register_request_code(
    State(state): State<ServerState>,
    headers: HeaderMap,
    Json(req): Json<RequestEmailCodeBody>,
) -> Response {
    if let Err(resp) = check_auth_rate_limit(&state, &headers, "reg_code") {
        return resp;
    }

    let email = match validate_email_address(&req.email) {
        Ok(e) => e,
        Err(err) => return map_workdeck_error(err),
    };

    let policy = match state.core.registration_policy() {
        Ok(p) => p,
        Err(err) => return map_workdeck_error(err),
    };
    if let Err(err) = check_email_allowed_for_self_registration(&policy, &email) {
        return map_workdeck_error(err);
    }

    match state.core.find_user_by_email(&email) {
        Ok(Some(_)) => {
            return api_error(
                StatusCode::CONFLICT,
                "email_already_registered",
                "an account with this email address already exists",
            );
        }
        Ok(None) => {}
        Err(err) => return map_workdeck_error(err),
    }

    let code = state
        .pending_email_codes
        .issue(EmailCodePurpose::Registration, &email);
    let subject = "Workdeck Email Verification Code";
    let body = format!(
        "Your Workdeck account registration verification code is: {code}\n\nThis code expires in 15 minutes."
    );

    let delivery_mode = match dispatch_auth_code_email(&state, None, &email, subject, &body).await {
        Ok(mode) => mode,
        Err(resp) => return resp,
    };

    let demo_code = if state.core.is_demo() {
        Some(code)
    } else {
        None
    };

    let mut resp = (
        StatusCode::OK,
        Json(RequestRegCodeResponse {
            sent: true,
            delivery_mode,
            demo_code,
        }),
    )
        .into_response();
    resp.headers_mut()
        .insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    resp
}

#[derive(Debug, Deserialize)]
struct AuthRegisterRequest {
    #[serde(default, alias = "invite_code")]
    invite_token: Option<String>,
    #[serde(default)]
    verification_code: Option<String>,
    email: String,
    display_name: String,
    #[serde(default)]
    title: Option<String>,
    password: String,
}

async fn api_auth_register(
    State(state): State<ServerState>,
    headers: HeaderMap,
    Json(req): Json<AuthRegisterRequest>,
) -> Response {
    if let Err(resp) = check_auth_rate_limit(&state, &headers, "auth_register") {
        return resp;
    }

    let invite_trimmed = req
        .invite_token
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty());

    if let Some(code_trimmed) = invite_trimmed {
        // Validate invite existence and usability BEFORE performing PBKDF2 hashing.
        let invites = match state.core.list_invites() {
            Ok(v) => v,
            Err(err) => return map_workdeck_error(err),
        };
        let Some(invite) = invites.iter().find(|i| i.code == code_trimmed) else {
            return api_error(
                StatusCode::NOT_FOUND,
                "invite_not_found",
                "invitation code not found",
            );
        };
        if !invite.is_valid_at(Utc::now()) {
            return api_error(
                StatusCode::FORBIDDEN,
                "invite_expired",
                "invitation code is expired or has reached its maximum uses",
            );
        }

        let password_hash = match PasswordHasher::hash_password(&req.password) {
            Ok(h) => h,
            Err(err) => return map_storage_error(err),
        };

        let title = req
            .title
            .map(|t| t.trim().to_string())
            .filter(|t| !t.is_empty())
            .unwrap_or_else(|| "Workspace Member".to_string());

        let user = match state.core.redeem_invite(
            code_trimmed,
            req.email,
            req.display_name,
            title,
            password_hash,
        ) {
            Ok(u) => u,
            Err(err) => return map_workdeck_error(err),
        };

        if let Err(err) = state.persist_snapshot() {
            return map_workdeck_error(err);
        }

        let token = match state.issue_session(&user.id) {
            Ok(t) => t,
            Err(err) => return map_storage_error(err),
        };

        return attach_session_cookie_response(
            StatusCode::CREATED,
            json!({ "user": user.to_public_view() }),
            &token,
            &headers,
        );
    }

    // Self-registration flow governed by RegistrationPolicyConfig (DomainAllowlist or Open).
    let policy = match state.core.registration_policy() {
        Ok(p) => p,
        Err(err) => return map_workdeck_error(err),
    };
    let email = match validate_email_address(&req.email) {
        Ok(e) => e,
        Err(err) => return map_workdeck_error(err),
    };
    if let Err(err) = check_email_allowed_for_self_registration(&policy, &email) {
        return map_workdeck_error(err);
    }

    if let Err(resp) = validate_password_length_before_consume(&req.password) {
        return resp;
    }

    match state.core.find_user_by_email(&email) {
        Ok(Some(_)) => {
            return api_error(
                StatusCode::CONFLICT,
                "email_already_registered",
                "an account with this email address already exists",
            );
        }
        Ok(None) => {}
        Err(err) => return map_workdeck_error(err),
    }

    if policy.require_email_verification {
        let Some(code) = req
            .verification_code
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        else {
            return api_error(
                StatusCode::BAD_REQUEST,
                "verification_code_required",
                "a 6-digit email verification_code is required to complete self-registration",
            );
        };

        match state.pending_email_codes.verify_and_consume(
            EmailCodePurpose::Registration,
            &email,
            code,
        ) {
            EmailCodeVerifyOutcome::Verified => {}
            EmailCodeVerifyOutcome::MissingOrExpired => {
                return api_error(
                    StatusCode::BAD_REQUEST,
                    "verification_code_expired",
                    "verification code is missing or expired; request a new code",
                );
            }
            EmailCodeVerifyOutcome::InvalidCode { remaining_attempts } => {
                return api_error(
                    StatusCode::BAD_REQUEST,
                    "invalid_verification_code",
                    format!(
                        "invalid verification code ({remaining_attempts} attempt(s) remaining)"
                    ),
                );
            }
            EmailCodeVerifyOutcome::TooManyAttempts => {
                return api_error(
                    StatusCode::TOO_MANY_REQUESTS,
                    "verification_code_locked",
                    "too many failed verification attempts; please request a fresh code",
                );
            }
        }
    }

    let password_hash = match PasswordHasher::hash_password(&req.password) {
        Ok(h) => h,
        Err(err) => return map_storage_error(err),
    };

    let user = match state.core.register_user_direct(
        email,
        req.display_name,
        password_hash,
        policy.default_role,
        None,
    ) {
        Ok(u) => u,
        Err(err) => return map_workdeck_error(err),
    };

    if let Err(err) = state.persist_snapshot() {
        return map_workdeck_error(err);
    }

    let token = match state.issue_session(&user.id) {
        Ok(t) => t,
        Err(err) => return map_storage_error(err),
    };

    attach_session_cookie_response(
        StatusCode::CREATED,
        json!({ "user": user.to_public_view() }),
        &token,
        &headers,
    )
}

#[derive(Debug, Serialize)]
struct RequestPasswordResetResponse {
    sent: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    demo_code: Option<String>,
}

async fn api_auth_password_request_reset(
    State(state): State<ServerState>,
    headers: HeaderMap,
    Json(req): Json<RequestEmailCodeBody>,
) -> Response {
    if let Err(resp) = check_auth_rate_limit(&state, &headers, "pw_reset") {
        return resp;
    }

    let email = match validate_email_address(&req.email) {
        Ok(e) => e,
        Err(err) => return map_workdeck_error(err),
    };

    let user_opt = match state.core.find_user_by_email(&email) {
        Ok(u) => u.filter(|acc| acc.active),
        Err(err) => return map_workdeck_error(err),
    };

    let mut demo_code = None;
    if let Some(user) = user_opt {
        let code = state
            .pending_email_codes
            .issue(EmailCodePurpose::PasswordReset, &user.email);
        let subject = "Workdeck Password Reset Code";
        let body = format!(
            "A password reset was requested for your Workdeck account.\nYour 6-digit verification code is: {code}\n\nThis code expires in 15 minutes."
        );

        let _ = dispatch_auth_code_email(&state, Some(&user.id), &user.email, subject, &body).await;
        if state.core.is_demo() {
            demo_code = Some(code);
        }
    }

    // Always return generic `{ "sent": true }` to avoid account enumeration in production.
    let mut resp = (
        StatusCode::OK,
        Json(RequestPasswordResetResponse {
            sent: true,
            demo_code,
        }),
    )
        .into_response();
    resp.headers_mut()
        .insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    resp
}

#[derive(Debug, Deserialize)]
struct PasswordResetConfirmRequest {
    email: String,
    code: String,
    new_password: String,
}

async fn api_auth_password_reset(
    State(state): State<ServerState>,
    headers: HeaderMap,
    Json(req): Json<PasswordResetConfirmRequest>,
) -> Response {
    if let Err(resp) = check_auth_rate_limit(&state, &headers, "pw_reset") {
        return resp;
    }

    let email = match validate_email_address(&req.email) {
        Ok(e) => e,
        Err(err) => return map_workdeck_error(err),
    };
    if let Err(resp) = validate_password_length_before_consume(&req.new_password) {
        return resp;
    }

    match state.pending_email_codes.verify_and_consume(
        EmailCodePurpose::PasswordReset,
        &email,
        &req.code,
    ) {
        EmailCodeVerifyOutcome::Verified => {}
        EmailCodeVerifyOutcome::MissingOrExpired => {
            return api_error(
                StatusCode::BAD_REQUEST,
                "reset_code_expired",
                "password reset code is missing or expired; please request a new code",
            );
        }
        EmailCodeVerifyOutcome::InvalidCode { remaining_attempts } => {
            return api_error(
                StatusCode::BAD_REQUEST,
                "invalid_reset_code",
                format!("invalid password reset code ({remaining_attempts} attempt(s) remaining)"),
            );
        }
        EmailCodeVerifyOutcome::TooManyAttempts => {
            return api_error(
                StatusCode::TOO_MANY_REQUESTS,
                "reset_code_locked",
                "too many failed reset attempts; please request a new code",
            );
        }
    }

    let user = match state.core.find_user_by_email(&email) {
        Ok(Some(u)) if u.active => u,
        Ok(_) => {
            return api_error(
                StatusCode::BAD_REQUEST,
                "invalid_reset_request",
                "unable to reset password for this account",
            );
        }
        Err(err) => return map_workdeck_error(err),
    };

    let new_hash = match PasswordHasher::hash_password(&req.new_password) {
        Ok(h) => h,
        Err(err) => return map_storage_error(err),
    };

    if let Err(err) = state.core.update_user_password_hash(&user.id, new_hash) {
        return map_workdeck_error(err);
    }

    // Revoke every existing session issued for this user for defense in depth.
    state
        .user_sessions
        .revoke_all_for_user(&user.id, &state.sessions, Utc::now().timestamp());

    if let Err(err) = state.persist_snapshot() {
        return map_workdeck_error(err);
    }

    let mut resp = (StatusCode::OK, Json(json!({ "reset": true }))).into_response();
    let clear_cookie = build_clear_session_cookie(&headers);
    if let Ok(val) = HeaderValue::from_str(&clear_cookie) {
        resp.headers_mut().insert(header::SET_COOKIE, val);
    }
    resp.headers_mut()
        .insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    resp
}

#[derive(Debug, Deserialize)]
struct PasswordChangeRequest {
    current_password: String,
    new_password: String,
}

async fn api_auth_password_change(
    State(state): State<ServerState>,
    headers: HeaderMap,
    Json(req): Json<PasswordChangeRequest>,
) -> Response {
    let auth = match require_auth(&state, &headers) {
        Ok(a) => a,
        Err(resp) => return resp,
    };

    let current_ok =
        PasswordHasher::verify_password(&req.current_password, &auth.user.password_hash)
            .unwrap_or(false);
    if !current_ok {
        return api_error(
            StatusCode::UNAUTHORIZED,
            "invalid_current_password",
            "current password is incorrect",
        );
    }

    let new_hash = match PasswordHasher::hash_password(&req.new_password) {
        Ok(h) => h,
        Err(err) => return map_storage_error(err),
    };

    if let Err(err) = state
        .core
        .update_user_password_hash(&auth.user.id, new_hash)
    {
        return map_workdeck_error(err);
    }
    if let Err(err) = state.persist_snapshot() {
        return map_workdeck_error(err);
    }

    let mut resp = (StatusCode::OK, Json(json!({ "changed": true }))).into_response();
    resp.headers_mut()
        .insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    resp
}

async fn api_admin_get_registration(
    State(state): State<ServerState>,
    headers: HeaderMap,
) -> Response {
    let auth = match require_auth(&state, &headers) {
        Ok(a) => a,
        Err(resp) => return resp,
    };
    if let Err(resp) = require_admin(&auth) {
        return resp;
    }

    match state.core.registration_policy() {
        Ok(policy) => {
            let mut resp = Json(policy).into_response();
            resp.headers_mut()
                .insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
            resp
        }
        Err(err) => map_workdeck_error(err),
    }
}

#[derive(Debug, Deserialize)]
struct UpdateRegistrationPolicyRequest {
    #[serde(default)]
    mode: Option<RegistrationMode>,
    #[serde(default)]
    allowed_domains: Option<Vec<String>>,
    #[serde(default)]
    require_email_verification: Option<bool>,
    #[serde(default)]
    default_role: Option<UserRole>,
}

async fn api_admin_put_registration(
    State(state): State<ServerState>,
    headers: HeaderMap,
    Json(req): Json<UpdateRegistrationPolicyRequest>,
) -> Response {
    let auth = match require_auth(&state, &headers) {
        Ok(a) => a,
        Err(resp) => return resp,
    };
    if let Err(resp) = require_admin(&auth) {
        return resp;
    }

    let existing = match state.core.registration_policy() {
        Ok(p) => p,
        Err(err) => return map_workdeck_error(err),
    };

    let updated = RegistrationPolicyConfig {
        mode: req.mode.unwrap_or(existing.mode),
        allowed_domains: req.allowed_domains.unwrap_or(existing.allowed_domains),
        require_email_verification: req
            .require_email_verification
            .unwrap_or(existing.require_email_verification),
        default_role: req.default_role.unwrap_or(existing.default_role),
    };

    match state.core.set_registration_policy(updated) {
        Ok(saved) => {
            if let Err(err) = state.persist_snapshot() {
                return map_workdeck_error(err);
            }
            let mut resp = Json(saved).into_response();
            resp.headers_mut()
                .insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
            resp
        }
        Err(err) => map_workdeck_error(err),
    }
}

async fn api_auth_logout(State(state): State<ServerState>, headers: HeaderMap) -> Response {
    if let Some(token) = extract_session_cookie(&headers) {
        if let Ok(claims) = state.sessions.verify(&token, Utc::now().timestamp()) {
            state.sessions.revoke(&claims.session_id);
        }
    }

    let mut resp = (StatusCode::OK, Json(json!({ "status": "logged_out" }))).into_response();
    let clear_cookie = build_clear_session_cookie(&headers);
    if let Ok(val) = HeaderValue::from_str(&clear_cookie) {
        resp.headers_mut().insert(header::SET_COOKIE, val);
    }
    resp.headers_mut().insert(
        HeaderName::from_static("clear-site-data"),
        HeaderValue::from_static("\"cookies\", \"storage\", \"cache\""),
    );
    resp.headers_mut()
        .insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    resp
}

#[derive(Debug, Deserialize)]
struct DemoSwitchRequest {
    #[serde(default)]
    user_id: Option<String>,
    #[serde(default)]
    email: Option<String>,
}

async fn api_auth_demo_switch(
    State(state): State<ServerState>,
    headers: HeaderMap,
    Json(req): Json<DemoSwitchRequest>,
) -> Response {
    if !state.core.is_demo() {
        return api_error(
            StatusCode::FORBIDDEN,
            "demo_mode_disabled",
            "demo account switching is only available when --demo mode is enabled",
        );
    }

    let lookup = req
        .user_id
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .or_else(|| {
            req.email
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
        });

    let Some(id_or_email) = lookup else {
        return api_error(
            StatusCode::BAD_REQUEST,
            "invalid_input",
            "either 'user_id' or 'email' is required",
        );
    };

    let user = match state.core.get_user(id_or_email) {
        Ok(Some(u)) if u.active => u,
        Ok(Some(_)) => {
            return api_error(
                StatusCode::FORBIDDEN,
                "account_disabled",
                "target demo account is deactivated",
            );
        }
        Ok(None) => {
            return api_error(
                StatusCode::NOT_FOUND,
                "user_not_found",
                format!("demo user '{id_or_email}' not found"),
            );
        }
        Err(err) => return map_workdeck_error(err),
    };

    let token = match state.issue_session(&user.id) {
        Ok(t) => t,
        Err(err) => return map_storage_error(err),
    };

    attach_session_cookie_response(
        StatusCode::OK,
        json!({ "user": user.to_public_view() }),
        &token,
        &headers,
    )
}

// ---------------------------------------------------------------------------
// TOTP Two-Factor Authentication & Enterprise OIDC SSO Endpoints
// ---------------------------------------------------------------------------

async fn api_totp_setup(State(state): State<ServerState>, headers: HeaderMap) -> Response {
    let auth = match require_auth(&state, &headers) {
        Ok(a) => a,
        Err(resp) => return resp,
    };

    let secret = TotpSecret::generate();
    let secret_b32 = secret.to_base32().to_string();
    let otpauth_uri = build_otpauth_uri("Workdeck", &auth.user.email, &secret).to_string();
    state.pending_totp.insert(auth.user.id.clone(), secret);

    let mut resp = (
        StatusCode::OK,
        Json(json!({
            "secret_b32": secret_b32,
            "otpauth_uri": otpauth_uri,
        })),
    )
        .into_response();
    resp.headers_mut()
        .insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    resp
}

#[derive(Debug, Deserialize)]
struct TotpCodeRequest {
    code: String,
}

async fn api_totp_enable(
    State(state): State<ServerState>,
    headers: HeaderMap,
    Json(req): Json<TotpCodeRequest>,
) -> Response {
    let auth = match require_auth(&state, &headers) {
        Ok(a) => a,
        Err(resp) => return resp,
    };

    let now_secs = u64::try_from(Utc::now().timestamp()).unwrap_or(0);
    let secret_b32 = match state
        .pending_totp
        .verify_and_take(&auth.user.id, &req.code, now_secs)
    {
        PendingTotpVerify::Verified(b32) => b32,
        PendingTotpVerify::MissingOrExpired => {
            return api_error(
                StatusCode::BAD_REQUEST,
                "totp_setup_expired",
                "no active TOTP setup found or setup expired; call /api/auth/totp/setup first",
            );
        }
        PendingTotpVerify::InvalidCode => {
            return api_error(
                StatusCode::BAD_REQUEST,
                "invalid_totp_code",
                "invalid 6-digit TOTP verification code",
            );
        }
    };

    let (recovery_codes, recovery_hashes) = generate_recovery_codes(TOTP_RECOVERY_CODE_COUNT);
    if let Err(err) = state
        .core
        .set_user_totp(&auth.user.id, secret_b32, recovery_hashes)
    {
        return map_workdeck_error(err);
    }
    if let Err(err) = state.persist_snapshot() {
        return map_workdeck_error(err);
    }

    let mut resp = (
        StatusCode::OK,
        Json(json!({
            "totp_enabled": true,
            "recovery_codes": recovery_codes,
        })),
    )
        .into_response();
    resp.headers_mut()
        .insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    resp
}

async fn api_totp_disable(
    State(state): State<ServerState>,
    headers: HeaderMap,
    Json(req): Json<TotpCodeRequest>,
) -> Response {
    let auth = match require_auth(&state, &headers) {
        Ok(a) => a,
        Err(resp) => return resp,
    };

    if !auth.user.totp_enabled {
        return api_error(
            StatusCode::BAD_REQUEST,
            "totp_not_enabled",
            "two-factor authentication is not currently enabled on this account",
        );
    }

    let code = req.code.trim();
    if code.is_empty() {
        return api_error(
            StatusCode::BAD_REQUEST,
            "invalid_totp_code",
            "TOTP code or recovery code is required to disable 2FA",
        );
    }

    let now_secs = u64::try_from(Utc::now().timestamp()).unwrap_or(0);
    let totp_ok = auth
        .user
        .totp_secret_b32
        .as_deref()
        .and_then(|b32| TotpSecret::from_base32(b32).ok())
        .is_some_and(|secret| verify_totp_code(&secret, code, now_secs, 1));

    let recovery_ok = if totp_ok {
        false
    } else {
        let mut hashes = auth.user.totp_recovery_hashes.clone();
        verify_and_consume_recovery_code(&mut hashes, code)
    };

    if !totp_ok && !recovery_ok {
        return api_error(
            StatusCode::UNAUTHORIZED,
            "invalid_totp_code",
            "invalid two-factor authentication or recovery code",
        );
    }

    if let Err(err) = state.core.disable_user_totp(&auth.user.id) {
        return map_workdeck_error(err);
    }
    if let Err(err) = state.persist_snapshot() {
        return map_workdeck_error(err);
    }

    let mut resp = (StatusCode::OK, Json(json!({ "totp_enabled": false }))).into_response();
    resp.headers_mut()
        .insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    resp
}

async fn api_admin_get_sso(State(state): State<ServerState>, headers: HeaderMap) -> Response {
    let auth = match require_auth(&state, &headers) {
        Ok(a) => a,
        Err(resp) => return resp,
    };
    if let Err(resp) = require_admin(&auth) {
        return resp;
    }

    match state.core.public_oidc_config() {
        Ok(view) => {
            let mut resp = Json(view).into_response();
            resp.headers_mut()
                .insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
            resp
        }
        Err(err) => map_workdeck_error(err),
    }
}

#[derive(Deserialize)]
struct UpdateOidcConfigRequest {
    #[serde(default)]
    enabled: Option<bool>,
    #[serde(default)]
    display_name: Option<String>,
    #[serde(default)]
    issuer_url: Option<String>,
    #[serde(default)]
    authorization_endpoint: Option<String>,
    #[serde(default)]
    token_endpoint: Option<String>,
    #[serde(default)]
    userinfo_endpoint: Option<String>,
    #[serde(default)]
    client_id: Option<String>,
    #[serde(default)]
    client_secret: Option<String>,
    #[serde(default)]
    clear_client_secret: bool,
    #[serde(default)]
    scopes: Option<Vec<String>>,
    #[serde(default)]
    default_role: Option<UserRole>,
    #[serde(default)]
    admin_groups: Option<Vec<String>>,
    #[serde(default)]
    auto_provision: Option<bool>,
}

async fn api_admin_put_sso(
    State(state): State<ServerState>,
    headers: HeaderMap,
    Json(req): Json<UpdateOidcConfigRequest>,
) -> Response {
    let auth = match require_auth(&state, &headers) {
        Ok(a) => a,
        Err(resp) => return resp,
    };
    if let Err(resp) = require_admin(&auth) {
        return resp;
    }

    let existing = match state.core.oidc_config() {
        Ok(cfg) => cfg,
        Err(err) => return map_workdeck_error(err),
    };

    let client_secret = if req.clear_client_secret {
        None
    } else if let Some(raw_secret) = req.client_secret {
        let trimmed = raw_secret.trim();
        if trimmed.is_empty() {
            existing.client_secret
        } else {
            Some(trimmed.to_string())
        }
    } else {
        existing.client_secret
    };

    let updated = OidcProviderConfig {
        enabled: req.enabled.unwrap_or(existing.enabled),
        display_name: req.display_name.unwrap_or(existing.display_name),
        issuer_url: req.issuer_url.unwrap_or(existing.issuer_url),
        authorization_endpoint: req
            .authorization_endpoint
            .unwrap_or(existing.authorization_endpoint),
        token_endpoint: req.token_endpoint.unwrap_or(existing.token_endpoint),
        userinfo_endpoint: req.userinfo_endpoint.unwrap_or(existing.userinfo_endpoint),
        client_id: req.client_id.unwrap_or(existing.client_id),
        client_secret,
        scopes: req.scopes.unwrap_or(existing.scopes),
        default_role: req.default_role.unwrap_or(existing.default_role),
        admin_groups: req.admin_groups.unwrap_or(existing.admin_groups),
        auto_provision: req.auto_provision.unwrap_or(existing.auto_provision),
    };

    match state.core.set_oidc_config(updated) {
        Ok(view) => {
            if let Err(err) = state.persist_snapshot() {
                return map_workdeck_error(err);
            }
            let mut resp = Json(view).into_response();
            resp.headers_mut()
                .insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
            resp
        }
        Err(err) => map_workdeck_error(err),
    }
}

async fn api_oidc_start(State(state): State<ServerState>, headers: HeaderMap) -> Response {
    if let Err(resp) = check_auth_rate_limit(&state, &headers, "auth_oidc_start") {
        return resp;
    }

    let oidc = match state.core.oidc_config() {
        Ok(cfg) => cfg,
        Err(err) => return map_workdeck_error(err),
    };
    if !oidc.enabled {
        return api_error(
            StatusCode::BAD_REQUEST,
            "oidc_disabled",
            "enterprise OIDC SSO is not enabled on this workspace",
        );
    }
    if let Err(err) = validate_oidc_config(&oidc) {
        return map_workdeck_error(err);
    }

    let state_token = generate_oidc_token(24);
    let nonce = generate_oidc_token(24);
    let code_verifier = generate_oidc_token(32);
    let code_challenge = compute_pkce_s256_challenge(&code_verifier);

    let scheme = if is_https_request(&headers) {
        "https"
    } else {
        "http"
    };
    let host = headers
        .get(header::HOST)
        .and_then(|v| v.to_str().ok())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
        .unwrap_or_else(|| format!("127.0.0.1:{}", state.bound_port.unwrap_or(8787)));
    let redirect_uri = format!("{scheme}://{host}/api/auth/oidc/callback");

    state.pending_oidc.insert(
        state_token.clone(),
        OidcTransaction {
            code_verifier,
            nonce: nonce.clone(),
            redirect_uri: redirect_uri.clone(),
            created_at: Instant::now(),
        },
    );

    let sep = if oidc.authorization_endpoint.contains('?') {
        '&'
    } else {
        '?'
    };
    let scope_str = oidc.scopes.join(" ");
    let location = format!(
        "{}{sep}response_type=code&client_id={}&redirect_uri={}&scope={}&state={}&nonce={}&code_challenge={}&code_challenge_method=S256",
        oidc.authorization_endpoint.trim(),
        percent_encode_query_value(oidc.client_id.trim()),
        percent_encode_query_value(&redirect_uri),
        percent_encode_query_value(&scope_str),
        percent_encode_query_value(&state_token),
        percent_encode_query_value(&nonce),
        percent_encode_query_value(&code_challenge),
    );

    let mut resp = StatusCode::FOUND.into_response();
    if let Ok(val) = HeaderValue::from_str(&location) {
        resp.headers_mut().insert(header::LOCATION, val);
    }
    let tx_cookie = build_oidc_tx_set_cookie(&state_token, &headers);
    if let Ok(val) = HeaderValue::from_str(&tx_cookie) {
        resp.headers_mut().insert(header::SET_COOKIE, val);
    }
    resp.headers_mut()
        .insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    resp
}

async fn api_oidc_callback(
    State(state): State<ServerState>,
    headers: HeaderMap,
    uri: Uri,
) -> Response {
    if let Err(resp) = check_auth_rate_limit(&state, &headers, "auth_oidc_callback") {
        return resp;
    }

    let oidc = match state.core.oidc_config() {
        Ok(cfg) => cfg,
        Err(err) => return map_workdeck_error(err),
    };
    if !oidc.enabled {
        return api_error(
            StatusCode::BAD_REQUEST,
            "oidc_disabled",
            "enterprise OIDC SSO is not enabled on this workspace",
        );
    }
    if let Err(err) = validate_oidc_config(&oidc) {
        return map_workdeck_error(err);
    }

    if let Some(idp_err) = query_param(&uri, "error") {
        let desc = query_param(&uri, "error_description").unwrap_or_default();
        return api_error(
            StatusCode::UNAUTHORIZED,
            "oidc_idp_error",
            if desc.is_empty() {
                format!("OIDC identity provider returned error: {idp_err}")
            } else {
                format!("OIDC identity provider error '{idp_err}': {desc}")
            },
        );
    }

    let Some(code) = query_param(&uri, "code")
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
    else {
        return api_error(
            StatusCode::BAD_REQUEST,
            "missing_oidc_code",
            "OIDC callback missing required 'code' parameter",
        );
    };

    let Some(state_param) = query_param(&uri, "state")
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
    else {
        return api_error(
            StatusCode::BAD_REQUEST,
            "missing_oidc_state",
            "OIDC callback missing required 'state' parameter",
        );
    };

    let Some(cookie_state) = extract_cookie_by_name(&headers, OIDC_TX_COOKIE_NAME) else {
        return api_error(
            StatusCode::UNAUTHORIZED,
            "oidc_state_mismatch",
            "missing OIDC transaction cookie; restart SSO sign-in",
        );
    };
    if !constant_time_str_eq(&cookie_state, &state_param) {
        return api_error(
            StatusCode::UNAUTHORIZED,
            "oidc_state_mismatch",
            "OIDC state parameter does not match transaction cookie",
        );
    }

    let Some(tx) = state.pending_oidc.take(&state_param) else {
        return api_error(
            StatusCode::UNAUTHORIZED,
            "oidc_state_expired",
            "OIDC login transaction expired or already consumed",
        );
    };

    let mut form_body = format!(
        "grant_type=authorization_code&code={}&redirect_uri={}&client_id={}&code_verifier={}",
        percent_encode_query_value(&code),
        percent_encode_query_value(&tx.redirect_uri),
        percent_encode_query_value(oidc.client_id.trim()),
        percent_encode_query_value(&tx.code_verifier),
    );
    if let Some(secret) = oidc
        .client_secret
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        form_body.push_str("&client_secret=");
        form_body.push_str(&percent_encode_query_value(secret));
    }

    let token_resp = match send_http_request(
        "POST",
        &oidc.token_endpoint,
        &[
            ("Content-Type", "application/x-www-form-urlencoded"),
            ("Accept", "application/json"),
        ],
        Some(form_body.into_bytes()),
        DEFAULT_OUTBOUND_TIMEOUT,
    )
    .await
    {
        Ok(r) => r,
        Err(err) => {
            return api_error(
                StatusCode::BAD_GATEWAY,
                "oidc_token_exchange_failed",
                format!("failed to contact OIDC token endpoint: {err}"),
            );
        }
    };

    if !(200..300).contains(&token_resp.status) {
        return api_error(
            StatusCode::BAD_GATEWAY,
            "oidc_token_exchange_failed",
            format!("OIDC token endpoint returned HTTP {}", token_resp.status),
        );
    }

    let token_json: Value = match serde_json::from_slice(&token_resp.body) {
        Ok(v) => v,
        Err(err) => {
            return api_error(
                StatusCode::BAD_GATEWAY,
                "oidc_invalid_token_response",
                format!("invalid JSON from OIDC token endpoint: {err}"),
            );
        }
    };

    if let Some(id_token) = token_json.get("id_token").and_then(Value::as_str) {
        if let Some(jwt_nonce) = extract_jwt_nonce_unverified(id_token) {
            if !constant_time_str_eq(&jwt_nonce, &tx.nonce) {
                return api_error(
                    StatusCode::UNAUTHORIZED,
                    "oidc_nonce_mismatch",
                    "OIDC id_token nonce did not match expected transaction nonce",
                );
            }
        }
    }

    let Some(access_token) = token_json
        .get("access_token")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
    else {
        return api_error(
            StatusCode::BAD_GATEWAY,
            "oidc_missing_access_token",
            "OIDC token response omitted access_token",
        );
    };

    let bearer_header = format!("Bearer {access_token}");
    let userinfo_resp = match send_http_request(
        "GET",
        &oidc.userinfo_endpoint,
        &[
            ("Authorization", bearer_header.as_str()),
            ("Accept", "application/json"),
        ],
        None,
        DEFAULT_OUTBOUND_TIMEOUT,
    )
    .await
    {
        Ok(r) => r,
        Err(err) => {
            return api_error(
                StatusCode::BAD_GATEWAY,
                "oidc_userinfo_failed",
                format!("failed to contact OIDC userinfo endpoint: {err}"),
            );
        }
    };

    if !(200..300).contains(&userinfo_resp.status) {
        return api_error(
            StatusCode::BAD_GATEWAY,
            "oidc_userinfo_failed",
            format!(
                "OIDC userinfo endpoint returned HTTP {}",
                userinfo_resp.status
            ),
        );
    }

    let userinfo: Value = match serde_json::from_slice(&userinfo_resp.body) {
        Ok(v) => v,
        Err(err) => {
            return api_error(
                StatusCode::BAD_GATEWAY,
                "oidc_invalid_userinfo",
                format!("invalid JSON from OIDC userinfo endpoint: {err}"),
            );
        }
    };

    let Some(sub) = userinfo
        .get("sub")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
    else {
        return api_error(
            StatusCode::BAD_GATEWAY,
            "oidc_missing_sub",
            "OIDC userinfo response omitted required 'sub' claim",
        );
    };
    let Some(email) = userinfo
        .get("email")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
    else {
        return api_error(
            StatusCode::BAD_GATEWAY,
            "oidc_missing_email",
            "OIDC userinfo response omitted required 'email' claim",
        );
    };
    let display_name = userinfo
        .get("name")
        .or_else(|| userinfo.get("preferred_username"))
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or(email);

    let groups: Vec<String> = userinfo
        .get("groups")
        .or_else(|| userinfo.get("roles"))
        .and_then(Value::as_array)
        .map(|arr| {
            arr.iter()
                .filter_map(Value::as_str)
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty())
                .collect()
        })
        .unwrap_or_default();

    let user =
        match state
            .core
            .provision_or_link_oidc_user(sub, email, display_name, &groups, &oidc)
        {
            Ok(u) => u,
            Err(err) => return map_workdeck_error(err),
        };

    if !user.active {
        return api_error(
            StatusCode::FORBIDDEN,
            "account_disabled",
            "user account has been deactivated",
        );
    }

    if let Err(err) = state.persist_snapshot() {
        return map_workdeck_error(err);
    }

    let token = match state.issue_session(&user.id) {
        Ok(t) => t,
        Err(err) => return map_storage_error(err),
    };

    let mut resp = StatusCode::FOUND.into_response();
    resp.headers_mut()
        .insert(header::LOCATION, HeaderValue::from_static("/"));
    resp.headers_mut()
        .insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));

    let clear_tx = build_clear_oidc_tx_cookie(&headers);
    if let Ok(val) = HeaderValue::from_str(&clear_tx) {
        resp.headers_mut().append(header::SET_COOKIE, val);
    }
    let session_cookie = build_session_set_cookie(&token, &headers);
    if let Ok(val) = HeaderValue::from_str(&session_cookie) {
        resp.headers_mut().append(header::SET_COOKIE, val);
    }
    resp
}

fn extract_jwt_nonce_unverified(id_token: &str) -> Option<String> {
    let mut parts = id_token.split('.');
    let _header = parts.next()?;
    let payload_b64 = parts.next()?.trim_end_matches('=');
    let bytes = URL_SAFE_NO_PAD.decode(payload_b64).ok()?;
    let claims: Value = serde_json::from_slice(&bytes).ok()?;
    claims
        .get("nonce")
        .and_then(Value::as_str)
        .map(str::to_string)
}

// ---------------------------------------------------------------------------
// Workspace Summary & Organization / Admin Endpoints
// ---------------------------------------------------------------------------

async fn api_workspace_summary(State(state): State<ServerState>, headers: HeaderMap) -> Response {
    let _auth = match require_auth(&state, &headers) {
        Ok(a) => a,
        Err(resp) => return resp,
    };
    match state.core.summary() {
        Ok(summary) => Json(summary).into_response(),
        Err(err) => map_workdeck_error(err),
    }
}

async fn api_list_departments(State(state): State<ServerState>, headers: HeaderMap) -> Response {
    let _auth = match require_auth(&state, &headers) {
        Ok(a) => a,
        Err(resp) => return resp,
    };
    match state.core.list_departments() {
        Ok(departments) => Json(json!({ "departments": departments })).into_response(),
        Err(err) => map_workdeck_error(err),
    }
}

#[derive(Debug, Deserialize)]
struct CreateDepartmentRequest {
    name: String,
    #[serde(default)]
    parent_id: Option<String>,
    #[serde(default)]
    lead_user_id: Option<String>,
}

async fn api_create_department(
    State(state): State<ServerState>,
    headers: HeaderMap,
    Json(req): Json<CreateDepartmentRequest>,
) -> Response {
    let auth = match require_auth(&state, &headers) {
        Ok(a) => a,
        Err(resp) => return resp,
    };
    if let Err(resp) = require_admin(&auth) {
        return resp;
    }

    match state
        .core
        .create_department(req.name, req.parent_id, req.lead_user_id)
    {
        Ok(department) => {
            if let Err(err) = state.persist_snapshot() {
                return map_workdeck_error(err);
            }
            (
                StatusCode::CREATED,
                Json(json!({ "department": department })),
            )
                .into_response()
        }
        Err(err) => map_workdeck_error(err),
    }
}

async fn api_list_members(State(state): State<ServerState>, headers: HeaderMap) -> Response {
    let _auth = match require_auth(&state, &headers) {
        Ok(a) => a,
        Err(resp) => return resp,
    };
    match state.core.list_users() {
        Ok(members) => Json(json!({ "members": members })).into_response(),
        Err(err) => map_workdeck_error(err),
    }
}

#[derive(Debug, Deserialize)]
struct UpdateMemberRoleRequest {
    role: UserRole,
}

async fn api_update_member_role(
    State(state): State<ServerState>,
    headers: HeaderMap,
    Path(id): Path<String>,
    Json(req): Json<UpdateMemberRoleRequest>,
) -> Response {
    let auth = match require_auth(&state, &headers) {
        Ok(a) => a,
        Err(resp) => return resp,
    };
    if let Err(resp) = require_admin(&auth) {
        return resp;
    }

    match state.core.update_user_role(&id, req.role) {
        Ok(member) => {
            if let Err(err) = state.persist_snapshot() {
                return map_workdeck_error(err);
            }
            Json(json!({ "member": member })).into_response()
        }
        Err(err) => map_workdeck_error(err),
    }
}

#[derive(Debug, Deserialize)]
struct UpdateMemberActiveRequest {
    active: bool,
}

async fn api_update_member_active(
    State(state): State<ServerState>,
    headers: HeaderMap,
    Path(id): Path<String>,
    Json(req): Json<UpdateMemberActiveRequest>,
) -> Response {
    let auth = match require_auth(&state, &headers) {
        Ok(a) => a,
        Err(resp) => return resp,
    };
    if let Err(resp) = require_admin(&auth) {
        return resp;
    }

    match state.core.set_user_active(&id, req.active) {
        Ok(member) => {
            if let Err(err) = state.persist_snapshot() {
                return map_workdeck_error(err);
            }
            Json(json!({ "member": member })).into_response()
        }
        Err(err) => map_workdeck_error(err),
    }
}

async fn api_list_invites(State(state): State<ServerState>, headers: HeaderMap) -> Response {
    let auth = match require_auth(&state, &headers) {
        Ok(a) => a,
        Err(resp) => return resp,
    };
    if let Err(resp) = require_admin(&auth) {
        return resp;
    }
    match state.core.list_invites() {
        Ok(invites) => Json(json!({ "invites": invites })).into_response(),
        Err(err) => map_workdeck_error(err),
    }
}

#[derive(Debug, Deserialize)]
struct CreateInviteRequest {
    role: UserRole,
    #[serde(default)]
    department_id: Option<String>,
    #[serde(default)]
    ttl_hours: Option<i64>,
    #[serde(default)]
    max_uses: Option<u32>,
}

async fn api_create_invite(
    State(state): State<ServerState>,
    headers: HeaderMap,
    Json(req): Json<CreateInviteRequest>,
) -> Response {
    let auth = match require_auth(&state, &headers) {
        Ok(a) => a,
        Err(resp) => return resp,
    };
    if let Err(resp) = require_admin(&auth) {
        return resp;
    }

    let ttl_hours = req.ttl_hours.unwrap_or(72);
    let max_uses = req.max_uses.unwrap_or(5);

    match state.core.create_invite(
        req.role,
        req.department_id,
        auth.user.id.clone(),
        ttl_hours,
        max_uses,
    ) {
        Ok(invite) => {
            if let Err(err) = state.persist_snapshot() {
                return map_workdeck_error(err);
            }
            (StatusCode::CREATED, Json(json!({ "invite": invite }))).into_response()
        }
        Err(err) => map_workdeck_error(err),
    }
}

async fn api_admin_export(State(state): State<ServerState>, headers: HeaderMap) -> Response {
    let auth = match require_auth(&state, &headers) {
        Ok(a) => a,
        Err(resp) => return resp,
    };
    if let Err(resp) = require_admin(&auth) {
        return resp;
    }

    if state.snapshot_store.is_some() {
        if let Err(err) = state.persist_snapshot() {
            return map_workdeck_error(err);
        }
    }

    let snap = match state.core.export_snapshot() {
        Ok(s) => s.redacted_for_backup(),
        Err(err) => return map_workdeck_error(err),
    };
    let snapshot_json = match serde_json::to_string_pretty(&snap) {
        Ok(s) => s,
        Err(err) => {
            return api_error(
                StatusCode::INTERNAL_SERVER_ERROR,
                "export_error",
                format!("failed to serialize snapshot: {err}"),
            );
        }
    };
    let sha256_hex = hex::encode(Sha256::digest(snapshot_json.as_bytes()));
    let bundle = VerifiedBackupBundle {
        exported_at: Utc::now(),
        sha256_hex,
        snapshot_json,
    };
    ([(header::CACHE_CONTROL, "private, no-store")], Json(bundle)).into_response()
}

fn empty_storage_stats() -> StorageStats {
    StorageStats {
        snapshot_exists: false,
        snapshot_bytes: 0,
        journal_bytes: 0,
        journal_entries: 0,
    }
}

async fn api_admin_restore(
    State(state): State<ServerState>,
    headers: HeaderMap,
    Json(bundle): Json<VerifiedBackupBundle>,
) -> Response {
    let auth = match require_auth(&state, &headers) {
        Ok(a) => a,
        Err(resp) => return resp,
    };
    if let Err(resp) = require_admin(&auth) {
        return resp;
    }

    if !bundle.verify_integrity() {
        return api_error(
            StatusCode::BAD_REQUEST,
            "backup_integrity_failed",
            "backup bundle SHA-256 integrity verification failed",
        );
    }

    let mut snapshot: PersistedWorkspaceSnapshot = match serde_json::from_str(&bundle.snapshot_json)
    {
        Ok(s) => s,
        Err(err) => {
            return api_error(
                StatusCode::BAD_REQUEST,
                "invalid_backup_snapshot",
                format!("backup bundle contains invalid workspace snapshot JSON: {err}"),
            );
        }
    };

    // Portable restores never grant use of an old provider credential,
    // even when imported on the original host. Explicit rebinding is required.
    let needs_model_rebind = snapshot.llm_binding.take().is_some()
        || snapshot.llm_config.api_key.is_some()
        || snapshot.llm_config.enabled;
    snapshot.llm_config.api_key = None;
    if needs_model_rebind {
        snapshot.llm_config.enabled = false;
    }
    // A legacy upload cannot replace known inventory in a running installation.
    // Operators can inspect it in an isolated directory without losing live history.
    if matches!(
        snapshot.operations,
        workdeck_core::OperationsSnapshot::Unverified
    ) {
        match state.core.ops_overview("USD") {
            Ok(current) if current.ledger_entry_count > 0 || !current.stock_on_hand.is_empty() => {
                return api_error(
                    StatusCode::CONFLICT,
                    "missing_operations",
                    "this backup has no inventory history; restore it in a separate data directory",
                )
            }
            Err(e) => return map_workdeck_error(e),
            _ => (),
        }
    }
    let stats =
        match state
            .core
            .install_snapshot(snapshot, |candidate| match &state.snapshot_store {
                Some(store) => store
                    .compact_snapshot(candidate)
                    .map_err(storage_init_error),
                None => Ok(empty_storage_stats()),
            }) {
            Ok(stats) => stats,
            Err(e) => return map_workdeck_error(e),
        };

    state.personal.stop_all();
    state.realtime.broadcast_event(&json!({
        "type": "workspace_restored",
        "restored_by": auth.user.id,
        "restored_at": Utc::now(),
    }));

    Json(json!({
        "restored": true,
        "model_rebind_required": needs_model_rebind,
        "persistent": state.snapshot_store.is_some(),
        "stats": stats,
    }))
    .into_response()
}

async fn api_admin_compact(State(state): State<ServerState>, headers: HeaderMap) -> Response {
    let auth = match require_auth(&state, &headers) {
        Ok(a) => a,
        Err(resp) => return resp,
    };
    if let Err(resp) = require_admin(&auth) {
        return resp;
    }

    if let Some(ref store) = state.snapshot_store {
        match state
            .core
            .with_snapshot(|snap| store.compact_snapshot(&snap).map_err(storage_init_error))
        {
            Ok(stats) => Json(json!({
                "persistent": true,
                "compacted": true,
                "stats": stats,
            }))
            .into_response(),
            Err(err) => map_workdeck_error(err),
        }
    } else {
        Json(json!({
            "persistent": false,
            "compacted": false,
            "stats": empty_storage_stats(),
        }))
        .into_response()
    }
}

async fn api_admin_storage(State(state): State<ServerState>, headers: HeaderMap) -> Response {
    let auth = match require_auth(&state, &headers) {
        Ok(a) => a,
        Err(resp) => return resp,
    };
    if let Err(resp) = require_admin(&auth) {
        return resp;
    }

    if let Some(ref store) = state.snapshot_store {
        match store.stats() {
            Ok(stats) => Json(json!({
                "persistent": true,
                "stats": stats,
            }))
            .into_response(),
            Err(err) => map_storage_error(err),
        }
    } else {
        Json(json!({
            "persistent": false,
            "stats": empty_storage_stats(),
        }))
        .into_response()
    }
}

// ---------------------------------------------------------------------------
// Admin LLM Provider Configuration & Test Endpoints
// ---------------------------------------------------------------------------

async fn api_admin_get_llm(State(state): State<ServerState>, headers: HeaderMap) -> Response {
    let auth = match require_auth(&state, &headers) {
        Ok(a) => a,
        Err(resp) => return resp,
    };
    if let Err(resp) = require_admin(&auth) {
        return resp;
    }

    match state.core.public_llm_config() {
        Ok(view) => {
            let mut resp = Json(view).into_response();
            resp.headers_mut()
                .insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
            resp
        }
        Err(err) => map_workdeck_error(err),
    }
}

#[derive(Deserialize)]
struct UpdateLlmConfigRequest {
    #[serde(default)]
    enabled: Option<bool>,
    #[serde(default)]
    provider_name: Option<String>,
    #[serde(default)]
    base_url: Option<String>,
    #[serde(default)]
    model: Option<String>,
    #[serde(default)]
    api_key: Option<String>,
    #[serde(default)]
    clear_api_key: bool,
    #[serde(default)]
    temperature: Option<f32>,
    #[serde(default)]
    max_tokens: Option<u32>,
}

async fn api_admin_put_llm(
    State(state): State<ServerState>,
    headers: HeaderMap,
    Json(req): Json<UpdateLlmConfigRequest>,
) -> Response {
    let auth = match require_auth(&state, &headers) {
        Ok(a) => a,
        Err(resp) => return resp,
    };
    if let Err(resp) = require_admin(&auth) {
        return resp;
    }

    let existing = match state.core.llm_config() {
        Ok(cfg) => cfg,
        Err(err) => return map_workdeck_error(err),
    };

    let base_url = req.base_url.unwrap_or_else(|| existing.base_url.clone());
    let replacement = req
        .api_key
        .map(|s| s.trim().to_owned())
        .filter(|s| !s.is_empty());
    let api_key = if req.clear_api_key {
        None
    } else if replacement.is_some() {
        replacement
    } else if existing.base_url == base_url {
        existing.api_key
    } else if existing.api_key.is_some() {
        return api_error(
            StatusCode::BAD_REQUEST,
            "model_rebind_required",
            "changing model endpoint requires a new credential or explicit clear",
        );
    } else {
        None
    };

    let updated = LlmProviderConfig {
        enabled: req.enabled.unwrap_or(existing.enabled),
        provider_name: req.provider_name.unwrap_or(existing.provider_name),
        base_url,
        model: req.model.unwrap_or(existing.model),
        api_key,
        temperature: req.temperature.unwrap_or(existing.temperature),
        max_tokens: req.max_tokens.unwrap_or(existing.max_tokens),
    };

    if let Err(err) = workdeck_core::validate_llm_config(&updated) {
        return map_workdeck_error(err);
    }
    let binding = match (&updated.api_key, &state.snapshot_store) {
        (Some(secret), Some(store)) => {
            match store.create_model_binding(&updated.base_url, secret) {
                Ok(id) => Some(id),
                Err(e) => return map_storage_error(e),
            }
        }
        (Some(_), None) => Some(Uuid::new_v4()),
        (None, _) => None,
    };
    match state.core.bind_llm(updated, binding, |candidate| {
        personal::save(state.snapshot_store.as_deref(), candidate)
    }) {
        Ok((view, previous)) => {
            if let (Some(id), Some(store)) = (previous, &state.snapshot_store) {
                let _ = store.retire_model_binding(id);
            }
            let mut resp = Json(view).into_response();
            resp.headers_mut()
                .insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
            resp
        }
        Err(err) => {
            if let (Some(id), Some(store)) = (binding, &state.snapshot_store) {
                let _ = store.retire_model_binding(id);
            }
            map_workdeck_error(err)
        }
    }
}

async fn api_admin_test_llm(State(state): State<ServerState>, headers: HeaderMap) -> Response {
    let auth = match require_auth(&state, &headers) {
        Ok(a) => a,
        Err(resp) => return resp,
    };
    if let Err(resp) = require_admin(&auth) {
        return resp;
    }

    let cfg = match state.core.llm_config() {
        Ok(c) => c,
        Err(err) => return map_workdeck_error(err),
    };

    let started = Instant::now();
    let result = call_openai_compatible_chat(
        &cfg,
        "Reply with OK to confirm Workdeck Copilot LLM connectivity.",
        &[],
    )
    .await;
    let latency_ms = u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX);

    match result {
        Ok(LlmChatOutcome::Text(text)) => Json(json!({
            "ok": true,
            "provider_name": cfg.provider_name,
            "model": cfg.model,
            "reply": text,
            "latency_ms": latency_ms,
        }))
        .into_response(),
        Ok(LlmChatOutcome::Replan) => api_error(
            StatusCode::UNPROCESSABLE_ENTITY,
            "multiple_tools",
            "request a single tool at a time",
        ),
        Ok(LlmChatOutcome::ToolCall { name, .. }) => Json(json!({
            "ok": true,
            "provider_name": cfg.provider_name,
            "model": cfg.model,
            "reply": format!("Tool call response received ({name})."),
            "latency_ms": latency_ms,
        }))
        .into_response(),
        Err(err) => Json(json!({
            "ok": false,
            "provider_name": cfg.provider_name,
            "model": cfg.model,
            "error": err,
            "latency_ms": latency_ms,
        }))
        .into_response(),
    }
}

// ---------------------------------------------------------------------------
// Enterprise Incoming & Outgoing Webhooks (Workdeck / Feishu / DingTalk)
// ---------------------------------------------------------------------------

async fn api_list_incoming_webhooks(
    State(state): State<ServerState>,
    headers: HeaderMap,
) -> Response {
    let auth = match require_auth(&state, &headers) {
        Ok(a) => a,
        Err(resp) => return resp,
    };
    if let Err(resp) = require_operator_or_admin(&auth) {
        return resp;
    }
    match state.core.list_incoming_webhooks() {
        Ok(webhooks) => Json(json!({ "webhooks": webhooks })).into_response(),
        Err(err) => map_workdeck_error(err),
    }
}

#[derive(Debug, Deserialize)]
struct CreateIncomingWebhookRequest {
    name: String,
    channel_id: String,
    #[serde(default)]
    with_signing_secret: bool,
}

async fn api_create_incoming_webhook(
    State(state): State<ServerState>,
    headers: HeaderMap,
    Json(req): Json<CreateIncomingWebhookRequest>,
) -> Response {
    let auth = match require_auth(&state, &headers) {
        Ok(a) => a,
        Err(resp) => return resp,
    };
    if let Err(resp) = require_operator_or_admin(&auth) {
        return resp;
    }

    match state.core.create_incoming_webhook(
        req.name,
        req.channel_id,
        auth.user.id.clone(),
        req.with_signing_secret,
    ) {
        Ok(created) => {
            if let Err(err) = state.persist_snapshot() {
                return map_workdeck_error(err);
            }
            let invoke_url = format!("/api/hooks/in/{}", created.raw_token);
            let mut resp = (
                StatusCode::CREATED,
                Json(json!({
                    "webhook": created.webhook,
                    "raw_token": created.raw_token,
                    "raw_signing_secret": created.raw_signing_secret,
                    "invoke_url": invoke_url,
                })),
            )
                .into_response();
            resp.headers_mut()
                .insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
            resp
        }
        Err(err) => map_workdeck_error(err),
    }
}

async fn api_delete_incoming_webhook(
    State(state): State<ServerState>,
    headers: HeaderMap,
    Path(id): Path<String>,
) -> Response {
    let auth = match require_auth(&state, &headers) {
        Ok(a) => a,
        Err(resp) => return resp,
    };
    if let Err(resp) = require_operator_or_admin(&auth) {
        return resp;
    }

    match state.core.delete_incoming_webhook(&id) {
        Ok(webhook) => {
            if let Err(err) = state.persist_snapshot() {
                return map_workdeck_error(err);
            }
            Json(json!({ "webhook": webhook })).into_response()
        }
        Err(err) => map_workdeck_error(err),
    }
}

async fn api_hook_in(
    State(state): State<ServerState>,
    headers: HeaderMap,
    Path(token): Path<String>,
    body: Bytes,
) -> Response {
    if let Err(resp) = check_auth_rate_limit(&state, &headers, "webhook_in") {
        return resp;
    }

    if body.len() > MAX_WEBHOOK_PAYLOAD_BYTES {
        return api_error(
            StatusCode::PAYLOAD_TOO_LARGE,
            "payload_too_large",
            format!("incoming webhook payload exceeds {MAX_WEBHOOK_PAYLOAD_BYTES} byte limit"),
        );
    }

    let sig_header = headers
        .get("x-workdeck-signature-256")
        .or_else(|| headers.get("x-workdeck-signature"))
        .or_else(|| headers.get("x-hub-signature-256"))
        .and_then(|v| v.to_str().ok());

    let webhook = match state
        .core
        .authenticate_incoming_webhook_request(&token, &body, sig_header)
    {
        Ok(wh) => wh,
        Err(err) => return map_workdeck_error(err),
    };

    let raw_json: Value = match serde_json::from_slice(&body) {
        Ok(v) => v,
        Err(err) => {
            return api_error(
                StatusCode::BAD_REQUEST,
                "invalid_json",
                format!("incoming webhook body must be valid JSON: {err}"),
            );
        }
    };

    let (normalized_body, optional_title) = match normalize_incoming_webhook_payload(&raw_json) {
        Ok(pair) => pair,
        Err(err) => return map_workdeck_error(err),
    };

    let final_body = match optional_title {
        Some(title) if !normalized_body.starts_with(&title) => {
            format!("**{title}**\n{normalized_body}")
        }
        _ => normalized_body,
    };

    let input = PostMessageInput {
        channel: webhook.channel_id.clone(),
        author: format!("{} [Bot]", webhook.name),
        author_id: Some(format!("bot:{}", webhook.id)),
        body: final_body,
        thread_root_id: None,
        attachments: Vec::new(),
        card: None,
    };

    match state.core.post_message_full(input) {
        Ok(message) => {
            if let Err(err) = state.persist_snapshot() {
                return map_workdeck_error(err);
            }
            state.realtime.broadcast_event(&json!({
                "type": "message_created",
                "channel": message.channel,
                "message": message,
                "source": "incoming_webhook",
                "webhook_id": webhook.id,
            }));
            dispatch_outgoing_webhooks(
                state.clone(),
                "message.posted".to_string(),
                json!({
                    "channel": message.channel,
                    "message": message,
                    "source": "incoming_webhook",
                    "webhook_id": webhook.id,
                }),
            );
            (
                StatusCode::OK,
                Json(json!({
                    "ok": true,
                    "message_id": message.id,
                    "channel": message.channel,
                })),
            )
                .into_response()
        }
        Err(err) => map_workdeck_error(err),
    }
}

async fn api_list_outgoing_webhooks(
    State(state): State<ServerState>,
    headers: HeaderMap,
) -> Response {
    let auth = match require_auth(&state, &headers) {
        Ok(a) => a,
        Err(resp) => return resp,
    };
    if let Err(resp) = require_admin(&auth) {
        return resp;
    }

    let webhooks = match state.core.list_outgoing_webhooks() {
        Ok(w) => w,
        Err(err) => return map_workdeck_error(err),
    };
    let deliveries = match state.core.list_webhook_deliveries(None) {
        Ok(d) => d,
        Err(err) => return map_workdeck_error(err),
    };
    Json(json!({
        "webhooks": webhooks,
        "deliveries": deliveries,
    }))
    .into_response()
}

#[derive(Debug, Deserialize)]
struct CreateOutgoingWebhookRequest {
    name: String,
    url: String,
    events: Vec<String>,
}

async fn api_create_outgoing_webhook(
    State(state): State<ServerState>,
    headers: HeaderMap,
    Json(req): Json<CreateOutgoingWebhookRequest>,
) -> Response {
    let auth = match require_auth(&state, &headers) {
        Ok(a) => a,
        Err(resp) => return resp,
    };
    if let Err(resp) = require_admin(&auth) {
        return resp;
    }

    match state.core.create_outgoing_webhook(
        req.name,
        req.url,
        req.events,
        auth.user.id.clone(),
        state.allow_local_webhooks,
    ) {
        Ok(created) => {
            if let Err(err) = state.persist_snapshot() {
                return map_workdeck_error(err);
            }
            let mut resp = (
                StatusCode::CREATED,
                Json(json!({
                    "webhook": created.webhook,
                    "signing_secret": created.raw_signing_secret,
                })),
            )
                .into_response();
            resp.headers_mut()
                .insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
            resp
        }
        Err(err) => map_workdeck_error(err),
    }
}

async fn api_delete_outgoing_webhook(
    State(state): State<ServerState>,
    headers: HeaderMap,
    Path(id): Path<String>,
) -> Response {
    let auth = match require_auth(&state, &headers) {
        Ok(a) => a,
        Err(resp) => return resp,
    };
    if let Err(resp) = require_admin(&auth) {
        return resp;
    }

    match state.core.delete_outgoing_webhook(&id) {
        Ok(webhook) => {
            if let Err(err) = state.persist_snapshot() {
                return map_workdeck_error(err);
            }
            Json(json!({ "webhook": webhook })).into_response()
        }
        Err(err) => map_workdeck_error(err),
    }
}

async fn api_test_outgoing_webhook(
    State(state): State<ServerState>,
    headers: HeaderMap,
    Path(id): Path<String>,
) -> Response {
    let auth = match require_auth(&state, &headers) {
        Ok(a) => a,
        Err(resp) => return resp,
    };
    if let Err(resp) = require_admin(&auth) {
        return resp;
    }

    let snapshot = match state.core.export_snapshot() {
        Ok(s) => s,
        Err(err) => return map_workdeck_error(err),
    };
    let Some(webhook) = snapshot.outgoing_webhooks.into_iter().find(|w| w.id == id) else {
        return api_error(
            StatusCode::NOT_FOUND,
            "not_found",
            format!("outgoing webhook '{id}' not found"),
        );
    };

    let delivery = deliver_single_outgoing_webhook(
        &webhook,
        "webhook.test",
        &json!({
            "message": "Workdeck outgoing webhook test ping",
            "webhook_id": webhook.id,
            "triggered_by": auth.user.email,
        }),
        state.allow_local_webhooks,
    )
    .await;

    let _ = state.core.record_webhook_delivery(delivery.clone());
    let _ = state.persist_snapshot();

    Json(json!({ "delivery": delivery })).into_response()
}

// ---------------------------------------------------------------------------
// Team Messenger Endpoints
// ---------------------------------------------------------------------------

fn normalize_channel_slug(raw: &str) -> String {
    raw.trim().trim_start_matches('#').to_ascii_lowercase()
}

/// Returns the set of normalized channel keys that are private/direct and NOT accessible to `auth`.
fn restricted_channel_keys_for_user(
    core: &WorkdeckState,
    auth: &AuthenticatedUser,
) -> Result<BTreeSet<String>, WorkdeckError> {
    let all = core.list_all_channels()?;
    let visible = core.list_channels_for_user(&auth.user.id)?;
    let visible_ids: BTreeSet<String> = visible.into_iter().map(|c| c.id).collect();
    let mut restricted = BTreeSet::new();
    for ch in all {
        if ch.kind != ChannelKind::Public && !visible_ids.contains(&ch.id) {
            restricted.insert(normalize_channel_slug(&ch.id));
            restricted.insert(normalize_channel_slug(&ch.name));
        }
    }
    Ok(restricted)
}

async fn api_list_channels(State(state): State<ServerState>, headers: HeaderMap) -> Response {
    let auth = match require_auth(&state, &headers) {
        Ok(a) => a,
        Err(resp) => return resp,
    };
    match state.core.list_channels_for_user(&auth.user.id) {
        Ok(channels) => Json(json!({ "channels": channels })).into_response(),
        Err(err) => map_workdeck_error(err),
    }
}

#[derive(Debug, Deserialize)]
struct CreateChannelRequest {
    name: String,
    #[serde(default)]
    topic: Option<String>,
    #[serde(default)]
    kind: Option<ChannelKind>,
    #[serde(default)]
    member_ids: Option<Vec<String>>,
}

async fn api_create_channel(
    State(state): State<ServerState>,
    headers: HeaderMap,
    Json(req): Json<CreateChannelRequest>,
) -> Response {
    let auth = match require_auth(&state, &headers) {
        Ok(a) => a,
        Err(resp) => return resp,
    };
    if let Err(resp) = require_scope(&auth, "office:write") {
        return resp;
    }

    let kind = req.kind.unwrap_or(ChannelKind::Public);
    let topic = req.topic.unwrap_or_default();
    let mut member_ids = req.member_ids.unwrap_or_default();
    if !member_ids.iter().any(|m| m == &auth.user.id) {
        member_ids.push(auth.user.id.clone());
    }

    match state
        .core
        .create_channel(req.name, topic, kind, member_ids, auth.user.id.clone())
    {
        Ok(channel) => {
            if let Err(err) = state.persist_snapshot() {
                return map_workdeck_error(err);
            }
            if channel.kind == ChannelKind::Public {
                state.realtime.broadcast_event(&json!({
                    "type": "channel_created",
                    "channel": channel,
                }));
            }
            (StatusCode::CREATED, Json(json!({ "channel": channel }))).into_response()
        }
        Err(err) => map_workdeck_error(err),
    }
}

#[derive(Debug, Deserialize)]
struct CreateDmRequest {
    target_user_id: String,
}

async fn api_create_or_get_dm(
    State(state): State<ServerState>,
    headers: HeaderMap,
    Json(req): Json<CreateDmRequest>,
) -> Response {
    let auth = match require_auth(&state, &headers) {
        Ok(a) => a,
        Err(resp) => return resp,
    };
    if let Err(resp) = require_scope(&auth, "office:write") {
        return resp;
    }

    let target = match state.core.get_user(req.target_user_id.trim()) {
        Ok(Some(u)) => u.id,
        Ok(None) => {
            return api_error(
                StatusCode::NOT_FOUND,
                "user_not_found",
                format!("target user '{}' not found", req.target_user_id),
            );
        }
        Err(err) => return map_workdeck_error(err),
    };

    match state.core.create_or_get_dm(&auth.user.id, &target) {
        Ok(channel) => {
            if let Err(err) = state.persist_snapshot() {
                return map_workdeck_error(err);
            }
            Json(json!({ "channel": channel })).into_response()
        }
        Err(err) => map_workdeck_error(err),
    }
}

#[derive(Debug, Deserialize)]
struct UpdateChannelRequest {
    #[serde(default)]
    name: Option<String>,
    #[serde(default)]
    topic: Option<String>,
}

async fn api_update_channel(
    State(state): State<ServerState>,
    headers: HeaderMap,
    Path(id): Path<String>,
    Json(req): Json<UpdateChannelRequest>,
) -> Response {
    let auth = match require_auth(&state, &headers) {
        Ok(a) => a,
        Err(resp) => return resp,
    };
    if let Err(resp) = require_scope(&auth, "office:write") {
        return resp;
    }

    match state.core.update_channel(
        &id,
        &auth.user.id,
        auth.is_admin_or_owner(),
        req.name,
        req.topic,
    ) {
        Ok(channel) => {
            if let Err(err) = state.persist_snapshot() {
                return map_workdeck_error(err);
            }
            if channel.kind == ChannelKind::Public {
                state.realtime.broadcast_event(&json!({
                    "type": "channel_updated",
                    "channel_id": channel.id,
                    "channel": channel,
                }));
            }
            Json(json!({ "channel": channel })).into_response()
        }
        Err(err) => map_workdeck_error(err),
    }
}

async fn api_list_messages(
    State(state): State<ServerState>,
    headers: HeaderMap,
    uri: Uri,
) -> Response {
    let auth = match require_auth(&state, &headers) {
        Ok(a) => a,
        Err(resp) => return resp,
    };
    let channel = query_param(&uri, "channel").filter(|s| !s.trim().is_empty());
    let top_level_only = query_param(&uri, "top_level_only")
        .is_some_and(|v| matches!(v.to_ascii_lowercase().as_str(), "true" | "1"));
    let before = query_param(&uri, "before").filter(|s| !s.trim().is_empty());
    let limit_param = match query_param(&uri, "limit").filter(|s| !s.trim().is_empty()) {
        Some(raw) => match raw.trim().parse::<usize>() {
            Ok(n) => Some(n),
            Err(_) => {
                return api_error(
                    StatusCode::BAD_REQUEST,
                    "invalid_limit",
                    format!("invalid pagination limit '{raw}'"),
                );
            }
        },
        None => None,
    };

    let restricted = match restricted_channel_keys_for_user(&state.core, &auth) {
        Ok(r) => r,
        Err(err) => return map_workdeck_error(err),
    };

    if let Some(ref ch) = channel {
        if restricted.contains(&normalize_channel_slug(ch)) {
            return api_error(
                StatusCode::FORBIDDEN,
                "channel_forbidden",
                "you do not have access to this private or direct channel",
            );
        }
    }

    if before.is_some() || limit_param.is_some() {
        let limit = limit_param.unwrap_or(DEFAULT_MESSAGE_PAGE_LIMIT);
        let paginated = if channel.is_none() && !restricted.is_empty() {
            match state.core.list_messages(None) {
                Ok(all) => {
                    let visible: Vec<_> = all
                        .into_iter()
                        .filter(|m| !restricted.contains(&normalize_channel_slug(&m.channel)))
                        .collect();
                    paginate_messages(&visible, None, before.as_deref(), limit, top_level_only)
                }
                Err(err) => Err(err),
            }
        } else {
            state.core.list_messages_paginated(
                channel.as_deref(),
                before.as_deref(),
                limit,
                top_level_only,
            )
        };

        return match paginated {
            Ok((messages, next_cursor)) => Json(json!({
                "messages": messages,
                "next_cursor": next_cursor,
            }))
            .into_response(),
            Err(err) => map_workdeck_error(err),
        };
    }

    match state.core.list_messages(channel.as_deref()) {
        Ok(messages) => {
            let filtered: Vec<_> = messages
                .into_iter()
                .filter(|m| !restricted.contains(&normalize_channel_slug(&m.channel)))
                .filter(|m| !top_level_only || m.thread_root_id.is_none())
                .collect();
            Json(json!({
                "messages": filtered,
                "next_cursor": Value::Null,
            }))
            .into_response()
        }
        Err(err) => map_workdeck_error(err),
    }
}

#[derive(Debug, Deserialize)]
struct PostMessageRequest {
    #[serde(default)]
    channel: Option<String>,
    #[serde(default)]
    author: Option<String>,
    #[serde(default)]
    body: String,
    #[serde(default)]
    thread_root_id: Option<String>,
    #[serde(default)]
    attachments: Option<Vec<AttachmentRef>>,
}

async fn api_post_message(
    State(state): State<ServerState>,
    headers: HeaderMap,
    Json(req): Json<PostMessageRequest>,
) -> Response {
    let auth = match require_auth(&state, &headers) {
        Ok(a) => a,
        Err(resp) => return resp,
    };
    if let Err(resp) = require_scope(&auth, "office:write") {
        return resp;
    }

    let channel = req
        .channel
        .filter(|s| !s.trim().is_empty())
        .unwrap_or_else(|| DEFAULT_OPS_CHANNEL.to_string());

    let restricted = match restricted_channel_keys_for_user(&state.core, &auth) {
        Ok(r) => r,
        Err(err) => return map_workdeck_error(err),
    };
    if restricted.contains(&normalize_channel_slug(&channel)) {
        return api_error(
            StatusCode::FORBIDDEN,
            "channel_forbidden",
            "you do not have permission to post to this private or direct channel",
        );
    }

    let author = if auth.via_demo_fallback {
        req.author
            .filter(|s| !s.trim().is_empty())
            .unwrap_or_else(|| auth.user.email.clone())
    } else {
        auth.user.email.clone()
    };

    let input = PostMessageInput {
        channel,
        author,
        author_id: Some(auth.user.id.clone()),
        body: req.body,
        thread_root_id: req.thread_root_id,
        attachments: req.attachments.unwrap_or_default(),
        card: None,
    };

    match state.core.post_message_full(input) {
        Ok(message) => {
            if let Err(err) = state.persist_snapshot() {
                return map_workdeck_error(err);
            }
            state.realtime.broadcast_event(&json!({
                "type": "message_created",
                "channel": message.channel,
                "message": message,
            }));
            dispatch_outgoing_webhooks(
                state.clone(),
                "message.posted".to_string(),
                json!({
                    "channel": message.channel,
                    "message": message,
                }),
            );
            (StatusCode::CREATED, Json(json!({ "message": message }))).into_response()
        }
        Err(err) => map_workdeck_error(err),
    }
}

async fn api_list_message_replies(
    State(state): State<ServerState>,
    headers: HeaderMap,
    Path(id): Path<String>,
) -> Response {
    let _auth = match require_auth(&state, &headers) {
        Ok(a) => a,
        Err(resp) => return resp,
    };
    match state.core.list_thread_replies(&id) {
        Ok(replies) => Json(json!({ "replies": replies })).into_response(),
        Err(err) => map_workdeck_error(err),
    }
}

#[derive(Debug, Deserialize)]
struct ReactionRequest {
    emoji: String,
}

async fn api_toggle_message_reaction(
    State(state): State<ServerState>,
    headers: HeaderMap,
    Path(id): Path<String>,
    Json(req): Json<ReactionRequest>,
) -> Response {
    let auth = match require_auth(&state, &headers) {
        Ok(a) => a,
        Err(resp) => return resp,
    };
    if let Err(resp) = require_scope(&auth, "office:write") {
        return resp;
    }

    match state.core.toggle_reaction(&id, &req.emoji, &auth.user.id) {
        Ok(message) => {
            if let Err(err) = state.persist_snapshot() {
                return map_workdeck_error(err);
            }
            state.realtime.broadcast_event(&json!({
                "type": "reaction_updated",
                "message_id": message.id,
                "channel": message.channel,
                "emoji": req.emoji,
                "user_id": auth.user.id,
                "reactions": message.reactions,
                "message": message,
            }));
            Json(json!({ "message": message })).into_response()
        }
        Err(err) => map_workdeck_error(err),
    }
}

#[derive(Debug, Deserialize)]
struct EditMessageRequest {
    body: String,
}

async fn api_edit_message(
    State(state): State<ServerState>,
    headers: HeaderMap,
    Path(id): Path<String>,
    Json(req): Json<EditMessageRequest>,
) -> Response {
    let auth = match require_auth(&state, &headers) {
        Ok(a) => a,
        Err(resp) => return resp,
    };
    if let Err(resp) = require_scope(&auth, "office:write") {
        return resp;
    }

    match state
        .core
        .edit_message(&id, &auth.user.id, &req.body, auth.is_admin_or_owner())
    {
        Ok(message) => {
            if let Err(err) = state.persist_snapshot() {
                return map_workdeck_error(err);
            }
            state.realtime.broadcast_event(&json!({
                "type": "message_updated",
                "channel": message.channel,
                "message": message,
                "deleted": message.deleted,
            }));
            Json(json!({ "message": message })).into_response()
        }
        Err(err) => map_workdeck_error(err),
    }
}

async fn api_delete_message(
    State(state): State<ServerState>,
    headers: HeaderMap,
    Path(id): Path<String>,
) -> Response {
    let auth = match require_auth(&state, &headers) {
        Ok(a) => a,
        Err(resp) => return resp,
    };
    if let Err(resp) = require_scope(&auth, "office:write") {
        return resp;
    }

    match state
        .core
        .delete_message(&id, &auth.user.id, auth.is_admin_or_owner())
    {
        Ok(message) => {
            if let Err(err) = state.persist_snapshot() {
                return map_workdeck_error(err);
            }
            state.realtime.broadcast_event(&json!({
                "type": "message_updated",
                "channel": message.channel,
                "message": message,
                "deleted": true,
            }));
            Json(json!({ "message": message })).into_response()
        }
        Err(err) => map_workdeck_error(err),
    }
}

async fn api_mark_message_read(
    State(state): State<ServerState>,
    headers: HeaderMap,
    Path(id): Path<String>,
) -> Response {
    let auth = match require_auth(&state, &headers) {
        Ok(a) => a,
        Err(resp) => return resp,
    };

    match state.core.mark_message_read(&id, &auth.user.id) {
        Ok(read_by) => {
            if let Err(err) = state.persist_snapshot() {
                return map_workdeck_error(err);
            }
            state.realtime.broadcast_event(&json!({
                "type": "message_read",
                "message_id": id,
                "user_id": auth.user.id,
                "read_by": read_by,
            }));
            Json(json!({
                "message_id": id,
                "read_by": read_by,
            }))
            .into_response()
        }
        Err(err) => map_workdeck_error(err),
    }
}

// ---------------------------------------------------------------------------
// Enterprise Mail (Webmail, SMTP Relay, Drafts & Workspace Bridges)
// ---------------------------------------------------------------------------

fn parse_mail_folder(raw: &str) -> Option<MailFolder> {
    match raw.trim().to_ascii_lowercase().as_str() {
        "inbox" => Some(MailFolder::Inbox),
        "sent" => Some(MailFolder::Sent),
        "drafts" => Some(MailFolder::Drafts),
        "archive" => Some(MailFolder::Archive),
        "trash" => Some(MailFolder::Trash),
        _ => None,
    }
}

async fn api_list_mail(State(state): State<ServerState>, headers: HeaderMap, uri: Uri) -> Response {
    let auth = match require_auth(&state, &headers) {
        Ok(a) => a,
        Err(resp) => return resp,
    };

    let folder = match query_param(&uri, "folder") {
        Some(raw) if !raw.trim().is_empty() => match parse_mail_folder(&raw) {
            Some(f) => Some(f),
            None => {
                return api_error(
                    StatusCode::BAD_REQUEST,
                    "invalid_mail_folder",
                    format!("unknown mail folder '{raw}'"),
                );
            }
        },
        _ => None,
    };
    let starred_only = query_param(&uri, "starred")
        .is_some_and(|v| matches!(v.to_ascii_lowercase().as_str(), "true" | "1"));
    let unread_only = query_param(&uri, "unread")
        .is_some_and(|v| matches!(v.to_ascii_lowercase().as_str(), "true" | "1"));
    let q = query_param(&uri, "q").filter(|s| !s.trim().is_empty());

    let messages = match state.core.list_mail(
        &auth.user.id,
        folder,
        starred_only,
        unread_only,
        q.as_deref(),
    ) {
        Ok(m) => m,
        Err(err) => return map_workdeck_error(err),
    };
    let unread_count = match state.core.unread_mail_count(&auth.user.id) {
        Ok(c) => c,
        Err(err) => return map_workdeck_error(err),
    };

    Json(json!({
        "messages": messages,
        "unread_count": unread_count,
    }))
    .into_response()
}

async fn api_send_mail(
    State(state): State<ServerState>,
    headers: HeaderMap,
    Json(input): Json<SendMailInput>,
) -> Response {
    let auth = match require_auth(&state, &headers) {
        Ok(a) => a,
        Err(resp) => return resp,
    };
    if let Err(resp) = require_scope(&auth, "office:write") {
        return resp;
    }

    let (mut sent_msg, external_recipients) = match state.core.send_mail(
        &auth.user.id,
        &auth.user.email,
        &auth.user.display_name,
        input,
    ) {
        Ok(pair) => pair,
        Err(err) => return map_workdeck_error(err),
    };

    let external_delivery = if !external_recipients.is_empty() {
        let mail_cfg = state.core.mail_server_config().unwrap_or_default();
        let should_relay = mail_cfg.mode != MailServerMode::InternalOnly
            && !(state.core.is_demo() && is_placeholder_example_host(&mail_cfg.smtp_host));
        if should_relay {
            match send_smtp_email(
                &mail_cfg,
                &external_recipients,
                &sent_msg.subject,
                &sent_msg.body,
                sent_msg.ics_content.as_deref(),
            )
            .await
            {
                Ok(res) => {
                    let _ = state.core.update_mail_delivery_status(
                        &sent_msg.id,
                        MailDeliveryMode::SmtpOutbound,
                        "sent_smtp".to_string(),
                    );
                    let _ = state.core.record_mail_delivery_result(true, None);
                    sent_msg.delivery_status = "sent_smtp".to_string();
                    json!({
                        "status": "sent_smtp",
                        "recipients": external_recipients,
                        "server_response": res.server_response,
                        "latency_ms": res.latency_ms,
                    })
                }
                Err(err) => {
                    let status_str = format!("failed_smtp: {err}");
                    let _ = state.core.update_mail_delivery_status(
                        &sent_msg.id,
                        MailDeliveryMode::SmtpOutbound,
                        status_str.clone(),
                    );
                    let _ = state
                        .core
                        .record_mail_delivery_result(false, Some(err.clone()));
                    sent_msg.delivery_status = status_str;
                    json!({
                        "status": "failed_smtp",
                        "recipients": external_recipients,
                        "error": err,
                    })
                }
            }
        } else {
            json!({
                "status": "queued_external",
                "recipients": external_recipients,
                "note": "External SMTP relay not enabled; external recipients queued locally.",
            })
        }
    } else {
        json!({
            "status": "internal_only",
            "recipients": [],
        })
    };

    if let Err(err) = state.persist_snapshot() {
        return map_workdeck_error(err);
    }

    // Broadcast mail_received for internal workspace recipients (never disclosing BCC emails).
    if let Ok(users) = state.core.list_users() {
        let mut internal_recipient_ids = Vec::new();
        let mut seen = BTreeSet::new();
        for addr in sent_msg
            .to
            .iter()
            .chain(sent_msg.cc.iter())
            .chain(sent_msg.bcc.iter())
        {
            if let Some(u) = users
                .iter()
                .find(|u| u.active && u.email.eq_ignore_ascii_case(addr))
            {
                if seen.insert(u.id.clone()) {
                    internal_recipient_ids.push(u.id.clone());
                }
            }
        }
        if !internal_recipient_ids.is_empty() {
            state.realtime.broadcast_event(&json!({
                "type": "mail_received",
                "thread_id": sent_msg.thread_id,
                "from": sent_msg.from_address,
                "from_name": sent_msg.from_name,
                "subject": sent_msg.subject,
                "recipient_user_ids": internal_recipient_ids,
            }));
        }
    }

    (
        StatusCode::CREATED,
        Json(json!({
            "message": sent_msg,
            "external_delivery": external_delivery,
        })),
    )
        .into_response()
}

async fn api_save_mail_draft(
    State(state): State<ServerState>,
    headers: HeaderMap,
    Json(input): Json<SendMailInput>,
) -> Response {
    let auth = match require_auth(&state, &headers) {
        Ok(a) => a,
        Err(resp) => return resp,
    };
    if let Err(resp) = require_scope(&auth, "office:write") {
        return resp;
    }

    match state.core.save_mail_draft(
        &auth.user.id,
        &auth.user.email,
        &auth.user.display_name,
        input,
    ) {
        Ok(draft) => {
            if let Err(err) = state.persist_snapshot() {
                return map_workdeck_error(err);
            }
            (StatusCode::CREATED, Json(json!({ "message": draft }))).into_response()
        }
        Err(err) => map_workdeck_error(err),
    }
}

async fn api_inbound_mail(
    State(state): State<ServerState>,
    headers: HeaderMap,
    Json(input): Json<InboundMailInput>,
) -> Response {
    if let Err(resp) = check_auth_rate_limit(&state, &headers, "mail_inbound") {
        return resp;
    }

    let expected_token = std::env::var("WORKDECK_INBOUND_MAIL_TOKEN")
        .ok()
        .map(|v| v.trim().to_string())
        .filter(|v| !v.is_empty());

    let provided_token = headers
        .get("x-workdeck-inbound-token")
        .and_then(|v| v.to_str().ok())
        .map(str::trim)
        .filter(|v| !v.is_empty());

    let explicit_session = if extract_session_cookie(&headers).is_some() {
        Some(resolve_auth_with_registry(
            &state.core,
            &state.sessions,
            Some(&state.user_sessions),
            &headers,
        ))
    } else {
        None
    };

    let authorized_by_admin = matches!(
        &explicit_session,
        Some(Ok(auth)) if !auth.via_demo_fallback && auth.is_admin_or_owner()
    );

    let authorized = if let Some(provided) = provided_token {
        match expected_token.as_deref() {
            Some(expected) if constant_time_str_eq(provided, expected) => true,
            Some(_) => {
                return api_error(
                    StatusCode::UNAUTHORIZED,
                    "invalid_inbound_token",
                    "invalid X-Workdeck-Inbound-Token header",
                );
            }
            None if authorized_by_admin => true,
            None => {
                return api_error(
                    StatusCode::SERVICE_UNAVAILABLE,
                    "inbound_mail_unconfigured",
                    "WORKDECK_INBOUND_MAIL_TOKEN is not configured",
                );
            }
        }
    } else if authorized_by_admin {
        true
    } else if let Some(Ok(_non_admin)) = &explicit_session {
        return api_error(
            StatusCode::FORBIDDEN,
            "admin_required",
            "administrator or owner role or valid X-Workdeck-Inbound-Token is required",
        );
    } else if explicit_session.is_some() {
        return api_error(
            StatusCode::UNAUTHORIZED,
            "unauthorized",
            "invalid or expired session cookie",
        );
    } else if expected_token.is_some() {
        return api_error(
            StatusCode::UNAUTHORIZED,
            "unauthorized",
            "missing X-Workdeck-Inbound-Token header",
        );
    } else {
        return api_error(
            StatusCode::SERVICE_UNAVAILABLE,
            "inbound_mail_unconfigured",
            "WORKDECK_INBOUND_MAIL_TOKEN is not configured and no admin session was provided",
        );
    };

    if !authorized {
        return api_error(StatusCode::UNAUTHORIZED, "unauthorized", "unauthorized");
    }

    let delivered = match state.core.deliver_inbound_mail(input) {
        Ok(msgs) => msgs,
        Err(err) => return map_workdeck_error(err),
    };

    if !delivered.is_empty() {
        if let Err(err) = state.persist_snapshot() {
            return map_workdeck_error(err);
        }
        if let Some(first) = delivered.first() {
            let recipient_user_ids: Vec<String> =
                delivered.iter().map(|m| m.owner_user_id.clone()).collect();
            state.realtime.broadcast_event(&json!({
                "type": "mail_received",
                "thread_id": first.thread_id,
                "from": first.from_address,
                "from_name": first.from_name,
                "subject": first.subject,
                "recipient_user_ids": recipient_user_ids,
            }));
        }
    }

    let mut resp = (
        StatusCode::CREATED,
        Json(json!({
            "delivered": delivered.len(),
            "messages": delivered,
        })),
    )
        .into_response();
    resp.headers_mut()
        .insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    resp
}

#[derive(Debug, Deserialize)]
struct UpdateMailFlagsRequest {
    #[serde(default)]
    read: Option<bool>,
    #[serde(default)]
    starred: Option<bool>,
    #[serde(default)]
    folder: Option<MailFolder>,
}

async fn api_update_mail(
    State(state): State<ServerState>,
    headers: HeaderMap,
    Path(id): Path<String>,
    Json(req): Json<UpdateMailFlagsRequest>,
) -> Response {
    let auth = match require_auth(&state, &headers) {
        Ok(a) => a,
        Err(resp) => return resp,
    };

    match state
        .core
        .update_mail_flags(&auth.user.id, &id, req.read, req.starred, req.folder)
    {
        Ok(message) => {
            if let Err(err) = state.persist_snapshot() {
                return map_workdeck_error(err);
            }
            Json(json!({ "message": message })).into_response()
        }
        Err(err) => map_workdeck_error(err),
    }
}

async fn api_delete_mail(
    State(state): State<ServerState>,
    headers: HeaderMap,
    Path(id): Path<String>,
) -> Response {
    let auth = match require_auth(&state, &headers) {
        Ok(a) => a,
        Err(resp) => return resp,
    };

    match state.core.delete_mail(&auth.user.id, &id) {
        Ok(permanently_deleted) => {
            if let Err(err) = state.persist_snapshot() {
                return map_workdeck_error(err);
            }
            Json(json!({
                "deleted": true,
                "permanently_deleted": permanently_deleted,
            }))
            .into_response()
        }
        Err(err) => map_workdeck_error(err),
    }
}

async fn api_mail_to_task(
    State(state): State<ServerState>,
    headers: HeaderMap,
    Path(id): Path<String>,
) -> Response {
    let auth = match require_auth(&state, &headers) {
        Ok(a) => a,
        Err(resp) => return resp,
    };
    if let Err(resp) = require_scope(&auth, "office:write") {
        return resp;
    }

    match state.core.mail_to_task(&auth.user.id, &id) {
        Ok(task) => {
            if let Err(err) = state.persist_snapshot() {
                return map_workdeck_error(err);
            }
            state.realtime.broadcast_event(&json!({
                "type": "task_updated",
                "action": "created",
                "task_id": task.id,
                "task": task,
            }));
            (StatusCode::CREATED, Json(json!({ "task": task }))).into_response()
        }
        Err(err) => map_workdeck_error(err),
    }
}

#[derive(Debug, Deserialize)]
struct ForwardMailChannelRequest {
    channel_id: String,
}

async fn api_mail_forward_channel(
    State(state): State<ServerState>,
    headers: HeaderMap,
    Path(id): Path<String>,
    Json(req): Json<ForwardMailChannelRequest>,
) -> Response {
    let auth = match require_auth(&state, &headers) {
        Ok(a) => a,
        Err(resp) => return resp,
    };
    if let Err(resp) = require_scope(&auth, "office:write") {
        return resp;
    }

    let restricted = match restricted_channel_keys_for_user(&state.core, &auth) {
        Ok(r) => r,
        Err(err) => return map_workdeck_error(err),
    };
    if restricted.contains(&normalize_channel_slug(&req.channel_id)) {
        return api_error(
            StatusCode::FORBIDDEN,
            "channel_forbidden",
            "you do not have permission to forward mail into this private or direct channel",
        );
    }

    match state
        .core
        .forward_mail_to_channel(&auth.user.id, &id, &req.channel_id)
    {
        Ok(message) => {
            if let Err(err) = state.persist_snapshot() {
                return map_workdeck_error(err);
            }
            state.realtime.broadcast_event(&json!({
                "type": "message_created",
                "channel": message.channel,
                "message": message,
            }));
            (StatusCode::CREATED, Json(json!({ "message": message }))).into_response()
        }
        Err(err) => map_workdeck_error(err),
    }
}

// ---------------------------------------------------------------------------
// Shared Team Drive Endpoints
// ---------------------------------------------------------------------------

fn parse_drive_scope(raw: &str) -> Option<DriveScope> {
    match raw.trim().to_ascii_lowercase().as_str() {
        "company" => Some(DriveScope::Company),
        "department" => Some(DriveScope::Department),
        "personal" => Some(DriveScope::Personal),
        _ => None,
    }
}

fn hidden_personal_folder_ids(core: &WorkdeckState, user_id: &str) -> BTreeSet<String> {
    core.list_drive_folders(Some(DriveScope::Personal), None)
        .unwrap_or_default()
        .into_iter()
        .filter(|f| f.owner_id != user_id)
        .map(|f| f.id)
        .collect()
}

async fn api_list_drive_folders(
    State(state): State<ServerState>,
    headers: HeaderMap,
    uri: Uri,
) -> Response {
    let auth = match require_auth(&state, &headers) {
        Ok(a) => a,
        Err(resp) => return resp,
    };

    let scope = match query_param(&uri, "scope") {
        Some(raw) if !raw.trim().is_empty() => match parse_drive_scope(&raw) {
            Some(s) => Some(s),
            None => {
                return api_error(
                    StatusCode::BAD_REQUEST,
                    "invalid_drive_scope",
                    format!("unknown drive scope '{raw}'"),
                );
            }
        },
        _ => None,
    };
    let parent_id = query_param(&uri, "parent_id").filter(|s| !s.trim().is_empty());

    match state.core.list_drive_folders(scope, parent_id.as_deref()) {
        Ok(folders) => {
            let visible: Vec<_> = folders
                .into_iter()
                .filter(|f| f.scope != DriveScope::Personal || f.owner_id == auth.user.id)
                .collect();
            Json(json!({ "folders": visible })).into_response()
        }
        Err(err) => map_workdeck_error(err),
    }
}

#[derive(Debug, Deserialize)]
struct CreateDriveFolderRequest {
    name: String,
    #[serde(default)]
    parent_id: Option<String>,
    #[serde(default)]
    scope: DriveScope,
    #[serde(default)]
    department_id: Option<String>,
}

async fn api_create_drive_folder(
    State(state): State<ServerState>,
    headers: HeaderMap,
    Json(req): Json<CreateDriveFolderRequest>,
) -> Response {
    let auth = match require_auth(&state, &headers) {
        Ok(a) => a,
        Err(resp) => return resp,
    };
    if let Err(resp) = require_scope(&auth, "office:write") {
        return resp;
    }

    match state.core.create_drive_folder(
        req.name,
        req.parent_id,
        req.scope,
        req.department_id,
        auth.user.id.clone(),
    ) {
        Ok(folder) => {
            if let Err(err) = state.persist_snapshot() {
                return map_workdeck_error(err);
            }
            if folder.scope != DriveScope::Personal {
                state.realtime.broadcast_event(&json!({
                    "type": "drive_updated",
                    "action": "folder_created",
                    "folder": folder,
                }));
            }
            (StatusCode::CREATED, Json(json!({ "folder": folder }))).into_response()
        }
        Err(err) => map_workdeck_error(err),
    }
}

fn with_private_no_store(mut resp: Response) -> Response {
    resp.headers_mut().insert(
        header::CACHE_CONTROL,
        HeaderValue::from_static("private, no-store"),
    );
    resp
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct RenameDriveFolderRequest {
    name: String,
}

async fn api_rename_drive_folder(
    State(state): State<ServerState>,
    headers: HeaderMap,
    Path(id): Path<String>,
    body: Bytes,
) -> Response {
    let auth = match require_auth(&state, &headers) {
        Ok(a) => a,
        Err(resp) => return with_private_no_store(resp),
    };
    if let Err(resp) = require_scope(&auth, "office:write") {
        return with_private_no_store(resp);
    }

    let req: RenameDriveFolderRequest = match serde_json::from_slice(&body) {
        Ok(parsed) => parsed,
        Err(err) => {
            return with_private_no_store(api_error(
                StatusCode::BAD_REQUEST,
                "invalid_json",
                format!("invalid folder rename request body: {err}"),
            ));
        }
    };

    match state.core.rename_drive_folder(&auth.user.id, &id, req.name) {
        Ok(folder) => {
            if let Err(err) = state.persist_snapshot() {
                return with_private_no_store(map_workdeck_error(err));
            }
            if folder.scope != DriveScope::Personal {
                state.realtime.broadcast_event(&json!({
                    "type": "drive_updated",
                    "action": "folder_renamed",
                    "folder": folder,
                }));
            }
            with_private_no_store(Json(json!({ "folder": folder })).into_response())
        }
        Err(err) => with_private_no_store(map_workdeck_error(err)),
    }
}

async fn api_delete_drive_folder(
    State(state): State<ServerState>,
    headers: HeaderMap,
    Path(id): Path<String>,
) -> Response {
    let auth = match require_auth(&state, &headers) {
        Ok(a) => a,
        Err(resp) => return resp,
    };
    if let Err(resp) = require_scope(&auth, "office:write") {
        return resp;
    }

    let hidden = hidden_personal_folder_ids(&state.core, &auth.user.id);
    if hidden.contains(&id) {
        return api_error(
            StatusCode::FORBIDDEN,
            "drive_folder_forbidden",
            "cannot delete another user's personal drive folder",
        );
    }

    match state.core.delete_drive_folder(&id) {
        Ok(folder) => {
            if let Err(err) = state.persist_snapshot() {
                return map_workdeck_error(err);
            }
            Json(json!({ "deleted": true, "folder": folder })).into_response()
        }
        Err(err) => map_workdeck_error(err),
    }
}

async fn api_list_drive_files(
    State(state): State<ServerState>,
    headers: HeaderMap,
    uri: Uri,
) -> Response {
    let auth = match require_auth(&state, &headers) {
        Ok(a) => a,
        Err(resp) => return resp,
    };

    let folder_id = query_param(&uri, "folder_id").filter(|s| !s.trim().is_empty());
    let q = query_param(&uri, "q").filter(|s| !s.trim().is_empty());

    let hidden = hidden_personal_folder_ids(&state.core, &auth.user.id);
    if let Some(ref fid) = folder_id {
        if hidden.contains(fid) {
            return api_error(
                StatusCode::FORBIDDEN,
                "drive_folder_forbidden",
                "you do not have access to this personal drive folder",
            );
        }
    }

    match state
        .core
        .list_drive_files(folder_id.as_deref(), q.as_deref())
    {
        Ok(files) => {
            let visible: Vec<_> = files
                .into_iter()
                .filter(|f| !hidden.contains(&f.folder_id))
                .collect();
            Json(json!({ "files": visible })).into_response()
        }
        Err(err) => map_workdeck_error(err),
    }
}

#[derive(Debug, Deserialize)]
struct AddDriveFileRequest {
    folder_id: String,
    blob_id: String,
    #[serde(default)]
    filename: String,
    #[serde(default)]
    content_type: String,
    #[serde(default)]
    size_bytes: u64,
    #[serde(default)]
    sha256_hex: String,
    #[serde(default)]
    description: String,
}

async fn api_add_drive_file(
    State(state): State<ServerState>,
    headers: HeaderMap,
    Json(mut req): Json<AddDriveFileRequest>,
) -> Response {
    let auth = match require_auth(&state, &headers) {
        Ok(a) => a,
        Err(resp) => return resp,
    };
    if let Err(resp) = require_scope(&auth, "office:write") {
        return resp;
    }

    let hidden = hidden_personal_folder_ids(&state.core, &auth.user.id);
    if hidden.contains(req.folder_id.trim()) {
        return api_error(
            StatusCode::FORBIDDEN,
            "drive_folder_forbidden",
            "cannot add files to another user's personal drive folder",
        );
    }

    // Auto-fill missing metadata from uploaded content-addressed blob when available.
    if let Ok(Some(blob_meta)) = state.core.get_blob_meta(req.blob_id.trim()) {
        if req.filename.trim().is_empty() {
            req.filename = blob_meta.filename;
        }
        if req.content_type.trim().is_empty() {
            req.content_type = blob_meta.content_type;
        }
        if req.size_bytes == 0 {
            req.size_bytes = blob_meta.size_bytes;
        }
        if req.sha256_hex.trim().is_empty() {
            req.sha256_hex = blob_meta.sha256_hex;
        }
    }

    match state.core.add_drive_file(AddDriveFileInput {
        folder_id: req.folder_id,
        blob_id: req.blob_id,
        filename: req.filename,
        content_type: req.content_type,
        size_bytes: req.size_bytes,
        sha256_hex: req.sha256_hex,
        description: req.description,
        uploaded_by: auth.user.id.clone(),
    }) {
        Ok(file) => {
            if let Err(err) = state.persist_snapshot() {
                return map_workdeck_error(err);
            }
            state.realtime.broadcast_event(&json!({
                "type": "drive_updated",
                "action": "file_added",
                "file": file,
            }));
            (StatusCode::CREATED, Json(json!({ "file": file }))).into_response()
        }
        Err(err) => map_workdeck_error(err),
    }
}

#[derive(Debug, Deserialize)]
struct UpdateDriveFileRequest {
    #[serde(default)]
    folder_id: Option<String>,
    #[serde(default)]
    description: Option<String>,
}

async fn api_update_drive_file(
    State(state): State<ServerState>,
    headers: HeaderMap,
    Path(id): Path<String>,
    Json(req): Json<UpdateDriveFileRequest>,
) -> Response {
    let auth = match require_auth(&state, &headers) {
        Ok(a) => a,
        Err(resp) => return resp,
    };
    if let Err(resp) = require_scope(&auth, "office:write") {
        return resp;
    }

    let existing = match state.core.get_drive_file(&id) {
        Ok(f) => f,
        Err(err) => return map_workdeck_error(err),
    };
    let hidden = hidden_personal_folder_ids(&state.core, &auth.user.id);
    if hidden.contains(&existing.folder_id) {
        return api_error(
            StatusCode::FORBIDDEN,
            "drive_file_forbidden",
            "cannot modify a file inside another user's personal folder",
        );
    }

    let mut updated = existing;
    if let Some(target_folder) = req
        .folder_id
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        if hidden.contains(target_folder) {
            return api_error(
                StatusCode::FORBIDDEN,
                "drive_folder_forbidden",
                "cannot move a file into another user's personal folder",
            );
        }
        updated = match state.core.move_drive_file(&id, target_folder) {
            Ok(f) => f,
            Err(err) => return map_workdeck_error(err),
        };
    }

    if let Some(new_desc) = req.description {
        let trimmed_desc = new_desc.trim().to_string();
        if trimmed_desc != updated.description {
            updated = match state.core.describe_drive_file(&id, trimmed_desc) {
                Ok(v) => v,
                Err(e) => return map_workdeck_error(e),
            };
        }
    }

    if let Err(err) = state.persist_snapshot() {
        return map_workdeck_error(err);
    }
    Json(json!({ "file": updated })).into_response()
}

async fn api_delete_drive_file(
    State(state): State<ServerState>,
    headers: HeaderMap,
    Path(id): Path<String>,
) -> Response {
    let auth = match require_auth(&state, &headers) {
        Ok(a) => a,
        Err(resp) => return resp,
    };
    if let Err(resp) = require_scope(&auth, "office:write") {
        return resp;
    }

    let existing = match state.core.get_drive_file(&id) {
        Ok(f) => f,
        Err(err) => return map_workdeck_error(err),
    };
    let hidden = hidden_personal_folder_ids(&state.core, &auth.user.id);
    if hidden.contains(&existing.folder_id) {
        return api_error(
            StatusCode::FORBIDDEN,
            "drive_file_forbidden",
            "cannot delete a file inside another user's personal folder",
        );
    }

    match state.core.delete_drive_file(&id) {
        Ok(file) => {
            if let Err(err) = state.persist_snapshot() {
                return map_workdeck_error(err);
            }
            Json(json!({ "deleted": true, "file": file })).into_response()
        }
        Err(err) => map_workdeck_error(err),
    }
}

// ---------------------------------------------------------------------------
// Safe File Attachment Endpoints
// ---------------------------------------------------------------------------

#[derive(Debug, Deserialize)]
struct UploadFileRequest {
    filename: String,
    #[serde(default)]
    content_type: Option<String>,
    data_b64: String,
}

async fn api_upload_file(
    State(state): State<ServerState>,
    headers: HeaderMap,
    Json(req): Json<UploadFileRequest>,
) -> Response {
    let auth = match require_auth(&state, &headers) {
        Ok(a) => a,
        Err(resp) => return resp,
    };
    if let Err(resp) = require_scope(&auth, "office:write") {
        return resp;
    }

    let trimmed_b64 = req.data_b64.trim();
    // Base64 expands 3 bytes into 4 chars; reject obviously oversized strings before allocating.
    if trimmed_b64.len() > MAX_BLOB_BYTES.div_ceil(3) * 4 + 64 {
        return api_error(
            StatusCode::PAYLOAD_TOO_LARGE,
            "blob_too_large",
            format!("encoded attachment exceeds maximum allowed {MAX_BLOB_BYTES} bytes"),
        );
    }

    let bytes = match BASE64.decode(trimmed_b64) {
        Ok(b) => b,
        Err(err) => {
            return api_error(
                StatusCode::BAD_REQUEST,
                "invalid_base64",
                format!("invalid base64 payload: {err}"),
            );
        }
    };

    if bytes.len() > MAX_BLOB_BYTES {
        return api_error(
            StatusCode::PAYLOAD_TOO_LARGE,
            "blob_too_large",
            format!(
                "blob size {} bytes exceeds maximum allowed {MAX_BLOB_BYTES} bytes",
                bytes.len()
            ),
        );
    }

    let claimed_ct = req
        .content_type
        .as_deref()
        .unwrap_or("application/octet-stream");
    let stored = match state
        .blobs
        .put(&req.filename, claimed_ct, &auth.user.id, &bytes)
    {
        Ok(m) => m,
        Err(err) => return map_storage_error(err),
    };

    let meta = BlobMetadata {
        blob_id: stored.blob_id,
        filename: stored.filename,
        content_type: stored.content_type,
        size_bytes: stored.size_bytes,
        sha256_hex: stored.sha256_hex,
        uploaded_by: stored.uploaded_by,
        created_at: stored.uploaded_at,
    };

    let registered = match state.core.register_blob_meta(meta) {
        Ok(m) => m,
        Err(err) => return map_workdeck_error(err),
    };

    if let Err(err) = state.persist_snapshot() {
        return map_workdeck_error(err);
    }

    (StatusCode::CREATED, Json(json!({ "file": registered }))).into_response()
}

async fn api_upload_file_stream(
    State(state): State<ServerState>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    let auth = match require_auth(&state, &headers) {
        Ok(a) => a,
        Err(resp) => return resp,
    };
    if let Err(resp) = require_scope(&auth, "office:write") {
        return resp;
    }

    let filename = headers
        .get("x-workdeck-filename")
        .and_then(|v| v.to_str().ok())
        .map(percent_decode_header_value)
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "upload.bin".to_string());

    let content_type = headers
        .get(header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or("application/octet-stream")
        .to_string();

    let blobs = Arc::clone(&state.blobs);
    let uploader_id = auth.user.id.clone();
    let stored = match tokio::task::spawn_blocking(move || {
        blobs.put_from_reader(
            &filename,
            &content_type,
            &uploader_id,
            Cursor::new(body),
            MAX_STREAM_BLOB_BYTES,
        )
    })
    .await
    {
        Ok(Ok(m)) => m,
        Ok(Err(err)) => return map_storage_error(err),
        Err(err) => {
            return api_error(
                StatusCode::INTERNAL_SERVER_ERROR,
                "upload_task_failed",
                format!("streaming upload worker failed: {err}"),
            );
        }
    };

    let meta = BlobMetadata {
        blob_id: stored.blob_id,
        filename: stored.filename,
        content_type: stored.content_type,
        size_bytes: stored.size_bytes,
        sha256_hex: stored.sha256_hex,
        uploaded_by: stored.uploaded_by,
        created_at: stored.uploaded_at,
    };

    let registered = match state.core.register_blob_meta(meta) {
        Ok(m) => m,
        Err(err) => return map_workdeck_error(err),
    };

    if let Err(err) = state.persist_snapshot() {
        return map_workdeck_error(err);
    }

    (StatusCode::CREATED, Json(json!({ "file": registered }))).into_response()
}

async fn api_download_file(
    State(state): State<ServerState>,
    headers: HeaderMap,
    Path(blob_id): Path<String>,
) -> Response {
    let _auth = match require_auth(&state, &headers) {
        Ok(a) => a,
        Err(resp) => return resp,
    };

    let meta = match state.core.get_blob_meta(&blob_id) {
        Ok(Some(m)) => m,
        Ok(None) => {
            return api_error(
                StatusCode::NOT_FOUND,
                "blob_not_found",
                format!("file '{blob_id}' not found"),
            );
        }
        Err(err) => return map_workdeck_error(err),
    };

    let safe_ct = normalize_content_type(&meta.content_type);
    let disposition = content_disposition_for(&meta.filename, &safe_ct);

    if let Some(range_val) = headers.get(header::RANGE) {
        let range_str = range_val.to_str().unwrap_or("");
        let Some((start, end_inclusive)) = parse_single_byte_range(range_str, meta.size_bytes)
        else {
            let mut resp = api_error(
                StatusCode::RANGE_NOT_SATISFIABLE,
                "range_not_satisfiable",
                format!("requested byte range is not satisfiable for '{blob_id}'"),
            );
            resp.headers_mut()
                .insert(header::ACCEPT_RANGES, HeaderValue::from_static("bytes"));
            if let Ok(val) = HeaderValue::from_str(&format!("bytes */{}", meta.size_bytes)) {
                resp.headers_mut().insert(header::CONTENT_RANGE, val);
            }
            return resp;
        };

        let (slice, total_len) = match state
            .blobs
            .get_range(&meta.sha256_hex, start, end_inclusive)
        {
            Ok(pair) => pair,
            Err(StorageError::BlobNotFound(_)) => {
                return api_error(
                    StatusCode::NOT_FOUND,
                    "blob_not_found",
                    format!("blob payload for '{blob_id}' is missing from storage"),
                );
            }
            Err(err) => return map_storage_error(err),
        };

        let slice_len = slice.len();
        let actual_end =
            start.saturating_add(u64::try_from(slice_len).unwrap_or(0).saturating_sub(1));
        let mut resp = (StatusCode::PARTIAL_CONTENT, slice).into_response();
        let resp_headers = resp.headers_mut();
        if let Ok(val) = HeaderValue::from_str(&safe_ct) {
            resp_headers.insert(header::CONTENT_TYPE, val);
        }
        if let Ok(val) = HeaderValue::from_str(&disposition) {
            resp_headers.insert(header::CONTENT_DISPOSITION, val);
        }
        resp_headers.insert(header::ACCEPT_RANGES, HeaderValue::from_static("bytes"));
        if let Ok(val) = HeaderValue::from_str(&format!("bytes {start}-{actual_end}/{total_len}")) {
            resp_headers.insert(header::CONTENT_RANGE, val);
        }
        if let Ok(val) = HeaderValue::from_str(&slice_len.to_string()) {
            resp_headers.insert(header::CONTENT_LENGTH, val);
        }
        resp_headers.insert(
            header::X_CONTENT_TYPE_OPTIONS,
            HeaderValue::from_static("nosniff"),
        );
        resp_headers.insert(
            header::CACHE_CONTROL,
            HeaderValue::from_static("private, max-age=3600"),
        );
        return resp;
    }

    let bytes = match state.blobs.get_bytes(&meta.sha256_hex) {
        Ok(Some(b)) => b,
        Ok(None) => {
            return api_error(
                StatusCode::NOT_FOUND,
                "blob_not_found",
                format!("blob payload for '{blob_id}' is missing from storage"),
            );
        }
        Err(err) => return map_storage_error(err),
    };

    let mut resp = (StatusCode::OK, bytes).into_response();
    let resp_headers = resp.headers_mut();
    if let Ok(val) = HeaderValue::from_str(&safe_ct) {
        resp_headers.insert(header::CONTENT_TYPE, val);
    }
    if let Ok(val) = HeaderValue::from_str(&disposition) {
        resp_headers.insert(header::CONTENT_DISPOSITION, val);
    }
    resp_headers.insert(header::ACCEPT_RANGES, HeaderValue::from_static("bytes"));
    resp_headers.insert(
        header::X_CONTENT_TYPE_OPTIONS,
        HeaderValue::from_static("nosniff"),
    );
    resp_headers.insert(
        header::CACHE_CONTROL,
        HeaderValue::from_static("private, max-age=3600"),
    );
    resp
}

// ---------------------------------------------------------------------------
// Collaborative Docs, Spaces, Comments, History & Backlinks
// ---------------------------------------------------------------------------

#[derive(Debug, Serialize)]
struct DocumentView {
    id: String,
    uri: String,
    doc_ref: workgraph_schema::EntityRef,
    title: String,
    revision: u64,
    blocks: Vec<workgraph_schema::Block>,
    document: Document,
    markdown: String,
    anchored_markdown: String,
}

impl From<Document> for DocumentView {
    fn from(doc: Document) -> Self {
        let id = doc.doc_ref.id.clone();
        let uri = doc.doc_ref.to_uri();
        let doc_ref = doc.doc_ref.clone();
        let title = doc.title.clone();
        let revision = doc.revision;
        let blocks = doc.blocks.clone();
        let markdown = doc.render_markdown();
        let anchored_markdown = doc.render_markdown_with_anchors();
        Self {
            id,
            uri,
            doc_ref,
            title,
            revision,
            blocks,
            document: doc,
            markdown,
            anchored_markdown,
        }
    }
}

async fn api_list_doc_spaces(State(state): State<ServerState>, headers: HeaderMap) -> Response {
    let _auth = match require_auth(&state, &headers) {
        Ok(a) => a,
        Err(resp) => return resp,
    };
    match state.core.list_doc_spaces() {
        Ok(spaces) => Json(json!({ "spaces": spaces })).into_response(),
        Err(err) => map_workdeck_error(err),
    }
}

#[derive(Debug, Deserialize)]
struct CreateDocSpaceRequest {
    name: String,
    #[serde(default)]
    description: String,
}

async fn api_create_doc_space(
    State(state): State<ServerState>,
    headers: HeaderMap,
    Json(req): Json<CreateDocSpaceRequest>,
) -> Response {
    let auth = match require_auth(&state, &headers) {
        Ok(a) => a,
        Err(resp) => return resp,
    };
    if let Err(resp) = require_scope(&auth, "office:write") {
        return resp;
    }

    match state.core.create_doc_space(req.name, req.description) {
        Ok(space) => {
            if let Err(err) = state.persist_snapshot() {
                return map_workdeck_error(err);
            }
            state.realtime.broadcast_event(&json!({
                "type": "doc_updated",
                "action": "space_created",
                "space": space,
            }));
            (StatusCode::CREATED, Json(json!({ "space": space }))).into_response()
        }
        Err(err) => map_workdeck_error(err),
    }
}

async fn api_list_docs(State(state): State<ServerState>, headers: HeaderMap) -> Response {
    let _auth = match require_auth(&state, &headers) {
        Ok(a) => a,
        Err(resp) => return resp,
    };
    match state.core.list_documents() {
        Ok(docs) => {
            let views: Vec<DocumentView> = docs.into_iter().map(DocumentView::from).collect();
            Json(json!({ "documents": views })).into_response()
        }
        Err(err) => map_workdeck_error(err),
    }
}

fn encode_rfc5987_attr_value(input: &str) -> String {
    const HEX: &[u8; 16] = b"0123456789ABCDEF";
    let mut out = String::with_capacity(input.len() * 3);
    for &byte in input.as_bytes() {
        let is_attr_char = byte.is_ascii_alphanumeric()
            || matches!(
                byte,
                b'!' | b'#' | b'$' | b'&' | b'+' | b'-' | b'.' | b'^' | b'_' | b'`' | b'|' | b'~'
            );
        if is_attr_char {
            out.push(char::from(byte));
        } else {
            out.push('%');
            out.push(char::from(HEX[usize::from(byte >> 4)]));
            out.push(char::from(HEX[usize::from(byte & 0x0F)]));
        }
    }
    out
}

const MAX_MARKDOWN_EXPORT_FILENAME_BYTES: usize = 120;
const MAX_MARKDOWN_EXPORT_STEM_BYTES: usize = MAX_MARKDOWN_EXPORT_FILENAME_BYTES - 3; // ".md"

fn is_bidi_formatting_control(ch: char) -> bool {
    matches!(
        ch,
        '\u{202A}'..='\u{202E}' | '\u{2066}'..='\u{2069}' | '\u{200E}' | '\u{200F}' | '\u{061C}'
    )
}

fn is_windows_invalid_or_header_sep(ch: char) -> bool {
    matches!(
        ch,
        '<' | '>' | ':' | '"' | '/' | '\\' | '|' | '?' | '*' | ';'
    )
}

fn is_windows_reserved_device_stem(stem: &str) -> bool {
    let primary = stem
        .split('.')
        .next()
        .unwrap_or("")
        .trim_matches(|c: char| c.is_whitespace() || c == '.');
    let upper = primary.to_ascii_uppercase();
    matches!(
        upper.as_str(),
        "CON"
            | "PRN"
            | "AUX"
            | "NUL"
            | "COM1"
            | "COM2"
            | "COM3"
            | "COM4"
            | "COM5"
            | "COM6"
            | "COM7"
            | "COM8"
            | "COM9"
            | "LPT1"
            | "LPT2"
            | "LPT3"
            | "LPT4"
            | "LPT5"
            | "LPT6"
            | "LPT7"
            | "LPT8"
            | "LPT9"
    )
}

fn truncate_utf8_on_char_boundary(input: &str, max_bytes: usize) -> &str {
    if input.len() <= max_bytes {
        return input;
    }
    let mut end = max_bytes;
    while end > 0 && !input.is_char_boundary(end) {
        end -= 1;
    }
    &input[..end]
}

fn sanitize_non_reserved_stem(raw_stem: &str, fallback: &str) -> String {
    let mut stem = truncate_utf8_on_char_boundary(raw_stem, MAX_MARKDOWN_EXPORT_STEM_BYTES)
        .trim_matches(|c: char| c.is_whitespace() || c == '.')
        .to_owned();
    while stem.contains("..") {
        stem = stem.replace("..", "_");
    }
    stem = stem
        .trim_matches(|c: char| c.is_whitespace() || c == '.')
        .to_owned();
    if stem.is_empty() {
        return fallback.to_owned();
    }
    if is_windows_reserved_device_stem(&stem) {
        let prefixed = format!("doc-{stem}");
        let capped = truncate_utf8_on_char_boundary(&prefixed, MAX_MARKDOWN_EXPORT_STEM_BYTES)
            .trim_matches(|c: char| c.is_whitespace() || c == '.')
            .to_owned();
        if capped.is_empty() || is_windows_reserved_device_stem(&capped) {
            return fallback.to_owned();
        }
        return capped;
    }
    stem
}

fn build_markdown_export_disposition(doc_id: &str, raw_title: &str) -> String {
    let safe_id_raw: String = doc_id
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_'))
        .take(64)
        .collect();
    let fallback_stem = sanitize_non_reserved_stem(&safe_id_raw, "document");

    let mut clean_unicode_base: String = raw_title
        .chars()
        .filter(|&c| {
            !c.is_control()
                && !is_bidi_formatting_control(c)
                && !is_windows_invalid_or_header_sep(c)
        })
        .collect();
    while clean_unicode_base.contains("..") {
        clean_unicode_base = clean_unicode_base.replace("..", "_");
    }
    let clean_unicode_base = clean_unicode_base
        .trim_matches(|c: char| c.is_whitespace() || c == '.')
        .to_owned();
    let without_ext = clean_unicode_base
        .strip_suffix(".md")
        .or_else(|| clean_unicode_base.strip_suffix(".MD"))
        .unwrap_or(&clean_unicode_base);

    let unicode_stem = sanitize_non_reserved_stem(without_ext, &fallback_stem);
    let unicode_filename = format!("{unicode_stem}.md");

    let mut ascii_buf = String::with_capacity(unicode_stem.len());
    let mut has_ascii_alnum = false;
    for ch in unicode_stem.chars() {
        if ch.is_ascii_alphanumeric() {
            has_ascii_alnum = true;
            ascii_buf.push(ch);
        } else if matches!(ch, '-' | '_') {
            ascii_buf.push(ch);
        } else if ch == '.' {
            if !ascii_buf.ends_with('.') && !ascii_buf.is_empty() {
                ascii_buf.push('.');
            }
        } else if ch.is_ascii_whitespace() {
            if !ascii_buf.ends_with('-') && !ascii_buf.is_empty() {
                ascii_buf.push('-');
            }
        } else if !ascii_buf.ends_with('_') && !ascii_buf.is_empty() {
            ascii_buf.push('_');
        }
    }
    let trimmed_ascii = ascii_buf
        .trim_matches(|c: char| matches!(c, '-' | '_' | '.'))
        .to_owned();
    let ascii_stem = if has_ascii_alnum && !trimmed_ascii.is_empty() {
        sanitize_non_reserved_stem(&trimmed_ascii, &fallback_stem)
    } else {
        fallback_stem
    };
    let ascii_filename = format!("{ascii_stem}.md");

    let encoded_utf8 = encode_rfc5987_attr_value(&unicode_filename);
    format!("attachment; filename=\"{ascii_filename}\"; filename*=UTF-8''{encoded_utf8}")
}

async fn api_export_doc_markdown(
    State(state): State<ServerState>,
    headers: HeaderMap,
    Path(id): Path<String>,
) -> Response {
    let auth = match require_auth(&state, &headers) {
        Ok(a) => a,
        Err(resp) => return with_private_no_store(resp),
    };
    if let Err(resp) = require_scope(&auth, "office:read") {
        return with_private_no_store(resp);
    }

    let doc = match state.core.get_document(&id) {
        Ok(d) => d,
        Err(err) => return with_private_no_store(map_workdeck_error(err)),
    };
    let markdown = doc.render_markdown();
    let disposition = build_markdown_export_disposition(&doc.doc_ref.id, &doc.title);
    let disposition_val = HeaderValue::from_str(&disposition)
        .unwrap_or_else(|_| HeaderValue::from_static("attachment; filename=\"document.md\""));

    let mut resp = (StatusCode::OK, markdown).into_response();
    let resp_headers = resp.headers_mut();
    resp_headers.insert(
        header::CONTENT_TYPE,
        HeaderValue::from_static("text/markdown; charset=utf-8"),
    );
    resp_headers.insert(header::CONTENT_DISPOSITION, disposition_val);
    resp_headers.insert(
        header::X_CONTENT_TYPE_OPTIONS,
        HeaderValue::from_static("nosniff"),
    );
    with_private_no_store(resp)
}

async fn api_list_notifications(State(state): State<ServerState>, headers: HeaderMap) -> Response {
    let auth = match require_auth(&state, &headers) {
        Ok(a) => a,
        Err(resp) => return with_private_no_store(resp),
    };
    if let Err(resp) = require_scope(&auth, "office:read") {
        return with_private_no_store(resp);
    }

    match state.core.list_notifications(&auth.user.id, Utc::now()) {
        Ok(feed) => with_private_no_store(Json(feed).into_response()),
        Err(err) => with_private_no_store(map_workdeck_error(err)),
    }
}

async fn api_get_doc(
    State(state): State<ServerState>,
    headers: HeaderMap,
    Path(id): Path<String>,
) -> Response {
    let _auth = match require_auth(&state, &headers) {
        Ok(a) => a,
        Err(resp) => return resp,
    };
    match state.core.get_document(&id) {
        Ok(doc) => {
            let view = DocumentView::from(doc);
            let links = state.core.backlinks(&view.uri).ok();
            Json(json!({
                "id": view.id,
                "uri": view.uri,
                "doc_ref": view.doc_ref,
                "title": view.title,
                "revision": view.revision,
                "blocks": view.blocks,
                "document": view.document,
                "markdown": view.markdown,
                "anchored_markdown": view.anchored_markdown,
                "incoming": links.as_ref().map(|b| &b.incoming),
                "outgoing": links.as_ref().map(|b| &b.outgoing),
            }))
            .into_response()
        }
        Err(err) => map_workdeck_error(err),
    }
}

#[derive(Debug, Deserialize)]
struct ImportMarkdownRequest {
    id: String,
    markdown: String,
    #[serde(default)]
    summary: Option<String>,
}

async fn api_import_markdown(
    State(state): State<ServerState>,
    headers: HeaderMap,
    Json(req): Json<ImportMarkdownRequest>,
) -> Response {
    let auth = match require_auth(&state, &headers) {
        Ok(a) => a,
        Err(resp) => return resp,
    };
    if let Err(resp) = require_scope(&auth, "office:write") {
        return resp;
    }

    let summary = req
        .summary
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or("Imported Markdown document");

    match state
        .core
        .import_markdown_with_author(&req.id, &req.markdown, &auth.user.email, summary)
    {
        Ok(doc) => {
            if let Err(err) = state.persist_snapshot() {
                return map_workdeck_error(err);
            }
            let view = DocumentView::from(doc);
            state.realtime.broadcast_event(&json!({
                "type": "doc_updated",
                "action": "imported",
                "doc_id": view.id,
                "title": view.title,
                "revision": view.revision,
            }));
            (StatusCode::CREATED, Json(view)).into_response()
        }
        Err(err) => map_workdeck_error(err),
    }
}

async fn api_patch_doc(
    State(state): State<ServerState>,
    headers: HeaderMap,
    Path(id): Path<String>,
    Json(patch): Json<DocumentPatch>,
) -> Response {
    let auth = match require_auth(&state, &headers) {
        Ok(a) => a,
        Err(resp) => return resp,
    };
    if let Err(resp) = require_scope(&auth, "office:write") {
        return resp;
    }

    match state.core.patch_document(&id, &patch) {
        Ok(doc) => {
            if let Err(err) = state.persist_snapshot() {
                return map_workdeck_error(err);
            }
            let view = DocumentView::from(doc);
            state.realtime.broadcast_event(&json!({
                "type": "doc_updated",
                "action": "patched",
                "doc_id": view.id,
                "title": view.title,
                "revision": view.revision,
            }));
            Json(view).into_response()
        }
        Err(err) => map_workdeck_error(err),
    }
}

async fn api_list_doc_comments(
    State(state): State<ServerState>,
    headers: HeaderMap,
    Path(id): Path<String>,
) -> Response {
    let _auth = match require_auth(&state, &headers) {
        Ok(a) => a,
        Err(resp) => return resp,
    };
    match state.core.list_doc_comments(&id) {
        Ok(comments) => Json(json!({ "comments": comments })).into_response(),
        Err(err) => map_workdeck_error(err),
    }
}

#[derive(Debug, Deserialize)]
struct AddDocCommentRequest {
    body: String,
}

async fn api_add_doc_comment(
    State(state): State<ServerState>,
    headers: HeaderMap,
    Path(id): Path<String>,
    Json(req): Json<AddDocCommentRequest>,
) -> Response {
    let auth = match require_auth(&state, &headers) {
        Ok(a) => a,
        Err(resp) => return resp,
    };
    if let Err(resp) = require_scope(&auth, "office:write") {
        return resp;
    }

    match state.core.add_doc_comment(&id, &auth.user.id, &req.body) {
        Ok(comment) => {
            if let Err(err) = state.persist_snapshot() {
                return map_workdeck_error(err);
            }
            state.realtime.broadcast_event(&json!({
                "type": "doc_updated",
                "action": "comment_added",
                "doc_id": id,
                "comment": comment,
            }));
            (StatusCode::CREATED, Json(json!({ "comment": comment }))).into_response()
        }
        Err(err) => map_workdeck_error(err),
    }
}

async fn api_doc_history(
    State(state): State<ServerState>,
    headers: HeaderMap,
    Path(id): Path<String>,
) -> Response {
    let _auth = match require_auth(&state, &headers) {
        Ok(a) => a,
        Err(resp) => return resp,
    };
    match state.core.list_doc_history(&id) {
        Ok(history) => Json(json!({ "history": history })).into_response(),
        Err(err) => map_workdeck_error(err),
    }
}

async fn api_backlinks(State(state): State<ServerState>, headers: HeaderMap, uri: Uri) -> Response {
    let _auth = match require_auth(&state, &headers) {
        Ok(a) => a,
        Err(resp) => return resp,
    };
    let Some(target_uri) = query_param(&uri, "uri") else {
        return api_error(
            StatusCode::BAD_REQUEST,
            "missing_uri",
            "query parameter 'uri' is required (e.g., ?uri=workgraph://endpoint/panel-room-301)",
        );
    };
    match state.core.backlinks(&target_uri) {
        Ok(view) => Json(view).into_response(),
        Err(err) => map_workdeck_error(err),
    }
}

// ---------------------------------------------------------------------------
// Kanban Tasks Endpoints
// ---------------------------------------------------------------------------

async fn api_list_tasks(
    State(state): State<ServerState>,
    headers: HeaderMap,
    uri: Uri,
) -> Response {
    let _auth = match require_auth(&state, &headers) {
        Ok(a) => a,
        Err(resp) => return resp,
    };

    let status = match query_param(&uri, "status") {
        Some(raw) if !raw.trim().is_empty() => match parse_task_status(&raw) {
            Some(s) => Some(s),
            None => {
                return api_error(
                    StatusCode::BAD_REQUEST,
                    "invalid_status",
                    format!("unknown task status '{raw}'"),
                );
            }
        },
        _ => None,
    };
    let priority = match query_param(&uri, "priority") {
        Some(raw) if !raw.trim().is_empty() => match parse_task_priority(&raw) {
            Some(p) => Some(p),
            None => {
                return api_error(
                    StatusCode::BAD_REQUEST,
                    "invalid_priority",
                    format!("unknown task priority '{raw}'"),
                );
            }
        },
        _ => None,
    };
    let assignee_id = query_param(&uri, "assignee_id").filter(|s| !s.trim().is_empty());
    let label = query_param(&uri, "label").filter(|s| !s.trim().is_empty());

    let filter = TaskFilter {
        status,
        priority,
        assignee_id,
        label,
    };

    match state.core.list_tasks(Some(&filter)) {
        Ok(tasks) => Json(json!({ "tasks": tasks })).into_response(),
        Err(err) => map_workdeck_error(err),
    }
}

#[derive(Debug, Deserialize)]
struct CreateTaskRequest {
    title: String,
    #[serde(default)]
    description: String,
    #[serde(default)]
    status: TaskStatus,
    #[serde(default)]
    priority: TaskPriority,
    #[serde(default)]
    assignee_id: Option<String>,
    #[serde(default)]
    due_date: Option<String>,
    #[serde(default)]
    labels: Vec<String>,
    #[serde(default)]
    linked_entities: Vec<Value>,
}

async fn api_create_task(
    State(state): State<ServerState>,
    headers: HeaderMap,
    Json(req): Json<CreateTaskRequest>,
) -> Response {
    let auth = match require_auth(&state, &headers) {
        Ok(a) => a,
        Err(resp) => return resp,
    };
    if let Err(resp) = require_scope(&auth, "office:write") {
        return resp;
    }

    let linked_entities = match parse_entity_refs(req.linked_entities) {
        Ok(v) => v,
        Err(err) => return map_workdeck_error(err),
    };

    let input = CreateTaskInput {
        title: req.title,
        description: req.description,
        status: req.status,
        priority: req.priority,
        assignee_id: req.assignee_id,
        creator_id: auth.user.id.clone(),
        due_date: req.due_date,
        labels: req.labels,
        linked_entities,
    };

    match state.core.create_task(input) {
        Ok(task) => {
            if let Err(err) = state.persist_snapshot() {
                return map_workdeck_error(err);
            }
            state.realtime.broadcast_event(&json!({
                "type": "task_updated",
                "action": "created",
                "task_id": task.id,
                "task": task,
            }));
            dispatch_outgoing_webhooks(
                state.clone(),
                "task.created".to_string(),
                json!({ "task": task }),
            );
            (StatusCode::CREATED, Json(json!({ "task": task }))).into_response()
        }
        Err(err) => map_workdeck_error(err),
    }
}

fn deserialize_nullable_string<'de, D>(deserializer: D) -> Result<Option<Option<String>>, D::Error>
where
    D: Deserializer<'de>,
{
    Ok(Some(Option::<String>::deserialize(deserializer)?))
}

#[derive(Debug, Deserialize)]
struct UpdateTaskRequest {
    #[serde(default)]
    title: Option<String>,
    #[serde(default)]
    description: Option<String>,
    #[serde(default)]
    status: Option<TaskStatus>,
    #[serde(default)]
    priority: Option<TaskPriority>,
    #[serde(default, deserialize_with = "deserialize_nullable_string")]
    assignee_id: Option<Option<String>>,
    #[serde(default, deserialize_with = "deserialize_nullable_string")]
    due_date: Option<Option<String>>,
    #[serde(default)]
    labels: Option<Vec<String>>,
    #[serde(default)]
    linked_entities: Option<Vec<Value>>,
}

async fn api_update_task(
    State(state): State<ServerState>,
    headers: HeaderMap,
    Path(id): Path<String>,
    Json(req): Json<UpdateTaskRequest>,
) -> Response {
    let auth = match require_auth(&state, &headers) {
        Ok(a) => a,
        Err(resp) => return resp,
    };
    if let Err(resp) = require_scope(&auth, "office:write") {
        return resp;
    }

    let linked_entities = match req.linked_entities {
        Some(items) => match parse_entity_refs(items) {
            Ok(v) => Some(v),
            Err(err) => return map_workdeck_error(err),
        },
        None => None,
    };

    let update = TaskUpdate {
        title: req.title,
        description: req.description,
        status: req.status,
        priority: req.priority,
        assignee_id: req.assignee_id,
        due_date: req.due_date,
        labels: req.labels,
        linked_entities,
    };

    match state.core.update_task(&id, update) {
        Ok(task) => {
            if let Err(err) = state.persist_snapshot() {
                return map_workdeck_error(err);
            }
            state.realtime.broadcast_event(&json!({
                "type": "task_updated",
                "action": "updated",
                "task_id": task.id,
                "task": task,
            }));
            dispatch_outgoing_webhooks(
                state.clone(),
                "task.updated".to_string(),
                json!({ "task": task }),
            );
            Json(json!({ "task": task })).into_response()
        }
        Err(err) => map_workdeck_error(err),
    }
}

async fn api_delete_task(
    State(state): State<ServerState>,
    headers: HeaderMap,
    Path(id): Path<String>,
) -> Response {
    let auth = match require_auth(&state, &headers) {
        Ok(a) => a,
        Err(resp) => return resp,
    };
    if let Err(resp) = require_scope(&auth, "office:write") {
        return resp;
    }

    match state.core.delete_task(&id) {
        Ok(task) => {
            if let Err(err) = state.persist_snapshot() {
                return map_workdeck_error(err);
            }
            state.realtime.broadcast_event(&json!({
                "type": "task_updated",
                "action": "deleted",
                "task_id": task.id,
                "task": task,
            }));
            Json(json!({ "task": task })).into_response()
        }
        Err(err) => map_workdeck_error(err),
    }
}

// ---------------------------------------------------------------------------
// Multi-Stage OA Approvals Endpoints
// ---------------------------------------------------------------------------

async fn api_list_approval_templates(
    State(state): State<ServerState>,
    headers: HeaderMap,
) -> Response {
    let _auth = match require_auth(&state, &headers) {
        Ok(a) => a,
        Err(resp) => return resp,
    };
    match state.core.list_approval_templates() {
        Ok(templates) => Json(json!({ "templates": templates })).into_response(),
        Err(err) => map_workdeck_error(err),
    }
}

async fn api_list_approvals(
    State(state): State<ServerState>,
    headers: HeaderMap,
    uri: Uri,
) -> Response {
    let _auth = match require_auth(&state, &headers) {
        Ok(a) => a,
        Err(resp) => return resp,
    };

    let status = match query_param(&uri, "status") {
        Some(raw) if !raw.trim().is_empty() => match parse_approval_status(&raw) {
            Some(s) => Some(s),
            None => {
                return api_error(
                    StatusCode::BAD_REQUEST,
                    "invalid_status",
                    format!("unknown approval status '{raw}'"),
                );
            }
        },
        _ => None,
    };

    match state.core.list_approvals(status) {
        Ok(approvals) => Json(json!({ "approvals": approvals })).into_response(),
        Err(err) => map_workdeck_error(err),
    }
}

#[derive(Debug, Deserialize)]
struct SubmitApprovalRequest {
    template_id: String,
    category: ApprovalCategory,
    title: String,
    #[serde(default)]
    fields: BTreeMap<String, String>,
    #[serde(default)]
    attachments: Vec<AttachmentRef>,
    #[serde(default)]
    stages: Vec<ApprovalStageInput>,
}

async fn api_submit_approval(
    State(state): State<ServerState>,
    headers: HeaderMap,
    Json(req): Json<SubmitApprovalRequest>,
) -> Response {
    let auth = match require_auth(&state, &headers) {
        Ok(a) => a,
        Err(resp) => return resp,
    };
    if let Err(resp) = require_scope(&auth, "office:write") {
        return resp;
    }

    let mut stages = req.stages;
    if stages.is_empty() {
        // Derive default stages from template roles when caller omits explicit stage assignments.
        if let (Ok(templates), Ok(users)) = (
            state.core.list_approval_templates(),
            state.core.list_users(),
        ) {
            if let Some(tpl) = templates.iter().find(|t| t.id == req.template_id) {
                for (idx, role) in tpl.default_approver_roles.iter().enumerate() {
                    if let Some(approver) = users.iter().find(|u| u.active && u.role == *role) {
                        stages.push(ApprovalStageInput {
                            label: format!("Stage {} ({})", idx + 1, role.as_str()),
                            approver_id: approver.id.clone(),
                        });
                    }
                }
            }
        }
    }

    let input = SubmitApprovalInput {
        template_id: req.template_id,
        category: req.category,
        title: req.title,
        requester_id: auth.user.id.clone(),
        fields: req.fields,
        attachments: req.attachments,
        stages,
    };

    match state.core.submit_approval(input) {
        Ok(approval) => {
            if let Err(err) = state.persist_snapshot() {
                return map_workdeck_error(err);
            }
            state.realtime.broadcast_event(&json!({
                "type": "approval_updated",
                "action": "submitted",
                "approval_id": approval.id,
                "approval": approval,
            }));
            dispatch_outgoing_webhooks(
                state.clone(),
                "approval.submitted".to_string(),
                json!({ "approval": approval }),
            );
            (StatusCode::CREATED, Json(json!({ "approval": approval }))).into_response()
        }
        Err(err) => map_workdeck_error(err),
    }
}

#[derive(Debug, Deserialize)]
struct DecideApprovalRequest {
    approved: bool,
    #[serde(default)]
    comment: Option<String>,
}

async fn api_decide_approval(
    State(state): State<ServerState>,
    headers: HeaderMap,
    Path(id): Path<String>,
    Json(req): Json<DecideApprovalRequest>,
) -> Response {
    let auth = match require_auth(&state, &headers) {
        Ok(a) => a,
        Err(resp) => return resp,
    };
    if let Err(resp) = require_scope(&auth, "approval:decide") {
        return resp;
    }

    match state
        .core
        .decide_approval(&id, &auth.user.id, req.approved, req.comment)
    {
        Ok(approval) => {
            if let Err(err) = state.persist_snapshot() {
                return map_workdeck_error(err);
            }
            state.realtime.broadcast_event(&json!({
                "type": "approval_updated",
                "action": "decided",
                "approval_id": approval.id,
                "approval": approval,
            }));
            dispatch_outgoing_webhooks(
                state.clone(),
                "approval.decided".to_string(),
                json!({ "approval": approval }),
            );
            Json(json!({ "approval": approval })).into_response()
        }
        Err(err) => map_workdeck_error(err),
    }
}

async fn api_cancel_approval(
    State(state): State<ServerState>,
    headers: HeaderMap,
    Path(id): Path<String>,
) -> Response {
    let auth = match require_auth(&state, &headers) {
        Ok(a) => a,
        Err(resp) => return resp,
    };
    if let Err(resp) = require_scope(&auth, "office:write") {
        return resp;
    }

    match state.core.cancel_approval(&id, &auth.user.id) {
        Ok(approval) => {
            if let Err(err) = state.persist_snapshot() {
                return map_workdeck_error(err);
            }
            state.realtime.broadcast_event(&json!({
                "type": "approval_updated",
                "action": "cancelled",
                "approval_id": approval.id,
                "approval": approval,
            }));
            Json(json!({ "approval": approval })).into_response()
        }
        Err(err) => map_workdeck_error(err),
    }
}

// ---------------------------------------------------------------------------
// Calendar & Smart Conference Room Booking Endpoints
// ---------------------------------------------------------------------------

async fn api_list_calendar_events(
    State(state): State<ServerState>,
    headers: HeaderMap,
    uri: Uri,
) -> Response {
    let _auth = match require_auth(&state, &headers) {
        Ok(a) => a,
        Err(resp) => return resp,
    };

    let from = match query_param(&uri, "from") {
        Some(raw) if !raw.trim().is_empty() => match DateTime::parse_from_rfc3339(raw.trim()) {
            Ok(dt) => Some(dt.with_timezone(&Utc)),
            Err(err) => {
                return api_error(
                    StatusCode::BAD_REQUEST,
                    "invalid_timestamp",
                    format!("invalid 'from' RFC3339 timestamp: {err}"),
                );
            }
        },
        _ => None,
    };
    let to = match query_param(&uri, "to") {
        Some(raw) if !raw.trim().is_empty() => match DateTime::parse_from_rfc3339(raw.trim()) {
            Ok(dt) => Some(dt.with_timezone(&Utc)),
            Err(err) => {
                return api_error(
                    StatusCode::BAD_REQUEST,
                    "invalid_timestamp",
                    format!("invalid 'to' RFC3339 timestamp: {err}"),
                );
            }
        },
        _ => None,
    };
    let room_panel_id = query_param(&uri, "room_panel_id").filter(|s| !s.trim().is_empty());

    match state
        .core
        .list_calendar_events(from, to, room_panel_id.as_deref())
    {
        Ok(events) => Json(json!({ "events": events })).into_response(),
        Err(err) => map_workdeck_error(err),
    }
}

#[derive(Debug, Deserialize)]
struct CreateCalendarEventRequest {
    title: String,
    #[serde(default)]
    description: String,
    #[serde(default, alias = "attendees")]
    attendee_ids: Vec<String>,
    start_at: DateTime<Utc>,
    end_at: DateTime<Utc>,
    #[serde(default)]
    room_panel_id: Option<String>,
    #[serde(default)]
    meeting_room_code: Option<String>,
    #[serde(default)]
    send_invites: bool,
}

async fn api_create_calendar_event(
    State(state): State<ServerState>,
    headers: HeaderMap,
    Json(req): Json<CreateCalendarEventRequest>,
) -> Response {
    let auth = match require_auth(&state, &headers) {
        Ok(a) => a,
        Err(resp) => return resp,
    };
    if let Err(resp) = require_scope(&auth, "office:write") {
        return resp;
    }

    let send_invites = req.send_invites;
    let input = CreateCalendarEventInput {
        title: req.title,
        description: req.description,
        organizer_id: auth.user.id.clone(),
        attendee_ids: req.attendee_ids,
        start_at: req.start_at,
        end_at: req.end_at,
        room_panel_id: req.room_panel_id,
        meeting_room_code: req.meeting_room_code,
    };

    match state.core.create_calendar_event(input) {
        Ok(event) => {
            if send_invites && !event.attendees.is_empty() {
                let ics = generate_ics_invite(&event, &auth.user.email);
                let mut recipients = Vec::new();
                let mut seen = BTreeSet::new();
                for att in &event.attendees {
                    let candidate = if att.user_id.contains('@') {
                        Some(att.user_id.trim().to_ascii_lowercase())
                    } else {
                        state
                            .core
                            .get_user(&att.user_id)
                            .ok()
                            .flatten()
                            .map(|u| u.email.to_ascii_lowercase())
                    };
                    if let Some(email) = candidate {
                        if !email.eq_ignore_ascii_case(&auth.user.email)
                            && seen.insert(email.clone())
                        {
                            recipients.push(email);
                        }
                    }
                }
                if !recipients.is_empty() {
                    let invite_subject = format!("Calendar Invitation: {}", event.title);
                    let invite_body = format!(
                        "You are invited to '{}'.\nStart: {}\nEnd: {}\nMeeting Room Code: {}\n{}",
                        event.title,
                        event.start_at.to_rfc3339(),
                        event.end_at.to_rfc3339(),
                        event.meeting_room_code,
                        event.description.trim()
                    );
                    if let Ok((sent_invite, ext_rcpts)) = state.core.send_mail(
                        &auth.user.id,
                        &auth.user.email,
                        &auth.user.display_name,
                        SendMailInput {
                            to: recipients,
                            subject: invite_subject,
                            body: invite_body,
                            ics_content: Some(ics.clone()),
                            ..SendMailInput::default()
                        },
                    ) {
                        if !ext_rcpts.is_empty() {
                            let mail_cfg = state.core.mail_server_config().unwrap_or_default();
                            let should_relay = mail_cfg.mode != MailServerMode::InternalOnly
                                && !(state.core.is_demo()
                                    && is_placeholder_example_host(&mail_cfg.smtp_host));
                            if should_relay {
                                match send_smtp_email(
                                    &mail_cfg,
                                    &ext_rcpts,
                                    &sent_invite.subject,
                                    &sent_invite.body,
                                    Some(&ics),
                                )
                                .await
                                {
                                    Ok(_) => {
                                        let _ = state.core.update_mail_delivery_status(
                                            &sent_invite.id,
                                            MailDeliveryMode::SmtpOutbound,
                                            "sent_smtp".into(),
                                        );
                                        let _ = state.core.record_mail_delivery_result(true, None);
                                    }
                                    Err(err) => {
                                        let _ = state.core.update_mail_delivery_status(
                                            &sent_invite.id,
                                            MailDeliveryMode::SmtpOutbound,
                                            format!("failed_smtp: {err}"),
                                        );
                                        let _ = state
                                            .core
                                            .record_mail_delivery_result(false, Some(err));
                                    }
                                }
                            }
                        }
                        state.realtime.broadcast_event(&json!({
                            "type": "mail_received",
                            "thread_id": sent_invite.thread_id,
                            "from": auth.user.email,
                            "subject": sent_invite.subject,
                        }));
                    }
                }
            }

            if let Err(err) = state.persist_snapshot() {
                return map_workdeck_error(err);
            }
            state.realtime.broadcast_event(&json!({
                "type": "calendar_updated",
                "action": "created",
                "event_id": event.id,
                "event": event,
            }));
            dispatch_outgoing_webhooks(
                state.clone(),
                "calendar.event_created".to_string(),
                json!({ "event": event }),
            );
            (StatusCode::CREATED, Json(json!({ "event": event }))).into_response()
        }
        Err(err) => map_workdeck_error(err),
    }
}

async fn api_export_calendar_ics(State(state): State<ServerState>, headers: HeaderMap) -> Response {
    let auth = match require_auth(&state, &headers) {
        Ok(a) => a,
        Err(resp) => return with_private_no_store(resp),
    };
    if let Err(resp) = require_scope(&auth, "office:read") {
        return with_private_no_store(resp);
    }

    let ics = match state.core.export_calendar_ics() {
        Ok(payload) => payload,
        Err(err) => return with_private_no_store(map_workdeck_error(err)),
    };

    let mut resp = (StatusCode::OK, ics).into_response();
    let resp_headers = resp.headers_mut();
    resp_headers.insert(
        header::CONTENT_TYPE,
        HeaderValue::from_static("text/calendar; charset=utf-8"),
    );
    resp_headers.insert(
        header::CONTENT_DISPOSITION,
        HeaderValue::from_static("attachment; filename=\"workdeck-calendar.ics\""),
    );
    resp_headers.insert(
        header::X_CONTENT_TYPE_OPTIONS,
        HeaderValue::from_static("nosniff"),
    );
    with_private_no_store(resp)
}

async fn api_calendar_event_ics(
    State(state): State<ServerState>,
    headers: HeaderMap,
    Path(id): Path<String>,
) -> Response {
    let _auth = match require_auth(&state, &headers) {
        Ok(a) => a,
        Err(resp) => return resp,
    };

    let events = match state.core.list_calendar_events(None, None, None) {
        Ok(list) => list,
        Err(err) => return map_workdeck_error(err),
    };
    let Some(event) = events.into_iter().find(|ev| ev.id == id) else {
        return api_error(
            StatusCode::NOT_FOUND,
            "not_found",
            format!("calendar event '{id}' not found"),
        );
    };

    let organizer_email = state
        .core
        .get_user(&event.organizer_id)
        .ok()
        .flatten()
        .map(|u| u.email)
        .unwrap_or_else(|| {
            state
                .core
                .mail_server_config()
                .map(|c| c.from_address)
                .unwrap_or_else(|_| "noreply@example.com".to_string())
        });

    let ics = generate_ics_invite(&event, &organizer_email);
    let safe_id: String = event
        .id
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_'))
        .take(64)
        .collect();
    let filename = if safe_id.is_empty() {
        "workdeck-invite.ics".to_string()
    } else {
        format!("{safe_id}.ics")
    };

    let mut resp = (StatusCode::OK, ics).into_response();
    resp.headers_mut().insert(
        header::CONTENT_TYPE,
        HeaderValue::from_static("text/calendar; charset=utf-8"),
    );
    if let Ok(val) = HeaderValue::from_str(&format!("attachment; filename=\"{filename}\"")) {
        resp.headers_mut().insert(header::CONTENT_DISPOSITION, val);
    }
    resp
}

#[derive(Debug, Deserialize)]
struct RsvpEventRequest {
    status: RsvpStatus,
}

async fn api_rsvp_calendar_event(
    State(state): State<ServerState>,
    headers: HeaderMap,
    Path(id): Path<String>,
    Json(req): Json<RsvpEventRequest>,
) -> Response {
    let auth = match require_auth(&state, &headers) {
        Ok(a) => a,
        Err(resp) => return resp,
    };
    if let Err(resp) = require_scope(&auth, "office:write") {
        return resp;
    }

    match state
        .core
        .rsvp_calendar_event(&id, &auth.user.id, req.status)
    {
        Ok(event) => {
            if let Err(err) = state.persist_snapshot() {
                return map_workdeck_error(err);
            }
            state.realtime.broadcast_event(&json!({
                "type": "calendar_updated",
                "action": "rsvp",
                "event_id": event.id,
                "event": event,
            }));
            Json(json!({ "event": event })).into_response()
        }
        Err(err) => map_workdeck_error(err),
    }
}

#[derive(Debug, Deserialize)]
struct UpdateCalendarEventRequest {
    #[serde(default)]
    title: Option<String>,
    #[serde(default)]
    description: Option<String>,
    #[serde(default)]
    start_at: Option<DateTime<Utc>>,
    #[serde(default)]
    end_at: Option<DateTime<Utc>>,
    #[serde(default, deserialize_with = "deserialize_nullable_string")]
    room_panel_id: Option<Option<String>>,
}

async fn api_update_calendar_event(
    State(state): State<ServerState>,
    headers: HeaderMap,
    Path(id): Path<String>,
    Json(req): Json<UpdateCalendarEventRequest>,
) -> Response {
    let auth = match require_auth(&state, &headers) {
        Ok(a) => a,
        Err(resp) => return resp,
    };
    if let Err(resp) = require_scope(&auth, "office:write") {
        return resp;
    }

    let update = CalendarEventUpdate {
        title: req.title,
        description: req.description,
        start_at: req.start_at,
        end_at: req.end_at,
        room_panel_id: req.room_panel_id,
    };

    match state
        .core
        .update_calendar_event(&id, &auth.user.id, auth.is_admin_or_owner(), update)
    {
        Ok(event) => {
            if let Err(err) = state.persist_snapshot() {
                return map_workdeck_error(err);
            }
            state.realtime.broadcast_event(&json!({
                "type": "calendar_updated",
                "action": "updated",
                "event_id": event.id,
                "event": event,
            }));
            Json(json!({ "event": event })).into_response()
        }
        Err(err) => map_workdeck_error(err),
    }
}

async fn api_delete_calendar_event(
    State(state): State<ServerState>,
    headers: HeaderMap,
    Path(id): Path<String>,
) -> Response {
    let auth = match require_auth(&state, &headers) {
        Ok(a) => a,
        Err(resp) => return resp,
    };
    if let Err(resp) = require_scope(&auth, "office:write") {
        return resp;
    }

    match state.core.cancel_calendar_event(&id) {
        Ok(event) => {
            if let Err(err) = state.persist_snapshot() {
                return map_workdeck_error(err);
            }
            state.realtime.broadcast_event(&json!({
                "type": "calendar_updated",
                "action": "deleted",
                "event_id": event.id,
                "event": event,
            }));
            Json(json!({ "event": event })).into_response()
        }
        Err(err) => map_workdeck_error(err),
    }
}

// ---------------------------------------------------------------------------
// Global Bilingual Search Endpoint
// ---------------------------------------------------------------------------

async fn api_search(State(state): State<ServerState>, headers: HeaderMap, uri: Uri) -> Response {
    let auth = match require_auth(&state, &headers) {
        Ok(a) => a,
        Err(resp) => return resp,
    };

    let query = query_param(&uri, "q").unwrap_or_default();
    let limit = query_param(&uri, "limit")
        .and_then(|v| v.parse::<usize>().ok())
        .map(|n| n.clamp(1, MAX_SEARCH_LIMIT))
        .unwrap_or(DEFAULT_SEARCH_LIMIT);

    if query.trim().is_empty() {
        return Json(json!({
            "query": query,
            "count": 0,
            "hits": [],
        }))
        .into_response();
    }

    let restricted = match restricted_channel_keys_for_user(&state.core, &auth) {
        Ok(r) => r,
        Err(err) => return map_workdeck_error(err),
    };

    let mut corpus: Vec<SearchDocument> = Vec::new();

    // 1. Non-deleted messages visible to the authenticated user
    if let Ok(messages) = state.core.list_messages(None) {
        for msg in messages {
            if msg.deleted || restricted.contains(&normalize_channel_slug(&msg.channel)) {
                continue;
            }
            corpus.push(SearchDocument {
                kind: "message".to_string(),
                id: msg.id.clone(),
                uri: format!(
                    "/channels/{}#{}",
                    normalize_channel_slug(&msg.channel),
                    msg.id
                ),
                title: format!("{} · {}", msg.channel, msg.author),
                body: msg.body,
                updated_at: msg.edited_at.unwrap_or(msg.created_at),
            });
        }
    }

    // 2. Dual-representation Workgraph documents
    if let Ok(docs) = state.core.list_documents() {
        for doc in docs {
            let doc_id = doc.doc_ref.id.clone();
            let updated_at = state
                .core
                .list_doc_history(&doc_id)
                .ok()
                .and_then(|h| h.last().map(|r| r.created_at))
                .unwrap_or_else(Utc::now);
            corpus.push(SearchDocument {
                kind: "document".to_string(),
                id: doc_id,
                uri: doc.doc_ref.to_uri(),
                title: doc.title.clone(),
                body: doc.render_markdown(),
                updated_at,
            });
        }
    }

    // 3. Kanban tasks
    if let Ok(tasks) = state.core.list_tasks(None) {
        for task in tasks {
            corpus.push(SearchDocument {
                kind: "task".to_string(),
                id: task.id.clone(),
                uri: format!("workgraph://task/{}", task.id),
                title: task.title,
                body: format!(
                    "{} {} {} {}",
                    task.description,
                    task.status.as_str(),
                    task.priority.as_str(),
                    task.labels.join(" ")
                ),
                updated_at: task.updated_at,
            });
        }
    }

    // 4. Calendar events & meetings
    if let Ok(events) = state.core.list_calendar_events(None, None, None) {
        for ev in events {
            corpus.push(SearchDocument {
                kind: "event".to_string(),
                id: ev.id.clone(),
                uri: format!("/calendar/{}", ev.id),
                title: ev.title,
                body: format!(
                    "{} {} {}",
                    ev.description,
                    ev.meeting_room_code,
                    ev.room_panel_id.as_deref().unwrap_or("")
                ),
                updated_at: ev.created_at,
            });
        }
    }

    // 5. Organization members (PublicUserView only — never password_hash)
    if let Ok(users) = state.core.list_users() {
        for u in users {
            corpus.push(SearchDocument {
                kind: "user".to_string(),
                id: u.id.clone(),
                uri: format!("/org/members/{}", u.id),
                title: u.display_name,
                body: format!("{} {} {}", u.email, u.title, u.role.as_str()),
                updated_at: u.created_at,
            });
        }
    }

    // 6. Android conference panels
    if let Ok(panels) = state.core.list_panels() {
        for p in panels {
            corpus.push(SearchDocument {
                kind: "panel".to_string(),
                id: p.panel_id.clone(),
                uri: p.endpoint_ref.to_uri(),
                title: p.room_name,
                body: format!(
                    "{} {} {} {}",
                    p.panel_id, p.manufacturer, p.model, p.app_version
                ),
                updated_at: p.last_seen,
            });
        }
    }

    // 7. Authenticated user's Enterprise Mail messages (strictly scoped to caller's mailbox)
    if let Ok(mail_messages) = state
        .core
        .list_mail(&auth.user.id, None, false, false, None)
    {
        for mail in mail_messages {
            if mail.folder == MailFolder::Trash {
                continue;
            }
            corpus.push(SearchDocument {
                kind: "mail".to_string(),
                id: mail.id.clone(),
                uri: format!("workgraph://mail/{}", mail.id),
                title: mail.subject,
                body: format!(
                    "{} {} {} {}",
                    mail.from_name,
                    mail.from_address,
                    mail.to.join(" "),
                    mail.body
                ),
                updated_at: mail.created_at,
            });
        }
    }

    // 8. Shared Team Drive files visible to the authenticated user
    let hidden_personal = hidden_personal_folder_ids(&state.core, &auth.user.id);
    if let Ok(drive_files) = state.core.list_drive_files(None, None) {
        for file in drive_files {
            if hidden_personal.contains(&file.folder_id) {
                continue;
            }
            corpus.push(SearchDocument {
                kind: "drive_file".to_string(),
                id: file.id.clone(),
                uri: format!("/drive/files/{}", file.id),
                title: file.filename,
                body: format!("{} {}", file.description, file.content_type),
                updated_at: file.uploaded_at,
            });
        }
    }

    let hits = search_documents(&corpus, &query, limit);
    Json(json!({
        "query": query,
        "count": hits.len(),
        "hits": hits,
    }))
    .into_response()
}

// ---------------------------------------------------------------------------
// AI Copilot & External MCP Gateway Endpoints
// ---------------------------------------------------------------------------

async fn api_copilot_status(State(state): State<ServerState>, headers: HeaderMap) -> Response {
    let _auth = match require_auth(&state, &headers) {
        Ok(a) => a,
        Err(resp) => return resp,
    };
    match state.core.public_llm_config() {
        Ok(cfg) => Json(json!({
            "llm_enabled": cfg.enabled,
            "provider_name": cfg.provider_name,
            "model": cfg.model,
        }))
        .into_response(),
        Err(err) => map_workdeck_error(err),
    }
}

#[derive(Debug, Deserialize)]
struct CopilotChatRequest {
    prompt: String,
}

async fn api_copilot_chat(
    State(state): State<ServerState>,
    headers: HeaderMap,
    Json(req): Json<CopilotChatRequest>,
) -> Response {
    let auth = match require_auth(&state, &headers) {
        Ok(a) => a,
        Err(resp) => return resp,
    };

    let ctx = auth.execution_context(Some("workdeck-copilot".to_string()));
    let trimmed = req.prompt.trim();
    let llm_cfg = state.core.llm_config().unwrap_or_default();

    let (reply, engine) = if llm_cfg.enabled && !trimmed.starts_with('/') && !trimmed.is_empty() {
        let tools = state.core.cordon_openai_tools_for(&ctx);
        match call_openai_compatible_chat(&llm_cfg, trimmed, &tools).await {
            Ok(LlmChatOutcome::Text(text)) => (
                CopilotReply {
                    reply: text,
                    action_invoked: None,
                    status: "completed".to_string(),
                    data: None,
                    pending_consent: None,
                    card: None,
                    audit_seq: None,
                    audit_hash: None,
                },
                "llm",
            ),
            Ok(LlmChatOutcome::Replan) => {
                return api_error(
                    StatusCode::UNPROCESSABLE_ENTITY,
                    "multiple_tools",
                    "Multiple proposed tools. Nothing executed. Replan one step at a time.",
                )
            }
            Ok(LlmChatOutcome::ToolCall { name, arguments }) => {
                match state
                    .core
                    .execute_llm_tool_call(&ctx, &name, arguments)
                    .await
                {
                    Ok(r) => (r, "llm"),
                    Err(err) => return map_workdeck_error(err),
                }
            }
            Err(_) => match state.core.copilot_prompt(&ctx, &req.prompt).await {
                Ok(r) => (r, "deterministic_fallback"),
                Err(err) => return map_workdeck_error(err),
            },
        }
    } else {
        match state.core.copilot_prompt(&ctx, &req.prompt).await {
            Ok(r) => (r, "deterministic"),
            Err(err) => return map_workdeck_error(err),
        }
    };

    if matches!(
        reply.status.as_str(),
        "completed" | "consent_required" | "sop_started"
    ) {
        let _ = state.persist_snapshot();
        broadcast_copilot_side_effects(&state.realtime, &reply);
    }

    let mut payload = serde_json::to_value(&reply).unwrap_or_else(|_| json!({}));
    if let Some(obj) = payload.as_object_mut() {
        obj.insert("engine".to_string(), Value::String(engine.to_string()));
    }
    Json(payload).into_response()
}

fn broadcast_copilot_side_effects(
    realtime: &WorkspaceRealtimeHub,
    reply: &workdeck_core::CopilotReply,
) {
    if reply.status == "consent_required" {
        realtime.broadcast_event(&json!({
            "type": "consent_updated",
            "action": "requested",
            "prompt": reply.pending_consent,
            "card": reply.card,
        }));
        return;
    }
    if reply.status == "sop_started" {
        realtime.broadcast_event(&json!({
            "type": "consent_updated",
            "action": "sop_started",
            "card": reply.card,
        }));
        return;
    }
    match reply.action_invoked.as_deref() {
        Some("office.task.create") => {
            realtime.broadcast_event(&json!({
                "type": "task_updated",
                "action": "created",
                "task": reply.data,
            }));
        }
        Some("office.doc.create") => {
            realtime.broadcast_event(&json!({
                "type": "doc_updated",
                "action": "created",
                "document": reply.data,
            }));
        }
        Some("office.meeting.schedule") => {
            realtime.broadcast_event(&json!({
                "type": "calendar_updated",
                "action": "created",
                "event": reply.data,
            }));
        }
        Some("office.channel.post") => {
            realtime.broadcast_event(&json!({
                "type": "message_created",
                "message": reply.data,
            }));
        }
        _ => {}
    }
}

async fn api_mcp_rpc(
    State(state): State<ServerState>,
    headers: HeaderMap,
    body: String,
) -> Response {
    let auth = match require_auth(&state, &headers) {
        Ok(a) => a,
        Err(resp) => return resp,
    };

    let rpc_req = match parse_jsonrpc_line(&body) {
        Ok(req) => req,
        Err(err_resp) => return (StatusCode::OK, Json(*err_resp)).into_response(),
    };

    let is_tool_call = rpc_req.method == "tools/call";
    let tool_name = rpc_req
        .params
        .get("name")
        .and_then(Value::as_str)
        .map(str::to_string);

    let mcp_ctx = auth.mcp_execution_context();
    match state.mcp.handle(&mcp_ctx, rpc_req).await {
        Some(resp) => {
            if is_tool_call && resp.error.is_none() {
                let _ = state.persist_snapshot();
                if let Some(name) = tool_name.as_deref() {
                    broadcast_mcp_tool_event(&state.realtime, name, resp.result.as_ref());
                }
            }
            (StatusCode::OK, Json(resp)).into_response()
        }
        None => StatusCode::NO_CONTENT.into_response(),
    }
}

fn broadcast_mcp_tool_event(
    realtime: &WorkspaceRealtimeHub,
    tool_name: &str,
    result: Option<&Value>,
) {
    let structured = result.and_then(|r| r.get("structuredContent"));
    match tool_name {
        "office.task.create" => {
            realtime.broadcast_event(&json!({
                "type": "task_updated",
                "action": "created",
                "task": structured,
            }));
        }
        "office.doc.create" => {
            realtime.broadcast_event(&json!({
                "type": "doc_updated",
                "action": "created",
                "document": structured,
            }));
        }
        "office.meeting.schedule" => {
            realtime.broadcast_event(&json!({
                "type": "calendar_updated",
                "action": "created",
                "event": structured,
            }));
        }
        "office.channel.post" => {
            realtime.broadcast_event(&json!({
                "type": "message_created",
                "message": structured,
            }));
        }
        _ => {}
    }
}

// ---------------------------------------------------------------------------
// Conference Panels, Cordon Action Bus, Waybook SOPs & Weir OTA Endpoints
// ---------------------------------------------------------------------------

async fn api_list_panels(State(state): State<ServerState>, headers: HeaderMap) -> Response {
    let _auth = match require_auth(&state, &headers) {
        Ok(a) => a,
        Err(resp) => return resp,
    };
    match state.core.list_panels() {
        Ok(panels) => Json(json!({ "panels": panels })).into_response(),
        Err(err) => map_workdeck_error(err),
    }
}

#[derive(Debug, Deserialize)]
struct ProvisioningBundleRequest {
    panel_id: String,
    #[serde(default)]
    room_name: Option<String>,
    #[serde(default)]
    server_url: Option<String>,
    #[serde(default)]
    ota_channel: Option<String>,
}

async fn api_panel_provisioning_bundle(
    State(state): State<ServerState>,
    headers: HeaderMap,
    Json(req): Json<ProvisioningBundleRequest>,
) -> Response {
    let auth = match require_auth(&state, &headers) {
        Ok(a) => a,
        Err(resp) => return resp,
    };
    if let Err(resp) = require_operator_or_admin(&auth) {
        return resp;
    }

    let panel_id = req.panel_id.trim();
    if panel_id.is_empty()
        || panel_id.len() > 64
        || !panel_id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.'))
    {
        return api_error(
            StatusCode::BAD_REQUEST,
            "invalid_panel_id",
            "panel_id must be 1..=64 ASCII alphanumeric, '-', '_', or '.' characters",
        );
    }

    let room_name = req
        .room_name
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or(panel_id)
        .to_string();
    if room_name.len() > 128 || room_name.chars().any(char::is_control) {
        return api_error(
            StatusCode::BAD_REQUEST,
            "invalid_room_name",
            "room_name must be <= 128 characters without control characters",
        );
    }

    let server_url = match req
        .server_url
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        Some(raw) => {
            if raw.chars().any(|c| c.is_control() || c.is_whitespace()) {
                return api_error(
                    StatusCode::BAD_REQUEST,
                    "invalid_server_url",
                    "server_url must not contain whitespace or control characters",
                );
            }
            raw.trim_end_matches('/').to_string()
        }
        None => {
            let scheme = if is_https_request(&headers) {
                "wss"
            } else {
                "ws"
            };
            let host = headers
                .get(header::HOST)
                .and_then(|v| v.to_str().ok())
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_string)
                .unwrap_or_else(|| format!("127.0.0.1:{}", state.bound_port.unwrap_or(8787)));
            format!("{scheme}://{host}")
        }
    };

    let ota_channel = req
        .ota_channel
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or(DEMO_ANDROID_CHANNEL)
        .to_string();
    if ota_channel.len() > 32
        || !ota_channel
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'))
    {
        return api_error(
            StatusCode::BAD_REQUEST,
            "invalid_ota_channel",
            "ota_channel must be 1..=32 ASCII alphanumeric, '-', or '_' characters",
        );
    }

    let ws_agent_url = format!("{server_url}/ws/agent/{panel_id}");
    let ota = state.core.ota();
    let verifying_key_hex = ota.verifying_key_hex();
    let pinned_cert = ota.pinned_signing_cert_sha256();
    let device_admin_receiver = format!("{DEMO_ANDROID_PACKAGE}/.WorkdeckDeviceAdminReceiver");

    let bundle = json!({
        "schema": "workdeck-panel-provision-v1",
        "generated_at": Utc::now().to_rfc3339(),
        "generated_by": auth.user.email,
        "panel_id": panel_id,
        "room_name": room_name,
        "server_url": server_url,
        "ws_agent_url": ws_agent_url,
        "wire_protocol_version": WIRE_PROTOCOL_VERSION,
        "package_name": DEMO_ANDROID_PACKAGE,
        "device_admin_receiver": device_admin_receiver,
        "ota": {
            "channel": ota_channel,
            "key_id": ota.key_id(),
            "verifying_key_hex": verifying_key_hex,
            "pinned_signing_cert_sha256": pinned_cert,
        }
    });

    let adb_command = format!(
        "adb shell dpm set-device-owner {device_admin_receiver} && adb shell am start -n {DEMO_ANDROID_PACKAGE}/.MainActivity --es panel_id '{}' --es room_name '{}' --es server_url '{}' --es ota_channel '{}' --es ota_verifying_key_hex '{}'",
        shell_single_quote_escape(panel_id),
        shell_single_quote_escape(&room_name),
        shell_single_quote_escape(&server_url),
        shell_single_quote_escape(&ota_channel),
        verifying_key_hex,
    );

    Json(json!({
        "bundle": bundle,
        "adb_command": adb_command,
    }))
    .into_response()
}

async fn api_list_actions(State(state): State<ServerState>, headers: HeaderMap) -> Response {
    let _auth = match require_auth(&state, &headers) {
        Ok(a) => a,
        Err(resp) => return resp,
    };
    Json(json!({ "actions": state.core.list_actions() })).into_response()
}

#[derive(Debug, Deserialize)]
struct InvokePanelActionRequest {
    action: String,
    #[serde(default)]
    params: Option<Value>,
    #[serde(default)]
    agent_id: Option<String>,
    #[serde(default)]
    scopes: Option<Vec<String>>,
}

async fn api_invoke_panel_action(
    State(state): State<ServerState>,
    headers: HeaderMap,
    Path(panel_id): Path<String>,
    Json(req): Json<InvokePanelActionRequest>,
) -> Response {
    let auth = match require_auth(&state, &headers) {
        Ok(a) => a,
        Err(resp) => return resp,
    };

    let mut params = match req.params {
        Some(Value::Object(map)) => Value::Object(map),
        Some(Value::Null) | None => json!({}),
        Some(_) => {
            return api_error(
                StatusCode::BAD_REQUEST,
                "invalid_params",
                "action 'params' must be a JSON object",
            );
        }
    };
    if let Some(obj) = params.as_object_mut() {
        obj.entry("panel_id".to_string())
            .or_insert_with(|| Value::String(panel_id.clone()));
    }

    let ctx = auth.execution_context_narrowed(req.agent_id, req.scopes);

    match state.core.invoke_action(&ctx, req.action, params).await {
        Ok(outcome @ PanelInvokeOutcome::Completed { .. }) => {
            (StatusCode::OK, Json(outcome)).into_response()
        }
        Ok(outcome @ PanelInvokeOutcome::ConsentRequired { .. }) => {
            let _ = state.persist_snapshot();
            state.realtime.broadcast_event(&json!({
                "type": "consent_updated",
                "action": "requested",
                "panel_id": panel_id,
                "outcome": outcome,
            }));
            (StatusCode::ACCEPTED, Json(outcome)).into_response()
        }
        Err(err) => map_workdeck_error(err),
    }
}

async fn api_list_consents(State(state): State<ServerState>, headers: HeaderMap) -> Response {
    let _auth = match require_auth(&state, &headers) {
        Ok(a) => a,
        Err(resp) => return resp,
    };
    match state.core.pending_consents() {
        Ok(pending) => Json(json!({ "pending": pending })).into_response(),
        Err(err) => map_workdeck_error(err),
    }
}

#[derive(Debug, Deserialize)]
struct ResolveConsentBody {
    approved: bool,
    #[serde(default)]
    agent_id: Option<String>,
    #[serde(default)]
    scopes: Option<Vec<String>>,
}

async fn api_resolve_consent(
    State(state): State<ServerState>,
    headers: HeaderMap,
    Path(request_id): Path<Uuid>,
    Json(body): Json<ResolveConsentBody>,
) -> Response {
    let auth = match require_auth(&state, &headers) {
        Ok(a) => a,
        Err(resp) => return resp,
    };

    let pending_action = state
        .core
        .pending_consents()
        .ok()
        .and_then(|list| list.into_iter().find(|p| p.request_id == request_id))
        .map(|p| p.action);

    let ctx = auth.execution_context_narrowed(body.agent_id, body.scopes);
    match state
        .core
        .resolve_consent(&ctx, request_id, body.approved)
        .await
    {
        Ok(Some(response)) => {
            let mut dns_push: Option<Value> = None;
            let mut hook_result: Option<Value> = None;

            match pending_action.as_deref() {
                Some("infra.domain.apply_dns") => {
                    if let Some(domain_name) = response.output.get("domain").and_then(Value::as_str)
                    {
                        let applied_records: Vec<DnsRecordSpec> = response
                            .output
                            .get("applied_records")
                            .and_then(|v| serde_json::from_value(v.clone()).ok())
                            .unwrap_or_default();
                        if let Ok(Some(dom)) = state.core.get_managed_domain(domain_name) {
                            let target_recs = if applied_records.is_empty() {
                                dom.records.as_slice()
                            } else {
                                applied_records.as_slice()
                            };
                            let push_val =
                                match push_dns_records_to_provider(&dom, target_recs).await {
                                    Ok(report) => {
                                        serde_json::to_value(report).unwrap_or_else(|_| json!({}))
                                    }
                                    Err(err) => json!({
                                        "provider": dom.dns_provider,
                                        "pushed_count": 0,
                                        "remote_synced": false,
                                        "error": err,
                                    }),
                                };
                            dns_push = Some(push_val.clone());
                            state.realtime.broadcast_event(&json!({
                                "type": "infra_updated",
                                "action": "domain_dns_applied",
                                "domain": domain_name,
                                "dns_push": push_val,
                            }));
                        }
                    }
                }
                Some("infra.mail.rotate_dkim") => {
                    if let Some(domain_name) = response.output.get("domain").and_then(Value::as_str)
                    {
                        let dkim_rec: Option<DnsRecordSpec> = response
                            .output
                            .get("dkim_record")
                            .and_then(|v| serde_json::from_value(v.clone()).ok());
                        if let (Ok(Some(dom)), Some(rec)) =
                            (state.core.get_managed_domain(domain_name), dkim_rec)
                        {
                            let push_val = match push_dns_records_to_provider(&dom, &[rec]).await {
                                Ok(report) => {
                                    serde_json::to_value(report).unwrap_or_else(|_| json!({}))
                                }
                                Err(err) => json!({
                                    "provider": dom.dns_provider,
                                    "pushed_count": 0,
                                    "remote_synced": false,
                                    "error": err,
                                }),
                            };
                            dns_push = Some(push_val.clone());
                            state.realtime.broadcast_event(&json!({
                                "type": "infra_updated",
                                "action": "dkim_rotated",
                                "domain": domain_name,
                                "dns_push": push_val,
                            }));
                        }
                    }
                }
                Some("infra.server.restart_service") => {
                    let server_id = response
                        .output
                        .get("server")
                        .and_then(|s| s.get("id"))
                        .and_then(Value::as_str);
                    let service = response
                        .output
                        .get("service")
                        .and_then(Value::as_str)
                        .unwrap_or("");
                    if let Some(sid) = server_id {
                        if let Ok(Some(srv)) = state.core.get_managed_server(sid) {
                            let hk_val = match trigger_server_service_hook(&srv, service).await {
                                Ok(msg) => json!({ "ok": true, "message": msg }),
                                Err(err) => json!({ "ok": false, "error": err }),
                            };
                            hook_result = Some(hk_val.clone());
                            state.realtime.broadcast_event(&json!({
                                "type": "infra_updated",
                                "action": "server_service_restarted",
                                "server_id": sid,
                                "service": service,
                                "hook_result": hk_val,
                            }));
                        }
                    }
                }
                _ => {}
            }

            let _ = state.persist_snapshot();
            state.realtime.broadcast_event(&json!({
                "type": "consent_updated",
                "action": "resolved",
                "status": "approved",
                "request_id": request_id,
            }));
            dispatch_outgoing_webhooks(
                state.clone(),
                "consent.resolved".to_string(),
                json!({
                    "request_id": request_id,
                    "status": "approved",
                    "resolved_by": auth.user.email,
                }),
            );

            let mut out = json!({
                "status": "approved",
                "request_id": request_id,
                "response": response,
            });
            if let Some(obj) = out.as_object_mut() {
                if let Some(push) = dns_push {
                    obj.insert("dns_push".to_string(), push);
                }
                if let Some(hook) = hook_result {
                    obj.insert("hook_result".to_string(), hook);
                }
            }
            Json(out).into_response()
        }
        Ok(None) => {
            let _ = state.persist_snapshot();
            state.realtime.broadcast_event(&json!({
                "type": "consent_updated",
                "action": "resolved",
                "status": "rejected",
                "request_id": request_id,
            }));
            dispatch_outgoing_webhooks(
                state.clone(),
                "consent.resolved".to_string(),
                json!({
                    "request_id": request_id,
                    "status": "rejected",
                    "resolved_by": auth.user.email,
                }),
            );
            Json(json!({
                "status": "rejected",
                "request_id": request_id,
                "response": null,
            }))
            .into_response()
        }
        Err(err) => map_workdeck_error(err),
    }
}

async fn api_list_audit(State(state): State<ServerState>, headers: HeaderMap) -> Response {
    let _auth = match require_auth(&state, &headers) {
        Ok(a) => a,
        Err(resp) => return resp,
    };
    match (state.core.audit_entries(), state.core.verify_audit_chain()) {
        (Ok(entries), Ok(valid)) => Json(json!({
            "count": entries.len(),
            "valid": valid,
            "entries": entries,
        }))
        .into_response(),
        (Err(err), _) | (_, Err(err)) => map_workdeck_error(err),
    }
}

async fn api_verify_audit(State(state): State<ServerState>, headers: HeaderMap) -> Response {
    let _auth = match require_auth(&state, &headers) {
        Ok(a) => a,
        Err(resp) => return resp,
    };
    match (state.core.audit_entries(), state.core.verify_audit_chain()) {
        (Ok(entries), Ok(valid)) => {
            let last_hash = entries
                .last()
                .map(|e| e.entry_hash.clone())
                .unwrap_or_else(|| cordon_core::AUDIT_GENESIS_HASH.to_string());
            Json(json!({
                "valid": valid,
                "count": entries.len(),
                "entry_count": entries.len(),
                "last_hash": last_hash,
            }))
            .into_response()
        }
        (Err(err), _) | (_, Err(err)) => map_workdeck_error(err),
    }
}

async fn api_admin_audit_verify(State(state): State<ServerState>, headers: HeaderMap) -> Response {
    let auth = match require_auth(&state, &headers) {
        Ok(a) => a,
        Err(resp) => return resp,
    };
    if let Err(resp) = require_admin(&auth) {
        return resp;
    }
    let cordon_audit = state.core.verify_audit_chain_detailed();
    let authority_anchor = state
        .authority_anchor
        .as_ref()
        .map(AuthorityAnchorManager::verify_all)
        .unwrap_or_else(AuthorityAuditSummary::unconfigured);
    let mut resp = Json(json!({
        "server_version": env!("CARGO_PKG_VERSION"),
        "verified_at": Utc::now(),
        "cordon_audit": cordon_audit,
        "authority_anchor": authority_anchor,
    }))
    .into_response();
    resp.headers_mut()
        .insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    resp
}

async fn api_admin_audit_export(State(state): State<ServerState>, headers: HeaderMap) -> Response {
    let auth = match require_auth(&state, &headers) {
        Ok(a) => a,
        Err(resp) => return resp,
    };
    if let Err(resp) = require_admin(&auth) {
        return resp;
    }
    let entries = match state.core.audit_entries() {
        Ok(e) => e,
        Err(err) => return map_workdeck_error(err),
    };
    let cordon_audit = state.core.verify_audit_chain_detailed();
    let authority_anchor = state
        .authority_anchor
        .as_ref()
        .map(AuthorityAnchorManager::verify_all)
        .unwrap_or_else(AuthorityAuditSummary::unconfigured);

    let mut ndjson = String::new();
    for entry in &entries {
        match serde_json::to_string(entry) {
            Ok(line) => {
                ndjson.push_str(&line);
                ndjson.push('\n');
            }
            Err(err) => {
                return api_error(
                    StatusCode::INTERNAL_SERVER_ERROR,
                    "audit_export_error",
                    format!("failed to serialize audit entry: {err}"),
                );
            }
        }
    }
    let summary = json!({
        "record_type": "verification_summary",
        "server_version": env!("CARGO_PKG_VERSION"),
        "exported_at": Utc::now(),
        "entry_count": entries.len(),
        "cordon_audit": cordon_audit,
        "authority_anchor": authority_anchor,
    });
    match serde_json::to_string(&summary) {
        Ok(line) => {
            ndjson.push_str(&line);
            ndjson.push('\n');
        }
        Err(err) => {
            return api_error(
                StatusCode::INTERNAL_SERVER_ERROR,
                "audit_export_error",
                format!("failed to serialize audit verification summary: {err}"),
            );
        }
    }

    let mut resp = (StatusCode::OK, ndjson).into_response();
    let resp_headers = resp.headers_mut();
    resp_headers.insert(
        header::CONTENT_TYPE,
        HeaderValue::from_static("application/x-ndjson; charset=utf-8"),
    );
    resp_headers.insert(
        header::CONTENT_DISPOSITION,
        HeaderValue::from_static("attachment; filename=\"workdeck-audit.ndjson\""),
    );
    resp_headers.insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    resp
}

async fn api_list_sops(State(state): State<ServerState>, headers: HeaderMap) -> Response {
    let _auth = match require_auth(&state, &headers) {
        Ok(a) => a,
        Err(resp) => return resp,
    };
    Json(json!({ "sops": state.core.list_sops() })).into_response()
}

#[derive(Debug, Deserialize)]
struct RunSopBody {
    sop_id: String,
    #[serde(default)]
    params: Option<Value>,
    #[serde(default)]
    agent_id: Option<String>,
    #[serde(default)]
    scopes: Option<Vec<String>>,
}

async fn api_run_sop(
    State(state): State<ServerState>,
    headers: HeaderMap,
    Path(panel_id): Path<String>,
    Json(body): Json<RunSopBody>,
) -> Response {
    let auth = match require_auth(&state, &headers) {
        Ok(a) => a,
        Err(resp) => return resp,
    };
    let ctx = auth.execution_context_narrowed(body.agent_id, body.scopes);
    match state
        .core
        .run_sop(&body.sop_id, &panel_id, body.params, ctx)
        .await
    {
        Ok(outcome) => {
            let _ = state.persist_snapshot();
            state.realtime.broadcast_event(&json!({
                "type": "consent_updated",
                "action": "sop_started",
                "panel_id": panel_id,
                "run_id": outcome.trace.run_id,
                "suspended": outcome.suspended,
            }));
            Json(outcome).into_response()
        }
        Err(err) => map_workdeck_error(err),
    }
}

async fn api_list_pending_sops(State(state): State<ServerState>, headers: HeaderMap) -> Response {
    let _auth = match require_auth(&state, &headers) {
        Ok(a) => a,
        Err(resp) => return resp,
    };
    match state.core.list_pending_sops() {
        Ok(pending) => Json(json!({ "pending": pending })).into_response(),
        Err(err) => map_workdeck_error(err),
    }
}

#[derive(Debug, Deserialize)]
struct ResumeSopBody {
    approved: bool,
    #[serde(default)]
    note: Option<String>,
    #[serde(default)]
    override_applied: bool,
    #[serde(default)]
    agent_id: Option<String>,
    #[serde(default)]
    scopes: Option<Vec<String>>,
}

async fn api_resume_sop(
    State(state): State<ServerState>,
    headers: HeaderMap,
    Path(run_id): Path<Uuid>,
    Json(body): Json<ResumeSopBody>,
) -> Response {
    let auth = match require_auth(&state, &headers) {
        Ok(a) => a,
        Err(resp) => return resp,
    };
    let ctx = auth.execution_context_narrowed(body.agent_id, body.scopes);
    match state
        .core
        .resume_sop(run_id, body.approved, body.note, body.override_applied, ctx)
        .await
    {
        Ok(outcome) => {
            // If an infra-* SOP completed after human-gate approval, synchronize any applied
            // DNS records to configured external DNS providers and notify clients.
            if body.approved && !outcome.suspended && outcome.trace.sop_id.starts_with("infra-") {
                for step in &outcome.trace.steps {
                    let output = &step.output;
                    if let Some(domain_name) = output.get("domain").and_then(Value::as_str) {
                        if let Ok(Some(dom)) = state.core.get_managed_domain(domain_name) {
                            let applied: Vec<DnsRecordSpec> = output
                                .get("applied_records")
                                .and_then(|v| serde_json::from_value(v.clone()).ok())
                                .or_else(|| {
                                    output
                                        .get("dkim_record")
                                        .and_then(|v| serde_json::from_value(v.clone()).ok())
                                        .map(|r| vec![r])
                                })
                                .unwrap_or_default();
                            if !applied.is_empty() {
                                let _ = push_dns_records_to_provider(&dom, &applied).await;
                            }
                        }
                    }
                }
                state.realtime.broadcast_event(&json!({
                    "type": "infra_updated",
                    "action": "sop_completed",
                    "sop_id": outcome.trace.sop_id,
                    "run_id": run_id,
                }));
            }

            let _ = state.persist_snapshot();
            state.realtime.broadcast_event(&json!({
                "type": "consent_updated",
                "action": "sop_resumed",
                "run_id": run_id,
                "approved": body.approved,
            }));
            Json(outcome).into_response()
        }
        Err(err) => map_workdeck_error(err),
    }
}

#[derive(Debug, Deserialize)]
struct RunGlobalSopBody {
    sop_id: String,
    #[serde(default)]
    target: Option<String>,
    #[serde(default)]
    params: Option<Value>,
    #[serde(default)]
    agent_id: Option<String>,
    #[serde(default)]
    scopes: Option<Vec<String>>,
}

async fn api_run_global_sop(
    State(state): State<ServerState>,
    headers: HeaderMap,
    Json(body): Json<RunGlobalSopBody>,
) -> Response {
    let auth = match require_auth(&state, &headers) {
        Ok(a) => a,
        Err(resp) => return resp,
    };
    if let Err(resp) = require_operator_or_admin(&auth) {
        return resp;
    }

    let target = body.target.unwrap_or_default();
    let ctx = auth.execution_context_narrowed(body.agent_id, body.scopes);
    match state
        .core
        .run_sop(&body.sop_id, target.trim(), body.params, ctx)
        .await
    {
        Ok(outcome) => {
            let _ = state.persist_snapshot();
            state.realtime.broadcast_event(&json!({
                "type": "consent_updated",
                "action": "sop_started",
                "sop_id": body.sop_id,
                "target": target,
                "run_id": outcome.trace.run_id,
                "suspended": outcome.suspended,
            }));
            Json(outcome).into_response()
        }
        Err(err) => map_workdeck_error(err),
    }
}

// ---------------------------------------------------------------------------
// In-App Mail Server, Managed Domains & Managed Servers Operations APIs
// ---------------------------------------------------------------------------

async fn api_admin_get_mail_server(
    State(state): State<ServerState>,
    headers: HeaderMap,
) -> Response {
    let auth = match require_auth(&state, &headers) {
        Ok(a) => a,
        Err(resp) => return resp,
    };
    if let Err(resp) = require_admin(&auth) {
        return resp;
    }

    match state.core.public_mail_server_config() {
        Ok(view) => {
            let mut resp = Json(json!({ "mail_server": view })).into_response();
            resp.headers_mut()
                .insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
            resp
        }
        Err(err) => map_workdeck_error(err),
    }
}

#[derive(Deserialize)]
struct UpdateMailServerConfigRequest {
    #[serde(default)]
    mode: Option<MailServerMode>,
    #[serde(default)]
    primary_domain: Option<String>,
    #[serde(default)]
    from_address: Option<String>,
    #[serde(default)]
    from_name: Option<String>,
    #[serde(default)]
    smtp_host: Option<String>,
    #[serde(default)]
    smtp_port: Option<u16>,
    #[serde(default)]
    smtp_tls: Option<SmtpTlsMode>,
    #[serde(default)]
    smtp_username: Option<String>,
    #[serde(default)]
    smtp_password: Option<String>,
    #[serde(default)]
    clear_smtp_password: bool,
    #[serde(default)]
    imap_host: Option<String>,
    #[serde(default)]
    imap_port: Option<u16>,
    #[serde(default)]
    imap_tls: Option<bool>,
}

async fn api_admin_put_mail_server(
    State(state): State<ServerState>,
    headers: HeaderMap,
    Json(req): Json<UpdateMailServerConfigRequest>,
) -> Response {
    let auth = match require_auth(&state, &headers) {
        Ok(a) => a,
        Err(resp) => return resp,
    };
    if let Err(resp) = require_admin(&auth) {
        return resp;
    }

    let existing = match state.core.mail_server_config() {
        Ok(c) => c,
        Err(err) => return map_workdeck_error(err),
    };

    let smtp_password = if req.clear_smtp_password {
        None
    } else if let Some(raw_pw) = req.smtp_password {
        if raw_pw.trim().is_empty() {
            existing.smtp_password
        } else {
            Some(raw_pw)
        }
    } else {
        existing.smtp_password
    };

    let updated = MailServerConfig {
        mode: req.mode.unwrap_or(existing.mode),
        primary_domain: req.primary_domain.unwrap_or(existing.primary_domain),
        from_address: req.from_address.unwrap_or(existing.from_address),
        from_name: req.from_name.unwrap_or(existing.from_name),
        smtp_host: req.smtp_host.unwrap_or(existing.smtp_host),
        smtp_port: req.smtp_port.unwrap_or(existing.smtp_port),
        smtp_tls: req.smtp_tls.unwrap_or(existing.smtp_tls),
        smtp_username: req.smtp_username.unwrap_or(existing.smtp_username),
        smtp_password,
        imap_host: req.imap_host.unwrap_or(existing.imap_host),
        imap_port: req.imap_port.unwrap_or(existing.imap_port),
        imap_tls: req.imap_tls.unwrap_or(existing.imap_tls),
        sent_count: existing.sent_count,
        failed_count: existing.failed_count,
        last_tested_at: existing.last_tested_at,
        last_error: existing.last_error,
    };

    match state.core.set_mail_server_config(updated) {
        Ok(view) => {
            if let Err(err) = state.persist_snapshot() {
                return map_workdeck_error(err);
            }
            state.realtime.broadcast_event(&json!({
                "type": "infra_updated",
                "action": "mail_server_updated",
                "mail_server": view,
            }));
            let mut resp = Json(json!({ "mail_server": view })).into_response();
            resp.headers_mut()
                .insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
            resp
        }
        Err(err) => map_workdeck_error(err),
    }
}

#[derive(Debug, Default, Deserialize)]
struct TestMailServerRequest {
    #[serde(default)]
    test_recipient: Option<String>,
}

async fn api_admin_test_mail_server(
    State(state): State<ServerState>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    let auth = match require_auth(&state, &headers) {
        Ok(a) => a,
        Err(resp) => return resp,
    };
    if let Err(resp) = require_admin(&auth) {
        return resp;
    }

    let req: TestMailServerRequest = if body.is_empty() {
        TestMailServerRequest::default()
    } else {
        match serde_json::from_slice(&body) {
            Ok(v) => v,
            Err(err) => {
                return api_error(
                    StatusCode::BAD_REQUEST,
                    "invalid_json",
                    format!("invalid mail test payload: {err}"),
                );
            }
        }
    };

    let cfg = match state.core.mail_server_config() {
        Ok(c) => c,
        Err(err) => return map_workdeck_error(err),
    };

    let started = Instant::now();
    match test_smtp_connection(&cfg).await {
        Ok(probe) => {
            if let Some(rcpt) = req
                .test_recipient
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
            {
                match send_smtp_email(
                    &cfg,
                    &[rcpt.to_string()],
                    "Workdeck SMTP Connectivity Test",
                    "Workdeck enterprise mail server connectivity verification succeeded.",
                    None,
                )
                .await
                {
                    Ok(send_res) => {
                        let _ = state.core.record_mail_test_result(true, None);
                        let _ = state.core.record_mail_delivery_result(true, None);
                        let _ = state.persist_snapshot();
                        return Json(json!({
                            "ok": true,
                            "banner": probe.banner,
                            "latency_ms": probe.latency_ms.saturating_add(send_res.latency_ms),
                            "tls_active": probe.tls_active,
                            "message": format!("SMTP probe succeeded and test email delivered ({}).", send_res.server_response),
                        }))
                        .into_response();
                    }
                    Err(err) => {
                        let _ = state.core.record_mail_test_result(false, Some(err.clone()));
                        let _ = state
                            .core
                            .record_mail_delivery_result(false, Some(err.clone()));
                        let _ = state.persist_snapshot();
                        return Json(json!({
                            "ok": false,
                            "banner": probe.banner,
                            "latency_ms": u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX),
                            "tls_active": probe.tls_active,
                            "message": format!("SMTP handshake succeeded, but test email failed: {err}"),
                        }))
                        .into_response();
                    }
                }
            }

            let _ = state.core.record_mail_test_result(true, None);
            let _ = state.persist_snapshot();
            Json(json!({
                "ok": true,
                "banner": probe.banner,
                "latency_ms": probe.latency_ms,
                "tls_active": probe.tls_active,
                "message": "SMTP connection and authentication check succeeded.",
            }))
            .into_response()
        }
        Err(err) => {
            let _ = state.core.record_mail_test_result(false, Some(err.clone()));
            let _ = state.persist_snapshot();
            Json(json!({
                "ok": false,
                "banner": "",
                "latency_ms": u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX),
                "tls_active": false,
                "message": err,
            }))
            .into_response()
        }
    }
}

async fn api_list_infra_domains(State(state): State<ServerState>, headers: HeaderMap) -> Response {
    let auth = match require_auth(&state, &headers) {
        Ok(a) => a,
        Err(resp) => return resp,
    };
    if let Err(resp) = require_operator_or_admin(&auth) {
        return resp;
    }

    match state.core.list_managed_domains() {
        Ok(domains) => {
            let mut resp = Json(json!({ "domains": domains })).into_response();
            resp.headers_mut()
                .insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
            resp
        }
        Err(err) => map_workdeck_error(err),
    }
}

async fn api_upsert_infra_domain(
    State(state): State<ServerState>,
    headers: HeaderMap,
    Json(req): Json<UpsertManagedDomainInput>,
) -> Response {
    let auth = match require_auth(&state, &headers) {
        Ok(a) => a,
        Err(resp) => return resp,
    };
    if let Err(resp) = require_admin(&auth) {
        return resp;
    }

    let already_exists = req
        .id
        .as_deref()
        .and_then(|id| state.core.get_managed_domain(id).ok().flatten())
        .or_else(|| state.core.get_managed_domain(&req.domain).ok().flatten())
        .is_some();
    let should_auto_populate_records =
        !already_exists && req.records.as_ref().is_none_or(Vec::is_empty);

    let mut view = match state.core.upsert_managed_domain(req) {
        Ok(v) => v,
        Err(err) => return map_workdeck_error(err),
    };

    if should_auto_populate_records {
        let mut recommended = generate_recommended_dns_records(
            &view.domain,
            &view.primary_host_ip,
            &view.dkim_selector,
            &view.dkim_public_key_b64,
        );
        if !view.mail_enabled {
            recommended.retain(|r| {
                matches!(
                    r.record_type,
                    workdeck_core::DnsRecordType::A | workdeck_core::DnsRecordType::Aaaa
                ) && matches!(r.name.as_str(), "@" | "workdeck")
            });
        }
        if let Ok(updated) = state.core.upsert_managed_domain(UpsertManagedDomainInput {
            id: Some(view.id.clone()),
            domain: view.domain.clone(),
            dns_provider: view.dns_provider,
            api_endpoint: view.api_endpoint.clone(),
            zone_id: view.zone_id.clone(),
            api_token: None,
            primary_host_ip: view.primary_host_ip.clone(),
            auto_tls: view.auto_tls,
            mail_enabled: view.mail_enabled,
            dkim_selector: Some(view.dkim_selector.clone()),
            records: Some(recommended),
        }) {
            view = updated;
        }
    }

    if let Err(err) = state.persist_snapshot() {
        return map_workdeck_error(err);
    }
    state.realtime.broadcast_event(&json!({
        "type": "infra_updated",
        "action": "domain_upserted",
        "domain": view,
    }));

    let mut resp = (StatusCode::CREATED, Json(json!({ "domain": view }))).into_response();
    resp.headers_mut()
        .insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    resp
}

async fn api_delete_infra_domain(
    State(state): State<ServerState>,
    headers: HeaderMap,
    Path(id): Path<String>,
) -> Response {
    let auth = match require_auth(&state, &headers) {
        Ok(a) => a,
        Err(resp) => return resp,
    };
    if let Err(resp) = require_admin(&auth) {
        return resp;
    }

    match state.core.delete_managed_domain(&id) {
        Ok(domain) => {
            if let Err(err) = state.persist_snapshot() {
                return map_workdeck_error(err);
            }
            state.realtime.broadcast_event(&json!({
                "type": "infra_updated",
                "action": "domain_deleted",
                "domain_id": domain.id,
            }));
            Json(json!({ "deleted": true, "domain": domain })).into_response()
        }
        Err(err) => map_workdeck_error(err),
    }
}

async fn api_audit_infra_domain(
    State(state): State<ServerState>,
    headers: HeaderMap,
    Path(id): Path<String>,
) -> Response {
    let auth = match require_auth(&state, &headers) {
        Ok(a) => a,
        Err(resp) => return resp,
    };
    if let Err(resp) = require_operator_or_admin(&auth) {
        return resp;
    }

    let dom = match state.core.get_managed_domain(&id) {
        Ok(Some(d)) => d,
        Ok(None) => {
            return api_error(
                StatusCode::NOT_FOUND,
                "not_found",
                format!("managed domain '{id}' not found"),
            );
        }
        Err(err) => return map_workdeck_error(err),
    };

    let ctx = auth.execution_context(None);
    match state
        .core
        .invoke_action(
            &ctx,
            "infra.domain.audit_dns".to_string(),
            json!({ "domain": dom.domain }),
        )
        .await
    {
        Ok(PanelInvokeOutcome::Completed {
            output,
            audit_seq,
            audit_hash,
        }) => {
            if let Err(err) = state.persist_snapshot() {
                return map_workdeck_error(err);
            }
            let updated_view = state
                .core
                .get_managed_domain(&dom.id)
                .ok()
                .flatten()
                .map(|d| d.to_public_view());
            Json(json!({
                "audit": output,
                "domain": updated_view,
                "audit_seq": audit_seq,
                "audit_hash": audit_hash,
            }))
            .into_response()
        }
        Ok(outcome @ PanelInvokeOutcome::ConsentRequired { .. }) => {
            (StatusCode::ACCEPTED, Json(outcome)).into_response()
        }
        Err(err) => map_workdeck_error(err),
    }
}

async fn api_apply_infra_domain_dns(
    State(state): State<ServerState>,
    headers: HeaderMap,
    Path(id): Path<String>,
) -> Response {
    let auth = match require_auth(&state, &headers) {
        Ok(a) => a,
        Err(resp) => return resp,
    };
    if let Err(resp) = require_admin(&auth) {
        return resp;
    }

    let dom = match state.core.get_managed_domain(&id) {
        Ok(Some(d)) => d,
        Ok(None) => {
            return api_error(
                StatusCode::NOT_FOUND,
                "not_found",
                format!("managed domain '{id}' not found"),
            );
        }
        Err(err) => return map_workdeck_error(err),
    };

    let ctx = auth.execution_context(None);
    match state
        .core
        .invoke_action(
            &ctx,
            "infra.domain.apply_dns".to_string(),
            json!({ "domain": dom.domain }),
        )
        .await
    {
        Ok(outcome @ PanelInvokeOutcome::ConsentRequired { .. }) => {
            let _ = state.persist_snapshot();
            state.realtime.broadcast_event(&json!({
                "type": "consent_updated",
                "action": "requested",
                "domain": dom.domain,
                "outcome": outcome,
            }));
            (StatusCode::ACCEPTED, Json(outcome)).into_response()
        }
        Ok(outcome @ PanelInvokeOutcome::Completed { .. }) => {
            let _ = state.persist_snapshot();
            (StatusCode::OK, Json(outcome)).into_response()
        }
        Err(err) => map_workdeck_error(err),
    }
}

async fn api_rotate_infra_domain_dkim(
    State(state): State<ServerState>,
    headers: HeaderMap,
    Path(id): Path<String>,
) -> Response {
    let auth = match require_auth(&state, &headers) {
        Ok(a) => a,
        Err(resp) => return resp,
    };
    if let Err(resp) = require_admin(&auth) {
        return resp;
    }

    let dom = match state.core.get_managed_domain(&id) {
        Ok(Some(d)) => d,
        Ok(None) => {
            return api_error(
                StatusCode::NOT_FOUND,
                "not_found",
                format!("managed domain '{id}' not found"),
            );
        }
        Err(err) => return map_workdeck_error(err),
    };

    let ctx = auth.execution_context(None);
    match state
        .core
        .invoke_action(
            &ctx,
            "infra.mail.rotate_dkim".to_string(),
            json!({ "domain": dom.domain }),
        )
        .await
    {
        Ok(outcome @ PanelInvokeOutcome::ConsentRequired { .. }) => {
            let _ = state.persist_snapshot();
            state.realtime.broadcast_event(&json!({
                "type": "consent_updated",
                "action": "requested",
                "domain": dom.domain,
                "outcome": outcome,
            }));
            (StatusCode::ACCEPTED, Json(outcome)).into_response()
        }
        Ok(outcome @ PanelInvokeOutcome::Completed { .. }) => {
            let _ = state.persist_snapshot();
            (StatusCode::OK, Json(outcome)).into_response()
        }
        Err(err) => map_workdeck_error(err),
    }
}

async fn api_list_infra_servers(State(state): State<ServerState>, headers: HeaderMap) -> Response {
    let auth = match require_auth(&state, &headers) {
        Ok(a) => a,
        Err(resp) => return resp,
    };
    if let Err(resp) = require_operator_or_admin(&auth) {
        return resp;
    }

    match state.core.list_managed_servers() {
        Ok(servers) => {
            let mut resp = Json(json!({ "servers": servers })).into_response();
            resp.headers_mut()
                .insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
            resp
        }
        Err(err) => map_workdeck_error(err),
    }
}

async fn api_upsert_infra_server(
    State(state): State<ServerState>,
    headers: HeaderMap,
    Json(req): Json<UpsertManagedServerInput>,
) -> Response {
    let auth = match require_auth(&state, &headers) {
        Ok(a) => a,
        Err(resp) => return resp,
    };
    if let Err(resp) = require_admin(&auth) {
        return resp;
    }

    match state.core.upsert_managed_server(req) {
        Ok(server) => {
            if let Err(err) = state.persist_snapshot() {
                return map_workdeck_error(err);
            }
            state.realtime.broadcast_event(&json!({
                "type": "infra_updated",
                "action": "server_upserted",
                "server": server,
            }));
            let mut resp = (StatusCode::CREATED, Json(json!({ "server": server }))).into_response();
            resp.headers_mut()
                .insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
            resp
        }
        Err(err) => map_workdeck_error(err),
    }
}

async fn api_delete_infra_server(
    State(state): State<ServerState>,
    headers: HeaderMap,
    Path(id): Path<String>,
) -> Response {
    let auth = match require_auth(&state, &headers) {
        Ok(a) => a,
        Err(resp) => return resp,
    };
    if let Err(resp) = require_admin(&auth) {
        return resp;
    }

    match state.core.delete_managed_server(&id) {
        Ok(server) => {
            if let Err(err) = state.persist_snapshot() {
                return map_workdeck_error(err);
            }
            state.realtime.broadcast_event(&json!({
                "type": "infra_updated",
                "action": "server_deleted",
                "server_id": server.id,
            }));
            Json(json!({ "deleted": true, "server": server })).into_response()
        }
        Err(err) => map_workdeck_error(err),
    }
}

async fn api_probe_infra_server(
    State(state): State<ServerState>,
    headers: HeaderMap,
    Path(id): Path<String>,
) -> Response {
    let auth = match require_auth(&state, &headers) {
        Ok(a) => a,
        Err(resp) => return resp,
    };
    if let Err(resp) = require_operator_or_admin(&auth) {
        return resp;
    }

    let srv = match state.core.get_managed_server(&id) {
        Ok(Some(s)) => s,
        Ok(None) => {
            return api_error(
                StatusCode::NOT_FOUND,
                "not_found",
                format!("managed server '{id}' not found"),
            );
        }
        Err(err) => return map_workdeck_error(err),
    };

    let probe = probe_managed_server(&srv).await;
    match state.core.record_server_health(
        &srv.id,
        probe.status,
        Some(probe.latency_ms),
        probe.message.clone(),
    ) {
        Ok(server) => {
            if let Err(err) = state.persist_snapshot() {
                return map_workdeck_error(err);
            }
            state.realtime.broadcast_event(&json!({
                "type": "infra_updated",
                "action": "server_probed",
                "server": server,
            }));
            Json(json!({
                "server": server,
                "probe": probe,
            }))
            .into_response()
        }
        Err(err) => map_workdeck_error(err),
    }
}

#[derive(Debug, Deserialize)]
struct RestartInfraServiceRequest {
    service: String,
    #[serde(default)]
    reason: Option<String>,
}

async fn api_restart_infra_server_service(
    State(state): State<ServerState>,
    headers: HeaderMap,
    Path(id): Path<String>,
    Json(req): Json<RestartInfraServiceRequest>,
) -> Response {
    let auth = match require_auth(&state, &headers) {
        Ok(a) => a,
        Err(resp) => return resp,
    };
    if let Err(resp) = require_admin(&auth) {
        return resp;
    }

    let srv = match state.core.get_managed_server(&id) {
        Ok(Some(s)) => s,
        Ok(None) => {
            return api_error(
                StatusCode::NOT_FOUND,
                "not_found",
                format!("managed server '{id}' not found"),
            );
        }
        Err(err) => return map_workdeck_error(err),
    };

    let normalized_svc = req.service.trim().to_ascii_lowercase();
    if !ALLOWED_MANAGED_SERVICES.contains(&normalized_svc.as_str()) {
        return api_error(
            StatusCode::BAD_REQUEST,
            "invalid_service",
            format!(
                "unsupported service '{}'; allowed services: {}",
                req.service,
                ALLOWED_MANAGED_SERVICES.join(", ")
            ),
        );
    }

    let reason = req
        .reason
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or("operator_requested_restart");

    let ctx = auth.execution_context(None);
    match state
        .core
        .invoke_action(
            &ctx,
            "infra.server.restart_service".to_string(),
            json!({
                "server_id": srv.id,
                "service": normalized_svc,
                "reason": reason,
            }),
        )
        .await
    {
        Ok(outcome @ PanelInvokeOutcome::ConsentRequired { .. }) => {
            let _ = state.persist_snapshot();
            state.realtime.broadcast_event(&json!({
                "type": "consent_updated",
                "action": "requested",
                "server_id": srv.id,
                "service": normalized_svc,
                "outcome": outcome,
            }));
            (StatusCode::ACCEPTED, Json(outcome)).into_response()
        }
        Ok(outcome @ PanelInvokeOutcome::Completed { .. }) => {
            let _ = state.persist_snapshot();
            (StatusCode::OK, Json(outcome)).into_response()
        }
        Err(err) => map_workdeck_error(err),
    }
}

#[derive(Debug, Deserialize)]
struct InvokeInfraActionRequest {
    action: String,
    #[serde(default)]
    params: Option<Value>,
    #[serde(default)]
    agent_id: Option<String>,
    #[serde(default)]
    scopes: Option<Vec<String>>,
}

async fn api_invoke_infra_action(
    State(state): State<ServerState>,
    headers: HeaderMap,
    Json(req): Json<InvokeInfraActionRequest>,
) -> Response {
    let auth = match require_auth(&state, &headers) {
        Ok(a) => a,
        Err(resp) => return resp,
    };

    let params = match req.params {
        Some(Value::Object(map)) => Value::Object(map),
        Some(Value::Null) | None => json!({}),
        Some(_) => {
            return api_error(
                StatusCode::BAD_REQUEST,
                "invalid_params",
                "action 'params' must be a JSON object",
            );
        }
    };

    let ctx = auth.execution_context_narrowed(req.agent_id, req.scopes);
    match state.core.invoke_action(&ctx, req.action, params).await {
        Ok(outcome @ PanelInvokeOutcome::Completed { .. }) => {
            let _ = state.persist_snapshot();
            (StatusCode::OK, Json(outcome)).into_response()
        }
        Ok(outcome @ PanelInvokeOutcome::ConsentRequired { .. }) => {
            let _ = state.persist_snapshot();
            state.realtime.broadcast_event(&json!({
                "type": "consent_updated",
                "action": "requested",
                "outcome": outcome,
            }));
            (StatusCode::ACCEPTED, Json(outcome)).into_response()
        }
        Err(err) => map_workdeck_error(err),
    }
}

async fn api_ota_demo_manifest(State(state): State<ServerState>, headers: HeaderMap) -> Response {
    let _auth = match require_auth(&state, &headers) {
        Ok(a) => a,
        Err(resp) => return resp,
    };
    match state.core.ota().demo_manifest() {
        Ok(manifest) => Json(json!({
            "signed_manifest": manifest,
            "manifest": manifest,
            "key_id": state.core.ota().key_id(),
            "verifying_key_hex": state.core.ota().verifying_key_hex(),
            "pinned_signing_cert_sha256": state.core.ota().pinned_signing_cert_sha256(),
            "expected_package_name": DEMO_ANDROID_PACKAGE,
            "package_name": DEMO_ANDROID_PACKAGE,
            "target_arch": DEMO_ANDROID_ARCH,
            "channel": DEMO_ANDROID_CHANNEL,
            "current_version": "2.0.0",
            "current_version_code": 200,
            "device_sdk": 34,
        }))
        .into_response(),
        Err(err) => map_workdeck_error(err),
    }
}

#[derive(Debug, Deserialize)]
struct VerifyOtaRequest {
    #[serde(alias = "signed_manifest")]
    manifest: SignedReleaseManifest,
    #[serde(default)]
    current_version: Option<String>,
    #[serde(default)]
    current_version_code: Option<u64>,
    #[serde(default)]
    device_sdk: Option<u32>,
    #[serde(default)]
    expected_channel: Option<String>,
    #[serde(default)]
    expected_package_name: Option<String>,
    #[serde(default)]
    pinned_signing_cert_sha256: Option<String>,
}

async fn api_ota_verify(
    State(state): State<ServerState>,
    headers: HeaderMap,
    Json(req): Json<VerifyOtaRequest>,
) -> Response {
    let _auth = match require_auth(&state, &headers) {
        Ok(a) => a,
        Err(resp) => return resp,
    };
    let current_ver = req
        .current_version
        .as_deref()
        .map(parse_panel_semver)
        .unwrap_or(SemVer::new(2, 0, 0));
    let current_code = req.current_version_code.unwrap_or(200);
    let device_sdk = req.device_sdk.unwrap_or(34);
    let expected_channel = req
        .expected_channel
        .as_deref()
        .unwrap_or(DEMO_ANDROID_CHANNEL);

    let report = state.core.ota().evaluate_manifest(
        &req.manifest,
        current_ver,
        current_code,
        device_sdk,
        expected_channel,
        req.expected_package_name.as_deref(),
        req.pinned_signing_cert_sha256.as_deref(),
    );
    Json(report).into_response()
}

// ---------------------------------------------------------------------------
// OPC Hardware + Algorithm Operations (Tallier) & LAN Drop Hub (Ferry)
// ---------------------------------------------------------------------------

async fn api_ops_overview(State(state): State<ServerState>, headers: HeaderMap) -> Response {
    let auth = match require_auth(&state, &headers) {
        Ok(a) => a,
        Err(resp) => return resp,
    };
    if let Err(resp) = require_scope(&auth, "office:read") {
        return resp;
    }
    match state.core.ops_overview("USD") {
        Ok(overview) => Json(overview).into_response(),
        Err(err) => map_workdeck_error(err),
    }
}

#[derive(Debug, Deserialize)]
struct ImportBomCsvBody {
    bom_id: String,
    product_sku: String,
    revision: String,
    csv_text: String,
}

async fn api_ops_import_bom_csv(
    State(state): State<ServerState>,
    headers: HeaderMap,
    Json(body): Json<ImportBomCsvBody>,
) -> Response {
    let auth = match require_auth(&state, &headers) {
        Ok(a) => a,
        Err(resp) => return resp,
    };
    if let Err(resp) = require_scope(&auth, "office:write") {
        return resp;
    }
    match state.core.ops_import_bom_csv(
        &body.bom_id,
        &body.product_sku,
        &body.revision,
        &body.csv_text,
    ) {
        Ok(spec) => Json(spec).into_response(),
        Err(err) => map_workdeck_error(err),
    }
}

#[derive(Debug, Deserialize)]
struct PlanShortagesBody {
    product_sku: String,
    target_units: i64,
    #[serde(default)]
    currency: Option<String>,
}

async fn api_ops_plan_shortages(
    State(state): State<ServerState>,
    headers: HeaderMap,
    Json(body): Json<PlanShortagesBody>,
) -> Response {
    let auth = match require_auth(&state, &headers) {
        Ok(a) => a,
        Err(resp) => return resp,
    };
    if let Err(resp) = require_scope(&auth, "office:read") {
        return resp;
    }
    let currency = body.currency.as_deref().unwrap_or("USD");
    match state
        .core
        .ops_plan_shortages(&body.product_sku, body.target_units, currency)
    {
        Ok(report) => Json(report).into_response(),
        Err(err) => map_workdeck_error(err),
    }
}

async fn api_ops_receive_stock(
    State(state): State<ServerState>,
    headers: HeaderMap,
    Json(input): Json<ReceiveStockInput>,
) -> Response {
    let auth = match require_auth(&state, &headers) {
        Ok(a) => a,
        Err(resp) => return resp,
    };
    if let Err(resp) = require_scope(&auth, "office:write") {
        return resp;
    }
    match state.core.ops_receive_stock(input) {
        Ok(entry) => Json(entry).into_response(),
        Err(err) => map_workdeck_error(err),
    }
}

async fn api_ops_post_journal(
    State(state): State<ServerState>,
    headers: HeaderMap,
    Json(draft): Json<JournalDraft>,
) -> Response {
    let auth = match require_auth(&state, &headers) {
        Ok(a) => a,
        Err(resp) => return resp,
    };
    if let Err(resp) = require_scope(&auth, "office:write") {
        return resp;
    }
    match state.core.ops_post_journal_entry(draft) {
        Ok(entry) => Json(entry).into_response(),
        Err(err) => map_workdeck_error(err),
    }
}

async fn api_ops_project_pnl(
    State(state): State<ServerState>,
    headers: HeaderMap,
    Path(project_id): Path<String>,
) -> Response {
    let auth = match require_auth(&state, &headers) {
        Ok(a) => a,
        Err(resp) => return resp,
    };
    if let Err(resp) = require_scope(&auth, "office:read") {
        return resp;
    }
    match state.core.ops_project_pnl(&project_id, "USD") {
        Ok(pnl) => Json(pnl).into_response(),
        Err(err) => map_workdeck_error(err),
    }
}

async fn api_lan_drop_info(State(state): State<ServerState>, headers: HeaderMap) -> Response {
    let auth = match require_auth(&state, &headers) {
        Ok(a) => a,
        Err(resp) => return resp,
    };
    if let Err(resp) = require_scope(&auth, "office:read") {
        return resp;
    }
    match state.core.lan_drop_snapshot() {
        Ok(snapshot) => Json(snapshot).into_response(),
        Err(err) => map_workdeck_error(err),
    }
}

#[derive(Debug, Deserialize)]
struct RegisterLanPeerBody {
    announcement: DeviceAnnouncement,
    #[serde(default)]
    source_ip: Option<String>,
}

async fn api_lan_drop_register_peer(
    State(state): State<ServerState>,
    headers: HeaderMap,
    Json(body): Json<RegisterLanPeerBody>,
) -> Response {
    let auth = match require_auth(&state, &headers) {
        Ok(a) => a,
        Err(resp) => return resp,
    };
    if let Err(resp) = require_scope(&auth, "office:write") {
        return resp;
    }
    let parsed_ip = match body.source_ip.as_deref() {
        Some(raw) => match raw.parse::<std::net::IpAddr>() {
            Ok(ip) => Some(ip),
            Err(_) => {
                return api_error(
                    StatusCode::BAD_REQUEST,
                    "invalid_source_ip",
                    "source_ip must be a valid IPv4 or IPv6 address",
                );
            }
        },
        None => None,
    };
    match state
        .core
        .lan_drop_register_peer(body.announcement, parsed_ip)
    {
        Ok(recorded) => Json(json!({ "recorded": recorded })).into_response(),
        Err(err) => map_workdeck_error(err),
    }
}

// ---------------------------------------------------------------------------
// WebSocket Upgrade Endpoints
// ---------------------------------------------------------------------------

struct WsConnectionGuard {
    counter: Arc<AtomicUsize>,
}

impl WsConnectionGuard {
    fn new(counter: Arc<AtomicUsize>) -> Self {
        counter.fetch_add(1, Ordering::Relaxed);
        Self { counter }
    }
}

impl Drop for WsConnectionGuard {
    fn drop(&mut self) {
        self.counter.fetch_sub(1, Ordering::Relaxed);
    }
}

async fn ws_agent_upgrade(
    ws: WebSocketUpgrade,
    Path(panel_id): Path<String>,
    State(state): State<ServerState>,
) -> Response {
    if panel_id.trim().is_empty() {
        return api_error(
            StatusCode::BAD_REQUEST,
            "invalid_panel_id",
            "panel_id path segment must not be empty",
        );
    }
    let core = Arc::clone(&state.core);
    let hub = Arc::clone(&state.hub);
    let ws_counter = Arc::clone(&state.ws_connections_active);
    ws.on_upgrade(move |socket| async move {
        let _guard = WsConnectionGuard::new(ws_counter);
        handle_agent_socket(socket, panel_id, core, hub).await;
    })
}

async fn ws_console_upgrade(
    ws: WebSocketUpgrade,
    headers: HeaderMap,
    Path(panel_id): Path<String>,
    State(state): State<ServerState>,
) -> Response {
    // Strict CSWSH defense: validate browser Origin header BEFORE WebSocket upgrade.
    if !validate_console_origin(&headers, state.bound_port, &state.allowed_origins) {
        return api_error(
            StatusCode::FORBIDDEN,
            "untrusted_origin",
            "WebSocket console handshake rejected: missing or untrusted Origin header (CSWSH protection)",
        );
    }
    if let Err(resp) = require_auth(&state, &headers) {
        return resp;
    }
    let core = Arc::clone(&state.core);
    let hub = Arc::clone(&state.hub);
    let ws_counter = Arc::clone(&state.ws_connections_active);
    ws.on_upgrade(move |socket| async move {
        let _guard = WsConnectionGuard::new(ws_counter);
        handle_console_socket(socket, panel_id, core, hub).await;
    })
}

async fn ws_workspace_upgrade(
    ws: WebSocketUpgrade,
    headers: HeaderMap,
    State(state): State<ServerState>,
) -> Response {
    if !validate_console_origin(&headers, state.bound_port, &state.allowed_origins) {
        return api_error(
            StatusCode::FORBIDDEN,
            "untrusted_origin",
            "WebSocket workspace handshake rejected: missing or untrusted Origin header (CSWSH protection)",
        );
    }
    let auth = match require_auth(&state, &headers) {
        Ok(a) => a,
        Err(resp) => return resp,
    };
    let realtime = Arc::clone(&state.realtime);
    let ws_counter = Arc::clone(&state.ws_connections_active);
    ws.on_upgrade(move |socket| async move {
        let _guard = WsConnectionGuard::new(ws_counter);
        handle_workspace_socket(socket, auth, realtime).await;
    })
}

async fn ws_meeting_upgrade(
    ws: WebSocketUpgrade,
    headers: HeaderMap,
    Path(meeting_id): Path<String>,
    State(state): State<ServerState>,
) -> Response {
    if !validate_console_origin(&headers, state.bound_port, &state.allowed_origins) {
        return api_error(
            StatusCode::FORBIDDEN,
            "untrusted_origin",
            "WebSocket meeting handshake rejected: missing or untrusted Origin header (CSWSH protection)",
        );
    }
    if !is_valid_meeting_id(&meeting_id) {
        return api_error(
            StatusCode::BAD_REQUEST,
            "invalid_meeting_id",
            "meeting_id must be 1..=128 ASCII alphanumeric, '-', '_', or '.' characters",
        );
    }
    let auth = match require_auth(&state, &headers) {
        Ok(a) => a,
        Err(resp) => return resp,
    };
    let meetings = Arc::clone(&state.meetings);
    let ws_counter = Arc::clone(&state.ws_connections_active);
    ws.on_upgrade(move |socket| async move {
        let _guard = WsConnectionGuard::new(ws_counter);
        handle_meeting_socket(socket, meeting_id, auth, meetings).await;
    })
}

// ---------------------------------------------------------------------------
// Query & Parsing Helpers
// ---------------------------------------------------------------------------

fn parse_task_status(raw: &str) -> Option<TaskStatus> {
    match raw.trim().to_ascii_lowercase().as_str() {
        "backlog" => Some(TaskStatus::Backlog),
        "in_progress" => Some(TaskStatus::InProgress),
        "in_review" => Some(TaskStatus::InReview),
        "done" => Some(TaskStatus::Done),
        _ => None,
    }
}

fn parse_task_priority(raw: &str) -> Option<TaskPriority> {
    match raw.trim().to_ascii_lowercase().as_str() {
        "low" => Some(TaskPriority::Low),
        "medium" => Some(TaskPriority::Medium),
        "high" => Some(TaskPriority::High),
        "urgent" => Some(TaskPriority::Urgent),
        _ => None,
    }
}

fn parse_approval_status(raw: &str) -> Option<ApprovalOverallStatus> {
    match raw.trim().to_ascii_lowercase().as_str() {
        "pending" => Some(ApprovalOverallStatus::Pending),
        "approved" => Some(ApprovalOverallStatus::Approved),
        "rejected" => Some(ApprovalOverallStatus::Rejected),
        "cancelled" => Some(ApprovalOverallStatus::Cancelled),
        _ => None,
    }
}

fn parse_entity_refs(items: Vec<Value>) -> Result<Vec<EntityRef>, WorkdeckError> {
    let mut out = Vec::with_capacity(items.len());
    for item in items {
        match item {
            Value::String(uri) => {
                out.push(EntityRef::parse_uri(&uri)?);
            }
            other => {
                let parsed: EntityRef = serde_json::from_value(other).map_err(|err| {
                    WorkdeckError::InvalidInput(format!("invalid linked entity ref: {err}"))
                })?;
                out.push(parsed);
            }
        }
    }
    Ok(out)
}

fn query_param(uri: &Uri, key: &str) -> Option<String> {
    let raw_query = uri.query()?;
    for pair in raw_query.split('&') {
        let (k, v) = pair.split_once('=').unwrap_or((pair, ""));
        if percent_decode(k) == key {
            return Some(percent_decode(v));
        }
    }
    None
}

fn percent_decode(input: &str) -> String {
    let bytes = input.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut idx = 0;
    while idx < bytes.len() {
        match bytes[idx] {
            b'+' => {
                out.push(b' ');
                idx += 1;
            }
            b'%' if idx + 2 < bytes.len() => {
                let hi = from_hex_digit(bytes[idx + 1]);
                let lo = from_hex_digit(bytes[idx + 2]);
                if let (Some(h), Some(l)) = (hi, lo) {
                    out.push((h << 4) | l);
                    idx += 3;
                } else {
                    out.push(bytes[idx]);
                    idx += 1;
                }
            }
            b => {
                out.push(b);
                idx += 1;
            }
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn from_hex_digit(b: u8) -> Option<u8> {
    match b {
        b'0'..=b'9' => Some(b - b'0'),
        b'a'..=b'f' => Some(b - b'a' + 10),
        b'A'..=b'F' => Some(b - b'A' + 10),
        _ => None,
    }
}

fn percent_decode_header_value(input: &str) -> String {
    let bytes = input.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut idx = 0;
    while idx < bytes.len() {
        if bytes[idx] == b'%' && idx + 2 < bytes.len() {
            if let (Some(h), Some(l)) = (
                from_hex_digit(bytes[idx + 1]),
                from_hex_digit(bytes[idx + 2]),
            ) {
                out.push((h << 4) | l);
                idx += 3;
                continue;
            }
        }
        out.push(bytes[idx]);
        idx += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn percent_encode_query_value(input: &str) -> String {
    const HEX: &[u8; 16] = b"0123456789ABCDEF";
    let mut out = String::with_capacity(input.len() * 3);
    for &byte in input.as_bytes() {
        if byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'.' | b'_' | b'~') {
            out.push(char::from(byte));
        } else {
            out.push('%');
            out.push(char::from(HEX[usize::from(byte >> 4)]));
            out.push(char::from(HEX[usize::from(byte & 0x0F)]));
        }
    }
    out
}

fn shell_single_quote_escape(input: &str) -> String {
    input.replace('\'', "'\\''")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn etag_computation_and_if_none_match_parsing_work() -> Result<(), Box<dyn std::error::Error>> {
        let etag = compute_asset_etag(b"body { color: inherit; }");
        assert!(etag.starts_with('"') && etag.ends_with('"'));
        assert_eq!(etag.len(), 26); // 24 hex chars + 2 quotes

        let mut headers = HeaderMap::new();
        assert!(!if_none_match_matches(&headers, &etag));

        headers.insert(header::IF_NONE_MATCH, HeaderValue::from_str(&etag)?);
        assert!(if_none_match_matches(&headers, &etag));

        // Weak ETag and multi-tag lists match per RFC 9110 weak comparison.
        headers.insert(
            header::IF_NONE_MATCH,
            HeaderValue::from_str(&format!("\"stale\", W/{etag}"))?,
        );
        assert!(if_none_match_matches(&headers, &etag));

        // Wildcard matches any asset.
        headers.insert(header::IF_NONE_MATCH, HeaderValue::from_static("*"));
        assert!(if_none_match_matches(&headers, &etag));

        // Non-matching ETag does not match.
        headers.insert(
            header::IF_NONE_MATCH,
            HeaderValue::from_static("\"000000000000000000000000\""),
        );
        assert!(!if_none_match_matches(&headers, &etag));
        Ok(())
    }

    #[tokio::test]
    async fn proactive_reminder_ticker_dispatches_once_and_shuts_down_cleanly(
    ) -> Result<(), Box<dyn std::error::Error>> {
        let state = ServerState::from_config(&ServerConfig::default(), None)?;
        let mut rx = state.realtime.subscribe();

        let created = state.core.create_personal_reminder(
            "user-alice",
            workdeck_core::CreateReminderInput {
                title: "Send client milestone invoice".into(),
                notes: "Due right now".into(),
                due_at: Utc::now() - chrono::Duration::seconds(5),
                recurrence: workdeck_core::ReminderRecurrence::Once,
                source_ref: None,
            },
            |_| Ok(()),
        )?;

        let (tx, rx_shutdown) = tokio::sync::watch::channel(false);
        let handle = spawn_reminder_ticker(state.clone(), rx_shutdown);

        let raw_msg = tokio::time::timeout(std::time::Duration::from_secs(3), rx.recv()).await??;
        let payload: Value = serde_json::from_str(&raw_msg)?;
        assert_eq!(payload["type"], "assistant_reminder_due");
        assert_eq!(payload["owner"], "user-alice");
        assert_eq!(payload["reminder"]["id"], created.id.to_string());
        assert!(payload["reminder"]["notified_at"].is_string());

        // Second dispatch does NOT fire again for the same due window.
        assert_eq!(dispatch_due_personal_reminders(&state), 0);

        // Clean shutdown via watch channel completes promptly.
        let _ = tx.send(true);
        tokio::time::timeout(std::time::Duration::from_secs(2), handle).await??;
        Ok(())
    }

    #[test]
    fn markdown_export_disposition_strips_bidi_windows_reserved_caps_utf8_bytes_and_blocks_injection(
    ) -> Result<(), Box<dyn std::error::Error>> {
        let cases: &[(&str, &str, &str)] = &[
            // 1. Unicode bidi override / isolate / mark controls
            (
                "doc-bidi",
                "\u{202E}dm.exe\u{202C}\u{2066}plan\u{2069}\u{200E}\u{200F}\u{061C}",
                "bidi controls",
            ),
            // 2. Reserved Windows device names (upper/lower/dotted/fallback id)
            ("doc-1", "CON", "reserved CON"),
            ("doc-2", "prn", "reserved prn"),
            ("doc-3", "AUX.v1", "reserved AUX.v1"),
            ("doc-4", "NUL.md", "reserved NUL.md"),
            ("doc-5", "com1", "reserved com1"),
            ("doc-6", "COM9", "reserved COM9"),
            ("doc-7", "LPT1", "reserved LPT1"),
            ("doc-8", "lpt9.draft", "reserved lpt9.draft"),
            ("CON", "   ", "reserved doc_id fallback CON"),
            // 3. Windows-invalid characters & HTTP header separators
            (
                "doc-win",
                "Spec <2027>: \"Q1\" | Draft? *Final* \\ / ; end",
                "windows-invalid chars",
            ),
            // 4. Multibyte UTF-8 exceeding 120 bytes (3-byte CJK + 4-byte emoji)
            (
                "doc-utf8-cap",
                "季度架构与治理评审报告🚀🎯季度架构与治理评审报告🚀🎯季度架构与治理评审报告🚀🎯季度架构与治理评审报告🚀🎯",
                "multibyte 120-byte cap",
            ),
            // 5. CRLF & path traversal injection
            (
                "doc-crlf",
                "../etc/passwd\r\nContent-Type: text/html; evil=\"1\"",
                "CRLF & traversal",
            ),
            // 6. Empty / punctuation-only titles
            ("doc-empty", "", "empty title"),
            ("///", "...   ...", "empty title & non-alnum doc_id"),
        ];

        for &(doc_id, raw_title, label) in cases {
            let cd = build_markdown_export_disposition(doc_id, raw_title);
            assert!(
                HeaderValue::from_str(&cd).is_ok(),
                "{label}: invalid HeaderValue: {cd}"
            );
            assert!(
                !cd.contains('\r') && !cd.contains('\n'),
                "{label}: CR/LF present in {cd}"
            );
            assert!(!cd.contains(".."), "{label}: '..' present in {cd}");
            assert_eq!(cd.matches('"').count(), 2, "{label}: quotes in {cd}");
            assert_eq!(cd.matches(';').count(), 2, "{label}: semicolons in {cd}");

            let ascii_part = cd
                .split("filename=\"")
                .nth(1)
                .and_then(|s| s.split('"').next())
                .ok_or("missing ascii filename")?;
            let encoded_part = cd
                .split("filename*=UTF-8''")
                .nth(1)
                .ok_or("missing rfc5987 filename*")?;
            let decoded_utf8 = percent_decode_header_value(encoded_part);

            for name in [ascii_part, decoded_utf8.as_str()] {
                assert!(
                    name.ends_with(".md"),
                    "{label}: expected .md suffix in {name}"
                );
                assert!(
                    name.len() <= MAX_MARKDOWN_EXPORT_FILENAME_BYTES,
                    "{label}: UTF-8 byte length {} > 120 for {name}",
                    name.len()
                );
                assert!(
                    !name.chars().any(char::is_control)
                        && !name.chars().any(is_bidi_formatting_control)
                        && !name.chars().any(is_windows_invalid_or_header_sep),
                    "{label}: forbidden char in {name}"
                );
                let stem = name.strip_suffix(".md").unwrap_or(name);
                assert!(
                    !is_windows_reserved_device_stem(stem),
                    "{label}: Windows reserved stem leaked in {name}"
                );
            }
        }
        Ok(())
    }
}

//! HTTP REST API, session cookie authentication, durable snapshot/blob persistence,
//! CSP-nonce HTML delivery, security-header middleware, external MCP gateway, and
//! WebSocket router for `workdeck-server`.

use std::collections::{BTreeMap, BTreeSet};
use std::net::SocketAddr;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Instant;

use axum::body::Body;
use axum::extract::{DefaultBodyLimit, Path, State, WebSocketUpgrade};
use axum::http::{header, HeaderMap, HeaderName, HeaderValue, Request, StatusCode, Uri};
use axum::middleware::{self, Next};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, patch, post};
use axum::{Json, Router};
use base64::engine::general_purpose::STANDARD as BASE64;
use base64::Engine as _;
use chrono::{DateTime, Utc};
use cordon_core::CordonError;
use cordon_mcp::{parse_jsonrpc_line, McpServer};
use cordon_tauri_bridge::BridgeError;
use rand::RngCore;
use serde::{Deserialize, Deserializer, Serialize};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use tokio::net::TcpListener;
use uuid::Uuid;
use weir_manifest::{SemVer, SignedReleaseManifest};
use workdeck_core::{
    parse_panel_semver, ApprovalCategory, ApprovalOverallStatus, ApprovalStageInput, AttachmentRef,
    BlobMetadata, CalendarEventUpdate, ChannelKind, CreateCalendarEventInput, CreateTaskInput,
    PanelInvokeOutcome, PersistedWorkspaceSnapshot, PostMessageInput, PublicUserView, RsvpStatus,
    SubmitApprovalInput, TaskFilter, TaskPriority, TaskStatus, TaskUpdate, UserRole,
    WorkdeckConfig, WorkdeckError, WorkdeckState, DEFAULT_OPS_CHANNEL, DEMO_ANDROID_ARCH,
    DEMO_ANDROID_CHANNEL, DEMO_ANDROID_PACKAGE, WIRE_PROTOCOL_VERSION,
};
use workdeck_storage::{
    content_disposition_for, normalize_content_type, search_documents, AtomicJsonStore, BlobStore,
    PasswordHasher, SearchDocument, SessionAuthority, SessionSecret, StorageError,
    VerifiedBackupBundle, MAX_BLOB_BYTES,
};
use workgraph_schema::{Document, DocumentPatch, EntityRef, SchemaError};

use crate::auth::{
    auth_rate_limit_key, build_clear_session_cookie, build_session_set_cookie,
    ensure_demo_password_hashes, extract_session_cookie, resolve_auth, AuthRateLimiter,
    AuthenticatedUser, SESSION_TTL_SECS,
};
use crate::mcp::build_mcp_server;
use crate::realtime::{
    handle_meeting_socket, handle_workspace_socket, is_valid_meeting_id, MeetingSignalingHub,
    WorkspaceRealtimeHub,
};
use crate::ws::{handle_agent_socket, handle_console_socket, validate_console_origin, PanelWsHub};

/// Max JSON request body size accepted by `POST /api/files` (allows 10 MiB binary base64-encoded).
const MAX_FILE_UPLOAD_BODY_BYTES: usize = 16 * 1024 * 1024;
const DEFAULT_SEARCH_LIMIT: usize = 25;
const MAX_SEARCH_LIMIT: usize = 100;

const EMBEDDED_INDEX_HTML: &str = include_str!("../../../web/index.html");
const EMBEDDED_STYLES_CSS: &[u8] = include_bytes!("../../../web/styles.css");
const EMBEDDED_APP_JS: &[u8] = include_bytes!("../../../web/app.js");
const EMBEDDED_MANIFEST_WEBMANIFEST: &[u8] = include_bytes!("../../../web/manifest.webmanifest");
const EMBEDDED_ICON_SVG: &[u8] = include_bytes!("../../../web/icon.svg");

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
    /// Additional explicitly trusted browser WebSocket `Origin` values.
    pub allowed_origins: Vec<String>,
}

impl Default for ServerConfig {
    fn default() -> Self {
        Self {
            bind_addr: SocketAddr::from(([127, 0, 0, 1], 8787)),
            web_dir: PathBuf::from("web"),
            demo: true,
            data_dir: None,
            allowed_origins: Vec::new(),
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
    /// Optional crash-safe atomic JSON snapshot store (`--data-dir`).
    pub snapshot_store: Option<Arc<AtomicJsonStore>>,
    /// Content-addressed attachment blob store (disk-backed or in-memory).
    pub blobs: Arc<BlobStore>,
    /// Tamper-proof HMAC-SHA256 session cookie authority.
    pub sessions: Arc<SessionAuthority>,
    /// Sliding-window rate limiter guarding authentication endpoints.
    pub auth_rate_limiter: Arc<AuthRateLimiter>,
    /// Static web asset directory (checked before `<exe_dir>/web` and compiled-in assets).
    pub web_dir: PathBuf,
    /// Explicitly configured allowed `Origin` header values for browser WebSockets.
    pub allowed_origins: Vec<String>,
    /// Bound port used for strict loopback CSWSH `Origin` validation (when known).
    pub bound_port: Option<u16>,
    /// Monotonic server startup timestamp for `/api/version` uptime reporting.
    pub started_at: Instant,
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
            if let Some(snap) = store
                .load_snapshot::<PersistedWorkspaceSnapshot>()
                .map_err(storage_init_error)?
            {
                core.restore_snapshot(snap)?;
            }
        }

        if config.demo {
            ensure_demo_password_hashes(&core)?;
        }

        let mcp = Arc::new(build_mcp_server(Arc::clone(&core))?);

        Ok(Self {
            core,
            hub,
            realtime: Arc::new(WorkspaceRealtimeHub::new()),
            meetings: Arc::new(MeetingSignalingHub::new()),
            mcp,
            snapshot_store,
            blobs,
            sessions,
            auth_rate_limiter: Arc::new(AuthRateLimiter::default()),
            web_dir: config.web_dir.clone(),
            allowed_origins: config.allowed_origins.clone(),
            bound_port: bound_port.or_else(|| {
                let p = config.bind_addr.port();
                (p != 0).then_some(p)
            }),
            started_at: Instant::now(),
        })
    }

    /// Atomically persists the complete workspace snapshot to disk when `data_dir` is configured.
    pub fn persist_snapshot(&self) -> Result<(), WorkdeckError> {
        if let Some(ref store) = self.snapshot_store {
            let snap = self.core.export_snapshot()?;
            store.save_snapshot(&snap).map_err(|err| {
                WorkdeckError::Internal(format!("failed to persist workspace snapshot: {err}"))
            })?;
        }
        Ok(())
    }
}

fn storage_init_error(err: StorageError) -> WorkdeckError {
    WorkdeckError::Internal(format!("storage initialization error: {err}"))
}

/// Builds the complete hardened Axum [`Router`] with security-header middleware,
/// auth & persistence endpoints, full Feishu/DingTalk office collaboration APIs,
/// external MCP gateway, conference panel operations, and CSWSH-protected WebSockets.
pub fn build_router(state: ServerState) -> Router {
    let file_upload_route = Router::new()
        .route("/api/files", post(api_upload_file))
        .layer(DefaultBodyLimit::max(MAX_FILE_UPLOAD_BODY_BYTES));

    Router::new()
        // Static Web Console assets (CSP nonce on HTML; disk -> <exe_dir>/web -> embedded)
        .route("/", get(serve_index))
        .route("/index.html", get(serve_index))
        .route("/styles.css", get(serve_styles))
        .route("/app.js", get(serve_app_js))
        .route("/manifest.webmanifest", get(serve_manifest))
        .route("/icon.svg", get(serve_icon_svg))
        .route("/favicon.ico", get(serve_favicon))
        // Health, Version & Authentication
        .route("/api/health", get(api_health))
        .route("/api/version", get(api_version))
        .route("/api/auth/status", get(api_auth_status))
        .route("/api/auth/setup", post(api_auth_setup))
        .route("/api/auth/login", post(api_auth_login))
        .route("/api/auth/register", post(api_auth_register))
        .route("/api/auth/logout", post(api_auth_logout))
        .route("/api/auth/demo-switch", post(api_auth_demo_switch))
        // Workspace Overview & Global Search
        .route("/api/workspace/summary", get(api_workspace_summary))
        .route("/api/search", get(api_search))
        // Organization Directory & Admin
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
        // Team Messenger (Channels, DMs, Threads, Reactions, Edits/Deletes)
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
        .route(
            "/api/messages/{id}",
            patch(api_edit_message).delete(api_delete_message),
        )
        // Safe Content-Addressed File Attachments
        .merge(file_upload_route)
        .route("/api/files/{blob_id}", get(api_download_file))
        // Collaborative Docs, Spaces, Comments, Revision History & Backlinks
        .route(
            "/api/docs/spaces",
            get(api_list_doc_spaces).post(api_create_doc_space),
        )
        .route("/api/docs", get(api_list_docs))
        .route("/api/docs/import-markdown", post(api_import_markdown))
        .route("/api/docs/{id}", get(api_get_doc))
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
        .route(
            "/api/calendar/events",
            get(api_list_calendar_events).post(api_create_calendar_event),
        )
        .route(
            "/api/calendar/events/{id}/rsvp",
            post(api_rsvp_calendar_event),
        )
        .route(
            "/api/calendar/events/{id}",
            patch(api_update_calendar_event).delete(api_delete_calendar_event),
        )
        // AI Copilot & External MCP Gateway
        .route("/api/copilot/chat", post(api_copilot_chat))
        .route("/api/mcp", post(api_mcp_rpc))
        // Conference Panel Operations, Cordon L0-L3, Waybook SOPs, Weir OTA
        .route("/api/panels", get(api_list_panels))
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
        .route("/api/panels/{id}/sop/run", post(api_run_sop))
        .route("/api/sop/pending", get(api_list_pending_sops))
        .route("/api/sop/runs/{run_id}/resume", post(api_resume_sop))
        .route("/api/ota/demo-manifest", get(api_ota_demo_manifest))
        .route("/api/ota/verify", post(api_ota_verify))
        // Real-Time WebSocket Endpoints
        .route("/ws/agent/{panel_id}", get(ws_agent_upgrade))
        .route("/ws/console/{panel_id}", get(ws_console_upgrade))
        .route("/ws/workspace", get(ws_workspace_upgrade))
        .route("/ws/meeting/{meeting_id}", get(ws_meeting_upgrade))
        .layer(middleware::from_fn(security_headers_middleware))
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

/// Runs the Workdeck HTTP + WebSocket server until Ctrl-C shutdown.
pub async fn serve(config: ServerConfig) -> Result<(), WorkdeckError> {
    let (local_addr, router, listener) = bind_and_prepare(config).await?;
    eprintln!("Workdeck server listening on http://{local_addr}");
    axum::serve(listener, router)
        .with_graceful_shutdown(shutdown_signal())
        .await
        .map_err(|err| WorkdeckError::Internal(format!("server error: {err}")))?;
    Ok(())
}

async fn shutdown_signal() {
    let _ = tokio::signal::ctrl_c().await;
}

/// Security-header middleware applied to EVERY HTTP response (Modern Web Guidance & AGENTS.md III.3).
async fn security_headers_middleware(req: Request<Body>, next: Next) -> Response {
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
        HeaderValue::from_static("same-origin"),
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
    resolve_auth(&state.core, &state.sessions, headers)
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
        "wire_protocol_version": WIRE_PROTOCOL_VERSION,
        "demo": state.core.is_demo(),
        "persistent": state.snapshot_store.is_some(),
        "web_asset_source": web_asset_source,
        "uptime_secs": state.started_at.elapsed().as_secs(),
    }))
    .into_response();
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
    let demo = state.core.is_demo();
    let auth = resolve_auth(&state.core, &state.sessions, &headers).ok();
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
        "user": user,
        "demo_users": demo_users,
    }))
    .into_response();
    resp.headers_mut()
        .insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    resp
}

#[derive(Debug, Deserialize)]
struct AuthSetupRequest {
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

    let owner = match state.core.bootstrap_organization(
        req.organization_name,
        req.email,
        req.display_name,
        password_hash,
    ) {
        Ok(u) => u,
        Err(err) => return map_workdeck_error(err),
    };

    if let Err(err) = state.persist_snapshot() {
        return map_workdeck_error(err);
    }

    let (token, _) = match state.sessions.issue(&owner.id, SESSION_TTL_SECS) {
        Ok(pair) => pair,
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

    let (token, _) = match state.sessions.issue(&user.id, SESSION_TTL_SECS) {
        Ok(pair) => pair,
        Err(err) => return map_storage_error(err),
    };

    attach_session_cookie_response(
        StatusCode::OK,
        json!({ "user": user.to_public_view() }),
        &token,
        &headers,
    )
}

#[derive(Debug, Deserialize)]
struct AuthRegisterRequest {
    invite_code: String,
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

    let code_trimmed = req.invite_code.trim();
    if code_trimmed.is_empty() {
        return api_error(
            StatusCode::BAD_REQUEST,
            "invalid_input",
            "invite_code must not be empty",
        );
    }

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

    let (token, _) = match state.sessions.issue(&user.id, SESSION_TTL_SECS) {
        Ok(pair) => pair,
        Err(err) => return map_storage_error(err),
    };

    attach_session_cookie_response(
        StatusCode::CREATED,
        json!({ "user": user.to_public_view() }),
        &token,
        &headers,
    )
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

    let (token, _) = match state.sessions.issue(&user.id, SESSION_TTL_SECS) {
        Ok(pair) => pair,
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

    if let Some(ref store) = state.snapshot_store {
        if let Err(err) = state.persist_snapshot() {
            return map_workdeck_error(err);
        }
        match store.export_verified_bundle() {
            Ok(bundle) => return Json(bundle).into_response(),
            Err(err) => return map_storage_error(err),
        }
    }

    let snap = match state.core.export_snapshot() {
        Ok(s) => s,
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
    Json(bundle).into_response()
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
    let channel = query_param(&uri, "channel");
    let top_level_only = query_param(&uri, "top_level_only")
        .is_some_and(|v| matches!(v.to_ascii_lowercase().as_str(), "true" | "1"));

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

    match state.core.list_messages(channel.as_deref()) {
        Ok(messages) => {
            let filtered: Vec<_> = messages
                .into_iter()
                .filter(|m| !restricted.contains(&normalize_channel_slug(&m.channel)))
                .filter(|m| !top_level_only || m.thread_root_id.is_none())
                .collect();
            Json(json!({ "messages": filtered })).into_response()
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

    let safe_ct = normalize_content_type(&meta.content_type);
    let disposition = content_disposition_for(&meta.filename, &safe_ct);

    let mut resp = (StatusCode::OK, bytes).into_response();
    let resp_headers = resp.headers_mut();
    if let Ok(val) = HeaderValue::from_str(&safe_ct) {
        resp_headers.insert(header::CONTENT_TYPE, val);
    }
    if let Ok(val) = HeaderValue::from_str(&disposition) {
        resp_headers.insert(header::CONTENT_DISPOSITION, val);
    }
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
            if let Err(err) = state.persist_snapshot() {
                return map_workdeck_error(err);
            }
            state.realtime.broadcast_event(&json!({
                "type": "calendar_updated",
                "action": "created",
                "event_id": event.id,
                "event": event,
            }));
            (StatusCode::CREATED, Json(json!({ "event": event }))).into_response()
        }
        Err(err) => map_workdeck_error(err),
    }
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
    match state.core.copilot_prompt(&ctx, &req.prompt).await {
        Ok(reply) => {
            if matches!(
                reply.status.as_str(),
                "completed" | "consent_required" | "sop_started"
            ) {
                let _ = state.persist_snapshot();
                broadcast_copilot_side_effects(&state.realtime, &reply);
            }
            Json(reply).into_response()
        }
        Err(err) => map_workdeck_error(err),
    }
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

    let ctx = auth.execution_context_narrowed(body.agent_id, body.scopes);
    match state
        .core
        .resolve_consent(&ctx, request_id, body.approved)
        .await
    {
        Ok(Some(response)) => {
            let _ = state.persist_snapshot();
            state.realtime.broadcast_event(&json!({
                "type": "consent_updated",
                "action": "resolved",
                "status": "approved",
                "request_id": request_id,
            }));
            Json(json!({
                "status": "approved",
                "request_id": request_id,
                "response": response,
            }))
            .into_response()
        }
        Ok(None) => {
            let _ = state.persist_snapshot();
            state.realtime.broadcast_event(&json!({
                "type": "consent_updated",
                "action": "resolved",
                "status": "rejected",
                "request_id": request_id,
            }));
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
// WebSocket Upgrade Endpoints
// ---------------------------------------------------------------------------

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
    ws.on_upgrade(move |socket| handle_agent_socket(socket, panel_id, core, hub))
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
    ws.on_upgrade(move |socket| handle_console_socket(socket, panel_id, core, hub))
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
    ws.on_upgrade(move |socket| handle_workspace_socket(socket, auth, realtime))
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
    ws.on_upgrade(move |socket| handle_meeting_socket(socket, meeting_id, auth, meetings))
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
}

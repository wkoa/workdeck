//! HTTP REST API, CSP nonce HTML delivery, security-header middleware, and WebSocket router
//! for `workdeck-server`.

use std::collections::BTreeSet;
use std::net::SocketAddr;
use std::path::PathBuf;
use std::sync::Arc;

use axum::body::Body;
use axum::extract::{Path, State, WebSocketUpgrade};
use axum::http::{header, HeaderMap, HeaderName, HeaderValue, Request, StatusCode, Uri};
use axum::middleware::{self, Next};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use base64::engine::general_purpose::STANDARD as BASE64;
use base64::Engine as _;
use chrono::Utc;
use cordon_core::{CordonError, ExecutionContext};
use cordon_tauri_bridge::BridgeError;
use rand::RngCore;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use tokio::net::TcpListener;
use uuid::Uuid;
use weir_manifest::{SemVer, SignedReleaseManifest};
use workdeck_core::{
    parse_panel_semver, PanelInvokeOutcome, WorkdeckConfig, WorkdeckError, WorkdeckState,
    DEFAULT_OPS_CHANNEL, DEFAULT_PRINCIPAL_ID, DEMO_ANDROID_ARCH, DEMO_ANDROID_CHANNEL,
    DEMO_ANDROID_PACKAGE,
};
use workgraph_schema::{Document, DocumentPatch, SchemaError};

use crate::ws::{handle_agent_socket, handle_console_socket, validate_console_origin, PanelWsHub};

const FALLBACK_INDEX_HTML: &str = r#"<!doctype html>
<html lang="en">
<head>
  <meta charset="utf-8">
  <meta name="viewport" content="width=device-width, initial-scale=1">
  <meta name="color-scheme" content="light dark">
  <title>Workdeck Control Plane</title>
</head>
<body>
  <main>
    <h1>Workdeck Server Running</h1>
    <p>Web console assets directory was not found. Start with <code>--web-dir web</code> or query <code>/api/health</code>.</p>
  </main>
  <script nonce="{{CSP_NONCE}}"></script>
</body>
</html>
"#;

/// Configuration for running `workdeck-server`.
#[derive(Debug, Clone)]
pub struct ServerConfig {
    /// Socket address to bind (e.g., `127.0.0.1:8787` or `127.0.0.1:0` in tests).
    pub bind_addr: SocketAddr,
    /// Directory containing `index.html`, `styles.css`, and `app.js`.
    pub web_dir: PathBuf,
    /// Enable clean-room RFC 5737/2606 demo workspace seed and simulated `panel-room-301`.
    pub demo: bool,
    /// Optional durable storage directory for Waybook SOP checkpoints and traces.
    pub data_dir: Option<PathBuf>,
    /// Additional explicitly trusted browser WebSocket `Origin` values for `/ws/console/{panel_id}`.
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
    /// Core Workdeck domain engine (Cordon + Waybook + Weir + Workgraph + Panel fleet).
    pub core: Arc<WorkdeckState>,
    /// Live WebSocket hub bridging Android panel agents and browser operator consoles.
    pub hub: Arc<PanelWsHub>,
    /// Static web asset directory.
    pub web_dir: PathBuf,
    /// Explicitly configured allowed `Origin` header values for `/ws/console/{panel_id}`.
    pub allowed_origins: Vec<String>,
    /// Bound port used for strict loopback CSWSH `Origin` validation (when known).
    pub bound_port: Option<u16>,
}

impl ServerState {
    /// Initializes [`ServerState`] from [`ServerConfig`] and optional bound port.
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
        Ok(Self {
            core,
            hub,
            web_dir: config.web_dir.clone(),
            allowed_origins: config.allowed_origins.clone(),
            bound_port: bound_port.or_else(|| {
                let p = config.bind_addr.port();
                (p != 0).then_some(p)
            }),
        })
    }
}

/// Builds the complete hardened Axum [`Router`] with security-header middleware, REST APIs,
/// CSP-nonce HTML serving, and `/ws/agent/{panel_id}` + `/ws/console/{panel_id}` endpoints.
pub fn build_router(state: ServerState) -> Router {
    Router::new()
        .route("/", get(serve_index))
        .route("/index.html", get(serve_index))
        .route("/styles.css", get(serve_styles))
        .route("/app.js", get(serve_app_js))
        .route("/api/health", get(api_health))
        .route("/api/workspace/summary", get(api_workspace_summary))
        .route(
            "/api/messages",
            get(api_list_messages).post(api_post_message),
        )
        .route("/api/docs", get(api_list_docs))
        .route("/api/docs/import-markdown", post(api_import_markdown))
        .route("/api/docs/{id}", get(api_get_doc))
        .route("/api/docs/{id}/patch", post(api_patch_doc))
        .route("/api/graph/backlinks", get(api_backlinks))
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
        .route("/ws/agent/{panel_id}", get(ws_agent_upgrade))
        .route("/ws/console/{panel_id}", get(ws_console_upgrade))
        .layer(middleware::from_fn(security_headers_middleware))
        .with_state(state)
}

/// Binds a TCP listener for `config.bind_addr`, builds the hardened router, and returns the
/// bound [`SocketAddr`] alongside a future that serves requests until shutdown.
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
        HeaderValue::from_static("camera=(), geolocation=(), microphone=()"),
    );
    resp
}

fn generate_csp_nonce() -> String {
    let mut raw = [0u8; 16];
    rand::rngs::OsRng.fill_bytes(&mut raw);
    BASE64.encode(raw)
}

async fn serve_index(State(state): State<ServerState>) -> Response {
    let nonce = generate_csp_nonce();
    let template = tokio::fs::read_to_string(state.web_dir.join("index.html"))
        .await
        .unwrap_or_else(|_| FALLBACK_INDEX_HTML.to_string());
    let rendered = template.replace("{{CSP_NONCE}}", &nonce);

    let csp = format!(
        "default-src 'self'; script-src 'nonce-{nonce}' 'strict-dynamic'; style-src 'self'; img-src 'self' data: blob:; connect-src 'self' ws: wss:; object-src 'none'; base-uri 'none'; frame-ancestors 'none'"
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

async fn serve_styles(State(state): State<ServerState>) -> Response {
    serve_static_file(&state.web_dir.join("styles.css"), "text/css; charset=utf-8").await
}

async fn serve_app_js(State(state): State<ServerState>) -> Response {
    serve_static_file(
        &state.web_dir.join("app.js"),
        "application/javascript; charset=utf-8",
    )
    .await
}

async fn serve_static_file(path: &std::path::Path, content_type: &'static str) -> Response {
    match tokio::fs::read(path).await {
        Ok(bytes) => {
            let mut resp = (StatusCode::OK, bytes).into_response();
            resp.headers_mut()
                .insert(header::CONTENT_TYPE, HeaderValue::from_static(content_type));
            resp
        }
        Err(_) => (
            StatusCode::NOT_FOUND,
            Json(json!({ "error": "static asset not found" })),
        )
            .into_response(),
    }
}

// ---------------------------------------------------------------------------
// REST API DTOs & Handlers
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

fn map_workdeck_error(err: WorkdeckError) -> Response {
    match err {
        WorkdeckError::NotFound(msg) => api_error(StatusCode::NOT_FOUND, "not_found", msg),
        WorkdeckError::InvalidInput(msg) => {
            api_error(StatusCode::BAD_REQUEST, "invalid_input", msg)
        }
        WorkdeckError::Conflict(msg) => api_error(StatusCode::CONFLICT, "conflict", msg),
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

async fn api_health(State(state): State<ServerState>) -> impl IntoResponse {
    Json(json!({
        "status": "ok",
        "service": "workdeck-server",
        "version": env!("CARGO_PKG_VERSION"),
        "demo": state.core.is_demo(),
        "timestamp": Utc::now(),
    }))
}

async fn api_workspace_summary(State(state): State<ServerState>) -> Response {
    match state.core.summary() {
        Ok(summary) => Json(summary).into_response(),
        Err(err) => map_workdeck_error(err),
    }
}

async fn api_list_messages(State(state): State<ServerState>, uri: Uri) -> Response {
    let channel = query_param(&uri, "channel");
    match state.core.list_messages(channel.as_deref()) {
        Ok(messages) => Json(json!({ "messages": messages })).into_response(),
        Err(err) => map_workdeck_error(err),
    }
}

#[derive(Debug, Deserialize)]
struct PostMessageRequest {
    #[serde(default)]
    channel: Option<String>,
    #[serde(default)]
    author: Option<String>,
    body: String,
}

async fn api_post_message(
    State(state): State<ServerState>,
    Json(req): Json<PostMessageRequest>,
) -> Response {
    let channel = req
        .channel
        .filter(|s| !s.trim().is_empty())
        .unwrap_or_else(|| DEFAULT_OPS_CHANNEL.to_string());
    let author = req
        .author
        .filter(|s| !s.trim().is_empty())
        .unwrap_or_else(|| DEFAULT_PRINCIPAL_ID.to_string());

    match state.core.post_message(channel, author, req.body, None) {
        Ok(message) => (StatusCode::CREATED, Json(json!({ "message": message }))).into_response(),
        Err(err) => map_workdeck_error(err),
    }
}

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

async fn api_list_docs(State(state): State<ServerState>) -> Response {
    match state.core.list_documents() {
        Ok(docs) => {
            let views: Vec<DocumentView> = docs.into_iter().map(DocumentView::from).collect();
            Json(json!({ "documents": views })).into_response()
        }
        Err(err) => map_workdeck_error(err),
    }
}

async fn api_get_doc(State(state): State<ServerState>, Path(id): Path<String>) -> Response {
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
}

async fn api_import_markdown(
    State(state): State<ServerState>,
    Json(req): Json<ImportMarkdownRequest>,
) -> Response {
    match state.core.import_markdown(&req.id, &req.markdown) {
        Ok(doc) => (StatusCode::CREATED, Json(DocumentView::from(doc))).into_response(),
        Err(err) => map_workdeck_error(err),
    }
}

async fn api_patch_doc(
    State(state): State<ServerState>,
    Path(id): Path<String>,
    Json(patch): Json<DocumentPatch>,
) -> Response {
    match state.core.patch_document(&id, &patch) {
        Ok(doc) => Json(DocumentView::from(doc)).into_response(),
        Err(err) => map_workdeck_error(err),
    }
}

async fn api_backlinks(State(state): State<ServerState>, uri: Uri) -> Response {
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

async fn api_list_panels(State(state): State<ServerState>) -> Response {
    match state.core.list_panels() {
        Ok(panels) => Json(json!({ "panels": panels })).into_response(),
        Err(err) => map_workdeck_error(err),
    }
}

async fn api_list_actions(State(state): State<ServerState>) -> impl IntoResponse {
    Json(json!({ "actions": state.core.list_actions() }))
}

#[derive(Debug, Deserialize)]
struct InvokePanelActionRequest {
    action: String,
    #[serde(default)]
    params: Option<Value>,
    #[serde(default)]
    principal_id: Option<String>,
    #[serde(default)]
    agent_id: Option<String>,
    #[serde(default)]
    scopes: Option<Vec<String>>,
}

async fn api_invoke_panel_action(
    State(state): State<ServerState>,
    Path(panel_id): Path<String>,
    Json(req): Json<InvokePanelActionRequest>,
) -> Response {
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

    let ctx = build_request_context(
        &state.core,
        req.principal_id.as_deref(),
        req.agent_id.as_deref(),
        req.scopes,
    );

    match state.core.invoke_action(&ctx, req.action, params).await {
        Ok(outcome @ PanelInvokeOutcome::Completed { .. }) => {
            (StatusCode::OK, Json(outcome)).into_response()
        }
        Ok(outcome @ PanelInvokeOutcome::ConsentRequired { .. }) => {
            (StatusCode::ACCEPTED, Json(outcome)).into_response()
        }
        Err(err) => map_workdeck_error(err),
    }
}

async fn api_list_consents(State(state): State<ServerState>) -> Response {
    match state.core.pending_consents() {
        Ok(pending) => Json(json!({ "pending": pending })).into_response(),
        Err(err) => map_workdeck_error(err),
    }
}

#[derive(Debug, Deserialize)]
struct ResolveConsentBody {
    approved: bool,
    #[serde(default)]
    principal_id: Option<String>,
    #[serde(default)]
    agent_id: Option<String>,
    #[serde(default)]
    scopes: Option<Vec<String>>,
}

async fn api_resolve_consent(
    State(state): State<ServerState>,
    Path(request_id): Path<Uuid>,
    Json(body): Json<ResolveConsentBody>,
) -> Response {
    let ctx = build_request_context(
        &state.core,
        body.principal_id.as_deref(),
        body.agent_id.as_deref(),
        body.scopes,
    );
    match state
        .core
        .resolve_consent(&ctx, request_id, body.approved)
        .await
    {
        Ok(Some(response)) => Json(json!({
            "status": "approved",
            "request_id": request_id,
            "response": response,
        }))
        .into_response(),
        Ok(None) => Json(json!({
            "status": "rejected",
            "request_id": request_id,
            "response": null,
        }))
        .into_response(),
        Err(err) => map_workdeck_error(err),
    }
}

async fn api_list_audit(State(state): State<ServerState>) -> Response {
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

async fn api_verify_audit(State(state): State<ServerState>) -> Response {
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

async fn api_list_sops(State(state): State<ServerState>) -> impl IntoResponse {
    Json(json!({ "sops": state.core.list_sops() }))
}

#[derive(Debug, Deserialize)]
struct RunSopBody {
    sop_id: String,
    #[serde(default)]
    params: Option<Value>,
    #[serde(default)]
    principal_id: Option<String>,
    #[serde(default)]
    agent_id: Option<String>,
    #[serde(default)]
    scopes: Option<Vec<String>>,
}

async fn api_run_sop(
    State(state): State<ServerState>,
    Path(panel_id): Path<String>,
    Json(body): Json<RunSopBody>,
) -> Response {
    let ctx = build_request_context(
        &state.core,
        body.principal_id.as_deref(),
        body.agent_id.as_deref(),
        body.scopes,
    );
    match state
        .core
        .run_sop(&body.sop_id, &panel_id, body.params, ctx)
        .await
    {
        Ok(outcome) => Json(outcome).into_response(),
        Err(err) => map_workdeck_error(err),
    }
}

async fn api_list_pending_sops(State(state): State<ServerState>) -> Response {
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
    approver: Option<String>,
    #[serde(default)]
    agent_id: Option<String>,
    #[serde(default)]
    scopes: Option<Vec<String>>,
}

async fn api_resume_sop(
    State(state): State<ServerState>,
    Path(run_id): Path<Uuid>,
    Json(body): Json<ResumeSopBody>,
) -> Response {
    let ctx = build_request_context(
        &state.core,
        body.approver.as_deref(),
        body.agent_id.as_deref(),
        body.scopes,
    );
    match state
        .core
        .resume_sop(run_id, body.approved, body.note, body.override_applied, ctx)
        .await
    {
        Ok(outcome) => Json(outcome).into_response(),
        Err(err) => map_workdeck_error(err),
    }
}

async fn api_ota_demo_manifest(State(state): State<ServerState>) -> Response {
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
    Json(req): Json<VerifyOtaRequest>,
) -> Response {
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
    let core = Arc::clone(&state.core);
    let hub = Arc::clone(&state.hub);
    ws.on_upgrade(move |socket| handle_console_socket(socket, panel_id, core, hub))
}

// ---------------------------------------------------------------------------
// Helpers
// ---------------------------------------------------------------------------

fn build_request_context(
    core: &WorkdeckState,
    principal_id: Option<&str>,
    agent_id: Option<&str>,
    scopes: Option<Vec<String>>,
) -> ExecutionContext {
    let default = core.default_operator_context();
    let effective_principal = principal_id
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or(default.principal.id.as_str());
    let effective_scopes: BTreeSet<String> = match scopes {
        Some(list) => list.into_iter().collect(),
        None => default.principal.scopes,
    };
    core.delegated_context(effective_principal, agent_id, effective_scopes)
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

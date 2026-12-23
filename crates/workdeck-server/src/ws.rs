//! Real-time WebSocket endpoints and CSWSH-hardened hub for `/ws/agent/{panel_id}` and
//! `/ws/console/{panel_id}`.

use std::collections::{BTreeMap, HashMap};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use async_trait::async_trait;
use axum::extract::ws::{Message, WebSocket};
use axum::http::{header, HeaderMap};
use chrono::Utc;
use futures_util::{SinkExt, StreamExt};
use serde::{Deserialize, Serialize};
use serde_json::json;
use telepane_proto::decode_video_frame;
use tokio::sync::{broadcast, mpsc, oneshot};
use uuid::Uuid;
use workdeck_core::{
    current_epoch_ms, AgentToServer, CastReceiverMode, ConsentOutcome, LiveActionOutcome,
    LivePanelDispatcher, PanelRecord, ServerToAgent, SessionMode, TelepaneEvent, TouchAction,
    WireSystemAction, WorkdeckState,
};
use workgraph_schema::{EntityKind, EntityRef};

const CONSOLE_BROADCAST_CAPACITY: usize = 64;
const AGENT_TX_CAPACITY: usize = 64;
const LIVE_ACTION_TIMEOUT_SECS: u64 = 10;

/// Message fanned out to browser console WebSocket clients subscribed to a panel.
#[derive(Debug, Clone)]
pub enum ConsoleOutbound {
    /// UTF-8 JSON status/event payload.
    Text(String),
    /// Validated canonical 40-byte `TPVF` binary video frame bytes.
    Binary(Vec<u8>),
}

#[derive(Debug)]
enum AgentOutbound {
    Text(String),
    Binary(Vec<u8>),
}

type PendingActionsMap = Arc<Mutex<HashMap<String, oneshot::Sender<LiveActionOutcome>>>>;

#[derive(Debug)]
struct ConnectedAgent {
    tx: mpsc::Sender<AgentOutbound>,
    pending_actions: PendingActionsMap,
}

/// Shared WebSocket relay hub connecting live Android panel agents (`/ws/agent/{panel_id}`)
/// and operator browser consoles (`/ws/console/{panel_id}`).
#[derive(Debug, Default)]
pub struct PanelWsHub {
    agents: Mutex<HashMap<String, ConnectedAgent>>,
    console_channels: Mutex<HashMap<String, broadcast::Sender<ConsoleOutbound>>>,
}

impl PanelWsHub {
    /// Creates an empty [`PanelWsHub`].
    pub fn new() -> Self {
        Self::default()
    }

    /// Returns `true` if a live Android agent WebSocket is connected for `panel_id`.
    pub fn has_live_agent(&self, panel_id: &str) -> bool {
        self.agents
            .lock()
            .ok()
            .is_some_and(|map| map.contains_key(panel_id))
    }

    /// Subscribes a browser console client to events and binary frames for `panel_id`.
    pub fn subscribe_console(&self, panel_id: &str) -> broadcast::Receiver<ConsoleOutbound> {
        let Ok(mut map) = self.console_channels.lock() else {
            let (_tx, rx) = broadcast::channel(1);
            return rx;
        };
        let tx = map
            .entry(panel_id.to_string())
            .or_insert_with(|| broadcast::channel(CONSOLE_BROADCAST_CAPACITY).0);
        tx.subscribe()
    }

    /// Broadcasts a text JSON message to all console clients watching `panel_id`.
    pub fn broadcast_console_json(&self, panel_id: &str, payload: &serde_json::Value) {
        if let Ok(text) = serde_json::to_string(payload) {
            self.broadcast_console(panel_id, ConsoleOutbound::Text(text));
        }
    }

    /// Broadcasts a raw validated `ConsoleOutbound` frame to all console clients watching `panel_id`.
    pub fn broadcast_console(&self, panel_id: &str, outbound: ConsoleOutbound) {
        if let Ok(map) = self.console_channels.lock() {
            if let Some(tx) = map.get(panel_id) {
                let _ = tx.send(outbound);
            }
        }
    }

    /// Sends a serialized [`ServerToAgent`] envelope to a live connected Android agent.
    pub fn send_to_agent(&self, panel_id: &str, envelope: &ServerToAgent) -> Result<bool, String> {
        let text = serde_json::to_string(envelope).map_err(|e| e.to_string())?;
        let tx = self
            .agents
            .lock()
            .map_err(|_| "agent map lock poisoned".to_string())?
            .get(panel_id)
            .map(|a| a.tx.clone());
        let Some(tx) = tx else {
            return Ok(false);
        };
        tx.try_send(AgentOutbound::Text(text))
            .map_err(|err| format!("failed to queue message to panel '{panel_id}': {err}"))?;
        Ok(true)
    }

    /// Sends a validated canonical 40-byte `TPVF` binary frame to a live connected Android agent.
    pub fn send_binary_to_agent(&self, panel_id: &str, packet: Vec<u8>) -> Result<bool, String> {
        let tx = self
            .agents
            .lock()
            .map_err(|_| "agent map lock poisoned".to_string())?
            .get(panel_id)
            .map(|a| a.tx.clone());
        let Some(tx) = tx else {
            return Ok(false);
        };
        tx.try_send(AgentOutbound::Binary(packet))
            .map_err(|err| format!("failed to queue video frame to panel '{panel_id}': {err}"))?;
        Ok(true)
    }

    fn register_agent(&self, panel_id: &str) -> (mpsc::Receiver<AgentOutbound>, PendingActionsMap) {
        let (tx, rx) = mpsc::channel(AGENT_TX_CAPACITY);
        let pending_actions = Arc::new(Mutex::new(HashMap::new()));
        if let Ok(mut map) = self.agents.lock() {
            map.insert(
                panel_id.to_string(),
                ConnectedAgent {
                    tx,
                    pending_actions: Arc::clone(&pending_actions),
                },
            );
        }
        (rx, pending_actions)
    }

    fn unregister_agent(&self, panel_id: &str) {
        if let Ok(mut map) = self.agents.lock() {
            map.remove(panel_id);
        }
    }
}

#[async_trait]
impl LivePanelDispatcher for PanelWsHub {
    async fn dispatch_action(
        &self,
        panel_id: &str,
        command: &str,
        actor: &str,
        args: BTreeMap<String, String>,
    ) -> Result<Option<LiveActionOutcome>, String> {
        let (tx, pending_map) = {
            let guard = self
                .agents
                .lock()
                .map_err(|_| "agent map lock poisoned".to_string())?;
            let Some(agent) = guard.get(panel_id) else {
                return Ok(None);
            };
            (agent.tx.clone(), Arc::clone(&agent.pending_actions))
        };

        let action_id = format!("act-{}", Uuid::new_v4());
        let (resp_tx, resp_rx) = oneshot::channel();
        {
            let mut map = pending_map
                .lock()
                .map_err(|_| "pending actions lock poisoned".to_string())?;
            map.insert(action_id.clone(), resp_tx);
        }

        let envelope = ServerToAgent::ActionRequest {
            action_id: action_id.clone(),
            command: command.to_string(),
            actor: actor.to_string(),
            args,
            requested_at_ms: i64::try_from(current_epoch_ms()).unwrap_or(0),
        };
        let payload = serde_json::to_string(&envelope).map_err(|e| e.to_string())?;
        if let Err(err) = tx.send(AgentOutbound::Text(payload)).await {
            if let Ok(mut map) = pending_map.lock() {
                map.remove(&action_id);
            }
            return Err(format!(
                "failed to send action to panel '{panel_id}': {err}"
            ));
        }

        match tokio::time::timeout(Duration::from_secs(LIVE_ACTION_TIMEOUT_SECS), resp_rx).await {
            Ok(Ok(outcome)) => Ok(Some(outcome)),
            Ok(Err(_)) => Err(format!(
                "panel '{panel_id}' disconnected before returning action_result for '{command}'"
            )),
            Err(_) => {
                if let Ok(mut map) = pending_map.lock() {
                    map.remove(&action_id);
                }
                Err(format!(
                    "timed out waiting for panel '{panel_id}' action_result for '{command}'"
                ))
            }
        }
    }
}

/// Validates the HTTP `Origin` header on browser WebSocket handshakes (`/ws/console/{panel_id}`)
/// to defend against Cross-Site WebSocket Hijacking (CSWSH).
///
/// Allows ONLY:
/// - Explicit configured `--allowed-origin` values, OR
/// - Loopback origins `http(s)://127.0.0.1:<port>` and `http(s)://localhost:<port>` matching
///   the server's bound port (or loopback `Host` port when bound dynamically).
///
/// Missing, malformed, or cross-origin `Origin` headers are unconditionally rejected.
pub fn validate_console_origin(
    headers: &HeaderMap,
    configured_port: Option<u16>,
    extra_allowed: &[String],
) -> bool {
    let Some(raw_origin) = headers
        .get(header::ORIGIN)
        .and_then(|v| v.to_str().ok())
        .map(|s| s.trim().trim_end_matches('/'))
        .filter(|s| !s.is_empty())
    else {
        return false;
    };

    if extra_allowed
        .iter()
        .any(|allowed| allowed.trim().trim_end_matches('/') == raw_origin)
    {
        return true;
    }

    let port = configured_port
        .filter(|&p| p != 0)
        .or_else(|| parse_loopback_host_port(headers));

    let Some(port) = port else {
        return false;
    };

    let mut permitted = vec![
        format!("http://127.0.0.1:{port}"),
        format!("http://localhost:{port}"),
        format!("https://127.0.0.1:{port}"),
        format!("https://localhost:{port}"),
    ];
    if port == 80 {
        permitted.push("http://127.0.0.1".into());
        permitted.push("http://localhost".into());
    }
    if port == 443 {
        permitted.push("https://127.0.0.1".into());
        permitted.push("https://localhost".into());
    }
    permitted.iter().any(|p| p == raw_origin)
}

fn parse_loopback_host_port(headers: &HeaderMap) -> Option<u16> {
    let host = headers.get(header::HOST)?.to_str().ok()?.trim();
    if let Some(rest) = host
        .strip_prefix("127.0.0.1:")
        .or_else(|| host.strip_prefix("localhost:"))
    {
        return rest.parse::<u16>().ok().filter(|&p| p != 0);
    }
    if host == "127.0.0.1" || host == "localhost" {
        return Some(80);
    }
    None
}

/// JSON commands sent by the browser console over `/ws/console/{panel_id}`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum ConsoleCommand {
    /// Request explicit remote control consent on the conference panel.
    RequestConsent {
        /// Optional client-proposed session ID.
        #[serde(default)]
        session_id: Option<String>,
        /// Optional requester display name.
        #[serde(default)]
        requester_name: Option<String>,
        /// Optional requester principal ID.
        #[serde(default)]
        requester_id: Option<String>,
        /// Optional reason shown on the panel consent prompt.
        #[serde(default)]
        reason: Option<String>,
        /// Requested session mode.
        #[serde(default)]
        mode: SessionMode,
    },
    /// Approve pending consent on the in-process `--demo` simulated conference panel.
    ApproveDemoConsent {
        /// Optional session identifier.
        #[serde(default)]
        session_id: Option<String>,
    },
    /// Revoke an active remote assistance session and cancel all active touches.
    RevokeSession {
        /// Optional session identifier.
        #[serde(default)]
        session_id: Option<String>,
        /// Human-readable close reason.
        #[serde(default)]
        reason: Option<String>,
    },
    /// Dispatch a normalized `[0.0, 1.0]` multi-touch event.
    TouchEvent {
        /// Optional session identifier.
        #[serde(default)]
        session_id: Option<String>,
        /// Touch lifecycle phase (`down`, `move`, `up`, `cancel`).
        action: TouchAction,
        /// Multi-touch pointer ID.
        #[serde(default)]
        pointer_id: i32,
        /// Normalized X coordinate.
        x_norm: f32,
        /// Normalized Y coordinate.
        y_norm: f32,
        /// Normalized pressure in `[0.0, 1.0]`.
        #[serde(default = "default_pressure")]
        pressure: f32,
        /// Optional sender timestamp in milliseconds.
        #[serde(default)]
        timestamp_ms: i64,
    },
    /// Trigger a conference panel hardware/navigation system action.
    SystemAction {
        /// Optional session identifier.
        #[serde(default)]
        session_id: Option<String>,
        /// System action kind.
        action: WireSystemAction,
    },
    /// Inject UTF-8 text on the conference panel.
    TextSequence {
        /// Optional session identifier.
        #[serde(default)]
        session_id: Option<String>,
        /// Text string to inject.
        text: String,
    },
    /// Start wireless cast receive mode or begin casting with a 6-digit code.
    StartCast {
        /// Optional cast session identifier.
        #[serde(default)]
        session_id: Option<String>,
        /// Optional 6-digit cast code (required when connecting to a live panel receiver).
        #[serde(default)]
        cast_code: Option<String>,
        /// Presenter display name.
        #[serde(default)]
        presenter_name: Option<String>,
        /// Codec label (`"jpeg"`, `"h264"`, `"vp8"`).
        #[serde(default)]
        codec: Option<String>,
    },
    /// Stop wireless casting on the panel.
    StopCast {
        /// Optional cast session identifier.
        #[serde(default)]
        session_id: Option<String>,
        /// Optional stop reason.
        #[serde(default)]
        reason: Option<String>,
    },
    /// Keepalive liveness probe.
    KeepAlive {
        /// Optional session identifier.
        #[serde(default)]
        session_id: Option<String>,
        /// Sender timestamp in milliseconds.
        #[serde(default)]
        timestamp_ms: u64,
    },
}

fn default_pressure() -> f32 {
    1.0
}

/// Handles a live Android Panel Agent WebSocket lifecycle on `/ws/agent/{panel_id}`.
pub async fn handle_agent_socket(
    socket: WebSocket,
    panel_id: String,
    core: Arc<WorkdeckState>,
    hub: Arc<PanelWsHub>,
) {
    let (mut ws_tx, mut ws_rx) = socket.split();
    let (mut agent_rx, pending_actions) = hub.register_agent(&panel_id);

    let writer = tokio::spawn(async move {
        while let Some(msg) = agent_rx.recv().await {
            let ws_msg = match msg {
                AgentOutbound::Text(text) => Message::Text(text.into()),
                AgentOutbound::Binary(bytes) => Message::Binary(bytes.into()),
            };
            if ws_tx.send(ws_msg).await.is_err() {
                break;
            }
        }
    });

    while let Some(Ok(msg)) = ws_rx.next().await {
        match msg {
            Message::Text(text) => {
                let parsed: Result<AgentToServer, _> = serde_json::from_str(text.as_str());
                match parsed {
                    Ok(envelope) => {
                        handle_agent_envelope(&panel_id, envelope, &core, &hub, &pending_actions);
                    }
                    Err(err) => {
                        hub.broadcast_console_json(
                            &panel_id,
                            &json!({
                                "type": "agent_warning",
                                "panel_id": panel_id,
                                "message": format!("ignored malformed agent envelope: {err}"),
                            }),
                        );
                    }
                }
            }
            Message::Binary(bytes) => {
                let raw = bytes.to_vec();
                match decode_video_frame(&raw) {
                    Ok(_frame) => {
                        hub.broadcast_console(&panel_id, ConsoleOutbound::Binary(raw));
                    }
                    Err(err) => {
                        hub.broadcast_console_json(
                            &panel_id,
                            &json!({
                                "type": "agent_warning",
                                "panel_id": panel_id,
                                "message": format!("dropped invalid TPVF binary frame: {err}"),
                            }),
                        );
                    }
                }
            }
            Message::Close(_) => break,
            Message::Ping(_) | Message::Pong(_) => {}
        }
    }

    hub.unregister_agent(&panel_id);
    writer.abort();

    if let Ok(Some(mut rec)) = core.panel_runtime().get_panel(&panel_id) {
        if !rec.simulated {
            rec.online = false;
            rec.consent_active = false;
            rec.last_seen = Utc::now();
            let _ = core.panel_runtime().upsert_panel(rec.clone());
            hub.broadcast_console_json(
                &panel_id,
                &json!({
                    "type": "panel_state",
                    "panel_id": rec.panel_id,
                    "online": rec.online,
                    "consent_active": rec.consent_active,
                    "cast_mode": rec.cast_mode,
                    "cast_code": rec.cast_code,
                    "telemetry": rec.telemetry,
                    "panel": rec,
                    "detail": "Android panel agent disconnected",
                }),
            );
        }
    }
}

fn handle_agent_envelope(
    path_panel_id: &str,
    envelope: AgentToServer,
    core: &WorkdeckState,
    hub: &PanelWsHub,
    pending_actions: &PendingActionsMap,
) {
    match envelope {
        AgentToServer::AgentHello {
            panel_id,
            endpoint_uri,
            room_name,
            model,
            manufacturer,
            android_api_level,
            app_version,
            version_code,
            capabilities,
            telemetry,
            ..
        } => {
            if panel_id != path_panel_id {
                let _ = hub.send_to_agent(
                    path_panel_id,
                    &ServerToAgent::HelloAck {
                        accepted: false,
                        panel_id: panel_id.clone(),
                        server_time_ms: i64::try_from(current_epoch_ms()).unwrap_or(0),
                        heartbeat_interval_ms: 15_000,
                        trusted_ota_public_key_hex: None,
                        pinned_apk_cert_sha256: None,
                        reason: Some(format!(
                            "panel_id mismatch: path '{path_panel_id}' != hello '{panel_id}'"
                        )),
                    },
                );
                return;
            }

            let endpoint_ref = EntityRef::parse_uri(&endpoint_uri)
                .or_else(|_| EntityRef::new(EntityKind::Endpoint, &panel_id));
            let Ok(endpoint_ref) = endpoint_ref else {
                let _ = hub.send_to_agent(
                    path_panel_id,
                    &ServerToAgent::HelloAck {
                        accepted: false,
                        panel_id,
                        server_time_ms: i64::try_from(current_epoch_ms()).unwrap_or(0),
                        heartbeat_interval_ms: 15_000,
                        trusted_ota_public_key_hex: None,
                        pinned_apk_cert_sha256: None,
                        reason: Some("invalid panel_id or endpoint_uri".into()),
                    },
                );
                return;
            };

            let cast_code = telemetry.active_cast_code.clone();
            let cast_mode = if cast_code.is_some() {
                CastReceiverMode::ReceiverReady
            } else {
                CastReceiverMode::Idle
            };

            let rec = PanelRecord {
                panel_id: panel_id.clone(),
                endpoint_ref,
                room_name,
                model,
                manufacturer,
                android_api_level,
                app_version,
                version_code,
                online: true,
                simulated: false,
                capabilities,
                telemetry,
                cast_mode,
                cast_code,
                consent_active: false,
                last_seen: Utc::now(),
            };
            let _ = core.panel_runtime().upsert_panel(rec.clone());

            let _ = hub.send_to_agent(
                path_panel_id,
                &ServerToAgent::HelloAck {
                    accepted: true,
                    panel_id: panel_id.clone(),
                    server_time_ms: i64::try_from(current_epoch_ms()).unwrap_or(0),
                    heartbeat_interval_ms: 15_000,
                    trusted_ota_public_key_hex: Some(core.ota().verifying_key_hex()),
                    pinned_apk_cert_sha256: Some(
                        core.ota().pinned_signing_cert_sha256().to_string(),
                    ),
                    reason: None,
                },
            );

            hub.broadcast_console_json(
                path_panel_id,
                &json!({
                    "type": "panel_state",
                    "panel_id": rec.panel_id,
                    "online": rec.online,
                    "consent_active": rec.consent_active,
                    "cast_mode": rec.cast_mode,
                    "cast_code": rec.cast_code,
                    "telemetry": rec.telemetry,
                    "panel": rec,
                    "detail": "Android panel agent registered",
                }),
            );
        }
        AgentToServer::Heartbeat {
            capabilities,
            telemetry,
            active_session_id,
            ..
        } => {
            if let Ok(Some(mut rec)) = core.panel_runtime().get_panel(path_panel_id) {
                rec.capabilities = capabilities;
                rec.telemetry = telemetry;
                rec.online = true;
                rec.consent_active = active_session_id.is_some();
                rec.last_seen = Utc::now();
                let _ = core.panel_runtime().upsert_panel(rec.clone());
                hub.broadcast_console_json(
                    path_panel_id,
                    &json!({
                        "type": "panel_state",
                        "panel_id": rec.panel_id,
                        "online": rec.online,
                        "consent_active": rec.consent_active,
                        "cast_mode": rec.cast_mode,
                        "cast_code": rec.cast_code,
                        "telemetry": rec.telemetry,
                        "panel": rec,
                    }),
                );
            }
        }
        AgentToServer::ActionResult {
            action_id,
            command,
            status,
            code,
            message,
            details,
            completed_at_ms,
        } => {
            let outcome = LiveActionOutcome {
                status,
                code: code.clone(),
                message: message.clone(),
                details: details.clone(),
            };
            if let Ok(mut map) = pending_actions.lock() {
                if let Some(tx) = map.remove(&action_id) {
                    let _ = tx.send(outcome);
                }
            }
            hub.broadcast_console_json(
                path_panel_id,
                &json!({
                    "type": "action_result",
                    "panel_id": path_panel_id,
                    "action_id": action_id,
                    "command": command,
                    "status": status,
                    "code": code,
                    "message": message,
                    "details": details,
                    "completed_at_ms": completed_at_ms,
                }),
            );
        }
        AgentToServer::ConsentDecision {
            session_id,
            request_id,
            decision,
            reason,
            decided_at_ms,
            expires_at_ms,
        } => {
            let consent_active = decision == ConsentOutcome::Approved;
            if let Ok(Some(mut rec)) = core.panel_runtime().get_panel(path_panel_id) {
                rec.consent_active = consent_active;
                rec.last_seen = Utc::now();
                let _ = core.panel_runtime().upsert_panel(rec);
            }
            hub.broadcast_console_json(
                path_panel_id,
                &json!({
                    "type": "session_update",
                    "panel_id": path_panel_id,
                    "session_id": session_id,
                    "request_id": request_id,
                    "decision": decision,
                    "state": if consent_active { "active" } else { "revoked" },
                    "consent_active": consent_active,
                    "reason": reason,
                    "detail": reason,
                    "decided_at_ms": decided_at_ms,
                    "expires_at_ms": expires_at_ms,
                }),
            );
        }
        AgentToServer::CastState {
            mode,
            cast_code,
            room_name,
            session_id,
            presenter_name,
        } => {
            if let Ok(Some(mut rec)) = core.panel_runtime().get_panel(path_panel_id) {
                rec.cast_mode = mode;
                rec.cast_code = cast_code.clone();
                rec.telemetry.active_cast_code = cast_code.clone();
                rec.last_seen = Utc::now();
                let _ = core.panel_runtime().upsert_panel(rec);
            }
            hub.broadcast_console_json(
                path_panel_id,
                &json!({
                    "type": "cast_update",
                    "panel_id": path_panel_id,
                    "mode": mode,
                    "cast_mode": mode,
                    "cast_code": cast_code,
                    "room_name": room_name,
                    "session_id": session_id,
                    "presenter_name": presenter_name,
                }),
            );
        }
        AgentToServer::SessionStatus {
            session_id,
            state,
            detail,
        } => {
            let consent_active = matches!(state.as_str(), "active" | "approved");
            if matches!(state.as_str(), "closed" | "revoked") {
                if let Ok(Some(mut rec)) = core.panel_runtime().get_panel(path_panel_id) {
                    rec.consent_active = false;
                    rec.last_seen = Utc::now();
                    let _ = core.panel_runtime().upsert_panel(rec);
                }
            }
            hub.broadcast_console_json(
                path_panel_id,
                &json!({
                    "type": "session_update",
                    "panel_id": path_panel_id,
                    "session_id": session_id,
                    "state": state,
                    "consent_active": consent_active,
                    "detail": detail,
                }),
            );
        }
        AgentToServer::Pong { .. } => {
            if let Ok(Some(mut rec)) = core.panel_runtime().get_panel(path_panel_id) {
                rec.last_seen = Utc::now();
                let _ = core.panel_runtime().upsert_panel(rec);
            }
        }
    }
}

/// Handles a browser operator console WebSocket lifecycle on `/ws/console/{panel_id}` after
/// CSWSH `Origin` validation has passed.
pub async fn handle_console_socket(
    socket: WebSocket,
    panel_id: String,
    core: Arc<WorkdeckState>,
    hub: Arc<PanelWsHub>,
) {
    let (mut ws_tx, mut ws_rx) = socket.split();
    let (direct_tx, mut direct_rx) = mpsc::channel::<ConsoleOutbound>(CONSOLE_BROADCAST_CAPACITY);
    let mut broadcast_rx = hub.subscribe_console(&panel_id);

    // Emit initial console_ready state immediately.
    let initial_panel = core.panel_runtime().get_panel(&panel_id).ok().flatten();
    let is_sim = core.panel_runtime().is_simulated_panel(&panel_id);
    let initial_screen = if is_sim {
        core.panel_runtime()
            .simulated_panel
            .read()
            .ok()
            .and_then(|g| g.as_ref().map(|p| p.screen_snapshot()))
    } else {
        None
    };

    if let Ok(ready_json) = serde_json::to_string(&json!({
        "type": "panel_state",
        "panel_id": panel_id,
        "simulated": is_sim,
        "live_agent_connected": hub.has_live_agent(&panel_id),
        "online": initial_panel.as_ref().map(|p| p.online).unwrap_or(false),
        "consent_active": initial_panel.as_ref().map(|p| p.consent_active).unwrap_or(false),
        "cast_mode": initial_panel.as_ref().map(|p| p.cast_mode),
        "cast_code": initial_panel.as_ref().and_then(|p| p.cast_code.clone()),
        "telemetry": initial_panel.as_ref().map(|p| &p.telemetry),
        "panel": initial_panel,
        "screen": initial_screen,
    })) {
        let _ = direct_tx.send(ConsoleOutbound::Text(ready_json)).await;
    }

    let writer = tokio::spawn(async move {
        loop {
            tokio::select! {
                maybe_direct = direct_rx.recv() => {
                    let Some(out) = maybe_direct else { break; };
                    if send_console_outbound(&mut ws_tx, out).await.is_err() {
                        break;
                    }
                }
                res = broadcast_rx.recv() => {
                    match res {
                        Ok(out) => {
                            if send_console_outbound(&mut ws_tx, out).await.is_err() {
                                break;
                            }
                        }
                        Err(broadcast::error::RecvError::Lagged(_)) => continue,
                        Err(broadcast::error::RecvError::Closed) => break,
                    }
                }
            }
        }
    });

    while let Some(Ok(msg)) = ws_rx.next().await {
        match msg {
            Message::Text(text) => {
                let parsed: Result<ConsoleCommand, _> = serde_json::from_str(text.as_str());
                match parsed {
                    Ok(cmd) => {
                        handle_console_command(&panel_id, cmd, &core, &hub, &direct_tx).await;
                    }
                    Err(err) => {
                        send_direct_json(
                            &direct_tx,
                            &json!({
                                "type": "error",
                                "code": "invalid_command",
                                "message": format!("invalid console JSON command: {err}"),
                            }),
                        )
                        .await;
                    }
                }
            }
            Message::Binary(bytes) => {
                let raw = bytes.to_vec();
                match decode_video_frame(&raw) {
                    Ok(frame) => {
                        if hub.has_live_agent(&panel_id) {
                            match hub.send_binary_to_agent(&panel_id, raw) {
                                Ok(true) => {
                                    send_direct_json(
                                        &direct_tx,
                                        &json!({
                                            "type": "cast_frame_ack",
                                            "panel_id": panel_id,
                                            "sequence": frame.sequence,
                                            "width": frame.width,
                                            "height": frame.height,
                                            "bytes": frame.payload.len(),
                                            "relayed_to_agent": true,
                                        }),
                                    )
                                    .await;
                                }
                                Ok(false) | Err(_) => {
                                    send_direct_json(
                                        &direct_tx,
                                        &json!({
                                            "type": "error",
                                            "code": "agent_unavailable",
                                            "message": "connected Android agent queue unavailable",
                                        }),
                                    )
                                    .await;
                                }
                            }
                        } else if core.panel_runtime().is_simulated_panel(&panel_id) {
                            let sim_res = {
                                core.panel_runtime().simulated_panel.write().ok().and_then(
                                    |mut g| g.as_mut().map(|p| p.receive_cast_frame(&frame)),
                                )
                            };
                            match sim_res {
                                Some(Ok(screen)) => {
                                    send_direct_json(
                                        &direct_tx,
                                        &json!({
                                            "type": "cast_frame_ack",
                                            "panel_id": panel_id,
                                            "sequence": frame.sequence,
                                            "width": frame.width,
                                            "height": frame.height,
                                            "bytes": frame.payload.len(),
                                            "relayed_to_agent": false,
                                        }),
                                    )
                                    .await;
                                    send_direct_json(
                                        &direct_tx,
                                        &json!({
                                            "type": "cast_update",
                                            "panel_id": panel_id,
                                            "mode": screen.cast_mode,
                                            "cast_mode": screen.cast_mode,
                                            "cast_code": screen.cast_code,
                                            "detail": format!("Simulated panel received cast frame #{}", frame.sequence),
                                            "screen": screen,
                                        }),
                                    )
                                    .await;
                                    // Mirror validated cast frame back to the console canvas in demo mode.
                                    let _ = direct_tx.send(ConsoleOutbound::Binary(raw)).await;
                                }
                                Some(Err(err)) => {
                                    send_direct_json(
                                        &direct_tx,
                                        &json!({
                                            "type": "error",
                                            "code": "cast_frame_rejected",
                                            "message": err.to_string(),
                                        }),
                                    )
                                    .await;
                                }
                                None => {}
                            }
                        } else {
                            send_direct_json(
                                &direct_tx,
                                &json!({
                                    "type": "error",
                                    "code": "panel_offline",
                                    "message": format!("panel '{panel_id}' is not connected"),
                                }),
                            )
                            .await;
                        }
                    }
                    Err(err) => {
                        send_direct_json(
                            &direct_tx,
                            &json!({
                                "type": "error",
                                "code": "invalid_video_frame",
                                "message": format!("invalid TPVF binary packet: {err}"),
                            }),
                        )
                        .await;
                    }
                }
            }
            Message::Close(_) => break,
            Message::Ping(_) | Message::Pong(_) => {}
        }
    }

    writer.abort();
}

async fn handle_console_command(
    panel_id: &str,
    cmd: ConsoleCommand,
    core: &WorkdeckState,
    hub: &PanelWsHub,
    direct_tx: &mpsc::Sender<ConsoleOutbound>,
) {
    let now_ms = current_epoch_ms();
    let is_live = hub.has_live_agent(panel_id);
    let is_sim = !is_live && core.panel_runtime().is_simulated_panel(panel_id);

    match cmd {
        ConsoleCommand::RequestConsent {
            session_id,
            requester_name,
            requester_id,
            reason,
            mode,
        } => {
            let sid = session_id.unwrap_or_else(|| format!("sess-{}", Uuid::new_v4()));
            if is_live {
                let req_id = format!("req-{}", Uuid::new_v4());
                let prompt = ServerToAgent::ConsentPrompt {
                    session_id: sid.clone(),
                    request_id: req_id.clone(),
                    mode,
                    requester_name: requester_name.unwrap_or_else(|| "Alice Operator".into()),
                    requester_id: requester_id.unwrap_or_else(|| "alice@example.com".into()),
                    reason: reason.unwrap_or_else(|| "Remote conference room diagnostics".into()),
                    capabilities_requested: vec!["touch_input".into(), "screen_view".into()],
                    timeout_sec: 60,
                    issued_at_ms: i64::try_from(now_ms).unwrap_or(0),
                    signature_hex: None,
                };
                if let Err(err) = hub.send_to_agent(panel_id, &prompt) {
                    send_error(direct_tx, "agent_send_failed", &err).await;
                    return;
                }
                send_direct_json(
                    direct_tx,
                    &json!({
                        "type": "session_update",
                        "panel_id": panel_id,
                        "session_id": sid,
                        "request_id": req_id,
                        "state": "awaiting_consent",
                        "consent_active": false,
                        "detail": "Consent prompt sent to Android conference panel",
                    }),
                )
                .await;
            } else if is_sim {
                let res = {
                    let mut guard = core.panel_runtime().simulated_panel.write().ok();
                    guard.as_mut().and_then(|g| g.as_mut()).map(|sim| {
                        sim.request_consent(sid.clone(), now_ms)
                            .map(|_| sim.screen_snapshot())
                    })
                };
                match res {
                    Some(Ok(screen)) => {
                        send_direct_json(
                            direct_tx,
                            &json!({
                                "type": "session_update",
                                "panel_id": panel_id,
                                "session_id": sid,
                                "state": "awaiting_consent",
                                "consent_active": false,
                                "detail": "Simulated panel awaiting local consent approval",
                                "screen": screen,
                            }),
                        )
                        .await;
                    }
                    Some(Err(err)) => {
                        send_error(direct_tx, "consent_error", &err.to_string()).await
                    }
                    None => {
                        send_error(direct_tx, "panel_offline", "simulated panel unavailable").await
                    }
                }
            } else {
                send_error(direct_tx, "panel_offline", "panel is not connected").await;
            }
        }
        ConsoleCommand::ApproveDemoConsent { session_id } => {
            if !is_sim {
                send_error(
                    direct_tx,
                    "demo_only",
                    "approve_demo_consent is only valid for the in-process simulated panel; physical panels require on-device user confirmation",
                )
                .await;
                return;
            }
            let res = {
                let mut guard = core.panel_runtime().simulated_panel.write().ok();
                guard.as_mut().and_then(|g| g.as_mut()).map(|sim| {
                    sim.approve_consent(now_ms)?;
                    let screen = sim.screen_snapshot();
                    let frame = sim.encode_demo_video_frame()?;
                    Ok::<_, workdeck_core::WorkdeckError>((
                        sim.active_session_id().map(str::to_string).or(session_id),
                        screen,
                        frame,
                    ))
                })
            };
            match res {
                Some(Ok((sid, screen, frame))) => {
                    send_direct_json(
                        direct_tx,
                        &json!({
                            "type": "session_update",
                            "panel_id": panel_id,
                            "session_id": sid,
                            "state": "active",
                            "decision": "approved",
                            "consent_active": true,
                            "detail": "Demo panel consent approved; interactive touch enabled",
                            "screen": screen,
                        }),
                    )
                    .await;
                    let _ = direct_tx.send(ConsoleOutbound::Binary(frame)).await;
                }
                Some(Err(err)) => send_error(direct_tx, "consent_error", &err.to_string()).await,
                None => send_error(direct_tx, "panel_offline", "simulated panel unavailable").await,
            }
        }
        ConsoleCommand::RevokeSession { session_id, reason } => {
            let reason_str = reason.unwrap_or_else(|| "Operator revoked session".into());
            if is_live {
                let ctrl = ServerToAgent::TelepaneControl {
                    session_id: session_id.unwrap_or_else(|| "active-session".into()),
                    event: TelepaneEvent::SessionClose {
                        reason: reason_str.clone(),
                    },
                };
                if let Err(err) = hub.send_to_agent(panel_id, &ctrl) {
                    send_error(direct_tx, "agent_send_failed", &err).await;
                    return;
                }
                send_direct_json(
                    direct_tx,
                    &json!({
                        "type": "session_update",
                        "panel_id": panel_id,
                        "state": "revoked",
                        "consent_active": false,
                        "reason": reason_str,
                        "detail": reason_str,
                    }),
                )
                .await;
            } else if is_sim {
                let res = {
                    let mut guard = core.panel_runtime().simulated_panel.write().ok();
                    guard.as_mut().and_then(|g| g.as_mut()).map(|sim| {
                        let cancelled = sim.revoke_session(&reason_str)?;
                        Ok::<_, workdeck_core::WorkdeckError>((cancelled, sim.screen_snapshot()))
                    })
                };
                match res {
                    Some(Ok((cancelled, screen))) => {
                        send_direct_json(
                            direct_tx,
                            &json!({
                                "type": "session_update",
                                "panel_id": panel_id,
                                "state": "revoked",
                                "consent_active": false,
                                "reason": reason_str,
                                "detail": format!("Session revoked ({cancelled} active touch(es) cancelled)"),
                                "cancelled_touches": cancelled,
                                "screen": screen,
                            }),
                        )
                        .await;
                    }
                    Some(Err(err)) => send_error(direct_tx, "revoke_error", &err.to_string()).await,
                    None => {
                        send_error(direct_tx, "panel_offline", "simulated panel unavailable").await
                    }
                }
            } else {
                send_error(direct_tx, "panel_offline", "panel is not connected").await;
            }
        }
        ConsoleCommand::TouchEvent {
            session_id,
            action,
            pointer_id,
            x_norm,
            y_norm,
            pressure,
            timestamp_ms,
        } => {
            if is_live {
                let ctrl = ServerToAgent::TelepaneControl {
                    session_id: session_id.unwrap_or_else(|| "active-session".into()),
                    event: TelepaneEvent::TouchEvent {
                        action,
                        pointer_id,
                        x_norm,
                        y_norm,
                        pressure,
                        timestamp_ms,
                    },
                };
                if let Err(err) = hub.send_to_agent(panel_id, &ctrl) {
                    send_error(direct_tx, "agent_send_failed", &err).await;
                }
            } else if is_sim {
                let pointer_u32 = u32::try_from(pointer_id).unwrap_or(0);
                let res = {
                    let mut guard = core.panel_runtime().simulated_panel.write().ok();
                    guard.as_mut().and_then(|g| g.as_mut()).map(|sim| {
                        let screen = sim.handle_touch(
                            pointer_u32,
                            action.to_telepane_phase(),
                            f64::from(x_norm),
                            f64::from(y_norm),
                            pressure,
                            now_ms,
                        )?;
                        let frame = sim.encode_demo_video_frame()?;
                        Ok::<_, workdeck_core::WorkdeckError>((screen, frame))
                    })
                };
                match res {
                    Some(Ok((screen, frame))) => {
                        send_direct_json(
                            direct_tx,
                            &json!({
                                "type": "screen_update",
                                "panel_id": panel_id,
                                "screen": screen,
                            }),
                        )
                        .await;
                        let _ = direct_tx.send(ConsoleOutbound::Binary(frame)).await;
                    }
                    Some(Err(err)) => {
                        send_error(direct_tx, "touch_rejected", &err.to_string()).await
                    }
                    None => {
                        send_error(direct_tx, "panel_offline", "simulated panel unavailable").await
                    }
                }
            } else {
                send_error(direct_tx, "panel_offline", "panel is not connected").await;
            }
        }
        ConsoleCommand::SystemAction { session_id, action } => {
            if is_live {
                let ctrl = ServerToAgent::TelepaneControl {
                    session_id: session_id.unwrap_or_else(|| "active-session".into()),
                    event: TelepaneEvent::SystemAction { action },
                };
                if let Err(err) = hub.send_to_agent(panel_id, &ctrl) {
                    send_error(direct_tx, "agent_send_failed", &err).await;
                }
            } else if is_sim {
                let res = {
                    let mut guard = core.panel_runtime().simulated_panel.write().ok();
                    guard.as_mut().and_then(|g| g.as_mut()).map(|sim| {
                        let screen =
                            sim.handle_system_action(action.to_telepane_action(), now_ms)?;
                        let frame = sim.encode_demo_video_frame()?;
                        Ok::<_, workdeck_core::WorkdeckError>((screen, frame))
                    })
                };
                match res {
                    Some(Ok((screen, frame))) => {
                        send_direct_json(
                            direct_tx,
                            &json!({
                                "type": "screen_update",
                                "panel_id": panel_id,
                                "screen": screen,
                            }),
                        )
                        .await;
                        let _ = direct_tx.send(ConsoleOutbound::Binary(frame)).await;
                    }
                    Some(Err(err)) => {
                        send_error(direct_tx, "system_action_rejected", &err.to_string()).await;
                    }
                    None => {
                        send_error(direct_tx, "panel_offline", "simulated panel unavailable").await
                    }
                }
            } else {
                send_error(direct_tx, "panel_offline", "panel is not connected").await;
            }
        }
        ConsoleCommand::TextSequence { session_id, text } => {
            if is_live {
                let ctrl = ServerToAgent::TelepaneControl {
                    session_id: session_id.unwrap_or_else(|| "active-session".into()),
                    event: TelepaneEvent::TextSequence { text },
                };
                if let Err(err) = hub.send_to_agent(panel_id, &ctrl) {
                    send_error(direct_tx, "agent_send_failed", &err).await;
                }
            } else if is_sim {
                let res = {
                    let mut guard = core.panel_runtime().simulated_panel.write().ok();
                    guard
                        .as_mut()
                        .and_then(|g| g.as_mut())
                        .map(|sim| sim.handle_text_sequence(text, now_ms))
                };
                match res {
                    Some(Ok(screen)) => {
                        send_direct_json(
                            direct_tx,
                            &json!({
                                "type": "screen_update",
                                "panel_id": panel_id,
                                "screen": screen,
                            }),
                        )
                        .await;
                    }
                    Some(Err(err)) => {
                        send_error(direct_tx, "text_rejected", &err.to_string()).await
                    }
                    None => {
                        send_error(direct_tx, "panel_offline", "simulated panel unavailable").await
                    }
                }
            } else {
                send_error(direct_tx, "panel_offline", "panel is not connected").await;
            }
        }
        ConsoleCommand::StartCast {
            session_id,
            cast_code,
            presenter_name,
            codec,
        } => {
            let sid = session_id.unwrap_or_else(|| format!("cast-{}", Uuid::new_v4()));
            let presenter = presenter_name.unwrap_or_else(|| "Alice Presenter".into());
            if is_live {
                let code = cast_code.unwrap_or_else(|| "000000".into());
                let msg = ServerToAgent::CastSessionStart {
                    session_id: sid.clone(),
                    cast_code: code.clone(),
                    presenter_name: presenter.clone(),
                    codec: codec.unwrap_or_else(|| "jpeg".into()),
                };
                if let Err(err) = hub.send_to_agent(panel_id, &msg) {
                    send_error(direct_tx, "agent_send_failed", &err).await;
                    return;
                }
                send_direct_json(
                    direct_tx,
                    &json!({
                        "type": "cast_update",
                        "panel_id": panel_id,
                        "session_id": sid,
                        "cast_code": code,
                        "presenter_name": presenter,
                        "mode": "receiving",
                        "cast_mode": "receiving",
                        "detail": format!("Wireless casting started with code {code}"),
                    }),
                )
                .await;
            } else if is_sim {
                let res = {
                    let mut guard = core.panel_runtime().simulated_panel.write().ok();
                    guard.as_mut().and_then(|g| g.as_mut()).map(|sim| {
                        let out = sim.start_cast_receiver(Some(presenter.clone()));
                        (out, sim.screen_snapshot())
                    })
                };
                if let Some((out, screen)) = res {
                    send_direct_json(
                        direct_tx,
                        &json!({
                            "type": "cast_update",
                            "panel_id": panel_id,
                            "session_id": sid,
                            "mode": out["cast_mode"],
                            "cast_mode": out["cast_mode"],
                            "cast_code": out["cast_code"],
                            "presenter_name": presenter,
                            "detail": format!("Cast receiver active (code {})", out["cast_code"].as_str().unwrap_or("")),
                            "screen": screen,
                        }),
                    )
                    .await;
                }
            } else {
                send_error(direct_tx, "panel_offline", "panel is not connected").await;
            }
        }
        ConsoleCommand::StopCast { session_id, reason } => {
            let reason_str = reason.unwrap_or_else(|| "Presenter stopped casting".into());
            if is_live {
                let msg = ServerToAgent::CastSessionStop {
                    session_id: session_id.unwrap_or_else(|| "active-cast".into()),
                    reason: reason_str.clone(),
                };
                if let Err(err) = hub.send_to_agent(panel_id, &msg) {
                    send_error(direct_tx, "agent_send_failed", &err).await;
                    return;
                }
                send_direct_json(
                    direct_tx,
                    &json!({
                        "type": "cast_update",
                        "panel_id": panel_id,
                        "mode": "stopped",
                        "cast_mode": "stopped",
                        "reason": reason_str,
                        "detail": reason_str,
                    }),
                )
                .await;
            } else if is_sim {
                let res = {
                    let mut guard = core.panel_runtime().simulated_panel.write().ok();
                    guard.as_mut().and_then(|g| g.as_mut()).map(|sim| {
                        let out = sim.stop_cast_receiver();
                        (out, sim.screen_snapshot())
                    })
                };
                if let Some((_out, screen)) = res {
                    send_direct_json(
                        direct_tx,
                        &json!({
                            "type": "cast_update",
                            "panel_id": panel_id,
                            "mode": "stopped",
                            "cast_mode": "stopped",
                            "reason": reason_str,
                            "detail": reason_str,
                            "screen": screen,
                        }),
                    )
                    .await;
                }
            } else {
                send_error(direct_tx, "panel_offline", "panel is not connected").await;
            }
        }
        ConsoleCommand::KeepAlive {
            session_id,
            timestamp_ms,
        } => {
            if is_live {
                let ctrl = ServerToAgent::TelepaneControl {
                    session_id: session_id.unwrap_or_else(|| "active-session".into()),
                    event: TelepaneEvent::KeepAlive {
                        timestamp_ms: i64::try_from(timestamp_ms).unwrap_or(0),
                    },
                };
                let _ = hub.send_to_agent(panel_id, &ctrl);
                send_direct_json(
                    direct_tx,
                    &json!({
                        "type": "keep_alive_ack",
                        "panel_id": panel_id,
                        "timestamp_ms": timestamp_ms,
                    }),
                )
                .await;
            } else if is_sim {
                let echoed = {
                    let mut guard = core.panel_runtime().simulated_panel.write().ok();
                    guard
                        .as_mut()
                        .and_then(|g| g.as_mut())
                        .and_then(|sim| sim.handle_keep_alive(timestamp_ms, now_ms).ok())
                        .unwrap_or(timestamp_ms)
                };
                send_direct_json(
                    direct_tx,
                    &json!({
                        "type": "keep_alive_ack",
                        "panel_id": panel_id,
                        "timestamp_ms": echoed,
                    }),
                )
                .await;
            }
        }
    }
}

async fn send_console_outbound(
    ws_tx: &mut futures_util::stream::SplitSink<WebSocket, Message>,
    out: ConsoleOutbound,
) -> Result<(), axum::Error> {
    let msg = match out {
        ConsoleOutbound::Text(text) => Message::Text(text.into()),
        ConsoleOutbound::Binary(bytes) => Message::Binary(bytes.into()),
    };
    ws_tx.send(msg).await
}

async fn send_direct_json(tx: &mpsc::Sender<ConsoleOutbound>, payload: &serde_json::Value) {
    if let Ok(text) = serde_json::to_string(payload) {
        let _ = tx.send(ConsoleOutbound::Text(text)).await;
    }
}

async fn send_error(tx: &mpsc::Sender<ConsoleOutbound>, code: &str, message: &str) {
    send_direct_json(
        tx,
        &json!({
            "type": "error",
            "code": code,
            "message": message,
        }),
    )
    .await;
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::http::HeaderValue;

    #[test]
    fn cswsh_origin_validator_accepts_same_port_loopback_and_rejects_evil_origins(
    ) -> Result<(), Box<dyn std::error::Error>> {
        let mut ok_headers = HeaderMap::new();
        ok_headers.insert(
            header::ORIGIN,
            HeaderValue::from_static("http://127.0.0.1:8787"),
        );
        assert!(validate_console_origin(&ok_headers, Some(8787), &[]));

        let mut ok_localhost = HeaderMap::new();
        ok_localhost.insert(
            header::ORIGIN,
            HeaderValue::from_static("https://localhost:8787"),
        );
        assert!(validate_console_origin(&ok_localhost, Some(8787), &[]));

        // Missing Origin MUST be rejected.
        let empty = HeaderMap::new();
        assert!(!validate_console_origin(&empty, Some(8787), &[]));

        // Cross-origin attacker MUST be rejected.
        let mut evil = HeaderMap::new();
        evil.insert(
            header::ORIGIN,
            HeaderValue::from_static("https://evil.example.com"),
        );
        assert!(!validate_console_origin(&evil, Some(8787), &[]));

        // Lookalike domain prefix MUST be rejected.
        let mut spoof = HeaderMap::new();
        spoof.insert(
            header::ORIGIN,
            HeaderValue::from_static("http://localhost.evil.example.com:8787"),
        );
        assert!(!validate_console_origin(&spoof, Some(8787), &[]));

        // Wrong port MUST be rejected.
        let mut wrong_port = HeaderMap::new();
        wrong_port.insert(
            header::ORIGIN,
            HeaderValue::from_static("http://127.0.0.1:9999"),
        );
        assert!(!validate_console_origin(&wrong_port, Some(8787), &[]));

        // Explicit --allowed-origin matches cleanly.
        assert!(validate_console_origin(
            &evil,
            Some(8787),
            &["https://evil.example.com".into()]
        ));
        Ok(())
    }
}

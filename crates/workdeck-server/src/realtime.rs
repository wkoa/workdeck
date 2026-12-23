//! Real-time workspace event & presence bus (`/ws/workspace`) and multi-party WebRTC
//! video/audio/screen-share signaling relay (`/ws/meeting/{meeting_id}`).

use std::collections::{BTreeMap, HashMap};
use std::sync::{Arc, Mutex};

use axum::extract::ws::{Message, WebSocket};
use chrono::{DateTime, Utc};
use futures_util::{SinkExt, StreamExt};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use tokio::sync::{broadcast, mpsc};
use uuid::Uuid;

use crate::auth::AuthenticatedUser;

const WORKSPACE_BROADCAST_CAPACITY: usize = 256;
const CLIENT_TX_CAPACITY: usize = 128;

/// Hard maximum UTF-8 byte length for a WebRTC SDP offer or answer payload (`64 KiB`).
pub const MAX_SDP_BYTES: usize = 64 * 1024;

/// Hard maximum UTF-8 byte length for a single ICE candidate payload (`4 KiB`).
pub const MAX_ICE_CANDIDATE_BYTES: usize = 4 * 1024;

/// Hard maximum UTF-8 byte length for an in-meeting chat message (`4 KiB`).
pub const MAX_MEETING_CHAT_BYTES: usize = 4 * 1024;

// ---------------------------------------------------------------------------
// Workspace Realtime Presence & Event Bus (/ws/workspace)
// ---------------------------------------------------------------------------

/// Live online user presence record broadcast over `/ws/workspace`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct OnlineUserPresence {
    /// Stable user account identifier.
    pub user_id: String,
    /// Human-readable display name.
    pub display_name: String,
    /// Earliest active connection timestamp for this user.
    pub connected_at: DateTime<Utc>,
}

#[derive(Debug, Clone)]
struct ActiveConnection {
    user_id: String,
    display_name: String,
    connected_at: DateTime<Utc>,
}

/// Shared real-time workspace event bus & live online presence hub for `/ws/workspace`.
#[derive(Debug)]
pub struct WorkspaceRealtimeHub {
    connections: Mutex<HashMap<Uuid, ActiveConnection>>,
    events_tx: broadcast::Sender<String>,
}

impl Default for WorkspaceRealtimeHub {
    fn default() -> Self {
        Self::new()
    }
}

impl WorkspaceRealtimeHub {
    /// Creates a new [`WorkspaceRealtimeHub`].
    pub fn new() -> Self {
        let (events_tx, _) = broadcast::channel(WORKSPACE_BROADCAST_CAPACITY);
        Self {
            connections: Mutex::new(HashMap::new()),
            events_tx,
        }
    }

    /// Subscribes to live workspace JSON event broadcasts.
    pub fn subscribe(&self) -> broadcast::Receiver<String> {
        self.events_tx.subscribe()
    }

    /// Broadcasts a structured workspace JSON event to all connected `/ws/workspace` clients.
    pub fn broadcast_event(&self, payload: &Value) {
        if let Ok(text) = serde_json::to_string(payload) {
            let _ = self.events_tx.send(text);
        }
    }

    /// Returns a deterministic, deduplicated list of currently connected users.
    pub fn online_users(&self) -> Vec<OnlineUserPresence> {
        let Ok(guard) = self.connections.lock() else {
            return Vec::new();
        };
        deduplicate_presence(&guard)
    }

    fn register_connection(&self, user_id: String, display_name: String) -> Uuid {
        let conn_id = Uuid::new_v4();
        let online = {
            let Ok(mut guard) = self.connections.lock() else {
                return conn_id;
            };
            guard.insert(
                conn_id,
                ActiveConnection {
                    user_id,
                    display_name,
                    connected_at: Utc::now(),
                },
            );
            deduplicate_presence(&guard)
        };
        self.broadcast_presence(online);
        conn_id
    }

    fn unregister_connection(&self, conn_id: Uuid) {
        let online = {
            let Ok(mut guard) = self.connections.lock() else {
                return;
            };
            guard.remove(&conn_id);
            deduplicate_presence(&guard)
        };
        self.broadcast_presence(online);
    }

    fn broadcast_presence(&self, online_users: Vec<OnlineUserPresence>) {
        self.broadcast_event(&json!({
            "type": "presence_update",
            "online_users": online_users,
        }));
    }
}

fn deduplicate_presence(map: &HashMap<Uuid, ActiveConnection>) -> Vec<OnlineUserPresence> {
    let mut by_user: BTreeMap<&str, OnlineUserPresence> = BTreeMap::new();
    for conn in map.values() {
        by_user
            .entry(conn.user_id.as_str())
            .and_modify(|existing| {
                if conn.connected_at < existing.connected_at {
                    existing.connected_at = conn.connected_at;
                }
            })
            .or_insert_with(|| OnlineUserPresence {
                user_id: conn.user_id.clone(),
                display_name: conn.display_name.clone(),
                connected_at: conn.connected_at,
            });
    }
    by_user.into_values().collect()
}

/// Client-to-server JSON command accepted on `/ws/workspace`.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum WorkspaceClientCommand {
    /// Broadcast a typing indicator inside a channel or DM room.
    Typing {
        /// Target channel name or identifier.
        channel: String,
    },
    /// Application-level keepalive ping answered with `{ "type": "pong" }`.
    Ping,
}

/// Handles a single authenticated `/ws/workspace` WebSocket lifecycle.
pub async fn handle_workspace_socket(
    socket: WebSocket,
    auth: AuthenticatedUser,
    hub: Arc<WorkspaceRealtimeHub>,
) {
    let (mut ws_tx, mut ws_rx) = socket.split();
    let (direct_tx, mut direct_rx) = mpsc::channel::<String>(CLIENT_TX_CAPACITY);

    // Subscribe BEFORE registering presence so this client receives the initial presence_update.
    let mut broadcast_rx = hub.subscribe();
    let conn_id = hub.register_connection(auth.user.id.clone(), auth.user.display_name.clone());

    let writer = tokio::spawn(async move {
        loop {
            tokio::select! {
                maybe_direct = direct_rx.recv() => {
                    let Some(text) = maybe_direct else { break; };
                    if ws_tx.send(Message::Text(text.into())).await.is_err() {
                        break;
                    }
                }
                res = broadcast_rx.recv() => {
                    match res {
                        Ok(text) => {
                            if ws_tx.send(Message::Text(text.into())).await.is_err() {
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
            Message::Text(raw) => {
                match serde_json::from_str::<WorkspaceClientCommand>(raw.as_str()) {
                    Ok(WorkspaceClientCommand::Typing { channel }) => {
                        let clean_channel = channel.trim();
                        if !clean_channel.is_empty() && clean_channel.len() <= 128 {
                            hub.broadcast_event(&json!({
                                "type": "typing",
                                "channel": clean_channel,
                                "user_id": auth.user.id,
                                "display_name": auth.user.display_name,
                                "timestamp": Utc::now(),
                            }));
                        }
                    }
                    Ok(WorkspaceClientCommand::Ping) => {
                        if let Ok(pong) = serde_json::to_string(&json!({
                            "type": "pong",
                            "timestamp": Utc::now(),
                        })) {
                            let _ = direct_tx.send(pong).await;
                        }
                    }
                    Err(err) => {
                        if let Ok(err_json) = serde_json::to_string(&json!({
                            "type": "error",
                            "code": "invalid_command",
                            "message": format!("invalid workspace ws message: {err}"),
                        })) {
                            let _ = direct_tx.send(err_json).await;
                        }
                    }
                }
            }
            Message::Close(_) => break,
            Message::Binary(_) | Message::Ping(_) | Message::Pong(_) => {}
        }
    }

    hub.unregister_connection(conn_id);
    writer.abort();
}

// ---------------------------------------------------------------------------
// Multi-Party WebRTC Meeting Signaling Relay (/ws/meeting/{meeting_id})
// ---------------------------------------------------------------------------

/// Active participant metadata inside a WebRTC meeting room.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MeetingParticipant {
    /// Server-assigned ephemeral peer identifier unique to this WebSocket connection.
    pub peer_id: String,
    /// Authenticated user account identifier.
    pub user_id: String,
    /// Display name shown on the meeting video tile.
    pub display_name: String,
    /// Whether the participant's microphone is enabled.
    pub audio_enabled: bool,
    /// Whether the participant's camera is enabled.
    pub video_enabled: bool,
    /// Whether the participant is currently sharing their screen.
    pub screen_sharing: bool,
    /// Whether the participant currently has their hand raised.
    pub hand_raised: bool,
    /// UTC timestamp when the participant joined the meeting room.
    pub joined_at: DateTime<Utc>,
}

/// Client-to-server JSON signaling envelope accepted on `/ws/meeting/{meeting_id}`.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum MeetingClientSignal {
    /// Join the meeting room and receive the participant roster.
    Join {
        /// Optional display name override (defaults to authenticated user display name).
        #[serde(default)]
        display_name: Option<String>,
        /// Initial microphone state (defaults to `true`).
        #[serde(default = "default_true")]
        audio_enabled: bool,
        /// Initial camera state (defaults to `true`).
        #[serde(default = "default_true")]
        video_enabled: bool,
    },
    /// Relay a WebRTC SDP offer directly to `target_peer_id`.
    Offer {
        /// Destination peer identifier in the same meeting room.
        target_peer_id: String,
        /// Serialized SDP offer string (bounded to `<= 64 KiB`).
        sdp: String,
    },
    /// Relay a WebRTC SDP answer directly to `target_peer_id`.
    Answer {
        /// Destination peer identifier in the same meeting room.
        target_peer_id: String,
        /// Serialized SDP answer string (bounded to `<= 64 KiB`).
        sdp: String,
    },
    /// Relay a trickle-ICE candidate directly to `target_peer_id`.
    IceCandidate {
        /// Destination peer identifier in the same meeting room.
        target_peer_id: String,
        /// ICE candidate string.
        candidate: String,
        /// Optional SDP media stream identification tag.
        #[serde(default)]
        sdp_mid: Option<String>,
        /// Optional zero-based media description index.
        #[serde(default)]
        sdp_mline_index: Option<u16>,
    },
    /// Broadcast updated microphone / camera / screen-share flags to the room.
    MediaState {
        /// Microphone enabled state.
        audio_enabled: bool,
        /// Camera enabled state.
        video_enabled: bool,
        /// Screen-sharing active state.
        #[serde(default)]
        screen_sharing: bool,
    },
    /// Broadcast hand-raise status change to the room.
    RaiseHand {
        /// `true` when raising hand; `false` when lowering.
        raised: bool,
    },
    /// Broadcast an ephemeral in-meeting chat message to all room participants.
    MeetingChat {
        /// Plain-text chat message body.
        body: String,
    },
    /// Gracefully leave the meeting room.
    Leave,
}

fn default_true() -> bool {
    true
}

#[derive(Debug)]
struct MeetingPeerEntry {
    participant: MeetingParticipant,
    tx: mpsc::Sender<String>,
}

/// Shared multi-party WebRTC signaling hub managing active meeting rooms and peer routing.
#[derive(Debug, Default)]
pub struct MeetingSignalingHub {
    rooms: Mutex<HashMap<String, HashMap<String, MeetingPeerEntry>>>,
}

impl MeetingSignalingHub {
    /// Creates an empty [`MeetingSignalingHub`].
    pub fn new() -> Self {
        Self::default()
    }

    /// Returns the number of active participants currently in `meeting_id`.
    pub fn participant_count(&self, meeting_id: &str) -> usize {
        self.rooms
            .lock()
            .ok()
            .and_then(|rooms| rooms.get(meeting_id).map(HashMap::len))
            .unwrap_or(0)
    }

    fn join_room(
        &self,
        meeting_id: &str,
        participant: MeetingParticipant,
        tx: mpsc::Sender<String>,
    ) -> Vec<MeetingParticipant> {
        let mut peer_joined_targets = Vec::new();
        let mut snapshot = Vec::new();

        if let Ok(mut rooms) = self.rooms.lock() {
            let room = rooms.entry(meeting_id.to_string()).or_default();
            for existing in room.values() {
                peer_joined_targets.push(existing.tx.clone());
            }
            room.insert(
                participant.peer_id.clone(),
                MeetingPeerEntry {
                    participant: participant.clone(),
                    tx,
                },
            );
            snapshot = room.values().map(|e| e.participant.clone()).collect();
            snapshot.sort_by(|a, b| {
                a.joined_at
                    .cmp(&b.joined_at)
                    .then(a.peer_id.cmp(&b.peer_id))
            });
        }

        if let Ok(joined_msg) = serde_json::to_string(&json!({
            "type": "peer_joined",
            "participant": participant,
        })) {
            for target_tx in peer_joined_targets {
                let _ = target_tx.try_send(joined_msg.clone());
            }
        }

        snapshot
    }

    fn leave_room(&self, meeting_id: &str, peer_id: &str) -> bool {
        let mut remaining_targets = Vec::new();
        let mut removed = false;

        if let Ok(mut rooms) = self.rooms.lock() {
            if let Some(room) = rooms.get_mut(meeting_id) {
                if room.remove(peer_id).is_some() {
                    removed = true;
                    for existing in room.values() {
                        remaining_targets.push(existing.tx.clone());
                    }
                }
                if room.is_empty() {
                    rooms.remove(meeting_id);
                }
            }
        }

        if removed {
            if let Ok(left_msg) = serde_json::to_string(&json!({
                "type": "peer_left",
                "peer_id": peer_id,
            })) {
                for target_tx in remaining_targets {
                    let _ = target_tx.try_send(left_msg.clone());
                }
            }
        }

        removed
    }

    fn send_to_peer(&self, meeting_id: &str, target_peer_id: &str, payload: &Value) -> bool {
        let target_tx = self.rooms.lock().ok().and_then(|rooms| {
            rooms
                .get(meeting_id)?
                .get(target_peer_id)
                .map(|e| e.tx.clone())
        });
        let Some(tx) = target_tx else {
            return false;
        };
        if let Ok(text) = serde_json::to_string(payload) {
            let _ = tx.try_send(text);
            return true;
        }
        false
    }

    fn broadcast_room(&self, meeting_id: &str, exclude_peer_id: Option<&str>, payload: &Value) {
        let targets: Vec<mpsc::Sender<String>> = self
            .rooms
            .lock()
            .ok()
            .and_then(|rooms| {
                let room = rooms.get(meeting_id)?;
                Some(
                    room.iter()
                        .filter(|(pid, _)| exclude_peer_id.is_none_or(|ex| ex != pid.as_str()))
                        .map(|(_, entry)| entry.tx.clone())
                        .collect(),
                )
            })
            .unwrap_or_default();

        if let Ok(text) = serde_json::to_string(payload) {
            for tx in targets {
                let _ = tx.try_send(text.clone());
            }
        }
    }

    fn update_media_state(
        &self,
        meeting_id: &str,
        peer_id: &str,
        audio_enabled: bool,
        video_enabled: bool,
        screen_sharing: bool,
    ) -> bool {
        if let Ok(mut rooms) = self.rooms.lock() {
            if let Some(entry) = rooms.get_mut(meeting_id).and_then(|r| r.get_mut(peer_id)) {
                entry.participant.audio_enabled = audio_enabled;
                entry.participant.video_enabled = video_enabled;
                entry.participant.screen_sharing = screen_sharing;
                return true;
            }
        }
        false
    }

    fn update_hand_raised(&self, meeting_id: &str, peer_id: &str, raised: bool) -> bool {
        if let Ok(mut rooms) = self.rooms.lock() {
            if let Some(entry) = rooms.get_mut(meeting_id).and_then(|r| r.get_mut(peer_id)) {
                entry.participant.hand_raised = raised;
                return true;
            }
        }
        false
    }

    fn peer_display_name(&self, meeting_id: &str, peer_id: &str) -> Option<String> {
        self.rooms.lock().ok().and_then(|rooms| {
            rooms
                .get(meeting_id)?
                .get(peer_id)
                .map(|e| e.participant.display_name.clone())
        })
    }
}

/// Validates a meeting room identifier path segment (`1..=128` safe ASCII characters).
pub fn is_valid_meeting_id(meeting_id: &str) -> bool {
    let trimmed = meeting_id.trim();
    !trimmed.is_empty()
        && trimmed.len() <= 128
        && trimmed
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.'))
}

/// Handles a single authenticated `/ws/meeting/{meeting_id}` WebRTC signaling WebSocket lifecycle.
pub async fn handle_meeting_socket(
    socket: WebSocket,
    meeting_id: String,
    auth: AuthenticatedUser,
    hub: Arc<MeetingSignalingHub>,
) {
    let (mut ws_tx, mut ws_rx) = socket.split();
    let (peer_tx, mut peer_rx) = mpsc::channel::<String>(CLIENT_TX_CAPACITY);

    let writer = tokio::spawn(async move {
        while let Some(text) = peer_rx.recv().await {
            if ws_tx.send(Message::Text(text.into())).await.is_err() {
                break;
            }
        }
    });

    let mut active_peer_id: Option<String> = None;

    while let Some(Ok(msg)) = ws_rx.next().await {
        match msg {
            Message::Text(raw) => {
                match serde_json::from_str::<MeetingClientSignal>(raw.as_str()) {
                    Ok(MeetingClientSignal::Join {
                        display_name,
                        audio_enabled,
                        video_enabled,
                    }) => {
                        if active_peer_id.is_some() {
                            send_meeting_error(
                                &peer_tx,
                                "already_joined",
                                "peer already joined this meeting room",
                            )
                            .await;
                            continue;
                        }
                        let peer_id = format!("peer-{}", Uuid::new_v4());
                        let resolved_name = display_name
                            .as_deref()
                            .map(str::trim)
                            .filter(|s| !s.is_empty())
                            .map(|s| s.chars().take(64).collect::<String>())
                            .unwrap_or_else(|| auth.user.display_name.clone());

                        let participant = MeetingParticipant {
                            peer_id: peer_id.clone(),
                            user_id: auth.user.id.clone(),
                            display_name: resolved_name,
                            audio_enabled,
                            video_enabled,
                            screen_sharing: false,
                            hand_raised: false,
                            joined_at: Utc::now(),
                        };

                        let participants = hub.join_room(&meeting_id, participant, peer_tx.clone());
                        active_peer_id = Some(peer_id.clone());

                        if let Ok(joined_ack) = serde_json::to_string(&json!({
                            "type": "room_joined",
                            "meeting_id": meeting_id,
                            "peer_id": peer_id,
                            "participants": participants,
                        })) {
                            let _ = peer_tx.send(joined_ack).await;
                        }
                    }
                    Ok(MeetingClientSignal::Offer {
                        target_peer_id,
                        sdp,
                    }) => {
                        let Some(ref from_peer_id) = active_peer_id else {
                            send_meeting_error(
                                &peer_tx,
                                "not_joined",
                                "must send 'join' before relaying an SDP offer",
                            )
                            .await;
                            continue;
                        };
                        if sdp.is_empty() || sdp.len() > MAX_SDP_BYTES {
                            send_meeting_error(
                                &peer_tx,
                                "sdp_too_large",
                                &format!("SDP offer must be 1..={MAX_SDP_BYTES} bytes"),
                            )
                            .await;
                            continue;
                        }
                        let delivered = hub.send_to_peer(
                            &meeting_id,
                            &target_peer_id,
                            &json!({
                                "type": "offer",
                                "from_peer_id": from_peer_id,
                                "sdp": sdp,
                            }),
                        );
                        if !delivered {
                            send_meeting_error(
                            &peer_tx,
                            "peer_not_found",
                            &format!("target peer '{target_peer_id}' is not in meeting '{meeting_id}'"),
                        )
                        .await;
                        }
                    }
                    Ok(MeetingClientSignal::Answer {
                        target_peer_id,
                        sdp,
                    }) => {
                        let Some(ref from_peer_id) = active_peer_id else {
                            send_meeting_error(
                                &peer_tx,
                                "not_joined",
                                "must send 'join' before relaying an SDP answer",
                            )
                            .await;
                            continue;
                        };
                        if sdp.is_empty() || sdp.len() > MAX_SDP_BYTES {
                            send_meeting_error(
                                &peer_tx,
                                "sdp_too_large",
                                &format!("SDP answer must be 1..={MAX_SDP_BYTES} bytes"),
                            )
                            .await;
                            continue;
                        }
                        let delivered = hub.send_to_peer(
                            &meeting_id,
                            &target_peer_id,
                            &json!({
                                "type": "answer",
                                "from_peer_id": from_peer_id,
                                "sdp": sdp,
                            }),
                        );
                        if !delivered {
                            send_meeting_error(
                            &peer_tx,
                            "peer_not_found",
                            &format!("target peer '{target_peer_id}' is not in meeting '{meeting_id}'"),
                        )
                        .await;
                        }
                    }
                    Ok(MeetingClientSignal::IceCandidate {
                        target_peer_id,
                        candidate,
                        sdp_mid,
                        sdp_mline_index,
                    }) => {
                        let Some(ref from_peer_id) = active_peer_id else {
                            send_meeting_error(
                                &peer_tx,
                                "not_joined",
                                "must send 'join' before relaying ICE candidates",
                            )
                            .await;
                            continue;
                        };
                        if candidate.len() > MAX_ICE_CANDIDATE_BYTES {
                            send_meeting_error(
                                &peer_tx,
                                "ice_candidate_too_large",
                                &format!(
                                    "ICE candidate must be <= {MAX_ICE_CANDIDATE_BYTES} bytes"
                                ),
                            )
                            .await;
                            continue;
                        }
                        let delivered = hub.send_to_peer(
                            &meeting_id,
                            &target_peer_id,
                            &json!({
                                "type": "ice_candidate",
                                "from_peer_id": from_peer_id,
                                "candidate": candidate,
                                "sdp_mid": sdp_mid,
                                "sdp_mline_index": sdp_mline_index,
                            }),
                        );
                        if !delivered {
                            send_meeting_error(
                            &peer_tx,
                            "peer_not_found",
                            &format!("target peer '{target_peer_id}' is not in meeting '{meeting_id}'"),
                        )
                        .await;
                        }
                    }
                    Ok(MeetingClientSignal::MediaState {
                        audio_enabled,
                        video_enabled,
                        screen_sharing,
                    }) => {
                        let Some(ref peer_id) = active_peer_id else {
                            send_meeting_error(
                                &peer_tx,
                                "not_joined",
                                "must send 'join' before updating media state",
                            )
                            .await;
                            continue;
                        };
                        if hub.update_media_state(
                            &meeting_id,
                            peer_id,
                            audio_enabled,
                            video_enabled,
                            screen_sharing,
                        ) {
                            hub.broadcast_room(
                                &meeting_id,
                                None,
                                &json!({
                                    "type": "media_state",
                                    "peer_id": peer_id,
                                    "audio_enabled": audio_enabled,
                                    "video_enabled": video_enabled,
                                    "screen_sharing": screen_sharing,
                                }),
                            );
                        }
                    }
                    Ok(MeetingClientSignal::RaiseHand { raised }) => {
                        let Some(ref peer_id) = active_peer_id else {
                            send_meeting_error(
                                &peer_tx,
                                "not_joined",
                                "must send 'join' before toggling raise_hand",
                            )
                            .await;
                            continue;
                        };
                        if hub.update_hand_raised(&meeting_id, peer_id, raised) {
                            hub.broadcast_room(
                                &meeting_id,
                                None,
                                &json!({
                                    "type": "raise_hand",
                                    "peer_id": peer_id,
                                    "raised": raised,
                                }),
                            );
                        }
                    }
                    Ok(MeetingClientSignal::MeetingChat { body }) => {
                        let Some(ref peer_id) = active_peer_id else {
                            send_meeting_error(
                                &peer_tx,
                                "not_joined",
                                "must send 'join' before sending meeting_chat",
                            )
                            .await;
                            continue;
                        };
                        let trimmed = body.trim();
                        if trimmed.is_empty() || trimmed.len() > MAX_MEETING_CHAT_BYTES {
                            send_meeting_error(
                                &peer_tx,
                                "invalid_chat_body",
                                &format!(
                                    "meeting chat body must be 1..={MAX_MEETING_CHAT_BYTES} bytes"
                                ),
                            )
                            .await;
                            continue;
                        }
                        let display_name = hub
                            .peer_display_name(&meeting_id, peer_id)
                            .unwrap_or_else(|| auth.user.display_name.clone());
                        hub.broadcast_room(
                            &meeting_id,
                            None,
                            &json!({
                                "type": "meeting_chat",
                                "peer_id": peer_id,
                                "display_name": display_name,
                                "body": trimmed,
                                "timestamp": Utc::now(),
                            }),
                        );
                    }
                    Ok(MeetingClientSignal::Leave) => {
                        if let Some(peer_id) = active_peer_id.take() {
                            hub.leave_room(&meeting_id, &peer_id);
                        }
                        break;
                    }
                    Err(err) => {
                        send_meeting_error(
                            &peer_tx,
                            "invalid_signal",
                            &format!("invalid WebRTC signaling envelope: {err}"),
                        )
                        .await;
                    }
                }
            }
            Message::Close(_) => break,
            Message::Binary(_) | Message::Ping(_) | Message::Pong(_) => {}
        }
    }

    if let Some(peer_id) = active_peer_id {
        hub.leave_room(&meeting_id, &peer_id);
    }
    writer.abort();
}

async fn send_meeting_error(tx: &mpsc::Sender<String>, code: &str, message: &str) {
    if let Ok(text) = serde_json::to_string(&json!({
        "type": "error",
        "code": code,
        "message": message,
    })) {
        let _ = tx.send(text).await;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn meeting_id_validator_accepts_safe_ids_and_rejects_traversal() {
        assert!(is_valid_meeting_id("mtg-demo-1"));
        assert!(is_valid_meeting_id("MTG-482-915"));
        assert!(is_valid_meeting_id("room_301.sync"));

        assert!(!is_valid_meeting_id(""));
        assert!(!is_valid_meeting_id("   "));
        assert!(!is_valid_meeting_id("../escape"));
        assert!(!is_valid_meeting_id("bad/slash"));
        assert!(!is_valid_meeting_id(&"a".repeat(129)));
    }
}

//! Wire protocol envelopes matching `android-agent`'s `WireProtocol.kt` 1:1.
//!
//! All text WebSocket envelopes on `/ws/agent/{panel_id}` use JSON tagged by `"type"`,
//! while nested [`TelepaneEvent`] payloads are tagged by `"kind"`.

use std::collections::BTreeMap;
use std::fmt;

use serde::{Deserialize, Serialize};
use telepane_proto::{SystemActionKind, TouchPhase};

/// Current JSON wire protocol version shared between `workdeck-server` and `android-agent`.
pub const WIRE_PROTOCOL_VERSION: u32 = 1;

fn default_protocol_version() -> u32 {
    WIRE_PROTOCOL_VERSION
}

fn default_true() -> bool {
    true
}

fn default_battery_pct() -> i32 {
    -1
}

fn default_pressure() -> f32 {
    1.0
}

fn default_timeout_sec() -> u32 {
    60
}

fn default_heartbeat_interval_ms() -> i64 {
    15_000
}

fn default_actor() -> String {
    "system".to_string()
}

fn default_codec() -> String {
    "jpeg".to_string()
}

fn default_cast_stop_reason() -> String {
    "Presenter stopped casting".to_string()
}

fn default_session_close_reason() -> String {
    "Session closed by remote operator".to_string()
}

/// Runtime capabilities advertised by an Android conference panel agent.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AgentCapabilities {
    /// Whether Android Device Owner MDM is active (`dpm set-device-owner`).
    #[serde(default)]
    pub device_owner: bool,
    /// Whether `PanelAccessibilityService` is enabled for consent-first touch injection.
    #[serde(default)]
    pub accessibility: bool,
    /// Whether foreground `MediaProjection` screen capture is active.
    #[serde(default)]
    pub media_projection: bool,
    /// Whether the panel supports wireless cast receive mode.
    #[serde(default = "default_true")]
    pub cast_receiver: bool,
    /// Whether the optional native Rust `workdeck_android_core` library is loaded.
    #[serde(default)]
    pub native_rust_core: bool,
}

impl Default for AgentCapabilities {
    fn default() -> Self {
        Self {
            device_owner: false,
            accessibility: false,
            media_projection: false,
            cast_receiver: true,
            native_rust_core: false,
        }
    }
}

/// Telemetry reported by an Android conference panel agent.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PanelTelemetry {
    /// Battery percentage (`0..=100`, or `-1` when mains-powered / unknown).
    #[serde(default = "default_battery_pct")]
    pub battery_pct: i32,
    /// Whether AC/USB charging is active.
    #[serde(default)]
    pub is_charging: bool,
    /// Optional thermal sensor reading in degrees Celsius.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub temperature_c: Option<f64>,
    /// Whether a conference meeting is currently in progress.
    #[serde(default)]
    pub in_meeting: bool,
    /// Active 6-digit wireless casting code, if cast receiver mode is open.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub active_cast_code: Option<String>,
    /// Physical panel display width in pixels.
    #[serde(default)]
    pub display_width: u32,
    /// Physical panel display height in pixels.
    #[serde(default)]
    pub display_height: u32,
    /// Panel agent uptime in seconds.
    #[serde(default)]
    pub uptime_sec: u64,
}

impl Default for PanelTelemetry {
    fn default() -> Self {
        Self {
            battery_pct: -1,
            is_charging: false,
            temperature_c: None,
            in_meeting: false,
            active_cast_code: None,
            display_width: 0,
            display_height: 0,
            uptime_sec: 0,
        }
    }
}

/// Execution status returned by an Android panel agent for a dispatched action.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ActionStatus {
    /// Action executed cleanly.
    Succeeded,
    /// Action was denied by on-device allowlist or security policy.
    Denied,
    /// Action failed during execution.
    Failed,
    /// Action requires explicit human consent.
    RequiresConsent,
    /// Action is recognized but unsupported on the current device.
    Unsupported,
}

/// On-panel human consent outcome for a remote assistance session.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ConsentOutcome {
    /// Human operator explicitly approved the session on the panel.
    Approved,
    /// Human operator explicitly rejected the session on the panel.
    Rejected,
    /// Active session was revoked by the panel user.
    Revoked,
    /// Consent prompt expired without response.
    Expired,
}

/// Requested interactive session mode on a conference panel.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SessionMode {
    /// Full consent-first remote touch & system control.
    #[default]
    RemoteControl,
    /// View-only remote screen diagnostics.
    ScreenView,
    /// Wireless screen casting from a presenter to the panel.
    WirelessCast,
}

/// Lifecycle state of the panel's wireless cast receiver or screen sharing pipeline.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CastReceiverMode {
    /// Cast receiver is inactive.
    #[default]
    Idle,
    /// Cast receiver is open and displaying a 6-digit pairing code.
    ReceiverReady,
    /// Panel is actively displaying incoming presenter frames.
    Receiving,
    /// Panel is sharing its screen outbound to a remote console.
    Sharing,
    /// Casting session was stopped.
    Stopped,
}

/// Normalized touch lifecycle phase on the agent JSON wire protocol.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TouchAction {
    /// Pointer down contact.
    Down,
    /// Pointer move while held.
    Move,
    /// Pointer lifted cleanly.
    Up,
    /// Pointer gesture cancelled.
    Cancel,
}

impl TouchAction {
    /// Converts this wire touch action into a [`telepane_proto::TouchPhase`].
    pub const fn to_telepane_phase(self) -> TouchPhase {
        match self {
            Self::Down => TouchPhase::Down,
            Self::Move => TouchPhase::Move,
            Self::Up => TouchPhase::Up,
            Self::Cancel => TouchPhase::Cancel,
        }
    }
}

/// High-level Android conference panel hardware/navigation action.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WireSystemAction {
    /// Return to Android home screen.
    Home,
    /// Trigger system back navigation.
    Back,
    /// Open recent applications overview.
    Recents,
    /// Toggle display power state.
    PowerToggle,
    /// Increase panel volume.
    VolumeUp,
    /// Decrease panel volume.
    VolumeDown,
    /// Toggle audio mute.
    VolumeMute,
    /// Wake the panel display.
    WakeScreen,
    /// Switch HDMI / display input source.
    SwitchInputSource,
}

impl WireSystemAction {
    /// Converts this wire system action into a [`telepane_proto::SystemActionKind`].
    pub const fn to_telepane_action(self) -> SystemActionKind {
        match self {
            Self::Home => SystemActionKind::Home,
            Self::Back => SystemActionKind::Back,
            Self::Recents => SystemActionKind::Recents,
            Self::PowerToggle => SystemActionKind::PowerToggle,
            Self::VolumeUp => SystemActionKind::VolumeUp,
            Self::VolumeDown => SystemActionKind::VolumeDown,
            Self::VolumeMute => SystemActionKind::VolumeMute,
            Self::WakeScreen => SystemActionKind::WakeScreen,
            Self::SwitchInputSource => SystemActionKind::SwitchInputSource,
        }
    }
}

/// Control event carried inside [`ServerToAgent::TelepaneControl`], tagged by `"kind"`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum TelepaneEvent {
    /// Normalized multi-touch gesture event.
    TouchEvent {
        /// Touch lifecycle action.
        action: TouchAction,
        /// Multi-touch pointer identifier.
        #[serde(default)]
        pointer_id: i32,
        /// Normalized horizontal coordinate in `[0.0, 1.0]`.
        x_norm: f32,
        /// Normalized vertical coordinate in `[0.0, 1.0]`.
        y_norm: f32,
        /// Normalized contact pressure in `[0.0, 1.0]`.
        #[serde(default = "default_pressure")]
        pressure: f32,
        /// Sender monotonic or epoch timestamp in milliseconds.
        #[serde(default)]
        timestamp_ms: i64,
    },
    /// Android navigation or hardware system action.
    SystemAction {
        /// Action to execute.
        action: WireSystemAction,
    },
    /// UTF-8 text injection payload.
    TextSequence {
        /// Text string to enter.
        text: String,
    },
    /// Clipboard synchronization payload.
    ClipboardText {
        /// Clipboard text.
        text: String,
    },
    /// Explicit remote session closure.
    SessionClose {
        /// Human-readable closure reason.
        #[serde(default = "default_session_close_reason")]
        reason: String,
    },
    /// Session liveness keepalive probe.
    KeepAlive {
        /// Sender timestamp in milliseconds.
        #[serde(default)]
        timestamp_ms: i64,
    },
}

/// Messages sent from the Android panel agent to `workdeck-server` over `/ws/agent/{panel_id}`.
#[derive(Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum AgentToServer {
    /// First-frame registration envelope authenticating the panel agent without URL query tokens.
    AgentHello {
        /// Wire protocol version.
        #[serde(default = "default_protocol_version")]
        protocol_version: u32,
        /// Unique panel identifier (e.g. `"panel-room-301"`).
        panel_id: String,
        /// Canonical Workgraph URI (e.g. `"workgraph://endpoint/panel-room-301"`).
        endpoint_uri: String,
        /// Conference room display name.
        room_name: String,
        /// Hardware model reported by Android `Build.MODEL`.
        model: String,
        /// Hardware manufacturer reported by Android `Build.MANUFACTURER`.
        manufacturer: String,
        /// Android SDK API level (`Build.VERSION.SDK_INT`).
        android_api_level: u32,
        /// Installed agent semantic version name.
        app_version: String,
        /// Installed Android monotonic `versionCode`.
        version_code: u64,
        /// Optional enrollment token (redacted in `Debug` output).
        #[serde(default, skip_serializing_if = "Option::is_none")]
        auth_token: Option<String>,
        /// Active agent capabilities.
        capabilities: AgentCapabilities,
        /// Current panel telemetry snapshot.
        telemetry: PanelTelemetry,
    },
    /// Periodic liveness and telemetry heartbeat.
    Heartbeat {
        /// Panel identifier.
        panel_id: String,
        /// Agent clock timestamp in epoch milliseconds.
        timestamp_ms: i64,
        /// Current agent capabilities.
        capabilities: AgentCapabilities,
        /// Current telemetry snapshot.
        telemetry: PanelTelemetry,
        /// Active consented remote session identifier, if any.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        active_session_id: Option<String>,
    },
    /// Structured execution outcome for a [`ServerToAgent::ActionRequest`].
    ActionResult {
        /// Correlation ID matching `ActionRequest::action_id`.
        action_id: String,
        /// Allowlisted action name executed on the panel.
        command: String,
        /// Structured execution outcome.
        status: ActionStatus,
        /// Machine-readable result code.
        code: String,
        /// Human-readable result summary.
        message: String,
        /// Optional key/value diagnostic details.
        #[serde(default)]
        details: BTreeMap<String, String>,
        /// Completion timestamp in epoch milliseconds.
        completed_at_ms: i64,
    },
    /// On-panel human consent decision for an incoming remote session prompt.
    ConsentDecision {
        /// Remote session identifier.
        session_id: String,
        /// Consent prompt request identifier.
        request_id: String,
        /// Human decision outcome.
        decision: ConsentOutcome,
        /// Human-readable reason.
        reason: String,
        /// Decision timestamp in epoch milliseconds.
        decided_at_ms: i64,
        /// Optional session expiry timestamp in epoch milliseconds.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        expires_at_ms: Option<i64>,
    },
    /// Wireless cast receiver state update from the panel.
    CastState {
        /// Current receiver mode.
        mode: CastReceiverMode,
        /// Active 6-digit cast code, if any.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        cast_code: Option<String>,
        /// Conference room name displayed on the cast receiver screen.
        room_name: String,
        /// Active cast session identifier, if receiving.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        session_id: Option<String>,
        /// Active presenter display name, if receiving.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        presenter_name: Option<String>,
    },
    /// Session status notification (e.g., `revoked`, `closed`, `blocked_no_consent`).
    SessionStatus {
        /// Remote session identifier.
        session_id: String,
        /// Short machine-readable state token.
        state: String,
        /// Human-readable detail message.
        detail: String,
    },
    /// Response to [`ServerToAgent::Ping`].
    Pong {
        /// Echoed nonce string.
        nonce: String,
        /// Agent timestamp in epoch milliseconds.
        timestamp_ms: i64,
    },
}

impl fmt::Debug for AgentToServer {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::AgentHello {
                protocol_version,
                panel_id,
                endpoint_uri,
                room_name,
                model,
                manufacturer,
                android_api_level,
                app_version,
                version_code,
                auth_token,
                capabilities,
                telemetry,
            } => f
                .debug_struct("AgentHello")
                .field("protocol_version", protocol_version)
                .field("panel_id", panel_id)
                .field("endpoint_uri", endpoint_uri)
                .field("room_name", room_name)
                .field("model", model)
                .field("manufacturer", manufacturer)
                .field("android_api_level", android_api_level)
                .field("app_version", app_version)
                .field("version_code", version_code)
                .field("auth_token", &auth_token.as_ref().map(|_| "[REDACTED]"))
                .field("capabilities", capabilities)
                .field("telemetry", telemetry)
                .finish(),
            Self::Heartbeat {
                panel_id,
                timestamp_ms,
                capabilities,
                telemetry,
                active_session_id,
            } => f
                .debug_struct("Heartbeat")
                .field("panel_id", panel_id)
                .field("timestamp_ms", timestamp_ms)
                .field("capabilities", capabilities)
                .field("telemetry", telemetry)
                .field("active_session_id", active_session_id)
                .finish(),
            Self::ActionResult {
                action_id,
                command,
                status,
                code,
                message,
                details,
                completed_at_ms,
            } => f
                .debug_struct("ActionResult")
                .field("action_id", action_id)
                .field("command", command)
                .field("status", status)
                .field("code", code)
                .field("message", message)
                .field("details", details)
                .field("completed_at_ms", completed_at_ms)
                .finish(),
            Self::ConsentDecision {
                session_id,
                request_id,
                decision,
                reason,
                decided_at_ms,
                expires_at_ms,
            } => f
                .debug_struct("ConsentDecision")
                .field("session_id", session_id)
                .field("request_id", request_id)
                .field("decision", decision)
                .field("reason", reason)
                .field("decided_at_ms", decided_at_ms)
                .field("expires_at_ms", expires_at_ms)
                .finish(),
            Self::CastState {
                mode,
                cast_code,
                room_name,
                session_id,
                presenter_name,
            } => f
                .debug_struct("CastState")
                .field("mode", mode)
                .field("cast_code", cast_code)
                .field("room_name", room_name)
                .field("session_id", session_id)
                .field("presenter_name", presenter_name)
                .finish(),
            Self::SessionStatus {
                session_id,
                state,
                detail,
            } => f
                .debug_struct("SessionStatus")
                .field("session_id", session_id)
                .field("state", state)
                .field("detail", detail)
                .finish(),
            Self::Pong {
                nonce,
                timestamp_ms,
            } => f
                .debug_struct("Pong")
                .field("nonce", nonce)
                .field("timestamp_ms", timestamp_ms)
                .finish(),
        }
    }
}

/// Messages sent from `workdeck-server` to the Android panel agent over `/ws/agent/{panel_id}`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum ServerToAgent {
    /// Registration acknowledgement replying to [`AgentToServer::AgentHello`].
    HelloAck {
        /// Whether the server accepted panel registration.
        accepted: bool,
        /// Registered panel identifier.
        panel_id: String,
        /// Server epoch time in milliseconds.
        server_time_ms: i64,
        /// Recommended heartbeat cadence in milliseconds.
        #[serde(default = "default_heartbeat_interval_ms")]
        heartbeat_interval_ms: i64,
        /// Optional pinned Ed25519 OTA public key hex (bootstrapped on TLS endpoints).
        #[serde(default, skip_serializing_if = "Option::is_none")]
        trusted_ota_public_key_hex: Option<String>,
        /// Optional pinned APK signing certificate SHA-256 hex.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        pinned_apk_cert_sha256: Option<String>,
        /// Optional rejection reason when `accepted == false`.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        reason: Option<String>,
    },
    /// Allowlisted Cordon action dispatched to the panel agent.
    ActionRequest {
        /// Unique correlation identifier echoed in [`AgentToServer::ActionResult`].
        action_id: String,
        /// Allowlisted action name (e.g. `panel.health.inspect`).
        command: String,
        /// Authenticated operator or agent actor label.
        #[serde(default = "default_actor")]
        actor: String,
        /// Stringified action arguments.
        #[serde(default)]
        args: BTreeMap<String, String>,
        /// Dispatch timestamp in epoch milliseconds.
        #[serde(default)]
        requested_at_ms: i64,
    },
    /// Consent prompt displayed on the conference panel before enabling remote control.
    ConsentPrompt {
        /// Remote session identifier.
        session_id: String,
        /// Consent prompt correlation identifier.
        request_id: String,
        /// Requested session mode.
        #[serde(default)]
        mode: SessionMode,
        /// Human-readable name of the requesting operator.
        requester_name: String,
        /// Canonical identity of the requesting operator.
        requester_id: String,
        /// Operator-provided reason shown on the panel dialog.
        reason: String,
        /// Capabilities requested for the session.
        #[serde(default)]
        capabilities_requested: Vec<String>,
        /// Prompt timeout in seconds.
        #[serde(default = "default_timeout_sec")]
        timeout_sec: u32,
        /// Prompt creation timestamp in epoch milliseconds.
        #[serde(default)]
        issued_at_ms: i64,
        /// Optional Ed25519 signature hex over the prompt metadata.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        signature_hex: Option<String>,
    },
    /// Remote Telepane input/control event targeting an approved session.
    TelepaneControl {
        /// Active approved remote session identifier.
        session_id: String,
        /// Nested Telepane control event tagged by `"kind"`.
        event: TelepaneEvent,
    },
    /// Starts an incoming wireless cast presentation on the panel receiver.
    CastSessionStart {
        /// Cast session identifier.
        session_id: String,
        /// 6-digit pairing code verified by the panel receiver.
        cast_code: String,
        /// Presenter display name shown on the panel banner.
        presenter_name: String,
        /// Video codec (`"jpeg"`, `"h264"`, or `"vp8"`).
        #[serde(default = "default_codec")]
        codec: String,
    },
    /// Stops an active wireless cast presentation.
    CastSessionStop {
        /// Cast session identifier to stop.
        session_id: String,
        /// Human-readable stop reason.
        #[serde(default = "default_cast_stop_reason")]
        reason: String,
    },
    /// Application-level ping probe.
    Ping {
        /// Opaque nonce echoed in [`AgentToServer::Pong`].
        nonce: String,
        /// Server timestamp in epoch milliseconds.
        #[serde(default)]
        timestamp_ms: i64,
    },
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wire_envelopes_match_android_agent_json_tags() -> Result<(), Box<dyn std::error::Error>> {
        let hello = AgentToServer::AgentHello {
            protocol_version: WIRE_PROTOCOL_VERSION,
            panel_id: "panel-room-301".into(),
            endpoint_uri: "workgraph://endpoint/panel-room-301".into(),
            room_name: "Conference Room 301".into(),
            model: "Panel-65".into(),
            manufacturer: "Workdeck".into(),
            android_api_level: 34,
            app_version: "2.0.0".into(),
            version_code: 200,
            auth_token: Some("secret-enrollment-token".into()),
            capabilities: AgentCapabilities::default(),
            telemetry: PanelTelemetry::default(),
        };
        let dbg = format!("{hello:?}");
        assert!(dbg.contains("[REDACTED]"));
        assert!(!dbg.contains("secret-enrollment-token"));

        let json = serde_json::to_string(&hello)?;
        assert!(json.contains("\"type\":\"agent_hello\""));
        let parsed: AgentToServer = serde_json::from_str(&json)?;
        assert_eq!(parsed, hello);

        let ctrl = ServerToAgent::TelepaneControl {
            session_id: "sess-1".into(),
            event: TelepaneEvent::TouchEvent {
                action: TouchAction::Down,
                pointer_id: 0,
                x_norm: 0.5,
                y_norm: 0.25,
                pressure: 1.0,
                timestamp_ms: 1_700_000_000_000,
            },
        };
        let ctrl_json = serde_json::to_string(&ctrl)?;
        assert!(ctrl_json.contains("\"type\":\"telepane_control\""));
        assert!(ctrl_json.contains("\"kind\":\"touch_event\""));
        assert!(ctrl_json.contains("\"action\":\"down\""));
        let ctrl_parsed: ServerToAgent = serde_json::from_str(&ctrl_json)?;
        assert_eq!(ctrl_parsed, ctrl);
        Ok(())
    }
}

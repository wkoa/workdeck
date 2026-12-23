//! Android conference panel fleet records, live panel state, and the clean-room
//! in-memory [`SimulatedAndroidPanel`] backed by `telepane-session` + `telepane-input`.

use chrono::{DateTime, Utc};
use rand::RngCore;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use telepane_input::{DesktopContextGuard, InputError, InputInjector, SafeInputDispatcher};
use telepane_proto::{
    encode_video_frame, ButtonState, ConsentMode, ControlMessage, DesktopContext,
    DisplayDescriptor, DisplayRotation, EncodedVideoFrame, KeyMode, KeyState, MouseButton,
    SessionNegotiation, SessionRole, SystemActionKind, TouchPhase, VideoCodec, PROTOCOL_VERSION,
};
use telepane_session::{HostEvent, HostPolicy, HostSession, SessionPhase};
use workgraph_schema::{EntityKind, EntityRef};

use crate::agent_wire::{AgentCapabilities, CastReceiverMode, PanelTelemetry};
use crate::error::WorkdeckError;
use crate::ota::{demo_split_policy, DEMO_ANDROID_CHANNEL, DEMO_ANDROID_PACKAGE};
use crate::workspace::DEMO_PANEL_ID;

/// Clean-room minimal valid baseline 1x1 JFIF JPEG payload (ITU-T T.81, 159 bytes)
/// used by the simulated panel's canonical `TPVF` binary frame generator so web and
/// Android decoders can decode frames without external codec dependencies.
pub const MINIMAL_VALID_JPEG: &[u8] = &[
    0xFF, 0xD8, // SOI
    0xFF, 0xE0, 0x00, 0x10, // APP0 length 16
    0x4A, 0x46, 0x49, 0x46, 0x00, // "JFIF\0"
    0x01, 0x01, 0x00, 0x00, 0x01, 0x00, 0x01, 0x00, 0x00, // JFIF header
    0xFF, 0xDB, 0x00, 0x43, 0x00, // DQT id=0, 64 quantization values
    0x08, 0x08, 0x08, 0x08, 0x08, 0x08, 0x08, 0x08, 0x08, 0x08, 0x08, 0x08, 0x08, 0x08, 0x08, 0x08,
    0x08, 0x08, 0x08, 0x08, 0x08, 0x08, 0x08, 0x08, 0x08, 0x08, 0x08, 0x08, 0x08, 0x08, 0x08, 0x08,
    0x08, 0x08, 0x08, 0x08, 0x08, 0x08, 0x08, 0x08, 0x08, 0x08, 0x08, 0x08, 0x08, 0x08, 0x08, 0x08,
    0x08, 0x08, 0x08, 0x08, 0x08, 0x08, 0x08, 0x08, 0x08, 0x08, 0x08, 0x08, 0x08, 0x08, 0x08, 0x08,
    0xFF, 0xC0, 0x00, 0x0B, 0x08, 0x00, 0x01, 0x00, 0x01, 0x01, 0x01, 0x11, 0x00, // SOF0 1x1
    0xFF, 0xC4, 0x00, 0x14, 0x00, // DHT DC table 0
    0x01, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
    0x00, // DC symbol 0
    0xFF, 0xC4, 0x00, 0x14, 0x10, // DHT AC table 0
    0x01, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
    0x00, // AC EOB symbol 0
    0xFF, 0xDA, 0x00, 0x08, 0x01, 0x01, 0x00, 0x00, 0x3F, 0x00, // SOS
    0x3F, // encoded scan byte
    0xFF, 0xD9, // EOI
];

/// Canonical fleet metadata record for a managed Android conference panel.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PanelRecord {
    /// Stable panel identifier (e.g., `"panel-room-301"`).
    pub panel_id: String,
    /// Canonical `workgraph://endpoint/<panel_id>` reference.
    pub endpoint_ref: EntityRef,
    /// Human-readable conference room name.
    pub room_name: String,
    /// Hardware device model.
    pub model: String,
    /// Hardware device manufacturer.
    pub manufacturer: String,
    /// Android SDK API level (`Build.VERSION.SDK_INT`).
    pub android_api_level: u32,
    /// Installed semantic version string.
    pub app_version: String,
    /// Installed monotonic Android `versionCode`.
    pub version_code: u64,
    /// Whether the panel is currently connected / reachable.
    pub online: bool,
    /// Whether this panel is backed by the in-process `--demo` simulator.
    pub simulated: bool,
    /// Advertised panel capabilities.
    pub capabilities: AgentCapabilities,
    /// Latest reported panel telemetry.
    pub telemetry: PanelTelemetry,
    /// Current wireless casting receiver or sharing mode.
    pub cast_mode: CastReceiverMode,
    /// Active 6-digit wireless casting code, if receiver mode is active.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cast_code: Option<String>,
    /// Whether an explicit on-panel remote control consent session is currently active.
    pub consent_active: bool,
    /// Last UTC timestamp when telemetry or status was observed.
    pub last_seen: DateTime<Utc>,
}

/// Recorded touch contact rendered on the simulated conference panel canvas.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SimulatedTouchPoint {
    /// Multi-touch pointer identifier.
    pub pointer_id: u32,
    /// Touch phase (`down`, `move`, `up`, `cancel`).
    pub phase: TouchPhase,
    /// Clamped horizontal pixel coordinate (`0..1280`).
    pub x: u32,
    /// Clamped vertical pixel coordinate (`0..720`).
    pub y: u32,
    /// Normalized contact pressure.
    pub pressure: f32,
}

/// Summary of the most recent binary cast frame received by the simulated panel.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CastFrameMeta {
    /// Frame sequence number.
    pub sequence: u64,
    /// Encoded frame width in pixels.
    pub width: u32,
    /// Encoded frame height in pixels.
    pub height: u32,
    /// Codec label (`"h264"`, `"vp8"`, or `"jpeg"`).
    pub codec: String,
    /// Raw encoded payload byte size.
    pub payload_bytes: usize,
}

/// JSON-serializable screen state snapshot streamed to the Web console canvas.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SimulatedScreenSnapshot {
    /// Target panel identifier.
    pub panel_id: String,
    /// Conference room name.
    pub room_name: String,
    /// Simulated display width in pixels (`1280`).
    pub width: u32,
    /// Simulated display height in pixels (`720`).
    pub height: u32,
    /// Current active screen or app view on the panel.
    pub active_view: String,
    /// Current Telepane session phase (`awaiting_negotiation`, `awaiting_consent`, `active`, `closed`).
    pub session_phase: String,
    /// Whether remote touch control consent is currently approved.
    pub consent_active: bool,
    /// Active wireless cast mode.
    pub cast_mode: CastReceiverMode,
    /// Active 6-digit pairing code, if cast receiver is open.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cast_code: Option<String>,
    /// Active wireless cast presenter name, if receiving.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub presenter_name: Option<String>,
    /// Total incoming cast `TPVF` frames received in this session.
    pub received_cast_frames: u64,
    /// Metadata of the latest received cast frame, if any.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_received_frame: Option<CastFrameMeta>,
    /// Most recent injected touch event, if any.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_touch: Option<SimulatedTouchPoint>,
    /// Number of currently held touch pointers tracked by `SafeInputDispatcher`.
    pub active_touch_count: usize,
    /// Most recent system navigation action, if any.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_system_action: Option<String>,
    /// Last text entered via `TextSequence`.
    pub typed_text: String,
    /// Current simulated cache usage in bytes.
    pub cache_bytes: u64,
    /// Current app version and monotonic `versionCode`.
    pub app_version: String,
    /// Current monotonic Android `versionCode`.
    pub version_code: u64,
    /// Monotonic frame sequence counter.
    pub frame_sequence: u64,
    /// UTC timestamp when this snapshot was rendered.
    pub updated_at: DateTime<Utc>,
}

#[derive(Debug, Default)]
struct SimDesktopGuard;

impl DesktopContextGuard for SimDesktopGuard {
    fn ensure_active_desktop(&mut self) -> Result<DesktopContext, InputError> {
        Ok(DesktopContext::UserDesktop)
    }
}

#[derive(Debug, Default)]
struct SimPanelInjector {
    last_touch: Option<SimulatedTouchPoint>,
    last_system_action: Option<SystemActionKind>,
    typed_text: String,
    cancelled_touches: Vec<u32>,
}

impl InputInjector for SimPanelInjector {
    fn inject_pointer_move(
        &mut self,
        _display_id: u32,
        _x: u32,
        _y: u32,
    ) -> Result<(), InputError> {
        Ok(())
    }

    fn inject_pointer_button(
        &mut self,
        _button: MouseButton,
        _state: ButtonState,
    ) -> Result<(), InputError> {
        Ok(())
    }

    fn inject_key(
        &mut self,
        _code: u32,
        _mode: KeyMode,
        _state: KeyState,
    ) -> Result<(), InputError> {
        Ok(())
    }

    fn inject_text_sequence(&mut self, text: &str) -> Result<(), InputError> {
        self.typed_text.push_str(text);
        if self.typed_text.len() > 256 {
            let start = self.typed_text.len().saturating_sub(256);
            self.typed_text = self.typed_text[start..].to_string();
        }
        Ok(())
    }

    fn release_all_modifiers(&mut self) -> Result<(), InputError> {
        Ok(())
    }

    fn inject_touch(
        &mut self,
        _display_id: u32,
        pointer_id: u32,
        phase: TouchPhase,
        x: u32,
        y: u32,
        pressure: f32,
    ) -> Result<(), InputError> {
        if phase == TouchPhase::Cancel {
            self.cancelled_touches.push(pointer_id);
        }
        self.last_touch = Some(SimulatedTouchPoint {
            pointer_id,
            phase,
            x,
            y,
            pressure,
        });
        Ok(())
    }

    fn inject_system_action(&mut self, action: SystemActionKind) -> Result<(), InputError> {
        self.last_system_action = Some(action);
        Ok(())
    }
}

/// Clean-room in-memory Android conference panel simulator (`panel-room-301`, 1280x720)
/// enforcing real `telepane-session::HostSession` + `SafeInputDispatcher` invariants.
#[derive(Debug)]
pub struct SimulatedAndroidPanel {
    record: PanelRecord,
    host_session: HostSession<SimDesktopGuard, SimPanelInjector>,
    active_session_id: Option<String>,
    cache_bytes: u64,
    active_view: String,
    presenter_name: Option<String>,
    received_cast_frames: u64,
    last_received_frame: Option<CastFrameMeta>,
    frame_sequence: u64,
    restart_count: u32,
    reboot_count: u32,
}

impl SimulatedAndroidPanel {
    /// Creates the pre-provisioned demo panel (`panel-room-301`, 1280x720, Device Owner +
    /// Accessibility + MediaProjection + Cast Receiver active).
    pub fn new_demo() -> Result<Self, WorkdeckError> {
        let now = Utc::now();
        let now_ms = current_epoch_ms();
        let endpoint_ref = EntityRef::new(EntityKind::Endpoint, DEMO_PANEL_ID)?;
        let capabilities = AgentCapabilities {
            device_owner: true,
            accessibility: true,
            media_projection: true,
            cast_receiver: true,
            native_rust_core: true,
        };
        let telemetry = PanelTelemetry {
            battery_pct: 100,
            is_charging: true,
            temperature_c: Some(36.4),
            in_meeting: false,
            active_cast_code: None,
            display_width: 1280,
            display_height: 720,
            uptime_sec: 14_820,
        };
        let record = PanelRecord {
            panel_id: DEMO_PANEL_ID.to_string(),
            endpoint_ref,
            room_name: "Conference Room 301".into(),
            model: "Workdeck Panel 65-Sim".into(),
            manufacturer: "Workdeck Open Hardware".into(),
            android_api_level: 34,
            app_version: "2.0.0".into(),
            version_code: 200,
            online: true,
            simulated: true,
            capabilities,
            telemetry,
            cast_mode: CastReceiverMode::Idle,
            cast_code: None,
            consent_active: false,
            last_seen: now,
        };

        let host_session = build_host_session(now_ms)?;

        Ok(Self {
            record,
            host_session,
            active_session_id: None,
            cache_bytes: 48_234_496,
            active_view: "Room Dashboard".into(),
            presenter_name: None,
            received_cast_frames: 0,
            last_received_frame: None,
            frame_sequence: 0,
            restart_count: 0,
            reboot_count: 0,
        })
    }

    /// Returns an up-to-date [`PanelRecord`] snapshot.
    pub fn record(&self) -> PanelRecord {
        let mut rec = self.record.clone();
        rec.consent_active = matches!(self.host_session.phase(), SessionPhase::Active);
        rec.telemetry.active_cast_code = rec.cast_code.clone();
        rec
    }

    /// Returns a JSON-serializable [`SimulatedScreenSnapshot`] for the Web console canvas.
    pub fn screen_snapshot(&self) -> SimulatedScreenSnapshot {
        let injector = self.host_session.dispatcher().injector();
        let phase_label = match self.host_session.phase() {
            SessionPhase::AwaitingNegotiation => "awaiting_negotiation",
            SessionPhase::AwaitingConsent => "awaiting_consent",
            SessionPhase::Active => "active",
            SessionPhase::Closed { .. } => "closed",
        };
        SimulatedScreenSnapshot {
            panel_id: self.record.panel_id.clone(),
            room_name: self.record.room_name.clone(),
            width: self.record.telemetry.display_width,
            height: self.record.telemetry.display_height,
            active_view: self.active_view.clone(),
            session_phase: phase_label.to_string(),
            consent_active: matches!(self.host_session.phase(), SessionPhase::Active),
            cast_mode: self.record.cast_mode,
            cast_code: self.record.cast_code.clone(),
            presenter_name: self.presenter_name.clone(),
            received_cast_frames: self.received_cast_frames,
            last_received_frame: self.last_received_frame.clone(),
            last_touch: injector.last_touch.clone(),
            active_touch_count: self.host_session.dispatcher().active_touch_count(),
            last_system_action: injector
                .last_system_action
                .map(|a| format!("{a:?}").to_lowercase()),
            typed_text: injector.typed_text.clone(),
            cache_bytes: self.cache_bytes,
            app_version: self.record.app_version.clone(),
            version_code: self.record.version_code,
            frame_sequence: self.frame_sequence,
            updated_at: Utc::now(),
        }
    }

    /// Collects read-only health telemetry (`panel.health.inspect`).
    pub fn inspect_health(&self) -> Value {
        json!({
            "panel_id": self.record.panel_id,
            "endpoint_uri": self.record.endpoint_ref.to_uri(),
            "room_name": self.record.room_name,
            "simulated": true,
            "online": self.record.online,
            "model": self.record.model,
            "android_api_level": self.record.android_api_level,
            "app_version": self.record.app_version,
            "version_code": self.record.version_code,
            "capabilities": self.record.capabilities,
            "telemetry": self.record.telemetry,
            "cache_bytes": self.cache_bytes,
            "active_view": self.active_view,
            "restart_count": self.restart_count,
            "reboot_count": self.reboot_count,
        })
    }

    /// Diagnoses wireless casting receiver readiness and split-tunnel policy (`panel.casting.diagnose`).
    pub fn diagnose_casting(&self) -> Value {
        let policy_summary = demo_split_policy()
            .map(|p| {
                json!({
                    "probe_host": p.probe_host,
                    "probe_port": p.probe_port,
                    "allowed_prefixes": p.allowed_prefixes.iter().map(ToString::to_string).collect::<Vec<_>>(),
                    "tunnel_pool": p.tunnel_pool.to_string(),
                })
            })
            .unwrap_or_else(|_| json!({ "status": "unavailable" }));

        json!({
            "panel_id": self.record.panel_id,
            "cast_receiver_supported": self.record.capabilities.cast_receiver,
            "media_projection_ready": self.record.capabilities.media_projection,
            "cast_mode": self.record.cast_mode,
            "cast_code": self.record.cast_code,
            "presenter_name": self.presenter_name,
            "received_cast_frames": self.received_cast_frames,
            "codecs": ["jpeg", "h264_mediacodec", "vp8_mediacodec"],
            "split_policy": policy_summary,
        })
    }

    /// Clears reversible panel cache (`panel.cache.clear`).
    pub fn clear_cache(&mut self) -> Value {
        let freed = self.cache_bytes;
        self.cache_bytes = 0;
        self.record.last_seen = Utc::now();
        json!({
            "panel_id": self.record.panel_id,
            "status": "cleared",
            "freed_bytes": freed,
            "remaining_cache_bytes": self.cache_bytes,
        })
    }

    /// Restarts the simulated conference panel app (`panel.app.restart`).
    pub fn restart_app(&mut self) -> Value {
        self.restart_count = self.restart_count.saturating_add(1);
        self.active_view = "Room Dashboard (Restarted)".into();
        self.record.last_seen = Utc::now();
        json!({
            "panel_id": self.record.panel_id,
            "status": "restarted",
            "restart_count": self.restart_count,
            "active_view": self.active_view,
        })
    }

    /// Applies a verified Android APK OTA upgrade (`panel.ota.install`), requiring Device Owner.
    pub fn apply_ota_upgrade(
        &mut self,
        version: &str,
        version_code: u64,
    ) -> Result<Value, WorkdeckError> {
        if !self.record.capabilities.device_owner {
            return Err(WorkdeckError::Forbidden(
                "silent OTA install requires active Android Device Owner MDM".into(),
            ));
        }
        let prev_version = self.record.app_version.clone();
        let prev_code = self.record.version_code;
        self.record.app_version = version.to_string();
        self.record.version_code = version_code;
        self.record.last_seen = Utc::now();
        Ok(json!({
            "panel_id": self.record.panel_id,
            "package_name": DEMO_ANDROID_PACKAGE,
            "channel": DEMO_ANDROID_CHANNEL,
            "status": "installed",
            "previous_version": prev_version,
            "previous_version_code": prev_code,
            "new_version": self.record.app_version,
            "new_version_code": self.record.version_code,
            "device_owner": true,
        }))
    }

    /// Executes a safe Device Owner reboot (`panel.device.reboot`).
    pub fn reboot_device(&mut self, reason: &str) -> Result<Value, WorkdeckError> {
        if !self.record.capabilities.device_owner {
            return Err(WorkdeckError::Forbidden(
                "remote panel reboot requires active Android Device Owner MDM".into(),
            ));
        }
        self.reboot_count = self.reboot_count.saturating_add(1);
        self.record.telemetry.uptime_sec = 1;
        self.record.cast_mode = CastReceiverMode::Idle;
        self.record.cast_code = None;
        self.presenter_name = None;
        self.active_view = "Room Dashboard (Post-Reboot)".into();
        self.record.last_seen = Utc::now();
        Ok(json!({
            "panel_id": self.record.panel_id,
            "status": "reboot_initiated",
            "reason": reason,
            "reboot_count": self.reboot_count,
            "device_owner": true,
        }))
    }

    /// Activates wireless cast receiver mode and mints a fresh 6-digit pairing code.
    pub fn start_cast_receiver(&mut self, presenter_name: Option<String>) -> Value {
        let code = generate_six_digit_cast_code();
        self.record.cast_code = Some(code.clone());
        self.record.telemetry.active_cast_code = Some(code.clone());
        self.presenter_name = presenter_name.clone();
        self.record.cast_mode = if presenter_name.is_some() {
            CastReceiverMode::Receiving
        } else {
            CastReceiverMode::ReceiverReady
        };
        self.active_view = format!("Wireless Cast Receiver ({code})");
        self.record.last_seen = Utc::now();
        json!({
            "panel_id": self.record.panel_id,
            "room_name": self.record.room_name,
            "cast_mode": self.record.cast_mode,
            "cast_code": code,
            "presenter_name": presenter_name,
        })
    }

    /// Stops wireless cast receiver mode and clears active presenter metadata.
    pub fn stop_cast_receiver(&mut self) -> Value {
        let prev_code = self.record.cast_code.take();
        self.record.telemetry.active_cast_code = None;
        self.record.cast_mode = CastReceiverMode::Stopped;
        self.presenter_name = None;
        self.active_view = "Room Dashboard".into();
        self.record.last_seen = Utc::now();
        json!({
            "panel_id": self.record.panel_id,
            "cast_mode": self.record.cast_mode,
            "previous_cast_code": prev_code,
        })
    }

    /// Accepts an incoming validated binary `TPVF` frame during wireless casting.
    pub fn receive_cast_frame(
        &mut self,
        frame: &EncodedVideoFrame,
    ) -> Result<SimulatedScreenSnapshot, WorkdeckError> {
        frame.validate()?;
        if self.record.cast_code.is_none() {
            let code = generate_six_digit_cast_code();
            self.record.cast_code = Some(code.clone());
            self.record.telemetry.active_cast_code = Some(code);
        }
        self.record.cast_mode = CastReceiverMode::Receiving;
        self.received_cast_frames = self.received_cast_frames.saturating_add(1);
        let codec_label = match frame.codec {
            VideoCodec::H264 => "h264",
            VideoCodec::Vp8 => "vp8",
            VideoCodec::Jpeg => "jpeg",
        };
        self.last_received_frame = Some(CastFrameMeta {
            sequence: frame.sequence,
            width: frame.width,
            height: frame.height,
            codec: codec_label.to_string(),
            payload_bytes: frame.payload.len(),
        });
        if let Some(ref code) = self.record.cast_code {
            self.active_view = format!(
                "Wireless Cast Receiving ({code}) — {}x{}",
                frame.width, frame.height
            );
        }
        self.record.last_seen = Utc::now();
        Ok(self.screen_snapshot())
    }

    /// Begins a consent-first Telepane session by negotiating with the controller and
    /// transitioning [`HostSession`] into [`SessionPhase::AwaitingConsent`].
    pub fn request_consent(
        &mut self,
        session_id: String,
        now_ms: u64,
    ) -> Result<SessionNegotiation, WorkdeckError> {
        if !matches!(self.host_session.phase(), SessionPhase::AwaitingNegotiation) {
            self.host_session = build_host_session(now_ms)?;
        }
        let offer = SessionNegotiation {
            protocol_version: PROTOCOL_VERSION,
            role: SessionRole::Controller,
            consent_mode: ConsentMode::ManualApproveOnly,
            displays: Vec::new(),
            supports_clipboard: true,
        };
        let reply = self.host_session.handle_negotiation(&offer, now_ms)?;
        self.active_session_id = Some(session_id);
        self.record.consent_active = false;
        self.record.last_seen = Utc::now();
        Ok(reply)
    }

    /// Grants explicit local demo consent, transitioning [`HostSession`] to [`SessionPhase::Active`].
    pub fn approve_consent(&mut self, now_ms: u64) -> Result<(), WorkdeckError> {
        if matches!(
            self.host_session.phase(),
            SessionPhase::AwaitingNegotiation | SessionPhase::Closed { .. }
        ) {
            let _ = self.request_consent("demo-session".into(), now_ms)?;
        }
        if matches!(self.host_session.phase(), SessionPhase::AwaitingConsent) {
            self.host_session.approve_consent(now_ms)?;
        }
        self.record.consent_active = matches!(self.host_session.phase(), SessionPhase::Active);
        self.record.last_seen = Utc::now();
        Ok(())
    }

    /// Revokes the active session, invoking `SafeInputDispatcher::on_disconnect()` to cancel
    /// every held touch pointer immediately.
    pub fn revoke_session(&mut self, reason: &str) -> Result<usize, WorkdeckError> {
        let held_before = self.host_session.dispatcher().active_touch_count();
        if !matches!(self.host_session.phase(), SessionPhase::Closed { .. }) {
            let _ = self.host_session.revoke(reason)?;
        }
        self.active_session_id = None;
        self.record.consent_active = false;
        self.record.last_seen = Utc::now();
        Ok(held_before)
    }

    /// Dispatches a normalized multi-touch event through [`HostSession`] + [`SafeInputDispatcher`].
    ///
    /// Returns [`telepane_session::SessionError::ConsentPending`] if explicit consent has not
    /// been granted yet.
    pub fn handle_touch(
        &mut self,
        pointer_id: u32,
        phase: TouchPhase,
        x_norm: f64,
        y_norm: f64,
        pressure: f32,
        now_ms: u64,
    ) -> Result<SimulatedScreenSnapshot, WorkdeckError> {
        let msg = ControlMessage::TouchEvent {
            display_id: 0,
            pointer_id,
            phase,
            x_norm,
            y_norm,
            pressure,
        };
        let _ = self.host_session.handle_control_message(&msg, now_ms)?;
        self.record.last_seen = Utc::now();
        Ok(self.screen_snapshot())
    }

    /// Dispatches a high-level Android system navigation action through [`HostSession`].
    pub fn handle_system_action(
        &mut self,
        action: SystemActionKind,
        now_ms: u64,
    ) -> Result<SimulatedScreenSnapshot, WorkdeckError> {
        let msg = ControlMessage::SystemAction { action };
        let _ = self.host_session.handle_control_message(&msg, now_ms)?;
        self.active_view = match action {
            SystemActionKind::Home => "Room Dashboard".into(),
            SystemActionKind::Back => "Previous View".into(),
            SystemActionKind::Recents => "Recent Apps Overview".into(),
            SystemActionKind::SwitchInputSource => "HDMI Input 1 (Conference Camera)".into(),
            SystemActionKind::WakeScreen => "Room Dashboard (Awake)".into(),
            SystemActionKind::PowerToggle => "Standby Screen".into(),
            SystemActionKind::VolumeUp
            | SystemActionKind::VolumeDown
            | SystemActionKind::VolumeMute => format!("{} (Audio Adjusted)", self.active_view),
        };
        self.record.last_seen = Utc::now();
        Ok(self.screen_snapshot())
    }

    /// Dispatches UTF-8 text entry through [`HostSession`].
    pub fn handle_text_sequence(
        &mut self,
        text: String,
        now_ms: u64,
    ) -> Result<SimulatedScreenSnapshot, WorkdeckError> {
        let msg = ControlMessage::TextSequence { text };
        let _ = self.host_session.handle_control_message(&msg, now_ms)?;
        self.record.last_seen = Utc::now();
        Ok(self.screen_snapshot())
    }

    /// Processes a keepalive probe through [`HostSession`] and returns the echoed timestamp.
    pub fn handle_keep_alive(
        &mut self,
        timestamp_ms: u64,
        now_ms: u64,
    ) -> Result<u64, WorkdeckError> {
        let msg = ControlMessage::KeepAlive { timestamp_ms };
        match self.host_session.handle_control_message(&msg, now_ms)? {
            HostEvent::KeepAliveAck { timestamp_ms } => Ok(timestamp_ms),
            _ => Ok(timestamp_ms),
        }
    }

    /// Produces a canonical 40-byte `TPVF` binary frame packet via `telepane_proto::encode_video_frame`.
    pub fn encode_demo_video_frame(&mut self) -> Result<Vec<u8>, WorkdeckError> {
        self.frame_sequence = self.frame_sequence.saturating_add(1);
        let timestamp_us = current_epoch_ms().saturating_mul(1_000);
        let frame = EncodedVideoFrame {
            display_id: 0,
            sequence: self.frame_sequence,
            timestamp_us,
            width: self.record.telemetry.display_width,
            height: self.record.telemetry.display_height,
            rotation: DisplayRotation::Deg0,
            codec: VideoCodec::Jpeg,
            keyframe: true,
            payload: MINIMAL_VALID_JPEG.to_vec(),
        };
        Ok(encode_video_frame(&frame)?)
    }

    /// Returns the number of currently active touch pointers inside `SafeInputDispatcher`.
    pub fn active_touch_count(&self) -> usize {
        self.host_session.dispatcher().active_touch_count()
    }

    /// Returns the active session ID, if any.
    pub fn active_session_id(&self) -> Option<&str> {
        self.active_session_id.as_deref()
    }
}

fn build_host_session(
    now_ms: u64,
) -> Result<HostSession<SimDesktopGuard, SimPanelInjector>, WorkdeckError> {
    let display = DisplayDescriptor::new(0, 1280, 720, 1.0, true);
    let dispatcher = SafeInputDispatcher::new(SimDesktopGuard, SimPanelInjector::default());
    let policy = HostPolicy {
        keepalive_timeout_ms: 120_000,
        consent_timeout_ms: 120_000,
        ..HostPolicy::default()
    };
    Ok(HostSession::new(policy, vec![display], dispatcher, now_ms)?)
}

/// Generates a uniform 6-digit numeric wireless casting code using OS cryptographic randomness.
pub fn generate_six_digit_cast_code() -> String {
    let mut bytes = [0u8; 4];
    rand::rngs::OsRng.fill_bytes(&mut bytes);
    let num = u32::from_be_bytes(bytes) % 1_000_000;
    format!("{num:06}")
}

/// Returns current UTC epoch milliseconds as a `u64`.
pub fn current_epoch_ms() -> u64 {
    u64::try_from(Utc::now().timestamp_millis()).unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use telepane_proto::decode_video_frame;
    use telepane_session::SessionError;

    #[test]
    fn simulated_panel_enforces_consent_cancels_touches_and_encodes_tpvf(
    ) -> Result<(), Box<dyn std::error::Error>> {
        let mut panel = SimulatedAndroidPanel::new_demo()?;
        let t0 = 10_000;
        let _ = panel.request_consent("sess-1".into(), t0)?;

        // Touch MUST be blocked before consent is approved.
        let blocked = panel.handle_touch(0, TouchPhase::Down, 0.5, 0.5, 1.0, t0 + 10);
        assert!(matches!(
            blocked,
            Err(WorkdeckError::TelepaneSession(err)) if *err == SessionError::ConsentPending
        ));

        // After approval, touch succeeds and is tracked.
        panel.approve_consent(t0 + 20)?;
        let snap = panel.handle_touch(0, TouchPhase::Down, 0.5, 0.5, 1.0, t0 + 30)?;
        assert_eq!(snap.active_touch_count, 1);
        assert_eq!(
            snap.last_touch.as_ref().map(|t| (t.x, t.y)),
            Some((640, 360))
        );

        // Revocation cancels stuck touches immediately.
        let cancelled = panel.revoke_session("operator closed")?;
        assert_eq!(cancelled, 1);
        assert_eq!(panel.active_touch_count(), 0);

        // Wireless cast code + binary TPVF frame round-trip.
        let cast_info = panel.start_cast_receiver(Some("Alice".into()));
        let code = cast_info["cast_code"].as_str().unwrap_or("");
        assert_eq!(code.len(), 6);
        assert!(code.bytes().all(|b| b.is_ascii_digit()));

        let packet = panel.encode_demo_video_frame()?;
        let decoded = decode_video_frame(&packet)?;
        assert_eq!(decoded.width, 1280);
        assert_eq!(decoded.height, 720);
        assert_eq!(decoded.codec, VideoCodec::Jpeg);
        assert_eq!(decoded.payload, MINIMAL_VALID_JPEG);

        let recv_snap = panel.receive_cast_frame(&decoded)?;
        assert_eq!(recv_snap.received_cast_frames, 1);
        assert_eq!(recv_snap.cast_mode, CastReceiverMode::Receiving);
        Ok(())
    }
}

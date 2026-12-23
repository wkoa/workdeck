//! Pure-Rust Android conference panel security core ready for `cargo-ndk` (`rlib` + `cdylib`)
//! under `unsafe_code = "forbid"`.
//!
//! Combines three clean-room `wkoa/trestle` security boundaries for `org.workdeck.panelagent`:
//! 1. **Consent-first remote input (`telepane-session` + `telepane-input`)**: wraps
//!    [`HostSession`] and [`SafeInputDispatcher`] with [`RecordingAndroidInjector`] so every
//!    authorized touch, system navigation action, text entry, and disconnect cancellation is
//!    emitted as a structured [`AndroidInjectedAction`] JSON payload for Kotlin's
//!    `PanelAccessibilityService`.
//! 2. **Device Owner OTA verification (`weir-manifest`)**: verifies Ed25519 signature, channel
//!    pin, monotonic `versionCode`, `min_sdk`, and pinned APK signing certificate SHA-256
//!    before `PackageInstaller` is ever invoked.
//! 3. **Canonical 40-byte `TPVF` video framing (`telepane-proto`)**: zero-base64 binary frame
//!    encoding and decoding byte-for-byte compatible with `TelepaneFrameCodec.kt`.
//!
//! # Quick Example
//!
//! ```
//! use std::collections::BTreeMap;
//! use chrono::{Duration, Utc};
//! use telepane_proto::{
//!     ConsentMode, ControlMessage, SessionNegotiation, SessionRole, TouchPhase, PROTOCOL_VERSION,
//! };
//! use weir_manifest::{
//!     sha256_hex, AndroidApkMetadata, AndroidUpgradeContext, ArtifactEntry, ManifestSigner,
//!     ReleaseManifest, SemVer,
//! };
//! use workdeck_android_core::{AndroidCoreError, AndroidInjectedAction, AndroidPanelCore};
//!
//! # fn main() -> Result<(), Box<dyn std::error::Error>> {
//! let signer = ManifestSigner::generate("panel-ota-2026")?;
//! let mut pinned = BTreeMap::new();
//! pinned.insert(signer.key_id().to_string(), signer.verifying_key_hex());
//!
//! let mut core = AndroidPanelCore::new(1280, 720, &pinned, 1_000)?;
//! let offer = SessionNegotiation {
//!     protocol_version: PROTOCOL_VERSION,
//!     role: SessionRole::Controller,
//!     consent_mode: ConsentMode::ManualApproveOnly,
//!     displays: Vec::new(),
//!     supports_clipboard: true,
//! };
//! let _reply = core.negotiate_controller(&offer, 1_010)?;
//!
//! // Remote touch is blocked before explicit local consent.
//! let touch_down = ControlMessage::TouchEvent {
//!     display_id: 0,
//!     pointer_id: 1,
//!     phase: TouchPhase::Down,
//!     x_norm: 0.5,
//!     y_norm: 0.5,
//!     pressure: 1.0,
//! };
//! assert!(matches!(
//!     core.handle_control_message(&touch_down, 1_020),
//!     Err(AndroidCoreError::Session(telepane_session::SessionError::ConsentPending))
//! ));
//!
//! // Approve consent, apply touch, and verify disconnect cancels held pointers.
//! core.approve_consent(1_030)?;
//! let (_ev, actions) = core.handle_control_message(&touch_down, 1_040)?;
//! assert!(matches!(
//!     actions.first(),
//!     Some(AndroidInjectedAction::InjectTouch { x: 640, y: 360, .. })
//! ));
//!
//! let cancel_actions = core.revoke_session("panel user revoked")?;
//! assert!(cancel_actions
//!     .iter()
//!     .any(|a| matches!(a, AndroidInjectedAction::CancelAllTouches { .. })));
//!
//! // Verify signed Weir Android APK manifest.
//! let now = Utc::now();
//! let cert = sha256_hex(b"demo-release-cert");
//! let apk = b"clean-room-apk-bytes";
//! let manifest = ReleaseManifest {
//!     channel: "stable".into(),
//!     version: "2.1.0".into(),
//!     published_at: now - Duration::minutes(1),
//!     expires_at: now + Duration::days(7),
//!     min_compatible_version: Some("2.0.0".into()),
//!     artifacts: vec![ArtifactEntry {
//!         target_os: "android".into(),
//!         target_arch: "arm64-v8a".into(),
//!         filename: "workdeck-panelagent-2.1.0-arm64-v8a.apk".into(),
//!         sha256_hex: sha256_hex(apk),
//!         size_bytes: u64::try_from(apk.len())?,
//!         android: Some(AndroidApkMetadata {
//!             package_name: "org.workdeck.panelagent".into(),
//!             version_code: 210,
//!             min_sdk: 26,
//!             signing_cert_sha256: cert.clone(),
//!         }),
//!     }],
//! };
//! let signed = signer.sign(manifest)?;
//! let ctx = AndroidUpgradeContext {
//!     expected_channel: "stable".into(),
//!     target_arch: "arm64-v8a".into(),
//!     expected_package_name: "org.workdeck.panelagent".into(),
//!     pinned_signing_cert_sha256: cert,
//!     current_version: SemVer::new(2, 0, 0),
//!     current_version_code: 200,
//!     device_sdk: 34,
//! };
//! let verified = core.verify_android_ota(&signed, &ctx, now)?;
//! assert_eq!(verified.android.version_code, 210);
//! # Ok(())
//! # }
//! ```

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use telepane_input::{DesktopContextGuard, InputError, InputInjector, SafeInputDispatcher};
use telepane_proto::{
    decode_video_frame, encode_video_frame, ButtonState, CodecError, ControlMessage,
    DesktopContext, DisplayDescriptor, EncodedVideoFrame, KeyMode, KeyState, MouseButton,
    SessionNegotiation, SystemActionKind, TouchPhase,
};
use telepane_session::{HostEvent, HostPolicy, HostSession, SessionError, SessionPhase};
use thiserror::Error;
use weir_manifest::{
    AndroidUpgradeContext, ManifestError, ManifestVerifier, SignedReleaseManifest,
    VerifiedAndroidUpgrade,
};

/// Errors produced by [`AndroidPanelCore`].
#[derive(Debug, Error)]
pub enum AndroidCoreError {
    /// Error from `telepane-session` host state machine.
    #[error(transparent)]
    Session(#[from] SessionError),
    /// Error from `telepane-proto` binary video framing codec.
    #[error(transparent)]
    Codec(#[from] CodecError),
    /// Error from `weir-manifest` Android OTA verifier.
    #[error(transparent)]
    Manifest(#[from] ManifestError),
    /// JSON serialization or deserialization error.
    #[error("JSON serialization error: {0}")]
    Json(#[from] serde_json::Error),
    /// Internal queue lock error.
    #[error("internal Android action queue lock poisoned")]
    LockPoisoned,
}

/// Structured action emitted by [`AndroidInputBridge`] for dispatch by Kotlin's
/// `PanelAccessibilityService`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "action", rename_all = "snake_case")]
pub enum AndroidInjectedAction {
    /// Inject a multi-touch gesture event at clamped display pixel coordinates.
    InjectTouch {
        /// Target Android display identifier.
        display_id: u32,
        /// Stable multi-touch pointer identifier.
        pointer_id: u32,
        /// Touch lifecycle phase (`down`, `move`, `up`, `cancel`).
        phase: TouchPhase,
        /// Clamped horizontal pixel coordinate (`0..width`).
        x: u32,
        /// Clamped vertical pixel coordinate (`0..height`).
        y: u32,
        /// Normalized contact pressure in `[0.0, 1.0]`.
        pressure: f32,
    },
    /// Execute a high-level Android system or hardware navigation action.
    InjectSystemAction {
        /// System action to trigger (`home`, `back`, `recents`, `volume_up`, etc.).
        kind: SystemActionKind,
    },
    /// Enter a validated UTF-8 text sequence into the focused input node.
    InjectText {
        /// Text payload to inject.
        text: String,
    },
    /// Explicit safety signal instructing `PanelAccessibilityService` to cancel all active
    /// touch strokes immediately on session revocation, close, or timeout.
    CancelAllTouches {
        /// Human-readable reason explaining why all active touches were cancelled.
        reason: String,
        /// Pointer identifiers that were actively held and cancelled.
        cancelled_pointers: Vec<u32>,
    },
}

/// Android desktop-context guard for [`SafeInputDispatcher`].
///
/// Android accessibility gesture injection operates within the active interactive display
/// session; this guard returns [`DesktopContext::UserDesktop`] consistently.
#[derive(Debug, Default, Clone, Copy)]
pub struct AndroidInputBridge;

impl DesktopContextGuard for AndroidInputBridge {
    fn ensure_active_desktop(&mut self) -> Result<DesktopContext, InputError> {
        Ok(DesktopContext::UserDesktop)
    }
}

/// [`InputInjector`] implementation that records validated, clamped Android accessibility
/// actions into a shared queue for Kotlin consumption.
#[derive(Debug, Clone, Default)]
pub struct RecordingAndroidInjector {
    queue: Arc<Mutex<Vec<AndroidInjectedAction>>>,
}

impl RecordingAndroidInjector {
    /// Creates a new recording injector backed by a shared action queue.
    pub fn new() -> Self {
        Self::default()
    }

    /// Creates a recording injector writing into an externally owned queue handle.
    pub fn with_queue(queue: Arc<Mutex<Vec<AndroidInjectedAction>>>) -> Self {
        Self { queue }
    }

    /// Returns a cloned handle to the underlying recorded action queue.
    pub fn queue(&self) -> Arc<Mutex<Vec<AndroidInjectedAction>>> {
        Arc::clone(&self.queue)
    }

    fn push(&self, action: AndroidInjectedAction) -> Result<(), InputError> {
        let mut guard = self
            .queue
            .lock()
            .map_err(|_| InputError::Backend("action queue lock poisoned".into()))?;
        guard.push(action);
        Ok(())
    }
}

impl InputInjector for RecordingAndroidInjector {
    fn inject_pointer_move(&mut self, display_id: u32, x: u32, y: u32) -> Result<(), InputError> {
        self.push(AndroidInjectedAction::InjectTouch {
            display_id,
            pointer_id: 0,
            phase: TouchPhase::Move,
            x,
            y,
            pressure: 1.0,
        })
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
        self.push(AndroidInjectedAction::InjectText {
            text: text.to_string(),
        })
    }

    fn release_all_modifiers(&mut self) -> Result<(), InputError> {
        Ok(())
    }

    fn inject_touch(
        &mut self,
        display_id: u32,
        pointer_id: u32,
        phase: TouchPhase,
        x: u32,
        y: u32,
        pressure: f32,
    ) -> Result<(), InputError> {
        self.push(AndroidInjectedAction::InjectTouch {
            display_id,
            pointer_id,
            phase,
            x,
            y,
            pressure,
        })
    }

    fn inject_system_action(&mut self, action: SystemActionKind) -> Result<(), InputError> {
        self.push(AndroidInjectedAction::InjectSystemAction { kind: action })
    }
}

/// Core pure-Rust engine embedded inside the Workdeck Android conference panel agent.
#[derive(Debug)]
pub struct AndroidPanelCore {
    session: HostSession<AndroidInputBridge, RecordingAndroidInjector>,
    action_queue: Arc<Mutex<Vec<AndroidInjectedAction>>>,
    ota_verifier: ManifestVerifier,
}

impl AndroidPanelCore {
    /// Initializes a new [`AndroidPanelCore`] with default [`HostPolicy`] (consent-first
    /// [`telepane_proto::ConsentMode::ManualApproveOnly`]), primary display bounds, and
    /// pinned Ed25519 OTA verifying keys.
    pub fn new(
        display_width: u32,
        display_height: u32,
        pinned_ota_keys_hex: &BTreeMap<String, String>,
        now_ms: u64,
    ) -> Result<Self, AndroidCoreError> {
        Self::with_policy(
            HostPolicy::default(),
            display_width,
            display_height,
            pinned_ota_keys_hex,
            now_ms,
        )
    }

    /// Initializes a new [`AndroidPanelCore`] with an explicit [`HostPolicy`].
    pub fn with_policy(
        policy: HostPolicy,
        display_width: u32,
        display_height: u32,
        pinned_ota_keys_hex: &BTreeMap<String, String>,
        now_ms: u64,
    ) -> Result<Self, AndroidCoreError> {
        let ota_verifier = ManifestVerifier::from_pinned_keys_hex(pinned_ota_keys_hex)?;
        let action_queue = Arc::new(Mutex::new(Vec::new()));
        let injector = RecordingAndroidInjector::with_queue(Arc::clone(&action_queue));
        let dispatcher = SafeInputDispatcher::new(AndroidInputBridge, injector);
        let display = DisplayDescriptor::new(0, display_width, display_height, 1.0, true);
        let session = HostSession::new(policy, vec![display], dispatcher, now_ms)?;
        Ok(Self {
            session,
            action_queue,
            ota_verifier,
        })
    }

    /// Returns the crate semantic version string exposed to the Kotlin `RustBridge`.
    pub const fn core_version() -> &'static str {
        env!("CARGO_PKG_VERSION")
    }

    /// Returns the current [`SessionPhase`] of the underlying Telepane [`HostSession`].
    pub fn session_phase(&self) -> &SessionPhase {
        self.session.phase()
    }

    /// Returns the number of currently active touch pointers tracked by [`SafeInputDispatcher`].
    pub fn active_touch_count(&self) -> usize {
        self.session.dispatcher().active_touch_count()
    }

    /// Negotiates a controller handshake and transitions to [`SessionPhase::AwaitingConsent`].
    pub fn negotiate_controller(
        &mut self,
        offer: &SessionNegotiation,
        now_ms: u64,
    ) -> Result<SessionNegotiation, AndroidCoreError> {
        Ok(self.session.handle_negotiation(offer, now_ms)?)
    }

    /// Grants explicit local panel consent, enabling remote input injection.
    pub fn approve_consent(&mut self, now_ms: u64) -> Result<(), AndroidCoreError> {
        Ok(self.session.approve_consent(now_ms)?)
    }

    /// Rejects a pending consent prompt before any remote input is allowed.
    pub fn reject_consent(&mut self, reason: impl Into<String>) -> Result<(), AndroidCoreError> {
        Ok(self.session.reject_consent(reason)?)
    }

    /// Processes a [`ControlMessage`] through [`HostSession`] + [`SafeInputDispatcher`] and
    /// returns the [`HostEvent`] alongside all recorded [`AndroidInjectedAction`] items.
    ///
    /// If `message` closes the session (`ControlMessage::SessionClose`), any held touch
    /// pointers are cancelled via `SafeInputDispatcher::on_disconnect()` and an explicit
    /// [`AndroidInjectedAction::CancelAllTouches`] event is appended.
    pub fn handle_control_message(
        &mut self,
        message: &ControlMessage,
        now_ms: u64,
    ) -> Result<(HostEvent, Vec<AndroidInjectedAction>), AndroidCoreError> {
        let event = self.session.handle_control_message(message, now_ms)?;
        let mut actions = self.drain_actions()?;
        if let HostEvent::Closed { ref reason } = event {
            append_cancel_summary(&mut actions, reason);
        }
        Ok((event, actions))
    }

    /// JSON convenience wrapper over [`Self::handle_control_message`] for Kotlin/JNI callers.
    ///
    /// Parses `control_message_json`, enforces consent + clamping + touch safety, and
    /// serializes the resulting `Vec<AndroidInjectedAction>` as JSON.
    pub fn handle_control_message_json(
        &mut self,
        control_message_json: &str,
        now_ms: u64,
    ) -> Result<String, AndroidCoreError> {
        let msg: ControlMessage = serde_json::from_str(control_message_json)?;
        let (_event, actions) = self.handle_control_message(&msg, now_ms)?;
        Ok(serde_json::to_string(&actions)?)
    }

    /// Immediately revokes an active or pending remote session, cancelling all stuck touches
    /// and emitting [`AndroidInjectedAction::CancelAllTouches`].
    pub fn revoke_session(
        &mut self,
        reason: impl Into<String>,
    ) -> Result<Vec<AndroidInjectedAction>, AndroidCoreError> {
        let reason_str = reason.into();
        let _ = self.session.revoke(reason_str.clone())?;
        let mut actions = self.drain_actions()?;
        append_cancel_summary(&mut actions, &reason_str);
        Ok(actions)
    }

    /// Enforces consent and keepalive timeouts at `now_ms`, returning `(still_alive, actions)`.
    ///
    /// When a keepalive timeout closes an active session with held touches, `SafeInputDispatcher`
    /// cancels every active pointer and emits [`AndroidInjectedAction::CancelAllTouches`].
    pub fn check_liveness(
        &mut self,
        now_ms: u64,
    ) -> Result<(bool, Vec<AndroidInjectedAction>), AndroidCoreError> {
        let alive = self.session.check_liveness(now_ms)?;
        let mut actions = self.drain_actions()?;
        if !alive {
            if let SessionPhase::Closed { reason } = self.session.phase() {
                append_cancel_summary(&mut actions, reason);
            }
        }
        Ok((alive, actions))
    }

    /// Verifies a signed Weir Android APK OTA manifest (`Ed25519` + channel + monotonic
    /// `versionCode` + `min_sdk` + pinned `signing_cert_sha256`).
    pub fn verify_android_ota(
        &self,
        signed: &SignedReleaseManifest,
        ctx: &AndroidUpgradeContext,
        now: DateTime<Utc>,
    ) -> Result<VerifiedAndroidUpgrade, AndroidCoreError> {
        Ok(self.ota_verifier.verify_android_upgrade(signed, ctx, now)?)
    }

    /// JSON convenience wrapper over [`Self::verify_android_ota`] for Kotlin/JNI callers.
    pub fn verify_android_ota_json(
        &self,
        signed_manifest_json: &str,
        ctx: &AndroidUpgradeContext,
        now: DateTime<Utc>,
    ) -> Result<VerifiedAndroidUpgrade, AndroidCoreError> {
        let signed: SignedReleaseManifest = serde_json::from_str(signed_manifest_json)?;
        self.verify_android_ota(&signed, ctx, now)
    }

    /// Encodes an [`EncodedVideoFrame`] into the canonical 40-byte big-endian `TPVF` packet.
    pub fn encode_video_frame(frame: &EncodedVideoFrame) -> Result<Vec<u8>, AndroidCoreError> {
        Ok(encode_video_frame(frame)?)
    }

    /// Decodes and validates a canonical 40-byte big-endian `TPVF` binary packet.
    pub fn decode_video_frame(bytes: &[u8]) -> Result<EncodedVideoFrame, AndroidCoreError> {
        Ok(decode_video_frame(bytes)?)
    }

    fn drain_actions(&self) -> Result<Vec<AndroidInjectedAction>, AndroidCoreError> {
        let mut guard = self
            .action_queue
            .lock()
            .map_err(|_| AndroidCoreError::LockPoisoned)?;
        Ok(std::mem::take(&mut *guard))
    }
}

fn append_cancel_summary(actions: &mut Vec<AndroidInjectedAction>, reason: &str) {
    let cancelled_pointers: Vec<u32> = actions
        .iter()
        .filter_map(|act| match act {
            AndroidInjectedAction::InjectTouch {
                pointer_id,
                phase: TouchPhase::Cancel,
                ..
            } => Some(*pointer_id),
            _ => None,
        })
        .collect();
    actions.push(AndroidInjectedAction::CancelAllTouches {
        reason: reason.to_string(),
        cancelled_pointers,
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::Duration;
    use telepane_proto::{ConsentMode, DisplayRotation, SessionRole, VideoCodec, PROTOCOL_VERSION};
    use weir_manifest::{
        sha256_hex, AndroidApkMetadata, ArtifactEntry, ManifestSigner, ReleaseManifest, SemVer,
    };

    fn make_pinned(
    ) -> Result<(ManifestSigner, BTreeMap<String, String>), Box<dyn std::error::Error>> {
        let signer = ManifestSigner::generate("android-ota-test-key")?;
        let mut pinned = BTreeMap::new();
        pinned.insert(signer.key_id().to_string(), signer.verifying_key_hex());
        Ok((signer, pinned))
    }

    fn controller_offer() -> SessionNegotiation {
        SessionNegotiation {
            protocol_version: PROTOCOL_VERSION,
            role: SessionRole::Controller,
            consent_mode: ConsentMode::ManualApproveOnly,
            displays: Vec::new(),
            supports_clipboard: true,
        }
    }

    #[test]
    fn blocks_touch_before_consent_and_records_json_actions_after_approval(
    ) -> Result<(), Box<dyn std::error::Error>> {
        let (_signer, pinned) = make_pinned()?;
        let mut core = AndroidPanelCore::new(1280, 720, &pinned, 1_000)?;
        let _ = core.negotiate_controller(&controller_offer(), 1_010)?;

        let down = ControlMessage::TouchEvent {
            display_id: 0,
            pointer_id: 7,
            phase: TouchPhase::Down,
            x_norm: 0.25,
            y_norm: 0.5,
            pressure: 0.9,
        };
        assert!(matches!(
            core.handle_control_message(&down, 1_020),
            Err(AndroidCoreError::Session(SessionError::ConsentPending))
        ));
        assert_eq!(core.active_touch_count(), 0);

        core.approve_consent(1_030)?;
        let json_out = core.handle_control_message_json(&serde_json::to_string(&down)?, 1_040)?;
        let parsed: Vec<AndroidInjectedAction> = serde_json::from_str(&json_out)?;
        assert_eq!(parsed.len(), 1);
        assert!(matches!(
            parsed[0],
            AndroidInjectedAction::InjectTouch {
                display_id: 0,
                pointer_id: 7,
                phase: TouchPhase::Down,
                x: 320,
                y: 360,
                ..
            }
        ));

        let (_ev, sys_actions) = core.handle_control_message(
            &ControlMessage::SystemAction {
                action: SystemActionKind::Home,
            },
            1_050,
        )?;
        assert_eq!(
            sys_actions,
            vec![AndroidInjectedAction::InjectSystemAction {
                kind: SystemActionKind::Home,
            }]
        );

        let (_ev, text_actions) = core.handle_control_message(
            &ControlMessage::TextSequence {
                text: "Room 301".into(),
            },
            1_060,
        )?;
        assert_eq!(
            text_actions,
            vec![AndroidInjectedAction::InjectText {
                text: "Room 301".into(),
            }]
        );
        Ok(())
    }

    #[test]
    fn cancels_stuck_touches_on_revoke_and_keepalive_timeout(
    ) -> Result<(), Box<dyn std::error::Error>> {
        let (_signer, pinned) = make_pinned()?;
        let mut core = AndroidPanelCore::new(1920, 1080, &pinned, 1_000)?;
        let _ = core.negotiate_controller(&controller_offer(), 1_010)?;
        core.approve_consent(1_020)?;

        for pointer_id in [1u32, 2u32] {
            let _ = core.handle_control_message(
                &ControlMessage::TouchEvent {
                    display_id: 0,
                    pointer_id,
                    phase: TouchPhase::Down,
                    x_norm: 0.5,
                    y_norm: 0.5,
                    pressure: 1.0,
                },
                1_030,
            )?;
        }
        assert_eq!(core.active_touch_count(), 2);

        let cancel_actions = core.revoke_session("panel operator pressed stop")?;
        assert_eq!(core.active_touch_count(), 0);
        assert!(cancel_actions.iter().any(|a| matches!(
            a,
            AndroidInjectedAction::CancelAllTouches { cancelled_pointers, .. }
                if cancelled_pointers == &vec![1, 2]
        )));

        // Also verify keepalive timeout cleans up stuck touches.
        let policy = HostPolicy {
            keepalive_timeout_ms: 5_000,
            ..HostPolicy::default()
        };
        let mut core2 = AndroidPanelCore::with_policy(policy, 1280, 720, &pinned, 2_000)?;
        let _ = core2.negotiate_controller(&controller_offer(), 2_010)?;
        core2.approve_consent(2_020)?;
        let _ = core2.handle_control_message(
            &ControlMessage::TouchEvent {
                display_id: 0,
                pointer_id: 9,
                phase: TouchPhase::Down,
                x_norm: 0.1,
                y_norm: 0.1,
                pressure: 1.0,
            },
            2_030,
        )?;
        assert_eq!(core2.active_touch_count(), 1);
        let (alive, timeout_actions) = core2.check_liveness(10_000)?;
        assert!(!alive);
        assert_eq!(core2.active_touch_count(), 0);
        assert!(timeout_actions.iter().any(|a| matches!(
            a,
            AndroidInjectedAction::CancelAllTouches { cancelled_pointers, .. }
                if cancelled_pointers == &vec![9]
        )));
        Ok(())
    }

    #[test]
    fn verifies_android_ota_and_roundtrips_tpvf_binary_frames(
    ) -> Result<(), Box<dyn std::error::Error>> {
        let (signer, pinned) = make_pinned()?;
        let core = AndroidPanelCore::new(1280, 720, &pinned, 1_000)?;

        let now = Utc::now();
        let cert = sha256_hex(b"workdeck-release-cert");
        let apk = b"workdeck-apk-binary-data";
        let manifest = ReleaseManifest {
            channel: "stable".into(),
            version: "2.0.4".into(),
            published_at: now - Duration::minutes(1),
            expires_at: now + Duration::days(7),
            min_compatible_version: Some("2.0.0".into()),
            artifacts: vec![ArtifactEntry {
                target_os: "android".into(),
                target_arch: "arm64-v8a".into(),
                filename: "workdeck-panelagent-2.0.4-arm64-v8a.apk".into(),
                sha256_hex: sha256_hex(apk),
                size_bytes: u64::try_from(apk.len())?,
                android: Some(AndroidApkMetadata {
                    package_name: "org.workdeck.panelagent".into(),
                    version_code: 204,
                    min_sdk: 26,
                    signing_cert_sha256: cert.clone(),
                }),
            }],
        };
        let signed = signer.sign(manifest)?;
        let signed_json = serde_json::to_string(&signed)?;

        let valid_ctx = AndroidUpgradeContext {
            expected_channel: "stable".into(),
            target_arch: "arm64-v8a".into(),
            expected_package_name: "org.workdeck.panelagent".into(),
            pinned_signing_cert_sha256: cert,
            current_version: SemVer::new(2, 0, 0),
            current_version_code: 200,
            device_sdk: 34,
        };
        let ok = core.verify_android_ota_json(&signed_json, &valid_ctx, now)?;
        assert_eq!(ok.android.version_code, 204);

        // Downgrade versionCode must fail.
        let mut downgrade_ctx = valid_ctx.clone();
        downgrade_ctx.current_version_code = 205;
        assert!(matches!(
            core.verify_android_ota(&signed, &downgrade_ctx, now),
            Err(AndroidCoreError::Manifest(
                ManifestError::AndroidVersionCodeDowngrade { .. }
            ))
        ));

        // Cert mismatch must fail.
        let mut bad_cert_ctx = valid_ctx;
        bad_cert_ctx.pinned_signing_cert_sha256 = sha256_hex(b"rogue-cert");
        assert!(matches!(
            core.verify_android_ota(&signed, &bad_cert_ctx, now),
            Err(AndroidCoreError::Manifest(
                ManifestError::AndroidSigningCertMismatch { .. }
            ))
        ));

        // TPVF 40-byte canonical video frame round-trip.
        let frame = EncodedVideoFrame {
            display_id: 0,
            sequence: 42,
            timestamp_us: 1_234_567,
            width: 1280,
            height: 720,
            rotation: DisplayRotation::Deg0,
            codec: VideoCodec::Jpeg,
            keyframe: true,
            payload: vec![0xFF, 0xD8, 0xFF, 0xD9],
        };
        let wire = AndroidPanelCore::encode_video_frame(&frame)?;
        assert_eq!(&wire[0..4], b"TPVF");
        assert_eq!(wire.len(), 40 + 4);
        let decoded = AndroidPanelCore::decode_video_frame(&wire)?;
        assert_eq!(decoded, frame);
        Ok(())
    }
}

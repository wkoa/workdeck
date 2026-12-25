# Workdeck Android Conference Panel Agent (`org.workdeck.panelagent`) — v1.0.0 GA

Clean-room, dual-licensed (`MIT OR Apache-2.0`) production Android conference panel agent for **Workdeck** (`versionName = "1.0.0"`, `versionCode = 10000`), hardened for unattended 24/7 conference room tablets and wall displays.

## Capabilities & Security Invariants

1. **24/7 Control-Plane Watchdog & Bounded Exponential Backoff (`AgentWebSocketService` + `ReconnectBackoffPolicy`)**
   - Connects over persistent `wss://` to `/ws/agent/{panel_id}` with zero tokens in URL query strings (enrollment token is sent strictly inside the first-frame `agent_hello` JSON envelope).
   - Uses bounded exponential backoff (`1s → 2s → 4s → 8s → 16s → 32s → 60s` cap) with randomized jitter (`±20%`, strictly clamped within `[1s, 60s]`) to avoid thundering-herd reconnect storms after network outages.
   - Tracks consecutive failures and raises a **`DEGRADED`** watchdog status banner and foreground notification once `>= 5` consecutive reconnect attempts fail (`connection_degraded` and `consecutive_reconnect_failures` are also surfaced via `panel.health.inspect`).
   - Resets failure counters, degraded status, and backoff delay immediately upon receiving an authenticated `hello_ack`.
2. **Device Owner MDM & Kiosk Recovery (`PanelDeviceAdminReceiver` + `DeviceOwnerManager` + `BootCompletedReceiver`)**
   - Kiosk lock-task allowlisting (`setLockTaskPackages`) to keep dedicated conference room tablets pinned to approved meeting/panel apps.
   - Automatic unattended boot recovery: `BootCompletedReceiver` restarts `AgentWebSocketService` in foreground `dataSync` mode after power cycles or remote reboots whenever the panel was previously connected (`autoConnect == true`).
   - Safe remote reboot (`DevicePolicyManager.reboot`) and remote agent restart (`panel.app.restart`) for hands-free room recovery.
   - Silent verified APK OTA installation via `PackageInstaller.Session` **only after** verifying the Ed25519-signed Weir manifest, update channel, strictly monotonic `versionCode`, `package_name`, `min_sdk`, APK SHA-256 digest, and pinned APK signing certificate SHA-256.
   - `panel.factory.reset` is permanently hard-denied (and `wipe-data` is omitted from `device_admin_receiver.xml`).
3. **Consent-First Remote Input (`PanelAccessibilityService` + `ConsentStateManager`)**
   - Translates normalized `[0.0, 1.0]` Telepane multi-touch events (`down`, `move`, `up`, `cancel`) into Android `GestureDescription` strokes and maps Telepane system actions (`home`, `back`, `recents`, `power_toggle`, `volume_up`, `volume_down`, `volume_mute`, `wake_screen`, `switch_input_source`).
   - Strictly blocks all remote input until explicitly approved on the panel (defaulting dialog focus to **Reject**), and cancels every active touch stroke immediately upon disconnect, timeout, or consent revocation.
4. **Bi-Directional Wireless Casting & Hardened Cast PIN Policy (`ScreenCaptureService` + `CastReceiverActivity` + `CastPinPolicy`)**
   - **Panel -> Browser/Desktop (Remote View / Sharing)**: Foreground `MediaProjection` service (`foregroundServiceType="mediaProjection"`) using exclusively AOSP Apache-2.0 APIs (`VirtualDisplay`, `ImageReader` JPEG, and hardware `MediaCodec` H.264 — zero GPL codecs) with adaptive frame pacing (`minIntervalMs`, `maxIdleIntervalMs`).
   - **Browser/Desktop -> Panel (Wireless Cast Receiver)**: Full-screen `CastReceiverActivity` displaying the room name and a 6-digit casting PIN. Requires **zero** Accessibility or MediaProjection permissions and keeps a persistent on-site **Stop Casting** control visible whenever a presenter is casting.
   - **Cast PIN Rotation & Brute-Force Lockout (`CastPinPolicy`)**:
     - Generates cryptographically random zero-padded 6-digit ASCII PINs via `SecureRandom`.
     - Automatically rotates standby PINs on a configurable TTL (**default 15 minutes**) without interrupting active presentations, and rotates immediately after casting stops or on operator tap.
     - Verifies incoming `cast_session_start` PINs in constant time via `MessageDigest.isEqual`.
     - Enforces a **60-second brute-force lockout** after **5 consecutive failed PIN attempts** (blocking even valid guesses until cooldown elapses or an on-site operator explicitly rotates the code on the panel).
5. **Permissive Dependency Firewall**
   - Strictly audited Apache-2.0 / MIT Gradle dependencies (`androidx.*`, Kotlin/Kotlinx, OkHttp, JUnit), enforced continuously by `scripts/check_licenses.py`.

---

## Prerequisites

- **JDK 17**
- **Android SDK** (`compileSdk = 34`, `minSdk = 26`, `targetSdk = 34`)
- **Gradle 8.9+** (GitHub Actions CI runs Gradle 8.9 on Ubuntu; locally you can also run `gradle wrapper`)
- *(Optional)* **Rust + `cargo-ndk` + Android NDK** if bundling `libworkdeck_android_core.so`

## Building, Testing & Release Signing

### 1. (Optional) Build the Rust Native Core (`workdeck-android-core`)

If you want hardware-independent Rust `weir-manifest` verification on Android API 26–32 (in addition to the built-in fail-closed Kotlin/JCA Ed25519 verifier):

```bash
rustup target add aarch64-linux-android armv7-linux-androideabi x86_64-linux-android
cargo install cargo-ndk
cargo ndk \
  -t arm64-v8a \
  -t armeabi-v7a \
  -t x86_64 \
  -o android-agent/app/src/main/jniLibs \
  build --release -p workdeck-android-core
```

> The Android project compiles and runs cleanly even before running `cargo-ndk`: `RustBridge` loads `workdeck_android_core` opportunistically and falls back safely to a fail-closed JCA Ed25519 verifier.

### 2. Run JVM Unit Tests & Assemble Debug / Release APKs

```bash
cd android-agent
gradle testDebugUnitTest --stacktrace
gradle assembleDebug assembleRelease --stacktrace
```

- Debug APK: `android-agent/app/build/outputs/apk/debug/app-debug.apk`
- Release APK (R8 minified & resource-shrunk): `android-agent/app/build/outputs/apk/release/app-release.apk` (or `app-release-unsigned.apk` when signing env vars are omitted)

### 3. Release R8 / ProGuard & Signing Configuration

Release builds enable `isMinifyEnabled = true` and `isShrinkResources = true`. Explicit `-keep` rules in `app/proguard-rules.pro` preserve:
- Kotlinx Serialization serializers, `Companion` objects, sealed envelopes, enums, and DTOs across `org.workdeck.panelagent.protocol.**` (`WireProtocol`), `org.workdeck.panelagent.agent.PanelProvisioningBundle` (`ProvisioningConfig`), and `org.workdeck.panelagent.bridge.ManifestVerificationResult`.
- `org.workdeck.panelagent.bridge.RustBridge` fields and `native` JNI entrypoints (`libworkdeck_android_core.so`).
- All Android manifest components (`MainActivity`, `CastReceiverActivity`, `ScreenCaptureService`, `AgentWebSocketService`, `BootCompletedReceiver`, `PanelDeviceAdminReceiver`, `OtaInstallResultReceiver`, `PanelAccessibilityService`).

Provide release signing strictly via CI secrets or local untracked environment variables (never commit `*.jks`, `*.keystore`, or signing passwords to Git):

```bash
export WORKDECK_ANDROID_KEYSTORE_PATH="/path/to/release.jks"
export WORKDECK_ANDROID_KEYSTORE_PASSWORD="<keystore-password>"
export WORKDECK_ANDROID_KEY_ALIAS="<key-alias>"
export WORKDECK_ANDROID_KEY_PASSWORD="<key-password>"
cd android-agent && gradle assembleRelease --stacktrace
```

---

## Provisioning & Kiosk Recovery (Device Owner)

### Method A: ADB Provisioning (Fresh or Unprovisioned Panel)

Ensure no personal/work accounts are currently signed in on the Android conference panel, then install the APK and grant Device Owner status:

```bash
adb install -r android-agent/app/build/outputs/apk/release/app-release.apk
adb shell dpm set-device-owner org.workdeck.panelagent/.mdm.PanelDeviceAdminReceiver
```

Verify in the Workdeck Panel Agent UI that **Device Owner MDM: ACTIVE** is displayed. Once connected with **Connect Agent**, the panel persists `autoConnect = true` so `BootCompletedReceiver` automatically restores the foreground WebSocket watchdog after power loss or remote reboot.

### Method B: Zero-Touch / QR Code Provisioning (Factory-Fresh Android Panel)

Tap the Android welcome screen 6 times during initial setup and scan a QR code encoding the following JSON payload (replace placeholders with your signed release APK URL and SHA-256 checksums):

```json
{
  "android.app.extra.PROVISIONING_DEVICE_ADMIN_COMPONENT_NAME": "org.workdeck.panelagent/.mdm.PanelDeviceAdminReceiver",
  "android.app.extra.PROVISIONING_DEVICE_ADMIN_PACKAGE_DOWNLOAD_LOCATION": "https://updates.example.com/workdeck-panelagent-1.0.0-release.apk",
  "android.app.extra.PROVISIONING_DEVICE_ADMIN_PACKAGE_CHECKSUM": "<BASE64URL_SHA256_OF_APK>",
  "android.app.extra.PROVISIONING_DEVICE_ADMIN_SIGNATURE_CHECKSUM": "<BASE64URL_SHA256_OF_SIGNING_CERT>",
  "android.app.extra.PROVISIONING_LEAVE_ALL_SYSTEM_APPS_ENABLED": true
}
```

### Kiosk Lock-Task & Recovery Workflow

1. Provision the panel as Device Owner and import the `workdeck-panel-provision-v1` JSON bundle (including optional `ota_public_key_hex` and `pinned_cert_sha256` trust anchors).
2. Allowlist the panel agent (and any approved room-controller package) via `DeviceOwnerManager.setKioskLockTaskPackages(...)`.
3. During unattended 24/7 operation:
   - Transient network or server outages automatically recover via `ReconnectBackoffPolicy` (1s–60s jittered exponential backoff), surfacing a `DEGRADED` status badge after 5 consecutive failures.
   - Power interruptions or `panel.device.reboot` actions automatically restore `AgentWebSocketService` via `BootCompletedReceiver`.
   - Remote fleet operators can inspect `connection_degraded`, `consecutive_reconnect_failures`, battery/thermal telemetry, and OTA readiness via `panel.health.inspect`, clear stale cache via `panel.cache.clear`, restart the app via `panel.app.restart`, or deploy signed monotonic updates via `panel.ota.verify` / `panel.ota.install`.

---

## Permissions & Connecting to `workdeck-server`

1. Open **Workdeck Panel Agent** on the conference panel.
2. Enter (or click **Import Provisioning JSON** to load a `workdeck-panel-provision-v1` bundle):
   - **Panel ID**: e.g. `panel-conf-a` (represented canonically as `workgraph://endpoint/panel-conf-a`)
   - **Room Name**: e.g. `Conference Room A`
   - **Server URL**: `wss://workdeck.example.com` (the agent automatically connects to `/ws/agent/{panel_id}` with zero query parameters; optional enrollment token is sent only inside the first-frame `agent_hello` JSON message).
   - For local loopback development (`ws://127.0.0.1:8080` or `ws://localhost:8080`), cleartext `ws://` is allowed automatically; for local lab testing, enable **Allow local dev cleartext ws://** explicitly.
3. Tap **Connect Agent**.
4. Configure optional permissions according to role:
   - **Wireless Cast Receiver only**: Tap **Open Wireless Cast Receiver** immediately — no Accessibility or MediaProjection permissions required.
   - **Consent-First Remote Support**: Tap **Open Accessibility Settings** to enable *Workdeck Consent-First Remote Input*, and tap **Start Screen Sharing** when ready to stream panel video to an approved session.

---

## Wire Protocol Summary (`/ws/agent/{panel_id}`)

- **Text frames**: UTF-8 JSON tagged with `"type"` (`agent_hello`, `heartbeat`, `action_result`, `consent_decision`, `cast_state`, `session_status`, `pong` from agent; `hello_ack`, `action_request`, `consent_prompt`, `telepane_control`, `cast_session_start`, `cast_session_stop`, `ping` from server).
- **Binary frames (`Telepane` `EncodedVideoFrame`)**: Fixed **40-byte big-endian header** (byte-for-byte compatible with `telepane-proto::encode_video_frame`) followed by raw H.264 Annex-B (`0`), VP8 (`1`), or JPEG (`2`) payload:
  - `[0..4)`: ASCII magic `TPVF` (`0x54 0x50 0x56 0x46`)
  - `[4]`: `version` (`1`)
  - `[5]`: `codec` (`0=H264`, `1=VP8`, `2=JPEG`)
  - `[6]`: `rotation` (`0=0°`, `1=90°`, `2=180°`, `3=270°`)
  - `[7]`: `flags` (`0x01`=keyframe; upper bits must be `0`)
  - `[8..12)`: `display_id` (`u32` BE)
  - `[12..20)`: `sequence` (`u64` BE)
  - `[20..28)`: `timestamp_us` (`u64` BE)
  - `[28..32)`: `width` (`u32` BE)
  - `[32..36)`: `height` (`u32` BE)
  - `[36..40)`: `payload_len` (`u32` BE)
  - `[40..40+payload_len)`: raw encoded frame bytes (max `512 KiB`).

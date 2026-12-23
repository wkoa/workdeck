// SPDX-License-Identifier: MIT OR Apache-2.0
package org.workdeck.panelagent.protocol

import kotlinx.serialization.ExperimentalSerializationApi
import kotlinx.serialization.SerialName
import kotlinx.serialization.Serializable
import kotlinx.serialization.json.Json
import kotlinx.serialization.json.JsonClassDiscriminator

/**
 * Shared JSON serializer matching workdeck-server's serde tagged-enum wire contract.
 */
@OptIn(ExperimentalSerializationApi::class)
val WireJson: Json = Json {
    ignoreUnknownKeys = true
    encodeDefaults = true
    explicitNulls = false
    classDiscriminator = "type"
}

const val WIRE_PROTOCOL_VERSION: Int = 1

@Serializable
data class AgentCapabilities(
    @SerialName("device_owner") val deviceOwner: Boolean = false,
    @SerialName("accessibility") val accessibility: Boolean = false,
    @SerialName("media_projection") val mediaProjection: Boolean = false,
    @SerialName("cast_receiver") val castReceiver: Boolean = true,
    @SerialName("native_rust_core") val nativeRustCore: Boolean = false,
)

@Serializable
data class PanelTelemetry(
    @SerialName("battery_pct") val batteryPct: Int = -1,
    @SerialName("is_charging") val isCharging: Boolean = false,
    @SerialName("temperature_c") val temperatureC: Double? = null,
    @SerialName("in_meeting") val inMeeting: Boolean = false,
    @SerialName("active_cast_code") val activeCastCode: String? = null,
    @SerialName("display_width") val displayWidth: Int = 0,
    @SerialName("display_height") val displayHeight: Int = 0,
    @SerialName("uptime_sec") val uptimeSec: Long = 0L,
)

@Serializable
enum class ActionStatus {
    @SerialName("succeeded") SUCCEEDED,
    @SerialName("denied") DENIED,
    @SerialName("failed") FAILED,
    @SerialName("requires_consent") REQUIRES_CONSENT,
    @SerialName("unsupported") UNSUPPORTED,
}

@Serializable
enum class ConsentOutcome {
    @SerialName("approved") APPROVED,
    @SerialName("rejected") REJECTED,
    @SerialName("revoked") REVOKED,
    @SerialName("expired") EXPIRED,
}

@Serializable
enum class SessionMode {
    @SerialName("remote_control") REMOTE_CONTROL,
    @SerialName("screen_view") SCREEN_VIEW,
    @SerialName("wireless_cast") WIRELESS_CAST,
}

@Serializable
enum class CastReceiverMode {
    @SerialName("idle") IDLE,
    @SerialName("receiver_ready") RECEIVER_READY,
    @SerialName("receiving") RECEIVING,
    @SerialName("sharing") SHARING,
    @SerialName("stopped") STOPPED,
}

/**
 * Messages sent from the Android panel agent to workdeck-server over `/ws/agent/{panel_id}`.
 */
@Serializable
sealed interface AgentEnvelope

@Serializable
@SerialName("agent_hello")
data class AgentHello(
    @SerialName("protocol_version") val protocolVersion: Int = WIRE_PROTOCOL_VERSION,
    @SerialName("panel_id") val panelId: String,
    @SerialName("endpoint_uri") val endpointUri: String,
    @SerialName("room_name") val roomName: String,
    @SerialName("model") val model: String,
    @SerialName("manufacturer") val manufacturer: String,
    @SerialName("android_api_level") val androidApiLevel: Int,
    @SerialName("app_version") val appVersion: String,
    @SerialName("version_code") val versionCode: Long,
    @SerialName("auth_token") val authToken: String? = null,
    @SerialName("capabilities") val capabilities: AgentCapabilities,
    @SerialName("telemetry") val telemetry: PanelTelemetry,
) : AgentEnvelope

@Serializable
@SerialName("heartbeat")
data class AgentHeartbeat(
    @SerialName("panel_id") val panelId: String,
    @SerialName("timestamp_ms") val timestampMs: Long,
    @SerialName("capabilities") val capabilities: AgentCapabilities,
    @SerialName("telemetry") val telemetry: PanelTelemetry,
    @SerialName("active_session_id") val activeSessionId: String? = null,
) : AgentEnvelope

@Serializable
@SerialName("action_result")
data class ActionResult(
    @SerialName("action_id") val actionId: String,
    @SerialName("command") val command: String,
    @SerialName("status") val status: ActionStatus,
    @SerialName("code") val code: String,
    @SerialName("message") val message: String,
    @SerialName("details") val details: Map<String, String> = emptyMap(),
    @SerialName("completed_at_ms") val completedAtMs: Long,
) : AgentEnvelope

@Serializable
@SerialName("consent_decision")
data class ConsentDecision(
    @SerialName("session_id") val sessionId: String,
    @SerialName("request_id") val requestId: String,
    @SerialName("decision") val decision: ConsentOutcome,
    @SerialName("reason") val reason: String,
    @SerialName("decided_at_ms") val decidedAtMs: Long,
    @SerialName("expires_at_ms") val expiresAtMs: Long? = null,
) : AgentEnvelope

@Serializable
@SerialName("cast_state")
data class CastStateReport(
    @SerialName("mode") val mode: CastReceiverMode,
    @SerialName("cast_code") val castCode: String? = null,
    @SerialName("room_name") val roomName: String,
    @SerialName("session_id") val sessionId: String? = null,
    @SerialName("presenter_name") val presenterName: String? = null,
) : AgentEnvelope

@Serializable
@SerialName("session_status")
data class SessionStatusReport(
    @SerialName("session_id") val sessionId: String,
    @SerialName("state") val state: String,
    @SerialName("detail") val detail: String,
) : AgentEnvelope

@Serializable
@SerialName("pong")
data class PongMessage(
    @SerialName("nonce") val nonce: String,
    @SerialName("timestamp_ms") val timestampMs: Long,
) : AgentEnvelope

/**
 * Messages sent from workdeck-server to the Android panel agent over `/ws/agent/{panel_id}`.
 */
@Serializable
sealed interface ServerEnvelope

@Serializable
@SerialName("hello_ack")
data class HelloAck(
    @SerialName("accepted") val accepted: Boolean,
    @SerialName("panel_id") val panelId: String,
    @SerialName("server_time_ms") val serverTimeMs: Long,
    @SerialName("heartbeat_interval_ms") val heartbeatIntervalMs: Long = 15_000L,
    @SerialName("trusted_ota_public_key_hex") val trustedOtaPublicKeyHex: String? = null,
    @SerialName("pinned_apk_cert_sha256") val pinnedApkCertSha256: String? = null,
    @SerialName("reason") val reason: String? = null,
) : ServerEnvelope

@Serializable
@SerialName("action_request")
data class ActionRequest(
    @SerialName("action_id") val actionId: String,
    @SerialName("command") val command: String,
    @SerialName("actor") val actor: String = "system",
    @SerialName("args") val args: Map<String, String> = emptyMap(),
    @SerialName("requested_at_ms") val requestedAtMs: Long = 0L,
) : ServerEnvelope

@Serializable
@SerialName("consent_prompt")
data class ConsentPrompt(
    @SerialName("session_id") val sessionId: String,
    @SerialName("request_id") val requestId: String,
    @SerialName("mode") val mode: SessionMode = SessionMode.REMOTE_CONTROL,
    @SerialName("requester_name") val requesterName: String,
    @SerialName("requester_id") val requesterId: String,
    @SerialName("reason") val reason: String,
    @SerialName("capabilities_requested") val capabilitiesRequested: List<String> = emptyList(),
    @SerialName("timeout_sec") val timeoutSec: Int = 60,
    @SerialName("issued_at_ms") val issuedAtMs: Long = 0L,
    @SerialName("signature_hex") val signatureHex: String? = null,
) : ServerEnvelope

@Serializable
@SerialName("telepane_control")
data class TelepaneControl(
    @SerialName("session_id") val sessionId: String,
    @SerialName("event") val event: TelepaneEvent,
) : ServerEnvelope

@Serializable
@SerialName("cast_session_start")
data class CastSessionStart(
    @SerialName("session_id") val sessionId: String,
    @SerialName("cast_code") val castCode: String,
    @SerialName("presenter_name") val presenterName: String,
    @SerialName("codec") val codec: String = "jpeg",
) : ServerEnvelope

@Serializable
@SerialName("cast_session_stop")
data class CastSessionStop(
    @SerialName("session_id") val sessionId: String,
    @SerialName("reason") val reason: String = "Presenter stopped casting",
) : ServerEnvelope

@Serializable
@SerialName("ping")
data class PingMessage(
    @SerialName("nonce") val nonce: String,
    @SerialName("timestamp_ms") val timestampMs: Long = 0L,
) : ServerEnvelope

@Serializable
enum class TouchAction {
    @SerialName("down") DOWN,
    @SerialName("move") MOVE,
    @SerialName("up") UP,
    @SerialName("cancel") CANCEL,
}

@Serializable
enum class SystemAction {
    @SerialName("home") HOME,
    @SerialName("back") BACK,
    @SerialName("recents") RECENTS,
    @SerialName("power_toggle") POWER_TOGGLE,
    @SerialName("volume_up") VOLUME_UP,
    @SerialName("volume_down") VOLUME_DOWN,
    @SerialName("volume_mute") VOLUME_MUTE,
    @SerialName("wake_screen") WAKE_SCREEN,
    @SerialName("switch_input_source") SWITCH_INPUT_SOURCE,
}

@OptIn(ExperimentalSerializationApi::class)
@Serializable
@JsonClassDiscriminator("kind")
sealed interface TelepaneEvent

@Serializable
@SerialName("touch_event")
data class TouchEvent(
    @SerialName("action") val action: TouchAction,
    @SerialName("pointer_id") val pointerId: Int = 0,
    @SerialName("x_norm") val xNorm: Float,
    @SerialName("y_norm") val yNorm: Float,
    @SerialName("pressure") val pressure: Float = 1.0f,
    @SerialName("timestamp_ms") val timestampMs: Long = 0L,
) : TelepaneEvent

@Serializable
@SerialName("system_action")
data class SystemActionEvent(
    @SerialName("action") val action: SystemAction,
) : TelepaneEvent

@Serializable
@SerialName("text_sequence")
data class TextSequenceEvent(
    @SerialName("text") val text: String,
) : TelepaneEvent

@Serializable
@SerialName("clipboard_text")
data class ClipboardTextEvent(
    @SerialName("text") val text: String,
) : TelepaneEvent

@Serializable
@SerialName("session_close")
data class SessionCloseEvent(
    @SerialName("reason") val reason: String = "Session closed by remote operator",
) : TelepaneEvent

@Serializable
@SerialName("keep_alive")
data class KeepAliveEvent(
    @SerialName("timestamp_ms") val timestampMs: Long = 0L,
) : TelepaneEvent

/**
 * Signed Weir OTA manifest contract verified prior to any silent APK installation.
 */
@Serializable
data class WeirOtaManifest(
    @SerialName("schema_version") val schemaVersion: Int = 1,
    @SerialName("package_name") val packageName: String,
    @SerialName("channel") val channel: String,
    @SerialName("version_code") val versionCode: Long,
    @SerialName("version_name") val versionName: String,
    @SerialName("min_sdk") val minSdk: Int,
    @SerialName("artifact_url") val artifactUrl: String = "",
    @SerialName("sha256_hex") val sha256Hex: String,
    @SerialName("signing_cert_sha256") val signingCertSha256: String,
    @SerialName("published_at_ms") val publishedAtMs: Long,
    @SerialName("signature_hex") val signatureHex: String,
)

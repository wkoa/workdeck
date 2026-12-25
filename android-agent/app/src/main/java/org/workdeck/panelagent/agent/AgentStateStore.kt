// SPDX-License-Identifier: MIT OR Apache-2.0
package org.workdeck.panelagent.agent

import kotlinx.coroutines.channels.BufferOverflow
import kotlinx.coroutines.flow.MutableSharedFlow
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.SharedFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asSharedFlow
import kotlinx.coroutines.flow.asStateFlow
import org.workdeck.panelagent.capture.CastPinPolicy
import org.workdeck.panelagent.protocol.CastReceiverMode
import org.workdeck.panelagent.protocol.CastStateReport
import org.workdeck.panelagent.protocol.ConsentDecision
import org.workdeck.panelagent.protocol.EncodedVideoFrame

enum class ConnectionState {
    DISCONNECTED,
    CONNECTING,
    CONNECTED,
    ERROR,
}

data class ConnectionStatusSnapshot(
    val state: ConnectionState = ConnectionState.DISCONNECTED,
    val detail: String = "Idle",
    val activeUrl: String? = null,
    val lastHeartbeatMs: Long = 0L,
    val consecutiveFailures: Int = 0,
    val isDegraded: Boolean = false,
)

data class CastReceiverState(
    val mode: CastReceiverMode = CastReceiverMode.IDLE,
    val castCode: String? = null,
    val roomName: String = "",
    val sessionId: String? = null,
    val presenterName: String? = null,
    val codec: String = "jpeg",
)

/**
 * Process-local reactive bus shared between `AgentWebSocketService`, `ScreenCaptureService`,
 * `PanelAccessibilityService`, `CastReceiverActivity`, and `MainActivity`.
 */
object AgentRuntimeState {
    private val _connection = MutableStateFlow(ConnectionStatusSnapshot())
    val connection: StateFlow<ConnectionStatusSnapshot> = _connection.asStateFlow()

    private val _screenCaptureActive = MutableStateFlow(false)
    val screenCaptureActive: StateFlow<Boolean> = _screenCaptureActive.asStateFlow()

    private val _accessibilityConnected = MutableStateFlow(false)
    val accessibilityConnected: StateFlow<Boolean> = _accessibilityConnected.asStateFlow()

    private val _castReceiverState = MutableStateFlow(CastReceiverState())
    val castReceiverState: StateFlow<CastReceiverState> = _castReceiverState.asStateFlow()

    // Bounded conflated/drop-oldest stream for incoming wireless cast video frames.
    private val _incomingCastFrames = MutableSharedFlow<EncodedVideoFrame>(
        replay = 0,
        extraBufferCapacity = 4,
        onBufferOverflow = BufferOverflow.DROP_OLDEST,
    )
    val incomingCastFrames: SharedFlow<EncodedVideoFrame> = _incomingCastFrames.asSharedFlow()

    // Consent manager singleton bound to safety callbacks.
    @Volatile
    private var onConsentRevokedListener: ((sessionId: String, reason: String) -> Unit)? = null

    val consentManager: ConsentStateManager = ConsentStateManager(
        onRevoked = { sessionId, reason ->
            onConsentRevokedListener?.invoke(sessionId, reason)
        },
    )

    // Shared wireless cast PIN lifecycle & brute-force lockout policy.
    val castPinPolicy: CastPinPolicy = CastPinPolicy()

    fun setOnConsentRevokedListener(listener: ((sessionId: String, reason: String) -> Unit)?) {
        onConsentRevokedListener = listener
    }

    fun updateConnection(snapshot: ConnectionStatusSnapshot) {
        _connection.value = snapshot
    }

    fun setScreenCaptureActive(active: Boolean) {
        _screenCaptureActive.value = active
    }

    fun setAccessibilityConnected(connected: Boolean) {
        _accessibilityConnected.value = connected
    }

    fun updateCastReceiverState(state: CastReceiverState) {
        _castReceiverState.value = state
    }

    // Transport hooks wired by AgentWebSocketService while running.
    @Volatile
    private var outboundFrameSink: ((EncodedVideoFrame) -> Boolean)? = null

    @Volatile
    private var castStateSink: ((CastStateReport) -> Unit)? = null

    @Volatile
    private var consentDecisionSink: ((ConsentDecision) -> Unit)? = null

    fun setTransportHooks(
        frameSink: ((EncodedVideoFrame) -> Boolean)?,
        castSink: ((CastStateReport) -> Unit)?,
        consentSink: ((ConsentDecision) -> Unit)?,
    ) {
        outboundFrameSink = frameSink
        castStateSink = castSink
        consentDecisionSink = consentSink
    }

    fun sendOutboundVideoFrame(frame: EncodedVideoFrame): Boolean =
        outboundFrameSink?.invoke(frame) ?: false

    fun reportCastState(report: CastStateReport) {
        castStateSink?.invoke(report)
    }

    fun sendConsentDecision(decision: ConsentDecision) {
        consentDecisionSink?.invoke(decision)
    }

    fun emitIncomingCastFrame(frame: EncodedVideoFrame) {
        _incomingCastFrames.tryEmit(frame)
    }
}

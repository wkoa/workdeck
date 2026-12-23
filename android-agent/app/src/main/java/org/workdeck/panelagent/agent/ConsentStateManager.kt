// SPDX-License-Identifier: MIT OR Apache-2.0
package org.workdeck.panelagent.agent

import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow
import org.workdeck.panelagent.bridge.RustBridge
import org.workdeck.panelagent.protocol.ConsentDecision
import org.workdeck.panelagent.protocol.ConsentOutcome
import org.workdeck.panelagent.protocol.ConsentPrompt
import org.workdeck.panelagent.protocol.SessionMode

data class ActiveConsentGrant(
    val sessionId: String,
    val requestId: String,
    val mode: SessionMode,
    val requesterName: String,
    val requesterId: String,
    val capabilities: Set<String>,
    val approvedAtMs: Long,
    val expiresAtMs: Long,
)

data class ConsentUiState(
    val pendingPrompt: ConsentPrompt? = null,
    val activeGrant: ActiveConsentGrant? = null,
)

/**
 * Consent-first gatekeeper for remote screen sharing and input injection.
 *
 * Non-negotiable security invariants:
 * 1. Remote touch, system actions, text, and clipboard injection remain STRICTLY BLOCKED
 *    unless an explicit, non-expired `ActiveConsentGrant` matches both `sessionId` and capability.
 * 2. Prompts NEVER auto-approve.
 * 3. Disconnecting from the control plane or revoking consent immediately invalidates the grant
 *    and invokes the `onRevoked` hook so all active touch strokes are cancelled cleanly.
 */
class ConsentStateManager(
    private val clockMs: () -> Long = System::currentTimeMillis,
    private val onRevoked: (sessionId: String, reason: String) -> Unit = { _, _ -> },
) {
    private val lock = Any()
    private val _state = MutableStateFlow(ConsentUiState())
    val state: StateFlow<ConsentUiState> = _state.asStateFlow()

    fun onPromptReceived(prompt: ConsentPrompt) {
        synchronized(lock) {
            _state.value = _state.value.copy(pendingPrompt = prompt)
        }
    }

    fun approvePending(
        requestId: String,
        durationMs: Long = DEFAULT_GRANT_DURATION_MS,
    ): ConsentDecision? {
        val now = clockMs()
        val clampedDuration = durationMs.coerceIn(MIN_GRANT_DURATION_MS, MAX_GRANT_DURATION_MS)
        synchronized(lock) {
            val prompt = _state.value.pendingPrompt ?: return null
            if (prompt.requestId != requestId) return null

            val grantedCaps = if (prompt.capabilitiesRequested.isEmpty()) {
                defaultCapabilitiesForMode(prompt.mode)
            } else {
                prompt.capabilitiesRequested.toSet()
            }
            val expiresAt = now + clampedDuration
            val grant = ActiveConsentGrant(
                sessionId = prompt.sessionId,
                requestId = prompt.requestId,
                mode = prompt.mode,
                requesterName = prompt.requesterName,
                requesterId = prompt.requesterId,
                capabilities = grantedCaps,
                approvedAtMs = now,
                expiresAtMs = expiresAt,
            )
            _state.value = ConsentUiState(pendingPrompt = null, activeGrant = grant)
            return ConsentDecision(
                sessionId = prompt.sessionId,
                requestId = prompt.requestId,
                decision = ConsentOutcome.APPROVED,
                reason = "Explicitly approved on conference panel",
                decidedAtMs = now,
                expiresAtMs = expiresAt,
            )
        }
    }

    fun rejectPending(
        requestId: String,
        reason: String = "Rejected on conference panel",
    ): ConsentDecision? {
        val now = clockMs()
        synchronized(lock) {
            val prompt = _state.value.pendingPrompt ?: return null
            if (prompt.requestId != requestId) return null
            _state.value = _state.value.copy(pendingPrompt = null)
            return ConsentDecision(
                sessionId = prompt.sessionId,
                requestId = prompt.requestId,
                decision = ConsentOutcome.REJECTED,
                reason = reason,
                decidedAtMs = now,
            )
        }
    }

    fun revokeActive(reason: String = "Revoked on conference panel"): ConsentDecision? {
        val now = clockMs()
        val revokedGrant: ActiveConsentGrant
        synchronized(lock) {
            val current = _state.value.activeGrant ?: return null
            revokedGrant = current
            _state.value = _state.value.copy(activeGrant = null)
        }
        onRevoked(revokedGrant.sessionId, reason)
        return ConsentDecision(
            sessionId = revokedGrant.sessionId,
            requestId = revokedGrant.requestId,
            decision = ConsentOutcome.REVOKED,
            reason = reason,
            decidedAtMs = now,
        )
    }

    fun closeSession(sessionId: String, reason: String): Boolean {
        val shouldInvokeCallback: Boolean
        synchronized(lock) {
            val current = _state.value.activeGrant
            val pending = _state.value.pendingPrompt
            shouldInvokeCallback = current != null && current.sessionId == sessionId
            _state.value = ConsentUiState(
                pendingPrompt = if (pending?.sessionId == sessionId) null else pending,
                activeGrant = if (shouldInvokeCallback) null else current,
            )
        }
        if (shouldInvokeCallback) {
            onRevoked(sessionId, reason)
        }
        return shouldInvokeCallback
    }

    fun onDisconnected(reason: String = "WebSocket disconnected") {
        val activeSessionId: String?
        synchronized(lock) {
            activeSessionId = _state.value.activeGrant?.sessionId
            _state.value = ConsentUiState(pendingPrompt = null, activeGrant = null)
        }
        if (activeSessionId != null) {
            onRevoked(activeSessionId, reason)
        }
    }

    fun isSessionApproved(sessionId: String): Boolean {
        val now = clockMs()
        val expiredGrant = checkExpiryAndGetGrant(now)
        if (expiredGrant != null) {
            onRevoked(expiredGrant.sessionId, "Consent grant expired")
            return false
        }
        val grant = _state.value.activeGrant ?: return false
        return RustBridge.checkConsentWindow(
            sessionId = sessionId,
            approvedSessionId = grant.sessionId,
            expiresAtMs = grant.expiresAtMs,
            nowEpochMs = now,
        )
    }

    fun isCapabilityApproved(sessionId: String, capability: String): Boolean {
        val now = clockMs()
        val expiredGrant = checkExpiryAndGetGrant(now)
        if (expiredGrant != null) {
            onRevoked(expiredGrant.sessionId, "Consent grant expired")
            return false
        }
        val grant = _state.value.activeGrant ?: return false
        val windowValid = RustBridge.checkConsentWindow(
            sessionId = sessionId,
            approvedSessionId = grant.sessionId,
            expiresAtMs = grant.expiresAtMs,
            nowEpochMs = now,
        )
        return windowValid && capability in grant.capabilities
    }

    fun activeSessionId(): String? {
        val now = clockMs()
        val expiredGrant = checkExpiryAndGetGrant(now)
        if (expiredGrant != null) {
            onRevoked(expiredGrant.sessionId, "Consent grant expired")
            return null
        }
        return _state.value.activeGrant?.sessionId
    }

    private fun checkExpiryAndGetGrant(nowMs: Long): ActiveConsentGrant? {
        synchronized(lock) {
            val current = _state.value.activeGrant ?: return null
            if (nowMs >= current.expiresAtMs) {
                _state.value = _state.value.copy(activeGrant = null)
                return current
            }
            return null
        }
    }

    companion object {
        const val CAP_SCREEN_VIEW = "screen_view"
        const val CAP_TOUCH_INPUT = "touch_input"
        const val CAP_SYSTEM_ACTIONS = "system_actions"
        const val CAP_TEXT_INPUT = "text_input"
        const val CAP_CLIPBOARD = "clipboard"

        const val MIN_GRANT_DURATION_MS = 60_000L // 1 minute
        const val DEFAULT_GRANT_DURATION_MS = 15 * 60_000L // 15 minutes
        const val MAX_GRANT_DURATION_MS = 60 * 60_000L // 1 hour

        private fun defaultCapabilitiesForMode(mode: SessionMode): Set<String> = when (mode) {
            SessionMode.REMOTE_CONTROL -> setOf(
                CAP_SCREEN_VIEW,
                CAP_TOUCH_INPUT,
                CAP_SYSTEM_ACTIONS,
                CAP_TEXT_INPUT,
                CAP_CLIPBOARD,
            )
            SessionMode.SCREEN_VIEW -> setOf(CAP_SCREEN_VIEW)
            SessionMode.WIRELESS_CAST -> emptySet()
        }
    }
}

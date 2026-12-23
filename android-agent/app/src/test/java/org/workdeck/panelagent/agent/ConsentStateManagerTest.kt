// SPDX-License-Identifier: MIT OR Apache-2.0
package org.workdeck.panelagent.agent

import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertTrue
import org.junit.Test
import org.workdeck.panelagent.protocol.ConsentOutcome
import org.workdeck.panelagent.protocol.ConsentPrompt
import org.workdeck.panelagent.protocol.SessionMode

class ConsentStateManagerTest {
    @Test
    fun inputRemainsBlockedUntilExplicitApprovalAndRevokesCleanlyOnDisconnect() {
        var nowMs = 1_000_000L
        val revokedSessions = mutableListOf<String>()
        val manager = ConsentStateManager(
            clockMs = { nowMs },
            onRevoked = { sessionId, _ -> revokedSessions.add(sessionId) },
        )

        // Strictly blocked prior to prompt or approval.
        assertFalse(manager.isSessionApproved("sess-1"))
        assertFalse(manager.isCapabilityApproved("sess-1", ConsentStateManager.CAP_TOUCH_INPUT))

        val prompt = ConsentPrompt(
            sessionId = "sess-1",
            requestId = "req-1",
            mode = SessionMode.REMOTE_CONTROL,
            requesterName = "Alice",
            requesterId = "alice@example.com",
            reason = "Support check",
            capabilitiesRequested = listOf(
                ConsentStateManager.CAP_SCREEN_VIEW,
                ConsentStateManager.CAP_TOUCH_INPUT,
            ),
        )
        manager.onPromptReceived(prompt)

        // Still blocked while prompt is merely pending.
        assertFalse(manager.isSessionApproved("sess-1"))

        val decision = manager.approvePending("req-1", durationMs = 120_000L)
        assertNotNull(decision)
        assertEquals(ConsentOutcome.APPROVED, decision?.decision)
        assertTrue(manager.isCapabilityApproved("sess-1", ConsentStateManager.CAP_TOUCH_INPUT))
        assertFalse(manager.isCapabilityApproved("sess-1", ConsentStateManager.CAP_SYSTEM_ACTIONS))
        assertFalse(manager.isCapabilityApproved("other-session", ConsentStateManager.CAP_TOUCH_INPUT))

        // Disconnect immediately revokes and triggers stroke cancellation callback.
        manager.onDisconnected("network_drop")
        assertFalse(manager.isSessionApproved("sess-1"))
        assertEquals(listOf("sess-1"), revokedSessions)
    }

    @Test
    fun expiredGrantAutomaticallyBlocksAndRevokes() {
        var nowMs = 10_000L
        val revoked = mutableListOf<String>()
        val manager = ConsentStateManager(
            clockMs = { nowMs },
            onRevoked = { sessionId, _ -> revoked.add(sessionId) },
        )

        manager.onPromptReceived(
            ConsentPrompt(
                sessionId = "sess-exp",
                requestId = "req-exp",
                mode = SessionMode.REMOTE_CONTROL,
                requesterName = "Bob",
                requesterId = "bob@example.com",
                reason = "Test expiry",
            ),
        )
        manager.approvePending("req-exp", durationMs = 60_000L)
        assertTrue(manager.isSessionApproved("sess-exp"))

        nowMs += 60_001L
        assertFalse(manager.isSessionApproved("sess-exp"))
        assertEquals(listOf("sess-exp"), revoked)
    }
}

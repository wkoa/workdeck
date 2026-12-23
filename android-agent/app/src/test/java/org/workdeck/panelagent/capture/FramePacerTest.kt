// SPDX-License-Identifier: MIT OR Apache-2.0
package org.workdeck.panelagent.capture

import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

class FramePacerTest {
    @Test
    fun enforcesMinIntervalSkipsIdenticalAndRefreshesOnIdleTimeout() {
        val pacer = FramePacer(minIntervalMs = 66L, maxIdleIntervalMs = 1_000L)

        // First frame always emits.
        assertTrue(pacer.shouldEmit(nowMs = 1_000L, contentHash = 111L))
        assertEquals(0L, pacer.markEmitted(nowMs = 1_000L, contentHash = 111L))

        // Faster than minIntervalMs -> suppressed even if content changed.
        assertFalse(pacer.shouldEmit(nowMs = 1_030L, contentHash = 222L))

        // After minIntervalMs with identical content -> suppressed.
        assertFalse(pacer.shouldEmit(nowMs = 1_200L, contentHash = 111L))

        // After minIntervalMs with changed content -> emitted.
        assertTrue(pacer.shouldEmit(nowMs = 1_200L, contentHash = 222L))
        assertEquals(1L, pacer.markEmitted(nowMs = 1_200L, contentHash = 222L))

        // Static content emitted again once maxIdleIntervalMs elapses.
        assertTrue(pacer.shouldEmit(nowMs = 2_250L, contentHash = 222L))
        assertEquals(2L, pacer.markEmitted(nowMs = 2_250L, contentHash = 222L))
    }
}

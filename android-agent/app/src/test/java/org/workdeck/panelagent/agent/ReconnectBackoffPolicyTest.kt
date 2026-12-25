// SPDX-License-Identifier: MIT OR Apache-2.0
package org.workdeck.panelagent.agent

import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertThrows
import org.junit.Assert.assertTrue
import org.junit.Test

class ReconnectBackoffPolicyTest {
    @Test
    fun exponentialGrowthCapsAtMaxDelayWithoutOverflow() {
        val policy = ReconnectBackoffPolicy(
            initialDelayMs = 1_000L,
            maxDelayMs = 60_000L,
            jitterRatio = 0.0,
        )

        assertEquals(0, policy.consecutiveFailures)
        assertFalse(policy.isDegraded)
        assertEquals(1_000L, policy.nextDelayMs())

        val expectedSequence = listOf(
            1_000L,
            2_000L,
            4_000L,
            8_000L,
            16_000L,
            32_000L,
            60_000L,
            60_000L,
            60_000L,
        )

        for ((index, expectedDelay) in expectedSequence.withIndex()) {
            val actualDelay = policy.recordFailure()
            assertEquals("Failure #${index + 1} delay mismatch", expectedDelay, actualDelay)
            assertEquals(index + 1, policy.consecutiveFailures)
            assertEquals(expectedDelay, policy.nextDelayMs())
        }

        // Prolonged outage must never overflow Long or exceed maxDelayMs.
        repeat(100) {
            assertEquals(60_000L, policy.recordFailure())
        }
        assertEquals(60_000L, policy.baseDelayMs(1_000_000))
    }

    @Test
    fun deterministicJitterStaysStrictlyWithinBounds() {
        var sample = 0.0
        val policy = ReconnectBackoffPolicy(
            initialDelayMs = 1_000L,
            maxDelayMs = 60_000L,
            jitterRatio = 0.2,
            jitterSample = { sample },
        )

        // At 1st failure (base = 1_000ms): negative jitter clamps cleanly at initialDelayMs.
        sample = -1.0
        assertEquals(1_000L, policy.recordFailure())
        sample = 0.0
        assertEquals(1_000L, policy.nextDelayMs())
        sample = 1.0
        assertEquals(1_200L, policy.nextDelayMs())

        // Advance to 3rd failure (base = 4_000ms): +/- 20% => [3_200ms, 4_800ms].
        policy.recordFailure() // 2nd -> base 2_000ms
        sample = 0.0
        assertEquals(4_000L, policy.recordFailure()) // 3rd -> base 4_000ms
        sample = -1.0
        assertEquals(3_200L, policy.nextDelayMs())
        sample = 1.0
        assertEquals(4_800L, policy.nextDelayMs())
        sample = Double.NaN
        assertEquals(4_000L, policy.nextDelayMs())
        sample = 5.0
        assertEquals(4_800L, policy.nextDelayMs())
        sample = -5.0
        assertEquals(3_200L, policy.nextDelayMs())

        // Advance to max cap (7th failure, base = 60_000ms): positive jitter clamps at maxDelayMs.
        repeat(4) { policy.recordFailure() }
        assertEquals(7, policy.consecutiveFailures)
        sample = -1.0
        assertEquals(48_000L, policy.nextDelayMs())
        sample = 0.0
        assertEquals(60_000L, policy.nextDelayMs())
        sample = 1.0
        assertEquals(60_000L, policy.nextDelayMs())

        // Default random jitter always stays within [initialDelayMs, maxDelayMs].
        val randomPolicy = ReconnectBackoffPolicy()
        repeat(200) {
            val d = randomPolicy.recordFailure()
            assertTrue("Delay $d below initialDelayMs", d >= randomPolicy.initialDelayMs)
            assertTrue("Delay $d above maxDelayMs", d <= randomPolicy.maxDelayMs)
        }
    }

    @Test
    fun degradedThresholdTriggersAtFiveAndResetsOnConnected() {
        val policy = ReconnectBackoffPolicy(
            initialDelayMs = 1_000L,
            maxDelayMs = 60_000L,
            jitterRatio = 0.0,
            degradedThreshold = 5,
        )

        repeat(4) { attempt ->
            policy.recordFailure()
            assertEquals(attempt + 1, policy.consecutiveFailures)
            assertFalse("Should not be degraded at failure #${attempt + 1}", policy.isDegraded)
        }

        val fifthDelay = policy.recordFailure()
        assertEquals(16_000L, fifthDelay)
        assertEquals(5, policy.consecutiveFailures)
        assertTrue("Expected degraded state at 5 consecutive failures", policy.isDegraded)

        policy.recordFailure()
        assertEquals(6, policy.consecutiveFailures)
        assertTrue(policy.isDegraded)

        // Successful authenticated handshake clears failure count, degraded status, and backoff.
        policy.recordConnected()
        assertEquals(0, policy.consecutiveFailures)
        assertFalse(policy.isDegraded)
        assertEquals(1_000L, policy.nextDelayMs())

        // Subsequent failure restarts from initialDelayMs.
        assertEquals(1_000L, policy.recordFailure())
        assertEquals(1, policy.consecutiveFailures)
        assertFalse(policy.isDegraded)
    }

    @Test
    fun rejectsInvalidConfigurationParameters() {
        assertThrows(IllegalArgumentException::class.java) {
            ReconnectBackoffPolicy(initialDelayMs = 0L)
        }
        assertThrows(IllegalArgumentException::class.java) {
            ReconnectBackoffPolicy(initialDelayMs = 5_000L, maxDelayMs = 1_000L)
        }
        assertThrows(IllegalArgumentException::class.java) {
            ReconnectBackoffPolicy(jitterRatio = -0.1)
        }
        assertThrows(IllegalArgumentException::class.java) {
            ReconnectBackoffPolicy(jitterRatio = 1.5)
        }
        assertThrows(IllegalArgumentException::class.java) {
            ReconnectBackoffPolicy(jitterRatio = Double.NaN)
        }
        assertThrows(IllegalArgumentException::class.java) {
            ReconnectBackoffPolicy(degradedThreshold = 0)
        }
    }
}

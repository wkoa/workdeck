// SPDX-License-Identifier: MIT OR Apache-2.0
package org.workdeck.panelagent.agent

import kotlin.math.roundToLong
import kotlin.random.Random

/**
 * Bounded exponential backoff and degraded-health watchdog policy for 24/7 unattended
 * conference room panel WebSocket reconnection.
 *
 * Progression (with default 1s initial, 60s cap, zero jitter):
 * 1st failure -> 1s, 2nd -> 2s, 3rd -> 4s, 4th -> 8s, 5th -> 16s (degraded),
 * 6th -> 32s, 7th+ -> 60s (capped).
 */
class ReconnectBackoffPolicy(
    val initialDelayMs: Long = DEFAULT_INITIAL_DELAY_MS,
    val maxDelayMs: Long = DEFAULT_MAX_DELAY_MS,
    val jitterRatio: Double = DEFAULT_JITTER_RATIO,
    val degradedThreshold: Int = DEFAULT_DEGRADED_THRESHOLD,
    private val jitterSample: () -> Double = { Random.nextDouble(-1.0, 1.0) },
) {
    private val lock = Any()
    private var _consecutiveFailures: Int = 0

    init {
        require(initialDelayMs > 0L) { "initialDelayMs must be positive" }
        require(maxDelayMs >= initialDelayMs) { "maxDelayMs must be >= initialDelayMs" }
        require(!jitterRatio.isNaN() && jitterRatio in 0.0..1.0) {
            "jitterRatio must be within [0.0, 1.0]"
        }
        require(degradedThreshold >= 1) { "degradedThreshold must be >= 1" }
    }

    /**
     * Number of consecutive connection or handshake failures since the last authenticated connect.
     */
    val consecutiveFailures: Int
        get() = synchronized(lock) { _consecutiveFailures }

    /**
     * Signals degraded control-plane health once [consecutiveFailures] reaches [degradedThreshold],
     * allowing the watchdog notification and UI status banner to surface prolonged outages.
     */
    val isDegraded: Boolean
        get() = synchronized(lock) { _consecutiveFailures >= degradedThreshold }

    /**
     * Records a connection/handshake failure and returns the next bounded, jittered retry delay
     * in milliseconds.
     */
    fun recordFailure(): Long = synchronized(lock) {
        if (_consecutiveFailures < Int.MAX_VALUE) {
            _consecutiveFailures += 1
        }
        computeDelayLocked(_consecutiveFailures)
    }

    /**
     * Resets failure count and degraded health state after a verified `HelloAck` handshake.
     */
    fun recordConnected() {
        synchronized(lock) {
            _consecutiveFailures = 0
        }
    }

    /**
     * Computes the bounded, jittered reconnect delay in milliseconds for the current failure count
     * without mutating policy state.
     */
    fun nextDelayMs(): Long = synchronized(lock) {
        computeDelayLocked(_consecutiveFailures)
    }

    /**
     * Computes the deterministic unjittered exponential base delay for a given failure count,
     * capped strictly at [maxDelayMs] without integer overflow.
     */
    fun baseDelayMs(failureCount: Int = consecutiveFailures): Long {
        val exponent = (failureCount - 1).coerceAtLeast(0)
        var delay = initialDelayMs
        for (step in 0 until exponent) {
            if (delay >= maxDelayMs) return maxDelayMs
            delay = if (delay > maxDelayMs / 2L) maxDelayMs else delay * 2L
        }
        return delay.coerceIn(initialDelayMs, maxDelayMs)
    }

    private fun computeDelayLocked(failureCount: Int): Long {
        val base = baseDelayMs(failureCount)
        if (jitterRatio == 0.0) {
            return base
        }
        val rawSample = jitterSample()
        val sample = if (rawSample.isNaN()) 0.0 else rawSample.coerceIn(-1.0, 1.0)
        val delta = (base.toDouble() * jitterRatio * sample).roundToLong()
        val candidate = if (delta > 0L && base > Long.MAX_VALUE - delta) {
            maxDelayMs
        } else {
            base + delta
        }
        return candidate.coerceIn(initialDelayMs, maxDelayMs)
    }

    companion object {
        const val DEFAULT_INITIAL_DELAY_MS: Long = 1_000L
        const val DEFAULT_MAX_DELAY_MS: Long = 60_000L
        const val DEFAULT_JITTER_RATIO: Double = 0.2
        const val DEFAULT_DEGRADED_THRESHOLD: Int = 5
    }
}

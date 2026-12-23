// SPDX-License-Identifier: MIT OR Apache-2.0
package org.workdeck.panelagent.capture

/**
 * Adaptive frame pacer for panel screen capture.
 *
 * Enforces `minIntervalMs` to avoid saturating the WebSocket during high-motion updates,
 * skips redundant identical frames, and forces a periodic keep-alive frame after
 * `maxIdleIntervalMs` so remote viewers stay synchronized even on static slides.
 */
class FramePacer(
    val minIntervalMs: Long = DEFAULT_MIN_INTERVAL_MS,
    val maxIdleIntervalMs: Long = DEFAULT_MAX_IDLE_INTERVAL_MS,
) {
    init {
        require(minIntervalMs >= 0L) { "minIntervalMs must be >= 0" }
        require(maxIdleIntervalMs >= minIntervalMs) {
            "maxIdleIntervalMs ($maxIdleIntervalMs) must be >= minIntervalMs ($minIntervalMs)"
        }
    }

    private var lastEmitMs: Long = Long.MIN_VALUE
    private var lastContentHash: Long = 0L
    private var hasEmitted: Boolean = false
    private var nextSequence: Long = 0L

    fun shouldEmit(
        nowMs: Long,
        contentHash: Long,
        forceKeyframe: Boolean = false,
    ): Boolean {
        if (!hasEmitted) return true
        val elapsed = (nowMs - lastEmitMs).coerceAtLeast(0L)
        if (forceKeyframe) {
            return elapsed >= minIntervalMs || elapsed == 0L
        }
        if (elapsed < minIntervalMs) return false
        if (contentHash != lastContentHash) return true
        return elapsed >= maxIdleIntervalMs
    }

    fun markEmitted(nowMs: Long, contentHash: Long): Long {
        hasEmitted = true
        lastEmitMs = nowMs
        lastContentHash = contentHash
        val seq = nextSequence
        nextSequence += 1L
        return seq
    }

    fun reset() {
        hasEmitted = false
        lastEmitMs = Long.MIN_VALUE
        lastContentHash = 0L
        nextSequence = 0L
    }

    companion object {
        const val DEFAULT_MIN_INTERVAL_MS: Long = 66L // ~15 fps upper bound
        const val DEFAULT_MAX_IDLE_INTERVAL_MS: Long = 1_000L // 1 fps static refresh

        /**
         * Fast sampled FNV-1a 64-bit fingerprint over raw pixel/frame bytes for change detection.
         */
        fun sampleHash(bytes: ByteArray, length: Int = bytes.size): Long {
            val bound = length.coerceIn(0, bytes.size)
            if (bound == 0) return 0L
            val step = (bound / 256).coerceAtLeast(1)
            var hash = -3750763034362895579L // 0xcbf29ce484222325
            var i = 0
            while (i < bound) {
                hash = hash xor (bytes[i].toLong() and 0xFFL)
                hash *= 1099511628211L // 0x100000001b3
                i += step
            }
            return hash
        }
    }
}

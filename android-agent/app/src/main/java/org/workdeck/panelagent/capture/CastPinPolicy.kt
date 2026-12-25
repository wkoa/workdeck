// SPDX-License-Identifier: MIT OR Apache-2.0
package org.workdeck.panelagent.capture

import java.security.MessageDigest
import java.security.SecureRandom
import java.util.Locale

/**
 * Outcome of verifying a presenter-supplied wireless cast PIN against [CastPinPolicy].
 */
sealed interface CastPinVerificationResult {
    /** PIN matched via constant-time comparison and was within its active rotation TTL. */
    data object Matched : CastPinVerificationResult

    /** PIN did not match; records failure count and remaining attempts prior to lockout. */
    data class Rejected(
        val failedAttempts: Int,
        val remainingAttempts: Int,
    ) : CastPinVerificationResult

    /** Brute-force lockout is active; verification is blocked until [lockedUntilMs]. */
    data class LockedOut(
        val retryAfterMs: Long,
        val lockedUntilMs: Long,
    ) : CastPinVerificationResult

    /** PIN exceeded its rotation TTL and has been automatically rotated to a fresh code. */
    data object Expired : CastPinVerificationResult
}

/**
 * Security policy governing 6-digit wireless casting PIN lifecycle on unattended conference panels.
 *
 * Guarantees:
 * - Cryptographically random 6-digit ASCII PIN generation via [SecureRandom].
 * - Configurable automatic rotation TTL (default 15 minutes).
 * - Constant-time comparison via [MessageDigest.isEqual] to eliminate timing side channels.
 * - Brute-force lockout after [maxFailedAttempts] (default 5) consecutive invalid submissions
 *   for [lockoutDurationMs] (default 60 seconds).
 */
class CastPinPolicy(
    val rotationTtlMs: Long = DEFAULT_ROTATION_TTL_MS,
    val maxFailedAttempts: Int = DEFAULT_MAX_FAILED_ATTEMPTS,
    val lockoutDurationMs: Long = DEFAULT_LOCKOUT_DURATION_MS,
    private val clockMs: () -> Long = System::currentTimeMillis,
    private val secureRandom: SecureRandom = SecureRandom(),
) {
    private val lock = Any()
    private var activePin: String
    private var _issuedAtMs: Long
    private var _failedAttempts: Int = 0
    private var _lockedUntilMs: Long = 0L

    init {
        require(rotationTtlMs > 0L) { "rotationTtlMs must be positive" }
        require(maxFailedAttempts >= 1) { "maxFailedAttempts must be >= 1" }
        require(lockoutDurationMs > 0L) { "lockoutDurationMs must be positive" }
        activePin = generateSixDigitPin(secureRandom)
        _issuedAtMs = clockMs()
    }

    val failedAttempts: Int
        get() = synchronized(lock) { _failedAttempts }

    val issuedAtMs: Long
        get() = synchronized(lock) { _issuedAtMs }

    val expiresAtMs: Long
        get() = synchronized(lock) { _issuedAtMs + rotationTtlMs }

    val lockedUntilMs: Long
        get() = synchronized(lock) { _lockedUntilMs }

    /**
     * Returns true when the current PIN has reached or exceeded its [rotationTtlMs].
     */
    fun isExpired(nowMs: Long = clockMs()): Boolean = synchronized(lock) {
        nowMs >= _issuedAtMs + rotationTtlMs
    }

    /**
     * Returns remaining milliseconds before the active PIN expires, or `0` if already expired.
     */
    fun remainingTtlMs(nowMs: Long = clockMs()): Long = synchronized(lock) {
        ((_issuedAtMs + rotationTtlMs) - nowMs).coerceAtLeast(0L)
    }

    /**
     * Returns true while brute-force cooldown lockout is actively blocking PIN verification.
     */
    fun isLockedOut(nowMs: Long = clockMs()): Boolean = synchronized(lock) {
        _lockedUntilMs > 0L && nowMs < _lockedUntilMs
    }

    /**
     * Returns remaining lockout cooldown milliseconds, or `0` if not locked out.
     */
    fun lockoutRemainingMs(nowMs: Long = clockMs()): Long = synchronized(lock) {
        if (_lockedUntilMs > 0L && nowMs < _lockedUntilMs) {
            _lockedUntilMs - nowMs
        } else {
            0L
        }
    }

    /**
     * Returns the currently valid 6-digit PIN, automatically rotating to a fresh code if the
     * previous PIN has exceeded [rotationTtlMs]. Auto-rotation preserves any active brute-force
     * lockout window.
     */
    fun currentPin(nowMs: Long = clockMs()): String = synchronized(lock) {
        if (nowMs >= _issuedAtMs + rotationTtlMs) {
            rotateLockedPreservingLockout(nowMs)
        }
        activePin
    }

    /**
     * Explicitly rotates to a fresh, distinct 6-digit PIN (e.g., on-site operator tap or after a
     * cast session ends) and resets failure/lockout state.
     */
    fun rotatePin(nowMs: Long = clockMs()): String = synchronized(lock) {
        activePin = nextDistinctPinLocked()
        _issuedAtMs = nowMs
        _failedAttempts = 0
        _lockedUntilMs = 0L
        activePin
    }

    /**
     * Adopts an externally generated valid 6-digit PIN (e.g., passed via `CastReceiverActivity`
     * launch intent), resets the TTL from [nowMs], and clears failure/lockout state.
     */
    fun adoptPin(pin: String, nowMs: Long = clockMs()): String = synchronized(lock) {
        require(isValidSixDigitPin(pin)) { "Cast PIN must be exactly 6 ASCII digits" }
        activePin = pin
        _issuedAtMs = nowMs
        _failedAttempts = 0
        _lockedUntilMs = 0L
        activePin
    }

    /**
     * Verifies a candidate cast PIN using constant-time byte comparison while enforcing
     * brute-force lockout and automatic TTL expiration.
     */
    fun verifyPin(candidate: String, nowMs: Long = clockMs()): CastPinVerificationResult =
        synchronized(lock) {
            if (_lockedUntilMs > 0L) {
                if (nowMs < _lockedUntilMs) {
                    return CastPinVerificationResult.LockedOut(
                        retryAfterMs = _lockedUntilMs - nowMs,
                        lockedUntilMs = _lockedUntilMs,
                    )
                }
                // Cooldown elapsed: restore normal verification window.
                _lockedUntilMs = 0L
                _failedAttempts = 0
            }

            if (nowMs >= _issuedAtMs + rotationTtlMs) {
                rotateLockedPreservingLockout(nowMs)
                _failedAttempts = 0
                return CastPinVerificationResult.Expired
            }

            if (constantTimePinEquals(activePin, candidate)) {
                _failedAttempts = 0
                return CastPinVerificationResult.Matched
            }

            _failedAttempts += 1
            if (_failedAttempts >= maxFailedAttempts) {
                _lockedUntilMs = nowMs + lockoutDurationMs
                return CastPinVerificationResult.LockedOut(
                    retryAfterMs = lockoutDurationMs,
                    lockedUntilMs = _lockedUntilMs,
                )
            }

            return CastPinVerificationResult.Rejected(
                failedAttempts = _failedAttempts,
                remainingAttempts = maxFailedAttempts - _failedAttempts,
            )
        }

    private fun rotateLockedPreservingLockout(nowMs: Long) {
        activePin = nextDistinctPinLocked()
        _issuedAtMs = nowMs
    }

    private fun nextDistinctPinLocked(): String {
        val previous = activePin
        var candidate = generateSixDigitPin(secureRandom)
        var attempts = 0
        while (candidate == previous && attempts < MAX_DISTINCT_RETRIES) {
            candidate = generateSixDigitPin(secureRandom)
            attempts += 1
        }
        return candidate
    }

    companion object {
        const val PIN_LENGTH: Int = 6
        const val DEFAULT_ROTATION_TTL_MS: Long = 15L * 60L * 1_000L
        const val DEFAULT_MAX_FAILED_ATTEMPTS: Int = 5
        const val DEFAULT_LOCKOUT_DURATION_MS: Long = 60_000L

        private const val PIN_UPPER_BOUND: Int = 1_000_000
        private const val MAX_DISTINCT_RETRIES: Int = 8

        /**
         * Generates a cryptographically random zero-padded 6-digit ASCII PIN (`000000`–`999999`).
         */
        fun generateSixDigitPin(random: SecureRandom = SecureRandom()): String {
            val number = random.nextInt(PIN_UPPER_BOUND)
            return String.format(Locale.US, "%06d", number)
        }

        /**
         * Returns true if [pin] is non-null and consists of exactly 6 ASCII decimal digits.
         */
        fun isValidSixDigitPin(pin: String?): Boolean {
            if (pin == null || pin.length != PIN_LENGTH) return false
            for (ch in pin) {
                if (ch !in '0'..'9') return false
            }
            return true
        }

        /**
         * Compares two PIN strings in constant time using [MessageDigest.isEqual].
         */
        fun constantTimePinEquals(expected: String, candidate: String): Boolean {
            if (!isValidSixDigitPin(expected)) return false
            val expectedBytes = expected.toByteArray(Charsets.UTF_8)
            val candidateBytes = candidate.toByteArray(Charsets.UTF_8)
            return MessageDigest.isEqual(expectedBytes, candidateBytes)
        }
    }
}

// SPDX-License-Identifier: MIT OR Apache-2.0
package org.workdeck.panelagent.capture

import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNotEquals
import org.junit.Assert.assertThrows
import org.junit.Assert.assertTrue
import org.junit.Test
import java.security.SecureRandom

class CastPinPolicyTest {
    private class FixedSequenceSecureRandom(private val values: IntArray) : SecureRandom() {
        private var cursor = 0

        override fun nextInt(bound: Int): Int {
            val next = values[cursor % values.size]
            cursor += 1
            return next.mod(bound)
        }
    }

    @Test
    fun generatesSixDigitAsciiPinsIncludingLeadingZeros() {
        val digitPattern = Regex("^[0-9]{6}$")
        repeat(200) {
            val pin = CastPinPolicy.generateSixDigitPin()
            assertTrue("Generated PIN '$pin' must be 6 ASCII digits", digitPattern.matches(pin))
            assertTrue(CastPinPolicy.isValidSixDigitPin(pin))
        }

        val deterministicRandom = FixedSequenceSecureRandom(intArrayOf(0, 42, 999_999))
        assertEquals("000000", CastPinPolicy.generateSixDigitPin(deterministicRandom))
        assertEquals("000042", CastPinPolicy.generateSixDigitPin(deterministicRandom))
        assertEquals("999999", CastPinPolicy.generateSixDigitPin(deterministicRandom))

        assertFalse(CastPinPolicy.isValidSixDigitPin(null))
        assertFalse(CastPinPolicy.isValidSixDigitPin(""))
        assertFalse(CastPinPolicy.isValidSixDigitPin("12345"))
        assertFalse(CastPinPolicy.isValidSixDigitPin("1234567"))
        assertFalse(CastPinPolicy.isValidSixDigitPin("123 45"))
        assertFalse(CastPinPolicy.isValidSixDigitPin("12345a"))
    }

    @Test
    fun constantTimeVerificationMatchesExactPinAndResetsFailuresOnMatch() {
        val nowMs = 1_000_000L
        val policy = CastPinPolicy(clockMs = { nowMs })
        val activePin = policy.currentPin()
        val wrongPin = if (activePin == "000000") "000001" else "000000"

        assertTrue(CastPinPolicy.constantTimePinEquals(activePin, activePin))
        assertFalse(CastPinPolicy.constantTimePinEquals(activePin, wrongPin))
        assertFalse(CastPinPolicy.constantTimePinEquals(activePin, "$activePin "))
        assertFalse(CastPinPolicy.constantTimePinEquals(activePin, ""))

        // Two wrong attempts followed by a valid PIN should succeed and reset failedAttempts.
        val firstFail = policy.verifyPin(wrongPin) as CastPinVerificationResult.Rejected
        assertEquals(1, firstFail.failedAttempts)
        assertEquals(4, firstFail.remainingAttempts)

        val secondFail = policy.verifyPin("bad") as CastPinVerificationResult.Rejected
        assertEquals(2, secondFail.failedAttempts)
        assertEquals(3, secondFail.remainingAttempts)

        assertEquals(CastPinVerificationResult.Matched, policy.verifyPin(activePin))
        assertEquals(0, policy.failedAttempts)
        assertFalse(policy.isLockedOut())
    }

    @Test
    fun rotatesAutomaticallyUponTtlExpiryAndRejectsExpiredPin() {
        var nowMs = 50_000L
        val ttlMs = CastPinPolicy.DEFAULT_ROTATION_TTL_MS // 15 minutes
        val policy = CastPinPolicy(
            rotationTtlMs = ttlMs,
            clockMs = { nowMs },
        )

        val initialPin = policy.currentPin()
        assertEquals(50_000L, policy.issuedAtMs)
        assertEquals(50_000L + ttlMs, policy.expiresAtMs)

        // 1ms before TTL expiry: still valid.
        nowMs += ttlMs - 1L
        assertFalse(policy.isExpired())
        assertEquals(1L, policy.remainingTtlMs())
        assertEquals(initialPin, policy.currentPin())
        assertEquals(CastPinVerificationResult.Matched, policy.verifyPin(initialPin))

        // At exact TTL boundary: verifyPin rejects as Expired and auto-rotates.
        nowMs += 1L
        assertTrue(policy.isExpired())
        assertEquals(0L, policy.remainingTtlMs())
        assertEquals(CastPinVerificationResult.Expired, policy.verifyPin(initialPin))

        val rotatedPin = policy.currentPin()
        assertNotEquals(initialPin, rotatedPin)
        assertTrue(CastPinPolicy.isValidSixDigitPin(rotatedPin))
        assertFalse(policy.isExpired())
        assertEquals(CastPinVerificationResult.Matched, policy.verifyPin(rotatedPin))
        assertTrue(policy.verifyPin(initialPin) is CastPinVerificationResult.Rejected)

        // Calling currentPin() after the next TTL elapses also auto-rotates cleanly.
        nowMs += ttlMs
        assertTrue(policy.isExpired())
        val thirdPin = policy.currentPin()
        assertNotEquals(rotatedPin, thirdPin)
        assertFalse(policy.isExpired())
        assertEquals(CastPinVerificationResult.Matched, policy.verifyPin(thirdPin))
    }

    @Test
    fun locksOutAfterFiveFailuresAndRecoversAfterCooldown() {
        var nowMs = 100_000L
        val policy = CastPinPolicy(
            rotationTtlMs = 15L * 60L * 1_000L,
            maxFailedAttempts = 5,
            lockoutDurationMs = 60_000L,
            clockMs = { nowMs },
        )

        val validPin = policy.currentPin()
        val wrongPin = if (validPin == "111111") "222222" else "111111"

        for (attempt in 1..4) {
            val rejected = policy.verifyPin(wrongPin) as CastPinVerificationResult.Rejected
            assertEquals(attempt, rejected.failedAttempts)
            assertEquals(5 - attempt, rejected.remainingAttempts)
            assertFalse(policy.isLockedOut())
        }

        // 5th consecutive failure triggers a 60s brute-force lockout.
        val lockout = policy.verifyPin(wrongPin) as CastPinVerificationResult.LockedOut
        assertEquals(60_000L, lockout.retryAfterMs)
        assertEquals(160_000L, lockout.lockedUntilMs)
        assertTrue(policy.isLockedOut())
        assertEquals(60_000L, policy.lockoutRemainingMs())

        // Even the valid PIN must be blocked during cooldown.
        nowMs = 130_000L
        val midLockout = policy.verifyPin(validPin) as CastPinVerificationResult.LockedOut
        assertEquals(30_000L, midLockout.retryAfterMs)
        assertEquals(160_000L, midLockout.lockedUntilMs)
        assertTrue(policy.isLockedOut())

        // Still locked out 1ms prior to cooldown expiry.
        nowMs = 159_999L
        val edgeLockout = policy.verifyPin(validPin) as CastPinVerificationResult.LockedOut
        assertEquals(1L, edgeLockout.retryAfterMs)

        // Cooldown complete at +60_000ms: valid PIN matches again and failures reset.
        nowMs = 160_000L
        assertFalse(policy.isLockedOut())
        assertEquals(0L, policy.lockoutRemainingMs())
        assertEquals(CastPinVerificationResult.Matched, policy.verifyPin(validPin))
        assertEquals(0, policy.failedAttempts)
    }

    @Test
    fun expiryAutoRotationPreservesLockoutWhileManualRotateResetsState() {
        var nowMs = 10_000L
        val policy = CastPinPolicy(
            rotationTtlMs = 20_000L,
            maxFailedAttempts = 5,
            lockoutDurationMs = 60_000L,
            clockMs = { nowMs },
        )

        val pin1 = policy.currentPin()
        val wrong = if (pin1 == "000000") "999999" else "000000"
        repeat(5) { policy.verifyPin(wrong) }
        assertTrue(policy.isLockedOut())

        // Advance past PIN TTL while lockout is still active: code rotates, lockout stays enforced.
        nowMs = 35_000L
        val pin2 = policy.currentPin()
        assertNotEquals(pin1, pin2)
        assertTrue(policy.isLockedOut())
        assertTrue(policy.verifyPin(pin2) is CastPinVerificationResult.LockedOut)

        // Explicit physical-panel operator rotation issues a fresh PIN and clears lockout.
        val pin3 = policy.rotatePin()
        assertNotEquals(pin2, pin3)
        assertFalse(policy.isLockedOut())
        assertEquals(0, policy.failedAttempts)
        assertEquals(CastPinVerificationResult.Matched, policy.verifyPin(pin3))
    }

    @Test
    fun adoptPinValidatesFormatAndRejectsInvalidConstructorParams() {
        val nowMs = 5_000L
        val policy = CastPinPolicy(clockMs = { nowMs })
        assertEquals("042819", policy.adoptPin("042819"))
        assertEquals(CastPinVerificationResult.Matched, policy.verifyPin("042819"))

        assertThrows(IllegalArgumentException::class.java) {
            policy.adoptPin("12345")
        }
        assertThrows(IllegalArgumentException::class.java) {
            policy.adoptPin("abcdef")
        }
        assertThrows(IllegalArgumentException::class.java) {
            CastPinPolicy(rotationTtlMs = 0L)
        }
        assertThrows(IllegalArgumentException::class.java) {
            CastPinPolicy(maxFailedAttempts = 0)
        }
        assertThrows(IllegalArgumentException::class.java) {
            CastPinPolicy(lockoutDurationMs = 0L)
        }
    }
}

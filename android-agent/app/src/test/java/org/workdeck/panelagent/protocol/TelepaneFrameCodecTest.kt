// SPDX-License-Identifier: MIT OR Apache-2.0
package org.workdeck.panelagent.protocol

import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Test

class TelepaneFrameCodecTest {
    @Test
    fun roundTripMatchesCanonical40ByteTelepaneHeader() {
        val original = EncodedVideoFrame(
            codec = VideoCodec.JPEG,
            keyframe = true,
            rotation = FrameRotation.ROTATION_90,
            displayId = 2,
            sequence = 42L,
            timestampUs = 1_234_567L,
            width = 1920,
            height = 1080,
            payload = byteArrayOf(0xFF.toByte(), 0xD8.toByte(), 0x01, 0x02),
        )

        val wire = TelepaneFrameCodec.encode(original)
        assertEquals(TelepaneFrameCodec.HEADER_BYTES + 4, wire.size)
        assertEquals(40, TelepaneFrameCodec.HEADER_BYTES)
        assertEquals('T'.code.toByte(), wire[0])
        assertEquals('P'.code.toByte(), wire[1])
        assertEquals('V'.code.toByte(), wire[2])
        assertEquals('F'.code.toByte(), wire[3])
        assertEquals(1.toByte(), wire[4])
        assertEquals(2.toByte(), wire[5]) // JPEG = 2 in telepane-proto
        assertEquals(1.toByte(), wire[6]) // Deg90 = 1
        assertEquals(1.toByte(), wire[7]) // keyframe = 1

        val decoded = TelepaneFrameCodec.decode(wire).getOrThrow()
        assertEquals(original, decoded)
    }

    @Test
    fun rejectsTruncatedBadMagicAndInvalidFlags() {
        assertTrue(TelepaneFrameCodec.decode(ByteArray(10)).isFailure)

        val sample = TelepaneFrameCodec.encode(
            EncodedVideoFrame(
                codec = VideoCodec.H264,
                keyframe = false,
                sequence = 1L,
                timestampUs = 100L,
                width = 640,
                height = 360,
                payload = byteArrayOf(0x00, 0x00, 0x00, 0x01),
            ),
        )

        val badMagic = sample.copyOf().apply { this[0] = 'X'.code.toByte() }
        assertTrue(TelepaneFrameCodec.decode(badMagic).isFailure)

        val badFlags = sample.copyOf().apply { this[7] = 0x02 }
        assertTrue(TelepaneFrameCodec.decode(badFlags).isFailure)
    }
}

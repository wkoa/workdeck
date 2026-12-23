// SPDX-License-Identifier: MIT OR Apache-2.0
package org.workdeck.panelagent.capture

import org.junit.Assert.assertArrayEquals
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

class H264FrameInspectorTest {
    @Test
    fun extractsSpsPpsAndIdrFromFourByteAnnexBStartCodes() {
        val sps = byteArrayOf(0x67, 0x42, 0x00, 0x1F, 0x9A.toByte())
        val pps = byteArrayOf(0x68, 0xCE.toByte(), 0x3C, 0x80.toByte())
        val idr = byteArrayOf(0x65, 0x88.toByte(), 0x84.toByte(), 0x21)

        val payload = concat(
            START_CODE_4,
            sps,
            START_CODE_4,
            pps,
            START_CODE_4,
            idr,
        )

        val info = H264FrameInspector.inspect(payload)
        assertTrue(info.isValid)
        assertTrue(info.hasSps)
        assertTrue(info.hasPps)
        assertTrue(info.isKeyframe)
        assertFalse(info.isConfigOnly)
        assertEquals(
            listOf(H264NalUnitType.SPS, H264NalUnitType.PPS, H264NalUnitType.IDR),
            info.nalTypes,
        )
        assertArrayEquals(sps, info.spsBytes)
        assertArrayEquals(pps, info.ppsBytes)
    }

    @Test
    fun parsesThreeByteAndMixedStartCodesWithAudAndSei() {
        val aud = byteArrayOf(0x09, 0xF0.toByte())
        val sei = byteArrayOf(0x06, 0x05, 0x04, 0xAA.toByte())
        val sps = byteArrayOf(0x27, 0x64, 0x00, 0x28)
        val pps = byteArrayOf(0x28, 0xEE.toByte(), 0x3C)
        val idr = byteArrayOf(0x25, 0xB8.toByte(), 0x01)

        val payload = concat(
            START_CODE_3,
            aud,
            START_CODE_3,
            sei,
            START_CODE_4,
            sps,
            START_CODE_3,
            pps,
            START_CODE_3,
            idr,
        )

        val info = H264FrameInspector.inspect(payload)
        assertTrue(info.isValid)
        assertTrue(info.hasSps)
        assertTrue(info.hasPps)
        assertTrue(info.isKeyframe)
        assertEquals(
            listOf(
                H264NalUnitType.AUD,
                H264NalUnitType.SEI,
                H264NalUnitType.SPS,
                H264NalUnitType.PPS,
                H264NalUnitType.IDR,
            ),
            info.nalTypes,
        )
        assertArrayEquals(sps, info.spsBytes)
        assertArrayEquals(pps, info.ppsBytes)
    }

    @Test
    fun detectsNonIdrPFrameAsNonKeyframe() {
        val pSlice = byteArrayOf(0x41, 0x9A.toByte(), 0x24, 0x6C)
        val payload = concat(START_CODE_3, pSlice)

        val info = H264FrameInspector.inspect(payload)
        assertTrue(info.isValid)
        assertFalse(info.hasSps)
        assertFalse(info.hasPps)
        assertFalse(info.isKeyframe)
        assertFalse(info.isConfigOnly)
        assertEquals(listOf(H264NalUnitType.NON_IDR), info.nalTypes)
        assertNull(info.spsBytes)
        assertNull(info.ppsBytes)
    }

    @Test
    fun identifiesParameterSetConfigOnlyPacket() {
        val sps = byteArrayOf(0x67, 0x42, 0xC0.toByte(), 0x1E)
        val pps = byteArrayOf(0x68, 0xCE.toByte(), 0x06, 0xE2.toByte())
        val payload = concat(START_CODE_4, sps, START_CODE_4, pps)

        val info = H264FrameInspector.inspect(payload)
        assertTrue(info.isValid)
        assertTrue(info.hasSps)
        assertTrue(info.hasPps)
        assertFalse(info.isKeyframe)
        assertTrue(info.isConfigOnly)
        assertNotNull(info.spsBytes)
        assertNotNull(info.ppsBytes)
    }

    @Test
    fun rejectsEmptyStartCodeLessAndMalformedPayloadsWithoutThrowing() {
        val empty = H264FrameInspector.inspect(ByteArray(0))
        assertFalse(empty.isValid)
        assertTrue(empty.nalTypes.isEmpty())
        assertFalse(empty.isKeyframe)

        val tooShort = H264FrameInspector.inspect(byteArrayOf(0x00, 0x00, 0x01))
        assertFalse(tooShort.isValid)

        val jpegLike = byteArrayOf(
            0xFF.toByte(),
            0xD8.toByte(),
            0xFF.toByte(),
            0xE0.toByte(),
            0x00,
            0x10,
            0x4A,
            0x46,
        )
        assertFalse(H264FrameInspector.inspect(jpegLike).isValid)

        // Non-zero garbage before start code violates Annex-B B.1.1 and must be rejected.
        val garbagePrefix = concat(byteArrayOf(0xFF.toByte(), 0xD8.toByte()), START_CODE_4, byteArrayOf(0x65, 0x01))
        assertFalse(H264FrameInspector.inspect(garbagePrefix).isValid)

        // Bare start code with zero NAL bytes following.
        assertFalse(H264FrameInspector.inspect(START_CODE_4).isValid)

        // forbidden_zero_bit set (0x80) in NAL header.
        val forbiddenBit = concat(START_CODE_4, byteArrayOf(0x85.toByte(), 0x01, 0x02))
        assertFalse(H264FrameInspector.inspect(forbiddenBit).isValid)
    }

    @Test
    fun toAnnexBPrependsStartCodeIdempotently() {
        val rawSps = byteArrayOf(0x67, 0x42, 0x00, 0x1F)
        val prefixed = H264FrameInspector.toAnnexB(rawSps)
        assertArrayEquals(concat(START_CODE_4, rawSps), prefixed)
        assertArrayEquals(prefixed, H264FrameInspector.toAnnexB(prefixed))
    }

    companion object {
        private val START_CODE_3 = byteArrayOf(0x00, 0x00, 0x01)
        private val START_CODE_4 = byteArrayOf(0x00, 0x00, 0x00, 0x01)

        private fun concat(vararg chunks: ByteArray): ByteArray {
            val total = chunks.sumOf { it.size }
            val out = ByteArray(total)
            var offset = 0
            for (chunk in chunks) {
                System.arraycopy(chunk, 0, out, offset, chunk.size)
                offset += chunk.size
            }
            return out
        }
    }
}

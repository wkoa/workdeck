// SPDX-License-Identifier: MIT OR Apache-2.0
package org.workdeck.panelagent.capture

/**
 * Standard ITU-T H.264 / AVC Network Abstraction Layer (NAL) unit types inspected in Annex-B
 * casting payloads.
 */
enum class H264NalUnitType(val code: Int) {
    NON_IDR(1),
    IDR(5),
    SEI(6),
    SPS(7),
    PPS(8),
    AUD(9),
    OTHER(-1);

    companion object {
        fun fromCode(code: Int): H264NalUnitType = when (code) {
            1 -> NON_IDR
            5 -> IDR
            6 -> SEI
            7 -> SPS
            8 -> PPS
            9 -> AUD
            else -> OTHER
        }
    }
}

/**
 * Inspection summary produced by [H264FrameInspector.inspect] for an encoded `VideoCodec.H264`
 * payload.
 */
data class H264FrameInfo(
    val isValid: Boolean,
    val nalTypes: List<H264NalUnitType>,
    val hasSps: Boolean,
    val hasPps: Boolean,
    val isKeyframe: Boolean,
    val spsBytes: ByteArray?,
    val ppsBytes: ByteArray?,
) {
    /** True when the payload carries parameter sets (SPS/PPS) without any picture slice. */
    val isConfigOnly: Boolean
        get() = isValid &&
            (hasSps || hasPps) &&
            !isKeyframe &&
            !nalTypes.contains(H264NalUnitType.NON_IDR)

    override fun equals(other: Any?): Boolean {
        if (this === other) return true
        if (other !is H264FrameInfo) return false
        return isValid == other.isValid &&
            nalTypes == other.nalTypes &&
            hasSps == other.hasSps &&
            hasPps == other.hasPps &&
            isKeyframe == other.isKeyframe &&
            spsBytes.contentEquals(other.spsBytes) &&
            ppsBytes.contentEquals(other.ppsBytes)
    }

    override fun hashCode(): Int {
        var result = isValid.hashCode()
        result = 31 * result + nalTypes.hashCode()
        result = 31 * result + hasSps.hashCode()
        result = 31 * result + hasPps.hashCode()
        result = 31 * result + isKeyframe.hashCode()
        result = 31 * result + (spsBytes?.contentHashCode() ?: 0)
        result = 31 * result + (ppsBytes?.contentHashCode() ?: 0)
        return result
    }

    companion object {
        val INVALID: H264FrameInfo = H264FrameInfo(
            isValid = false,
            nalTypes = emptyList(),
            hasSps = false,
            hasPps = false,
            isKeyframe = false,
            spsBytes = null,
            ppsBytes = null,
        )
    }
}

/**
 * Pure Kotlin H.264 Annex-B NAL unit inspector (`00 00 01` and `00 00 00 01` start codes).
 *
 * Used by `CastReceiverActivity` to validate incoming `VideoCodec.H264` streams, extract SPS/PPS
 * codec configuration (`csd-0` / `csd-1`), and gate initial hardware `MediaCodec` decoding on an
 * IDR keyframe without external native libraries.
 */
object H264FrameInspector {
    private data class StartCode(val startOffset: Int, val nalOffset: Int)

    fun inspect(payload: ByteArray): H264FrameInfo {
        if (payload.size < 4) {
            return H264FrameInfo.INVALID
        }

        val startCodes = mutableListOf<StartCode>()
        var i = 0
        while (i <= payload.size - 3) {
            if (payload[i] == 0.toByte() && payload[i + 1] == 0.toByte()) {
                if (i <= payload.size - 4 && payload[i + 2] == 0.toByte() && payload[i + 3] == 1.toByte()) {
                    startCodes.add(StartCode(startOffset = i, nalOffset = i + 4))
                    i += 4
                    continue
                }
                if (payload[i + 2] == 1.toByte()) {
                    startCodes.add(StartCode(startOffset = i, nalOffset = i + 3))
                    i += 3
                    continue
                }
            }
            i += 1
        }

        if (startCodes.isEmpty()) {
            return H264FrameInfo.INVALID
        }

        // Per ITU-T H.264 Annex B B.1.1, any bytes preceding the first start code must be 0x00.
        val firstStart = startCodes[0].startOffset
        for (idx in 0 until firstStart) {
            if (payload[idx] != 0.toByte()) {
                return H264FrameInfo.INVALID
            }
        }

        val nalTypes = mutableListOf<H264NalUnitType>()
        var spsBytes: ByteArray? = null
        var ppsBytes: ByteArray? = null
        var isKeyframe = false

        for (index in startCodes.indices) {
            val nalStart = startCodes[index].nalOffset
            val nalEnd = if (index + 1 < startCodes.size) {
                startCodes[index + 1].startOffset
            } else {
                payload.size
            }
            if (nalStart >= nalEnd) {
                continue
            }

            val header = payload[nalStart].toInt() and 0xFF
            // forbidden_zero_bit (MSB) must be 0 in valid H.264 NAL headers.
            if ((header and 0x80) != 0) {
                return H264FrameInfo.INVALID
            }

            val typeCode = header and 0x1F
            val nalType = H264NalUnitType.fromCode(typeCode)
            nalTypes.add(nalType)

            when (nalType) {
                H264NalUnitType.SPS -> spsBytes = payload.copyOfRange(nalStart, nalEnd)
                H264NalUnitType.PPS -> ppsBytes = payload.copyOfRange(nalStart, nalEnd)
                H264NalUnitType.IDR -> isKeyframe = true
                else -> Unit
            }
        }

        if (nalTypes.isEmpty()) {
            return H264FrameInfo.INVALID
        }

        return H264FrameInfo(
            isValid = true,
            nalTypes = nalTypes.toList(),
            hasSps = spsBytes != null,
            hasPps = ppsBytes != null,
            isKeyframe = isKeyframe,
            spsBytes = spsBytes,
            ppsBytes = ppsBytes,
        )
    }

    /**
     * Ensures [nalUnit] carries a leading 4-byte Annex-B start code (`00 00 00 01`) suitable for
     * Android `MediaFormat` `csd-0` / `csd-1` buffers.
     */
    fun toAnnexB(nalUnit: ByteArray): ByteArray {
        if (hasLeadingStartCode(nalUnit)) {
            return nalUnit.copyOf()
        }
        val out = ByteArray(4 + nalUnit.size)
        out[0] = 0
        out[1] = 0
        out[2] = 0
        out[3] = 1
        System.arraycopy(nalUnit, 0, out, 4, nalUnit.size)
        return out
    }

    private fun hasLeadingStartCode(bytes: ByteArray): Boolean {
        if (bytes.size >= 4 &&
            bytes[0] == 0.toByte() &&
            bytes[1] == 0.toByte() &&
            bytes[2] == 0.toByte() &&
            bytes[3] == 1.toByte()
        ) {
            return true
        }
        return bytes.size >= 3 &&
            bytes[0] == 0.toByte() &&
            bytes[1] == 0.toByte() &&
            bytes[2] == 1.toByte()
    }
}

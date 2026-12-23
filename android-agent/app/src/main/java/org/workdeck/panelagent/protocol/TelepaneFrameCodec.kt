// SPDX-License-Identifier: MIT OR Apache-2.0
package org.workdeck.panelagent.protocol

import java.nio.ByteBuffer
import java.nio.ByteOrder

enum class VideoCodec(val wireByte: Byte) {
    H264(0),
    VP8(1),
    JPEG(2);

    companion object {
        fun fromWireByte(value: Byte): VideoCodec? = entries.firstOrNull { it.wireByte == value }
    }
}

enum class FrameRotation(val wireByte: Byte, val degrees: Int) {
    ROTATION_0(0, 0),
    ROTATION_90(1, 90),
    ROTATION_180(2, 180),
    ROTATION_270(3, 270);

    companion object {
        fun fromWireByte(value: Byte): FrameRotation? = entries.firstOrNull { it.wireByte == value }
    }
}

data class EncodedVideoFrame(
    val codec: VideoCodec,
    val keyframe: Boolean,
    val rotation: FrameRotation = FrameRotation.ROTATION_0,
    val displayId: Int = 0,
    val sequence: Long,
    val timestampUs: Long,
    val width: Int,
    val height: Int,
    val payload: ByteArray,
) {
    override fun equals(other: Any?): Boolean {
        if (this === other) return true
        if (other !is EncodedVideoFrame) return false
        return codec == other.codec &&
            keyframe == other.keyframe &&
            rotation == other.rotation &&
            displayId == other.displayId &&
            sequence == other.sequence &&
            timestampUs == other.timestampUs &&
            width == other.width &&
            height == other.height &&
            payload.contentEquals(other.payload)
    }

    override fun hashCode(): Int {
        var result = codec.hashCode()
        result = 31 * result + keyframe.hashCode()
        result = 31 * result + rotation.hashCode()
        result = 31 * result + displayId
        result = 31 * result + sequence.hashCode()
        result = 31 * result + timestampUs.hashCode()
        result = 31 * result + width
        result = 31 * result + height
        result = 31 * result + payload.contentHashCode()
        return result
    }
}

/**
 * Binary encoder/decoder byte-for-byte compatible with `telepane_proto::encode_video_frame`.
 *
 * Fixed 40-byte big-endian header (`VIDEO_FRAME_HEADER_LEN = 40`):
 * - [0..4)   magic:        ASCII "TPVF" (0x54, 0x50, 0x56, 0x46)
 * - [4]      version:      u8 (1)
 * - [5]      codec:        u8 (0=H264, 1=VP8, 2=JPEG)
 * - [6]      rotation:     u8 (0=0, 1=90, 2=180, 3=270)
 * - [7]      flags:        u8 (0x01=keyframe; upper bits must be 0)
 * - [8..12)  display_id:   u32 big-endian
 * - [12..20) sequence:     u64 big-endian
 * - [20..28) timestamp_us: u64 big-endian
 * - [28..32) width:        u32 big-endian
 * - [32..36) height:       u32 big-endian
 * - [36..40) payload_len:  u32 big-endian
 * - [40..)   payload:      raw H.264 Annex-B / VP8 / JPEG bytes
 */
object TelepaneFrameCodec {
    val MAGIC: ByteArray = byteArrayOf(0x54, 0x50, 0x56, 0x46) // "TPVF"
    const val VERSION: Byte = 1
    const val HEADER_BYTES: Int = 40
    const val MAX_PAYLOAD_BYTES: Int = 512 * 1024 // 512 KiB matching telepane_proto::MAX_VIDEO_PACKET_BYTES
    const val MAX_DIMENSION_PX: Int = 7680

    fun encode(frame: EncodedVideoFrame): ByteArray {
        require(frame.width in 1..MAX_DIMENSION_PX) { "Invalid frame width: ${frame.width}" }
        require(frame.height in 1..MAX_DIMENSION_PX) { "Invalid frame height: ${frame.height}" }
        require(frame.displayId >= 0) { "Negative displayId: ${frame.displayId}" }
        require(frame.sequence >= 0L) { "Negative sequence: ${frame.sequence}" }
        require(frame.timestampUs >= 0L) { "Negative timestampUs: ${frame.timestampUs}" }
        require(frame.payload.isNotEmpty()) { "Frame payload must not be empty" }
        require(frame.payload.size <= MAX_PAYLOAD_BYTES) {
            "Frame payload exceeds ${MAX_PAYLOAD_BYTES} bytes: ${frame.payload.size}"
        }

        val buffer = ByteBuffer.allocate(HEADER_BYTES + frame.payload.size)
            .order(ByteOrder.BIG_ENDIAN)
        buffer.put(MAGIC)
        buffer.put(VERSION)
        buffer.put(frame.codec.wireByte)
        buffer.put(frame.rotation.wireByte)
        buffer.put(if (frame.keyframe) 1.toByte() else 0.toByte())
        buffer.putInt(frame.displayId)
        buffer.putLong(frame.sequence)
        buffer.putLong(frame.timestampUs)
        buffer.putInt(frame.width)
        buffer.putInt(frame.height)
        buffer.putInt(frame.payload.size)
        buffer.put(frame.payload)
        return buffer.array()
    }

    fun decode(bytes: ByteArray): Result<EncodedVideoFrame> {
        if (bytes.size < HEADER_BYTES) {
            return Result.failure(
                IllegalArgumentException("Truncated TPVF packet: ${bytes.size} < $HEADER_BYTES"),
            )
        }
        for (i in MAGIC.indices) {
            if (bytes[i] != MAGIC[i]) {
                return Result.failure(IllegalArgumentException("Invalid TPVF magic bytes"))
            }
        }
        val version = bytes[4]
        if (version != VERSION) {
            return Result.failure(IllegalArgumentException("Unsupported TPVF version: $version"))
        }
        val codec = VideoCodec.fromWireByte(bytes[5])
            ?: return Result.failure(IllegalArgumentException("Unsupported codec byte: ${bytes[5]}"))
        val rotation = FrameRotation.fromWireByte(bytes[6])
            ?: return Result.failure(IllegalArgumentException("Invalid rotation byte: ${bytes[6]}"))
        val flags = bytes[7]
        if (flags != 0.toByte() && flags != 1.toByte()) {
            return Result.failure(IllegalArgumentException("Invalid keyframe flags: $flags"))
        }

        val buffer = ByteBuffer.wrap(bytes, 8, HEADER_BYTES - 8).order(ByteOrder.BIG_ENDIAN)
        val displayId = buffer.int
        val sequence = buffer.long
        val timestampUs = buffer.long
        val width = buffer.int
        val height = buffer.int
        val payloadLen = buffer.int

        if (displayId < 0) {
            return Result.failure(IllegalArgumentException("Invalid display_id: $displayId"))
        }
        if (width !in 1..MAX_DIMENSION_PX || height !in 1..MAX_DIMENSION_PX) {
            return Result.failure(IllegalArgumentException("Invalid frame dimensions: ${width}x$height"))
        }
        if (payloadLen <= 0 || payloadLen > MAX_PAYLOAD_BYTES) {
            return Result.failure(IllegalArgumentException("Invalid payload length: $payloadLen"))
        }
        if (bytes.size != HEADER_BYTES + payloadLen) {
            return Result.failure(
                IllegalArgumentException(
                    "Payload length mismatch: header declares $payloadLen, packet has ${bytes.size - HEADER_BYTES}",
                ),
            )
        }

        val payload = bytes.copyOfRange(HEADER_BYTES, HEADER_BYTES + payloadLen)
        return Result.success(
            EncodedVideoFrame(
                codec = codec,
                keyframe = flags == 1.toByte(),
                rotation = rotation,
                displayId = displayId,
                sequence = sequence,
                timestampUs = timestampUs,
                width = width,
                height = height,
                payload = payload,
            ),
        )
    }
}

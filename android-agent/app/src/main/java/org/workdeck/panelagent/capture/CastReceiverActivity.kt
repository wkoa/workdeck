// SPDX-License-Identifier: MIT OR Apache-2.0
package org.workdeck.panelagent.capture

import android.graphics.BitmapFactory
import android.media.MediaCodec
import android.media.MediaFormat
import android.os.Bundle
import android.util.Log
import android.view.SurfaceHolder
import android.view.SurfaceView
import android.view.View
import android.widget.Button
import android.widget.ImageView
import android.widget.LinearLayout
import android.widget.TextView
import androidx.appcompat.app.AppCompatActivity
import androidx.lifecycle.Lifecycle
import androidx.lifecycle.lifecycleScope
import androidx.lifecycle.repeatOnLifecycle
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.delay
import kotlinx.coroutines.isActive
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import org.workdeck.panelagent.R
import org.workdeck.panelagent.agent.AgentConfigStore
import org.workdeck.panelagent.agent.AgentRuntimeState
import org.workdeck.panelagent.agent.CastReceiverState
import org.workdeck.panelagent.protocol.CastReceiverMode
import org.workdeck.panelagent.protocol.CastStateReport
import org.workdeck.panelagent.protocol.EncodedVideoFrame
import org.workdeck.panelagent.protocol.VideoCodec
import java.nio.ByteBuffer

/**
 * Full-screen wireless casting receiver for the Android conference panel.
 *
 * Operates in `cast` receiver mode WITHOUT requiring Accessibility or MediaProjection permissions.
 * Displays the conference room name and a 6-digit casting code, renders incoming JPEG or hardware
 * H.264 frames from a laptop/browser presenter, and keeps a persistent one-tap "Stop Casting"
 * control accessible to anyone physically in the room.
 */
class CastReceiverActivity : AppCompatActivity() {
    private lateinit var configStore: AgentConfigStore
    private val pinPolicy: CastPinPolicy = AgentRuntimeState.castPinPolicy

    private lateinit var surfaceCastVideo: SurfaceView
    private lateinit var imageCastFrame: ImageView
    private lateinit var layoutCastStandby: LinearLayout
    private lateinit var layoutCastActiveBar: LinearLayout
    private lateinit var textCastRoomName: TextView
    private lateinit var textCastCode: TextView
    private lateinit var textCastConnectionState: TextView
    private lateinit var textCastPresenterBanner: TextView

    private var castCode: String = ""
    private var roomName: String = ""
    private var surfaceReady: Boolean = false
    private var avcDecoder: MediaCodec? = null
    private var decoderWidth: Int = 0
    private var decoderHeight: Int = 0
    private var cachedSps: ByteArray? = null
    private var cachedPps: ByteArray? = null
    private var configuredSps: ByteArray? = null
    private var configuredPps: ByteArray? = null
    private var awaitingH264Keyframe: Boolean = true
    private var h264FramesDecoded: Long = 0L
    private var h264KeyframesDecoded: Long = 0L

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        setContentView(R.layout.activity_cast_receiver)

        configStore = AgentConfigStore(this)
        val config = configStore.load()
        roomName = config.roomName

        surfaceCastVideo = findViewById(R.id.surfaceCastVideo)
        imageCastFrame = findViewById(R.id.imageCastFrame)
        layoutCastStandby = findViewById(R.id.layoutCastStandby)
        layoutCastActiveBar = findViewById(R.id.layoutCastActiveBar)
        textCastRoomName = findViewById(R.id.textCastRoomName)
        textCastCode = findViewById(R.id.textCastCode)
        textCastConnectionState = findViewById(R.id.textCastConnectionState)
        textCastPresenterBanner = findViewById(R.id.textCastPresenterBanner)

        surfaceCastVideo.holder.addCallback(
            object : SurfaceHolder.Callback {
                override fun surfaceCreated(holder: SurfaceHolder) {
                    surfaceReady = true
                }

                override fun surfaceChanged(holder: SurfaceHolder, format: Int, w: Int, h: Int) {
                    surfaceReady = true
                }

                override fun surfaceDestroyed(holder: SurfaceHolder) {
                    surfaceReady = false
                    releaseAvcDecoder()
                }
            },
        )

        findViewById<Button>(R.id.buttonRotateCastCode).setOnClickListener {
            rotateCastCode()
        }
        findViewById<Button>(R.id.buttonExitCastReceiver).setOnClickListener {
            stopReceivingAndPublishIdle()
            finish()
        }
        findViewById<Button>(R.id.buttonStopCasting).setOnClickListener {
            stopActiveCastSession()
        }

        textCastRoomName.text = roomName
        val existingCode = intent.getStringExtra(EXTRA_CAST_CODE)
        castCode = if (existingCode != null && CastPinPolicy.isValidSixDigitPin(existingCode)) {
            pinPolicy.adoptPin(existingCode)
        } else {
            pinPolicy.rotatePin()
        }
        textCastCode.text = formatCastCode(castCode)

        publishReceiverReady()
        observeStateAndFrames()
    }

    override fun onDestroy() {
        releaseAvcDecoder()
        stopReceivingAndPublishIdle()
        super.onDestroy()
    }

    private fun observeStateAndFrames() {
        lifecycleScope.launch {
            repeatOnLifecycle(Lifecycle.State.STARTED) {
                launch {
                    AgentRuntimeState.connection.collect { snapshot ->
                        textCastConnectionState.text = "Control plane: ${snapshot.state.name} (${snapshot.detail})"
                    }
                }
                launch {
                    AgentRuntimeState.castReceiverState.collect { castState ->
                        updateCastUi(castState)
                    }
                }
                launch {
                    AgentRuntimeState.incomingCastFrames.collect { frame ->
                        renderIncomingFrame(frame)
                    }
                }
                launch {
                    while (isActive) {
                        val state = AgentRuntimeState.castReceiverState.value
                        if (state.mode == CastReceiverMode.RECEIVER_READY && pinPolicy.isExpired()) {
                            val rotated = pinPolicy.currentPin()
                            if (rotated != castCode) {
                                castCode = rotated
                                textCastCode.text = formatCastCode(castCode)
                                publishReceiverReady()
                            }
                        }
                        delay(PIN_REFRESH_CHECK_INTERVAL_MS)
                    }
                }
            }
        }
    }

    private fun updateCastUi(state: CastReceiverState) {
        val latestCode = state.castCode
        if (latestCode != null && CastPinPolicy.isValidSixDigitPin(latestCode) && latestCode != castCode) {
            castCode = latestCode
            textCastCode.text = formatCastCode(castCode)
        }
        when (state.mode) {
            CastReceiverMode.RECEIVING -> {
                layoutCastStandby.visibility = View.GONE
                layoutCastActiveBar.visibility = View.VISIBLE
                val presenter = state.presenterName?.ifBlank { null } ?: "Wireless Presenter"
                textCastPresenterBanner.text = "$presenter is casting to $roomName"
            }

            CastReceiverMode.STOPPED, CastReceiverMode.RECEIVER_READY, CastReceiverMode.IDLE -> {
                releaseAvcDecoder()
                imageCastFrame.setImageBitmap(null)
                imageCastFrame.visibility = View.GONE
                surfaceCastVideo.visibility = View.GONE
                layoutCastActiveBar.visibility = View.GONE
                layoutCastStandby.visibility = View.VISIBLE
            }

            CastReceiverMode.SHARING -> Unit
        }
    }

    private suspend fun renderIncomingFrame(frame: EncodedVideoFrame) {
        val currentState = AgentRuntimeState.castReceiverState.value
        if (currentState.mode != CastReceiverMode.RECEIVING && currentState.mode != CastReceiverMode.RECEIVER_READY) {
            return
        }
        if (currentState.mode != CastReceiverMode.RECEIVING) {
            AgentRuntimeState.updateCastReceiverState(
                currentState.copy(mode = CastReceiverMode.RECEIVING),
            )
        }

        when (frame.codec) {
            VideoCodec.JPEG -> {
                val bitmap = withContext(Dispatchers.Default) {
                    BitmapFactory.decodeByteArray(frame.payload, 0, frame.payload.size)
                } ?: return
                if (avcDecoder != null) {
                    releaseAvcDecoder(clearConfig = true)
                }
                surfaceCastVideo.visibility = View.GONE
                imageCastFrame.visibility = View.VISIBLE
                imageCastFrame.setImageBitmap(bitmap)
            }

            VideoCodec.H264 -> {
                val info = H264FrameInspector.inspect(frame.payload)
                if (!info.isValid) {
                    Log.w(
                        TAG,
                        "Dropped malformed H.264 frame seq=${frame.sequence} (${frame.payload.size} bytes): missing valid Annex-B NAL units.",
                    )
                    return
                }
                info.spsBytes?.let { cachedSps = it }
                info.ppsBytes?.let { cachedPps = it }

                if (info.isConfigOnly) {
                    Log.i(
                        TAG,
                        "Cached H.264 parameter sets (sps=${info.hasSps}, pps=${info.hasPps}, nals=${info.nalTypes}).",
                    )
                    return
                }

                imageCastFrame.visibility = View.GONE
                surfaceCastVideo.visibility = View.VISIBLE

                if (awaitingH264Keyframe && !info.isKeyframe) {
                    Log.d(
                        TAG,
                        "Awaiting H.264 IDR keyframe before starting decode; skipped seq=${frame.sequence} (nals=${info.nalTypes}).",
                    )
                    return
                }

                if (surfaceReady) {
                    decodeH264Frame(frame, info)
                }
            }

            VideoCodec.VP8 -> {
                Log.w(TAG, "VP8 cast frame received; JPEG or hardware H.264 is preferred.")
            }
        }
    }

    private fun decodeH264Frame(frame: EncodedVideoFrame, info: H264FrameInfo) {
        if (frame.width <= 0 || frame.height <= 0) {
            Log.w(
                TAG,
                "Dropped H.264 frame seq=${frame.sequence} with invalid dimensions ${frame.width}x${frame.height}.",
            )
            return
        }
        val surface = surfaceCastVideo.holder.surface
        if (surface == null || !surface.isValid) {
            return
        }

        val sps = cachedSps
        val pps = cachedPps
        val configChanged = (sps != null && !sps.contentEquals(configuredSps)) ||
            (pps != null && !pps.contentEquals(configuredPps))

        try {
            if (avcDecoder == null || decoderWidth != frame.width || decoderHeight != frame.height || configChanged) {
                releaseAvcDecoder(clearConfig = false)
                val format = MediaFormat.createVideoFormat(
                    MediaFormat.MIMETYPE_VIDEO_AVC,
                    frame.width,
                    frame.height,
                )
                if (sps != null) {
                    format.setByteBuffer("csd-0", ByteBuffer.wrap(H264FrameInspector.toAnnexB(sps)))
                }
                if (pps != null) {
                    format.setByteBuffer("csd-1", ByteBuffer.wrap(H264FrameInspector.toAnnexB(pps)))
                }
                val codec = MediaCodec.createDecoderByType(MediaFormat.MIMETYPE_VIDEO_AVC)
                codec.configure(format, surface, null, 0)
                codec.start()
                avcDecoder = codec
                decoderWidth = frame.width
                decoderHeight = frame.height
                configuredSps = sps?.copyOf()
                configuredPps = pps?.copyOf()
                Log.i(
                    TAG,
                    "Configured hardware H.264 MediaCodec (${frame.width}x${frame.height}, csd0=${configuredSps != null}, csd1=${configuredPps != null}).",
                )
            }

            val codec = avcDecoder ?: return
            val inputIndex = codec.dequeueInputBuffer(DECODER_TIMEOUT_US)
            if (inputIndex >= 0) {
                val inputBuffer = codec.getInputBuffer(inputIndex)
                if (inputBuffer != null) {
                    inputBuffer.clear()
                    if (inputBuffer.remaining() < frame.payload.size) {
                        Log.w(
                            TAG,
                            "Dropped oversized H.264 frame seq=${frame.sequence}: ${frame.payload.size}B > ${inputBuffer.remaining()}B.",
                        )
                        codec.queueInputBuffer(inputIndex, 0, 0, frame.timestampUs, 0)
                        return
                    }
                    inputBuffer.put(frame.payload)
                    val flags = if (info.isKeyframe) MediaCodec.BUFFER_FLAG_KEY_FRAME else 0
                    codec.queueInputBuffer(inputIndex, 0, frame.payload.size, frame.timestampUs, flags)
                    h264FramesDecoded += 1L
                    if (info.isKeyframe) {
                        awaitingH264Keyframe = false
                        h264KeyframesDecoded += 1L
                        Log.i(
                            TAG,
                            "Queued H.264 IDR keyframe #$h264KeyframesDecoded (seq=${frame.sequence}, ${frame.width}x${frame.height}, sps=${info.hasSps}, pps=${info.hasPps}, nals=${info.nalTypes}).",
                        )
                        updateH264PresenterBanner(frame.width, frame.height)
                    }
                }
            }

            val bufferInfo = MediaCodec.BufferInfo()
            var outIndex = codec.dequeueOutputBuffer(bufferInfo, 0L)
            while (outIndex >= 0) {
                codec.releaseOutputBuffer(outIndex, true)
                outIndex = codec.dequeueOutputBuffer(bufferInfo, 0L)
            }
        } catch (err: Exception) {
            Log.w(TAG, "Hardware H.264 decode error; resetting decoder: ${err.message}")
            releaseAvcDecoder(clearConfig = false)
            awaitingH264Keyframe = true
        }
    }

    private fun updateH264PresenterBanner(width: Int, height: Int) {
        val state = AgentRuntimeState.castReceiverState.value
        val presenter = state.presenterName?.ifBlank { null } ?: "Wireless Presenter"
        textCastPresenterBanner.text = "$presenter is casting to $roomName (H.264 ${width}x$height)"
    }

    private fun releaseAvcDecoder(clearConfig: Boolean = true) {
        runCatching { avcDecoder?.stop() }
        runCatching { avcDecoder?.release() }
        avcDecoder = null
        decoderWidth = 0
        decoderHeight = 0
        configuredSps = null
        configuredPps = null
        if (clearConfig) {
            cachedSps = null
            cachedPps = null
            awaitingH264Keyframe = true
            h264FramesDecoded = 0L
            h264KeyframesDecoded = 0L
        }
    }

    fun verifyCastPin(candidate: String): CastPinVerificationResult =
        pinPolicy.verifyPin(candidate)

    private fun rotateCastCode() {
        castCode = pinPolicy.rotatePin()
        textCastCode.text = formatCastCode(castCode)
        publishReceiverReady()
    }

    private fun publishReceiverReady() {
        val state = CastReceiverState(
            mode = CastReceiverMode.RECEIVER_READY,
            castCode = castCode,
            roomName = roomName,
            sessionId = null,
            presenterName = null,
        )
        AgentRuntimeState.updateCastReceiverState(state)
        AgentRuntimeState.reportCastState(
            CastStateReport(
                mode = CastReceiverMode.RECEIVER_READY,
                castCode = castCode,
                roomName = roomName,
            ),
        )
    }

    private fun stopActiveCastSession() {
        val prev = AgentRuntimeState.castReceiverState.value
        releaseAvcDecoder()
        AgentRuntimeState.reportCastState(
            CastStateReport(
                mode = CastReceiverMode.STOPPED,
                castCode = castCode,
                roomName = roomName,
                sessionId = prev.sessionId,
                presenterName = prev.presenterName,
            ),
        )
        rotateCastCode()
    }

    private fun stopReceivingAndPublishIdle() {
        val prev = AgentRuntimeState.castReceiverState.value
        AgentRuntimeState.updateCastReceiverState(
            CastReceiverState(mode = CastReceiverMode.IDLE, roomName = roomName),
        )
        AgentRuntimeState.reportCastState(
            CastStateReport(
                mode = CastReceiverMode.STOPPED,
                castCode = prev.castCode,
                roomName = roomName,
                sessionId = prev.sessionId,
                presenterName = prev.presenterName,
            ),
        )
    }

    companion object {
        private const val TAG = "WorkdeckCastReceiver"
        const val EXTRA_CAST_CODE = "extra_cast_code"
        private const val DECODER_TIMEOUT_US = 10_000L
        private const val PIN_REFRESH_CHECK_INTERVAL_MS = 15_000L

        fun generateSixDigitCode(): String = CastPinPolicy.generateSixDigitPin()

        private fun formatCastCode(code: String): String =
            if (code.length == 6) "${code.substring(0, 3)} ${code.substring(3)}" else code
    }
}

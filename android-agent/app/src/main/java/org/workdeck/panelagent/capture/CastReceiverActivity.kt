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
import java.security.SecureRandom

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
        castCode = if (!existingCode.isNullOrBlank() && existingCode.length == 6) {
            existingCode
        } else {
            generateSixDigitCode()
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
            }
        }
    }

    private fun updateCastUi(state: CastReceiverState) {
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
                surfaceCastVideo.visibility = View.GONE
                imageCastFrame.visibility = View.VISIBLE
                imageCastFrame.setImageBitmap(bitmap)
            }

            VideoCodec.H264 -> {
                imageCastFrame.visibility = View.GONE
                surfaceCastVideo.visibility = View.VISIBLE
                if (surfaceReady) {
                    decodeH264Frame(frame)
                }
            }

            VideoCodec.VP8 -> {
                Log.w(TAG, "VP8 cast frame received; JPEG or hardware H.264 is preferred.")
            }
        }
    }

    private fun decodeH264Frame(frame: EncodedVideoFrame) {
        try {
            if (avcDecoder == null || decoderWidth != frame.width || decoderHeight != frame.height) {
                releaseAvcDecoder()
                val format = MediaFormat.createVideoFormat(
                    MediaFormat.MIMETYPE_VIDEO_AVC,
                    frame.width,
                    frame.height,
                )
                val codec = MediaCodec.createDecoderByType(MediaFormat.MIMETYPE_VIDEO_AVC)
                codec.configure(format, surfaceCastVideo.holder.surface, null, 0)
                codec.start()
                avcDecoder = codec
                decoderWidth = frame.width
                decoderHeight = frame.height
            }

            val codec = avcDecoder ?: return
            val inputIndex = codec.dequeueInputBuffer(DECODER_TIMEOUT_US)
            if (inputIndex >= 0) {
                val inputBuffer = codec.getInputBuffer(inputIndex)
                if (inputBuffer != null) {
                    inputBuffer.clear()
                    inputBuffer.put(frame.payload)
                    val flags = if (frame.keyframe) MediaCodec.BUFFER_FLAG_KEY_FRAME else 0
                    codec.queueInputBuffer(inputIndex, 0, frame.payload.size, frame.timestampUs, flags)
                }
            }

            val info = MediaCodec.BufferInfo()
            var outIndex = codec.dequeueOutputBuffer(info, 0L)
            while (outIndex >= 0) {
                codec.releaseOutputBuffer(outIndex, true)
                outIndex = codec.dequeueOutputBuffer(info, 0L)
            }
        } catch (err: Exception) {
            Log.w(TAG, "Hardware H.264 decode error; resetting decoder: ${err.message}")
            releaseAvcDecoder()
        }
    }

    private fun releaseAvcDecoder() {
        runCatching { avcDecoder?.stop() }
        runCatching { avcDecoder?.release() }
        avcDecoder = null
        decoderWidth = 0
        decoderHeight = 0
    }

    private fun rotateCastCode() {
        castCode = generateSixDigitCode()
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

        fun generateSixDigitCode(): String {
            val number = SecureRandom().nextInt(1_000_000)
            return String.format("%06d", number)
        }

        private fun formatCastCode(code: String): String =
            if (code.length == 6) "${code.substring(0, 3)} ${code.substring(3)}" else code
    }
}

// SPDX-License-Identifier: MIT OR Apache-2.0
package org.workdeck.panelagent.capture

import android.app.Activity
import android.app.Notification
import android.app.NotificationChannel
import android.app.NotificationManager
import android.app.PendingIntent
import android.app.Service
import android.content.Context
import android.content.Intent
import android.content.pm.ServiceInfo
import android.graphics.Bitmap
import android.graphics.PixelFormat
import android.hardware.display.DisplayManager
import android.hardware.display.VirtualDisplay
import android.media.ImageReader
import android.media.MediaCodec
import android.media.MediaCodecInfo
import android.media.MediaFormat
import android.media.projection.MediaProjection
import android.media.projection.MediaProjectionManager
import android.os.Build
import android.os.Handler
import android.os.HandlerThread
import android.os.IBinder
import android.os.SystemClock
import android.util.DisplayMetrics
import android.util.Log
import android.view.Surface
import android.view.WindowManager
import androidx.core.app.NotificationCompat
import org.workdeck.panelagent.R
import org.workdeck.panelagent.agent.AgentRuntimeState
import org.workdeck.panelagent.protocol.EncodedVideoFrame
import org.workdeck.panelagent.protocol.FrameRotation
import org.workdeck.panelagent.protocol.TelepaneFrameCodec
import org.workdeck.panelagent.protocol.VideoCodec
import org.workdeck.panelagent.ui.MainActivity
import java.io.ByteArrayOutputStream
import java.util.concurrent.atomic.AtomicBoolean

/**
 * Foreground MediaProjection service capturing the conference panel screen using strictly
 * AOSP Apache-2.0 Android platform APIs (`MediaProjection`, `VirtualDisplay`, `ImageReader`,
 * and hardware `MediaCodec` video/avc — ZERO GPL codecs).
 */
class ScreenCaptureService : Service() {
    private val running = AtomicBoolean(false)
    private val pacer = FramePacer()

    private var captureThread: HandlerThread? = null
    private var captureHandler: Handler? = null
    private var mediaProjection: MediaProjection? = null
    private var virtualDisplay: VirtualDisplay? = null
    private var imageReader: ImageReader? = null
    private var avcEncoder: MediaCodec? = null
    private var encoderSurface: Surface? = null
    private var cachedAvcConfig: ByteArray? = null

    private var captureWidth: Int = 1280
    private var captureHeight: Int = 720
    private var captureDpi: Int = 160
    private var activeCodec: VideoCodec = VideoCodec.JPEG

    private val projectionCallback = object : MediaProjection.Callback() {
        override fun onStop() {
            Log.i(TAG, "MediaProjection stopped by user or system.")
            stopCaptureInternal()
            stopSelf()
        }
    }

    override fun onBind(intent: Intent?): IBinder? = null

    override fun onStartCommand(intent: Intent?, flags: Int, startId: Int): Int {
        when (intent?.action) {
            ACTION_STOP -> {
                stopCaptureInternal()
                stopSelf()
                return START_NOT_STICKY
            }

            ACTION_START -> {
                // Android 14 requires startForeground(MEDIA_PROJECTION) BEFORE getMediaProjection().
                promoteToForeground()
                val resultCode = intent.getIntExtra(EXTRA_RESULT_CODE, Activity.RESULT_CANCELED)
                val resultData = extractResultData(intent)
                val codecName = intent.getStringExtra(EXTRA_CODEC) ?: "jpeg"
                val codec = if (codecName.equals("h264", ignoreCase = true)) {
                    VideoCodec.H264
                } else {
                    VideoCodec.JPEG
                }

                if (resultCode != Activity.RESULT_OK || resultData == null) {
                    Log.w(TAG, "Missing valid MediaProjection grant; stopping ScreenCaptureService.")
                    stopCaptureInternal()
                    stopSelf()
                    return START_NOT_STICKY
                }
                startCapture(resultCode, resultData, codec)
                return START_NOT_STICKY
            }

            else -> {
                stopSelf()
                return START_NOT_STICKY
            }
        }
    }

    override fun onDestroy() {
        stopCaptureInternal()
        super.onDestroy()
    }

    private fun startCapture(resultCode: Int, resultData: Intent, codec: VideoCodec) {
        stopCaptureInternal()
        val mpm = getSystemService(Context.MEDIA_PROJECTION_SERVICE) as? MediaProjectionManager
        if (mpm == null) {
            Log.e(TAG, "MediaProjectionManager unavailable.")
            stopSelf()
            return
        }

        val projection = runCatching { mpm.getMediaProjection(resultCode, resultData) }.getOrNull()
        if (projection == null) {
            Log.e(TAG, "Unable to obtain MediaProjection token.")
            stopSelf()
            return
        }

        computeBoundedCaptureSize()
        activeCodec = codec
        pacer.reset()

        val thread = HandlerThread("workdeck-screen-capture").apply { start() }
        val handler = Handler(thread.looper)
        captureThread = thread
        captureHandler = handler
        mediaProjection = projection
        projection.registerCallback(projectionCallback, handler)

        val started = if (codec == VideoCodec.H264) {
            startH264Pipeline(projection, handler) || startJpegPipeline(projection, handler)
        } else {
            startJpegPipeline(projection, handler)
        }

        if (started) {
            running.set(true)
            AgentRuntimeState.setScreenCaptureActive(true)
            Log.i(TAG, "Screen capture active (${captureWidth}x$captureHeight, codec=$activeCodec).")
        } else {
            Log.e(TAG, "Failed to initialize capture pipeline.")
            stopCaptureInternal()
            stopSelf()
        }
    }

    private fun startJpegPipeline(projection: MediaProjection, handler: Handler): Boolean {
        return runCatching {
            activeCodec = VideoCodec.JPEG
            val reader = ImageReader.newInstance(
                captureWidth,
                captureHeight,
                PixelFormat.RGBA_8888,
                2,
            )
            reader.setOnImageAvailableListener({ r -> onJpegImageAvailable(r) }, handler)
            imageReader = reader
            virtualDisplay = projection.createVirtualDisplay(
                "workdeck-panel-jpeg",
                captureWidth,
                captureHeight,
                captureDpi,
                DisplayManager.VIRTUAL_DISPLAY_FLAG_AUTO_MIRROR,
                reader.surface,
                null,
                handler,
            )
            true
        }.getOrElse { err ->
            Log.e(TAG, "JPEG capture pipeline init failed", err)
            false
        }
    }

    private fun onJpegImageAvailable(reader: ImageReader) {
        if (!running.get()) return
        val image = runCatching { reader.acquireLatestImage() }.getOrNull() ?: return
        var fullBitmap: Bitmap? = null
        var croppedBitmap: Bitmap? = null
        try {
            val nowMs = SystemClock.elapsedRealtime()
            val plane = image.planes.firstOrNull() ?: return
            val buffer = plane.buffer
            val pixelStride = plane.pixelStride
            val rowStride = plane.rowStride
            val rowPadding = rowStride - pixelStride * captureWidth
            val paddedWidth = captureWidth + rowPadding / pixelStride

            fullBitmap = Bitmap.createBitmap(paddedWidth, captureHeight, Bitmap.Config.ARGB_8888)
            fullBitmap.copyPixelsFromBuffer(buffer)

            val bitmapToCompress = if (paddedWidth != captureWidth) {
                croppedBitmap = Bitmap.createBitmap(fullBitmap, 0, 0, captureWidth, captureHeight)
                croppedBitmap
            } else {
                fullBitmap
            }

            val baos = ByteArrayOutputStream(DEFAULT_JPEG_BUFFER_BYTES)
            bitmapToCompress.compress(Bitmap.CompressFormat.JPEG, JPEG_QUALITY, baos)
            val jpegBytes = baos.toByteArray()
            if (jpegBytes.isEmpty() || jpegBytes.size > TelepaneFrameCodec.MAX_PAYLOAD_BYTES) return

            val hash = FramePacer.sampleHash(jpegBytes)
            if (!pacer.shouldEmit(nowMs = nowMs, contentHash = hash)) return

            val seq = pacer.markEmitted(nowMs = nowMs, contentHash = hash)
            val frame = EncodedVideoFrame(
                codec = VideoCodec.JPEG,
                keyframe = true,
                rotation = FrameRotation.ROTATION_0,
                displayId = 0,
                sequence = seq,
                timestampUs = SystemClock.elapsedRealtimeNanos() / 1_000L,
                width = captureWidth,
                height = captureHeight,
                payload = jpegBytes,
            )
            AgentRuntimeState.sendOutboundVideoFrame(frame)
        } catch (err: Exception) {
            Log.w(TAG, "Skipped capture frame: ${err.message}")
        } finally {
            croppedBitmap?.recycle()
            fullBitmap?.recycle()
            runCatching { image.close() }
        }
    }

    private fun startH264Pipeline(projection: MediaProjection, handler: Handler): Boolean {
        return runCatching {
            // Ensure even dimensions required by hardware H.264 MediaCodec encoders.
            val encWidth = captureWidth and 0xFFFE
            val encHeight = captureHeight and 0xFFFE
            val format = MediaFormat.createVideoFormat(MediaFormat.MIMETYPE_VIDEO_AVC, encWidth, encHeight).apply {
                setInteger(MediaFormat.KEY_COLOR_FORMAT, MediaCodecInfo.CodecCapabilities.COLOR_FormatSurface)
                setInteger(MediaFormat.KEY_BIT_RATE, H264_BITRATE_BPS)
                setInteger(MediaFormat.KEY_FRAME_RATE, H264_FRAME_RATE)
                setInteger(MediaFormat.KEY_I_FRAME_INTERVAL, H264_IFRAME_INTERVAL_SEC)
            }
            val codec = MediaCodec.createEncoderByType(MediaFormat.MIMETYPE_VIDEO_AVC)
            codec.configure(format, null, null, MediaCodec.CONFIGURE_FLAG_ENCODE)
            val inputSurface = codec.createInputSurface()
            codec.setCallback(
                object : MediaCodec.Callback() {
                    override fun onInputBufferAvailable(mc: MediaCodec, index: Int) = Unit

                    override fun onOutputBufferAvailable(
                        mc: MediaCodec,
                        index: Int,
                        info: MediaCodec.BufferInfo,
                    ) {
                        try {
                            if (!running.get() || info.size <= 0) return
                            val output = mc.getOutputBuffer(index) ?: return
                            output.position(info.offset)
                            output.limit(info.offset + info.size)
                            val raw = ByteArray(info.size)
                            output.get(raw)

                            val isConfig = (info.flags and MediaCodec.BUFFER_FLAG_CODEC_CONFIG) != 0
                            if (isConfig) {
                                cachedAvcConfig = raw
                                return
                            }

                            val isKeyFrame = (info.flags and MediaCodec.BUFFER_FLAG_KEY_FRAME) != 0
                            val payload = if (isKeyFrame && cachedAvcConfig != null) {
                                val cfg = cachedAvcConfig!!
                                ByteArray(cfg.size + raw.size).also { combined ->
                                    System.arraycopy(cfg, 0, combined, 0, cfg.size)
                                    System.arraycopy(raw, 0, combined, cfg.size, raw.size)
                                }
                            } else {
                                raw
                            }

                            val nowMs = SystemClock.elapsedRealtime()
                            val hash = FramePacer.sampleHash(payload)
                            if (!isKeyFrame && !pacer.shouldEmit(nowMs, hash)) return
                            val seq = pacer.markEmitted(nowMs, hash)

                            AgentRuntimeState.sendOutboundVideoFrame(
                                EncodedVideoFrame(
                                    codec = VideoCodec.H264,
                                    keyframe = isKeyFrame,
                                    rotation = FrameRotation.ROTATION_0,
                                    displayId = 0,
                                    sequence = seq,
                                    timestampUs = info.presentationTimeUs.coerceAtLeast(0L),
                                    width = encWidth,
                                    height = encHeight,
                                    payload = payload,
                                ),
                            )
                        } finally {
                            runCatching { mc.releaseOutputBuffer(index, false) }
                        }
                    }

                    override fun onError(mc: MediaCodec, err: MediaCodec.CodecException) {
                        Log.e(TAG, "Hardware H.264 encoder error: ${err.diagnosticInfo}")
                    }

                    override fun onOutputFormatChanged(mc: MediaCodec, format: MediaFormat) {
                        Log.i(TAG, "Hardware H.264 encoder output format updated: $format")
                    }
                },
                handler,
            )
            codec.start()

            activeCodec = VideoCodec.H264
            avcEncoder = codec
            encoderSurface = inputSurface
            virtualDisplay = projection.createVirtualDisplay(
                "workdeck-panel-h264",
                encWidth,
                encHeight,
                captureDpi,
                DisplayManager.VIRTUAL_DISPLAY_FLAG_AUTO_MIRROR,
                inputSurface,
                null,
                handler,
            )
            true
        }.getOrElse { err ->
            Log.w(TAG, "Hardware H.264 encoder unavailable, falling back to JPEG: ${err.message}")
            releaseEncoderResources()
            false
        }
    }

    private fun stopCaptureInternal() {
        running.set(false)
        AgentRuntimeState.setScreenCaptureActive(false)

        runCatching { virtualDisplay?.release() }
        virtualDisplay = null

        runCatching { imageReader?.setOnImageAvailableListener(null, null) }
        runCatching { imageReader?.close() }
        imageReader = null

        releaseEncoderResources()

        runCatching { mediaProjection?.unregisterCallback(projectionCallback) }
        runCatching { mediaProjection?.stop() }
        mediaProjection = null

        runCatching { captureThread?.quitSafely() }
        captureThread = null
        captureHandler = null
        cachedAvcConfig = null
    }

    private fun releaseEncoderResources() {
        runCatching { avcEncoder?.stop() }
        runCatching { avcEncoder?.release() }
        avcEncoder = null
        runCatching { encoderSurface?.release() }
        encoderSurface = null
    }

    @Suppress("DEPRECATION")
    private fun computeBoundedCaptureSize() {
        val wm = getSystemService(Context.WINDOW_SERVICE) as? WindowManager
        val rawWidth: Int
        val rawHeight: Int
        if (wm != null && Build.VERSION.SDK_INT >= Build.VERSION_CODES.R) {
            val bounds = wm.currentWindowMetrics.bounds
            rawWidth = bounds.width()
            rawHeight = bounds.height()
            captureDpi = resources.displayMetrics.densityDpi
        } else {
            val metrics = DisplayMetrics()
            wm?.defaultDisplay?.getRealMetrics(metrics)
            rawWidth = metrics.widthPixels.coerceAtLeast(640)
            rawHeight = metrics.heightPixels.coerceAtLeast(360)
            captureDpi = metrics.densityDpi.coerceAtLeast(160)
        }

        val scale = minOf(
            MAX_CAPTURE_LONG_EDGE.toFloat() / maxOf(rawWidth, rawHeight).toFloat(),
            1.0f,
        )
        captureWidth = ((rawWidth * scale).toInt().coerceAtLeast(320)) and 0xFFFE
        captureHeight = ((rawHeight * scale).toInt().coerceAtLeast(240)) and 0xFFFE
    }

    @Suppress("DEPRECATION")
    private fun extractResultData(intent: Intent): Intent? =
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.TIRAMISU) {
            intent.getParcelableExtra(EXTRA_RESULT_DATA, Intent::class.java)
        } else {
            intent.getParcelableExtra(EXTRA_RESULT_DATA)
        }

    private fun promoteToForeground() {
        ensureNotificationChannel()
        val openIntent = Intent(this, MainActivity::class.java)
        val pendingOpen = PendingIntent.getActivity(
            this,
            0,
            openIntent,
            PendingIntent.FLAG_UPDATE_CURRENT or PendingIntent.FLAG_IMMUTABLE,
        )
        val stopIntent = Intent(this, ScreenCaptureService::class.java).apply {
            action = ACTION_STOP
        }
        val pendingStop = PendingIntent.getService(
            this,
            1,
            stopIntent,
            PendingIntent.FLAG_UPDATE_CURRENT or PendingIntent.FLAG_IMMUTABLE,
        )
        val notification: Notification = NotificationCompat.Builder(this, CHANNEL_ID)
            .setSmallIcon(R.drawable.ic_status_notification)
            .setContentTitle(getString(R.string.notif_channel_capture))
            .setContentText("Sharing panel screen with approved Workdeck session")
            .setOngoing(true)
            .setContentIntent(pendingOpen)
            .addAction(0, getString(R.string.btn_stop_projection), pendingStop)
            .build()

        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.Q) {
            startForeground(
                NOTIFICATION_ID,
                notification,
                ServiceInfo.FOREGROUND_SERVICE_TYPE_MEDIA_PROJECTION,
            )
        } else {
            startForeground(NOTIFICATION_ID, notification)
        }
    }

    private fun ensureNotificationChannel() {
        val nm = getSystemService(Context.NOTIFICATION_SERVICE) as? NotificationManager ?: return
        val channel = NotificationChannel(
            CHANNEL_ID,
            getString(R.string.notif_channel_capture),
            NotificationManager.IMPORTANCE_LOW,
        )
        nm.createNotificationChannel(channel)
    }

    companion object {
        private const val TAG = "WorkdeckScreenCapture"
        private const val CHANNEL_ID = "workdeck_screen_capture"
        private const val NOTIFICATION_ID = 2002

        const val ACTION_START = "org.workdeck.panelagent.capture.START"
        const val ACTION_STOP = "org.workdeck.panelagent.capture.STOP"
        const val EXTRA_RESULT_CODE = "extra_result_code"
        const val EXTRA_RESULT_DATA = "extra_result_data"
        const val EXTRA_CODEC = "extra_codec"

        private const val MAX_CAPTURE_LONG_EDGE = 1280
        private const val JPEG_QUALITY = 72
        private const val DEFAULT_JPEG_BUFFER_BYTES = 64 * 1024
        private const val H264_BITRATE_BPS = 2_500_000
        private const val H264_FRAME_RATE = 15
        private const val H264_IFRAME_INTERVAL_SEC = 2

        fun startIntent(
            context: Context,
            resultCode: Int,
            resultData: Intent,
            codec: String = "jpeg",
        ): Intent = Intent(context, ScreenCaptureService::class.java).apply {
            action = ACTION_START
            putExtra(EXTRA_RESULT_CODE, resultCode)
            putExtra(EXTRA_RESULT_DATA, resultData)
            putExtra(EXTRA_CODEC, codec)
        }

        fun stopIntent(context: Context): Intent =
            Intent(context, ScreenCaptureService::class.java).apply {
                action = ACTION_STOP
            }
    }
}

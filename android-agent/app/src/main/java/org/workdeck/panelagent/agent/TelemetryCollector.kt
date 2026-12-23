// SPDX-License-Identifier: MIT OR Apache-2.0
package org.workdeck.panelagent.agent

import android.content.Context
import android.content.Intent
import android.content.IntentFilter
import android.media.AudioManager
import android.media.MediaCodecList
import android.media.MediaFormat
import android.net.ConnectivityManager
import android.net.NetworkCapabilities
import android.os.BatteryManager
import android.os.Build
import android.os.SystemClock
import android.util.DisplayMetrics
import android.view.WindowManager
import org.workdeck.panelagent.bridge.RustBridge
import org.workdeck.panelagent.mdm.DeviceOwnerManager
import org.workdeck.panelagent.protocol.AgentCapabilities
import org.workdeck.panelagent.protocol.PanelTelemetry

/**
 * Collects conference panel hardware/runtime telemetry and casting diagnostics.
 */
class TelemetryCollector(
    private val context: Context,
    private val deviceOwnerManager: DeviceOwnerManager,
) {
    private val appContext = context.applicationContext

    fun collectCapabilities(): AgentCapabilities = AgentCapabilities(
        deviceOwner = deviceOwnerManager.isDeviceOwner(),
        accessibility = AgentRuntimeState.accessibilityConnected.value,
        mediaProjection = AgentRuntimeState.screenCaptureActive.value,
        castReceiver = true,
        nativeRustCore = RustBridge.isNativeLoaded,
    )

    fun collectTelemetry(): PanelTelemetry {
        val batteryIntent = appContext.registerReceiver(null, IntentFilter(Intent.ACTION_BATTERY_CHANGED))
        val level = batteryIntent?.getIntExtra(BatteryManager.EXTRA_LEVEL, -1) ?: -1
        val scale = batteryIntent?.getIntExtra(BatteryManager.EXTRA_SCALE, -1) ?: -1
        val batteryPct = if (level >= 0 && scale > 0) (level * 100) / scale else -1

        val status = batteryIntent?.getIntExtra(BatteryManager.EXTRA_STATUS, -1) ?: -1
        val isCharging = status == BatteryManager.BATTERY_STATUS_CHARGING ||
            status == BatteryManager.BATTERY_STATUS_FULL

        val tempTenths = batteryIntent?.getIntExtra(BatteryManager.EXTRA_TEMPERATURE, Int.MIN_VALUE)
            ?: Int.MIN_VALUE
        val temperatureC = if (tempTenths != Int.MIN_VALUE && tempTenths > -500 && tempTenths < 1500) {
            tempTenths / 10.0
        } else {
            null
        }

        val audioManager = appContext.getSystemService(Context.AUDIO_SERVICE) as? AudioManager
        val audioMode = audioManager?.mode ?: AudioManager.MODE_NORMAL
        val inMeeting = audioMode == AudioManager.MODE_IN_COMMUNICATION ||
            audioMode == AudioManager.MODE_IN_CALL

        val (width, height) = displayDimensions()
        val uptimeSec = SystemClock.elapsedRealtime() / 1000L

        return PanelTelemetry(
            batteryPct = batteryPct,
            isCharging = isCharging,
            temperatureC = temperatureC,
            inMeeting = inMeeting,
            activeCastCode = AgentRuntimeState.castReceiverState.value.castCode,
            displayWidth = width,
            displayHeight = height,
            uptimeSec = uptimeSec,
        )
    }

    fun collectCastingDiagnostics(): Map<String, String> {
        val (width, height) = displayDimensions()
        val codecList = MediaCodecList(MediaCodecList.REGULAR_CODECS)
        val hasH264Encoder = codecList.codecInfos.any { info ->
            info.isEncoder && info.supportedTypes.any { it.equals(MediaFormat.MIMETYPE_VIDEO_AVC, ignoreCase = true) }
        }
        val hasH264Decoder = codecList.codecInfos.any { info ->
            !info.isEncoder && info.supportedTypes.any { it.equals(MediaFormat.MIMETYPE_VIDEO_AVC, ignoreCase = true) }
        }
        val hasVp8Decoder = codecList.codecInfos.any { info ->
            !info.isEncoder && info.supportedTypes.any { it.equals(MediaFormat.MIMETYPE_VIDEO_VP8, ignoreCase = true) }
        }

        val cm = appContext.getSystemService(Context.CONNECTIVITY_SERVICE) as? ConnectivityManager
        val activeNetwork = cm?.activeNetwork
        val caps = if (activeNetwork != null) cm.getNetworkCapabilities(activeNetwork) else null
        val transport = when {
            caps == null -> "none"
            caps.hasTransport(NetworkCapabilities.TRANSPORT_ETHERNET) -> "ethernet"
            caps.hasTransport(NetworkCapabilities.TRANSPORT_WIFI) -> "wifi"
            caps.hasTransport(NetworkCapabilities.TRANSPORT_CELLULAR) -> "cellular"
            else -> "other"
        }

        val castState = AgentRuntimeState.castReceiverState.value
        return mapOf(
            "display_resolution" to "${width}x$height",
            "h264_encoder_available" to hasH264Encoder.toString(),
            "h264_decoder_available" to hasH264Decoder.toString(),
            "vp8_decoder_available" to hasVp8Decoder.toString(),
            "jpeg_supported" to "true",
            "network_transport" to transport,
            "media_projection_active" to AgentRuntimeState.screenCaptureActive.value.toString(),
            "cast_receiver_mode" to castState.mode.name.lowercase(),
            "active_cast_code_present" to (!castState.castCode.isNullOrBlank()).toString(),
        )
    }

    @Suppress("DEPRECATION")
    fun displayDimensions(): Pair<Int, Int> {
        val wm = appContext.getSystemService(Context.WINDOW_SERVICE) as? WindowManager
            ?: return 0 to 0
        return if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.R) {
            val bounds = wm.currentWindowMetrics.bounds
            bounds.width() to bounds.height()
        } else {
            val metrics = DisplayMetrics()
            wm.defaultDisplay?.getRealMetrics(metrics)
            metrics.widthPixels to metrics.heightPixels
        }
    }
}

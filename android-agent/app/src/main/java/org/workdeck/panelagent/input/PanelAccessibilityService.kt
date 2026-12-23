// SPDX-License-Identifier: MIT OR Apache-2.0
package org.workdeck.panelagent.input

import android.accessibilityservice.AccessibilityService
import android.accessibilityservice.GestureDescription
import android.content.ClipData
import android.content.ClipboardManager
import android.content.Context
import android.content.Intent
import android.graphics.Path
import android.media.AudioManager
import android.os.Build
import android.os.Bundle
import android.os.PowerManager
import android.provider.Settings
import android.util.DisplayMetrics
import android.util.Log
import android.view.WindowManager
import android.view.accessibility.AccessibilityEvent
import android.view.accessibility.AccessibilityNodeInfo
import org.workdeck.panelagent.agent.AgentRuntimeState
import org.workdeck.panelagent.agent.ConsentStateManager
import org.workdeck.panelagent.protocol.SystemAction
import org.workdeck.panelagent.protocol.TouchEvent
import java.util.concurrent.ConcurrentHashMap

/**
 * Consent-first AccessibilityService translating Telepane multi-touch events and system actions
 * into Android `GestureDescription` strokes and global actions.
 *
 * Security invariant: Every dispatch method independently checks `AgentRuntimeState.consentManager`
 * and refuses input unless an explicit, non-expired consent grant is active for `sessionId`.
 */
class PanelAccessibilityService : AccessibilityService() {
    private val translator = TouchGestureTranslator()
    private val openStrokes = ConcurrentHashMap<Int, GestureDescription.StrokeDescription>()

    override fun onServiceConnected() {
        super.onServiceConnected()
        instance = this
        AgentRuntimeState.setAccessibilityConnected(true)
        Log.i(TAG, "PanelAccessibilityService connected.")
    }

    override fun onAccessibilityEvent(event: AccessibilityEvent?) {
        // Event-driven inspection is not required continuously; input is driven by approved sessions.
    }

    override fun onInterrupt() {
        cancelAllActiveTouches("accessibility_interrupted")
    }

    override fun onUnbind(intent: Intent?): Boolean {
        cancelAllActiveTouches("accessibility_unbound")
        AgentRuntimeState.setAccessibilityConnected(false)
        if (instance === this) instance = null
        return super.onUnbind(intent)
    }

    override fun onDestroy() {
        cancelAllActiveTouches("accessibility_destroyed")
        AgentRuntimeState.setAccessibilityConnected(false)
        if (instance === this) instance = null
        super.onDestroy()
    }

    fun dispatchTouchEvent(sessionId: String, event: TouchEvent): Boolean {
        if (!AgentRuntimeState.consentManager.isCapabilityApproved(
                sessionId,
                ConsentStateManager.CAP_TOUCH_INPUT,
            )
        ) {
            Log.w(TAG, "Blocked touch_event for unapproved session=$sessionId")
            return false
        }

        val (widthPx, heightPx) = currentDisplaySize()
        val step = translator.processEvent(event, widthPx, heightPx)
        return when (step) {
            is TranslatedStrokeStep.Start -> {
                val path = Path().apply { moveTo(step.point.x, step.point.y) }
                val stroke = GestureDescription.StrokeDescription(
                    path,
                    0L,
                    STROKE_SEGMENT_DURATION_MS,
                    true,
                )
                openStrokes[step.pointerId] = stroke
                dispatchSingleStroke(stroke)
            }

            is TranslatedStrokeStep.Move -> {
                val prev = openStrokes[step.pointerId] ?: return false
                val path = Path().apply {
                    moveTo(step.from.x, step.from.y)
                    lineTo(step.to.x, step.to.y)
                }
                val continued = runCatching {
                    prev.continueStroke(path, 0L, STROKE_SEGMENT_DURATION_MS, true)
                }.getOrNull() ?: return false
                openStrokes[step.pointerId] = continued
                dispatchSingleStroke(continued)
            }

            is TranslatedStrokeStep.Finish -> {
                val prev = openStrokes.remove(step.pointerId) ?: return false
                val path = Path().apply {
                    moveTo(step.from.x, step.from.y)
                    lineTo(step.to.x, step.to.y)
                }
                val finished = runCatching {
                    prev.continueStroke(path, 0L, FINAL_STROKE_DURATION_MS, false)
                }.getOrNull() ?: return false
                dispatchSingleStroke(finished)
            }

            TranslatedStrokeStep.Ignored -> false
        }
    }

    fun dispatchSystemAction(sessionId: String, action: SystemAction): Boolean {
        if (!AgentRuntimeState.consentManager.isCapabilityApproved(
                sessionId,
                ConsentStateManager.CAP_SYSTEM_ACTIONS,
            )
        ) {
            Log.w(TAG, "Blocked system_action=$action for unapproved session=$sessionId")
            return false
        }

        return when (action) {
            SystemAction.HOME -> performGlobalAction(GLOBAL_ACTION_HOME)
            SystemAction.BACK -> performGlobalAction(GLOBAL_ACTION_BACK)
            SystemAction.RECENTS -> performGlobalAction(GLOBAL_ACTION_RECENTS)
            SystemAction.POWER_TOGGLE -> {
                if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.P) {
                    performGlobalAction(GLOBAL_ACTION_LOCK_SCREEN)
                } else {
                    performGlobalAction(GLOBAL_ACTION_POWER_DIALOG)
                }
            }

            SystemAction.VOLUME_UP -> adjustMediaVolume(AudioManager.ADJUST_RAISE)
            SystemAction.VOLUME_DOWN -> adjustMediaVolume(AudioManager.ADJUST_LOWER)
            SystemAction.VOLUME_MUTE -> adjustMediaVolume(AudioManager.ADJUST_TOGGLE_MUTE)
            SystemAction.WAKE_SCREEN -> wakePanelScreen()
            SystemAction.SWITCH_INPUT_SOURCE -> triggerInputSourceSwitcher()
        }
    }

    fun dispatchTextSequence(sessionId: String, rawText: String): Boolean {
        if (!AgentRuntimeState.consentManager.isCapabilityApproved(
                sessionId,
                ConsentStateManager.CAP_TEXT_INPUT,
            )
        ) {
            Log.w(TAG, "Blocked text_sequence for unapproved session=$sessionId")
            return false
        }
        val text = rawText.take(MAX_TEXT_SEQUENCE_CHARS)
        val root = rootInActiveWindow ?: return false
        val focused = root.findFocus(AccessibilityNodeInfo.FOCUS_INPUT) ?: return false
        return try {
            val existing = focused.text?.toString().orEmpty()
            val args = Bundle().apply {
                putCharSequence(
                    AccessibilityNodeInfo.ACTION_ARGUMENT_SET_TEXT_CHARSEQUENCE,
                    existing + text,
                )
            }
            focused.performAction(AccessibilityNodeInfo.ACTION_SET_TEXT, args)
        } finally {
            @Suppress("DEPRECATION")
            focused.recycle()
            @Suppress("DEPRECATION")
            root.recycle()
        }
    }

    fun dispatchClipboardText(sessionId: String, rawText: String): Boolean {
        if (!AgentRuntimeState.consentManager.isCapabilityApproved(
                sessionId,
                ConsentStateManager.CAP_CLIPBOARD,
            )
        ) {
            Log.w(TAG, "Blocked clipboard_text for unapproved session=$sessionId")
            return false
        }
        val text = rawText.take(MAX_CLIPBOARD_CHARS)
        val cm = getSystemService(Context.CLIPBOARD_SERVICE) as? ClipboardManager ?: return false
        cm.setPrimaryClip(ClipData.newPlainText("workdeck-remote", text))
        return true
    }

    /**
     * Immediately releases all open gesture strokes so no stuck pointer remains after disconnect
     * or consent revocation.
     */
    fun cancelAllActiveTouches(reason: String) {
        val pendingFinishes = translator.cancelAllActiveStrokes()
        for (finish in pendingFinishes) {
            val prev = openStrokes.remove(finish.pointerId) ?: continue
            val path = Path().apply { moveTo(finish.from.x, finish.from.y) }
            runCatching {
                val endStroke = prev.continueStroke(path, 0L, FINAL_STROKE_DURATION_MS, false)
                dispatchSingleStroke(endStroke)
            }
        }
        openStrokes.clear()
        Log.i(TAG, "Cancelled all active remote touch strokes; reason=$reason")
    }

    private fun dispatchSingleStroke(stroke: GestureDescription.StrokeDescription): Boolean {
        val gesture = runCatching {
            GestureDescription.Builder().addStroke(stroke).build()
        }.getOrNull() ?: return false
        return dispatchGesture(gesture, null, null)
    }

    private fun adjustMediaVolume(direction: Int): Boolean {
        val audioManager = getSystemService(Context.AUDIO_SERVICE) as? AudioManager ?: return false
        audioManager.adjustStreamVolume(
            AudioManager.STREAM_MUSIC,
            direction,
            AudioManager.FLAG_SHOW_UI,
        )
        return true
    }

    @Suppress("DEPRECATION")
    private fun wakePanelScreen(): Boolean {
        val pm = getSystemService(Context.POWER_SERVICE) as? PowerManager ?: return false
        return runCatching {
            val wakeLock = pm.newWakeLock(
                PowerManager.SCREEN_BRIGHT_WAKE_LOCK or PowerManager.ACQUIRE_CAUSES_WAKEUP,
                "workdeck:wake_screen",
            )
            wakeLock.acquire(WAKE_LOCK_TIMEOUT_MS)
            if (wakeLock.isHeld) {
                wakeLock.release()
            }
            true
        }.getOrDefault(false)
    }

    private fun triggerInputSourceSwitcher(): Boolean {
        // Attempt standard Android TV / Display input picker intent; fallback to display settings.
        val tvInputIntent = Intent("android.media.tv.action.SETUP_INPUTS").apply {
            addFlags(Intent.FLAG_ACTIVITY_NEW_TASK)
        }
        val startedTvInput = runCatching {
            startActivity(tvInputIntent)
            true
        }.getOrDefault(false)
        if (startedTvInput) return true

        val displaySettingsIntent = Intent(Settings.ACTION_DISPLAY_SETTINGS).apply {
            addFlags(Intent.FLAG_ACTIVITY_NEW_TASK)
        }
        return runCatching {
            startActivity(displaySettingsIntent)
            true
        }.getOrDefault(false)
    }

    @Suppress("DEPRECATION")
    private fun currentDisplaySize(): Pair<Int, Int> {
        val wm = getSystemService(Context.WINDOW_SERVICE) as? WindowManager ?: return 0 to 0
        return if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.R) {
            val bounds = wm.currentWindowMetrics.bounds
            bounds.width() to bounds.height()
        } else {
            val metrics = DisplayMetrics()
            wm.defaultDisplay?.getRealMetrics(metrics)
            metrics.widthPixels to metrics.heightPixels
        }
    }

    companion object {
        private const val TAG = "WorkdeckAccessibility"
        private const val STROKE_SEGMENT_DURATION_MS = 20L
        private const val FINAL_STROKE_DURATION_MS = 10L
        private const val WAKE_LOCK_TIMEOUT_MS = 1_500L
        private const val MAX_TEXT_SEQUENCE_CHARS = 1_024
        private const val MAX_CLIPBOARD_CHARS = 16_384

        @Volatile
        var instance: PanelAccessibilityService? = null
            private set
    }
}

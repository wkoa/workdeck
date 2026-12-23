// SPDX-License-Identifier: MIT OR Apache-2.0
package org.workdeck.panelagent.input

import org.workdeck.panelagent.protocol.TouchAction
import org.workdeck.panelagent.protocol.TouchEvent

data class ScreenPoint(
    val x: Float,
    val y: Float,
)

sealed interface TranslatedStrokeStep {
    data class Start(
        val pointerId: Int,
        val point: ScreenPoint,
    ) : TranslatedStrokeStep

    data class Move(
        val pointerId: Int,
        val from: ScreenPoint,
        val to: ScreenPoint,
    ) : TranslatedStrokeStep

    data class Finish(
        val pointerId: Int,
        val from: ScreenPoint,
        val to: ScreenPoint,
        val cancelled: Boolean,
    ) : TranslatedStrokeStep

    data object Ignored : TranslatedStrokeStep
}

/**
 * Pure, deterministic multi-touch coordinate clamping and stroke state tracker.
 *
 * Clamps normalized `[0.0, 1.0]` coordinates to real display bounds, rejects NaN/Infinity,
 * bounds concurrent pointers to prevent resource exhaustion, and guarantees complete cleanup
 * on cancel/disconnect/consent revocation.
 */
class TouchGestureTranslator(
    private val maxPointers: Int = MAX_CONCURRENT_POINTERS,
) {
    private val lock = Any()
    private val activePointers = LinkedHashMap<Int, ScreenPoint>()

    fun activePointerCount(): Int = synchronized(lock) { activePointers.size }

    fun clampToDisplay(
        xNorm: Float,
        yNorm: Float,
        displayWidthPx: Int,
        displayHeightPx: Int,
    ): ScreenPoint? {
        if (!xNorm.isFinite() || !yNorm.isFinite()) return null
        if (displayWidthPx <= 0 || displayHeightPx <= 0) return null

        val clampedXNorm = xNorm.coerceIn(0.0f, 1.0f)
        val clampedYNorm = yNorm.coerceIn(0.0f, 1.0f)
        val maxX = (displayWidthPx - 1).coerceAtLeast(0).toFloat()
        val maxY = (displayHeightPx - 1).coerceAtLeast(0).toFloat()
        return ScreenPoint(
            x = (clampedXNorm * maxX).coerceIn(0.0f, maxX),
            y = (clampedYNorm * maxY).coerceIn(0.0f, maxY),
        )
    }

    fun processEvent(
        event: TouchEvent,
        displayWidthPx: Int,
        displayHeightPx: Int,
    ): TranslatedStrokeStep = synchronized(lock) {
        val point = clampToDisplay(event.xNorm, event.yNorm, displayWidthPx, displayHeightPx)
            ?: return@synchronized TranslatedStrokeStep.Ignored

        when (event.action) {
            TouchAction.DOWN -> {
                if (event.pointerId !in activePointers && activePointers.size >= maxPointers) {
                    return@synchronized TranslatedStrokeStep.Ignored
                }
                activePointers[event.pointerId] = point
                TranslatedStrokeStep.Start(pointerId = event.pointerId, point = point)
            }

            TouchAction.MOVE -> {
                val previous = activePointers[event.pointerId]
                    ?: return@synchronized TranslatedStrokeStep.Ignored
                activePointers[event.pointerId] = point
                TranslatedStrokeStep.Move(
                    pointerId = event.pointerId,
                    from = previous,
                    to = point,
                )
            }

            TouchAction.UP -> {
                val previous = activePointers.remove(event.pointerId)
                    ?: return@synchronized TranslatedStrokeStep.Ignored
                TranslatedStrokeStep.Finish(
                    pointerId = event.pointerId,
                    from = previous,
                    to = point,
                    cancelled = false,
                )
            }

            TouchAction.CANCEL -> {
                val previous = activePointers.remove(event.pointerId)
                    ?: return@synchronized TranslatedStrokeStep.Ignored
                TranslatedStrokeStep.Finish(
                    pointerId = event.pointerId,
                    from = previous,
                    to = previous,
                    cancelled = true,
                )
            }
        }
    }

    /**
     * Drains all active pointers and returns finish steps so the AccessibilityService can
     * release every open touch stroke cleanly on disconnect or consent revocation.
     */
    fun cancelAllActiveStrokes(): List<TranslatedStrokeStep.Finish> = synchronized(lock) {
        if (activePointers.isEmpty()) return@synchronized emptyList()
        val finishes = activePointers.entries.map { (pointerId, lastPoint) ->
            TranslatedStrokeStep.Finish(
                pointerId = pointerId,
                from = lastPoint,
                to = lastPoint,
                cancelled = true,
            )
        }
        activePointers.clear()
        finishes
    }

    companion object {
        const val MAX_CONCURRENT_POINTERS = 10
    }
}

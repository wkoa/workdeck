// SPDX-License-Identifier: MIT OR Apache-2.0
package org.workdeck.panelagent.input

import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test
import org.workdeck.panelagent.protocol.TouchAction
import org.workdeck.panelagent.protocol.TouchEvent

class TouchGestureTranslatorTest {
    @Test
    fun clampsCoordinatesAndRejectsNonFiniteInputs() {
        val translator = TouchGestureTranslator()

        val clamped = translator.clampToDisplay(-0.5f, 1.8f, 1920, 1080)!!
        assertEquals(0.0f, clamped.x, 0.001f)
        assertEquals(1079.0f, clamped.y, 0.001f)

        assertNull(translator.clampToDisplay(Float.NaN, 0.5f, 1920, 1080))
        assertNull(translator.clampToDisplay(0.5f, Float.POSITIVE_INFINITY, 1920, 1080))
        assertNull(translator.clampToDisplay(0.5f, 0.5f, 0, 1080))
    }

    @Test
    fun tracksMultiTouchPointersAndCancelsAllCleanlyOnDisconnect() {
        val translator = TouchGestureTranslator()

        val start0 = translator.processEvent(
            TouchEvent(action = TouchAction.DOWN, pointerId = 0, xNorm = 0.2f, yNorm = 0.2f),
            1000,
            1000,
        )
        assertTrue(start0 is TranslatedStrokeStep.Start)

        val start1 = translator.processEvent(
            TouchEvent(action = TouchAction.DOWN, pointerId = 1, xNorm = 0.8f, yNorm = 0.8f),
            1000,
            1000,
        )
        assertTrue(start1 is TranslatedStrokeStep.Start)
        assertEquals(2, translator.activePointerCount())

        val move0 = translator.processEvent(
            TouchEvent(action = TouchAction.MOVE, pointerId = 0, xNorm = 0.3f, yNorm = 0.3f),
            1000,
            1000,
        )
        assertTrue(move0 is TranslatedStrokeStep.Move)

        val finishes = translator.cancelAllActiveStrokes()
        assertEquals(2, finishes.size)
        assertTrue(finishes.all { it.cancelled })
        assertEquals(0, translator.activePointerCount())
    }
}

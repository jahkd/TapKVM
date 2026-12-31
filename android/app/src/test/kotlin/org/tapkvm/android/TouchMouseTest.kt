package org.tapkvm.android

import androidx.compose.ui.geometry.Offset
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

/** The fingers as the mouse of the source (D229), on a picture of 1000×500. */
class TouchMouseTest {
    private val did = mutableListOf<String>()
    private val out = object : MouseOut {
        override fun click(x: Float, y: Float, button: Int) { did += "click $x $y $button" }
        override fun drag(x: Float, y: Float, held: Boolean) { did += "drag $x $y $held" }
        override fun moveBy(dx: Float, dy: Float, held: Boolean) { did += "move $dx $dy $held" }
        override fun wheel(x: Float, y: Float, steps: Int) { did += "wheel $steps" }
    }

    private fun touch(relative: Boolean = false) = TouchMouse(out, relative, 1000f, 500f, slop = 10f, step = 50f)
    private fun TouchMouse.at(vararg p: Pair<Int, Int>) = fingers(p.map { Offset(it.first.toFloat(), it.second.toFloat()) })

    @Test
    fun aTapALongPressAndMoreFingersAreTheThreeButtons() {
        touch().run { at(250 to 250); at(253 to 251); end() }
        touch().run { at(500 to 250); assertTrue(waits); longPress(); assertFalse(waits); end() }
        touch().run { at(500 to 250); at(500 to 250, 600 to 250); assertFalse("two fingers are no long press", waits); at(600 to 250); end() }
        touch().run { at(400 to 250); at(400 to 250, 500 to 250); at(400 to 250, 500 to 250, 600 to 250); end() }
        assertEquals(listOf("click 0.25 0.5 1", "click 0.5 0.5 2", "click 0.5 0.5 2", "click 0.4 0.5 4"), did)
    }

    @Test
    fun oneFingerDragsFromWhereItLanded() {
        touch().run { at(100 to 100); at(105 to 100); at(200 to 100); at(300 to 200); end() }
        assertEquals(listOf("drag 0.1 0.2 true", "drag 0.2 0.2 true", "drag 0.3 0.4 true", "drag 0.3 0.4 false"), did)
    }

    @Test
    fun aTouchThatAndroidTakesAwayReleasesTheButtonAndNeverClicks() {
        touch().run { at(100 to 100); end(cancelled = true) }
        assertEquals(emptyList<String>(), did)
        touch().run { at(100 to 100); at(200 to 100); end(cancelled = true) }
        assertEquals("drag 0.2 0.2 false", did.last())
    }

    @Test
    fun twoFingersTurnTheWheelAndTheLastOneDoesNotDrag() {
        touch().run {
            at(400 to 100, 600 to 100)
            at(400 to 160, 600 to 160)
            at(400 to 200, 600 to 200)
            at(400 to 90, 600 to 90)
            at(600 to 90)
            at(700 to 300)
            end()
        }
        // Down 60 and 40: two steps up. Then up 110: two steps down, the rest waits.
        assertEquals(listOf("wheel 1", "wheel 1", "wheel -2"), did)
    }

    @Test
    fun aSecondFingerEndsADrag() {
        touch().run { at(100 to 100); at(200 to 100); at(200 to 100, 400 to 100); at(200 to 200, 400 to 200); end() }
        assertEquals(listOf("drag 0.1 0.2 true", "drag 0.2 0.2 true", "drag 0.2 0.2 false", "wheel 2"), did)
    }

    @Test
    fun theRelativeMouseTypeIsATouchpad() {
        touch(relative = true).run { at(100 to 100); at(200 to 100); end() }
        assertEquals("moving presses nothing", listOf("move 0.1 0.0 false"), did)
        did.clear()
        touch(relative = true).run { at(100 to 100); longPress(); at(200 to 150); end() }
        assertEquals(listOf("move 0.1 0.1 true", "move 0.0 0.0 false"), did)
        did.clear()
        touch(relative = true).run { at(100 to 100); end() }
        assertEquals(1, did.size)
        assertTrue(did.single().startsWith("click") && did.single().endsWith("1"))
    }

    @Test
    fun aTapAndThenATouchThatMovesIsADragOfTheTouchpad() {
        // As on the touchpad of a laptop (D239). Only a tap with one finger starts it.
        fun again(relative: Boolean) = TouchMouse(out, relative, 1000f, 500f, slop = 10f, step = 50f, again = true)
        assertTrue(touch(relative = true).run { at(100 to 100); end() })
        assertFalse(touch(relative = true).run { at(100 to 100); at(100 to 100, 200 to 100); end() })
        assertFalse(touch(relative = true).run { at(100 to 100); at(200 to 100); end() })
        did.clear()
        assertFalse(again(relative = true).run { at(100 to 100); at(200 to 100); end() })
        assertEquals(listOf("move 0.1 0.0 true", "move 0.0 0.0 false"), did)
        did.clear()
        again(relative = true).run { at(100 to 100); end() }
        assertEquals("a double tap", listOf("click 0.1 0.2 1"), did)
        did.clear()
        again(relative = false).run { at(100 to 100); at(200 to 100); end() }
        assertEquals("the absolute type drags with one finger, as before", listOf("drag 0.1 0.2 true", "drag 0.2 0.2 true", "drag 0.2 0.2 false"), did)
    }
}

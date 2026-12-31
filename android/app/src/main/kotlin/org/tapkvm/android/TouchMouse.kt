package org.tapkvm.android

import androidx.compose.foundation.gestures.awaitEachGesture
import androidx.compose.foundation.gestures.awaitFirstDown
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.input.pointer.PointerInputScope

/** The buttons of the mouse, as in the messages to the box. */
const val LEFT = 1
const val RIGHT = 2
const val MIDDLE = 4
const val BACK = 8
const val FORWARD = 16

/** What the fingers do on the source. Places are from 0 to 1 on the picture. */
interface MouseOut {
    /** Press and release a button there. With the relative mouse type: where the pointer is. */
    fun click(x: Float, y: Float, button: Int)

    /** The left button is held there, or released there. */
    fun drag(x: Float, y: Float, held: Boolean)

    /** Relative mouse type: move by this part of the picture. */
    fun moveBy(dx: Float, dy: Float, held: Boolean)

    /** Turn the wheel: + is up. */
    fun wheel(x: Float, y: Float, steps: Int)
}

/**
 * One touch of the picture while the phone controls the source (D229), from the first finger
 * down to the last one up:
 * - a tap clicks, a long press is a right click, a tap with three fingers is a middle click;
 * - two fingers turn the wheel, a tap with two is a right click;
 * - one finger drags with the left button. With the [relative] mouse type it moves the pointer
 *   as on a touchpad, and drags after a long press or directly after a tap ([again], D239).
 */
class TouchMouse(
    private val out: MouseOut,
    private val relative: Boolean,
    private val w: Float,
    private val h: Float,
    private val slop: Float,
    private val step: Float,
    private val again: Boolean = false,
) {
    private var start = Offset.Zero
    private var at = Offset.Zero
    private var last = 0
    private var most = 0
    private var moved = false
    private var long = false
    private var held = false
    private var rest = 0f

    /** Whether a long press can still come. */
    val waits: Boolean get() = !moved && !long && most <= 1

    /** The fingers that are down now. */
    fun fingers(p: List<Offset>) {
        if (p.isEmpty()) return
        val c = Offset(p.map { it.x }.average().toFloat(), p.map { it.y }.average().toFloat())
        if (p.size != last) {
            // Another finger moves the middle of them, not the hand.
            if (last == 0) start = c
            if (p.size > 1) release()
            last = p.size
            most = maxOf(most, last)
            at = c
            return
        }
        if (!moved) {
            if ((c - at).getDistance() < slop) return
            moved = true
        }
        when {
            most > 1 && last > 1 -> {
                rest += c.y - at.y
                val steps = (rest / step).toInt()
                rest -= steps * step
                if (steps != 0) out.wheel(start.x / w, start.y / h, steps)
            }
            // The last finger of a scroll leaves the glass: no drag.
            most > 1 -> Unit
            relative -> {
                held = long || again
                out.moveBy((c.x - at.x) / w, (c.y - at.y) / h, held)
            }
            else -> {
                if (!held) out.drag(start.x / w, start.y / h, true)
                held = true
                out.drag(c.x / w, c.y / h, true)
            }
        }
        at = c
    }

    fun longPress() {
        long = true
    }

    /** The last finger is up. [cancelled]: Android took the touch away, so it is no click. True: it was a tap. */
    fun end(cancelled: Boolean = false): Boolean {
        if (held) release().also { return false }
        if (cancelled || moved || most == 0) return false
        val button = when {
            most > 2 -> MIDDLE
            most == 2 || long -> RIGHT
            else -> LEFT
        }
        out.click(start.x / w, start.y / h, button)
        return button == LEFT
    }

    private fun release() {
        if (!held) return
        held = false
        if (relative) out.moveBy(0f, 0f, false) else out.drag(at.x / w, at.y / h, false)
    }
}

/** Feeds the touches of the picture to a [TouchMouse]. [felt]: the long press counts now. */
suspend fun PointerInputScope.touchMouse(out: MouseOut, relative: Boolean, step: Float, felt: () -> Unit) {
    var tapped = Long.MIN_VALUE / 2
    awaitEachGesture {
        val first = awaitFirstDown()
        first.consume()
        val again = first.uptimeMillis - tapped < viewConfiguration.doubleTapTimeoutMillis
        val t = TouchMouse(out, relative, size.width.toFloat(), size.height.toFloat(), viewConfiguration.touchSlop, step, again)
        t.fingers(listOf(first.position))
        var now = first.uptimeMillis
        var ended = false
        try {
            while (true) {
                val wait = first.uptimeMillis + viewConfiguration.longPressTimeoutMillis - now
                val e = if (!t.waits) awaitPointerEvent() else withTimeoutOrNull(wait.coerceAtLeast(1)) { awaitPointerEvent() }
                if (e == null) {
                    t.longPress()
                    felt()
                    continue
                }
                e.changes.firstOrNull()?.let { now = it.uptimeMillis }
                val down = e.changes.filter { it.pressed }
                e.changes.forEach { it.consume() }
                if (down.isEmpty()) break
                t.fingers(down.map { it.position })
            }
            ended = true
        } finally {
            // Also when the viewer closes or control ends: no button stays pressed.
            tapped = if (t.end(cancelled = !ended)) now else Long.MIN_VALUE / 2
        }
    }
}

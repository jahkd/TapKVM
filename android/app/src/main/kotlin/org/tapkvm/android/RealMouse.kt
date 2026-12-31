package org.tapkvm.android

import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.input.pointer.PointerButtons
import androidx.compose.ui.input.pointer.PointerEventPass
import androidx.compose.ui.input.pointer.PointerEventType
import androidx.compose.ui.input.pointer.PointerInputScope
import androidx.compose.ui.input.pointer.PointerType
import androidx.compose.ui.input.pointer.isPrimaryPressed
import androidx.compose.ui.input.pointer.isSecondaryPressed
import androidx.compose.ui.input.pointer.isTertiaryPressed

/** What a real mouse does on the source. Places are from 0 to 1 on the picture. */
interface RealMouseOut {
    /** The pointer is there, with these buttons down. */
    fun at(x: Float, y: Float, buttons: Int)

    /** Relative mouse type: the pointer moved by this part of the picture, with these buttons down. */
    fun by(dx: Float, dy: Float, buttons: Int)

    /** The wheel turned: + is up. */
    fun turn(x: Float, y: Float, buttons: Int, steps: Int)
}

/**
 * A mouse or a touchpad at the device, as on a computer with Android apps: the pointer of the
 * source follows it, and each button and the wheel are those of the source. ([TouchMouse] is
 * for fingers.)
 */
class RealMouse(private val out: RealMouseOut, private val relative: Boolean) {
    private var last: Offset? = null
    private var held = 0
    private var rest = 0f

    /** The pointer is at [x], [y] from 0 to 1. Each change goes out once. */
    fun move(x: Float, y: Float, buttons: Int) {
        val p = Offset(x.coerceIn(0f, 1f), y.coerceIn(0f, 1f))
        val before = last
        if (p == before && buttons == held) return
        last = p
        held = buttons
        if (!relative) return out.at(p.x, p.y, buttons)
        out.by(if (before == null) 0f else p.x - before.x, if (before == null) 0f else p.y - before.y, buttons)
    }

    /** A touchpad turns the wheel in small parts: they go out as whole steps. [down]: + is down, as Compose has it. */
    fun wheel(down: Float) {
        rest -= down
        val steps = rest.toInt()
        if (steps == 0) return
        rest -= steps
        val p = last ?: Offset.Zero
        out.turn(p.x, p.y, held, steps)
    }

    /** The pointer left the picture, or the viewer closes: no button stays down. */
    fun gone() {
        if (held != 0) last?.let { move(it.x, it.y, 0) }
        last = null
        rest = 0f
    }
}

/** The buttons as in the messages to the box. */
fun buttonsOf(b: PointerButtons): Int =
    (if (b.isPrimaryPressed) LEFT else 0) or (if (b.isSecondaryPressed) RIGHT else 0) or (if (b.isTertiaryPressed) MIDDLE else 0)

/** Feeds a real mouse to [RealMouse], before the fingers see its events. [bottom]: the pointer is at the lower edge. */
suspend fun PointerInputScope.realMouse(out: RealMouseOut, relative: Boolean, bottom: () -> Unit) {
    val mouse = RealMouse(out, relative)
    try {
        awaitPointerEventScope {
            while (true) {
                val e = awaitPointerEvent(PointerEventPass.Initial)
                val c = e.changes.firstOrNull { it.type == PointerType.Mouse } ?: continue
                val (w, h) = size.width.toFloat() to size.height.toFloat()
                if (w <= 0f || h <= 0f) continue
                if (e.type == PointerEventType.Exit && buttonsOf(e.buttons) == 0) mouse.gone() else mouse.move(c.position.x / w, c.position.y / h, buttonsOf(e.buttons))
                if (e.type == PointerEventType.Scroll) mouse.wheel(c.scrollDelta.y)
                if (c.position.y >= h - 2) bottom()
                e.changes.forEach { it.consume() }
            }
        }
    } finally {
        mouse.gone()
    }
}

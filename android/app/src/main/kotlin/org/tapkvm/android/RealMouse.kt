package org.tapkvm.android

import android.content.Context
import android.content.res.Configuration
import android.view.InputDevice
import android.view.MotionEvent
import android.view.View
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.input.pointer.PointerButtons
import androidx.compose.ui.input.pointer.PointerEventPass
import androidx.compose.ui.input.pointer.PointerEventType
import androidx.compose.ui.input.pointer.PointerInputScope
import androidx.compose.ui.input.pointer.PointerType
import androidx.compose.ui.input.pointer.isBackPressed
import androidx.compose.ui.input.pointer.isForwardPressed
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
    (if (b.isPrimaryPressed) LEFT else 0) or (if (b.isSecondaryPressed) RIGHT else 0) or (if (b.isTertiaryPressed) MIDDLE else 0) or
        (if (b.isBackPressed) BACK else 0) or (if (b.isForwardPressed) FORWARD else 0)

/**
 * Feeds a real mouse to [RealMouse], before the fingers see its events. [bottom]: the pointer is
 * at the lower edge. [pan]: two fingers on a touchpad that move this far are one step of the
 * wheel. [clicked]: the last button is up again.
 */
suspend fun PointerInputScope.realMouse(out: RealMouseOut, relative: Boolean, pan: Float, bottom: () -> Unit, clicked: () -> Unit = {}) {
    val mouse = RealMouse(out, relative)
    try {
        awaitPointerEventScope {
            // Where two fingers on a touchpad were (before Android 14).
            var swipe: Offset? = null
            var held = 0
            while (true) {
                val e = awaitPointerEvent(PointerEventPass.Initial)
                // A touchpad can say that it is a finger. A touchscreen has another source.
                val pad = e.motionEvent?.isFromSource(InputDevice.SOURCE_MOUSE) == true
                val c = e.changes.firstOrNull { pad || it.type == PointerType.Mouse } ?: continue
                val (w, h) = size.width.toFloat() to size.height.toFloat()
                if (w <= 0f || h <= 0f) continue
                // Before Android 14, two fingers on a touchpad are a press without a button. The
                // place moves with the content, so it is the wheel and not a drag (D239).
                // A touchpad can leave the button out while it moves: the button stays down until the release.
                val said = buttonsOf(e.buttons)
                val buttons = if (said == 0 && c.pressed && e.type == PointerEventType.Move) held else said
                if (e.type == PointerEventType.Press && e.motionEvent?.buttonState == 0) swipe = c.position
                // A button that comes after its press is a drag from there, and no scroll.
                if (buttons != 0) swipe = null.also { swipe?.let { mouse.move(it.x / w, it.y / h, buttons) } }
                swipe?.let {
                    mouse.wheel((it.y - c.position.y) / pan)
                    swipe = if (c.pressed) c.position else null
                    e.changes.forEach { c -> c.consume() }
                }
                if (swipe != null || e.type == PointerEventType.Release && e.changes.all { it.isConsumed }) continue
                if (e.type == PointerEventType.Exit && buttons == 0) mouse.gone() else mouse.move(c.position.x / w, c.position.y / h, buttons)
                // Not while a button is down: a new owner of the mouse ends the drag.
                if (held != 0 && buttons == 0) clicked()
                held = buttons
                if (e.type == PointerEventType.Scroll) mouse.wheel(c.scrollDelta.y)
                // Two fingers on a touchpad, from Android 14 (D239): pixels, not steps of a wheel.
                if (e.type == PointerEventType.PanMove) mouse.wheel(c.panOffset.y / pan)
                if (c.position.y >= h - 2) bottom()
                e.changes.forEach { it.consume() }
            }
        }
    } finally {
        mouse.gone()
    }
}

/** A Chromebook, or another computer that runs Android apps in windows. */
fun isComputer(ctx: Context): Boolean = COMPUTERS.any { ctx.packageManager.hasSystemFeature(it) }

private val COMPUTERS = listOf("org.chromium.arc", "org.chromium.arc.device_management", "android.hardware.type.pc")

/**
 * The relative mouse type (for DVRs) with a real mouse: after a click on the picture, Android
 * gives each movement to [out], also at the edge of the screen. It ends with control. Only with
 * a real keyboard: Ctrl+Alt+R must be there to get the mouse back.
 */
class CapturedMouse(private val shown: () -> View?, private val out: RealMouseOut, private val size: () -> Pair<Int, Int>) {
    private var rest = 0f

    private var taken: View? = null
    private var touchpad = false

    /** Android gives the movements to the view with the focus: this is the picture itself. */
    fun take() {
        val view = shown() ?: return
        if (touchpad || view.hasPointerCapture() || view.resources.configuration.keyboard != Configuration.KEYBOARD_QWERTY) return
        taken = view
        view.isFocusableInTouchMode = true
        view.defaultFocusHighlightEnabled = false
        view.requestFocus()
        view.setOnCapturedPointerListener { _, e -> event(e) }
        view.requestPointerCapture()
    }

    fun leave() {
        val view = taken ?: return
        taken = null
        view.setOnCapturedPointerListener(null)
        view.releasePointerCapture()
        view.isFocusableInTouchMode = false
        view.isFocusable = false
    }

    private fun event(e: MotionEvent): Boolean {
        // A touchpad tells the places of the fingers here, not movements: without capture, Android makes a pointer of them.
        val b = (if (e.isButtonPressed(MotionEvent.BUTTON_PRIMARY)) LEFT else 0) or
            (if (e.isButtonPressed(MotionEvent.BUTTON_SECONDARY)) RIGHT else 0) or
            (if (e.isButtonPressed(MotionEvent.BUTTON_TERTIARY)) MIDDLE else 0) or
            (if (e.isButtonPressed(MotionEvent.BUTTON_BACK)) BACK else 0) or
            (if (e.isButtonPressed(MotionEvent.BUTTON_FORWARD)) FORWARD else 0)
        if (!e.isFromSource(InputDevice.SOURCE_MOUSE_RELATIVE)) {
            touchpad = true
            leave()
            // The click that asked for the capture can end here: the button must not stay down.
            out.by(0f, 0f, b)
            return true
        }
        val (w, h) = size()
        if (w <= 0 || h <= 0) return true
        if (e.actionMasked == MotionEvent.ACTION_SCROLL) {
            rest += e.getAxisValue(MotionEvent.AXIS_VSCROLL)
            val steps = rest.toInt()
            rest -= steps
            if (steps != 0) out.turn(0f, 0f, b, steps)
            return true
        }
        // One event can have some movements.
        var (dx, dy) = e.x to e.y
        for (i in 0 until e.historySize) {
            dx += e.getHistoricalX(i)
            dy += e.getHistoricalY(i)
        }
        out.by(dx / w, dy / h, b)
        return true
    }
}

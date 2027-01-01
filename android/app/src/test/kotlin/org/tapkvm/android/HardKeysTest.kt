package org.tapkvm.android

import android.view.KeyEvent
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

class HardKeysTest {
    @Test
    fun aKeyCountsByItsPlace() {
        // The first letter key of a French keyboard is A. The source reads the place of Q.
        assertEquals("KeyQ", hardKey(KeyEvent.KEYCODE_A, 16))
        assertEquals("KeyA", hardKey(KeyEvent.KEYCODE_A, 30))
        assertEquals("without a place, its letter", "KeyA", hardKey(KeyEvent.KEYCODE_A, 0))
        assertEquals("an unknown place, its letter", "KeyZ", hardKey(KeyEvent.KEYCODE_Z, 999))
        assertEquals("Digit0", hardKey(KeyEvent.KEYCODE_0, 11))
        assertEquals("KeyM", hardKey(KeyEvent.KEYCODE_M, 50))
        assertEquals("Slash", hardKey(KeyEvent.KEYCODE_SLASH, 53))
        // A place never makes a letter of another key.
        assertEquals("Escape", hardKey(KeyEvent.KEYCODE_ESCAPE, 16))
        assertEquals("ArrowUp", hardKey(KeyEvent.KEYCODE_DPAD_UP, 103))
        assertEquals("F12", hardKey(KeyEvent.KEYCODE_F12, 88))
    }

    @Test
    fun theKeyBarHasEnterNearItsStart() {
        // A DVR menu needs it, and the Send key of some phone keyboards is hard to find.
        assertTrue(BAR_KEYS.take(3).any { (label, code, sticky) -> label == "Enter" && code == "Enter" && !sticky })
    }

    @Test
    fun theKeysOfTheDeviceStayWithAndroid() {
        for (k in listOf(KeyEvent.KEYCODE_VOLUME_UP, KeyEvent.KEYCODE_VOLUME_DOWN, KeyEvent.KEYCODE_BACK, KeyEvent.KEYCODE_HOME, KeyEvent.KEYCODE_POWER)) {
            assertNull(hardKey(k, 16))
        }
    }

    private val e = FakeEngine()
    private val m = AppModel(e, AtOnce, MapPrefs())

    private fun watching(control: Boolean, more: String = "") {
        e.boxes = """[{"name":"rack","address":"192.0.2.5:443","signedIn":true,"tunnel":false,"status":"online"}]"""
        m.poll()
        m.open(m.boxes.single())
        stream(control, more)
        e.calls.clear()
    }

    private fun stream(control: Boolean, more: String = "") {
        e.stream = """{"state":"Connected","control":$control,"keyboard":true,"width":1000,"height":500$more}"""
        m.poll()
    }

    @Test
    fun aRealKeyboardHoldsItsKeysOnTheSource() {
        watching(control = true)
        assertTrue(m.hardKey("ShiftLeft", true))
        assertTrue(m.hardKey("KeyA", true))
        assertTrue("the source repeats a held key itself", m.hardKey("KeyA", true))
        assertTrue(m.hardKey("KeyA", false))
        assertTrue(m.hardKey("ShiftLeft", false))
        assertEquals(listOf("hold ShiftLeft true", "hold KeyA true", "hold KeyA false", "hold ShiftLeft false"), e.calls)
    }

    @Test
    fun escapeGoesToTheSourceAndDoesNotCloseTheViewer() {
        watching(control = true)
        assertTrue(m.hardKey("Escape", true))
        assertTrue(m.screen is Screen.Viewer)
        assertEquals(listOf("hold Escape true"), e.calls)
    }

    @Test
    fun aRealKeyboardTypesIntoTheOpenField() {
        watching(control = true)
        m.typing = true
        assertFalse("the letter is for the field", m.hardKey("KeyA", true))
        assertTrue("Esc is for the source", m.hardKey("Escape", true))
        assertTrue(m.hardKey("Escape", false))
        assertEquals(listOf("key Escape []"), e.calls)
    }

    @Test
    fun withoutControlTheKeysStayWithTheApp() {
        watching(control = false)
        assertFalse(m.hardKey("KeyA", true))
        assertTrue(e.calls.isEmpty())
        // As in the desktop client: Ctrl+Alt+C takes control.
        m.hardKey("ControlLeft", true)
        m.hardKey("AltLeft", true)
        assertTrue(m.hardKey("KeyC", true))
        assertEquals(listOf("control true"), e.calls)
    }

    @Test
    fun ctrlAltRGivesControlBackAndLeavesNoKeyDown() {
        watching(control = true)
        m.hardKey("ControlLeft", true)
        m.hardKey("AltLeft", true)
        e.calls.clear()
        assertTrue(m.hardKey("KeyR", true))
        assertEquals(listOf("keysUp", "control false"), e.calls)
        assertTrue("its release is not for the app", m.hardKey("KeyR", false))
        assertEquals(2, e.calls.size)
    }

    @Test
    fun noKeyStaysDownWhenTheAppLosesTheKeyboard() {
        watching(control = true)
        m.hardKey("KeyA", true)
        m.keyboardLost()
        assertEquals("keysUp", e.calls.last())
        m.keyboardLost()
        assertEquals("said once", 1, e.calls.count { it == "keysUp" })
        // Under an open sheet the keys are for the sheet.
        m.open(Sheet.More)
        assertFalse(m.hardKey("KeyA", true))
    }

    @Test
    fun aRealMouseMovesWithEachButtonAndItsWheel() {
        watching(control = true)
        val r = RealMouse(m.realMouse, relative = false)
        r.move(0.5f, 0.25f, 0)
        r.move(0.5f, 0.25f, 0)
        r.move(0.5f, 0.25f, RIGHT)
        r.move(0.6f, 0.25f, RIGHT)
        r.move(0.6f, 0.25f, 0)
        r.wheel(1f)
        r.wheel(-0.4f)
        r.wheel(-0.7f)
        r.move(1.2f, -0.1f, LEFT)
        r.gone()
        assertEquals(
            listOf(
                "pointer 0.5 0.25 0", "pointer 0.5 0.25 2", "pointer 0.6 0.25 2", "pointer 0.6 0.25 0", "pointer 0.6 0.25 0 wheel -1",
                "pointer 0.6 0.25 0 wheel 1", "pointer 1.0 0.0 1", "pointer 1.0 0.0 0",
            ),
            e.calls,
        )
    }

    @Test
    fun aRealMouseMovesARelativePointerBySteps() {
        watching(control = true, more = ""","mouse":"relative"""")
        val r = RealMouse(m.realMouse, relative = true)
        r.move(0.5f, 0.5f, 0)
        r.move(0.51f, 0.48f, 0)
        r.move(0.51f, 0.48f, LEFT)
        r.wheel(-2f)
        r.gone()
        assertEquals(listOf("moved 0 0 0 0", "moved 10 -10 0 0", "moved 0 0 1 0", "moved 0 0 1 2", "moved 0 0 0 0"), e.calls)
    }

    /** Over VNC, the pointer has its own place: the one of the source must follow it, also after the wheel. */
    @Test
    fun aFreeMouseGivesPlacesWithTheRelativeType() {
        watching(control = true, more = ""","mouse":"relative"""")
        assertTrue("as before, until a person changes it", m.captureMouse && m.stepsOfMouse)
        m.chooseCapture(false)
        assertFalse(m.stepsOfMouse)
        val r = RealMouse(m.realMouse, relative = m.stepsOfMouse)
        r.move(0.5f, 0.25f, 0)
        r.move(0.5f, 0.25f, LEFT)
        r.move(0.5f, 0.25f, 0)
        r.wheel(1f)
        assertEquals(listOf("pointer 0.5 0.25 0", "pointer 0.5 0.25 1", "pointer 0.5 0.25 0", "pointer 0.5 0.25 0 wheel -1"), e.calls)
    }

    @Test
    fun ctrlAltMFreesTheMouseAndControlStays() {
        watching(control = true, more = ""","mouse":"relative"""")
        for (free in listOf(true, false)) {
            m.hardKey("ControlLeft", true)
            m.hardKey("AltLeft", true)
            e.calls.clear()
            assertTrue(m.hardKey("KeyM", true))
            assertEquals(!free, m.captureMouse)
            assertTrue("its release is not for the source", m.hardKey("KeyM", false))
            assertEquals("no key stays down", listOf("keysUp"), e.calls)
        }
        assertTrue(m.stream.control)
    }

    @Test
    fun ctrlAltMGoesToTheSourceWithTheAbsoluteType() {
        watching(control = true)
        m.hardKey("ControlLeft", true)
        m.hardKey("AltLeft", true)
        m.hardKey("KeyM", true)
        assertEquals("hold KeyM true", e.calls.last())
        assertTrue(m.captureMouse)
    }

    @Test
    fun keysWithoutANameInAndroidCountByTheirPlace() {
        assertEquals("F13", hardKey(KeyEvent.KEYCODE_UNKNOWN, 183))
        assertEquals("F24", hardKey(KeyEvent.KEYCODE_UNKNOWN, 194))
        assertEquals("IntlRo", hardKey(KeyEvent.KEYCODE_RO, 89))
        assertEquals("IntlYen", hardKey(KeyEvent.KEYCODE_YEN, 124))
        assertEquals("Lang1", hardKey(KeyEvent.KEYCODE_UNKNOWN, 122))
        assertEquals("IntlBackslash", hardKey(KeyEvent.KEYCODE_BACKSLASH, 86))
        assertEquals("Backslash", hardKey(KeyEvent.KEYCODE_BACKSLASH, 43))
        assertEquals("MediaPlayPause", hardKey(KeyEvent.KEYCODE_MEDIA_PLAY_PAUSE, 164))
        assertEquals("the volume stays with Android", null, hardKey(KeyEvent.KEYCODE_VOLUME_UP, 115))
        assertEquals(null, hardKey(KeyEvent.KEYCODE_BACK, 158))
    }

    @Test
    fun eachButtonOfAMouseHasItsBit() {
        val b = { bits: Int -> buttonsOf(androidx.compose.ui.input.pointer.PointerButtons(bits)) }
        assertEquals(listOf(1, 2, 4, 8, 16), listOf(1, 2, 4, 8, 16).map(b))
        assertEquals(17, b(17))
    }
}

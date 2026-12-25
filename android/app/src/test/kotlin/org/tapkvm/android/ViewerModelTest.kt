package org.tapkvm.android

import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

/** The viewer's taps, full screen and its dock, and typing (lost in the rewrite in Compose, D166; back in D177). */
class ViewerModelTest {
    private val e = FakeEngine()
    private val m = AppModel(e, AtOnce, MapPrefs())

    private fun watching() {
        e.boxes = """[{"name":"rack","address":"192.0.2.5:443","signedIn":true,"tunnel":false,"status":"online"}]"""
        m.poll()
        m.open(m.boxes.single())
        m.poll()
    }

    private fun inControl() {
        e.stream = e.stream.replace("\"control\":false", "\"control\":true")
        m.poll()
    }

    private fun pointers() = e.calls.filter { it.startsWith("pointer") }

    @Test
    fun aTapInControlIsAClickThere() {
        watching()
        m.tap(0.25f, 0.5f)
        assertEquals("Take control first.", m.note)
        assertTrue(pointers().isEmpty())
        inControl()
        m.tap(0.25f, 0.5f)
        assertEquals(listOf("pointer 0.25 0.5 1", "pointer 0.25 0.5 0"), pointers())
    }

    @Test
    fun aDoubleTapTurnsFullScreenOnAndOff() {
        watching()
        m.doubleTap()
        assertTrue(m.fullScreen)
        m.doubleTap()
        assertFalse(m.fullScreen)
    }

    @Test
    fun fullScreenStartsWithTheDockShown() {
        watching()
        m.toggleFullScreen()
        assertTrue("the controls show first, then hide", m.dock)
        m.hideDock()
        assertFalse(m.dock)
    }

    @Test
    fun inFullScreenATapWhileWatchingShowsOrHidesTheDock() {
        watching()
        m.toggleFullScreen()
        m.hideDock()
        m.tap(0.5f, 0.5f)
        assertTrue(m.dock)
        assertNull("no note: the tap is for the dock", m.note)
        m.tap(0.5f, 0.5f)
        assertFalse(m.dock)
        assertTrue(pointers().isEmpty())
    }

    @Test
    fun inFullScreenATapInControlClicksAndBringsTheDockBack() {
        watching()
        inControl()
        m.toggleFullScreen()
        m.hideDock()
        m.tap(0.5f, 0.5f)
        assertTrue(m.dock)
        assertEquals(listOf("pointer 0.5 0.5 1", "pointer 0.5 0.5 0"), pointers())
    }

    @Test
    fun theDockStaysWhileASheetIsOpen() {
        watching()
        m.toggleFullScreen()
        m.open(Sheet.More)
        m.hideDock()
        assertTrue(m.dock)
    }

    @Test
    fun typingWithoutControlSaysWhy() {
        watching()
        m.typing("", "a")
        assertEquals("Take control first.", m.note)
        assertTrue(e.calls.none { it.startsWith("typed") })
    }

    @Test
    fun theKeyboardBarIsOneRowWhenLittleRoomIsLeft() {
        // Two rows need room for a picture worth seeing as well.
        assertFalse(keyboardBarOneRow(600f))
        assertTrue(keyboardBarOneRow(200f))
        assertTrue(keyboardBarOneRow(0f))
    }

    @Test
    fun pullingTheListDownRefreshesIt() {
        m.refresh()
        assertTrue(e.calls.contains("refresh"))
        assertFalse("done after the short wait", m.refreshing)
    }

    @Test
    fun anInternetNameThatDoesNotAnswerPointsToThePairingCode() {
        // Over the internet a box is added only with its pairing code, which pins its certificate (D176).
        e.contact = """{"error":"Could not reach kvm.example.com"}"""
        m.add("kvm.example.com")
        val said = (m.sheet as Sheet.Trust).contact?.exceptionOrNull()?.message.orEmpty()
        assertTrue(said, said.contains("pairing code"))
        m.add("192.168.1.20")
        val local = (m.sheet as Sheet.Trust).contact?.exceptionOrNull()?.message.orEmpty()
        assertTrue(local, local.isNotEmpty() && !local.contains("pairing code"))
    }

    @Test
    fun eachTouchKeepsTheDockLonger() {
        // The timer of the dock starts again when this number changes.
        e.boxes = """[{"name":"rack","address":"192.0.2.5:443","signedIn":true,"tunnel":false,"status":"online"}]"""
        e.stream = e.stream.replace("\"control\":false", "\"control\":true")
        m.poll()
        m.open(m.boxes.single())
        m.poll()
        m.toggleFullScreen()
        val first = m.dockTouches
        m.tap(0.5f, 0.5f)
        val second = m.dockTouches
        m.tap(0.5f, 0.5f)
        assertTrue("$first, $second, ${m.dockTouches}", first < second && second < m.dockTouches)
    }

    @Test
    fun theScreenStaysOnUntilTheStreamEnds() {
        watching()
        assertTrue(keepScreenOn(m.stream))
        assertTrue("while it connects again", keepScreenOn(StreamInfo(state = "Connection lost (x): trying again in 1 s", width = 1280)))
        assertFalse(keepScreenOn(StreamInfo(state = "x", ended = "x")))
    }

    @Test
    fun aPictureThatIsNotLiveSaysWhy() {
        val live = StreamInfo(state = "Connected", width = 1280, height = 720, details = "numbers")
        assertNull(textOverPicture(live, false))
        assertEquals("numbers", textOverPicture(live, true))
        for (state in listOf("No HDMI signal", "Connection lost (x): trying again in 1 s", "Connecting…")) {
            assertEquals(state, textOverPicture(live.copy(state = state), false))
        }
        assertEquals("before the first picture", "Connected", textOverPicture(live.copy(width = 0), false))
        assertNull("the panel in the middle says why it stopped", textOverPicture(live.copy(state = "x", ended = "x"), false))
        assertNull("also before the first picture", textOverPicture(live.copy(width = 0, state = "x", ended = "x"), false))
    }
}

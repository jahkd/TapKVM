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
        assertFalse("the field keeps the text", m.sendTyped("a"))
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

    private fun restart(json: String) {
        e.stream = """{"state":"Connected","width":1280,"height":720,"restart":$json}"""
        m.poll()
    }

    @Test
    fun aRestartOfTheBoxShowsAndCanBePostponed() {
        // System updates on the box need a restart (D198).
        watching()
        assertNull(m.stream.restart)
        restart("""{"text":"The box restarts in 5:00.","reason":"System updates are installed.","postpone":"offer"}""")
        assertEquals(Restart("The box restarts in 5:00.", "System updates are installed.", Postpone.Offer), m.stream.restart)
        assertNull("the card says it, not a message too", m.note)
        e.stream = e.stream.replace("offer", "asked")
        m.postponeRestart()
        assertEquals(1, e.calls.count { it == "postponeRestart" })
        assertEquals("the button changes at once, not at the next poll", Postpone.Asked, m.stream.restart?.postpone)
        restart("""{"text":"The box restarts in 4:58.","reason":"","postpone":"no"}""")
        assertEquals(Postpone.No, m.stream.restart?.postpone)
        restart("null")
        assertNull(m.stream.restart)
    }

    @Test
    fun theEndOfTheCountdownIsSaidOnce() {
        watching()
        e.stream = """{"state":"Connected","restart":null,"say":"The box does not restart now."}"""
        m.poll()
        assertEquals("The box does not restart now.", m.note)
        m.noteSeen()
        e.stream = """{"state":"Connected","restart":null,"say":null}"""
        m.poll()
        assertNull(m.note)
    }

    private fun tuned(more: String) {
        e.stream = e.stream.dropLast(1) + ",$more}"
        m.poll()
    }

    @Test
    fun theRelativeMouseTypeMovesByWholePixels() {
        // The source gets steps, as from a plugged-in mouse (D229).
        watching()
        inControl()
        tuned(""""mouse":"relative"""")
        m.mouse.moveBy(0.0004f, 0f, false)
        m.mouse.moveBy(0.0004f, 0f, false)
        m.mouse.moveBy(0.1f, -0.1f, true)
        m.mouse.click(0.5f, 0.5f, RIGHT)
        m.mouse.wheel(0.5f, 0.5f, -1)
        assertEquals(listOf("moved 0 0 0 0", "moved 1 0 0 0", "moved 128 -72 1 0", "moved 0 0 2 0", "moved 0 0 0 0", "moved 0 0 0 -1"), e.calls.filter { it.startsWith("moved") })
        assertTrue(pointers().isEmpty())
    }

    @Test
    fun withoutControlTheFingersDoNothing() {
        watching()
        m.mouse.click(0.5f, 0.5f, RIGHT)
        m.mouse.drag(0.5f, 0.5f, true)
        m.mouse.moveBy(0.5f, 0.5f, true)
        m.mouse.wheel(0.5f, 0.5f, 1)
        m.playMacro("Open menu")
        assertEquals("Take control first.", m.note)
        assertTrue(e.calls.none { it.startsWith("pointer") || it.startsWith("moved") || it.startsWith("macro") })
    }

    @Test
    fun whatTheSourceFeelsAtOnceIsAskedFirst() {
        watching()
        inControl()
        m.sendSpecial(1)
        m.sendSpecial(0)
        assertEquals("Alt+Tab goes at once, Ctrl+Alt+Del waits", listOf("special 1"), e.calls.filter { it.startsWith("special") })
        assertEquals("Send Ctrl+Alt+Del?", (m.sheet as Sheet.Ask).title)
        m.confirmed()
        m.confirmed()
        assertEquals("one press sends it once", 1, e.calls.count { it == "special 0" })
        m.askPowerButton()
        m.closeSheet()
        assertTrue(e.calls.none { it.startsWith("power") })
        m.askPowerButton()
        m.confirmed()
        m.wake()
        assertEquals(listOf("power press", "power wake"), e.calls.filter { it.startsWith("power") })
        m.askMouseType(false)
        assertNull("it is absolute already", m.sheet)
        m.askMouseType(true)
        m.confirmed()
        assertEquals("tune relative/", e.calls.last { it.startsWith("tune") })
    }

    @Test
    fun theQualityAndTheMacrosComeFromTheBox() {
        watching()
        assertNull("an older box says nothing", m.stream.quality)
        tuned(""""controller":"ann","macros":["Open menu"],"mayMouse":true,"quality":{"may":true,"auto":false,"level":1,"levels":["best","small"]}""")
        assertEquals(Quality(may = true, auto = false, level = 1, levels = listOf("best", "small")), m.stream.quality)
        assertEquals("Take over from ann", takeLabel(m.stream))
        assertEquals(listOf("Open menu"), m.stream.macros)
        m.chooseQuality(0)
        m.chooseQuality(null)
        assertEquals(listOf("tune /0", "tune /auto"), e.calls.filter { it.startsWith("tune") })
    }

    @Test
    fun reconnectOpensTheBoxAgainAndKeepsTheRecording() {
        watching()
        tuned(""""recording":4""")
        e.calls.clear()
        m.reconnect()
        assertEquals(listOf("open 192.0.2.5:443", "stopRecording"), e.calls.filter { it.startsWith("open") || it == "stopRecording" })
        assertTrue(m.screen is Screen.Viewer)
    }

    @Test
    fun eachBoxKeepsItsPictureSize() {
        e.boxes = """[{"name":"a","address":"192.0.2.5:443","signedIn":true},{"name":"b","address":"192.0.2.6:443","signedIn":true}]"""
        m.poll()
        m.open(m.boxes[0])
        m.chooseFit(Fit.entries.last())
        m.back()
        m.open(m.boxes[1])
        assertEquals(Fit.Stretch, m.fit)
        m.back()
        m.open(m.boxes[0])
        assertEquals(Fit.entries.last(), m.fit)
    }

    @Test
    fun theCardGivesWayOnlyToTheKeysInALowWindow() {
        // Held wide with the phone's keyboard open, only the keys have room.
        for (full in listOf(false, true)) {
            assertFalse(restartCardFits(roomDp = 160f, keyboard = true, fullScreen = full))
            assertTrue(restartCardFits(roomDp = 160f, keyboard = false, fullScreen = full))
            assertTrue(restartCardFits(roomDp = 640f, keyboard = true, fullScreen = full))
        }
        assertTrue(restartCardFits(roomDp = 360f, keyboard = true, fullScreen = false))
        assertFalse("the dock floats there too", restartCardFits(roomDp = 360f, keyboard = true, fullScreen = true))
    }

    @Test
    fun postponeGoesUnderALargeText() {
        assertFalse(restartCardStacked(360f, 1f, low = false))
        assertTrue(restartCardStacked(320f, 1.3f, low = false))
        assertFalse("a low window has no height for it", restartCardStacked(320f, 1.3f, low = true))
    }
}

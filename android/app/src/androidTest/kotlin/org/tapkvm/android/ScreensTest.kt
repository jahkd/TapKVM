package org.tapkvm.android

import androidx.compose.foundation.layout.size
import androidx.compose.ui.Modifier
import androidx.compose.ui.unit.dp
import androidx.compose.ui.viewinterop.AndroidView
import androidx.compose.ui.test.swipe
import androidx.compose.ui.test.longClick
import androidx.compose.ui.test.doubleClick
import androidx.compose.ui.test.performTouchInput
import androidx.compose.ui.test.performMouseInput
import androidx.compose.ui.test.TrackpadButton
import androidx.compose.ui.test.performTrackpadInput
import androidx.compose.ui.test.ExperimentalTestApi
import androidx.compose.ui.test.MouseButton
import androidx.compose.ui.geometry.Offset
import android.content.ClipData
import android.content.ClipboardManager
import android.os.Build
import android.os.SystemClock
import android.view.InputDevice
import android.view.KeyEvent
import android.view.MotionEvent
import android.view.SurfaceView
import android.view.View
import android.view.ViewGroup
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.ui.platform.LocalUriHandler
import androidx.compose.ui.platform.LocalView
import androidx.compose.ui.platform.UriHandler
import androidx.compose.ui.test.performSemanticsAction
import androidx.compose.ui.semantics.SemanticsProperties
import androidx.compose.ui.semantics.SemanticsActions
import androidx.compose.ui.test.SemanticsMatcher
import androidx.compose.ui.test.assert
import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.assertIsFocused
import androidx.compose.ui.test.assertIsNotEnabled
import androidx.compose.ui.test.assertIsOff
import androidx.compose.ui.test.assertIsOn
import androidx.compose.ui.test.assertTextContains
import androidx.compose.ui.test.junit4.v2.createComposeRule
import androidx.compose.ui.test.onAllNodesWithTag
import androidx.compose.ui.test.onNodeWithTag
import androidx.compose.ui.test.onNodeWithContentDescription
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performScrollTo
import androidx.compose.ui.test.performTextInput
import androidx.compose.ui.test.performTextInputSelection
import androidx.compose.ui.text.TextRange
import androidx.test.ext.junit.runners.AndroidJUnit4
import androidx.test.platform.app.InstrumentationRegistry
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith

private const val SIGNED_IN = """[{"name":"rack","address":"192.0.2.5:443","signedIn":true,"tunnel":false,"status":"online"}]"""

/** The real screens on a phone or emulator, with the fake engine. */
@RunWith(AndroidJUnit4::class)
class ScreensTest {
    @get:Rule
    val rule = createComposeRule()

    private val e = FakeEngine()
    private val m = AppModel(e, AtOnce, MapPrefs())

    private fun show(content: @androidx.compose.runtime.Composable () -> Unit) = rule.setContent {
        TapKvmTheme(m.theme) {
            content()
            SheetHost(m) {}
        }
    }

    @Test
    fun withoutNearbyDevicesTheListSaysSoAndAsks() {
        var asked = 0
        m.askLocalNetwork = { asked++ }
        show { BoxesScreen(m) {} }
        rule.onNodeWithTag("local-network-off").assertDoesNotExist()
        rule.runOnIdle { m.localNetwork(LocalNetwork.Off) }
        rule.onNodeWithTag("local-network-off").assertIsDisplayed()
        rule.onNodeWithText("Allow").performClick()
        rule.runOnIdle { assertEquals(1, asked) }
        rule.runOnIdle { m.localNetwork(LocalNetwork.Allowed) }
        rule.onNodeWithTag("local-network-off").assertDoesNotExist()
    }

    @Test
    fun theEyeShowsAndHidesThePassword() {
        show { BoxesScreen(m) {} }
        rule.runOnIdle { m.signInLater("192.0.2.5", "rack") }
        val hidden = SemanticsMatcher.expectValue(SemanticsProperties.StateDescription, "Text hidden")
        val shown = SemanticsMatcher.expectValue(SemanticsProperties.StateDescription, "Text shown")
        rule.onNodeWithTag("with-password").performClick()
        rule.onNodeWithTag("password").performTextInput("secret12")
        rule.onNodeWithTag("password").assert(hidden)
        // The keyboard opens and the sheet moves up with it. A tap by position can
        // land before the move ends, so the eye is pressed by its click action (as
        // TalkBack does), which needs no position.
        rule.onNodeWithTag("password-eye").performSemanticsAction(SemanticsActions.OnClick)
        rule.onNodeWithTag("password").assert(shown)
        rule.onNodeWithTag("password-eye").performSemanticsAction(SemanticsActions.OnClick)
        rule.onNodeWithTag("password").assert(hidden)
    }

    @Test
    fun textFromTheClipboardPastesIntoAField() {
        show { BoxesScreen(m) {} }
        val ctx = InstrumentationRegistry.getInstrumentation().targetContext
        rule.runOnIdle {
            ctx.getSystemService(ClipboardManager::class.java).setPrimaryClip(ClipData.newPlainText("t", "192.0.2.77"))
            m.open(Sheet.Add)
        }
        rule.onNodeWithTag("address").assertIsFocused()
        rule.onNodeWithTag("address").performTextInputSelection(TextRange(0))
        rule.onNodeWithTag("address").performSemanticsPaste()
        rule.onNodeWithTag("address").assertTextContains("192.0.2.77")
    }

    @Test
    fun signingInSendsTheFieldsAndClosesTheSheet() {
        show { BoxesScreen(m) {} }
        rule.runOnIdle { m.signInLater("192.0.2.5", "rack") }
        rule.onNodeWithTag("with-password").performClick()
        rule.onNodeWithTag("user").performTextInput("admin")
        rule.onNodeWithTag("password").performTextInput("pw")
        rule.onNodeWithText("Sign in").performClick()
        rule.waitForIdle()
        assertTrue(e.calls.contains("signIn 192.0.2.5 admin"))
        assertEquals(null, m.sheet)
    }

    @Test
    fun theSixthDigitOfAPairingCodeSignsIn() {
        show { BoxesScreen(m) {} }
        rule.runOnIdle { m.signInLater("192.0.2.5", "rack") }
        rule.onNodeWithTag("pairing-code").assertIsFocused()
        rule.onNodeWithTag("pairing-code").performTextInput("12 34-5")
        rule.runOnIdle { assertFalse(e.calls.any { it.startsWith("pairCode") }) }
        rule.onNodeWithTag("pairing-code").performTextInput("6")
        rule.runOnIdle {
            assertEquals(1, e.calls.count { it.startsWith("pairCode") })
            assertEquals(null, m.sheet)
        }
    }

    @Test
    fun theDefaultBoxIsChosenInItsMenuAndInSettings() {
        e.boxes = SIGNED_IN
        m.poll()
        show { if (m.screen == Screen.Settings) SettingsScreen(m, "1.7.0") else BoxesScreen(m) {} }
        rule.onNodeWithTag("menu-rack").performClick()
        rule.onNodeWithText("Open at start").performClick()
        rule.runOnIdle { assertEquals("rack", m.defaultBox?.name) }
        rule.onNodeWithText("Opens at start", substring = true).assertIsDisplayed()
        rule.runOnIdle { m.settings() }
        rule.onNodeWithText("Default box").performClick()
        rule.onNodeWithText("None").performClick()
        rule.runOnIdle { assertEquals(null, m.defaultBox) }
        rule.onNodeWithTag("start-after-boot").performScrollTo().assertIsOff()
        rule.onNodeWithTag("kiosk").performScrollTo().assertIsOff()
    }

    @Test
    fun aCapturedMouseGivesItsMovementsButtonsAndWheel() {
        val said = mutableListOf<String>()
        val out = object : RealMouseOut {
            override fun at(x: Float, y: Float, buttons: Int) { said += "at" }
            override fun by(dx: Float, dy: Float, buttons: Int) { said += "by ${dx * 1000} ${dy * 500} $buttons" }
            override fun turn(x: Float, y: Float, buttons: Int, steps: Int) { said += "turn $buttons $steps" }
        }
        lateinit var v: View
        rule.setContent { AndroidView({ c -> View(c).also { v = it } }, Modifier.size(100.dp)) }
        fun event(action: Int, dx: Float, dy: Float, buttons: Int, wheel: Float, source: Int): MotionEvent {
            val at = MotionEvent.PointerCoords().apply { x = dx; y = dy; setAxisValue(MotionEvent.AXIS_VSCROLL, wheel) }
            val p = MotionEvent.PointerProperties().apply { id = 0; toolType = MotionEvent.TOOL_TYPE_MOUSE }
            return MotionEvent.obtain(0, 0, action, 1, arrayOf(p), arrayOf(at), 0, buttons, 1f, 1f, 0, 0, source, 0)
        }
        rule.waitUntil(5000) { v.hasWindowFocus() }
        rule.runOnIdle { CapturedMouse({ v }, out) { 1000 to 500 }.take() }
        rule.waitUntil("Android gives the mouse to the app", 5000) { v.hasPointerCapture() }
        rule.runOnIdle {
            // From the window down, as Android sends them.
            val mouse = InputDevice.SOURCE_MOUSE_RELATIVE
            v.rootView.dispatchCapturedPointerEvent(event(MotionEvent.ACTION_MOVE, 20f, -10f, 0, 0f, mouse).apply { addBatch(1, arrayOf(MotionEvent.PointerCoords().apply { x = 5f; y = 0f }), 0) })
            v.rootView.dispatchCapturedPointerEvent(event(MotionEvent.ACTION_MOVE, 0f, 0f, MotionEvent.BUTTON_SECONDARY, 0f, mouse))
            v.rootView.dispatchCapturedPointerEvent(event(MotionEvent.ACTION_SCROLL, 0f, 0f, 0, -1f, mouse))
            assertEquals(listOf("by 25.0 -10.0 0", "by 0.0 0.0 2", "turn 0 -1"), said)
            v.rootView.dispatchCapturedPointerEvent(event(MotionEvent.ACTION_MOVE, 300f, 200f, 0, 0f, InputDevice.SOURCE_TOUCHPAD))
            assertEquals("the place of a finger is no movement, and no button stays down", "by 0.0 0.0 0", said.last())
            assertEquals(4, said.size)
        }
        rule.waitUntil("a touchpad gives the mouse back", 5000) { !v.hasPointerCapture() }
    }

    @Test
    fun theTextGoesToTheSourceWithSend() {
        e.boxes = SIGNED_IN
        e.stream = e.stream.replace("\"control\":false", "\"control\":true")
        m.poll()
        m.open(m.boxes.single())
        m.poll()
        show { ViewerScreen(m, m.screen as Screen.Viewer, {}) {} }
        rule.onNodeWithContentDescription("Show keys").performClick()
        rule.onNodeWithTag("send").assertIsNotEnabled()
        rule.onNodeWithTag("typing").performTextInput("admin 12")
        rule.runOnIdle { assertFalse(e.calls.any { it.startsWith("typed") }) }
        rule.onNodeWithTag("send").performClick()
        rule.runOnIdle { assertEquals(listOf("typed admin 12 []"), e.calls.filter { it.startsWith("typed") }) }
        rule.onNodeWithTag("send").assertIsNotEnabled()
        rule.onNodeWithTag("key-Enter").performClick()
        rule.runOnIdle { assertEquals("key Enter []", e.calls.last { it.startsWith("key") }) }
    }

    @OptIn(ExperimentalTestApi::class)
    @Test
    fun aRealMouseIsTheMouseOfTheSource() {
        e.boxes = SIGNED_IN
        e.stream = e.stream.replace("\"control\":false", "\"control\":true")
        m.poll()
        m.open(m.boxes.single())
        m.poll()
        show { ViewerScreen(m, m.screen as Screen.Viewer, {}) {} }
        val picture = rule.onNodeWithTag("picture")
        fun said() = e.calls.filter { it.startsWith("pointer") }.map { it.split(' ', limit = 4)[3] }.also { e.calls.clear() }
        rule.runOnIdle { e.calls.clear() }
        picture.performMouseInput { moveTo(center) }
        rule.runOnIdle { said().let { assertTrue("it moves without a button: $it", it.isNotEmpty() && it.all { b -> b == "0" }) } }
        picture.performMouseInput { press(MouseButton.Secondary) }
        picture.performMouseInput { moveBy(Offset(40f, 0f)) }
        picture.performMouseInput { release(MouseButton.Secondary) }
        rule.runOnIdle { assertEquals("the right button, dragged", listOf("2", "2", "0"), said()) }
        picture.performMouseInput { press(MouseButton.Primary) }
        picture.performMouseInput { release(MouseButton.Primary) }
        rule.runOnIdle { assertEquals("one click", listOf("1", "0"), said()) }
        picture.performMouseInput { scroll(1f) }
        rule.runOnIdle { said().let { assertEquals("down, one time: $it", listOf("0 wheel -1"), it.filter { s -> "wheel" in s }) } }
    }

    @OptIn(ExperimentalTestApi::class)
    @Test
    fun twoFingersOnATouchpadAreTheWheelAndTheRightButton() {
        e.boxes = SIGNED_IN
        e.stream = e.stream.replace("\"control\":false", "\"control\":true")
        m.poll()
        m.open(m.boxes.single())
        m.poll()
        lateinit var root: View
        show {
            root = LocalView.current
            ViewerScreen(m, m.screen as Screen.Viewer, {}) {}
        }
        val picture = rule.onNodeWithTag("picture")
        fun said() = e.calls.filter { it.startsWith("pointer") }.map { it.split(' ', limit = 4)[3] }.also { e.calls.clear() }
        // Two fingers on a touchpad (D239): the wheel, never a drag. A tap with two is the right button.
        rule.runOnIdle { e.calls.clear() }
        // The fingers move down, and the content goes with them: the wheel turns up.
        val step = 24 * root.resources.displayMetrics.density
        if (Build.VERSION.SDK_INT >= 34) {
            picture.performTrackpadInput {
                moveTo(center)
                panStart()
                repeat(4) { panMoveBy(Offset(0f, step)) }
                panEnd()
            }
        } else {
            // What Android 13 makes of them: the mouse, as a finger, without a button.
            val c = picture.fetchSemanticsNode().boundsInRoot.center
            val began = SystemClock.uptimeMillis()
            fun raw(action: Int, y: Float) {
                val prop = MotionEvent.PointerProperties().apply { id = 0; toolType = MotionEvent.TOOL_TYPE_FINGER }
                val at = MotionEvent.PointerCoords().apply { x = c.x; this.y = y; pressure = 1f }
                val now = SystemClock.uptimeMillis()
                rule.runOnUiThread { root.dispatchTouchEvent(MotionEvent.obtain(began, now, action, 1, arrayOf(prop), arrayOf(at), 0, 0, 1f, 1f, 0, 0, InputDevice.SOURCE_MOUSE, 0)) }
            }
            raw(MotionEvent.ACTION_DOWN, c.y)
            repeat(4) { raw(MotionEvent.ACTION_MOVE, c.y + (it + 1) * step + 0.5f) }
            raw(MotionEvent.ACTION_UP, c.y + 4 * step + 0.5f)
        }
        rule.runOnIdle {
            said().let {
                assertEquals("$it", 4, it.count { s -> s.endsWith("wheel 1") })
                assertTrue("no button: $it", it.all { s -> s.startsWith("0") })
            }
        }
        picture.performTrackpadInput { moveTo(center + Offset(5f, 5f)) }
        rule.runOnIdle { said() }
        picture.performTrackpadInput { press(TrackpadButton.Secondary) }
        picture.performTrackpadInput { release(TrackpadButton.Secondary) }
        rule.runOnIdle { assertEquals(listOf("2", "0"), said()) }
    }

    @Test
    fun aTouchpadWhoseButtonComesAfterThePressDragsAbsolute() = aTouchpadDrags("absolute", press = 0, move = MotionEvent.BUTTON_PRIMARY)

    @Test
    fun aTouchpadWhoseButtonComesAfterThePressDragsRelative() = aTouchpadDrags("relative", press = 0, move = MotionEvent.BUTTON_PRIMARY)

    @Test
    fun aTouchpadWhoseMovementLosesTheButtonDragsAbsolute() = aTouchpadDrags("absolute", press = MotionEvent.BUTTON_PRIMARY, move = 0)

    @Test
    fun aTouchpadWhoseMovementLosesTheButtonDragsRelative() = aTouchpadDrags("relative", press = MotionEvent.BUTTON_PRIMARY, move = 0)

    /** Only one of the press and the movement says which button is down ([press], [move]): a drag, and no wheel. */
    private fun aTouchpadDrags(type: String, press: Int, move: Int) {
        e.boxes = SIGNED_IN
        e.stream = e.stream.replace("\"control\":false", "\"control\":true,\"mouse\":\"$type\"")
        m.poll()
        m.open(m.boxes.single())
        m.poll()
        lateinit var root: View
        show {
            root = LocalView.current
            ViewerScreen(m, m.screen as Screen.Viewer, {}) {}
        }
        val c = rule.onNodeWithTag("picture").fetchSemanticsNode().boundsInRoot.center
        val began = SystemClock.uptimeMillis()
        fun raw(action: Int, x: Float, buttons: Int) {
            val prop = MotionEvent.PointerProperties().apply { id = 0; toolType = MotionEvent.TOOL_TYPE_FINGER }
            val at = MotionEvent.PointerCoords().apply { this.x = x; y = c.y; pressure = 1f }
            rule.runOnUiThread { root.dispatchTouchEvent(MotionEvent.obtain(began, SystemClock.uptimeMillis(), action, 1, arrayOf(prop), arrayOf(at), 0, buttons, 1f, 1f, 0, 0, InputDevice.SOURCE_MOUSE, 0)) }
        }
        rule.runOnIdle { e.calls.clear() }
        raw(MotionEvent.ACTION_DOWN, c.x, press)
        repeat(4) { raw(MotionEvent.ACTION_MOVE, c.x + (it + 1) * 30f, move) }
        raw(MotionEvent.ACTION_UP, c.x + 120f, 0)
        rule.runOnIdle {
            val said = e.calls.filter { it.startsWith("pointer") || it.startsWith("moved") }
            val buttons = said.map { it.split(' ')[3] }
            assertTrue("the button is down while it moves, then up: $said", buttons.size >= 5 && buttons.dropLast(1).all { it == "1" } && buttons.last() == "0")
            assertTrue("no wheel: $said", said.none { "wheel" in it || it.startsWith("moved") && !it.endsWith(" 0") })
        }
    }

    @Test
    fun theRelativeTypeClicksAndDragsWithTheFingers() {
        // On the screen, as a hand does it, with the source of a DVR (D238, D239).
        e.boxes = SIGNED_IN
        e.stream = e.stream.replace("\"control\":false", "\"control\":true,\"mouse\":\"relative\"")
        m.poll()
        m.open(m.boxes.single())
        m.poll()
        show { ViewerScreen(m, m.screen as Screen.Viewer, {}) {} }
        val picture = rule.onNodeWithTag("picture")
        fun buttons() = e.calls.filter { it.startsWith("moved") }.map { it.split(' ')[3] }.also { e.calls.clear() }
        rule.runOnIdle { e.calls.clear() }
        picture.performTouchInput { down(center); up() }
        rule.runOnIdle { assertEquals("a tap", listOf("1", "0"), buttons()) }
        rule.mainClock.advanceTimeBy(1000)
        picture.performTouchInput {
            advanceEventTime(1000)
            down(0, center); down(1, center + Offset(60f, 0f)); up(0); up(1)
        }
        rule.runOnIdle { assertEquals("a tap with two fingers", listOf("2", "0"), buttons()) }
        picture.performTouchInput {
            advanceEventTime(1000)
            down(center); up()
            advanceEventTime(80)
            down(center)
            repeat(5) { moveBy(Offset(30f, 0f)) }
            up()
        }
        rule.runOnIdle {
            buttons().let { assertTrue("a tap, then a drag: $it", it.take(2) == listOf("1", "0") && it.last() == "0" && it.drop(2).dropLast(1).let { d -> d.isNotEmpty() && d.all { b -> b == "1" } }) }
        }
    }

    @Test
    fun theMenuOfASignedInBoxSignsInAgain() {
        e.boxes = SIGNED_IN
        m.poll()
        show { BoxesScreen(m) {} }
        rule.onNodeWithTag("menu-rack").performClick()
        rule.onNodeWithText("Sign in again").performClick()
        rule.runOnIdle { assertEquals(Sheet.SignIn("192.0.2.5:443", "rack"), m.sheet) }
    }

    @Test
    fun theViewerKeepsTheScreenOnAndSaysWhyThePictureIsNotLive() {
        e.boxes = SIGNED_IN
        m.poll()
        m.open(m.boxes.single())
        m.poll()
        lateinit var root: View
        show {
            root = LocalView.current
            ViewerScreen(m, m.screen as Screen.Viewer, {}) {}
        }
        rule.runOnIdle { m.toggleFullScreen() }
        rule.onNodeWithText("Connected").assertDoesNotExist()
        rule.runOnIdle { assertTrue(surfaceView(root)!!.keepScreenOn) }
        val lost = "Connection lost (x): trying again in 1 s"
        e.stream = e.stream.replace("Connected", lost)
        rule.runOnIdle { m.poll() }
        rule.onNodeWithText(lost).assertIsDisplayed()
        e.stream = """{"state":"x","width":1280,"height":720,"ended":"x"}"""
        rule.runOnIdle { m.poll() }
        rule.runOnIdle { assertFalse(surfaceView(root)!!.keepScreenOn) }
    }

    @Test
    fun theDecodingOfAnOpenPictureChangesInTheMenuAndASurfaceIsMadeAgain() {
        e.boxes = SIGNED_IN
        m.poll()
        m.open(m.boxes.single())
        m.poll()
        lateinit var root: View
        show {
            root = LocalView.current
            ViewerScreen(m, m.screen as Screen.Viewer, {}) {}
        }
        rule.runOnIdle { m.open(Sheet.More) }
        rule.onNodeWithText("Video decoding").performScrollTo().performClick()
        rule.onNodeWithText("Software").performScrollTo().performClick()
        rule.runOnIdle {
            assertTrue("videoDecoding Software" in e.calls)
            assertEquals(Decoding.Software, m.decoding)
        }
        lateinit var first: SurfaceView
        rule.runOnIdle { first = surfaceView(root)!! }
        // The engine asks for a new surface: this one belongs to the other decoder.
        e.stream = e.stream.dropLast(1) + ""","surface":1}"""
        rule.runOnIdle { m.poll() }
        rule.runOnIdle { assertTrue(surfaceView(root)!! !== first) }
    }

    @Test
    fun theOpenBoxHasItsVolumeAndMute() {
        e.boxes = SIGNED_IN
        m.poll()
        m.open(m.boxes.single())
        m.poll()
        show { ViewerScreen(m, m.screen as Screen.Viewer, {}) {} }
        rule.runOnIdle { m.open(Sheet.More) }
        rule.onNodeWithText("Volume 100 %").performScrollTo().performClick()
        rule.onNodeWithTag("volume").performSemanticsAction(SemanticsActions.SetProgress) { set -> assertTrue(set(40f)) }
        rule.onNodeWithText("40 %").assertIsDisplayed()
        rule.runOnIdle { assertEquals("sound 40", e.calls.last { it.startsWith("sound") }) }
        rule.onNodeWithText("Mute").performScrollTo().assertIsOff().performClick().assertIsOn()
        rule.runOnIdle { assertEquals("sound off", e.calls.last { it.startsWith("sound") }) }
        e.stream = e.stream.dropLast(1) + ""","sound":false}"""
        rule.runOnIdle { m.poll() }
        rule.onNodeWithText("This box sends no sound.").assertIsDisplayed()
        rule.onNodeWithTag("volume").assertIsNotEnabled()
        rule.onNodeWithTag("mute").assertDoesNotExist()
    }

    @Test
    fun theOpenBoxHasItsSwitchForDiagnostics() {
        e.boxes = SIGNED_IN
        m.poll()
        m.open(m.boxes.single())
        m.poll()
        show { ViewerScreen(m, m.screen as Screen.Viewer, {}) {} }
        rule.runOnIdle { m.open(Sheet.More) }
        rule.onNodeWithText("Share diagnostics").performScrollTo().performClick()
        rule.onNodeWithText("the last 10 connections", substring = true).performScrollTo().assertIsDisplayed()
        rule.onNodeWithText("Share with this box").performScrollTo().assertIsOff().performClick().assertIsOn()
        rule.runOnIdle { assertEquals("shareDetails true", e.calls.last { it.startsWith("shareDetails") }) }
    }

    @Test
    fun aRecordingStartsAndStopsInTheMenuAndItsTimeShows() {
        e.boxes = SIGNED_IN
        m.poll()
        m.open(m.boxes.single())
        m.poll()
        val shots = mutableListOf<Pair<Int, Int>>()
        m.keepPicture = { w, h, _, done -> shots += w to h; done(null) }
        show { ViewerScreen(m, m.screen as Screen.Viewer, {}) {} }
        rule.onNodeWithTag("recording").assertDoesNotExist()
        rule.runOnIdle { m.open(Sheet.More) }
        rule.onNodeWithText("Save snapshot").performScrollTo().performClick()
        rule.runOnIdle { assertEquals(listOf(1280 to 720), shots) }
        rule.runOnIdle { m.open(Sheet.More) }
        rule.onNodeWithText("Start recording").performScrollTo().performClick()
        rule.runOnIdle { assertTrue(e.calls.any { it.startsWith("record tapkvm-") }) }
        e.stream = e.stream.dropLast(1) + ""","recording":75}"""
        rule.runOnIdle { m.poll() }
        rule.onNodeWithText("Recording 1:15", useUnmergedTree = true).assertIsDisplayed()
        rule.runOnIdle { m.open(Sheet.More) }
        rule.onNodeWithText("Stop recording").performScrollTo().performClick()
        rule.runOnIdle { assertTrue("stopRecording" in e.calls) }
        // The same two buttons are in the bar of full screen, as on the desktop.
        rule.runOnIdle { m.toggleFullScreen() }
        rule.onNodeWithContentDescription("Save snapshot").performScrollTo().performClick()
        rule.runOnIdle { assertEquals(2, shots.size) }
        rule.runOnIdle { m.poll() }
        val stops = e.calls.count { it == "stopRecording" }
        rule.onNodeWithContentDescription("Stop recording").performScrollTo().performClick()
        rule.runOnIdle { assertEquals(stops + 1, e.calls.count { it == "stopRecording" }) }
    }

    /** Real touches on the picture (D229): the box gets the mouse, and no touch leaves a button pressed. */
    @Test
    fun theFingersAreTheMouseOfTheSource() {
        e.boxes = SIGNED_IN
        e.stream = e.stream.replace("\"control\":false", "\"control\":true")
        m.poll()
        m.open(m.boxes.single())
        m.poll()
        show { ViewerScreen(m, m.screen as Screen.Viewer, {}) {} }
        val picture = rule.onNodeWithTag("picture")
        fun buttons() = e.calls.filter { it.startsWith("pointer") }.map { it.split(' ')[3] }.also { e.calls.clear() }
        e.calls.clear()
        picture.performTouchInput { doubleClick() }
        rule.runOnIdle {
            assertEquals("a double click", listOf("1", "0", "1", "0"), buttons())
            assertFalse(m.fullScreen)
        }
        picture.performTouchInput { longClick() }
        rule.runOnIdle { assertEquals("a right click", listOf("2", "0"), buttons()) }
        picture.performTouchInput { swipe(center, center + Offset(200f, 0f)) }
        rule.runOnIdle { buttons().let { assertTrue("$it", it.first() == "1" && it.last() == "0" && it.dropLast(1).all { b -> b == "1" }) } }
        picture.performTouchInput {
            down(0, center)
            down(1, center + Offset(150f, 0f))
            repeat(6) {
                updatePointerBy(0, Offset(0f, 40f))
                updatePointerBy(1, Offset(0f, 40f))
                move()
            }
            up(0)
            up(1)
        }
        rule.runOnIdle {
            val all = e.calls.filter { it.startsWith("pointer") }
            assertTrue("only the wheel, upwards: $all", all.isNotEmpty() && all.all { " 0 wheel " in it && "-" !in it.substringAfter("wheel") })
        }
    }

    @Test
    fun theMenuHasTheFunctionsOfTheDesktopClient() {
        e.boxes = SIGNED_IN
        e.stream = e.stream.replace("\"control\":false", "\"control\":true").dropLast(1) +
            ""","mouse":"relative","mayMouse":true,"macros":["Open menu"],"quality":{"may":true,"auto":true,"level":0,"levels":["1280×720 at 60 fps, 6 Mbit/s","640×360 at 30 fps, 1 Mbit/s"]}}"""
        m.poll()
        m.open(m.boxes.single())
        m.poll()
        show { ViewerScreen(m, m.screen as Screen.Viewer, {}) {} }
        fun choose(row: String) {
            rule.runOnIdle { m.open(Sheet.More) }
            rule.onNodeWithText(row).performScrollTo().performClick()
        }
        choose("Macros")
        rule.onNodeWithText("Open menu").performClick()
        choose("Reset the pointer position")
        choose("Stream quality")
        rule.onNodeWithText("640×360 at 30 fps, 1 Mbit/s").performClick()
        choose("Mouse type")
        rule.onNodeWithText("Capture the mouse").performScrollTo().assertIsOn().performClick().assertIsOff()
        rule.runOnIdle { assertTrue(!m.captureMouse) }
        rule.onNodeWithText("Absolute (lands where you point, best for a computer)").performClick()
        rule.onNodeWithTag("confirm").performClick()
        choose("Power")
        rule.onNodeWithText("Press the power button…").performClick()
        rule.onNodeWithTag("confirm").performClick()
        choose("Connection details")
        rule.onNodeWithText("held by ann").performScrollTo().assertIsDisplayed()
        choose("Reconnect")
        rule.runOnIdle {
            val want = listOf("macro Open menu", "rehome", "tune /1", "tune absolute/", "power press")
            assertEquals(want, e.calls.filter { c -> want.any { it.substringBefore(' ') == c.substringBefore(' ') } })
            assertEquals(2, e.calls.count { it.startsWith("open ") })
        }
    }

    private fun surfaceView(v: View): SurfaceView? =
        v as? SurfaceView ?: (v as? ViewGroup)?.let { g -> (0 until g.childCount).firstNotNullOfOrNull { surfaceView(g.getChildAt(it)) } }

    @Test
    fun theEmptyListOffersBothWaysToAddABox() {
        show { BoxesScreen(m) {} }
        rule.onNodeWithText("No boxes yet").assertIsDisplayed()
        rule.onNodeWithText("Scan code").assertIsDisplayed()
        rule.onNodeWithText("Type address").assertIsDisplayed().performClick()
        rule.onNodeWithTag("address").assertIsDisplayed()
    }

    /** The options of the admin page are with the box, and the settings of the app have none of them. */
    @Test
    fun theMenuOfABoxHasItsAdminPage() {
        e.boxes = SIGNED_IN.replace("\"tunnel\":false", "\"tunnel\":true")
        m.poll()
        show { if (m.screen == Screen.Settings) SettingsScreen(m, "1.1.1") else BoxesScreen(m) {} }
        rule.runOnIdle { m.settings() }
        rule.onNodeWithText("Appearance").assertIsDisplayed()
        rule.onNodeWithTag("page-open-rack").assertDoesNotExist()
        rule.onNodeWithTag("page-remote-rack").assertDoesNotExist()
        rule.runOnIdle { m.back() }
        rule.onNodeWithTag("menu-rack").performClick()
        rule.onNodeWithText("Admin page").performClick()
        rule.onNodeWithTag("page-open-rack").assertIsDisplayed()

        // The box asks for the password. Cancel and Back go one step back, to the options of the box.
        e.pageReplies += List(3) { """{"confirm":"password"}""" }
        rule.onNodeWithTag("page-remote-rack").performClick()
        rule.onNodeWithTag("page-answer").assertIsDisplayed()
        rule.onNodeWithText("Cancel").performClick()
        rule.onNodeWithTag("page-remote-rack").assertIsDisplayed().performClick()
        rule.onNodeWithTag("page-answer").assertIsDisplayed()
        // The first Back can close the phone's keyboard only.
        repeat(2) {
            if (rule.onAllNodesWithTag("page-answer").fetchSemanticsNodes().isNotEmpty()) InstrumentationRegistry.getInstrumentation().sendKeyDownUpSync(KeyEvent.KEYCODE_BACK)
            rule.waitForIdle()
        }
        rule.onNodeWithTag("page-remote-rack").assertIsDisplayed().assertIsOff().performClick()
        e.pageReplies += """{"remote":true}"""
        e.page = e.page.replace("\"remote\":false", "\"remote\":true")
        rule.onNodeWithTag("page-answer").performTextInput("secret")
        rule.onNodeWithTag("page-continue").performSemanticsAction(SemanticsActions.OnClick)
        rule.onNodeWithTag("page-remote-rack").assertIsDisplayed().assertIsOn()
    }

    @Test
    fun diagnosticsIsAPageOfItsOwn() {
        show { Pages() }
        rule.runOnIdle { m.settings() }
        rule.onNodeWithText("Diagnostics").performScrollTo().performClick()
        rule.onNodeWithText("Appearance").assertDoesNotExist()
        rule.onNodeWithText("TapKVM test", substring = true).assertIsDisplayed()
        rule.onNodeWithText("Copy").performScrollTo().performClick()
        rule.runOnIdle {
            val clip = InstrumentationRegistry.getInstrumentation().targetContext.getSystemService(ClipboardManager::class.java).primaryClip
            assertEquals(m.diagnostics(), clip?.getItemAt(0)?.text.toString())
        }
        rule.onNodeWithContentDescription("Back to settings").performClick()
        rule.onNodeWithText("Appearance").assertIsDisplayed()
    }

    @Test
    fun aboutSaysWhatTheAppIsAndOpensTheProject() {
        val opened = mutableListOf<String>()
        val links = object : UriHandler {
            override fun openUri(uri: String) {
                if (opened.size == 2) throw IllegalArgumentException("no browser")
                opened += uri
            }
        }
        show { CompositionLocalProvider(LocalUriHandler provides links) { Pages() } }
        rule.runOnIdle { m.settings() }
        rule.onNodeWithText("About").performScrollTo().performClick()
        rule.onNodeWithText("Appearance").assertDoesNotExist()
        for (t in listOf("Version 1.1.1", "Runs on", "Licence", "Video", "Security")) rule.onNodeWithText(t).performScrollTo().assertIsDisplayed()
        rule.onNodeWithText("Project page").performScrollTo().performClick()
        rule.onNodeWithText("Open-source notices").performScrollTo().performClick()
        assertEquals(listOf("https://github.com/owner/name", "https://github.com/owner/name/blob/HEAD/THIRD_PARTY_NOTICES.md"), opened)
        // A phone with no browser: the app says so, and stays open.
        rule.onNodeWithText("Project page").performScrollTo().performClick()
        rule.runOnIdle { assertEquals("This phone has no app to open links.", m.note) }
        rule.onNodeWithContentDescription("Back to settings").performClick()
        rule.onNodeWithText("Appearance").assertIsDisplayed()
    }

    @androidx.compose.runtime.Composable
    private fun Pages() = when (m.screen) {
        Screen.Settings -> SettingsScreen(m, "1.1.1")
        Screen.About -> AboutScreen(m, "1.1.1", "owner/name")
        Screen.Diagnostics -> DiagnosticsScreen(m)
        else -> BoxesScreen(m) {}
    }

    @Test
    fun theThemeChoiceChangesTheColours() {
        show { SettingsScreen(m, "1.1.1") }
        rule.onNodeWithText("Dark").performClick()
        rule.runOnIdle { assertEquals(Theme.Dark, m.theme) }
        rule.onNodeWithText("Light").performClick()
        rule.runOnIdle { assertEquals(Theme.Light, m.theme) }
    }
}

/** Paste through the field's semantics action, as Android's Paste menu item does. */
private fun androidx.compose.ui.test.SemanticsNodeInteraction.performSemanticsPaste() =
    performSemanticsAction(androidx.compose.ui.semantics.SemanticsActions.PasteText)

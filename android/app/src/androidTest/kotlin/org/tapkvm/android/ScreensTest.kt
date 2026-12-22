package org.tapkvm.android

import android.content.ClipData
import android.content.ClipboardManager
import android.view.SurfaceView
import android.view.View
import android.view.ViewGroup
import androidx.compose.ui.platform.LocalView
import androidx.compose.ui.test.performSemanticsAction
import androidx.compose.ui.semantics.SemanticsProperties
import androidx.compose.ui.semantics.SemanticsActions
import androidx.compose.ui.test.SemanticsMatcher
import androidx.compose.ui.test.assert
import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.assertIsFocused
import androidx.compose.ui.test.assertTextContains
import androidx.compose.ui.test.junit4.v2.createComposeRule
import androidx.compose.ui.test.onNodeWithTag
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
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
        rule.onNodeWithTag("user").performTextInput("admin")
        rule.onNodeWithTag("password").performTextInput("pw")
        rule.onNodeWithText("Sign in").performClick()
        rule.waitForIdle()
        assertTrue(e.calls.contains("signIn 192.0.2.5 admin"))
        assertEquals(null, m.sheet)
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

    private fun surfaceView(v: View): SurfaceView? =
        v as? SurfaceView ?: (v as? ViewGroup)?.let { g -> (0 until g.childCount).firstNotNullOfOrNull { surfaceView(g.getChildAt(it)) } }

    @Test
    fun theEmptyListOffersBothWaysToAddABox() {
        show { BoxesScreen(m) {} }
        rule.onNodeWithText("No boxes yet").assertIsDisplayed()
        rule.onNodeWithText("Scan code").assertIsDisplayed()
        rule.onNodeWithTag("add-box").performClick()
        rule.onNodeWithTag("address").assertIsDisplayed()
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

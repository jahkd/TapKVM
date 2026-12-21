package org.tapkvm.android

import android.content.ClipData
import android.content.ClipboardManager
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
import org.junit.Assert.assertTrue
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith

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

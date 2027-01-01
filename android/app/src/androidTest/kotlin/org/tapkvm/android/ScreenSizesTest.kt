package org.tapkvm.android

import androidx.compose.ui.platform.testTag
import androidx.compose.ui.Modifier
import androidx.compose.foundation.verticalScroll
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Arrangement
import android.graphics.Bitmap
import android.view.inputmethod.InputMethodManager
import androidx.compose.material3.BottomSheetDefaults
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.SnackbarDuration
import androidx.compose.material3.SnackbarHost
import androidx.compose.material3.SnackbarHostState
import androidx.compose.material3.Surface
import androidx.compose.runtime.Composable
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.compose.ui.geometry.Rect
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.asAndroidBitmap
import androidx.compose.ui.graphics.luminance
import androidx.compose.ui.graphics.toPixelMap
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.platform.ViewRootForTest
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.SemanticsActions
import androidx.compose.ui.semantics.SemanticsNode
import androidx.compose.ui.semantics.SemanticsProperties
import androidx.compose.ui.semantics.getOrNull
import androidx.compose.ui.test.DeviceConfigurationOverride
import androidx.compose.ui.test.FontScale
import androidx.compose.ui.test.ForcedSize
import androidx.compose.ui.test.SemanticsMatcher
import androidx.compose.ui.test.WindowInsets
import androidx.compose.ui.test.captureToImage
import androidx.compose.ui.test.isRoot
import androidx.compose.ui.test.junit4.v2.createComposeRule
import androidx.compose.ui.test.onAllNodesWithContentDescription
import androidx.compose.ui.test.onAllNodesWithTag
import androidx.compose.ui.test.onAllNodesWithText
import androidx.compose.ui.test.onLast
import androidx.compose.ui.test.onNodeWithContentDescription
import androidx.compose.ui.test.onNodeWithTag
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performScrollTo
import androidx.compose.ui.test.then
import androidx.compose.ui.text.TextLayoutResult
import androidx.compose.ui.unit.DpSize
import androidx.compose.ui.unit.dp
import androidx.core.graphics.Insets
import androidx.core.view.WindowInsetsCompat
import androidx.test.ext.junit.runners.AndroidJUnit4
import androidx.test.platform.app.InstrumentationRegistry
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.launch
import org.junit.Assert.assertTrue
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import java.io.File
import kotlin.math.abs

/** One screen of a real device, in dp, with the text size the person chose. */
data class Device(val name: String, val w: Int, val h: Int, val font: Float = 1f)

val DEVICES = listOf(
    Device("small phone, large text", 320, 640, 1.3f),
    Device("Galaxy S24, S26", 360, 780),
    Device("Galaxy A06, A07, Hot 60, S24 FE", 384, 832),
    Device("Galaxy A06, A07, Hot 60, larger text", 384, 832, 1.15f),
    Device("Galaxy A06, A07, Hot 60, large text", 384, 832, 1.3f),
    Device("Note 60", 412, 892),
    Device("small phone held wide, large text", 640, 320, 1.3f),
    Device("phone held wide", 780, 360),
    Device("8-inch tablet", 600, 960),
    Device("11-inch tablet", 800, 1280),
    Device("11-inch tablet held wide", 1280, 800),
    Device("Chromebook, full window", 1366, 688),
    Device("small window on a computer", 480, 420),
)

/** The tightest places for a message and a top bar: the smallest phones, with the largest text of Android too. */
val TIGHT = listOf(
    Device("small phone", 320, 640),
    Device("small phone, larger text", 320, 640, 1.3f),
    Device("small phone, largest text", 320, 640, 2f),
    Device("low phone held wide", 640, 300),
    Device("low phone held wide, larger text", 640, 300, 1.3f),
    Device("phone held wide, largest text", 780, 360, 2f),
    Device("11-inch tablet held wide", 1280, 800),
)

/** What the engine says while it connects again, and the same with one long word. */
val LONG_MESSAGES = listOf(
    "Connection lost (error sending request: tcp connect error: Connection refused (os error 111)): trying again in 8 s",
    "Connection lost (${"x0123456789".repeat(14)}): trying again in 8 s",
)

/** Each screen on phones and tablets: nothing to tap leaves the screen or covers another one (1.3.0). */
@RunWith(AndroidJUnit4::class)
class ScreenSizesTest {
    @get:Rule
    val rule = createComposeRule()

    private val e = FakeEngine().apply {
        boxes = """[{"name":"rack","address":"192.0.2.5:443","signedIn":true,"tunnel":true,"status":"online"},""" +
            """{"name":"a box with a long name in the server room","address":"192.0.2.6:443","signedIn":false,"tunnel":true,"status":"offline"}]"""
        nearby = """[{"name":"another box with a long name","address":"192.0.2.77:443"}]"""
    }
    private val m = AppModel(e, AtOnce, MapPrefs())

    /** The forced bars put the content in a view of its own, thus in the last root. */
    private fun screen() = rule.onAllNodes(isRoot()).onLast()

    private fun everywhere(what: String, devices: List<Device> = DEVICES, also: (Device) -> List<String> = { emptyList() }, content: @Composable () -> Unit) {
        var d by mutableStateOf(devices.first())
        rule.setContent {
            DeviceConfigurationOverride(
                DeviceConfigurationOverride.ForcedSize(DpSize(d.w.dp, d.h.dp)) then DeviceConfigurationOverride.FontScale(d.font),
            ) {
                // The view of the forced bars starts with the density of the real phone: give it the forced one.
                val density = LocalDensity.current
                DeviceConfigurationOverride(DeviceConfigurationOverride.WindowInsets(edges(d, density.density))) {
                    CompositionLocalProvider(LocalDensity provides density) { TapKvmTheme(m.theme) { content() } }
                }
            }
        }
        val bad = mutableListOf<String>()
        for (next in devices) {
            rule.runOnIdle { d = next }
            rule.waitForIdle()
            picture("$what-${next.w}x${next.h}-${next.font}")
            bad += faults(what, next) + also(next)
        }
        // D268: the colours do not depend on the size, so one narrow and one wide screen show them.
        val before = m.theme
        for (theme in listOf(Theme.Dark, Theme.Light)) for (next in listOf(devices.first(), devices.last())) {
            rule.runOnIdle { d = next; m.chooseTheme(theme) }
            rule.waitForIdle()
            bad += also(next) + pale("$what in $theme on ${next.name}").also { if (it.isNotEmpty()) picture("pale-$what-$theme-${next.w}x${next.h}") }
        }
        rule.runOnIdle { m.chooseTheme(before) }
        assertTrue(bad.joinToString("\n"), bad.isEmpty())
    }

    /** Each text and icon that does not stand out from what is behind it: less than 3 as WCAG counts it. */
    private fun pale(what: String): List<String> {
        // The keyboard of Android is in front of the lower part of the screen: it is not the app.
        val view = (screen().fetchSemanticsNode().root as ViewRootForTest).view
        rule.runOnIdle { view.context.getSystemService(InputMethodManager::class.java).hideSoftInputFromWindow(view.windowToken, 0) }
        rule.waitUntil(5_000) { view.rootWindowInsets?.isVisible(android.view.WindowInsets.Type.ime()) != true }
        rule.waitForIdle()
        val root = screen().fetchSemanticsNode()
        val shot = screen().captureToImage().toPixelMap()
        val density = rule.density.density
        fun parents(n: SemanticsNode) = generateSequence(n) { it.parent }
        fun light(c: Color) = c.copy(alpha = 1f).luminance() + 0.05f
        val inks = SemanticsMatcher.keyIsDefined(SemanticsProperties.Text) or SemanticsMatcher.keyIsDefined(SemanticsProperties.ContentDescription)
        return rule.onAllNodes(inks, useUnmergedTree = true).fetchSemanticsNodes().mapNotNull { n ->
            val b = n.boundsInRoot
            val name = (n.config.getOrNull(SemanticsProperties.Text)?.joinToString() ?: n.config.getOrNull(SemanticsProperties.ContentDescription)?.joinToString()).orEmpty()
            // What is off may be pale. The picture of the box is no text and no icon.
            if (name.isBlank() || parents(n).any { it.config.contains(SemanticsProperties.Disabled) } || parents(n).last().id != root.id) return@mapNotNull null
            if (b.width < 6 * density || b.height < 6 * density || (b.height > 160 * density && !n.config.contains(SemanticsProperties.Text))) return@mapNotNull null
            val seen = HashMap<Color, Int>()
            for (y in b.top.toInt().coerceAtLeast(0) until b.bottom.toInt().coerceAtMost(shot.height)) {
                for (x in b.left.toInt().coerceAtLeast(0) until b.right.toInt().coerceAtMost(shot.width)) seen.merge(shot[x, y], 1, Int::plus)
            }
            val back = light(seen.maxByOrNull { it.value }?.key ?: return@mapNotNull null)
            val best = seen.keys.maxOf { maxOf(light(it), back) / minOf(light(it), back) }
            if (best < 3f) "$what: '$name' has a contrast of $best" else null
        }
    }

    /** The bars and the camera of `d`, not those of the phone that runs the test: held wide, the camera is at the side. */
    private fun edges(d: Device, density: Float): WindowInsetsCompat {
        fun px(dp: Int) = (dp * density).toInt()
        val phone = minOf(d.w, d.h) < 600
        val wide = d.w > d.h
        val camera = if (!phone) Insets.NONE else if (wide) Insets.of(px(52), 0, 0, 0) else Insets.of(0, px(52), 0, 0)
        return WindowInsetsCompat.Builder()
            .setInsets(WindowInsetsCompat.Type.statusBars(), Insets.of(0, if (phone && !wide) px(52) else px(28), 0, 0))
            .setInsets(WindowInsetsCompat.Type.navigationBars(), Insets.of(0, 0, 0, px(24)))
            .setInsets(WindowInsetsCompat.Type.displayCutout(), camera)
            .build()
    }

    /** What a person can tap: cut off at an edge, too small, or under another button. */
    private fun faults(what: String, d: Device): List<String> {
        val root = screen().fetchSemanticsNode()
        val taps = rule.onAllNodes(SemanticsMatcher.keyIsDefined(SemanticsActions.OnClick)).fetchSemanticsNodes()
        val density = root.size.width / d.w.toFloat()
        val out = mutableListOf<String>()
        fun name(n: SemanticsNode) = n.config.getOrNull(SemanticsProperties.TestTag)
            ?: n.config.getOrNull(SemanticsProperties.Text)?.joinToString() ?: n.config.getOrNull(SemanticsProperties.ContentDescription)?.joinToString() ?: "?"
        for (n in taps) {
            val b = n.boundsInRoot
            if (b.width <= 0 || b.height <= 0) continue
            // boundsInRoot is cut at the edges: a node that lost a part there does not fit. A row or a list scrolls.
            val scrolls = generateSequence(n.parent) { it.parent }.any {
                it.config.contains(SemanticsActions.ScrollBy) || it.config.contains(SemanticsActions.ScrollToIndex)
            }
            if (!scrolls && b.width + 1 < n.size.width) out += "$what on ${d.name}: '${name(n)}' is cut, ${b.width / density} of ${n.size.width / density} dp"
            if (!scrolls && b.height + 1 < n.size.height) out += "$what on ${d.name}: '${name(n)}' is cut, ${b.height / density} of ${n.size.height / density} dp high"
        }
        // A label stays on one line in its button, if the narrowest phone has the room for it at this text size.
        for (n in rule.onAllNodes(SemanticsMatcher.keyIsDefined(SemanticsActions.GetTextLayoutResult), useUnmergedTree = true).fetchSemanticsNodes()) {
            val label = n.config.getOrNull(SemanticsProperties.Text)?.joinToString().orEmpty()
            val role = generateSequence(n.parent) { it.parent }.firstOrNull { it.config.contains(SemanticsActions.OnClick) }?.config?.getOrNull(SemanticsProperties.Role)
            if (label.length * d.font > 35 || (role != Role.Button && role != Role.RadioButton)) continue
            val lines = mutableListOf<TextLayoutResult>().also { n.config[SemanticsActions.GetTextLayoutResult].action?.invoke(it) }.firstOrNull()?.lineCount ?: 1
            if (lines > 1) out += "$what on ${d.name} (text ${d.font}): the button '$label' has $lines lines"
        }
        val apart = taps.filter { it.boundsInRoot.width > 0 }
        for ((i, a) in apart.withIndex()) for (b in apart.drop(i + 1)) {
            val nested = generateSequence(a) { it.parent }.any { it.id == b.id } || generateSequence(b) { it.parent }.any { it.id == a.id }
            val both = a.boundsInRoot.intersect(b.boundsInRoot)
            // The floating button may lie over the list, which scrolls away under it.
            if (!nested && "add-box" !in listOf(name(a), name(b)) && both.width > 4 * density && both.height > 4 * density) {
                out += "$what on ${d.name}: '${name(a)}' and '${name(b)}' cover each other"
            }
        }
        return out
    }

    /** For a look by a person: the test does not compare it. */
    private fun picture(name: String) {
        // Gradle copies this folder to the build's outputs (connected_android_test_additional_output).
        val dir = InstrumentationRegistry.getArguments().getString("additionalTestOutputDir")?.let(::File) ?: return
        dir.mkdirs()
        File(dir, "$name.png").outputStream().use { screen().captureToImage().asAndroidBitmap().compress(Bitmap.CompressFormat.PNG, 90, it) }
    }

    private fun watch(control: Boolean, note: String = "") {
        m.poll()
        m.open(m.boxes.first())
        e.stream = """{"state":"Connected","route":"local","control":$control,"keyboard":true,"note":"$note","width":1280,"height":720}"""
        m.poll()
    }

    @Test
    fun theListOfBoxes() {
        m.poll()
        everywhere("list", also = ::listFaults) { BoxesScreen(m) {} }
    }

    /** A new installation: no box is saved, and none is near (1.7.0). */
    @Test
    fun theEmptyList() {
        e.boxes = "[]"
        e.nearby = "[]"
        m.poll()
        everywhere("empty", DEVICES + TIGHT, also = { d ->
            // The page has its own button for an address: *Add box* would only cover it.
            if (rule.onAllNodesWithTag("add-box").fetchSemanticsNodes().isEmpty()) emptyList() else listOf("empty on ${d.name}: 'Add box' covers the page")
        }) { BoxesScreen(m) {} }
        rule.onNodeWithText("Type address").assertExists()
    }

    /** Before any scrolling: *Add box* does not cover the first box, and a tablet has two boxes in a row. */
    private fun listFaults(d: Device): List<String> {
        fun at(tag: String) = rule.onNodeWithTag(tag, useUnmergedTree = true).fetchSemanticsNode().boundsInRoot
        val first = at("menu-rack")
        val density = screen().fetchSemanticsNode().size.width / d.w.toFloat()
        return buildList {
            val icons = rule.onAllNodesWithContentDescription("Internet access", useUnmergedTree = true).fetchSemanticsNodes()
            if (icons.size != 2 || icons.any { it.boundsInRoot.width < 12 * density }) add("list on ${d.name}: the internet icon has no room")
            if (first.overlaps(at("add-box"))) add("list on ${d.name}: 'Add box' covers the menu of the first box")
            val card = at("box-rack")
            val height = screen().fetchSemanticsNode().size.height
            if (d.h < 480 && (card.top > height / 2f || card.bottom >= height)) add("list on ${d.name}: the first box is not in view")
            if (d.w >= 600 && at("box-rack").top != at("box-a box with a long name in the server room").top) add("list on ${d.name}: one box in a row")
        }
    }

    @Test
    fun theViewer() {
        watch(control = false, note = "USB not connected to the source")
        everywhere("viewer") { ViewerScreen(m, m.screen as Screen.Viewer, {}) {} }
    }

    @Test
    fun theViewerInControl() {
        watch(control = true)
        everywhere("control") { ViewerScreen(m, m.screen as Screen.Viewer, {}) {} }
    }

    /** The menu of the open box: every function is there, and little of it is out of view (D257). */
    @OptIn(ExperimentalMaterial3Api::class)
    @Test
    fun theMenuOfTheOpenBox() {
        watch(control = true)
        e.stream = e.stream.dropLast(1) + ""","mouse":"relative","mayMouse":true,"macros":["Open menu"],"quality":{"may":true,"auto":false,"level":0,"levels":["1280×720 at 60 fps, 6 Mbit/s"]}}"""
        m.poll()
        val all = listOf(
            "Release control", "Send keys", "Type text", "Type the clipboard", "Macros", "Reset the pointer position", "Gestures", "Power",
            "Save snapshot", "Start recording", "Refresh the picture", "Full screen", "Statistics", "Connection details", "Reconnect",
            "Picture size", "Stream quality", "Video decoding", "Sound", "Mouse type", "Share diagnostics",
        )
        everywhere("more", DEVICES + TIGHT, also = { d ->
            val scale = screen().fetchSemanticsNode().size.width / d.w.toFloat()
            val height = rule.onNodeWithTag("more").fetchSemanticsNode().size.height / scale
            buildList {
                for (t in all) if (rule.onAllNodesWithText(t).fetchSemanticsNodes().size != 1) add("more on ${d.name}: no '$t'")
                // One screen of an upright phone. The narrowest windows have three tiles in a row, not four.
                val most = when {
                    d.font > 1.2f -> Int.MAX_VALUE
                    d.w >= 640 && d.w > d.h -> 520
                    d.w < 360 || d.font > 1f -> 920
                    else -> 720
                }
                if (height > most) add("more on ${d.name}: $height dp high, more than $most")
            }
        }) {
            // The colour of the sheet that the menu is on.
            Surface(color = BottomSheetDefaults.ContainerColor) {
                Column(Modifier.verticalScroll(rememberScrollState())) {
                    Column(Modifier.widthIn(max = 640.dp).padding(horizontal = 20.dp).testTag("more"), verticalArrangement = Arrangement.spacedBy(12.dp)) { More(m) }
                }
            }
        }
    }

    @Test
    fun theFullScreenControls() {
        watch(control = true)
        rule.mainClock.autoAdvance = false
        m.toggleFullScreen()
        m.touchDock()
        rule.mainClock.autoAdvance = true
        everywhere("full", also = { d ->
            rule.runOnIdle { m.touchDock() }
            if (rule.onAllNodesWithTag("dock").fetchSemanticsNodes().isEmpty()) listOf("full on ${d.name}: no bar") else emptyList()
        }) { ViewerScreen(m, m.screen as Screen.Viewer, {}) {} }
    }

    @Test
    fun theSettings() = everywhere("settings", DEVICES + TIGHT) { SettingsScreen(m, "1.3.0") }

    @Test
    fun thePermissionsAtTheFirstStart() {
        m.permits(mapOf(Permit.Nearby to false, Permit.Updates to false, Permit.Notifications to false, Permit.Camera to false))
        everywhere("permissions-first", DEVICES + TIGHT) { PermissionsScreen(m, Screen.Permissions(first = true)) }
    }

    @Test
    fun thePermissionsPage() {
        m.permits(mapOf(Permit.Nearby to true, Permit.Updates to false, Permit.Notifications to false, Permit.Camera to true))
        everywhere("permissions", DEVICES + TIGHT) { PermissionsScreen(m, Screen.Permissions(first = false)) }
    }

    @Test
    fun theAboutPage() = everywhere("about", DEVICES + TIGHT) { AboutScreen(m, "1.3.0", "owner/name") }

    @Test
    fun theDiagnosticsPage() = everywhere("diagnostics", DEVICES + TIGHT) { DiagnosticsScreen(m) }

    /** The part of the screen under the top bar: from the bottom of the status bar to [top], in dp. */
    private fun barFaults(what: String, d: Device, most: Float, top: Rect, texts: List<String>): List<String> {
        val scale = screen().fetchSemanticsNode().size.width / d.w.toFloat()
        val status = if (minOf(d.w, d.h) < 600 && d.w < d.h) 52 else 28
        val height = top.top / scale - status
        // The insets are in whole pixels: up to 1 dp away in a large forced window.
        return buildList {
            if (height > most + 1 || height < 47) add("$what on ${d.name} (text ${d.font}): the top bar is $height dp high, not 48 to $most")
            for (t in texts) {
                val n = rule.onAllNodesWithText(t, useUnmergedTree = true).fetchSemanticsNodes().minBy { it.positionInRoot.y }
                if (n.boundsInRoot.height + 1 < n.size.height) add("$what on ${d.name} (text ${d.font}): '$t' is cut, ${n.boundsInRoot.height} of ${n.size.height} px")
            }
        }
    }

    /** One line of text: 48 dp, and more only as far as the largest text needs it. */
    private fun oneLine(d: Device) = if (d.font < 1.5f) 48f else 56f

    @Test
    fun theTopBarOfTheListIsLow() {
        m.poll()
        everywhere("bar-list", TIGHT, also = { d -> barFaults("list", d, oneLine(d), rule.onNodeWithTag("box-list").fetchSemanticsNode().boundsInRoot, listOf("TapKVM")) }) { BoxesScreen(m) {} }
    }

    @Test
    fun theTopBarOfTheSettingsIsLow() = everywhere("bar-settings", TIGHT, also = { d ->
        val page = rule.onAllNodes(SemanticsMatcher.keyIsDefined(SemanticsActions.ScrollBy)).fetchSemanticsNodes().first()
        barFaults("settings", d, oneLine(d), page.boundsInRoot, listOf("Settings"))
    }) { SettingsScreen(m, "1.3.0") }

    @Test
    fun theTopBarOfTheViewerIsLow() {
        watch(control = false)
        val state = "Connected · local"
        everywhere("bar-viewer", TIGHT, also = { d ->
            if (d.w < d.h) {
                // Two lines of text: the name of the box and the state.
                barFaults("viewer", d, if (d.font < 1.2f) 48f else 40 * d.font + 1, rule.onNodeWithTag("picture").fetchSemanticsNode().boundsInRoot, listOf("rack", state))
            } else {
                // The bar floats over the picture: its button is in the middle of it.
                val b = rule.onNodeWithContentDescription("Back to boxes").fetchSemanticsNode().boundsInRoot
                val scale = screen().fetchSemanticsNode().size.width / d.w.toFloat()
                barFaults("viewer", d, 48f, Rect(0f, 0f, 1f, 1f).copy(top = 2 * b.center.y - 28 * scale), listOf("rack", state))
            }
        }) { ViewerScreen(m, m.screen as Screen.Viewer, {}) {} }
    }

    /** A message over the picture: inside the picture under the bar, in its middle, with room at the sides. */
    private fun messageFaults(d: Device, text: String, full: Boolean = false): List<String> {
        val scale = screen().fetchSemanticsNode().size.width / d.w.toFloat()
        // The bar has the state too, on one line.
        val n = rule.onAllNodesWithText(text, useUnmergedTree = true).fetchSemanticsNodes().maxBy { it.size.height }
        val b = n.boundsInRoot
        val picture = rule.onNodeWithTag("picture").fetchSemanticsNode().boundsInRoot
        val top = if (full) picture.top else maxOf(picture.top, rule.onNodeWithContentDescription("More").fetchSemanticsNode().boundsInRoot.center.y + 24 * scale)
        val who = "message on ${d.name} (text ${d.font})"
        return buildList {
            val left = b.left / scale
            val right = d.w - b.right / scale
            if (left < 16 || right < 16) add("$who: $left dp at the left and $right dp at the right")
            if (n.size.width / scale > 560) add("$who: ${n.size.width / scale} dp wide")
            if (abs(b.center.x - picture.center.x) > 2 * scale) add("$who: not in the middle, ${b.center.x} of ${picture.center.x}")
            if (b.top < top || b.bottom > picture.bottom) add("$who: ${b.top}..${b.bottom} is not in $top..${picture.bottom}")
            if (abs(b.center.y - (top + picture.bottom) / 2) > 2 * scale) add("$who: not in the middle of the height, ${b.center.y} of ${(top + picture.bottom) / 2}")
            if (b.height < 14 * scale) add("$who: only ${b.height / scale} dp of it shows")
            val scrolls = generateSequence(n.parent) { it.parent }.any { it.config.contains(SemanticsActions.ScrollBy) }
            if (!scrolls && b.height + 1 < n.size.height) add("$who: it is cut and does not scroll")
        }
    }

    private fun long(full: Boolean, first: Boolean) {
        watch(control = false)
        if (full) m.toggleFullScreen()
        everywhere(if (full) "message-full" else "message", TIGHT, also = { d ->
            LONG_MESSAGES.flatMap { text ->
                e.stream = """{"state":"$text","route":"local","keyboard":true,"width":${if (first) 0 else 1280},"height":${if (first) 0 else 720}}"""
                rule.runOnIdle { m.poll() }
                rule.waitForIdle()
                picture("message-${if (full) "full-" else ""}${text.length}-${d.w}x${d.h}-${d.font}")
                messageFaults(d, text, full)
            }
        }) { ViewerScreen(m, m.screen as Screen.Viewer, {}) {} }
    }

    /** The time of a recording is over the picture, on one line, and it covers no button (D227). */
    @Test
    fun theTimeOfARecordingFits() {
        watch(control = false)
        e.stream = """{"state":"Connected","keyboard":true,"width":1280,"height":720,"recording":3723}"""
        m.poll()
        everywhere("recording", DEVICES + TIGHT, also = { d ->
            val time = rule.onNodeWithTag("recording").fetchSemanticsNode()
            val scale = time.layoutInfo.density.density
            val h = time.boundsInRoot.height / scale
            // A line of 16 sp, with 4 dp above and below.
            if (h < 14 || h > 10 + 24 * d.font) listOf("recording on ${d.name}: $h dp high") else emptyList()
        }) { ViewerScreen(m, m.screen as Screen.Viewer, {}) {} }
    }

    @Test
    fun aLongMessageStaysInTheMiddleOfThePicture() = long(full = false, first = false)

    @Test
    fun aLongMessageBeforeTheFirstPictureStaysInTheMiddle() = long(full = false, first = true)

    @Test
    fun aLongMessageInFullScreenStaysInTheMiddle() = long(full = true, first = false)

    /** In full screen the keys float over the picture. They never cover the message about the connection. */
    @Test
    fun aMessageInFullScreenStaysAboveTheKeys() {
        watch(control = true)
        m.toggleFullScreen()
        var open = false
        everywhere("message-keys", DEVICES, also = { d ->
            if (!open) {
                rule.runOnIdle { m.touchDock() }
                rule.onNodeWithContentDescription("Show keys").performClick()
                open = true
            }
            val text = LONG_MESSAGES.first()
            e.stream = """{"state":"$text","route":"local","control":true,"keyboard":true,"width":1280,"height":720}"""
            rule.runOnIdle { m.poll() }
            rule.waitForIdle()
            val scale = screen().fetchSemanticsNode().size.width / d.w.toFloat()
            val b = rule.onAllNodesWithText(text, useUnmergedTree = true).fetchSemanticsNodes().maxBy { it.size.height }.boundsInRoot
            val keys = rule.onNodeWithTag("keyboard-bar", useUnmergedTree = true).fetchSemanticsNode().boundsInRoot
            buildList {
                if (b.bottom > keys.top) add("message on ${d.name}: it ends at ${b.bottom}, and the keys start at ${keys.top}")
                if (b.height < 14 * scale) add("message on ${d.name}: only ${b.height / scale} dp of it shows")
            }
        }) { ViewerScreen(m, m.screen as Screen.Viewer, {}) {} }
    }

    /** Why the stream ended, however long: all of it can be read, and the button can be reached. */
    @Test
    fun aLongReasonAtTheEndKeepsItsButton() {
        watch(control = false)
        e.stream = """{"state":"${LONG_MESSAGES[0]}","width":0,"height":0,"ended":"${LONG_MESSAGES[1]}"}"""
        m.poll()
        everywhere("ended", TIGHT, also = { d ->
            val button = rule.onNodeWithText("Back to boxes").performScrollTo()
            rule.waitForIdle()
            picture("ended-button-${d.w}x${d.h}-${d.font}")
            val b = button.fetchSemanticsNode()
            val picture = rule.onNodeWithTag("picture").fetchSemanticsNode().boundsInRoot
            val out = mutableListOf<String>()
            if (b.boundsInRoot.height + 1 < b.size.height || b.boundsInRoot.bottom > picture.bottom) out += "ended on ${d.name} (text ${d.font}): the button is cut"
            // The state is in the bar; over the picture there is one message, not two.
            val states = rule.onAllNodesWithText(LONG_MESSAGES[0], useUnmergedTree = true).fetchSemanticsNodes().size
            if (states != 1) out += "ended on ${d.name}: the state shows $states times"
            out
        }) { ViewerScreen(m, m.screen as Screen.Viewer, {}) {} }
    }

    /** The short messages at the bottom, on the list and over the picture. */
    private fun snack(what: String, content: @Composable (@Composable () -> Unit) -> Unit) {
        val snacks = SnackbarHostState()
        everywhere(what, TIGHT, also = { d ->
            val scale = screen().fetchSemanticsNode().size.width / d.w.toFloat()
            LONG_MESSAGES.flatMap { text ->
                val job = CoroutineScope(Dispatchers.Main).launch { snacks.showSnackbar(text, duration = SnackbarDuration.Indefinite) }
                rule.waitForIdle()
                picture("$what-${text.length}-${d.w}x${d.h}-${d.font}")
                val n = rule.onNodeWithText(text, useUnmergedTree = true).fetchSemanticsNode()
                val b = n.boundsInRoot
                val shown = b.height + 1 >= n.size.height && b.width + 1 >= n.size.width
                rule.runOnIdle { job.cancel() }
                rule.waitForIdle()
                if (!shown || b.left < 8 * scale || b.right > (d.w - 8) * scale || b.top < 0) listOf("$what on ${d.name} (text ${d.font}): $b of ${n.size}") else emptyList()
            }
        }) { content { SnackbarHost(snacks) } }
    }

    @Test
    fun aLongNoteOnTheListStaysOnTheScreen() = snack("note-list") { BoxesScreen(m, it) }

    @Test
    fun aLongNoteOverThePictureStaysOnTheScreen() {
        watch(control = false)
        snack("note-viewer") { ViewerScreen(m, m.screen as Screen.Viewer, {}, it) }
    }

    /** The box restarts soon (D198): the card is whole, it can be read, and it covers no control and no message. */
    private fun restartFaults(d: Device, text: String, keys: Boolean = false, full: Boolean = false): List<String> {
        val scale = screen().fetchSemanticsNode().size.width / d.w.toFloat()
        val who = "restart on ${d.name} (text ${d.font})"
        fun at(tag: String) = rule.onAllNodesWithTag(tag, useUnmergedTree = true).fetchSemanticsNodes().firstOrNull()
        val card = at("restart")
        if (card == null) {
            // The keys need the room. In full screen that is allowed only in a low window; else the bar says it.
            val said = if (full) !restartCardFits(d.h.toFloat(), keys, true) else rule.onAllNodesWithText("The box restarts in 5:00.", useUnmergedTree = true).fetchSemanticsNodes().isNotEmpty()
            return if (said && keys) emptyList() else listOf("$who: no card")
        }
        val b = card.boundsInRoot
        val words = rule.onNodeWithText("The box restarts in 5:00.", useUnmergedTree = true).fetchSemanticsNode()
        val edges = screen().fetchSemanticsNode().boundsInRoot
        return buildList {
            if (b.height + 1 < card.size.height || words.boundsInRoot.height + 1 < words.size.height) add("$who: it is cut, ${b.height} of ${card.size.height}")
            // Android rounds 16 dp to whole pixels, up or down.
            if (b.left + 1 < 16 * scale || b.right - 1 > edges.right - 16 * scale) add("$who: ${b.left}..${b.right} is too near the side")
            if (b.width > 430 * scale) add("$who: ${b.width / scale} dp wide")
            for (tag in listOf("control", "keyboard-toggle", "keyboard-bar", "dock")) {
                val other = at(tag)?.boundsInRoot ?: continue
                if (b.overlaps(other)) add("$who: it covers $tag")
                if (other.height < 39 * scale) add("$who: $tag has only ${other.height / scale} dp")
            }
            val message = rule.onAllNodesWithText(text, useUnmergedTree = true).fetchSemanticsNodes().maxBy { it.size.height }.boundsInRoot
            if (message.top < b.bottom) add("$who: the message at ${message.top} is under the card, which ends at ${b.bottom}")
        }
    }

    private fun restarting(control: Boolean, text: String) {
        watch(control)
        e.stream = """{"state":"$text","route":"local","control":$control,"keyboard":true,"width":1280,"height":720,"restart":{"text":"The box restarts in 5:00.",""" +
            """"reason":"The box installed 48 packages and a new kernel, which runs only after a restart.","postpone":"offer"}}"""
        m.poll()
    }

    @Test
    fun aRestartOfTheBoxCoversNoControl() {
        restarting(control = false, "No HDMI signal")
        everywhere("restart", DEVICES + TIGHT, also = { restartFaults(it, "No HDMI signal") }) { ViewerScreen(m, m.screen as Screen.Viewer, {}) {} }
        rule.onNodeWithTag("postpone").performClick()
        assertTrue(e.calls.toString(), "postponeRestart" in e.calls)
    }

    @Test
    fun aRestartOfTheBoxLeavesRoomForTheKeys() {
        restarting(control = false, "No HDMI signal")
        var open = false
        everywhere("restart-bar", DEVICES, also = { d ->
            if (!open) {
                rule.onNodeWithTag("keyboard-toggle").performClick()
                open = true
            }
            rule.waitForIdle()
            picture("restart-bar-keys-${d.w}x${d.h}-${d.font}")
            restartFaults(d, "No HDMI signal", keys = true)
        }) { ViewerScreen(m, m.screen as Screen.Viewer, {}) {} }
    }

    @Test
    fun aRestartOfTheBoxInFullScreenCoversNoControl() {
        restarting(control = true, "No HDMI signal")
        m.toggleFullScreen()
        var open = false
        everywhere("restart-full", DEVICES, also = { d ->
            rule.runOnIdle { m.touchDock() }
            if (!open) {
                rule.onNodeWithContentDescription("Show keys").performClick()
                open = true
            }
            rule.waitForIdle()
            picture("restart-keys-${d.w}x${d.h}-${d.font}")
            restartFaults(d, "No HDMI signal", keys = true, full = true)
        }) { ViewerScreen(m, m.screen as Screen.Viewer, {}) {} }
    }
}

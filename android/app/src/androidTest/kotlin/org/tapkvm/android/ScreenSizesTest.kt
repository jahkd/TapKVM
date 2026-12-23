package org.tapkvm.android

import android.graphics.Bitmap
import androidx.compose.runtime.Composable
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.compose.ui.graphics.asAndroidBitmap
import androidx.compose.ui.platform.LocalDensity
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
import androidx.compose.ui.test.onLast
import androidx.compose.ui.test.onNodeWithTag
import androidx.compose.ui.test.then
import androidx.compose.ui.unit.DpSize
import androidx.compose.ui.unit.dp
import androidx.core.graphics.Insets
import androidx.core.view.WindowInsetsCompat
import androidx.test.ext.junit.runners.AndroidJUnit4
import androidx.test.platform.app.InstrumentationRegistry
import org.junit.Assert.assertTrue
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import java.io.File

/** One screen of a real device, in dp, with the text size the person chose. */
data class Device(val name: String, val w: Int, val h: Int, val font: Float = 1f)

val DEVICES = listOf(
    Device("small phone, large text", 320, 640, 1.3f),
    Device("Galaxy S24, S26", 360, 780),
    Device("Galaxy A06, A07, Hot 60, S24 FE", 384, 832),
    Device("Note 60", 412, 892),
    Device("small phone held wide, large text", 640, 320, 1.3f),
    Device("phone held wide", 780, 360),
    Device("8-inch tablet", 600, 960),
    Device("11-inch tablet", 800, 1280),
    Device("11-inch tablet held wide", 1280, 800),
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

    private fun everywhere(what: String, also: (Device) -> List<String> = { emptyList() }, content: @Composable () -> Unit) {
        var d by mutableStateOf(DEVICES.first())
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
        for (next in DEVICES) {
            rule.runOnIdle { d = next }
            rule.waitForIdle()
            picture("$what-${next.w}x${next.h}")
            bad += faults(what, next) + also(next)
        }
        assertTrue(bad.joinToString("\n"), bad.isEmpty())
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
    fun theSettings() = everywhere("settings") { SettingsScreen(m, "1.3.0") }
}

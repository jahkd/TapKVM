package org.tapkvm.android

import android.content.ClipData
import android.os.Build
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.BoxWithConstraints
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ColumnScope
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.selection.selectable
import androidx.compose.foundation.selection.selectableGroup
import androidx.compose.foundation.selection.toggleable
import androidx.compose.foundation.verticalScroll
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.automirrored.outlined.KeyboardArrowRight
import androidx.compose.material.icons.automirrored.outlined.OpenInNew
import androidx.compose.material3.Button
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.Icon
import androidx.compose.material3.ListItem
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedButton
import androidx.compose.material3.RadioButton
import androidx.compose.material3.Scaffold
import androidx.compose.material3.SegmentedButton
import androidx.compose.material3.SegmentedButtonDefaults
import androidx.compose.material3.SingleChoiceSegmentedButtonRow
import androidx.compose.material3.Surface
import androidx.compose.material3.Switch
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.ClipEntry
import androidx.compose.ui.platform.LocalClipboard
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.platform.LocalUriHandler
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.rememberTextMeasurer
import androidx.compose.ui.unit.dp
import kotlinx.coroutines.launch

@Composable
fun SettingsScreen(m: AppModel, version: String, snack: @Composable () -> Unit = {}) = SettingsPage(m, "Settings", "Boxes", snack) {
    Heading("Start")
    PageRow("Default box", m.defaultBox?.let { "${it.name} opens when TapKVM starts" } ?: "None. TapKVM starts with the list") { m.open(Sheet.DefaultBox) }
    OnOff("Start after boot", "TapKVM opens after this device starts. Android asks you to allow \u201CDisplay over other apps\u201D.", m.startsAfterBoot, "start-after-boot", m::chooseStartAfterBoot)
    OnOff("Kiosk mode", "For a screen that only shows a box. TapKVM becomes the Home app: it opens after a boot and with the Home button. Turn it off here.", m.kiosk, "kiosk", m::chooseKiosk)
    Heading("Appearance")
    Choice(Theme.entries, m.theme, { it.label }, m::chooseTheme, Modifier.testTag("theme"))
    Text(
        "Auto follows the phone's dark theme setting.",
        style = MaterialTheme.typography.bodySmall,
        color = MaterialTheme.colorScheme.onSurfaceVariant,
    )
    Heading("Video decoding")
    Choice(Decoding.entries, m.decoding, { it.label }, m::chooseDecoding, Modifier.testTag("decoding"))
    Text(
        m.decodingHint,
        style = MaterialTheme.typography.bodySmall,
        color = MaterialTheme.colorScheme.onSurfaceVariant,
    )
    Heading("Updates")
    OnOff("Install updates automatically", "Download and install new versions from GitHub. The release signature is checked.", m.autoUpdate, "auto-update", m::chooseAutoUpdate)
    val busy = m.update == UpdateState.Checking || m.update is UpdateState.Downloading
    Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(12.dp)) {
        Button(onClick = { m.checkForUpdate(asked = true) }, enabled = !busy, modifier = Modifier.testTag("check-update")) { Text("Check for updates") }
        if (busy) CircularProgressIndicator(Modifier.size(24.dp))
    }
    updateText(m.update)?.let {
        Text(it, style = MaterialTheme.typography.bodySmall, color = MaterialTheme.colorScheme.onSurfaceVariant)
    }
    Heading("This app")
    PageRow("Permissions", if (m.permits.values.any { !it }) "Something is off" else "All allowed") { m.show(Screen.Permissions(first = false)) }
    PageRow("About", "Version $version, licence and project page") { m.show(Screen.About) }
    PageRow("Diagnostics", "What runs on this phone, for a fault report") { m.show(Screen.Diagnostics) }
}

@Composable
private fun OnOff(title: String, detail: String, on: Boolean, tag: String, choose: (Boolean) -> Unit) {
    ListItem(
        supportingContent = { Text(detail) },
        trailingContent = { Switch(checked = on, onCheckedChange = null) },
        modifier = Modifier.toggleable(on, role = Role.Switch, onValueChange = choose).testTag(tag),
    ) { Text(title) }
}

/** One of a few values: buttons side by side, or a list when the labels need more room than that. */
@Composable
private fun <T> Choice(values: List<T>, chosen: T, label: (T) -> String, choose: (T) -> Unit, modifier: Modifier) {
    val measurer = rememberTextMeasurer()
    val style = MaterialTheme.typography.labelLarge
    val widest = with(LocalDensity.current) { values.maxOf { measurer.measure(label(it), style, maxLines = 1).size.width }.toDp() }
    BoxWithConstraints(modifier.fillMaxWidth()) {
        if (maxWidth / values.size >= widest + SEGMENT_REST) {
            SingleChoiceSegmentedButtonRow(Modifier.fillMaxWidth()) {
                values.forEachIndexed { i, v ->
                    SegmentedButton(
                        selected = chosen == v,
                        onClick = { choose(v) },
                        shape = SegmentedButtonDefaults.itemShape(i, values.size),
                        label = { Text(label(v), maxLines = 1) },
                    )
                }
            }
        } else {
            Column(Modifier.selectableGroup()) {
                for (v in values) {
                    Row(
                        Modifier.fillMaxWidth().heightIn(min = 48.dp).selectable(chosen == v, role = Role.RadioButton) { choose(v) },
                        horizontalArrangement = Arrangement.spacedBy(12.dp),
                        verticalAlignment = Alignment.CenterVertically,
                    ) {
                        RadioButton(selected = chosen == v, onClick = null)
                        Text(label(v))
                    }
                }
            }
        }
    }
}

/** What a segment needs beside its label: the tick with its space (26 dp) and the sides (12 dp each). */
private val SEGMENT_REST = 51.dp

@Composable
private fun PageRow(title: String, detail: String, open: () -> Unit) {
    ListItem(
        supportingContent = { Text(detail) },
        trailingContent = { Icon(Icons.AutoMirrored.Outlined.KeyboardArrowRight, null) },
        modifier = Modifier.clickable(role = Role.Button, onClick = open),
    ) { Text(title) }
}

/** Settings and its pages: a top bar and a column that scrolls. On a wide window it keeps a readable width in the middle. */
@Composable
fun SettingsPage(m: AppModel, title: String, backLabel: String, snack: @Composable () -> Unit, back: Boolean = true, content: @Composable ColumnScope.() -> Unit) {
    Scaffold(topBar = { TopBar(title, back = if (back) ({ m.back() }) else null, backLabel = backLabel) }, snackbarHost = snack) { pad ->
        Box(Modifier.padding(pad).fillMaxSize(), contentAlignment = Alignment.TopCenter) {
            Column(
                Modifier.widthIn(max = 640.dp).fillMaxWidth().verticalScroll(rememberScrollState()).padding(16.dp),
                verticalArrangement = Arrangement.spacedBy(16.dp),
                content = content,
            )
        }
    }
}

/** The links of the project on GitHub, by [repo] (owner/name); none in a build without one. */
fun projectLinks(repo: String): List<Pair<String, String>> {
    if (repo.isEmpty()) return emptyList()
    val page = "https://github.com/$repo"
    return listOf("Project page" to page, "Open-source notices" to "$page/blob/HEAD/THIRD_PARTY_NOTICES.md")
}

/** What the desktop client's About says (crates/tapkvm-client/src/gui/dialogs.rs), for this app. */
@Composable
fun AboutScreen(m: AppModel, version: String, repo: String, snack: @Composable () -> Unit = {}) = SettingsPage(m, "About", BACK_TO_SETTINGS, snack) {
    val links = LocalUriHandler.current
    // In line with the text of the rows under it.
    Column(Modifier.padding(horizontal = 16.dp), verticalArrangement = Arrangement.spacedBy(8.dp)) {
        Text("TapKVM for Android", style = MaterialTheme.typography.titleLarge)
        Text("Version $version")
        Text("Watch the HDMI picture of a TapKVM box and, when the box allows it, control the source from this phone.")
    }
    Column {
        for ((name, value) in listOf(
            "Runs on" to "Android ${Build.VERSION.RELEASE} (${Build.SUPPORTED_ABIS.firstOrNull() ?: "unknown"})",
            "Licence" to "MIT. Open-source parts are listed in THIRD_PARTY_NOTICES.md.",
            "Video" to "H.264, decoded by the video hardware or in software (OpenH264 by Cisco)",
            "Security" to "TLS to the box with its certificate pinned on first use",
        )) ListItem(supportingContent = { Text(value) }) { Text(name) }
        for ((name, url) in projectLinks(repo)) {
            ListItem(
                supportingContent = { Text(url.removePrefix("https://")) },
                trailingContent = { Icon(Icons.AutoMirrored.Outlined.OpenInNew, null) },
                modifier = Modifier.clickable(role = Role.Button) { runCatching { links.openUri(url) }.onFailure { m.say("This phone has no app to open links.") } },
            ) { Text(name) }
        }
    }
}

/** What runs on this phone, for a fault report: with no addresses. */
@Composable
fun DiagnosticsScreen(m: AppModel, snack: @Composable () -> Unit = {}) = SettingsPage(m, "Diagnostics", BACK_TO_SETTINGS, snack) {
    val text = m.diagnostics()
    val clip = LocalClipboard.current
    val scope = rememberCoroutineScope()
    Text("What runs on this phone, for a fault report. It has no addresses.", style = MaterialTheme.typography.bodyMedium, color = MaterialTheme.colorScheme.onSurfaceVariant)
    Surface(color = MaterialTheme.colorScheme.surfaceContainer, shape = MaterialTheme.shapes.medium, modifier = Modifier.fillMaxWidth()) {
        Text(text, fontFamily = FontFamily.Monospace, style = MaterialTheme.typography.bodySmall, modifier = Modifier.padding(12.dp))
    }
    OutlinedButton(onClick = { scope.launch { clip.setClipEntry(ClipEntry(ClipData.newPlainText("TapKVM diagnostics", text))) } }) { Text("Copy") }
    OnOff("Share device details with the box", SHARED_DETAILS, m.shareDetails, "share-details", m::chooseShareDetails)
}

/** What the box gets then: each part of `Decoding::about` in the engine (D259). */
const val SHARED_DETAILS =
    "An admin of the box can then see the version of this app, the system, the model and the chip. They also see what decodes the video, and what the video hardware can do. " +
        "Each ten seconds, the app also sends numbers about the stream, such as its speed and lost pictures. It sends no picture. " +
        "It has no names, addresses or files. The box forgets it when you disconnect."

const val BACK_TO_SETTINGS = "Back to settings"

/** What the update is doing, in words, or null when nothing happened yet. */
fun updateText(u: UpdateState): String? = when (u) {
    UpdateState.Idle -> null
    UpdateState.Checking -> "Checking GitHub…"
    UpdateState.Current -> "TapKVM is up to date."
    is UpdateState.Found -> "Version ${u.version} is available. Select Check for updates to install it."
    is UpdateState.Downloading -> "Downloading version ${u.version}…"
    is UpdateState.Ready -> "Version ${u.version} is downloaded. It installs when no box and no form is open."
    is UpdateState.Installing -> "Installing version ${u.version}. TapKVM closes and a notification opens the new version."
    is UpdateState.Failed -> u.reason
}

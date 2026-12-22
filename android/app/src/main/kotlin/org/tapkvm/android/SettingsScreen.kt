package org.tapkvm.android

import androidx.compose.ui.Alignment
import androidx.compose.material3.Switch
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.Button
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.verticalScroll
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.automirrored.outlined.ArrowBack
import androidx.compose.material.icons.outlined.ExpandLess
import androidx.compose.material.icons.outlined.ExpandMore
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.ListItem
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedButton
import androidx.compose.material3.Scaffold
import androidx.compose.material3.SegmentedButton
import androidx.compose.material3.SegmentedButtonDefaults
import androidx.compose.material3.SingleChoiceSegmentedButtonRow
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.material3.TopAppBar
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import android.content.ClipData
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.ui.platform.ClipEntry
import androidx.compose.ui.platform.LocalClipboard
import kotlinx.coroutines.launch
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.text.AnnotatedString
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.unit.dp

@OptIn(ExperimentalMaterial3Api::class)
@Composable
fun SettingsScreen(m: AppModel, version: String) {
    var details by rememberSaveable { mutableStateOf(false) }
    Scaffold(
        topBar = {
            TopAppBar(
                title = { Text("Settings") },
                navigationIcon = { IconButton(onClick = { m.back() }) { Icon(Icons.AutoMirrored.Outlined.ArrowBack, "Boxes") } },
            )
        },
    ) { pad ->
        // On a wide window the settings keep a readable width in the middle.
        androidx.compose.foundation.layout.Box(Modifier.padding(pad).fillMaxSize(), contentAlignment = androidx.compose.ui.Alignment.TopCenter) { Column(
            Modifier.widthIn(max = 640.dp).fillMaxWidth().verticalScroll(rememberScrollState()).padding(16.dp),
            verticalArrangement = Arrangement.spacedBy(16.dp),
        ) {
            Heading("Appearance")
            SingleChoiceSegmentedButtonRow(Modifier.fillMaxWidth().testTag("theme")) {
                Theme.entries.forEachIndexed { i, t ->
                    SegmentedButton(
                        selected = m.theme == t,
                        onClick = { m.chooseTheme(t) },
                        shape = SegmentedButtonDefaults.itemShape(i, Theme.entries.size),
                        label = { Text(t.label) },
                    )
                }
            }
            Text(
                "Auto follows the phone's dark theme setting.",
                style = MaterialTheme.typography.bodySmall,
                color = MaterialTheme.colorScheme.onSurfaceVariant,
            )
            Heading("Updates")
            ListItem(
                supportingContent = { Text("Download and install new versions from GitHub. The release signature is checked.") },
                trailingContent = { Switch(checked = m.autoUpdate, onCheckedChange = m::chooseAutoUpdate, modifier = Modifier.testTag("auto-update")) },
            ) { Text("Install updates automatically") }
            val busy = m.update == UpdateState.Checking || m.update is UpdateState.Downloading
            Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(12.dp)) {
                Button(onClick = { m.checkForUpdate(asked = true) }, enabled = !busy, modifier = Modifier.testTag("check-update")) { Text("Check for updates") }
                if (busy) CircularProgressIndicator(Modifier.size(24.dp))
            }
            updateText(m.update)?.let {
                Text(it, style = MaterialTheme.typography.bodySmall, color = MaterialTheme.colorScheme.onSurfaceVariant)
            }
            Heading("About")
            ListItem(supportingContent = { Text("Version $version") }) { Text("TapKVM for Android") }
            ListItem(
                supportingContent = { Text("What runs on this phone, for a fault report") },
                trailingContent = {
                    IconButton(onClick = { details = !details }) {
                        Icon(if (details) Icons.Outlined.ExpandLess else Icons.Outlined.ExpandMore, if (details) "Hide" else "Show")
                    }
                },
            ) { Text("Diagnostics") }
            if (details) {
                val text = m.diagnostics()
                val clip = LocalClipboard.current
                val scope = rememberCoroutineScope()
                Surface(color = MaterialTheme.colorScheme.surfaceContainer, shape = MaterialTheme.shapes.medium, modifier = Modifier.fillMaxWidth()) {
                    Text(text, fontFamily = FontFamily.Monospace, style = MaterialTheme.typography.bodySmall, modifier = Modifier.padding(12.dp))
                }
                OutlinedButton(onClick = { scope.launch { clip.setClipEntry(ClipEntry(ClipData.newPlainText("TapKVM diagnostics", text))) } }) { Text("Copy") }
            }
        } }
    }
}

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

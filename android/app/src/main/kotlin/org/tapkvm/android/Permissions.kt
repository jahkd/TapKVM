package org.tapkvm.android

import androidx.compose.foundation.layout.ColumnScope
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.outlined.CheckCircle
import androidx.compose.material3.Button
import androidx.compose.material3.FilledTonalButton
import androidx.compose.material3.Icon
import androidx.compose.material3.ListItem
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedButton
import androidx.compose.material3.Text
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.widthIn
import androidx.compose.runtime.Composable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.unit.dp

/** The permissions that the app asks Android for, and what each one is for (D228). */
enum class Permit(val label: String, val why: String, val atFirst: Boolean) {
    Nearby("Nearby devices", "To find and reach the boxes on your network.", true),
    /** Android's switch "Install unknown apps": a page of its settings, not a question. */
    Updates("Install updates", "To install new versions of TapKVM. In the Android settings, turn on the switch for TapKVM (“Allow from this source”).", true),
    Notifications("Notifications", "To tell you when an update of TapKVM is installed.", true),

    /** Asked when the scanner opens: not on the page of the first start. */
    Camera("Camera", "To scan the pairing code of a box. You can also choose a picture of the code.", false),
}

/** The page of the first start: only when Android still has a question for the person. */
fun firstPageNeeded(shown: Boolean, permits: Map<Permit, Boolean>): Boolean = !shown && permits.any { (p, on) -> p.atFirst && !on }

/** The permissions with their state. [Screen.Permissions.first]: the page of the first start, with *Continue*. */
@Composable
fun PermissionsScreen(m: AppModel, s: Screen.Permissions, snack: @Composable () -> Unit = {}) =
    SettingsPage(m, if (s.first) "Before you start" else "Permissions", BACK_TO_SETTINGS, snack, back = !s.first) {
        Quiet(if (s.first) "TapKVM uses these permissions of Android. You can change them later in Settings." else "What Android allows TapKVM to do.")
        for ((p, on) in m.permits) if (p.atFirst || !s.first) PermitRow(p, on) { m.askPermit(p) }
        Quiet("Snapshots and recordings need no permission. TapKVM adds its own files to the gallery and cannot see your other photos and videos.")
        if (s.first) {
            Button(onClick = m::permissionsSeen, modifier = Modifier.align(Alignment.End).testTag("continue")) { Text("Continue") }
        } else {
            OutlinedButton(onClick = { m.androidSettings() }) { Text("Android settings") }
        }
    }

@Composable
private fun ColumnScope.Quiet(t: String) = Text(t, style = MaterialTheme.typography.bodyMedium, color = MaterialTheme.colorScheme.onSurfaceVariant)

@Composable
private fun PermitRow(p: Permit, on: Boolean, ask: () -> Unit) {
    ListItem(
        supportingContent = { Text(p.why) },
        trailingContent = {
            if (on) {
                Row(horizontalArrangement = Arrangement.spacedBy(6.dp), verticalAlignment = Alignment.CenterVertically) {
                    Icon(Icons.Outlined.CheckCircle, null, tint = MaterialTheme.colorScheme.primary)
                    Text("Allowed", maxLines = 1)
                }
            } else {
                FilledTonalButton(onClick = ask, modifier = Modifier.widthIn(min = 48.dp).testTag("allow-${p.name}")) { Text("Allow", maxLines = 1) }
            }
        },
    ) { Text(p.label) }
}

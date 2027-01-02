package org.tapkvm.android

import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.FlowRowScope
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.semantics.heading
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.draw.clip
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.fillMaxHeight
import androidx.compose.foundation.layout.IntrinsicSize
import androidx.compose.foundation.layout.BoxWithConstraints
import kotlin.math.roundToInt
import android.content.ClipData
import androidx.compose.foundation.text.selection.SelectionContainer
import androidx.compose.material.icons.outlined.ContentPaste
import androidx.compose.material.icons.outlined.FilterCenterFocus
import androidx.compose.material.icons.outlined.HighQuality
import androidx.compose.material.icons.outlined.Info
import androidx.compose.material.icons.outlined.Insights
import androidx.compose.material.icons.outlined.Mouse
import androidx.compose.material.icons.outlined.PlayArrow
import androidx.compose.material.icons.outlined.PowerSettingsNew
import androidx.compose.material.icons.outlined.Sync
import androidx.compose.material.icons.outlined.Wifi
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.ui.platform.ClipEntry
import androidx.compose.ui.platform.LocalClipboard
import androidx.compose.ui.platform.LocalContext
import kotlinx.coroutines.launch
import androidx.compose.material3.rememberSliderState
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.material3.Slider
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.selection.selectable
import androidx.compose.foundation.selection.selectableGroup
import androidx.compose.foundation.selection.toggleable
import androidx.compose.foundation.text.KeyboardActions
import androidx.compose.material.icons.outlined.AspectRatio
import androidx.compose.material.icons.outlined.Dns
import androidx.compose.material.icons.outlined.Fullscreen
import androidx.compose.material.icons.outlined.KeyboardCommandKey
import androidx.compose.material.icons.outlined.LockOpen
import androidx.compose.material.icons.outlined.FiberManualRecord
import androidx.compose.material.icons.outlined.PhotoCamera
import androidx.compose.material.icons.outlined.StopCircle
import androidx.compose.material.icons.outlined.QrCodeScanner
import androidx.compose.material.icons.outlined.Memory
import androidx.compose.material.icons.outlined.QueryStats
import androidx.compose.material.icons.outlined.Refresh
import androidx.compose.material.icons.outlined.TextFields
import androidx.compose.material.icons.outlined.TouchApp
import androidx.compose.material3.ListItemDefaults
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.ui.focus.FocusRequester
import androidx.compose.ui.focus.focusRequester
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.text.input.ImeAction
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ExperimentalLayoutApi
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.imePadding
import androidx.compose.foundation.layout.navigationBarsPadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.foundation.verticalScroll
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.automirrored.outlined.VolumeOff
import androidx.compose.material.icons.automirrored.outlined.VolumeUp
import androidx.compose.material.icons.outlined.Visibility
import androidx.compose.material.icons.outlined.VisibilityOff
import androidx.compose.material3.Button
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.ListItem
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.ModalBottomSheet
import androidx.compose.material3.OutlinedButton
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.RadioButton
import androidx.compose.material3.Surface
import androidx.compose.material3.Switch
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.material3.rememberModalBottomSheetState
import androidx.compose.runtime.Composable
import androidx.compose.foundation.selection.toggleable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.key
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.autofill.ContentType
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.contentType
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.semantics.stateDescription
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.input.KeyboardType
import androidx.compose.foundation.text.input.TextFieldState
import androidx.compose.foundation.text.input.TextObfuscationMode
import androidx.compose.foundation.text.input.clearText
import androidx.compose.foundation.text.input.rememberTextFieldState
import androidx.compose.material3.OutlinedSecureTextField
import androidx.compose.ui.unit.dp

/** The open sheet, drawn over the screen. Swiping it down or Back closes it. */
@Composable
fun SheetHost(m: AppModel, scanner: @Composable () -> Unit) {
    val s = m.sheet ?: return
    // A sheet that closes to the one before it (PageConfirm): that one comes up as a new sheet.
    var closed by remember { mutableIntStateOf(0) }
    key(closed) { OpenSheet(m, s, scanner) { closed++; m.closeSheet() } }
}

// The non-deprecated state needs a newer Material 3 than the BOM gives.
@Suppress("DEPRECATION")
@OptIn(ExperimentalMaterial3Api::class)
@Composable
private fun OpenSheet(m: AppModel, s: Sheet, scanner: @Composable () -> Unit, dismissed: () -> Unit) {
    ModalBottomSheet(onDismissRequest = dismissed, sheetState = rememberModalBottomSheetState(skipPartiallyExpanded = true)) {
        Column(
            Modifier.fillMaxWidth().imePadding().navigationBarsPadding().verticalScroll(rememberScrollState()).padding(horizontal = 20.dp, vertical = 8.dp),
            verticalArrangement = Arrangement.spacedBy(12.dp),
        ) {
            when (s) {
                is Sheet.Trust -> Trust(m, s)
                is Sheet.SignIn -> SignIn(m, s)
                is Sheet.Pair -> Pair(m, s)
                is Sheet.Edit -> Edit(m, s)
                is Sheet.Remove -> Remove(m, s)
                Sheet.Add -> Add(m)
                is Sheet.Page -> Page(m, s)
                is Sheet.PageConfirm -> PageConfirm(m, s)
                Sheet.Scan -> scanner()
                Sheet.DefaultBox -> DefaultBox(m)
                Sheet.More -> More(m)
                Sheet.Keys -> Keys(m)
                Sheet.TypeText -> TypeText(m)
                Sheet.PictureSize -> PictureSize(m)
                Sheet.VideoDecoding -> VideoDecoding(m)
                Sheet.Sound -> SoundOfBox(m)
                Sheet.ShareDiagnostics -> ShareDiagnostics(m)
                Sheet.StreamQuality -> StreamQuality(m)
                Sheet.MouseType -> MouseType(m)
                Sheet.Macros -> Macros(m)
                Sheet.Power -> Power(m)
                Sheet.Details -> Details(m)
                Sheet.Gestures -> Gestures(m)
                is Sheet.Ask -> Ask(m, s)
            }
        }
    }
}

@Composable
fun Title(t: String) = Text(t, style = MaterialTheme.typography.titleLarge)

@Composable
fun Small(t: String, error: Boolean = false) = Text(
    t,
    style = MaterialTheme.typography.bodyMedium,
    color = if (error) MaterialTheme.colorScheme.error else MaterialTheme.colorScheme.onSurfaceVariant,
)

/** The buttons of a sheet: with large text they wrap to the next row. */
@OptIn(ExperimentalLayoutApi::class)
@Composable
private fun Buttons(content: @Composable () -> Unit) {
    FlowRow(horizontalArrangement = Arrangement.spacedBy(8.dp), itemVerticalAlignment = Alignment.CenterVertically) { content() }
}

@Composable
private fun Fingerprint(fp: String) {
    Surface(color = MaterialTheme.colorScheme.surfaceContainer, shape = MaterialTheme.shapes.medium, modifier = Modifier.fillMaxWidth()) {
        Text(pretty(fp), fontFamily = FontFamily.Monospace, modifier = Modifier.padding(12.dp))
    }
}

@Composable
private fun Trust(m: AppModel, s: Sheet.Trust) {
    Title("Check the certificate")
    val r = s.contact
    when {
        r == null -> Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(12.dp)) {
            CircularProgressIndicator(Modifier.size(24.dp))
            Small("Contacting ${s.address}…")
        }
        r.isFailure -> {
            Small("Could not reach ${s.address}: ${r.exceptionOrNull()?.message}", error = true)
            OutlinedButton(onClick = m::closeSheet) { Text("Close") }
        }
        else -> {
            val c = r.getOrThrow()
            Text("${c.name} · protocol ${c.protocol}")
            Small("TapKVM boxes use their own certificate. Accept it only if it is the same as the one on the box's dashboard.")
            Fingerprint(c.fingerprint)
            if (c.reported.isNotEmpty()) {
                if (c.differs) {
                    Small("The box reports a different fingerprint. Something between this phone and the box answered. Do not accept.", error = true)
                } else {
                    Text("The box reports the same fingerprint.", color = if (MaterialTheme.colorScheme.background == Palette.dark.background) Palette.successDark else Palette.successLight)
                }
            }
            Buttons {
                Button(onClick = m::accept, enabled = !c.differs) { Text("Accept") }
                OutlinedButton(onClick = m::closeSheet) { Text("Reject") }
            }
        }
    }
}

/** A text field whose text shows only after a tap on the eye. Android's own secure
 * field: the keyboard learns nothing from it, and its text cannot be copied out. */
@Composable
fun SecretField(state: TextFieldState, label: String, password: Boolean, tag: String) {
    var shown by rememberSaveable { mutableStateOf(false) }
    OutlinedSecureTextField(
        state = state,
        label = { Text(label) },
        textObfuscationMode = if (shown) TextObfuscationMode.Visible else TextObfuscationMode.RevealLastTyped,
        keyboardOptions = KeyboardOptions(keyboardType = KeyboardType.Password, autoCorrectEnabled = false),
        trailingIcon = {
            IconButton(onClick = { shown = !shown }, modifier = Modifier.testTag("$tag-eye")) {
                Icon(if (shown) Icons.Outlined.VisibilityOff else Icons.Outlined.Visibility, if (shown) "Hide" else "Show")
            }
        },
        modifier = Modifier.fillMaxWidth().testTag(tag).semantics {
            if (password) contentType = ContentType.Password
            // TalkBack says whether the text shows.
            stateDescription = if (shown) "Text shown" else "Text hidden"
        },
    )
}

/** The first way to sign in: 6 digits from the admin page. The sixth digit sends them. */
@Composable
private fun PairingCode(m: AppModel, s: Sheet.SignIn, password: () -> Unit) {
    var code by remember(s.address) { mutableStateOf("") }
    val focus = remember { FocusRequester() }
    LaunchedEffect(Unit) { focus.requestFocus() }
    Small("The box makes the code: on its admin page, open Clients & users and select Pairing code. It is valid for 10 minutes.")
    OutlinedTextField(
        value = code,
        onValueChange = { new ->
            val digits = new.filter(Char::isDigit).take(6)
            val complete = digits.length == 6 && digits != code
            code = digits
            if (complete) m.pairCode(digits)
        },
        label = { Text("Pairing code (6 digits)") },
        singleLine = true,
        enabled = !s.busy,
        textStyle = MaterialTheme.typography.headlineMedium.copy(fontFamily = FontFamily.Monospace),
        keyboardOptions = KeyboardOptions(keyboardType = KeyboardType.NumberPassword, imeAction = ImeAction.Done),
        keyboardActions = KeyboardActions(onDone = { m.pairCode(code) }),
        modifier = Modifier.fillMaxWidth().focusRequester(focus).testTag("pairing-code"),
    )
    s.error?.let { Small(it, error = true) }
    Buttons {
        Button(onClick = { m.pairCode(code) }, enabled = !s.busy && code.length == 6) { Text(if (s.busy) "Signing in…" else "Sign in") }
        OutlinedButton(onClick = password, enabled = !s.busy, modifier = Modifier.testTag("with-password")) { Text("Use a password") }
        if (s.busy) CircularProgressIndicator(Modifier.size(24.dp))
    }
}

@Composable
private fun SignIn(m: AppModel, s: Sheet.SignIn) {
    var user by rememberSaveable(s.address) { mutableStateOf("") }
    // Not saveable: Android would write the password to its saved state.
    val password = remember { TextFieldState() }
    var code by remember(s.address) { mutableStateOf("") }
    var withPassword by rememberSaveable(s.address) { mutableStateOf(false) }
    Title("Sign in to ${s.name}")
    if (!withPassword) return PairingCode(m, s) { withPassword = true }
    Small("This phone does not keep the password. The box gives it a device token.")
    OutlinedTextField(
        value = user,
        onValueChange = { user = it },
        label = { Text("Username") },
        singleLine = true,
        keyboardOptions = KeyboardOptions(autoCorrectEnabled = false),
        modifier = Modifier.fillMaxWidth().testTag("user").semantics { contentType = ContentType.Username },
    )
    SecretField(password, "Password", true, "password")
    OutlinedTextField(
        value = code,
        onValueChange = { code = it.filter(Char::isDigit).take(8) },
        label = { Text("Authenticator code (if the account has one)") },
        singleLine = true,
        keyboardOptions = KeyboardOptions(keyboardType = KeyboardType.NumberPassword),
        modifier = Modifier.fillMaxWidth().semantics { contentType = ContentType.SmsOtpCode },
    )
    s.error?.let { Small(it, error = true) }
    Buttons {
        Button(onClick = { m.signIn(user, password.text.toString(), code) }, enabled = !s.busy && user.isNotBlank() && password.text.isNotEmpty()) {
            Text(if (s.busy) "Signing in…" else "Sign in")
        }
        OutlinedButton(onClick = m::closeSheet) { Text("Later") }
        TextButton(onClick = { withPassword = false }, enabled = !s.busy) { Text("Use a pairing code") }
        if (s.busy) CircularProgressIndicator(Modifier.size(24.dp))
    }
}

/** The admin page of a box (D185): open it, and the switch. */
@Composable
private fun Page(m: AppModel, s: Sheet.Page) {
    // The name: the box can get a new address while it is asked (D192).
    val b = m.boxes.find { it.address == s.address } ?: m.boxes.singleOrNull { it.name == s.name } ?: return
    val r = m.pages[s.address]
    val page = r?.getOrNull()
    Title("Admin page of ${s.name}")
    if (page != null && page.tunnel && page.canOpen) {
        ListItem(
            supportingContent = { Text(if (page.canChange) "Open the full admin page away from home, through the box's tunnel." else "Only an administrator can change this.") },
            trailingContent = { Switch(checked = page.remote, onCheckedChange = null, enabled = page.canChange && m.pageBusy == null) },
            // The whole row is the switch, so that TalkBack reads its name.
            modifier = Modifier.toggleable(page.remote, enabled = page.canChange && m.pageBusy == null, role = Role.Switch) { m.setPageRemote(b, it) }.testTag("page-remote-" + s.name),
            colors = ListItemDefaults.colors(containerColor = Color.Transparent),
        ) { Text("Admin page over the internet") }
    }
    pageText(r)?.let { Small(it) }
    s.error?.let { Small(it, error = true) }
    if (m.pageBusy != null && m.pageBusy != s.address) Small("Another box is still being asked…")
    Buttons {
        if (r?.isFailure == true) {
            Button(onClick = { m.pageOptions(b) }, modifier = Modifier.testTag("page-again-" + s.name)) { Text("Try again") }
        }
        if (page?.canOpen == true) {
            Button(onClick = { m.openPage(b) }, enabled = m.pageBusy == null, modifier = Modifier.testTag("page-open-" + s.name)) { Text("Open admin page") }
        }
        OutlinedButton(onClick = m::closeSheet) { Text("Close") }
        if (r == null || m.pageBusy == s.address) CircularProgressIndicator(Modifier.size(24.dp))
    }
}

/** What to say about a box's admin page, or null when the switch says it all. */
fun pageText(r: Result<PageStatus>?): String? {
    val s = r?.getOrElse { return it.message ?: "The box did not answer." } ?: return "Asking the box…"
    return when {
        !s.canOpen -> "Your account on this box cannot open the admin page."
        !s.tunnel -> "The box has no remote access: its admin page opens only on its own network."
        else -> null
    }
}

/** The box's check before its admin page opens from the internet, or the switch changes (D185). */
@Composable
private fun PageConfirm(m: AppModel, s: Sheet.PageConfirm) {
    val answer = remember { TextFieldState() }
    Title(
        when (s.ask) {
            PageAsk.Open -> "Open the admin page of ${s.name}"
            PageAsk.TurnOn -> "Turn on the admin page over the internet"
            PageAsk.TurnOff -> "Turn off the admin page over the internet"
        },
    )
    if (s.ask == PageAsk.TurnOn) {
        Small("Administrators can then open the full admin page from the internet with their signed-in TapKVM apps, also the terminal and the files. Use an authenticator on each administrator account.")
    }
    Small(if (s.code) "Enter the 6-digit code from your authenticator app." else "Enter your TapKVM password for this box.")
    SecretField(answer, if (s.code) "Authenticator code" else "Password", !s.code, "page-answer")
    s.error?.let { Small(it, error = true) }
    Buttons {
        Button(
            onClick = {
                m.confirmPage(answer.text.toString())
                answer.clearText()
            },
            enabled = !s.busy && answer.text.isNotBlank(),
            modifier = Modifier.testTag("page-continue"),
        ) { Text("Continue") }
        OutlinedButton(onClick = m::closeSheet) { Text("Cancel") }
        if (s.busy) CircularProgressIndicator(Modifier.size(24.dp))
    }
}

@Composable
private fun Pair(m: AppModel, s: Sheet.Pair) {
    Title("Pair with this box")
    Text("Address: ${s.link.host}")
    Text("Code: ${s.link.code.take(3)} ${s.link.code.drop(3)}", fontFamily = FontFamily.Monospace)
    Fingerprint(s.link.fingerprint)
    if (s.fromOtherApp) {
        // A link from another app or a web page can come from anyone (Android audit, D177).
        Small("Another app opened this pairing link. Pair only if the admin page of your box shows the same code now.", error = true)
    } else {
        Small("The code gives the certificate, so there is nothing to compare.")
    }
    Small("The box adds this phone as \u201c${m.deviceName}\u201d. No password is necessary, and the phone keeps none.")
    s.error?.let { Small(it, error = true) }
    Buttons {
        Button(onClick = m::pair, enabled = !s.busy) { Text(if (s.busy) "Pairing…" else "Pair") }
        OutlinedButton(onClick = m::closeSheet) { Text("Cancel") }
        if (s.busy) CircularProgressIndicator(Modifier.size(24.dp))
    }
}

@Composable
private fun Edit(m: AppModel, s: Sheet.Edit) {
    var name by rememberSaveable(s.address) { mutableStateOf(s.name) }
    val tunnel = rememberTextFieldState()
    Title("Edit ${s.name}")
    OutlinedTextField(value = name, onValueChange = { name = it.take(64) }, label = { Text("Name") }, singleLine = true, modifier = Modifier.fillMaxWidth())
    Small(
        "Internet address: only to use the box away from its network, through its Cloudflare tunnel. " +
            "Use the host name from its admin page (Settings, Network, Remote access). " +
            "The app tries the local network first, and uses the tunnel only when the box does not answer there.",
    )
    SecretField(
        tunnel,
        if (s.tunnel) "Saved. Type a new one to replace it." else "Internet address (optional)",
        false,
        "tunnel",
    )
    s.error?.let { Small(it, error = true) }
    Buttons {
        Button(onClick = { m.saveEdit(name, tunnel.text.toString()) }) { Text("Save") }
        OutlinedButton(onClick = m::closeSheet) { Text("Cancel") }
    }
    TextButton(onClick = m::askRemove) { Text("Remove this box", color = MaterialTheme.colorScheme.error) }
}

@Composable
private fun Remove(m: AppModel, s: Sheet.Remove) {
    Title("Remove ${s.name}?")
    Small(
        "This removes its address, certificate and sign-in from this phone. To connect again, add it and sign in again. " +
            "The box keeps this phone on its list until an admin removes it there.",
    )
    Buttons {
        Button(onClick = m::remove) { Text("Remove") }
        OutlinedButton(onClick = m::closeSheet) { Text("Cancel") }
    }
}

@Composable
private fun Toggle(icon: ImageVector, label: String, on: Boolean, enabled: Boolean = true, change: () -> Unit) {
    ListItem(
        leadingContent = { Icon(icon, null) },
        trailingContent = { Switch(checked = on, onCheckedChange = null, enabled = enabled) },
        colors = ListItemDefaults.colors(containerColor = Color.Transparent),
        modifier = Modifier.toggleable(value = on, enabled = enabled, role = Role.Switch, onValueChange = { change() }),
    ) { Text(label) }
}

@Composable
private fun MenuRow(icon: ImageVector?, label: String, detail: String? = null, click: () -> Unit) {
    ListItem(
        supportingContent = detail?.let { { Text(it) } },
        leadingContent = icon?.let { { Icon(it, null) } },
        colors = ListItemDefaults.colors(containerColor = Color.Transparent),
        modifier = Modifier.clickable(onClick = click),
    ) { Text(label) }
}

/** An action of the open box: a symbol with its name under it. `on`: a switch. */
private class Act(val icon: ImageVector, val label: String, val detail: String? = null, val on: Boolean? = null, val run: () -> Unit)

/** Actions as tiles, as many in a row as the width and the text size have room for. */
@Composable
private fun Tiles(acts: List<Act>) = BoxWithConstraints(Modifier.fillMaxWidth()) {
    val most = (maxWidth / (78.dp * LocalDensity.current.fontScale.coerceAtLeast(1f))).toInt().coerceIn(2, 8)
    // Not one tile alone in the last row.
    val row = if (most > 3 && acts.size % most == 1) (acts.size + 1) / 2 else most
    Column(verticalArrangement = Arrangement.spacedBy(8.dp)) {
        for (line in acts.chunked(row)) Row(Modifier.fillMaxWidth().height(IntrinsicSize.Max), horizontalArrangement = Arrangement.spacedBy(8.dp)) {
            for (a in line) Tile(a, Modifier.weight(1f).fillMaxHeight())
            repeat(row - line.size) { Spacer(Modifier.weight(1f)) }
        }
    }
}

@Composable
private fun Tile(a: Act, modifier: Modifier) {
    val colors = MaterialTheme.colorScheme
    val on = a.on == true
    Surface(modifier, shape = MaterialTheme.shapes.medium, color = if (on) colors.secondaryContainer else colors.surfaceContainerHighest) {
        val tap = a.on?.let { Modifier.toggleable(value = it, role = Role.Switch, onValueChange = { a.run() }) } ?: Modifier.clickable(onClick = a.run)
        Column(
            tap.heightIn(min = 64.dp).padding(horizontal = 4.dp, vertical = 6.dp),
            horizontalAlignment = Alignment.CenterHorizontally,
            verticalArrangement = Arrangement.spacedBy(4.dp),
        ) {
            Icon(a.icon, null, tint = if (on) colors.onSecondaryContainer else colors.onSurfaceVariant)
            Text(a.label, style = MaterialTheme.typography.labelMedium, textAlign = TextAlign.Center)
            a.detail?.let { Text(it, style = MaterialTheme.typography.labelMedium, color = colors.onSurfaceVariant) }
        }
    }
}

/** A setting of the open box and its value, on one line while both have room. */
@Composable
private fun FlowRowScope.ValueRow(icon: ImageVector, label: String, value: String, click: () -> Unit) {
    Row(
        Modifier.weight(1f).clip(MaterialTheme.shapes.small).clickable(onClick = click).heightIn(min = 48.dp).padding(horizontal = 4.dp, vertical = 4.dp),
        horizontalArrangement = Arrangement.spacedBy(16.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        Icon(icon, null, tint = MaterialTheme.colorScheme.onSurfaceVariant)
        FlowRow(Modifier.weight(1f), horizontalArrangement = Arrangement.SpaceBetween) {
            Text(label, Modifier.padding(end = 12.dp), style = MaterialTheme.typography.bodyLarge)
            Box(Modifier.align(Alignment.CenterVertically)) { Small(value) }
        }
    }
}

@Composable
private fun Group(name: String, content: @Composable () -> Unit) = Column(verticalArrangement = Arrangement.spacedBy(4.dp)) {
    Text(name, Modifier.semantics { heading() }, style = MaterialTheme.typography.labelLarge, color = MaterialTheme.colorScheme.primary)
    content()
}

/** The menu of the open box (D257): actions as tiles, settings as rows with their value. */
@Composable
internal fun More(m: AppModel) {
    val s = m.stream
    val clipboard = LocalClipboard.current
    val context = LocalContext.current
    val scope = rememberCoroutineScope()
    val typeClipboard: () -> Unit = {
        scope.launch {
            val text = clipboard.getClipEntry()?.clipData?.takeIf { it.itemCount > 0 }?.getItemAt(0)?.coerceToText(context)?.toString().orEmpty()
            if (text.isEmpty()) m.say("The clipboard of this phone has no text.") else m.sendText(text)
        }
    }
    Group("Control") { Tiles(buildList {
        add(Act(if (s.control) Icons.Outlined.LockOpen else Icons.Outlined.TouchApp, if (s.control) "Release control" else takeLabel(s)) { m.toggleControl() })
        add(Act(Icons.Outlined.KeyboardCommandKey, "Send keys") { m.open(Sheet.Keys) })
        add(Act(Icons.Outlined.TextFields, "Type text") { m.open(Sheet.TypeText) })
        add(Act(Icons.Outlined.ContentPaste, "Type the clipboard", run = typeClipboard))
        if (s.macros.isNotEmpty()) add(Act(Icons.Outlined.PlayArrow, "Macros") { m.open(Sheet.Macros) })
        if (s.control && s.relative) add(Act(Icons.Outlined.FilterCenterFocus, "Reset the pointer position") { m.rehome() })
        add(Act(Icons.Outlined.TouchApp, "Gestures") { m.open(Sheet.Gestures) })
        add(Act(Icons.Outlined.PowerSettingsNew, "Power") { m.open(Sheet.Power) })
    }) }
    val time = s.recording
    Group("Picture and connection") { Tiles(listOf(
        Act(Icons.Outlined.PhotoCamera, "Save snapshot") { m.snapshot() },
        Act(if (time == null) Icons.Outlined.FiberManualRecord else Icons.Outlined.StopCircle, if (time == null) "Start recording" else "Stop recording", time?.let(::clock)) { m.toggleRecording() },
        Act(Icons.Outlined.Refresh, "Refresh the picture") { m.newPicture() },
        Act(Icons.Outlined.Fullscreen, "Full screen", on = m.fullScreen) { m.toggleFullScreen() },
        Act(Icons.Outlined.QueryStats, "Statistics", on = m.statistics) { m.toggleStatistics() },
        Act(Icons.Outlined.Info, "Connection details") { m.open(Sheet.Details) },
        Act(Icons.Outlined.Sync, "Reconnect") { m.reconnect() },
    )) }
    // Two columns in a wide sheet: a phone held wide has little height.
    Group("Settings of this box") { BoxWithConstraints(Modifier.fillMaxWidth()) { FlowRow(maxItemsInEachRow = if (maxWidth >= 520.dp * LocalDensity.current.fontScale) 2 else 1, horizontalArrangement = Arrangement.spacedBy(24.dp)) {
        ValueRow(Icons.Outlined.AspectRatio, "Picture size", m.fit.label) { m.open(Sheet.PictureSize) }
        ValueRow(Icons.Outlined.HighQuality, "Stream quality", s.quality?.let { if (it.auto) "Automatic" else it.levels.getOrNull(it.level) } ?: "Chosen by the box") { m.open(Sheet.StreamQuality) }
        ValueRow(Icons.Outlined.Memory, "Video decoding", m.decoding.label) { m.open(Sheet.VideoDecoding) }
        ValueRow(speaker(m.muted), "Sound", soundLine(m)) { m.open(Sheet.Sound) }
        ValueRow(Icons.Outlined.Mouse, "Mouse type", if (s.relative) "Relative" else "Absolute") { m.open(Sheet.MouseType) }
        ValueRow(Icons.Outlined.Insights, "Share diagnostics", if (m.shareDetails) "On" else "Off") { m.open(Sheet.ShareDiagnostics) }
        Spacer(Modifier.weight(1f))
    } } }
}

/** The button that takes control, also from someone else. */
fun takeLabel(s: StreamInfo): String = if (s.controller.isEmpty()) "Take control" else "Take over from ${s.controller}"

/** What the box sends to everyone who watches (D125). */
@Composable
private fun StreamQuality(m: AppModel) {
    val q = m.stream.quality
    Title("Stream quality")
    Small(
        when {
            q == null -> "The box chooses it."
            q.may -> "For everyone watching this box. The size of the HDMI signal itself is set on the source."
            else -> "Your account may not change it (it needs the permission to change settings)."
        },
    )
    if (q == null) return
    val now = q.levels.getOrNull(q.level)
    Choice(listOf<Int?>(null) + q.levels.indices, if (q.auto) null else q.level, { i ->
        if (i != null) q.levels[i] else if (q.auto && now != null) "Automatic (now $now)" else "Automatic"
    }, m::chooseQuality, enabled = q.may)
}

/** The mouse that the box presents to the source (D125). */
@Composable
private fun MouseType(m: AppModel) {
    val may = m.stream.control && m.stream.mayMouse
    Title("Mouse type")
    Small(
        when {
            may -> "Changes the box for everyone. The source sees the mouse unplugged and plugged in again."
            !m.stream.control -> "Take control first to change it."
            else -> "Your account may not change it."
        },
    )
    Choice(listOf(false, true), m.stream.relative, { if (it) "Relative (like a plugged-in mouse, for almost any source)" else "Absolute (lands where you point, best for a computer)" }, m::askMouseType, enabled = may)
    if (!m.stream.relative) return
    Toggle(Icons.Outlined.Mouse, "Capture the mouse", m.captureMouse) { m.chooseCapture(!m.captureMouse) }
    Small("For a real mouse on this device. Turn it off if you use this device over VNC or another remote desktop.")
}

@Composable
private fun Macros(m: AppModel) {
    Title("Macros")
    m.stream.macros.forEach { name -> MenuRow(null, name) { m.playMacro(name) } }
}

@Composable
private fun Power(m: AppModel) {
    Title("Power")
    MenuRow(Icons.Outlined.Wifi, "Wake over the network", "Starts a computer with Wake-on-LAN") { m.wake() }
    MenuRow(Icons.Outlined.PowerSettingsNew, "Press the power button…", "The button must be wired to the box") { m.askPowerButton() }
}

/** The names and values of the desktop client. The fingerprint can be copied. */
@Composable
private fun Details(m: AppModel) {
    val rows = remember { m.details() }
    val clipboard = LocalClipboard.current
    val scope = rememberCoroutineScope()
    Title("Connection details")
    SelectionContainer {
        Column(verticalArrangement = Arrangement.spacedBy(8.dp)) {
            for ((name, value) in rows) {
                Column(Modifier.fillMaxWidth().padding(horizontal = 16.dp)) {
                    Text(name, style = MaterialTheme.typography.labelMedium, color = MaterialTheme.colorScheme.onSurfaceVariant)
                    if (name == "Certificate") Fingerprint(value) else Text(value, style = MaterialTheme.typography.bodyMedium)
                }
            }
        }
    }
    val fp = rows.firstOrNull { it.first == "Certificate" }?.second
    if (fp != null) {
        Small("The fingerprint of the certificate must match the one on the dashboard of the box.")
        Buttons { OutlinedButton(onClick = { scope.launch { clipboard.setClipEntry(ClipEntry(ClipData.newPlainText("Fingerprint", pretty(fp)))) } }) { Text("Copy fingerprint") } }
    }
}

/** What the fingers do on the picture ([TouchMouse]). */
@Composable
private fun Gestures(m: AppModel) {
    Title("Gestures")
    Small("While you control the source:")
    val rows = listOf("Tap" to "Click", "Double tap" to "Double click", "Long press, or tap with two fingers" to "Right click", "Tap with three fingers" to "Middle click", "Move two fingers up or down" to "Turn the wheel") +
        if (m.stream.relative) listOf("Move one finger" to "Move the pointer, as on a touchpad", "Tap, then touch again and move" to "Drag", "Long press, then move" to "Drag") else listOf("Move one finger" to "Drag")
    Column {
        for ((what, does) in rows) ListItem(supportingContent = { Text(does) }, colors = ListItemDefaults.colors(containerColor = Color.Transparent)) { Text(what) }
    }
    Small("While you watch, a double tap turns full screen on or off.")
}

@Composable
private fun Ask(m: AppModel, s: Sheet.Ask) {
    Title(s.title)
    Small(s.text)
    Buttons {
        Button(onClick = m::confirmed, modifier = Modifier.testTag("confirm")) { Text(s.ok) }
        OutlinedButton(onClick = m::closeSheet) { Text("Cancel") }
    }
}

@Composable
private fun PictureSize(m: AppModel) {
    Title("Picture size")
    Choice(Fit.entries, m.fit, { it.label }, m::chooseFit)
}

@Composable
private fun DefaultBox(m: AppModel) {
    Title("Default box")
    Small("This box opens in full screen when TapKVM starts. The app only shows it: tap Take control to use its keyboard and mouse.")
    Choice(listOf<SavedBox?>(null) + m.boxes, m.defaultBox, { it?.name ?: "None" }, m::chooseDefault)
}

@Composable
private fun VideoDecoding(m: AppModel) {
    Title("Video decoding")
    Small(m.decodingHint)
    Choice(Decoding.entries, m.decoding, { it.label }, m::chooseDecoding)
    inUse(m.stream)?.let { Small(it) }
}

/** The speaker, with or without the line through it. */
fun speaker(muted: Boolean): ImageVector = if (muted) Icons.AutoMirrored.Outlined.VolumeOff else Icons.AutoMirrored.Outlined.VolumeUp

/** The sound of the open box in a few words. */
fun soundLine(m: AppModel): String = when {
    !m.stream.sound -> "This box sends no sound"
    m.muted -> "Muted"
    else -> "Volume ${m.volume} %"
}

/** Volume and mute of the open box. They work only while the box sends sound, as in the desktop client. */
@Composable
private fun SoundOfBox(m: AppModel) {
    val works = m.stream.sound
    val shown = if (m.muted) 0 else m.volume
    val slider = rememberSliderState(shown.toFloat(), 0, 0f..100f)
    // The mute switch moves the slider too.
    LaunchedEffect(shown) { if (slider.value.roundToInt() != shown) slider.value = shown.toFloat() }
    Title("Sound")
    Small(if (works) "For ${(m.screen as? Screen.Viewer)?.name ?: "this box"} only. The volume keys of the phone change the volume of all apps." else "This box sends no sound.")
    Row(Modifier.fillMaxWidth().padding(horizontal = 16.dp), horizontalArrangement = Arrangement.spacedBy(12.dp), verticalAlignment = Alignment.CenterVertically) {
        Slider(
            state = slider,
            onValueChange = {
                slider.value = it
                m.changeVolume(it.roundToInt(), false)
            },
            onValueChangeFinished = { m.changeVolume(m.volume, true) },
            enabled = works,
            modifier = Modifier.weight(1f).testTag("volume").semantics { contentDescription = "Volume" },
        )
        Text("$shown %", style = MaterialTheme.typography.bodyMedium)
    }
    Toggle(speaker(true), "Mute", m.muted, works) { m.toggleMute() }
}

/** What the box gets then: each part of `Decoding::about` in the engine (D259), and how long it keeps it (D263). */
const val SHARED_DETAILS =
    "An admin of this box can then see the version of this app, the system, the model and the chip. They also see what decodes the video, and what the video hardware can do. " +
        "The app also sends numbers about the stream, such as its speed and lost pictures. It sends no picture, no names, no addresses and no files. " +
        "The box keeps the last 10 connections of this device, for 30 days at most. If you turn this off while you are connected, the box deletes them."

@Composable
private fun ShareDiagnostics(m: AppModel) {
    Title("Share diagnostics")
    Toggle(Icons.Outlined.Insights, "Share with this box", m.shareDetails) { m.chooseShareDetails(!m.shareDetails) }
    Small(SHARED_DETAILS)
}

/** One of [all], as radio buttons. */
@Composable
private fun <T> Choice(all: List<T>, now: T, label: (T) -> String, choose: (T) -> Unit, enabled: Boolean = true) {
    Column(Modifier.selectableGroup()) {
        all.forEach { c ->
            ListItem(
                leadingContent = { RadioButton(selected = now == c, onClick = null, enabled = enabled) },
                colors = ListItemDefaults.colors(containerColor = Color.Transparent),
                modifier = Modifier.selectable(selected = now == c, enabled = enabled, role = Role.RadioButton, onClick = { choose(c) }),
            ) { Text(label(c)) }
        }
    }
}

@Composable
private fun Keys(m: AppModel) {
    Title("Send keys")
    m.specialKeys().forEachIndexed { i, label -> MenuRow(null, label) { m.sendSpecial(i) } }
}

@Composable
private fun Add(m: AppModel) {
    var address by rememberSaveable { mutableStateOf("") }
    val focus = remember { FocusRequester() }
    Title("Add a box")
    Small("Type the box's address on this network. You check its certificate next.")
    OutlinedTextField(
        value = address,
        onValueChange = { address = it },
        label = { Text("Address") },
        placeholder = { Text("tapkvm.lan or 192.0.2.10") },
        leadingIcon = { Icon(Icons.Outlined.Dns, null) },
        singleLine = true,
        keyboardOptions = KeyboardOptions(keyboardType = KeyboardType.Uri, imeAction = ImeAction.Go, autoCorrectEnabled = false),
        keyboardActions = KeyboardActions(onGo = { m.add(address) }),
        modifier = Modifier.fillMaxWidth().focusRequester(focus).testTag("address"),
    )
    LaunchedEffect(Unit) { focus.requestFocus() }
    Buttons {
        Button(onClick = { m.add(address) }, enabled = address.isNotBlank()) { Text("Next") }
        TextButton(onClick = m::scan) {
            Icon(Icons.Outlined.QrCodeScanner, null, Modifier.size(18.dp))
            Spacer(Modifier.size(8.dp))
            Text("Scan code instead")
        }
    }
}

@Composable
private fun TypeText(m: AppModel) {
    val t = rememberTextFieldState()
    Title("Type text on the source")
    Small("The box types it key by key, in the source's keyboard layout.")
    SecretField(t, "Text or password", false, "typetext")
    Buttons {
        Button(onClick = { m.sendText(t.text.toString()); t.clearText() }, enabled = t.text.isNotEmpty()) { Text("Send") }
        OutlinedButton(onClick = m::closeSheet) { Text("Cancel") }
    }
}

package org.tapkvm.android

import kotlin.math.roundToInt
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
                Sheet.More -> More(m)
                Sheet.Keys -> Keys(m)
                Sheet.TypeText -> TypeText(m)
                Sheet.PictureSize -> PictureSize(m)
                Sheet.VideoDecoding -> VideoDecoding(m)
                Sheet.Sound -> SoundOfBox(m)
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

@Composable
private fun SignIn(m: AppModel, s: Sheet.SignIn) {
    var user by rememberSaveable(s.address) { mutableStateOf("") }
    // Not saveable: Android would write the password to its saved state.
    val password = remember { TextFieldState() }
    var code by remember(s.address) { mutableStateOf("") }
    Title("Sign in to ${s.name}")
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
        Small("This code comes from another app. Pair only if your box's admin page shows this code now.", error = true)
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

@Composable
private fun More(m: AppModel) {
    Title("More")
    MenuRow(if (m.stream.control) Icons.Outlined.LockOpen else Icons.Outlined.TouchApp, if (m.stream.control) "Release control" else "Take control") { m.toggleControl() }
    MenuRow(Icons.Outlined.KeyboardCommandKey, "Send keys", "Ctrl+Alt+Del and other combinations") { m.open(Sheet.Keys) }
    MenuRow(Icons.Outlined.TextFields, "Type text", "The box types it on the source") { m.open(Sheet.TypeText) }
    MenuRow(Icons.Outlined.AspectRatio, "Picture size", m.fit.label) { m.open(Sheet.PictureSize) }
    MenuRow(Icons.Outlined.Memory, "Video decoding", m.decoding.label) { m.open(Sheet.VideoDecoding) }
    MenuRow(Icons.Outlined.Refresh, "Refresh the picture") { m.newPicture() }
    MenuRow(Icons.Outlined.PhotoCamera, "Save snapshot", "Saved in $PICTURES") { m.snapshot() }
    val time = m.stream.recording
    MenuRow(if (time == null) Icons.Outlined.FiberManualRecord else Icons.Outlined.StopCircle, if (time == null) "Start recording" else "Stop recording", if (time == null) "Picture and sound, saved in $MOVIES" else clock(time)) { m.toggleRecording() }
    MenuRow(speaker(m.muted), "Sound", soundLine(m)) { m.open(Sheet.Sound) }
    Toggle(Icons.Outlined.Fullscreen, "Full screen", m.fullScreen) { m.toggleFullScreen() }
    Toggle(Icons.Outlined.QueryStats, "Statistics", m.statistics) { m.toggleStatistics() }
}

@Composable
private fun PictureSize(m: AppModel) {
    Title("Picture size")
    Choice(Fit.entries, m.fit, { it.label }, m::chooseFit)
}

@Composable
private fun VideoDecoding(m: AppModel) {
    Title("Video decoding")
    Small(m.decodingHint)
    Choice(Decoding.entries, m.decoding, { it.label }, m::chooseDecoding)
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

/** One of [all], as radio buttons. */
@Composable
private fun <T> Choice(all: List<T>, now: T, label: (T) -> String, choose: (T) -> Unit) {
    Column(Modifier.selectableGroup()) {
        all.forEach { c ->
            ListItem(
                leadingContent = { RadioButton(selected = now == c, onClick = null) },
                colors = ListItemDefaults.colors(containerColor = Color.Transparent),
                modifier = Modifier.selectable(selected = now == c, role = Role.RadioButton, onClick = { choose(c) }),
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

package org.tapkvm.android

import android.view.View
import androidx.compose.runtime.DisposableEffect
import androidx.compose.foundation.text.input.rememberTextFieldState
import androidx.compose.foundation.text.input.clearText
import androidx.compose.foundation.text.input.TextFieldLineLimits
import androidx.compose.foundation.text.input.TextFieldState
import android.view.Surface
import android.view.inputmethod.EditorInfo
import android.view.inputmethod.InputConnection
import androidx.compose.ui.ExperimentalComposeUiApi
import androidx.compose.ui.platform.InterceptPlatformTextInput
import androidx.compose.ui.platform.PlatformTextInputMethodRequest
import androidx.compose.animation.AnimatedVisibility
import androidx.compose.animation.fadeIn
import androidx.compose.animation.fadeOut
import androidx.compose.animation.slideInVertically
import androidx.compose.animation.slideOutVertically
import androidx.compose.foundation.layout.ime
import androidx.compose.foundation.layout.width
import androidx.compose.material.icons.outlined.FullscreenExit
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.key
import androidx.compose.ui.focus.FocusRequester
import androidx.compose.ui.focus.focusRequester
import androidx.compose.ui.platform.LocalSoftwareKeyboardController
import kotlinx.coroutines.delay
import android.view.SurfaceHolder
import android.view.SurfaceView
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.gestures.detectTapGestures
import androidx.compose.foundation.horizontalScroll
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.windowInsetsPadding
import androidx.compose.foundation.layout.safeDrawing
import androidx.compose.foundation.layout.only
import androidx.compose.foundation.layout.WindowInsetsSides
import androidx.compose.foundation.layout.BoxScope
import androidx.compose.foundation.layout.BoxWithConstraints
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.imePadding
import androidx.compose.foundation.layout.navigationBarsPadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.requiredSize
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.outlined.Keyboard
import androidx.compose.material.icons.outlined.FiberManualRecord
import androidx.compose.material.icons.outlined.MoreVert
import androidx.compose.material.icons.outlined.PhotoCamera
import androidx.compose.material.icons.outlined.StopCircle
import androidx.compose.material3.Button
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.FilterChip
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.Scaffold
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.foundation.verticalScroll
import androidx.compose.ui.platform.LocalLayoutDirection
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clipToBounds
import androidx.compose.ui.hapticfeedback.HapticFeedbackType
import androidx.compose.ui.platform.LocalHapticFeedback
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.input.ImeAction
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import androidx.compose.ui.viewinterop.AndroidView
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.WindowInsets
import androidx.compose.foundation.layout.statusBarsPadding
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.widthIn
import androidx.compose.ui.semantics.paneTitle
import androidx.compose.ui.semantics.semantics
import androidx.compose.material.icons.filled.Keyboard
import androidx.compose.material.icons.outlined.Fullscreen
import androidx.compose.material.icons.outlined.LockOpen
import androidx.compose.material.icons.outlined.TouchApp
import androidx.compose.material3.AssistChip
import androidx.compose.material3.FilledTonalButton
import androidx.compose.material3.OutlinedButton
import androidx.compose.material3.IconToggleButton
import androidx.compose.material3.TopAppBarDefaults
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.ui.text.style.TextOverflow

/** The keys a phone keyboard has none of: label, key code, sticky (a modifier held for the next key). */
val BAR_KEYS = listOf(
    Triple("Esc", "Escape", false),
    Triple("Enter", "Enter", false),
    Triple("Tab", "Tab", false),
    Triple("⌫", "Backspace", false),
    Triple("Ctrl", "ControlLeft", true),
    Triple("Alt", "AltLeft", true),
    Triple("Shift", "ShiftLeft", true),
    Triple("Win", "MetaLeft", true),
    Triple("←", "ArrowLeft", false),
    Triple("↑", "ArrowUp", false),
    Triple("↓", "ArrowDown", false),
    Triple("→", "ArrowRight", false),
    Triple("Del", "Delete", false),
    Triple("F1", "F1", false),
    Triple("F2", "F2", false),
    Triple("F5", "F5", false),
    Triple("F12", "F12", false),
)

/** The keyboard bar in two rows: the typing field, then the keys (dp). */
const val KEYBOARD_BAR_DP = 2 * 56f + 20f

/** The least picture height worth keeping two rows for (dp). */
const val MIN_PICTURE_DP = 120f

/**
 * Whether the keyboard bar puts the typing field and the keys in one row: when the room
 * left above the phone's keyboard (dp, the picture and the bars together) is small, as in
 * landscape. Lost in the rewrite in Compose (D166), back in D177.
 */
fun keyboardBarOneRow(roomDp: Float): Boolean = roomDp < KEYBOARD_BAR_DP + MIN_PICTURE_DP

/**
 * Whether the card of a restart has room beside the keys: dp above the phone's keyboard. In full
 * screen, the keys and the dock float over the picture and take more of it. Only the person in
 * control types, and the box does not restart then (D197): so the keys go first, and the top
 * bar says it.
 */
fun restartCardFits(roomDp: Float, keyboard: Boolean, fullScreen: Boolean): Boolean = !keyboard || roomDp >= if (fullScreen) 400f else 300f

/** Whether *Postpone* goes under the text of the card: beside it, a large text has too little width. */
fun restartCardStacked(widthDp: Float, fontScale: Float, low: Boolean): Boolean = !low && widthDp / fontScale < 300f

@OptIn(ExperimentalMaterial3Api::class)
@Composable
fun ViewerScreen(m: AppModel, v: Screen.Viewer, surface: (Surface?) -> Unit, snack: @Composable () -> Unit) {
    var keyboard by rememberSaveable { mutableStateOf(false) }
    BoxWithConstraints(Modifier.fillMaxSize()) {
        // Landscape and wide windows: the picture takes the whole height, the bars float over it.
        val wide = maxWidth > maxHeight
        val sides = WindowInsets.safeDrawing.only(WindowInsetsSides.Horizontal)
        val bars = !m.fullScreen
        // The room above the phone's keyboard: little in landscape, so the keyboard bar takes one row.
        val density = LocalDensity.current
        val ime = with(density) { WindowInsets.ime.getBottom(density).toDp() }
        val oneRow = keyboardBarOneRow((maxHeight - ime).value)
        val restart = m.stream.restart?.takeIf { restartCardFits((maxHeight - ime).value, keyboard, m.fullScreen) }
        // No room for the card: the bar says it.
        val inBar = if (restart == null) m.stream.restart?.text else null
        val low = maxHeight < LOW_WINDOW
        val stacked = restartCardStacked(maxWidth.value, density.fontScale, low)
        LaunchedEffect(m.dock, m.dockTouches, m.sheet, m.stream.control, m.statistics) {
            if (m.dock) {
                delay(DOCK_SHOWN_MS)
                m.hideDock()
            }
        }
        Scaffold(
            topBar = {
                if (bars && !wide) ViewerBar(m, v, keyboard, inBar) { keyboard = !keyboard }
            },
            snackbarHost = snack,
            containerColor = if (wide) Color.Black else MaterialTheme.colorScheme.background,
        ) { pad ->
            Column(Modifier.padding(if (wide) PaddingValues(0.dp) else pad).fillMaxSize().imePadding()) {
                Box(Modifier.weight(1f).fillMaxWidth()) {
                    Picture(m, surface, Modifier.fillMaxSize())
                    Column(Modifier.fillMaxSize()) {
                        if (bars && wide) {
                            Surface(color = Color.Black.copy(alpha = 0.55f), contentColor = OnPicture, modifier = Modifier.fillMaxWidth().statusBarsPadding()) {
                                // The navigation bar and the camera cutout are at the sides in landscape.
                                Box(Modifier.windowInsetsPadding(sides)) { ViewerBar(m, v, keyboard, inBar, overlay = true) { keyboard = !keyboard } }
                            }
                        }
                        // Under the bar and above the message: it covers no control. In full screen
                        // no bar is above it, so it keeps clear of the camera itself.
                        restart?.let {
                            val clear = WindowInsets.safeDrawing.only(if (bars) WindowInsetsSides.Horizontal else WindowInsetsSides.Horizontal + WindowInsetsSides.Top)
                            RestartCard(it, m::postponeRestart, !low, stacked, Modifier.align(Alignment.CenterHorizontally).windowInsetsPadding(clear))
                        }
                        Messages(m, Modifier.weight(1f).fillMaxWidth())
                        // Full screen: the keys stay, so the message is above them.
                        if (!bars && keyboard) {
                            Column(Modifier.align(Alignment.CenterHorizontally).windowInsetsPadding(sides).padding(12.dp), verticalArrangement = Arrangement.spacedBy(8.dp)) {
                                KeyboardBar(m, oneRow)
                                FloatingDock(m, true) { keyboard = false }
                            }
                        }
                    }
                    // The dock hides after a few seconds: it floats, so that the message does not move with it.
                    if (!bars && !keyboard) {
                        Box(Modifier.align(Alignment.BottomCenter).windowInsetsPadding(sides).padding(12.dp)) { FloatingDock(m, false) { keyboard = true } }
                    }
                }
                if (bars) {
                    Column(if (wide) Modifier.windowInsetsPadding(sides) else Modifier) {
                        ControlDock(m)
                        if (keyboard) KeyboardBar(m, oneRow)
                    }
                }
                Box(Modifier.navigationBarsPadding())
            }
        }
    }
}

@Composable
private fun FloatingDock(m: AppModel, keyboard: Boolean, toggleKeyboard: () -> Unit) {
    AnimatedVisibility(m.dock, enter = fadeIn() + slideInVertically { it }, exit = fadeOut() + slideOutVertically { it }) {
        FullScreenDock(m, keyboard, toggleKeyboard)
    }
}

@OptIn(ExperimentalMaterial3Api::class)
@Composable
private fun ViewerBar(m: AppModel, v: Screen.Viewer, keyboard: Boolean, restart: String?, overlay: Boolean = false, toggleKeyboard: () -> Unit) {
    val colors = if (overlay) {
        TopAppBarDefaults.topAppBarColors(
            containerColor = Color.Transparent,
            titleContentColor = OnPicture,
            subtitleContentColor = OnPicture.copy(alpha = 0.8f),
            navigationIconContentColor = OnPicture,
            actionIconContentColor = OnPicture,
        )
    } else {
        TopAppBarDefaults.topAppBarColors()
    }
    val state = restart ?: listOf(m.stream.state, m.stream.route).filter { it.isNotEmpty() }.joinToString(" · ")
    TopBar(
        v.name,
        line2 = state,
        oneRow = overlay,
        back = { m.back() },
        backLabel = "Back to boxes",
        colors = colors,
        insets = if (overlay) WindowInsets(0) else TopAppBarDefaults.windowInsets,
        actions = {
            // An upright window has no room for a fourth button: there it is in More.
            if (overlay) MuteButton(m)
            IconToggleButton(checked = keyboard, onCheckedChange = { toggleKeyboard() }, modifier = Modifier.testTag("keyboard-toggle")) {
                Icon(if (keyboard) Icons.Filled.Keyboard else Icons.Outlined.Keyboard, if (keyboard) "Hide keys" else "Show keys")
            }
            IconButton(onClick = m::toggleFullScreen) { Icon(Icons.Outlined.Fullscreen, "Full screen") }
            IconButton(onClick = { m.open(Sheet.More) }) { Icon(Icons.Outlined.MoreVert, "More") }
        },
    )
}

/** Mutes the box. Not shown while the box sends no sound. */
@Composable
private fun MuteButton(m: AppModel) {
    if (!m.stream.sound) return
    IconButton(onClick = {
        m.touchDock()
        m.toggleMute()
    }, modifier = Modifier.testTag("mute")) { Icon(speaker(m.muted), if (m.muted) "Unmute" else "Mute") }
}

/** Take or release the keyboard and mouse, with what the box said. */
@Composable
private fun ControlDock(m: AppModel) {
    Surface(color = MaterialTheme.colorScheme.surfaceContainer) {
        Row(
            Modifier.fillMaxWidth().padding(horizontal = 16.dp, vertical = 8.dp),
            horizontalArrangement = Arrangement.spacedBy(12.dp),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            if (m.stream.control) {
                FilledTonalButton(onClick = m::toggleControl, modifier = Modifier.testTag("control")) {
                    Icon(Icons.Outlined.LockOpen, null, Modifier.size(18.dp))
                    Spacer(Modifier.size(8.dp))
                    Text("Release")
                }
            } else {
                Button(onClick = m::toggleControl, enabled = m.stream.keyboard, modifier = Modifier.testTag("control")) {
                    Icon(Icons.Outlined.TouchApp, null, Modifier.size(18.dp))
                    Spacer(Modifier.size(8.dp))
                    Text(takeLabel(m.stream), maxLines = 1, overflow = TextOverflow.Ellipsis)
                }
            }
            Text(
                when {
                    m.stream.control -> "You control the keyboard and mouse."
                    m.stream.note.isNotEmpty() -> m.stream.note
                    else -> "You watch. Take control to use the keyboard and mouse."
                },
                style = MaterialTheme.typography.bodySmall,
                color = MaterialTheme.colorScheme.onSurfaceVariant,
                maxLines = 2,
                overflow = TextOverflow.Ellipsis,
                modifier = Modifier.weight(1f),
            )
        }
    }
}

/** The text over the picture, in the part that no bar covers: the statistics in the corner, a message in the middle. */
@Composable
private fun Messages(m: AppModel, modifier: Modifier) {
    // The same room at both sides, so that the camera at one side does not move the middle.
    val density = LocalDensity.current
    val direction = LocalLayoutDirection.current
    val safe = WindowInsets.safeDrawing
    val side = with(density) { maxOf(safe.getLeft(this, direction), safe.getRight(this, direction)).toDp() }
    Column(modifier.padding(horizontal = side)) {
        m.stream.recording?.let { Recording(it, Modifier.align(Alignment.End)) }
        Box(Modifier.weight(1f).fillMaxWidth()) { MessagesInTheMiddle(m) }
    }
}

/** The time of the recording. It takes no touches: *More* stops it. */
@Composable
private fun Recording(seconds: Int, modifier: Modifier) {
    Row(
        modifier.padding(8.dp).background(Color.Black.copy(alpha = 0.66f), MaterialTheme.shapes.small).padding(horizontal = 8.dp, vertical = 4.dp)
            .testTag("recording"),
        horizontalArrangement = Arrangement.spacedBy(6.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        Box(Modifier.size(10.dp).background(Color(0xFFE53935), CircleShape))
        Text("Recording ${clock(seconds)}", color = OnPicture, style = MaterialTheme.typography.bodySmall)
    }
}

@Composable
private fun BoxScope.MessagesInTheMiddle(m: AppModel) {
    textOverPicture(m.stream, m.statistics)?.let { text ->
        Text(
            text,
            color = OnPicture,
            fontFamily = if (m.statistics) FontFamily.Monospace else FontFamily.Default,
            style = if (m.statistics) MaterialTheme.typography.bodySmall else MaterialTheme.typography.bodyMedium,
            textAlign = if (m.statistics) TextAlign.Start else TextAlign.Center,
            modifier = Modifier.align(if (m.statistics) Alignment.TopStart else Alignment.Center)
                .padding(horizontal = if (m.statistics) 8.dp else 16.dp, vertical = 8.dp)
                .widthIn(max = MESSAGE_WIDTH)
                .background(Color.Black.copy(alpha = 0.66f), MaterialTheme.shapes.small)
                .verticalScroll(rememberScrollState())
                .padding(8.dp),
        )
    }
    if (m.stream.ended != null) Ended(m, Modifier.align(Alignment.Center))
}

/** The widest a message over the picture gets. */
private val MESSAGE_WIDTH = 420.dp

/** Under this height, the card of a restart leaves out the reason. */
private val LOW_WINDOW = 480.dp

/** The box restarts soon, after system updates (D198). The rest of the screen works as before. */
@Composable
private fun RestartCard(r: Restart, postpone: () -> Unit, reason: Boolean, stacked: Boolean, modifier: Modifier) {
    Surface(
        shape = MaterialTheme.shapes.medium,
        color = MaterialTheme.colorScheme.surfaceContainerHigh,
        tonalElevation = 3.dp,
        // TalkBack says it once, and not again with each second.
        modifier = modifier.padding(horizontal = 16.dp, vertical = 8.dp).widthIn(max = MESSAGE_WIDTH).semantics { paneTitle = "The box restarts soon" }.testTag("restart"),
    ) {
        val words: @Composable (Modifier) -> Unit = { mod ->
            Column(mod) {
                Text(r.text, style = MaterialTheme.typography.titleSmall)
                if (reason && r.reason.isNotEmpty()) {
                    Text(r.reason, style = MaterialTheme.typography.bodySmall, color = MaterialTheme.colorScheme.onSurfaceVariant, maxLines = 2, overflow = TextOverflow.Ellipsis)
                }
            }
        }
        val button: @Composable (Modifier) -> Unit = { mod ->
            if (r.postpone != Postpone.No) {
                FilledTonalButton(onClick = postpone, enabled = r.postpone == Postpone.Offer, modifier = mod.testTag("postpone")) { Text("Postpone") }
            }
        }
        if (stacked) {
            Column(Modifier.padding(horizontal = 16.dp, vertical = 8.dp)) {
                words(Modifier.fillMaxWidth())
                button(Modifier.align(Alignment.End))
            }
        } else {
            Row(
                Modifier.padding(start = 16.dp, end = 8.dp, top = 4.dp, bottom = 4.dp).heightIn(min = 48.dp),
                horizontalArrangement = Arrangement.spacedBy(12.dp),
                verticalAlignment = Alignment.CenterVertically,
            ) {
                words(Modifier.weight(1f))
                button(Modifier)
            }
        }
    }
}

/** The stream ended: why, and a way back. In a low window it scrolls. */
@Composable
private fun Ended(m: AppModel, modifier: Modifier) {
    Surface(
        shape = MaterialTheme.shapes.large,
        color = MaterialTheme.colorScheme.surfaceContainerHigh,
        modifier = modifier.padding(horizontal = 16.dp, vertical = 8.dp).widthIn(max = MESSAGE_WIDTH),
    ) {
        Column(Modifier.verticalScroll(rememberScrollState()).padding(horizontal = 24.dp, vertical = 16.dp), verticalArrangement = Arrangement.spacedBy(12.dp)) {
            Text("The stream stopped", style = MaterialTheme.typography.titleLarge)
            Text(m.stream.ended ?: "", style = MaterialTheme.typography.bodyMedium, color = MaterialTheme.colorScheme.onSurfaceVariant)
            FlowRow(Modifier.align(Alignment.End), horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                OutlinedButton(onClick = m::reconnect) { Text("Reconnect") }
                Button(onClick = { m.back() }) { Text("Back to boxes") }
            }
        }
    }
}

/** Two fingers that move this far turn the wheel by one step. */
private val WHEEL_STEP = 24.dp

/** The picture at its size for the chosen fit. The fingers are the mouse ([TouchMouse]). */
@Composable
private fun Picture(m: AppModel, surface: (Surface?) -> Unit, modifier: Modifier) {
    BoxWithConstraints(modifier.background(Color.Black).clipToBounds(), contentAlignment = Alignment.Center) {
        val density = LocalDensity.current
        val felt = LocalHapticFeedback.current
        val current = remember(surface) { CurrentSurface(surface) }
        val shown = remember { arrayOfNulls<View>(1) }
        val captured = remember { CapturedMouse({ shown[0] }, m.realMouse) { m.stream.width to m.stream.height } }
        val holds = m.stream.control && m.stepsOfMouse && m.sheet == null
        DisposableEffect(captured, holds) { onDispose { captured.leave() } }
        val (w, h) = pictureSize(m.fit, maxWidth, maxHeight, m.stream.width, m.stream.height, density.density)
        Box(
            Modifier.requiredSize(w, h)
                .border(if (m.stream.control) 2.dp else 0.dp, if (m.stream.control) MaterialTheme.colorScheme.primary else Color.Transparent)
                .testTag("picture")
                // Before the fingers: a real mouse at a tablet or a computer with Android apps (D233).
                .pointerInput(m.stream.control, m.stream.relative, m.captureMouse) {
                    if (m.stream.control) realMouse(m.realMouse, m.stepsOfMouse, WHEEL_STEP.toPx(), { m.edge() }) { if (m.stepsOfMouse) captured.take() }
                }
                .pointerInput(m.stream.control, m.stream.relative) {
                    if (m.stream.control) {
                        touchMouse(m.mouse, m.stream.relative, WHEEL_STEP.toPx()) { felt.performHapticFeedback(HapticFeedbackType.LongPress) }
                    } else {
                        detectTapGestures(
                            onDoubleTap = { m.doubleTap() },
                            onTap = { p -> m.tap(p.x / size.width, p.y / size.height) },
                        )
                    }
                },
        ) {
            // Another number makes a new view, and with it a new surface (D215).
            key(m.surface) {
                AndroidView(
                    factory = { ctx ->
                        SurfaceView(ctx).apply {
                            shown[0] = this
                            holder.addCallback(object : SurfaceHolder.Callback {
                                override fun surfaceCreated(h: SurfaceHolder) = current.here(this, h.surface)
                                override fun surfaceChanged(h: SurfaceHolder, format: Int, width: Int, height: Int) = current.here(this, h.surface)
                                override fun surfaceDestroyed(h: SurfaceHolder) = current.gone(this)
                            })
                        }
                    },
                    modifier = Modifier.fillMaxSize(),
                    // Watching needs no touch: without this the phone locks, and the stream stops.
                    update = { it.keepScreenOn = keepScreenOn(m.stream) },
                )
            }
        }
    }
}

/** The picture's size on screen for a fit, a place and a picture (in pixels; 0 while none came yet). */
fun pictureSize(fit: Fit, placeW: Dp, placeH: Dp, picW: Int, picH: Int, density: Float): Pair<Dp, Dp> {
    if (picW <= 0 || picH <= 0) return placeW to placeH
    val aspect = picW.toFloat() / picH
    return when (fit) {
        Fit.Stretch -> placeW to placeH
        Fit.Actual -> (picW / density).dp to (picH / density).dp
        Fit.Whole, Fit.Crop -> {
            val byWidth = placeW to placeW / aspect
            val byHeight = placeH * aspect to placeH
            val widthFits = byWidth.second <= placeH
            if ((fit == Fit.Whole) == widthFits) byWidth else byHeight
        }
    }
}

/** Special keys, sticky modifiers and a field the phone's keyboard types into. */
@Composable
private fun KeyboardBar(m: AppModel, oneRow: Boolean) {
    val field = rememberTextFieldState()
    val send = { if (m.sendTyped(field.text.toString())) field.clearText() }
    val focus = remember { FocusRequester() }
    val ime = LocalSoftwareKeyboardController.current
    // The Keyboard button opens the phone's keyboard at once: the field takes the focus.
    LaunchedEffect(Unit) {
        focus.requestFocus()
        ime?.show()
    }
    DisposableEffect(Unit) {
        m.keyboardLost()
        m.typing = true
        onDispose { m.typing = false }
    }
    val keys: @Composable () -> Unit = {
        BAR_KEYS.forEach { (label, code, sticky) ->
            FilterChip(
                selected = sticky && code in m.sticky,
                onClick = { if (sticky) m.toggleSticky(code) else m.key(code) },
                label = { Text(label) },
                modifier = Modifier.testTag("key-$code"),
            )
        }
        AssistChip(onClick = { m.open(Sheet.Keys) }, label = { Text("More keys") })
    }
    val typingField: @Composable (Modifier) -> Unit = { mod -> TypingField(field, send, mod.focusRequester(focus)) }
    Column(Modifier.testTag("keyboard-bar").fillMaxWidth().background(MaterialTheme.colorScheme.surfaceContainer).padding(horizontal = 12.dp, vertical = 4.dp), verticalArrangement = Arrangement.spacedBy(8.dp)) {
        // The field keeps its place in both layouts, so it keeps the focus and the phone's
        // keyboard stays up when the bar changes from two rows to one.
        Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(6.dp)) {
            typingField(if (oneRow) Modifier.width(220.dp) else Modifier.weight(1f))
            // One row, when the phone's keyboard leaves little room: the keys beside the field.
            Button(onClick = send, enabled = field.text.isNotEmpty(), modifier = Modifier.testTag("send")) { Text("Send") }
            if (oneRow) Row(Modifier.horizontalScroll(rememberScrollState()), horizontalArrangement = Arrangement.spacedBy(6.dp)) { keys() }
        }
        if (!oneRow) Row(Modifier.horizontalScroll(rememberScrollState()), horizontalArrangement = Arrangement.spacedBy(6.dp)) { keys() }
        Box(Modifier.size(4.dp))
    }
}

/** The field for the text to the box. *Send* sends it. */
@OptIn(ExperimentalComposeUiApi::class)
@Composable
private fun TypingField(field: TextFieldState, send: () -> Unit, modifier: Modifier) {
    // What is typed to the box (a password, too) does not go into the phone keyboard's
    // dictionary: IME_FLAG_NO_PERSONALIZED_LEARNING (Android audit, D177).
    InterceptPlatformTextInput(interceptor = { request, next ->
        next.startInputMethod(object : PlatformTextInputMethodRequest {
            override fun createInputConnection(outAttributes: EditorInfo): InputConnection {
                val c = request.createInputConnection(outAttributes)
                outAttributes.imeOptions = outAttributes.imeOptions or EditorInfo.IME_FLAG_NO_PERSONALIZED_LEARNING
                return c
            }
        })
    }) {
        OutlinedTextField(
            state = field,
            label = { Text("Type to the box") },
            lineLimits = TextFieldLineLimits.SingleLine,
            keyboardOptions = KeyboardOptions(autoCorrectEnabled = false, imeAction = ImeAction.Send),
            onKeyboardAction = { send() },
            modifier = modifier.testTag("typing"),
        )
    }
}

/** How long the full-screen controls stay after the last touch. */
const val DOCK_SHOWN_MS = 4000L

/** Full screen: one floating bar with every control, scrolling sideways (D177). */
@Composable
private fun FullScreenDock(m: AppModel, keyboard: Boolean, toggleKeyboard: () -> Unit) {
    val scroll = rememberScrollState()
    LaunchedEffect(scroll.isScrollInProgress) { m.touchDock() }
    Surface(
        shape = MaterialTheme.shapes.extraLarge,
        color = MaterialTheme.colorScheme.surfaceContainerHigh.copy(alpha = 0.94f),
        // Android knows the colour of the icons only for a colour of the theme, and this one is see-through.
        contentColor = MaterialTheme.colorScheme.onSurface,
        tonalElevation = 3.dp,
        modifier = Modifier.testTag("dock"),
    ) {
        Row(
            Modifier.horizontalScroll(scroll).padding(6.dp),
            horizontalArrangement = Arrangement.spacedBy(6.dp),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            if (m.stream.control) {
                FilledTonalButton(onClick = m::toggleControl, modifier = Modifier.testTag("dock-control")) { Text("Release") }
            } else {
                Button(onClick = m::toggleControl, enabled = m.stream.keyboard, modifier = Modifier.testTag("dock-control")) { Text(takeLabel(m.stream)) }
            }
            if (m.stream.control) {
                IconToggleButton(checked = keyboard, onCheckedChange = {
                    m.touchDock()
                    toggleKeyboard()
                }) {
                    Icon(if (keyboard) Icons.Filled.Keyboard else Icons.Outlined.Keyboard, if (keyboard) "Hide keys" else "Show keys")
                }
                AssistChip(onClick = { m.open(Sheet.Keys) }, label = { Text("Keys") })
            }
            FilterChip(selected = m.statistics, onClick = m::toggleStatistics, label = { Text("Statistics") })
            IconButton(onClick = {
                m.touchDock()
                m.snapshot()
            }) { Icon(Icons.Outlined.PhotoCamera, "Save snapshot") }
            val recording = m.stream.recording != null
            IconButton(onClick = {
                m.touchDock()
                m.toggleRecording()
            }) { Icon(if (recording) Icons.Outlined.StopCircle else Icons.Outlined.FiberManualRecord, if (recording) "Stop recording" else "Start recording") }
            MuteButton(m)
            IconButton(onClick = m::toggleFullScreen, modifier = Modifier.testTag("dock-exit")) { Icon(Icons.Outlined.FullscreenExit, "Exit full screen") }
            IconButton(onClick = { m.open(Sheet.More) }) { Icon(Icons.Outlined.MoreVert, "More") }
        }
    }
}

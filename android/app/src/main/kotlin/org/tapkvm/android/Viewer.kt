package org.tapkvm.android

import android.view.Surface
import android.view.SurfaceHolder
import android.view.SurfaceView
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.gestures.detectDragGestures
import androidx.compose.foundation.gestures.detectTapGestures
import androidx.compose.foundation.horizontalScroll
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.windowInsetsPadding
import androidx.compose.foundation.layout.safeDrawing
import androidx.compose.foundation.layout.only
import androidx.compose.foundation.layout.WindowInsetsSides
import androidx.compose.foundation.layout.BoxWithConstraints
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.imePadding
import androidx.compose.foundation.layout.navigationBarsPadding
import androidx.compose.foundation.layout.offset
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.requiredSize
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.text.KeyboardActions
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.automirrored.outlined.ArrowBack
import androidx.compose.material.icons.outlined.Keyboard
import androidx.compose.material.icons.outlined.MoreVert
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
import androidx.compose.material3.TopAppBar
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clipToBounds
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.text.TextRange
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.input.ImeAction
import androidx.compose.ui.text.input.TextFieldValue
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import androidx.compose.ui.viewinterop.AndroidView
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.WindowInsets
import androidx.compose.foundation.layout.statusBarsPadding
import androidx.compose.foundation.layout.widthIn
import androidx.compose.material.icons.filled.Keyboard
import androidx.compose.material.icons.outlined.Fullscreen
import androidx.compose.material.icons.outlined.LockOpen
import androidx.compose.material.icons.outlined.TouchApp
import androidx.compose.material3.AssistChip
import androidx.compose.material3.FilledTonalButton
import androidx.compose.material3.IconToggleButton
import androidx.compose.material3.TopAppBarDefaults
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.ui.text.style.TextOverflow

/** The keys a phone keyboard has none of: label, key code, sticky (a modifier held for the next key). */
val BAR_KEYS = listOf(
    Triple("Esc", "Escape", false),
    Triple("Tab", "Tab", false),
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

/** Starts the typing field with this, so that Backspace in an empty field still reaches the box. */
const val TYPING_START = "\u200B"

@OptIn(ExperimentalMaterial3Api::class)
@Composable
fun ViewerScreen(m: AppModel, v: Screen.Viewer, surface: (Surface?) -> Unit, snack: @Composable () -> Unit) {
    var keyboard by rememberSaveable { mutableStateOf(false) }
    BoxWithConstraints(Modifier.fillMaxSize()) {
        // Landscape and wide windows: the picture takes the whole height, the bars float over it.
        val wide = maxWidth > maxHeight
        val sides = WindowInsets.safeDrawing.only(WindowInsetsSides.Horizontal)
        val bars = !m.fullScreen
        Scaffold(
            topBar = {
                if (bars && !wide) ViewerBar(m, v, keyboard) { keyboard = !keyboard }
            },
            snackbarHost = snack,
            containerColor = if (wide) Color.Black else MaterialTheme.colorScheme.background,
        ) { pad ->
            Column(Modifier.padding(if (wide) PaddingValues(0.dp) else pad).fillMaxSize().imePadding()) {
                Box(Modifier.weight(1f).fillMaxWidth()) {
                    Picture(m, surface, Modifier.fillMaxSize())
                    if (bars && wide) {
                        Surface(color = Color.Black.copy(alpha = 0.55f), contentColor = OnPicture, modifier = Modifier.fillMaxWidth().statusBarsPadding()) {
                            // The navigation bar and the camera cutout are at the sides in landscape.
                            Box(Modifier.windowInsetsPadding(sides)) { ViewerBar(m, v, keyboard, overlay = true) { keyboard = !keyboard } }
                        }
                    }
                    if (m.stream.ended != null) Ended(m, Modifier.align(Alignment.Center))
                }
                if (bars) {
                    Column(if (wide) Modifier.windowInsetsPadding(sides) else Modifier) {
                        ControlDock(m)
                        if (keyboard) KeyboardBar(m)
                    }
                }
                Box(Modifier.navigationBarsPadding())
            }
        }
    }
}

@OptIn(ExperimentalMaterial3Api::class)
@Composable
private fun ViewerBar(m: AppModel, v: Screen.Viewer, keyboard: Boolean, overlay: Boolean = false, toggleKeyboard: () -> Unit) {
    val colors = if (overlay) {
        TopAppBarDefaults.topAppBarColors(
            containerColor = Color.Transparent,
            titleContentColor = OnPicture,
            navigationIconContentColor = OnPicture,
            actionIconContentColor = OnPicture,
        )
    } else {
        TopAppBarDefaults.topAppBarColors()
    }
    TopAppBar(
        colors = colors,
        windowInsets = if (overlay) WindowInsets(0) else TopAppBarDefaults.windowInsets,
        title = {
            Column {
                Text(v.name, maxLines = 1, overflow = TextOverflow.Ellipsis)
                Text(
                    listOf(m.stream.state, m.stream.route).filter { it.isNotEmpty() }.joinToString(" · "),
                    style = MaterialTheme.typography.bodySmall,
                    color = if (overlay) OnPicture.copy(alpha = 0.8f) else MaterialTheme.colorScheme.onSurfaceVariant,
                    maxLines = 1,
                    overflow = TextOverflow.Ellipsis,
                )
            }
        },
        navigationIcon = { IconButton(onClick = { m.back() }) { Icon(Icons.AutoMirrored.Outlined.ArrowBack, "Back to boxes") } },
        actions = {
            IconToggleButton(checked = keyboard, onCheckedChange = { toggleKeyboard() }, modifier = Modifier.testTag("keyboard-toggle")) {
                Icon(if (keyboard) Icons.Filled.Keyboard else Icons.Outlined.Keyboard, if (keyboard) "Hide keys" else "Show keys")
            }
            IconButton(onClick = m::toggleFullScreen) { Icon(Icons.Outlined.Fullscreen, "Full screen") }
            IconButton(onClick = { m.open(Sheet.More) }) { Icon(Icons.Outlined.MoreVert, "More") }
        },
    )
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
                    Text("Take control")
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

/** The stream ended: why, and a way back. */
@Composable
private fun Ended(m: AppModel, modifier: Modifier) {
    Surface(shape = MaterialTheme.shapes.large, color = MaterialTheme.colorScheme.surfaceContainerHigh, modifier = modifier.padding(24.dp).widthIn(max = 420.dp)) {
        Column(Modifier.padding(24.dp), verticalArrangement = Arrangement.spacedBy(12.dp)) {
            Text("The stream stopped", style = MaterialTheme.typography.titleLarge)
            Text(m.stream.ended ?: "", style = MaterialTheme.typography.bodyMedium, color = MaterialTheme.colorScheme.onSurfaceVariant)
            Button(onClick = { m.back() }, modifier = Modifier.align(Alignment.End)) { Text("Back to boxes") }
        }
    }
}

/** The picture at its size for the chosen fit, with taps and drags as the mouse. */
@Composable
private fun Picture(m: AppModel, surface: (Surface?) -> Unit, modifier: Modifier) {
    BoxWithConstraints(modifier.background(Color.Black).clipToBounds(), contentAlignment = Alignment.Center) {
        val density = LocalDensity.current
        val (w, h) = pictureSize(m.fit, maxWidth, maxHeight, m.stream.width, m.stream.height, density.density)
        Box(
            Modifier.requiredSize(w, h)
                .border(if (m.stream.control) 2.dp else 0.dp, if (m.stream.control) MaterialTheme.colorScheme.primary else Color.Transparent)
                .testTag("picture")
                .pointerInput(m.stream.control) {
                    detectTapGestures { p -> m.tap(p.x / size.width, p.y / size.height) }
                }
                .pointerInput(m.stream.control) {
                    var at = Offset.Zero
                    detectDragGestures(
                        onDragStart = { at = it; m.drag(it.x / size.width, it.y / size.height, true) },
                        onDragEnd = { m.drag(at.x / size.width, at.y / size.height, false) },
                        onDragCancel = { m.drag(at.x / size.width, at.y / size.height, false) },
                    ) { change, _ ->
                        at = change.position
                        m.drag(at.x / size.width, at.y / size.height, true)
                    }
                },
        ) {
            AndroidView(
                factory = { ctx ->
                    SurfaceView(ctx).apply {
                        holder.addCallback(object : SurfaceHolder.Callback {
                            override fun surfaceCreated(h: SurfaceHolder) = surface(h.surface)
                            override fun surfaceChanged(h: SurfaceHolder, format: Int, width: Int, height: Int) = surface(h.surface)
                            override fun surfaceDestroyed(h: SurfaceHolder) = surface(null)
                        })
                    }
                },
                modifier = Modifier.fillMaxSize(),
            )
        }
        if (m.stream.width == 0 || m.statistics) {
            Surface(color = Color.Black.copy(alpha = 0.66f), shape = MaterialTheme.shapes.small, modifier = Modifier.align(Alignment.TopStart).offset(8.dp, 8.dp)) {
                Text(
                    if (m.statistics) m.stream.details else m.stream.state,
                    color = OnPicture,
                    fontFamily = if (m.statistics) FontFamily.Monospace else FontFamily.Default,
                    style = MaterialTheme.typography.bodySmall,
                    modifier = Modifier.padding(8.dp),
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
private fun KeyboardBar(m: AppModel) {
    var field by remember { mutableStateOf(TextFieldValue(TYPING_START, TextRange(1))) }
    Column(Modifier.fillMaxWidth().background(MaterialTheme.colorScheme.surfaceContainer).padding(horizontal = 12.dp, vertical = 4.dp), verticalArrangement = Arrangement.spacedBy(8.dp)) {
        Row(Modifier.horizontalScroll(rememberScrollState()), horizontalArrangement = Arrangement.spacedBy(6.dp)) {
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
        OutlinedTextField(
            value = field,
            onValueChange = { new ->
                val before = field.text.removePrefix(TYPING_START)
                if (new.text.startsWith(TYPING_START)) {
                    m.typing(before, new.text.removePrefix(TYPING_START))
                } else {
                    // The start mark went: Backspace in an empty field.
                    m.backspace()
                }
                val kept = if (new.text.startsWith(TYPING_START) && new.text.length <= 64) new.text else TYPING_START
                field = TextFieldValue(kept, TextRange(kept.length))
            },
            label = { Text("Type to the box") },
            singleLine = true,
            keyboardOptions = KeyboardOptions(autoCorrectEnabled = false, imeAction = ImeAction.Send),
            keyboardActions = KeyboardActions(onSend = { m.key("Enter") }),
            modifier = Modifier.fillMaxWidth().testTag("typing"),
        )
        Box(Modifier.size(4.dp))
    }
}

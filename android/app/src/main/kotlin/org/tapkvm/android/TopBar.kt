package org.tapkvm.android

import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.RowScope
import androidx.compose.foundation.layout.WindowInsets
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.automirrored.outlined.ArrowBack
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.material3.TopAppBar
import androidx.compose.material3.TopAppBarColors
import androidx.compose.material3.TopAppBarDefaults
import androidx.compose.material3.TopAppBarScrollBehavior
import androidx.compose.runtime.Composable
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.text.TextStyle
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp

/** The height of every top bar: its buttons are 48 dp high, the least for a finger. */
val BAR_HEIGHT = 48.dp

/**
 * The one top bar of the app. It is higher than [BAR_HEIGHT] only when large text needs it.
 * [oneRow]: [line2] beside the title, for a phone held wide, which has more width than height.
 */
@OptIn(ExperimentalMaterial3Api::class)
@Composable
fun TopBar(
    title: String,
    line2: String? = null,
    oneRow: Boolean = false,
    back: (() -> Unit)? = null,
    backIcon: ImageVector = Icons.AutoMirrored.Outlined.ArrowBack,
    backLabel: String = "Back",
    colors: TopAppBarColors = TopAppBarDefaults.topAppBarColors(),
    insets: WindowInsets = TopAppBarDefaults.windowInsets,
    scroll: TopAppBarScrollBehavior? = null,
    actions: @Composable RowScope.() -> Unit = {},
) {
    val type = MaterialTheme.typography
    val styles: List<TextStyle> = if (line2 == null) listOf(type.titleLarge) else listOf(type.titleMedium, type.bodySmall)
    val text = with(LocalDensity.current) { styles.map { it.lineHeight.toDp() }.reduce { a, b -> if (oneRow) maxOf(a, b) else a + b } }
    TopAppBar(
        title = {
            val first: @Composable (Modifier) -> Unit = { Text(title, it, style = styles[0], maxLines = 1, overflow = TextOverflow.Ellipsis) }
            val second: @Composable (Modifier) -> Unit = {
                if (line2 != null) Text(line2, it, style = styles[1], color = colors.subtitleContentColor, maxLines = 1, overflow = TextOverflow.Ellipsis)
            }
            if (oneRow) {
                Row(horizontalArrangement = Arrangement.spacedBy(12.dp)) {
                    first(Modifier.alignByBaseline().weight(1f, fill = false))
                    second(Modifier.alignByBaseline().weight(1f, fill = false))
                }
            } else {
                Column {
                    first(Modifier)
                    second(Modifier)
                }
            }
        },
        navigationIcon = { if (back != null) IconButton(onClick = back) { Icon(backIcon, backLabel) } },
        actions = actions,
        expandedHeight = maxOf(BAR_HEIGHT, text),
        windowInsets = insets,
        colors = colors,
        scrollBehavior = scroll,
    )
}

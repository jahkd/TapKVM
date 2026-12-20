package org.tapkvm.android

import androidx.compose.foundation.isSystemInDarkTheme
import androidx.compose.material3.ColorScheme
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.darkColorScheme
import androidx.compose.material3.lightColorScheme
import androidx.compose.runtime.Composable
import androidx.compose.ui.graphics.Color

/** The TapKVM colours, the same as the desktop's touch theme (crates/tapkvm-client/src/touch_theme.rs). */
object Palette {
    val light = lightColorScheme(
        primary = Color(0xFF0A6E9C),
        onPrimary = Color(0xFFFFFFFF),
        primaryContainer = Color(0xFFD6EEF9),
        onPrimaryContainer = Color(0xFF063448),
        secondaryContainer = Color(0xFFD6EEF9),
        onSecondaryContainer = Color(0xFF063448),
        background = Color(0xFFF6F8FA),
        onBackground = Color(0xFF0F172A),
        surface = Color(0xFFF6F8FA),
        onSurface = Color(0xFF0F172A),
        surfaceContainerLowest = Color(0xFFFFFFFF),
        surfaceContainerLow = Color(0xFFFFFFFF),
        surfaceContainer = Color(0xFFEEF2F6),
        surfaceContainerHigh = Color(0xFFEEF2F6),
        surfaceContainerHighest = Color(0xFFE4EAF0),
        onSurfaceVariant = Color(0xFF475569),
        outline = Color(0xFFC9D2DC),
        outlineVariant = Color(0xFFDDE3EA),
        error = Color(0xFFB91C1C),
    )
    val dark = darkColorScheme(
        primary = Color(0xFF5CC8F2),
        onPrimary = Color(0xFF00283B),
        primaryContainer = Color(0xFF0C3A52),
        onPrimaryContainer = Color(0xFFCDEBFA),
        secondaryContainer = Color(0xFF0C3A52),
        onSecondaryContainer = Color(0xFFCDEBFA),
        background = Color(0xFF0B1015),
        onBackground = Color(0xFFE6EDF3),
        surface = Color(0xFF0B1015),
        onSurface = Color(0xFFE6EDF3),
        surfaceContainerLowest = Color(0xFF141B22),
        surfaceContainerLow = Color(0xFF141B22),
        surfaceContainer = Color(0xFF1C252F),
        surfaceContainerHigh = Color(0xFF1C252F),
        surfaceContainerHighest = Color(0xFF26313D),
        onSurfaceVariant = Color(0xFF9AA8B6),
        outline = Color(0xFF2E3A47),
        outlineVariant = Color(0xFF26313D),
        error = Color(0xFFF87171),
    )
    val successLight = Color(0xFF166534)
    val successDark = Color(0xFF4ADE80)
    val warningLight = Color(0xFF92400E)
    val warningDark = Color(0xFFFBBF24)
}

fun dark(theme: Theme, system: Boolean): Boolean = when (theme) {
    Theme.Auto -> system
    Theme.Light -> false
    Theme.Dark -> true
}

fun scheme(dark: Boolean): ColorScheme = if (dark) Palette.dark else Palette.light

@Composable
fun TapKvmTheme(theme: Theme, content: @Composable () -> Unit) {
    MaterialTheme(colorScheme = scheme(dark(theme, isSystemInDarkTheme())), content = content)
}

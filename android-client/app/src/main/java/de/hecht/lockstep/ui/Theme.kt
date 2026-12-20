package de.hecht.lockstep.ui

import androidx.compose.foundation.isSystemInDarkTheme
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.darkColorScheme
import androidx.compose.material3.lightColorScheme
import androidx.compose.runtime.Composable
import androidx.compose.ui.graphics.Color

val Teal = Color(0xFF0F766E)
val TealLight = Color(0xFF14B8A6)
val TealDark = Color(0xFF0F4C5C)
val OkGreen = Color(0xFF16A34A)
val ErrorRed = Color(0xFFDC2626)

private val Light = lightColorScheme(
    primary = Teal,
    onPrimary = Color.White,
    primaryContainer = Color(0xFFCCF2EC),
    onPrimaryContainer = TealDark,
    secondary = TealDark,
    error = ErrorRed,
)

private val Dark = darkColorScheme(
    primary = TealLight,
    onPrimary = Color(0xFF00201C),
    primaryContainer = TealDark,
    onPrimaryContainer = Color(0xFFCCF2EC),
    secondary = TealLight,
    error = Color(0xFFF87171),
)

@Composable
fun LockstepTheme(content: @Composable () -> Unit) {
    MaterialTheme(colorScheme = if (isSystemInDarkTheme()) Dark else Light, content = content)
}

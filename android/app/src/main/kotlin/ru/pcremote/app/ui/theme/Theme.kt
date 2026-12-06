package ru.pcremote.app.ui.theme

import androidx.compose.foundation.isSystemInDarkTheme
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.darkColorScheme
import androidx.compose.material3.lightColorScheme
import androidx.compose.runtime.Composable
import androidx.compose.ui.graphics.Color

private val LightColors = lightColorScheme(
    primary = Color(0xFF00639B),
    secondary = Color(0xFF51606F),
    tertiary = Color(0xFF68587A),
)

private val DarkColors = darkColorScheme(
    primary = Color(0xFF94CCFF),
    secondary = Color(0xFFB9C8DA),
    tertiary = Color(0xFFD3BFE6),
)

@Composable
fun PcRemoteTheme(
    darkTheme: Boolean = isSystemInDarkTheme(),
    content: @Composable () -> Unit,
) {
    MaterialTheme(
        colorScheme = if (darkTheme) DarkColors else LightColors,
        content = content,
    )
}

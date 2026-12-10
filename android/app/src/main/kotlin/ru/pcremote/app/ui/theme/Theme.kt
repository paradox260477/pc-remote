package ru.pcremote.app.ui.theme

import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Shapes
import androidx.compose.material3.Typography
import androidx.compose.material3.darkColorScheme
import androidx.compose.runtime.Composable
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.text.TextStyle
import androidx.compose.ui.text.font.Font
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import ru.pcremote.app.R

/**
 * Palette of the PC Remote design: deep navy surfaces with a mint accent.
 * The design has no light variant, so the app always uses the dark scheme.
 */
object PcRemoteColors {
    val Background = Color(0xFF080D16)
    val Foreground = Color(0xFFEDF2F8)
    val Card = Color(0xFF121922)
    val Popover = Color(0xFF161D28)
    val Primary = Color(0xFF00E5BE)
    val OnPrimary = Color(0xFF01151B)
    val Secondary = Color(0xFF1F2733)
    val OnSecondary = Color(0xFFE6ECF2)
    val Muted = Color(0xFF1C222B)
    val MutedForeground = Color(0xFF8E99A8)
    val Accent = Color(0xFF113436)
    val AccentForeground = Color(0xFFBBF2E2)
    val Destructive = Color(0xFFF4514F)
    val OnDestructive = Color(0xFF1B0505)
    val Stage = Color(0xFF030409)

    /** Hairline border: white at 9 %. */
    val Border = Color(0x17FFFFFF)

    /** Text field outline: white at 12 %. */
    val Input = Color(0x1FFFFFFF)
}

private val PcRemoteColorScheme = darkColorScheme(
    primary = PcRemoteColors.Primary,
    onPrimary = PcRemoteColors.OnPrimary,
    primaryContainer = PcRemoteColors.Accent,
    onPrimaryContainer = PcRemoteColors.AccentForeground,
    secondary = PcRemoteColors.Secondary,
    onSecondary = PcRemoteColors.OnSecondary,
    secondaryContainer = PcRemoteColors.Secondary,
    onSecondaryContainer = PcRemoteColors.OnSecondary,
    tertiary = PcRemoteColors.AccentForeground,
    onTertiary = PcRemoteColors.OnPrimary,
    background = PcRemoteColors.Background,
    onBackground = PcRemoteColors.Foreground,
    surface = PcRemoteColors.Background,
    onSurface = PcRemoteColors.Foreground,
    surfaceVariant = PcRemoteColors.Muted,
    onSurfaceVariant = PcRemoteColors.MutedForeground,
    surfaceContainerLowest = PcRemoteColors.Stage,
    surfaceContainerLow = PcRemoteColors.Card,
    surfaceContainer = PcRemoteColors.Card,
    surfaceContainerHigh = PcRemoteColors.Popover,
    surfaceContainerHighest = PcRemoteColors.Secondary,
    error = PcRemoteColors.Destructive,
    onError = PcRemoteColors.OnDestructive,
    errorContainer = Color(0xFF2A0A0B),
    onErrorContainer = Color(0xFFFFDAD6),
    outline = PcRemoteColors.Border,
    outlineVariant = PcRemoteColors.Border,
    inverseSurface = PcRemoteColors.Foreground,
    inverseOnSurface = PcRemoteColors.Background,
    scrim = Color.Black,
)

/** Manrope, the typeface of the design (variable font, weights are synthesized). */
private val Manrope = FontFamily(Font(R.font.manrope))

private val PcRemoteTypography = Typography(
    headlineSmall = TextStyle(
        fontFamily = Manrope,
        fontWeight = FontWeight.Bold,
        fontSize = 24.sp,
        lineHeight = 30.sp,
    ),
    titleLarge = TextStyle(
        fontFamily = Manrope,
        fontWeight = FontWeight.Bold,
        fontSize = 20.sp,
        lineHeight = 26.sp,
    ),
    titleMedium = TextStyle(
        fontFamily = Manrope,
        fontWeight = FontWeight.SemiBold,
        fontSize = 16.sp,
        lineHeight = 22.sp,
    ),
    titleSmall = TextStyle(
        fontFamily = Manrope,
        fontWeight = FontWeight.SemiBold,
        fontSize = 14.sp,
        lineHeight = 20.sp,
    ),
    bodyLarge = TextStyle(
        fontFamily = Manrope,
        fontWeight = FontWeight.Normal,
        fontSize = 16.sp,
        lineHeight = 24.sp,
    ),
    bodyMedium = TextStyle(
        fontFamily = Manrope,
        fontWeight = FontWeight.Normal,
        fontSize = 14.sp,
        lineHeight = 20.sp,
    ),
    bodySmall = TextStyle(
        fontFamily = Manrope,
        fontWeight = FontWeight.Normal,
        fontSize = 12.sp,
        lineHeight = 17.sp,
    ),
    labelLarge = TextStyle(
        fontFamily = Manrope,
        fontWeight = FontWeight.SemiBold,
        fontSize = 14.sp,
        lineHeight = 20.sp,
    ),
    labelMedium = TextStyle(
        fontFamily = Manrope,
        fontWeight = FontWeight.SemiBold,
        fontSize = 11.sp,
        lineHeight = 16.sp,
        letterSpacing = 0.5.sp,
    ),
    labelSmall = TextStyle(
        fontFamily = Manrope,
        fontWeight = FontWeight.Medium,
        fontSize = 10.sp,
        lineHeight = 14.sp,
    ),
)

private val PcRemoteShapes = Shapes(
    extraSmall = RoundedCornerShape(8.dp),
    small = RoundedCornerShape(12.dp),
    medium = RoundedCornerShape(16.dp),
    large = RoundedCornerShape(24.dp),
    extraLarge = RoundedCornerShape(32.dp),
)

@Composable
fun PcRemoteTheme(content: @Composable () -> Unit) {
    MaterialTheme(
        colorScheme = PcRemoteColorScheme,
        typography = PcRemoteTypography,
        shapes = PcRemoteShapes,
        content = content,
    )
}

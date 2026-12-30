package dev.n8builds.scribe.ui

import androidx.compose.foundation.BorderStroke
import androidx.compose.foundation.isSystemInDarkTheme
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Shapes
import androidx.compose.material3.Surface
import androidx.compose.material3.Typography
import androidx.compose.material3.darkColorScheme
import androidx.compose.material3.lightColorScheme
import androidx.compose.runtime.Composable
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.dp

// The colors of the PC app, by the same names: native/ui/kit/theme.slint. Midnight is its dark theme and Pewter the
// light one it calls "daylight". Like there, the font is the system's own.

private val Midnight = darkColorScheme(
    primary = Color(0xFF22D3EE), // accent
    onPrimary = Color(0xFF06111F), // accent-on
    primaryContainer = Color(0xFF1E293B),
    onPrimaryContainer = Color(0xFF67E8F9), // accent-bright
    secondary = Color(0xFF38BDF8), // accent-strong
    onSecondary = Color(0xFF06111F),
    secondaryContainer = Color(0xFF1E293B), // surface-strong
    onSecondaryContainer = Color(0xFFF8FAFC),
    background = Color(0xFF070B14), // bg
    onBackground = Color(0xFFF8FAFC), // text
    surface = Color(0xFF070B14),
    onSurface = Color(0xFFF8FAFC),
    onSurfaceVariant = Color(0xFF94A3B8), // text-muted
    surfaceContainerLowest = Color(0xFF070B14),
    surfaceContainerLow = Color(0xFF0D1320), // bg-elevated
    surfaceContainer = Color(0xFF0D1320),
    surfaceContainerHigh = Color(0xFF111827), // surface-solid
    surfaceContainerHighest = Color(0xFF1E293B),
    surfaceVariant = Color(0xFF1E293B),
    surfaceTint = Color(0xFF070B14),
    inverseSurface = Color(0xFFF8FAFC),
    inverseOnSurface = Color(0xFF0D1320),
    inversePrimary = Color(0xFF075985),
    outline = Color(0xFF7E8EA4), // text-faint
    outlineVariant = Color(0x2E94A3B8), // border
    error = Color(0xFFFCA5A5), // danger
    onError = Color(0xFF06111F),
)

private val Pewter = lightColorScheme(
    primary = Color(0xFF075985),
    onPrimary = Color(0xFFF8FAFC),
    primaryContainer = Color(0xFFCDD2D8),
    onPrimaryContainer = Color(0xFF0C4A6E),
    secondary = Color(0xFF0C4A6E),
    onSecondary = Color(0xFFF8FAFC),
    secondaryContainer = Color(0xFFCDD2D8),
    onSecondaryContainer = Color(0xFF1F2937),
    background = Color(0xFFD6DADF),
    onBackground = Color(0xFF1F2937),
    surface = Color(0xFFD6DADF),
    onSurface = Color(0xFF1F2937),
    onSurfaceVariant = Color(0xFF4B5563),
    surfaceContainerLowest = Color(0xFFEEF1F4), // surface-raised
    surfaceContainerLow = Color(0xFFE8EBEF),
    surfaceContainer = Color(0xFFE8EBEF),
    surfaceContainerHigh = Color(0xFFE8EBEF),
    surfaceContainerHighest = Color(0xFFCDD2D8),
    surfaceVariant = Color(0xFFCDD2D8),
    surfaceTint = Color(0xFFD6DADF),
    inverseSurface = Color(0xFF1F2937),
    inverseOnSurface = Color(0xFFF8FAFC),
    inversePrimary = Color(0xFF67E8F9),
    outline = Color(0xFF525C6A),
    outlineVariant = Color(0x241F2937),
    error = Color(0xFF991B1B),
    onError = Color(0xFFF8FAFC),
)

private val ScribeShapes = Shapes(
    small = RoundedCornerShape(10.dp),
    medium = RoundedCornerShape(14.dp),
    large = RoundedCornerShape(18.dp),
    extraLarge = RoundedCornerShape(22.dp),
)

private val ScribeType = Typography().run {
    copy(
        headlineMedium = headlineMedium.copy(fontWeight = FontWeight.SemiBold),
        titleLarge = titleLarge.copy(fontWeight = FontWeight.SemiBold),
        titleMedium = titleMedium.copy(fontWeight = FontWeight.SemiBold),
    )
}

@Composable
fun ScribeTheme(dark: Boolean = isSystemInDarkTheme(), content: @Composable () -> Unit) {
    MaterialTheme(if (dark) Midnight else Pewter, shapes = ScribeShapes, typography = ScribeType) {
        // It also gives all text its color.
        Surface(Modifier.fillMaxSize(), color = MaterialTheme.colorScheme.background, content = content)
    }
}

/** The thin line around the PC app's cards. */
@Composable
fun hairline() = BorderStroke(1.dp, MaterialTheme.colorScheme.outlineVariant)

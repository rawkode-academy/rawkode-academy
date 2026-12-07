package academy.rawkode.dern.ui

import androidx.compose.foundation.isSystemInDarkTheme
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.darkColorScheme
import androidx.compose.material3.lightColorScheme
import androidx.compose.runtime.Composable
import androidx.compose.ui.graphics.Color

private val Accent = Color(0xFF5FB49C)
private val AccentDeep = Color(0xFF2E7D67)

private val Dark = darkColorScheme(
    primary = Accent,
    onPrimary = Color(0xFF00382B),
    secondary = Color(0xFFA9C9BE),
    background = Color(0xFF101418),
    surface = Color(0xFF101418),
    surfaceVariant = Color(0xFF1C2328),
)

private val Light = lightColorScheme(
    primary = AccentDeep,
    onPrimary = Color.White,
    secondary = Color(0xFF4B635B),
)

@Composable
fun DernTheme(content: @Composable () -> Unit) {
    MaterialTheme(
        colorScheme = if (isSystemInDarkTheme()) Dark else Light,
        content = content,
    )
}

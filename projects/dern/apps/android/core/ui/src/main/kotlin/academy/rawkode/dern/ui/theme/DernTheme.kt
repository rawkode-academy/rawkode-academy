package academy.rawkode.dern.ui.theme

import android.content.Context
import android.os.Build
import androidx.compose.foundation.isSystemInDarkTheme
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.dynamicDarkColorScheme
import androidx.compose.material3.dynamicLightColorScheme
import androidx.compose.runtime.Composable
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.remember
import androidx.compose.ui.platform.LocalContext

/**
 * Dern's Material 3 theme: the chosen preset and dark flavour, or the
 * wallpaper's Material You colours on Android 12 and later, at the chosen
 * size. Every screen and every Dern dialog, sheet and menu is drawn inside it.
 */
@Composable
fun DernTheme(
    appearance: DernAppearance = DernAppearance(),
    content: @Composable () -> Unit,
) {
    val dark = when (appearance.mode) {
        DernThemeMode.System -> isSystemInDarkTheme()
        DernThemeMode.Light -> false
        DernThemeMode.Dark -> true
    }
    val context = LocalContext.current
    val palette = remember(appearance, dark, context) { resolvePalette(context, appearance, dark) }
    val metrics = DernMetrics.of(appearance.size)
    val typography = remember(metrics) { dernTypography(metrics) }
    CompositionLocalProvider(
        LocalDernSemanticColors provides palette.semantic,
        LocalDernMetrics provides metrics,
    ) {
        MaterialTheme(colorScheme = palette.scheme, typography = typography, content = content)
    }
}

/**
 * The palette [appearance] selects. Material You uses the system's dynamic
 * scheme on API 31 and later, and the Dern palette before that, as the
 * Flutter app did. [dynamicColorAvailable] exists for tests of the fallback.
 */
internal fun resolvePalette(
    context: Context,
    appearance: DernAppearance,
    dark: Boolean,
    dynamicColorAvailable: Boolean = true,
): DernPalette {
    if (appearance.preset == ThemePresetId.MaterialYou && dynamicColorAvailable &&
        Build.VERSION.SDK_INT >= Build.VERSION_CODES.S
    ) {
        val scheme = if (dark) dynamicDarkColorScheme(context) else dynamicLightColorScheme(context)
        return DernPalette(scheme, DernSemanticColors.fromColorScheme(scheme, dark))
    }
    return DernThemePresets.byId(appearance.preset).palette(dark, appearance.darkFlavorId)
}

package academy.rawkode.dern.ui.theme

import androidx.compose.material3.darkColorScheme
import androidx.compose.material3.lightColorScheme
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.compositeOver
import androidx.compose.ui.graphics.luminance

/**
 * Interpolates in sRGB component space, as Flutter's `Color.lerp` does.
 * Compose's `lerp` works in Oklab and would shift the ported colours.
 */
internal fun srgbLerp(start: Color, stop: Color, fraction: Float): Color = Color(
    red = start.red + (stop.red - start.red) * fraction,
    green = start.green + (stop.green - start.green) * fraction,
    blue = start.blue + (stop.blue - start.blue) * fraction,
    alpha = start.alpha + (stop.alpha - start.alpha) * fraction,
)

/** Flutter's `Color.alphaBlend(this, background)`. */
internal fun Color.blendOver(background: Color): Color = compositeOver(background)

private fun inkOver(background: Color, lightInk: Color, darkInk: Color): Color =
    if (background.luminance() > 0.36f) darkInk else lightInk

/**
 * Builds a full scheme and its semantic colours from a preset's anchor
 * colours, the same derivation as the Flutter app's `_buildPair`.
 */
internal fun buildPalette(
    dark: Boolean,
    surface: Color,
    surfaceLowest: Color,
    surfaceLow: Color,
    surfaceMid: Color,
    surfaceHigh: Color,
    surfaceHighest: Color,
    onSurface: Color,
    onSurfaceVariant: Color,
    outline: Color,
    outlineVariant: Color,
    primary: Color,
    secondary: Color,
    tertiary: Color,
    error: Color,
    success: Color,
    warning: Color,
    info: Color? = null,
): DernPalette {
    fun container(accent: Color, lightAlpha: Float, darkAlpha: Float) =
        accent.copy(alpha = if (dark) darkAlpha else lightAlpha).blendOver(surfaceLow)

    fun onContainer(accent: Color, darkFraction: Float = 0.55f) =
        srgbLerp(accent, onSurface, if (dark) darkFraction else 0.58f)

    fun ink(background: Color) = inkOver(background, lightInk = Color.White, darkInk = surfaceLowest)

    val base = if (dark) darkColorScheme() else lightColorScheme()
    val scheme = base.copy(
        primary = primary,
        onPrimary = ink(primary),
        primaryContainer = container(primary, lightAlpha = 0.16f, darkAlpha = 0.28f),
        onPrimaryContainer = onContainer(primary),
        secondary = secondary,
        onSecondary = ink(secondary),
        secondaryContainer = container(secondary, lightAlpha = 0.15f, darkAlpha = 0.25f),
        onSecondaryContainer = onContainer(secondary),
        tertiary = tertiary,
        onTertiary = ink(tertiary),
        tertiaryContainer = container(tertiary, lightAlpha = 0.15f, darkAlpha = 0.25f),
        onTertiaryContainer = onContainer(tertiary),
        error = error,
        onError = ink(error),
        errorContainer = container(error, lightAlpha = 0.15f, darkAlpha = 0.26f),
        onErrorContainer = onContainer(error, darkFraction = 0.45f),
        background = surface,
        onBackground = onSurface,
        surface = surface,
        onSurface = onSurface,
        surfaceVariant = surfaceHighest,
        onSurfaceVariant = onSurfaceVariant,
        surfaceContainerLowest = surfaceLowest,
        surfaceContainerLow = surfaceLow,
        surfaceContainer = surfaceMid,
        surfaceContainerHigh = surfaceHigh,
        surfaceContainerHighest = surfaceHighest,
        outline = outline,
        outlineVariant = outlineVariant,
    )
    val semantic = DernSemanticColors.fromColorScheme(
        scheme,
        dark = dark,
        successAccent = success,
        warningAccent = warning,
        infoAccent = info ?: tertiary,
    )
    return DernPalette(scheme, semantic)
}

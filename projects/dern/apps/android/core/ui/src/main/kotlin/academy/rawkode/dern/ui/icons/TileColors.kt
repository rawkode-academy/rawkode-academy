package academy.rawkode.dern.ui.icons

import androidx.compose.material3.MaterialTheme
import androidx.compose.runtime.Composable
import androidx.compose.runtime.remember
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.colorspace.ColorSpaces
import androidx.compose.ui.graphics.luminance
import androidx.compose.ui.graphics.toArgb
import kotlin.math.PI
import kotlin.math.abs
import kotlin.math.atan2
import kotlin.math.cos
import kotlin.math.min
import kotlin.math.sign
import kotlin.math.sin

/**
 * A tile's container and content colours for [text], an item's kind or
 * title: the same every time, so a list is easier to scan. Each hue is
 * pulled towards the theme's primary colour, so the tiles belong to the
 * wallpaper's palette under Material You.
 */
@Composable
fun iconColors(text: String): Pair<Color, Color> {
    val scheme = MaterialTheme.colorScheme
    val primary = scheme.primary
    val dark = scheme.surface.luminance() < 0.5f
    return remember(text, primary, dark) { tileColors(tileHue(text), primary, dark) }
}

/** [iconColors] as plain colour integers, for the autofill sheets, which are not drawn with Compose. */
fun iconColors(text: String, primary: Int, dark: Boolean): Pair<Int, Int> {
    val (container, content) = tileColors(tileHue(text), Color(primary), dark)
    return container.toArgb() to content.toArgb()
}

/** The hue of [text]'s tile, in degrees, before it is pulled towards the theme. */
internal fun tileHue(text: String): Float {
    val known = ITEM_KINDS.indexOf(text)
    // The golden angle keeps each kind's hue well apart from its neighbours'.
    return if (known >= 0) known * 137.5f % 360f else text.lowercase().hashCode().mod(HUES) * (360f / HUES)
}

/** The colours of a tile of [hue] in a theme whose primary colour is [primary]. */
internal fun tileColors(hue: Float, primary: Color, dark: Boolean): Pair<Color, Color> {
    val harmonised = harmonise(hue, hueOf(primary))
    val deep = tone(harmonised, DEEP_CHROMA, DEEP_LUMINANCE)
    val pale = tone(harmonised, PALE_CHROMA, PALE_LUMINANCE)
    return if (dark) deep to pale else pale to deep
}

/** [hue] turned half way towards [target], but never far enough to lose what colour it is. */
private fun harmonise(hue: Float, target: Float): Float {
    val difference = (target - hue + 540f).mod(360f) - 180f
    return (hue + sign(difference) * min(abs(difference) / 2f, MAX_TURN)).mod(360f)
}

private fun hueOf(color: Color): Float {
    val lab = color.convert(ColorSpaces.Oklab)
    return Math.toDegrees(atan2(lab.blue, lab.green).toDouble()).toFloat().mod(360f)
}

/** The colour of [hue] and [chroma] with the given [luminance], so every tile is equally light. */
private fun tone(hue: Float, chroma: Float, luminance: Float): Color {
    val radians = (hue * PI / 180).toFloat()
    val a = chroma * cos(radians)
    val b = chroma * sin(radians)
    var low = 0f
    var high = 1f
    var color = Color.Black
    repeat(LIGHTNESS_STEPS) {
        val lightness = (low + high) / 2f
        color = Color(lightness, a, b, 1f, ColorSpaces.Oklab).convert(ColorSpaces.Srgb)
        if (color.luminance() < luminance) low = lightness else high = lightness
    }
    return color
}

private const val HUES = 36
private const val MAX_TURN = 15f
private const val LIGHTNESS_STEPS = 14

// Material's tones 28 and 90: a contrast of about 7 to 1.
private const val DEEP_LUMINANCE = 0.055f
private const val PALE_LUMINANCE = 0.763f
private const val DEEP_CHROMA = 0.07f
private const val PALE_CHROMA = 0.055f

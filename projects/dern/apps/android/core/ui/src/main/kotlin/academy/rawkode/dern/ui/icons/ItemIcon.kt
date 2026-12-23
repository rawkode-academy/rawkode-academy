package academy.rawkode.dern.ui.icons

import androidx.compose.foundation.Image
import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.Icon
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.produceState
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.ImageBitmap
import androidx.compose.ui.graphics.compositeOver
import androidx.compose.ui.graphics.luminance
import androidx.compose.ui.graphics.toArgb
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import kotlinx.coroutines.CancellationException

/** The test tag of an item icon that shows a monogram. */
const val ITEM_ICON_MONOGRAM_TAG = "item-icon-monogram"

/** The test tag of an item icon that shows the glyph of the item's kind. */
const val ITEM_ICON_KIND_TAG = "item-icon-kind"

/** The test tag of an item icon that shows a website icon. */
const val ITEM_ICON_IMAGE_TAG = "item-icon-image"

/**
 * An item's icon: its website icon when [loadIcon] gives one, otherwise the
 * glyph of its [kind]. Logins are told apart by name rather than by kind,
 * so they show a monogram of [title], tinted by the title, as does an item
 * whose kind is not given. [loadIcon] is the app's `WebsiteIcons.icon` for the
 * item, keyed by [iconKey]; it answers `null` while website icons are off,
 * and is never asked when it is `null` itself. Icons come only from Rust:
 * this composable opens no connection and decodes nothing.
 */
@Composable
fun ItemIcon(
    title: String,
    modifier: Modifier = Modifier,
    size: Dp = 40.dp,
    kind: String? = null,
    iconKey: Any? = null,
    loadIcon: (suspend () -> ImageBitmap?)? = null,
) {
    val icon by produceState<ImageBitmap?>(null, iconKey, loadIcon == null) {
        value = loadIcon?.let { load ->
            try {
                load()
            } catch (e: CancellationException) {
                throw e
            } catch (_: Exception) {
                // Locked, or no usable icon: the monogram stays.
                null
            }
        }
    }
    val glyph = kind?.takeIf { it !in MonogramKinds }?.let(::itemKindIcon)
    val (container, content) = when {
        icon != null -> MaterialTheme.colorScheme.surfaceContainerHighest to MaterialTheme.colorScheme.onSurface
        glyph != null -> iconColors(kind.orEmpty())
        else -> iconColors(title)
    }
    Box(
        modifier = modifier
            .size(size)
            .clip(RoundedCornerShape(percent = CORNER_PERCENT))
            .background(container),
        contentAlignment = Alignment.Center,
    ) {
        val bitmap = icon
        when {
            bitmap != null -> Image(
                bitmap = bitmap,
                // Decorative: the item's title is shown beside it.
                contentDescription = null,
                modifier = Modifier.fillMaxSize().padding(size / ICON_INSET_FRACTION).testTag(ITEM_ICON_IMAGE_TAG),
            )
            glyph != null -> Icon(
                glyph,
                contentDescription = null,
                tint = content,
                modifier = Modifier.size(size * GLYPH_FRACTION).testTag(ITEM_ICON_KIND_TAG),
            )
            else -> Text(
                text = monogram(title),
                color = content,
                style = MaterialTheme.typography.titleMedium.copy(
                    fontSize = with(LocalDensity.current) { (size * MONOGRAM_FRACTION).toSp() },
                ),
                modifier = Modifier.testTag(ITEM_ICON_MONOGRAM_TAG),
            )
        }
    }
}

/**
 * A tile's container and content colours for [text], an item's kind or
 * title: the same every time, so a list is easier to scan. The hues are
 * spread out from the theme's primary colour.
 */
@Composable
fun iconColors(text: String): Pair<Color, Color> {
    val scheme = MaterialTheme.colorScheme
    val dark = scheme.surface.luminance() < 0.5f
    // The golden angle keeps each kind's hue well apart from its neighbours'.
    val known = ITEM_KINDS.indexOf(text)
    val step = if (known >= 0) known * 137.5f else text.lowercase().hashCode().mod(TINTS) * (360f / TINTS)
    val hue = hueOf(scheme.primary) + step
    val content = Color.hsl(hue % 360f, saturation = if (dark) 0.6f else 0.5f, lightness = if (dark) 0.84f else 0.25f)
    val base = if (dark) scheme.surfaceContainerHigh else scheme.surface
    return content.copy(alpha = if (dark) 0.22f else 0.2f).compositeOver(base) to content
}

private fun hueOf(color: Color): Float {
    val hsv = FloatArray(3)
    android.graphics.Color.colorToHSV(color.toArgb(), hsv)
    return hsv[0]
}

private const val TINTS = 8

private val MonogramKinds = setOf("#Login", "#SsoLogin")

private const val CORNER_PERCENT = 28
private const val GLYPH_FRACTION = 0.55f
private const val MONOGRAM_FRACTION = 0.42f
private const val ICON_INSET_FRACTION = 6

/** The first letter or digit of [title], upper-cased, or `?` when it has none. */
fun monogram(title: String): String {
    var index = 0
    while (index < title.length) {
        val codePoint = title.codePointAt(index)
        if (Character.isLetterOrDigit(codePoint)) {
            return String(Character.toChars(codePoint)).uppercase()
        }
        index += Character.charCount(codePoint)
    }
    return "?"
}

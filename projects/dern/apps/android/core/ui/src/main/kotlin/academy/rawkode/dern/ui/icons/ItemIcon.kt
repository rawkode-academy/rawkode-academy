package academy.rawkode.dern.ui.icons

import androidx.compose.foundation.Image
import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.produceState
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.ImageBitmap
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import kotlinx.coroutines.CancellationException

/** The test tag of an item icon that shows a monogram. */
const val ITEM_ICON_MONOGRAM_TAG = "item-icon-monogram"

/** The test tag of an item icon that shows a website icon. */
const val ITEM_ICON_IMAGE_TAG = "item-icon-image"

/**
 * An item's icon: its website icon when [loadIcon] gives one, otherwise a
 * monogram of [title]. [loadIcon] is the app's `WebsiteIcons.icon` for the
 * item, keyed by [iconKey]; it answers `null` while website icons are off,
 * and is never asked when it is `null` itself. Icons come only from Rust:
 * this composable opens no connection and decodes nothing.
 */
@Composable
fun ItemIcon(
    title: String,
    modifier: Modifier = Modifier,
    size: Dp = 40.dp,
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
    Box(
        modifier = modifier
            .size(size)
            .clip(CircleShape)
            .background(MaterialTheme.colorScheme.secondaryContainer),
        contentAlignment = Alignment.Center,
    ) {
        val bitmap = icon
        if (bitmap != null) {
            Image(
                bitmap = bitmap,
                // Decorative: the item's title is shown beside it.
                contentDescription = null,
                modifier = Modifier.fillMaxSize().padding(size / ICON_INSET_FRACTION).testTag(ITEM_ICON_IMAGE_TAG),
            )
        } else {
            Text(
                text = monogram(title),
                color = MaterialTheme.colorScheme.onSecondaryContainer,
                style = MaterialTheme.typography.titleMedium,
                modifier = Modifier.testTag(ITEM_ICON_MONOGRAM_TAG),
            )
        }
    }
}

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

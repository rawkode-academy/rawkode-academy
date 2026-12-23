package academy.rawkode.dern.feature.vaults

import academy.rawkode.dern.ui.components.DernRow
import academy.rawkode.dern.ui.components.groupShape
import academy.rawkode.dern.ui.icons.DernIcons
import academy.rawkode.dern.ui.icons.ItemIcon
import academy.rawkode.dern.ui.icons.itemKindLabel
import androidx.compose.foundation.layout.ColumnScope
import androidx.compose.foundation.layout.size
import androidx.compose.material3.Icon
import androidx.compose.material3.MaterialTheme
import androidx.compose.runtime.Composable
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.ImageBitmap
import androidx.compose.ui.graphics.Shape
import androidx.compose.ui.unit.dp

/** Loads an item's website icon, `null` while website icons are off. */
internal typealias WebsiteIconLoader = suspend (vault: String, itemId: String) -> ImageBitmap?

/**
 * The host of the first web address in [urls], without `www.`: what tells
 * two logins apart in a list. `null` when there is none.
 */
internal fun siteName(urls: List<String>): String? = urls.firstNotNullOfOrNull { url ->
    if (!url.startsWith("https://") && !url.startsWith("http://")) return@firstNotNullOfOrNull null
    url.substringAfter("://")
        .takeWhile { it != '/' && it != '?' && it != '#' }
        // An address can carry a user name and password: never show them.
        .substringAfterLast('@')
        .removePrefix("www.")
        .ifEmpty { null }
}

/** The line under an item's name: who it signs in as, else its site or its kind, then [details]. */
internal fun itemSubtitle(kind: String, username: String?, site: String?, vararg details: String?): String =
    (listOf(username ?: site ?: itemKindLabel(kind)) + details.filterNotNull()).joinToString(" · ")

/** An item in a list: its icon, its name and what tells it apart from the others. */
@Composable
internal fun ItemListRow(
    vault: String,
    itemId: String,
    name: String,
    kind: String,
    subtitle: String,
    websiteIcon: WebsiteIconLoader?,
    modifier: Modifier = Modifier,
    shape: Shape = groupShape(0, 1),
    favorite: Boolean = false,
    onClick: (() -> Unit)? = null,
    action: (@Composable () -> Unit)? = null,
    below: (@Composable ColumnScope.() -> Unit)? = null,
) {
    DernRow(
        title = name,
        subtitle = subtitle,
        subtitleMaxLines = 1,
        modifier = modifier,
        shape = shape,
        onClick = onClick,
        leading = {
            ItemIcon(
                title = name,
                kind = kind,
                iconKey = vault to itemId,
                loadIcon = websiteIcon?.let { load -> { load(vault, itemId) } },
            )
        },
        action = action,
        trailing = if (favorite) {
            {
                Icon(
                    DernIcons.Star,
                    contentDescription = "Favourite",
                    tint = MaterialTheme.colorScheme.primary,
                    modifier = Modifier.size(20.dp),
                )
            }
        } else {
            null
        },
        below = below,
    )
}

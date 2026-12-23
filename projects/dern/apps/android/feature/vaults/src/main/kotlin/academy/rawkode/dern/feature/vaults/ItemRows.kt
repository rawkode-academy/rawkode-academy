package academy.rawkode.dern.feature.vaults

import academy.rawkode.dern.core.ItemSummary
import academy.rawkode.dern.core.SearchItemSummary
import academy.rawkode.dern.ui.components.DernRow
import academy.rawkode.dern.ui.icons.ItemIcon
import academy.rawkode.dern.ui.icons.itemKindLabel
import androidx.compose.foundation.layout.ColumnScope
import androidx.compose.runtime.Composable
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.ImageBitmap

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

/** What a list calls an item by: who it signs in as, or how its card number ends. */
internal val SearchItemSummary.knownAs: String?
    get() = username ?: cardEnding?.let(::cardName)

/** [SearchItemSummary.knownAs] for an item of one vault's list. */
internal val ItemSummary.knownAs: String?
    get() = username ?: cardEnding?.let(::cardName)

private fun cardName(ending: String) = "Ends $ending"

/** The line under an item's name: what it is [known] as, else its site or its kind, then [details]. */
internal fun itemSubtitle(kind: String, known: String?, site: String?, vararg details: String?): String =
    (listOf(known ?: site ?: itemKindLabel(kind)) + details.filterNotNull()).joinToString(" · ")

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
    match: IntRange? = null,
    onClick: (() -> Unit)? = null,
    trailing: (@Composable () -> Unit)? = null,
    action: (@Composable () -> Unit)? = null,
    below: (@Composable ColumnScope.() -> Unit)? = null,
) {
    DernRow(
        title = name,
        titleMatch = match,
        subtitle = subtitle,
        subtitleMaxLines = 1,
        modifier = modifier,
        plain = true,
        onClick = onClick,
        leading = {
            ItemIcon(
                title = name,
                kind = kind,
                iconKey = vault to itemId,
                loadIcon = websiteIcon?.let { load -> { load(vault, itemId) } },
            )
        },
        trailing = trailing,
        action = action,
        below = below,
    )
}

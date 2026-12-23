package academy.rawkode.dern.ui.theme

import androidx.compose.runtime.staticCompositionLocalOf
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.TextUnit
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp

/** How big rows and titles are drawn. [wireName] is the stored `size` value. */
enum class DernSize(val wireName: String, val label: String) {
    Default("default", "Default"),
    Compact("compact", "Compact"),
    ;

    companion object {
        /** Parses a stored wire name; null when unknown. */
        fun fromWire(raw: String?): DernSize? = entries.firstOrNull { it.wireName == raw }
    }
}

/**
 * The measures that change with [DernSize]. Buttons keep their 48 dp touch
 * target in both, and text still follows the phone's own font size.
 */
data class DernMetrics(
    /** An item's tile in a list. */
    val tile: Dp,
    /** An item's tile above its own screen. */
    val largeTile: Dp,
    /** An item's tile in the favourites strip. */
    val stripTile: Dp,
    /** The least height of a row; two lines of text make it taller. */
    val row: Dp,
    /** The space above and below a row's content. */
    val rowPadding: Dp,
    /** The space between a row's tile and its text. */
    val rowGap: Dp,
    /** The least height of a field with its label. */
    val field: Dp,
    val screenTitle: TextUnit,
    val itemTitle: TextUnit,
    val rowTitle: TextUnit,
    val rowTitleLine: TextUnit,
    val rowText: TextUnit,
    val rowTextLine: TextUnit,
) {
    companion object {
        /** The measures of [size]. */
        fun of(size: DernSize): DernMetrics = when (size) {
            DernSize.Default -> DefaultMetrics
            DernSize.Compact -> CompactMetrics
        }
    }
}

private val DefaultMetrics = DernMetrics(
    tile = 40.dp,
    largeTile = 52.dp,
    stripTile = 50.dp,
    row = 52.dp,
    rowPadding = 9.dp,
    rowGap = 14.dp,
    field = 58.dp,
    screenTitle = 24.sp,
    itemTitle = 22.sp,
    rowTitle = 16.sp,
    rowTitleLine = 21.sp,
    rowText = 14.sp,
    rowTextLine = 19.sp,
)

private val CompactMetrics = DernMetrics(
    tile = 32.dp,
    largeTile = 44.dp,
    stripTile = 44.dp,
    row = 48.dp,
    rowPadding = 6.dp,
    rowGap = 12.dp,
    field = 50.dp,
    screenTitle = 22.sp,
    itemTitle = 20.sp,
    rowTitle = 15.sp,
    rowTitleLine = 19.sp,
    rowText = 13.sp,
    rowTextLine = 17.sp,
)

/** The measures of the size the user chose. */
val LocalDernMetrics = staticCompositionLocalOf { DernMetrics.of(DernSize.Default) }

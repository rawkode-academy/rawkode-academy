package academy.rawkode.sough

import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.automirrored.filled.List
import androidx.compose.material.icons.filled.*
import androidx.compose.material3.*
import androidx.compose.runtime.Composable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.RectangleShape
import androidx.compose.ui.graphics.SolidColor
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.graphics.vector.path
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp

internal val PauseIcon: ImageVector by lazy {
    ImageVector.Builder("Pause", 24.dp, 24.dp, 24f, 24f).path(fill = SolidColor(Color.Black)) {
        moveTo(6f, 19f); horizontalLineToRelative(4f); verticalLineTo(5f); horizontalLineTo(6f); close()
        moveTo(14f, 5f); verticalLineToRelative(14f); horizontalLineToRelative(4f); verticalLineTo(5f); close()
    }.build()
}

private fun glyph(name: String, build: androidx.compose.ui.graphics.vector.PathBuilder.() -> Unit) =
    ImageVector.Builder(name, 24.dp, 24.dp, 24f, 24f).path(fill = SolidColor(Color.Black), pathBuilder = build).build()

internal val UpNextIcon: ImageVector by lazy {
    glyph("UpNext") {
        moveTo(3f, 6f); horizontalLineTo(14f); verticalLineToRelative(2f); horizontalLineTo(3f); close()
        moveTo(3f, 11f); horizontalLineTo(14f); verticalLineToRelative(2f); horizontalLineTo(3f); close()
        moveTo(3f, 16f); horizontalLineTo(10f); verticalLineToRelative(2f); horizontalLineTo(3f); close()
        moveTo(16f, 9f); lineTo(22f, 14f); lineTo(16f, 19f); close()
    }
}

internal val LibraryIcon: ImageVector by lazy {
    glyph("Library") {
        moveTo(4f, 4f); horizontalLineTo(8f); verticalLineTo(20f); horizontalLineTo(4f); close()
        moveTo(10f, 4f); horizontalLineTo(14f); verticalLineTo(20f); horizontalLineTo(10f); close()
        moveTo(15.6f, 5.4f); lineTo(19.4f, 4.4f); lineTo(23f, 18.6f); lineTo(19.2f, 19.6f); close()
    }
}

internal fun formatClock(ms: Long): String {
    val total = (ms / 1000).coerceAtLeast(0)
    val h = total / 3600
    val m = total % 3600 / 60
    val s = total % 60
    return if (h > 0) "%d:%02d:%02d".format(h, m, s) else "%d:%02d".format(m, s)
}

/** One article or episode. The dot marks unread; read and played items fade back. */
@Composable
internal fun ItemRow(
    feed: String, title: String, meta: String, unread: Boolean, faded: Boolean = false, note: String? = null,
    artworkUrl: String? = null, audio: Boolean = false, onClick: () -> Unit, trailing: (@Composable () -> Unit)? = null,
) {
    Column {
    Row(Modifier.fillMaxWidth().clickable(onClick = onClick).padding(start = 16.dp, end = 8.dp, top = 12.dp, bottom = 12.dp),
        verticalAlignment = Alignment.Top) {
        Box(Modifier.padding(top = 7.dp).size(8.dp).clip(CircleShape)
            .background(if (unread) MaterialTheme.colorScheme.primary else Color.Transparent))
        Spacer(Modifier.width(10.dp))
        Artwork(artworkUrl, audio)
        Spacer(Modifier.width(12.dp))
        Column(Modifier.weight(1f)) {
            Text(feed, style = MaterialTheme.typography.labelMedium,
                color = if (unread) MaterialTheme.colorScheme.primary else MaterialTheme.colorScheme.onSurfaceVariant,
                maxLines = 1, overflow = TextOverflow.Ellipsis)
            Spacer(Modifier.height(2.dp))
            Text(title, style = MaterialTheme.typography.titleMedium, maxLines = 3, overflow = TextOverflow.Ellipsis,
                fontWeight = if (unread) FontWeight.SemiBold else FontWeight.Normal,
                color = if (faded) MaterialTheme.colorScheme.onSurfaceVariant else MaterialTheme.colorScheme.onSurface)
            note?.let {
                Spacer(Modifier.height(4.dp))
                Text(it, style = MaterialTheme.typography.labelMedium, color = MaterialTheme.colorScheme.tertiary)
            }
            if (meta.isNotEmpty()) {
                Spacer(Modifier.height(4.dp))
                Text(meta, style = MaterialTheme.typography.bodySmall, color = MaterialTheme.colorScheme.onSurfaceVariant)
            }
        }
        trailing?.let { Spacer(Modifier.width(4.dp)); it() }
    }
    HorizontalDivider(Modifier.padding(start = 34.dp), color = MaterialTheme.colorScheme.outlineVariant)
    }
}

@Composable
internal fun SearchField(value: String, label: String, onChange: (String) -> Unit) {
    val transparent = Color.Transparent
    val fill = MaterialTheme.colorScheme.surfaceContainerHigh
    TextField(value, onChange, Modifier.fillMaxWidth().padding(horizontal = 16.dp, vertical = 8.dp), singleLine = true,
        placeholder = { Text(label) }, leadingIcon = { Icon(Icons.Default.Search, null) },
        shape = MaterialTheme.shapes.medium,
        colors = TextFieldDefaults.colors(focusedIndicatorColor = transparent, unfocusedIndicatorColor = transparent,
            disabledIndicatorColor = transparent, focusedContainerColor = fill, unfocusedContainerColor = fill))
}

@Composable
internal fun ShelfNavigation(selected: Shelf, queueCount: Int, select: (Shelf) -> Unit) {
    NavigationBar {
        listOf(
            Shelf.Unread to Icons.Default.Home,
            Shelf.Episodes to Icons.Default.PlayArrow,
            Shelf.Queue to UpNextIcon,
            Shelf.Library to LibraryIcon,
            Shelf.Settings to Icons.Default.Settings,
        ).forEach { (shelf, image) ->
            NavigationBarItem(selected == shelf, { select(shelf) },
                colors = NavigationBarItemDefaults.colors(
                    selectedIconColor = MaterialTheme.colorScheme.primary, selectedTextColor = MaterialTheme.colorScheme.primary,
                    indicatorColor = MaterialTheme.colorScheme.primaryContainer,
                    unselectedIconColor = MaterialTheme.colorScheme.onSurfaceVariant,
                    unselectedTextColor = MaterialTheme.colorScheme.onSurfaceVariant),
                icon = {
                    if (shelf == Shelf.Queue && queueCount > 0) BadgedBox({ Badge(Modifier.offset(x = 8.dp)) { Text("$queueCount") } }) { Icon(image, null) }
                    else Icon(image, null)
                },
                label = { Text(shelf.title, maxLines = 1) })
        }
    }
}

/** Collapsed player: progress line, title and a single round play button. */
@Composable
internal fun MiniPlayer(
    title: String, subtitle: String, playing: Boolean, enabled: Boolean, progress: Float,
    toggle: () -> Unit, open: () -> Unit,
) {
    Surface(Modifier.padding(horizontal = 8.dp, vertical = 6.dp), color = MaterialTheme.colorScheme.surfaceContainerHigh,
        shape = MaterialTheme.shapes.medium, shadowElevation = 8.dp) {
        Column {
            LinearProgressIndicator({ progress.coerceIn(0f, 1f) }, Modifier.fillMaxWidth().height(3.dp),
                color = MaterialTheme.colorScheme.primary, trackColor = MaterialTheme.colorScheme.outlineVariant,
                gapSize = 0.dp, drawStopIndicator = {})
            Row(Modifier.fillMaxWidth().clickable(onClick = open).padding(start = 16.dp, end = 12.dp, top = 10.dp, bottom = 10.dp),
                verticalAlignment = Alignment.CenterVertically) {
                Column(Modifier.weight(1f)) {
                    Text(title, style = MaterialTheme.typography.titleMedium, maxLines = 1, overflow = TextOverflow.Ellipsis)
                    if (subtitle.isNotEmpty()) Text(subtitle, style = MaterialTheme.typography.bodySmall,
                        color = MaterialTheme.colorScheme.onSurfaceVariant, maxLines = 1)
                }
                FilledIconButton(toggle, enabled = enabled) {
                    Icon(if (playing) PauseIcon else Icons.Default.PlayArrow, if (playing) "Pause" else "Play")
                }
            }
        }
    }
}

@Composable
internal fun ArticleHeader(feed: String, title: String) {
    Column(Modifier.padding(bottom = 16.dp)) {
        Text(feed, style = MaterialTheme.typography.labelLarge, color = MaterialTheme.colorScheme.primary)
        Spacer(Modifier.height(6.dp))
        Text(title, style = MaterialTheme.typography.headlineMedium)
    }
}

/**
 * Swipe actions for a list row. The row always springs back: the lists reorder
 * or fade the item themselves once the action lands. A null action disables
 * that direction.
 */
@OptIn(ExperimentalMaterial3Api::class)
@Composable
internal fun SwipeRow(
    start: SwipeAction?, end: SwipeAction?, content: @Composable () -> Unit,
) {
    if (start == null && end == null) return content()
    val state = rememberSwipeToDismissBoxState(confirmValueChange = { value ->
        when (value) {
            SwipeToDismissBoxValue.StartToEnd -> start?.run()
            SwipeToDismissBoxValue.EndToStart -> end?.run()
            SwipeToDismissBoxValue.Settled -> Unit
        }
        false
    })
    SwipeToDismissBox(state, enableDismissFromStartToEnd = start != null, enableDismissFromEndToStart = end != null,
        backgroundContent = {
            val action = when (state.dismissDirection) {
                SwipeToDismissBoxValue.StartToEnd -> start
                SwipeToDismissBoxValue.EndToStart -> end
                else -> null
            }
            if (action != null) Row(Modifier.fillMaxSize().background(MaterialTheme.colorScheme.primaryContainer)
                .padding(horizontal = 20.dp), verticalAlignment = Alignment.CenterVertically,
                horizontalArrangement = if (state.dismissDirection == SwipeToDismissBoxValue.StartToEnd) Arrangement.Start else Arrangement.End) {
                Icon(action.icon, null, tint = MaterialTheme.colorScheme.onPrimaryContainer)
                Spacer(Modifier.width(8.dp))
                Text(action.label, color = MaterialTheme.colorScheme.onPrimaryContainer, style = MaterialTheme.typography.labelLarge)
            }
        }) { Surface(color = MaterialTheme.colorScheme.background) { content() } }
}

internal class SwipeAction(val label: String, val icon: ImageVector, val run: () -> Unit)

/** Square cover for a row. The type icon sits underneath so a missing or slow image still says article or episode. */
@Composable
internal fun Artwork(url: String?, audio: Boolean, size: androidx.compose.ui.unit.Dp = 56.dp) {
    Box(Modifier.size(size).clip(MaterialTheme.shapes.small).background(MaterialTheme.colorScheme.surfaceContainerHigh),
        contentAlignment = Alignment.Center) {
        Icon(if (audio) Icons.Default.PlayArrow else Icons.AutoMirrored.Filled.List, null,
            tint = MaterialTheme.colorScheme.onSurfaceVariant)
        if (!url.isNullOrBlank()) coil3.compose.AsyncImage(url, null, Modifier.fillMaxSize(),
            contentScale = androidx.compose.ui.layout.ContentScale.Crop)
    }
}

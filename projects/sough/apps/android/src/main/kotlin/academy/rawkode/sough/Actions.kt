package academy.rawkode.sough

import academy.rawkode.sough.core.*
import android.content.Intent
import android.net.Uri
import androidx.compose.foundation.*
import androidx.compose.foundation.layout.*
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.filled.*
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.material3.*
import androidx.compose.runtime.*
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.unit.dp

@Composable
internal fun Strip(inset: androidx.compose.ui.unit.Dp = 16.dp, content: @Composable RowScope.() -> Unit) {
    Row(Modifier.fillMaxWidth().horizontalScroll(rememberScrollState()).padding(horizontal = inset),
        horizontalArrangement = Arrangement.spacedBy(6.dp), content = content)
}

/** Secondary action: an outlined chip, so toolbars read as one family. */
@Composable
internal fun ActionChip(label: String, enabled: Boolean = true, icon: ImageVector? = null, onClick: () -> Unit) {
    AssistChip(onClick, { Text(label) }, enabled = enabled,
        leadingIcon = icon?.let { { Icon(it, null, Modifier.size(18.dp)) } })
}

@Composable
internal fun Confirm(label: String, detail: String, enabled: Boolean = true, action: () -> Unit) {
    var open by remember { mutableStateOf(false) }
    ActionChip(label, enabled) { open = true }
    if (open) AlertDialog(
        shape = MaterialTheme.shapes.large,
        onDismissRequest = { open = false },
        title = { Text(label) }, text = { Text(detail) },
        confirmButton = { Button({ open = false; action() }, enabled = enabled, shape = MaterialTheme.shapes.small) { Text(label) } },
        dismissButton = { TextButton({ open = false }) { Text("Cancel") } },
    )
}

@Composable
internal fun <T> Choice(label: String, value: T, values: List<T>, showValue: Boolean = true, update: (T) -> Unit) {
    var show by remember { mutableStateOf(false) }
    Box {
        AssistChip({ show = true }, { Text(if (showValue) "$label · $value" else label) },
            trailingIcon = { Icon(Icons.Default.ArrowDropDown, null, tint = MaterialTheme.colorScheme.onSurfaceVariant) })
        DropdownMenu(show, { show = false }) {
            values.forEach { choice ->
                DropdownMenuItem({ Text(choice.toString()) }, { show = false; update(choice) })
            }
        }
    }
}

@Composable
internal fun Link(url: String?, w: WorkspaceModel) {
    val context = LocalContext.current
    val uri = url?.let(Uri::parse) ?: return
    if (uri.scheme !in listOf("https", "http") || uri.host.isNullOrEmpty()) return
    fun launch(intent: Intent) {
        runCatching { context.startActivity(intent) }.onFailure { w.message = "No app could open the link." }
    }
    ActionChip("Open link", icon = Icons.Default.Info) { launch(Intent(Intent.ACTION_VIEW, uri).addCategory(Intent.CATEGORY_BROWSABLE)) }
    ActionChip("Share", icon = Icons.Default.Share) {
        launch(Intent.createChooser(Intent(Intent.ACTION_SEND).setType("text/plain")
            .putExtra(Intent.EXTRA_TEXT, url), "Share"))
    }
}

@Composable
internal fun SourceEditor(source: Source?, w: WorkspaceModel, close: () -> Unit) {
    val feed = w.subscriptions.find { it.id == source?.id }
    var name by remember { mutableStateOf(feed?.customTitle.orEmpty()) }
    var groups by remember { mutableStateOf(feed?.folderIds.orEmpty()) }
    var kind by remember { mutableStateOf(feed?.kind) }
    var speed by remember { mutableStateOf(feed?.playbackSpeedMillis ?: 0u) }
    var download by remember { mutableStateOf(feed?.autoDownload == true) }
    val folder = source?.folder == true
    AlertDialog(
        shape = MaterialTheme.shapes.large,
        onDismissRequest = close,
        title = { Text(source?.title ?: "Add feed") },
        text = {
            Column(Modifier.verticalScroll(rememberScrollState())) {
                if (!folder) {
                    feed?.let { Text(it.feedUrl) }
                    OutlinedTextField(name, { name = it }, singleLine = true,
                        label = { Text(if (feed == null) "Feed or YouTube URL" else "Custom title") })
                    w.folders.forEach { group ->
                        FilterChip(group.id in groups, {
                            groups = if (group.id in groups) groups - group.id else groups + group.id
                        }, { Text(group.name) })
                    }
                    Choice("Kind", kind ?: FeedKindDto.MIXED, FeedKindDto.entries) { kind = it }
                    if (feed != null) {
                        Choice("Speed ×1000 (0 inherits)", speed, rates + 0u) { speed = it }
                        FilterChip(download, { download = !download }, { Text("Auto-download") })
                        TextButton({ w.refreshFeeds(feed.id); close() }) { Text("Refresh feed") }
                        Confirm("Mark feed read", "Mark every item in this feed read?", !w.busy) {
                            w.edit { markFeedRead(feed.id) }
                            close()
                        }
                    }
                }
                if (source != null) Confirm(if (folder) "Delete folder" else "Unsubscribe", source.title, !w.busy) {
                    w.edit { if (folder) deleteFolder(source.id) else unsubscribeFeed(source.id) }
                    close()
                }
            }
        },
        confirmButton = {
            if (!folder) Button(shape = MaterialTheme.shapes.small, onClick = {
                if (feed == null) w.subscribe(name, groups, kind)
                else w.edit { updateSubscription(feed.id, SubscriptionUpdate(name, groups, download, speed, kind)) }
                close()
            }, enabled = !w.busy && (feed != null || (source == null && name.isNotBlank()))) {
                Text(if (source == null) "Subscribe" else "Save")
            }
        },
        dismissButton = { TextButton(close) { Text("Close") } },
    )
}

internal val rates = listOf(500u, 750u, 1000u, 1250u, 1500u, 1750u, 2000u, 2500u, 3000u)

@Composable
internal fun StoryActions(row: Story, queue: List<Story>, w: WorkspaceModel, player: Playback) {
    val id = row.id
    val item = row.item
    val save = w.saved.find { it.id == id }
    val index = queue.indexOfFirst { it.id == id }
    Strip(0.dp) {
        ActionChip(if (save?.bookmark == true) "Remove bookmark" else "Bookmark", !w.busy, if (save?.bookmark == true) Icons.Default.Favorite else Icons.Default.FavoriteBorder) { w.edit { toggleBookmark(id, save?.bookmark != true) } }
        ActionChip(if (save?.readLater == true) "Remove from later" else "Read later", !w.busy, Icons.Default.DateRange) { w.edit { readLater(id, save?.readLater != true) } }
        Link(item?.link ?: row.saved?.link, w)
        if (item != null) {
            ActionChip(if (item.isRead) "Mark unread" else "Mark read", !w.busy, Icons.Default.Check) { w.edit { markItemRead(id, !item.isRead) } }
            if (item.publishedAt > (w.cutoff ?: 0)) Confirm("Caught up to here",
                "Treat this and everything published before it as caught up? Only this boundary syncs across devices; " +
                    "played and read marks stay on this device.", !w.busy) { w.catchUp(item.publishedAt) }
        }
    }
    if (row.audio && item != null) Strip(0.dp) {
        val playing = player.activeId == id && player.playing
        Button({ player.toggle(id) }, enabled = player.connected, shape = MaterialTheme.shapes.small) {
            Icon(if (playing) PauseIcon else Icons.Default.PlayArrow, null, Modifier.size(18.dp))
            Spacer(Modifier.width(6.dp))
            Text(if (playing) "Pause" else "Play")
        }
        if (index < 0) {
            ActionChip("Play next", !w.busy) { w.edit { enqueueItem(id, true) } }
            ActionChip("Queue", !w.busy, Icons.Default.Add) { w.edit { enqueueItem(id, false) } }
        } else {
            ActionChip("Remove from queue", !w.busy, Icons.Default.Close) { w.edit { removeFromQueue(id) } }
        }
        if (item.downloadedPath == null) {
            ActionChip("Download", !w.busy, Icons.Default.KeyboardArrowDown) { w.runAction { downloadEpisode(id) } }
        } else Confirm("Delete download", row.title, !w.busy && player.activeId != id) {
            w.runAction { deleteDownload(id) }
        }
        ActionChip(if (item.isPlayed) "Mark unplayed" else "Mark played", !w.busy, Icons.Default.Check) {
            if (id == player.activeId) player.markPlayed()
            else w.edit {
                updatePlaybackProgress(id, if (item.isPlayed) item.positionMs else 0uL, item.durationMs, !item.isPlayed)
            }
        }
    }
}

@Composable
internal fun QueueActions(id: String, queue: List<Story>, w: WorkspaceModel) {
    val ids = queue.map { it.id }
    val index = ids.indexOf(id)
    fun move(to: Int) = w.edit {
        if (listQueue().map { it.id } == ids) {
            reorderQueue(ids.toMutableList().apply { removeAt(index); add(to, id) })
        }
    }
    Strip {
        ActionChip("Move up", !w.busy && index > 0, Icons.Default.KeyboardArrowUp) { move(index - 1) }
        ActionChip("Move down", !w.busy && index < ids.lastIndex, Icons.Default.KeyboardArrowDown) { move(index + 1) }
        ActionChip("Remove", !w.busy, Icons.Default.Delete) { w.edit { removeFromQueue(id) } }
    }
}

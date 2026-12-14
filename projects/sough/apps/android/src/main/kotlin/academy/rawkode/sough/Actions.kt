package academy.rawkode.sough

import academy.rawkode.sough.core.*
import android.content.Intent
import android.net.Uri
import androidx.compose.foundation.*
import androidx.compose.foundation.layout.*
import androidx.compose.material.icons.filled.ArrowDropDown
import androidx.compose.material3.*
import androidx.compose.runtime.*
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.unit.dp

@Composable
internal fun Strip(content: @Composable RowScope.() -> Unit) {
    Row(Modifier.fillMaxWidth().horizontalScroll(rememberScrollState()).padding(horizontal = 8.dp),
        horizontalArrangement = Arrangement.spacedBy(6.dp), content = content)
}

@Composable
internal fun Confirm(label: String, detail: String, enabled: Boolean = true, action: () -> Unit) {
    var open by remember { mutableStateOf(false) }
    TextButton({ open = true }, enabled = enabled) { Text(label) }
    if (open) AlertDialog(
        onDismissRequest = { open = false },
        title = { Text(label) }, text = { Text(detail) },
        confirmButton = { Button({ open = false; action() }, enabled = enabled) { Text(label) } },
        dismissButton = { TextButton({ open = false }) { Text("Cancel") } },
    )
}

@Composable
internal fun <T> Choice(label: String, value: T, values: List<T>, showValue: Boolean = true, update: (T) -> Unit) {
    var show by remember { mutableStateOf(false) }
    Box {
        AssistChip({ show = true }, { Text(if (showValue) "$label · $value" else label) },
            trailingIcon = { Icon(androidx.compose.material.icons.Icons.Default.ArrowDropDown, null) })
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
    TextButton({ launch(Intent(Intent.ACTION_VIEW, uri).addCategory(Intent.CATEGORY_BROWSABLE)) }) { Text("Open link") }
    TextButton({
        launch(Intent.createChooser(Intent(Intent.ACTION_SEND).setType("text/plain")
            .putExtra(Intent.EXTRA_TEXT, url), "Share"))
    }) { Text("Share") }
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
            if (!folder) Button({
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
    Strip {
        TextButton({ w.edit { toggleBookmark(id, save?.bookmark != true) } }, enabled = !w.busy) {
            Text(if (save?.bookmark == true) "Remove bookmark" else "Bookmark")
        }
        TextButton({ w.edit { readLater(id, save?.readLater != true) } }, enabled = !w.busy) {
            Text(if (save?.readLater == true) "Remove from later" else "Read later")
        }
        Link(item?.link ?: row.saved?.link, w)
        if (item != null) {
            TextButton({ w.edit { markItemRead(id, !item.isRead) } }, enabled = !w.busy) {
                Text(if (item.isRead) "Mark unread" else "Mark read")
            }
        }
    }
    if (row.audio && item != null) Strip {
        TextButton({ player.toggle(id) }, enabled = player.connected) {
            Text(if (player.activeId == id && player.playing) "Pause" else "Play")
        }
        if (index < 0) {
            TextButton({ w.edit { enqueueItem(id, true) } }, enabled = !w.busy) { Text("Play next") }
            TextButton({ w.edit { enqueueItem(id, false) } }, enabled = !w.busy) { Text("Queue") }
        } else {
            TextButton({ w.edit { removeFromQueue(id) } }, enabled = !w.busy) { Text("Remove from queue") }
        }
        if (item.downloadedPath == null) {
            TextButton({ w.runAction { downloadEpisode(id) } }, enabled = !w.busy) { Text("Download") }
        } else Confirm("Delete download", row.title, !w.busy && player.activeId != id) {
            w.runAction { deleteDownload(id) }
        }
        TextButton({
            if (id == player.activeId) player.markPlayed()
            else w.edit {
                updatePlaybackProgress(id, if (item.isPlayed) item.positionMs else 0uL, item.durationMs, !item.isPlayed)
            }
        }, enabled = !w.busy) { Text(if (item.isPlayed) "Mark unplayed" else "Mark played") }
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
        TextButton({ move(index - 1) }, enabled = !w.busy && index > 0) { Text("Move up") }
        TextButton({ move(index + 1) }, enabled = !w.busy && index < ids.lastIndex) { Text("Move down") }
        TextButton({ w.edit { removeFromQueue(id) } }, enabled = !w.busy) { Text("Remove") }
    }
}

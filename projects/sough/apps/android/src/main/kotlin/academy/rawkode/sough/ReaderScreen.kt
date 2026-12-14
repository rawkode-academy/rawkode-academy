package academy.rawkode.sough

import androidx.activity.compose.BackHandler
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.lazy.rememberLazyListState
import androidx.compose.foundation.text.selection.SelectionContainer
import androidx.compose.material3.*
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.automirrored.filled.ArrowBack
import androidx.compose.material.icons.automirrored.filled.List
import androidx.compose.material.icons.filled.*
import androidx.compose.runtime.*
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.ui.Modifier
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp

@OptIn(ExperimentalMaterial3Api::class, ExperimentalLayoutApi::class)
@Composable
internal fun ReaderScreen(state: ReaderState, model: ReaderModel, playback: Playback, w: WorkspaceModel) {
    val filter = state.filter
    val library = state.library
    val show = filter.source?.podcast == true
    val secondary = filter.shelf in listOf(Shelf.Articles, Shelf.Videos, Shelf.Downloads, Shelf.Saved)
    val nested = state.story != null || filter.source != null
    var adding by rememberSaveable { mutableStateOf(false) }
    var editing by remember { mutableStateOf<Source?>(null) }
    var folder by remember { mutableStateOf("") }
    BackHandler(nested || secondary) { model.back() }
    if (adding || editing != null) SourceEditor(editing, w) { adding = false; editing = null }
    AccountPrompts(w)
    w.pending?.let { (ids, episodes) ->
        val label = if (episodes) "played" else "read"
        AlertDialog(onDismissRequest = { w.pending = null },
            title = { Text("Mark ${ids.size} items $label?") },
            text = { Text("Includes matches beyond the loaded page.") },
            dismissButton = { TextButton({ w.pending = null }) { Text("Cancel") } },
            confirmButton = { Button({
                w.pending = null
                w.edit {
                    ids.forEach { id ->
                        if (episodes) updatePlaybackProgress(id, 0uL, null, true) else markItemRead(id, true)
                    }
                }
            }, enabled = !w.busy && ids.isNotEmpty()) { Text("Mark $label") } })
    }
    LaunchedEffect(state.story?.id) { w.readChapters(state.story?.id) }
    Scaffold(
        topBar = {
            TopAppBar(
                title = {
                    Text(
                        state.story?.feed ?: filter.source?.title ?: filter.shelf.title,
                        maxLines = 1,
                        overflow = TextOverflow.Ellipsis,
                    )
                },
                navigationIcon = {
                    if (nested || secondary) IconButton(onClick = model::back) { Icon(Icons.AutoMirrored.Filled.ArrowBack, "Back") }
                },
                actions = {
                    if (show && state.story == null) {
                        TextButton({ editing = filter.source }) { Text("Show settings") }
                    }
                    if (!nested && filter.shelf in listOf(Shelf.Unread, Shelf.Episodes, Shelf.Library)) TextButton(onClick = { adding = true }, enabled = !state.saving) {
                        Text("Add feed")
                    }
                },
            )
        },
        bottomBar = {
            Column {
                PlayerBar(playback, library.queue, w)
                if (!nested && !WindowInsets.isImeVisible) {
                    NavigationBar {
                        listOf(
                            Shelf.Unread to Icons.Default.Home,
                            Shelf.Episodes to Icons.Default.PlayArrow,
                            Shelf.Queue to Icons.AutoMirrored.Filled.List,
                            Shelf.Library to Icons.Default.FavoriteBorder,
                            Shelf.Settings to Icons.Default.Settings,
                        ).forEach { (shelf, image) ->
                            val selected = filter.shelf == shelf || (secondary && shelf == Shelf.Library)
                            NavigationBarItem(selected, { model.refresh(Filter(shelf)) },
                                icon = { Icon(image, null) },
                                label = {
                                    val count = if (shelf == Shelf.Queue) " (${library.queue.size})" else ""
                                    Text(shelf.title + count, maxLines = 1, overflow = TextOverflow.Ellipsis)
                                })
                        }
                    }
                }
            }
        },
    ) { padding ->
        Column(Modifier.padding(padding)) {
            w.message?.let { message ->
                TextButton({ w.message = null }) { Text("$message  ×") }
            }
            if (state.loading || state.saving || w.busy) LinearProgressIndicator(Modifier.fillMaxWidth())
            if (playback.error) Text("Playback unavailable", Modifier.padding(16.dp))
            state.error?.let {
                Text(it, Modifier.padding(horizontal = 16.dp), color = MaterialTheme.colorScheme.error)
                TextButton(onClick = { model.refresh() }) { Text("Reload library") }
            }
            val list = key(filter.shelf, filter.source, filter.unread, filter.playedOnly) { rememberLazyListState() }
            val queuedIds = remember(library.queue) { library.queue.mapTo(mutableSetOf()) { it.id } }
            val story = state.story
            if (filter.shelf == Shelf.Settings) {
                Settings(w, playback)
            } else if (story != null) {
                LazyColumn(contentPadding = PaddingValues(20.dp)) {
                    item {
                        Text(story.title, style = MaterialTheme.typography.headlineMedium)
                        StoryActions(w.selected?.takeIf { it.id == story.id } ?: story, library.queue, w, playback)
                        library.stories.firstOrNull { it.id != story.id && it.item?.isRead == false && !it.audio }?.let { next ->
                            TextButton({ model.open(next) }) { Text("Next unread · ${next.title}") }
                        }
                        if (story.audio) w.chapters.forEach { chapter ->
                            TextButton({ playback.seek(chapter.startMs.toLong()) }, enabled = playback.activeId == story.id) {
                                Text(chapter.title)
                            }
                        }
                        Spacer(Modifier.height(16.dp))
                    }
                    item {
                        SelectionContainer {
                            Text(state.text.orEmpty(), style = MaterialTheme.typography.bodyLarge)
                        }
                    }
                }
            } else {
                val rows = library.stories
                val rankable = filter.shelf == Shelf.Articles || filter.shelf == Shelf.Unread
                val ordered = if (!rankable) rows else rows.sortedBy {
                    when (w.ranks[it.id]?.substringBefore('|')?.trim()) {
                        "Worth reading" -> 0
                        "Maybe" -> 1
                        "Low priority" -> 3
                        else -> 2
                    }
                }
                LazyColumn(state = list) {
                    item {
                        if (filter.shelf == Shelf.Queue) {
                            Confirm("Clear queue", "Remove every episode from Up Next?", !w.busy && rows.isNotEmpty()) {
                                w.edit { clearQueue() }
                            }
                        } else {
                            if (!nested && filter.shelf == Shelf.Library) {
                                FlowRow(Modifier.fillMaxWidth().padding(horizontal = 16.dp),
                                    horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                                    listOf(Shelf.Articles, Shelf.Videos, Shelf.Saved, Shelf.Downloads).forEach { shelf ->
                                        FilledTonalButton({ model.refresh(Filter(shelf)) }) { Text(shelf.title) }
                                    }
                                }
                            }
                            if (filter.shelf == Shelf.Unread) w.totals?.let {
                                Text("${it.articles} articles · ${it.episodes} episodes · ${it.videos} videos",
                                    Modifier.padding(horizontal = 16.dp))
                            }
                            OutlinedTextField(filter.query, { model.refresh(filter.copy(query = it, limit = 50)) },
                                Modifier.fillMaxWidth().padding(horizontal = 16.dp), singleLine = true, label = { Text(if (show) "Search episodes" else "Search") })
                            Strip {
                                if (show) {
                                    listOf("All", "New", "Played").forEach { label ->
                                        val newOnly = label == "New"
                                        val played = label == "Played"
                                        FilterChip(filter.unread == newOnly && filter.playedOnly == played, {
                                            model.refresh(filter.copy(unread = newOnly, playedOnly = played, limit = 50))
                                        }, { Text(label) })
                                    }
                                } else if (filter.shelf == Shelf.Saved) {
                                    FilterChip(filter.laterOnly, { model.refresh(filter.copy(laterOnly = !filter.laterOnly)) },
                                        { Text("Read later") })
                                } else if (filter.shelf != Shelf.Unread && (nested || filter.shelf != Shelf.Library)) {
                                    FilterChip(filter.unread, { model.refresh(filter.copy(unread = !filter.unread)) },
                                        { Text("Unread only") })
                                }
                                TextButton({ w.refreshFeeds(filter.source?.takeUnless { it.folder }?.id) },
                                    enabled = !w.busy) { Text("Refresh") }
                                if (rankable) TextButton({ w.rank(rows) }, enabled = !w.busy) { Text("Rank on device") }
                                if (filter.shelf == Shelf.Articles) {
                                    FilterChip(filter.bookmarks, {
                                        model.refresh(filter.copy(bookmarks = !filter.bookmarks, unread = false))
                                    }, { Text("Bookmarks") })
                                }
                                if (rows.isNotEmpty() && filter.shelf !in listOf(Shelf.Saved, Shelf.Downloads)) {
                                    val label = if (show || filter.shelf == Shelf.Episodes) "Mark played" else "Mark read"
                                    Choice(label, "Age", listOf("All", "1 day", "7 days", "30 days")) {
                                        if (!w.busy) w.previewBulk(filter, it.substringBefore(" ").toIntOrNull() ?: 0)
                                    }
                                }
                            }
                            if (!nested && filter.shelf == Shelf.Library) Strip {
                                OutlinedTextField(folder, { folder = it }, singleLine = true, label = { Text("Folder name") })
                                TextButton({
                                    val name = folder.trim()
                                    w.edit { upsertFolder(name, null) }
                                    folder = ""
                                }, enabled = !w.busy && folder.isNotBlank()) { Text("Add folder") }
                            }
                        }
                    }
                    items(library.sources, key = { it.id }) { source ->
                        ListItem(
                            headlineContent = { Text(source.title) },
                            overlineContent = {
                                val count = if (!source.folder) w.counts[source.id]?.toInt() ?: 0
                                    else w.subscriptions.filter { source.id in it.folderIds }.sumOf { w.counts[it.id]?.toInt() ?: 0 }
                                Text((if (source.folder) "Folder" else "Feed") + " · $count new")
                            },
                            trailingContent = { TextButton({ editing = source }) { Text("Edit") } },
                            modifier = Modifier.clickable { model.refresh(Filter(Shelf.Library, source)) },
                        )
                    }
                    items(ordered, key = { it.id }) { row ->
                        val queued = row.id in queuedIds
                        ListItem(
                            overlineContent = { Text(row.feed, maxLines = 1, overflow = TextOverflow.Ellipsis) },
                            headlineContent = { Text(row.title) },
                            supportingContent = {
                                w.ranks[row.id]?.let { Text(it) }
                                row.item?.let {
                                    val date = java.text.DateFormat.getDateInstance().format(java.util.Date(it.publishedAt * 1000))
                                    val status = when {
                                        it.isPlayed -> "Played · "
                                        show && it.publishedAt <= (w.cutoff ?: -1) -> "Older · "
                                        it.isRead -> "Read · "
                                        else -> ""
                                    }
                                    Text(status + date +
                                        (if (it.downloadedPath != null) " · Downloaded" else "") +
                                        (if (it.positionMs > 0uL) " · ${it.positionMs / 1000uL}s" else ""))
                                }
                            },
                            modifier = Modifier.clickable { model.open(row) },
                            trailingContent = {
                                if (queued || (show && row.audio)) {
                                    TextButton(onClick = { playback.toggle(row.id) }, enabled = playback.connected) {
                                        val pause = playback.activeId == row.id && playback.playing && !playback.error
                                        Text(if (pause) "Pause" else "Play")
                                    }
                                } else if (row.audio) {
                                    TextButton(onClick = { w.edit { enqueueItem(row.id, false) } }, enabled = !w.busy) {
                                        Text("Queue")
                                    }
                                }
                            },
                        )
                        if (filter.shelf == Shelf.Queue) QueueActions(row.id, library.queue, w)
                        HorizontalDivider()
                    }
                    if (library.hasMore) item {
                        TextButton(onClick = { model.refresh(filter.copy(limit = filter.limit + 50)) }) {
                            Text("Show more")
                        }
                    }
                    if (!state.loading && state.error == null && library.sources.isEmpty() && library.stories.isEmpty()) {
                        item {
                            Text(
                                when (filter.shelf) {
                                    Shelf.Unread -> "Nothing unread. Add a feed or browse your library."
                                    Shelf.Episodes -> "No cached episodes."
                                    Shelf.Queue -> "Queue an episode from Episodes to play it here."
                                    Shelf.Library -> when {
                                        filter.query.isNotBlank() -> "No matching items."
                                        show && filter.playedOnly -> "No played episodes. Choose All to browse this show."
                                        show && filter.unread -> "No new episodes. Choose All for older episodes."
                                        show -> "No cached episodes. Refresh to check the publisher’s feed."
                                        nested -> "No cached items."
                                        else -> "Add a feed to get started."
                                    }
                                    else -> if (filter.query.isEmpty()) "Nothing here yet." else "No matches."
                                },
                                Modifier.padding(24.dp),
                            )
                            if (show) Button({
                                if (filter.unread || filter.playedOnly || filter.query.isNotBlank()) {
                                    model.refresh(Filter(Shelf.Library, filter.source))
                                } else w.refreshFeeds(requireNotNull(filter.source).id)
                            }, Modifier.padding(horizontal = 24.dp), enabled = !w.busy) { Text("Browse episodes") }
                        }
                    }
                }
            }
        }
    }
}

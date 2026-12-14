package academy.rawkode.sough

import androidx.activity.compose.BackHandler
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.lazy.rememberLazyListState
import androidx.compose.foundation.text.selection.SelectionContainer
import androidx.compose.material3.*
import androidx.compose.runtime.*
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.ui.Modifier
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp

@OptIn(ExperimentalMaterial3Api::class)
@Composable
internal fun ReaderScreen(state: ReaderState, model: ReaderModel, playback: Playback) {
    val filter = state.filter
    val library = state.library
    val nested = state.story != null || filter.source != null
    var adding by rememberSaveable { mutableStateOf(false) }
    BackHandler(nested) { model.back() }
    if (adding) {
        SubscribeDialog({ adding = false }) {
            adding = false
            model.subscribe(it)
        }
    }
    Scaffold(
        topBar = {
            TopAppBar(
                title = {
                    Text(
                        state.story?.feed ?: filter.source?.title ?: "Sough",
                        maxLines = 1,
                        overflow = TextOverflow.Ellipsis,
                    )
                },
                navigationIcon = {
                    if (nested) TextButton(onClick = model::back) { Text("Back") }
                },
                actions = {
                    if (!nested) TextButton(onClick = { adding = true }, enabled = !state.saving) {
                        Text("Add feed")
                    }
                },
            )
        },
        bottomBar = {
            val activeId = playback.activeId
            if (activeId != null) {
                val story = library.queue.find { it.id == activeId }
                BottomAppBar {
                    Text(
                        story?.title ?: "Now playing",
                        Modifier.weight(1f).padding(horizontal = 16.dp),
                        maxLines = 2,
                        overflow = TextOverflow.Ellipsis,
                    )
                    FilledTonalButton(onClick = { playback.toggle(activeId) }, enabled = playback.connected) {
                        Text(if (playback.playing && !playback.error) "Pause" else "Play")
                    }
                }
            }
        },
    ) { padding ->
        Column(Modifier.padding(padding)) {
            if (!nested) {
                PrimaryScrollableTabRow(selectedTabIndex = filter.shelf.ordinal, edgePadding = 8.dp) {
                    Shelf.entries.forEach { shelf ->
                        Tab(
                            selected = filter.shelf == shelf,
                            onClick = { model.refresh(Filter(shelf)) },
                            text = {
                                val count = if (shelf == Shelf.Queue) " (${library.queue.size})" else ""
                                Text(shelf.title + count)
                            },
                        )
                    }
                }
            }
            if (state.loading || state.saving) LinearProgressIndicator(Modifier.fillMaxWidth())
            if (playback.error) Text("Playback unavailable", Modifier.padding(16.dp))
            state.error?.let {
                Text(it, Modifier.padding(horizontal = 16.dp), color = MaterialTheme.colorScheme.error)
                TextButton(onClick = { model.refresh() }) { Text("Reload library") }
            }
            val list = key(filter.shelf, filter.source) { rememberLazyListState() }
            val queuedIds = remember(library.queue) { library.queue.mapTo(mutableSetOf()) { it.id } }
            val story = state.story
            if (story != null) {
                LazyColumn(contentPadding = PaddingValues(20.dp)) {
                    item {
                        Text(story.title, style = MaterialTheme.typography.headlineMedium)
                        Spacer(Modifier.height(16.dp))
                    }
                    item {
                        SelectionContainer {
                            Text(state.text.orEmpty(), style = MaterialTheme.typography.bodyLarge)
                        }
                    }
                }
            } else {
                LazyColumn(state = list) {
                    items(library.sources, key = { it.id }) { source ->
                        ListItem(
                            headlineContent = { Text(source.title) },
                            overlineContent = { Text(if (source.folder) "Folder" else "Feed") },
                            modifier = Modifier.clickable { model.refresh(Filter(Shelf.Library, source)) },
                        )
                    }
                    items(library.stories, key = { it.id }) { row ->
                        val queued = row.id in queuedIds
                        ListItem(
                            overlineContent = { Text(row.feed, maxLines = 1, overflow = TextOverflow.Ellipsis) },
                            headlineContent = { Text(row.title) },
                            modifier = Modifier.clickable { model.open(row) },
                            trailingContent = {
                                if (queued) {
                                    TextButton(onClick = { playback.toggle(row.id) }, enabled = playback.connected) {
                                        val pause = playback.activeId == row.id && playback.playing && !playback.error
                                        Text(if (pause) "Pause" else "Play")
                                    }
                                } else if (row.audio) {
                                    TextButton(onClick = { model.enqueue(row.id) }, enabled = !state.saving) {
                                        Text("Queue")
                                    }
                                }
                            },
                        )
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
                                    Shelf.Library -> if (nested) "No cached items." else "Add a feed to get started."
                                },
                                Modifier.padding(24.dp),
                            )
                        }
                    }
                }
            }
        }
    }
}

@Composable
private fun SubscribeDialog(dismiss: () -> Unit, subscribe: (String) -> Unit) {
    var url by remember { mutableStateOf("") }
    AlertDialog(
        onDismissRequest = dismiss,
        title = { Text("Add feed") },
        text = {
            OutlinedTextField(
                value = url,
                onValueChange = { url = it },
                singleLine = true,
                label = { Text("Feed URL") },
            )
        },
        confirmButton = {
            TextButton(onClick = { subscribe(url) }, enabled = url.isNotBlank()) { Text("Subscribe") }
        },
        dismissButton = { TextButton(onClick = dismiss) { Text("Cancel") } },
    )
}

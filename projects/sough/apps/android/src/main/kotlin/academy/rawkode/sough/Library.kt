package academy.rawkode.sough

import academy.rawkode.sough.core.FeedItemSummary
import academy.rawkode.sough.core.ItemQueryFilter
import academy.rawkode.sough.core.ItemScopeDto
import academy.rawkode.sough.core.SoughClient

internal enum class Shelf(val title: String) {
    Unread("Unread"), Episodes("Episodes"), Queue("Up Next"), Library("Library")
}

internal data class Filter(val shelf: Shelf = Shelf.Unread, val source: Source? = null, val limit: Int = 50)
internal data class Source(val id: String, val title: String, val folder: Boolean)
internal data class Story(val id: String, val title: String, val feed: String, val audio: Boolean)
internal data class Library(
    val sources: List<Source> = emptyList(),
    val stories: List<Story> = emptyList(),
    val queue: List<Story> = emptyList(),
    val hasMore: Boolean = false,
)

internal interface Reader {
    suspend fun load(filter: Filter): Library
    suspend fun body(id: String): String
    suspend fun enqueue(id: String)
    suspend fun subscribe(url: String)
}

// Defer even the first JNA load until the caller is on the IO dispatcher.
internal class RustReader(private val app: SoughApplication) : Reader {
    private val client: SoughClient get() = app.client

    override suspend fun load(filter: Filter): Library {
        val queue = client.listQueue().map { it.story() }
        if (filter.shelf == Shelf.Queue) return Library(stories = queue, queue = queue)
        if (filter.shelf == Shelf.Library && filter.source == null) {
            val folders = client.listFolders().map { Source(it.id, it.name, true) }
            val feeds = client.listSubscriptions().map { Source(it.id, it.displayTitle, false) }
            return Library(sources = folders + feeds, queue = queue)
        }
        val scope = when (filter.shelf) {
            Shelf.Unread -> ItemScopeDto.UNREAD
            Shelf.Episodes -> ItemScopeDto.PODCASTS
            else -> ItemScopeDto.ALL
        }
        val rows = client.listItems(
            ItemQueryFilter(
                scope = scope,
                feedId = filter.source?.takeUnless { it.folder }?.id,
                folderId = filter.source?.takeIf { it.folder }?.id,
                query = null,
                unreadOnly = false,
                limit = (filter.limit + 1).toUInt(),
                offset = 0u,
            ),
        )
        return Library(
            stories = rows.take(filter.limit).map { it.story() },
            queue = queue,
            hasMore = rows.size > filter.limit,
        )
    }

    override suspend fun body(id: String): String {
        val item = client.getItemDetail(id)
        return item.contentText.ifBlank { item.summary.summary }.ifBlank { "No cached text available." }
    }

    override suspend fun enqueue(id: String) {
        client.enqueueItem(id, false)
    }

    override suspend fun subscribe(url: String) {
        app.feedRefresh.serially { client.subscribeFeed(url, emptyList()) }
    }

    private fun FeedItemSummary.story() = Story(id, title, feedTitle, audioUrl != null || downloadedPath != null)
}

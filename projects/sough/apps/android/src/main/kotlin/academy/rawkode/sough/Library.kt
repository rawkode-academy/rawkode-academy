package academy.rawkode.sough

import academy.rawkode.sough.core.FeedKindDto
import academy.rawkode.sough.core.FeedItemSummary
import academy.rawkode.sough.core.SavedInfo
import academy.rawkode.sough.core.ItemQueryFilter
import academy.rawkode.sough.core.ItemScopeDto
import academy.rawkode.sough.core.SoughClient

internal enum class Shelf(val title: String) {
    Unread("Unread"), Episodes("Episodes"), Queue("Up Next"), Library("Library"),
    Articles("Articles"), Videos("Videos"), Saved("Saved"), Downloads("Downloads"), Settings("Settings")
}

internal data class Filter(val shelf: Shelf = Shelf.Unread, val source: Source? = null, val limit: Int = 50,
    val query: String = "", val unread: Boolean = shelf == Shelf.Articles || shelf == Shelf.Videos,
    val laterOnly: Boolean = false, val bookmarks: Boolean = false, val playedOnly: Boolean = false,
)
internal data class Source(val id: String, val title: String, val folder: Boolean, val podcast: Boolean = false)
internal data class Story(val id: String, val title: String, val feed: String, val audio: Boolean,
    val item: FeedItemSummary? = null, val saved: SavedInfo? = null,
)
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
        if (filter.shelf == Shelf.Saved) {
            val saved = client.savedItems().filter { (!filter.laterOnly || it.readLater) &&
                it.title.contains(filter.query, ignoreCase = true) }
            return Library(stories = saved.map { Story(it.id, it.title,
                if (it.readLater) "Read later" else "Bookmark", false, saved = it) }, queue = queue)
        }
        if (filter.shelf == Shelf.Settings) return Library(queue = queue)
        if (filter.shelf == Shelf.Queue) return Library(stories = queue, queue = queue)
        if (filter.shelf == Shelf.Library && filter.source == null) {
            val folders = client.listFolders().map { Source(it.id, it.name, true) }
            val feeds = client.listSubscriptions().map { Source(it.id, it.displayTitle, false,
                it.kind == FeedKindDto.PODCAST || it.kind == FeedKindDto.MIXED) }
            return Library(sources = (folders + feeds).filter { it.title.contains(filter.query, true) }, queue = queue)
        }
        val rows = mutableListOf<FeedItemSummary>()
        var offset = 0u
        // Page over the raw query, even when a full page has no played episodes.
        do {
            val page = client.listItems(filter.items(100u, offset))
            rows += if (filter.playedOnly) page.filter { it.isPlayed } else page
            offset += page.size.toUInt()
        } while (rows.size <= filter.limit && page.size == 100)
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

    private fun FeedItemSummary.story() = Story(id, title, feedTitle, audioUrl != null || downloadedPath != null, this)
}

internal fun Filter.items(size: UInt, offset: UInt = 0u): ItemQueryFilter {
    val scope = when (shelf) {
            Shelf.Unread -> ItemScopeDto.UNREAD
            Shelf.Episodes -> ItemScopeDto.PODCASTS
            Shelf.Articles -> if (bookmarks) ItemScopeDto.BOOKMARKS else ItemScopeDto.ARTICLES
            Shelf.Videos -> ItemScopeDto.VIDEOS
            Shelf.Downloads -> ItemScopeDto.DOWNLOADED
            else -> ItemScopeDto.ALL
        }
    return ItemQueryFilter(scope, source?.takeUnless { it.folder }?.id,
        source?.takeIf { it.folder }?.id, query.trim().ifBlank { null }, unread, size, offset)
}

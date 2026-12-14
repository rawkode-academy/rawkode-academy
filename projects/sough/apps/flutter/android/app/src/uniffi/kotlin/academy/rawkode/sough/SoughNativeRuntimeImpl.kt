package academy.rawkode.sough

import academy.rawkode.sough.core.AutoPodcastInfo
import academy.rawkode.sough.core.FeedItemSummary
import academy.rawkode.sough.core.ItemQueryFilter
import academy.rawkode.sough.core.ItemScopeDto
import academy.rawkode.sough.core.SoughClient
import java.io.File

internal fun createNativeRuntime(dataDir: File): SoughNativeRuntime =
    UniffiSoughNativeRuntime(dataDir)

internal val SoughApplication.client: SoughClient
    get() = (runtime as UniffiSoughNativeRuntime).client

private class UniffiSoughNativeRuntime(
    dataDir: File,
) : SoughNativeRuntime {
    val client: SoughClient by lazy {
        dataDir.mkdirs()
        SoughClient(dataDir.path)
    }

    override suspend fun refreshFeedMetadata(): BackgroundFeedRefreshResult {
        val summary = client.refreshAllFeeds()
        return BackgroundFeedRefreshResult(
            allSucceeded = summary.errors.isEmpty(),
            anySucceeded = summary.feedsChecked > summary.errors.size.toUInt(),
        )
    }

    override suspend fun consumeQueueEntry(itemId: String) {
        // The engine queues a snapshot only if this episode was in Up Next.
        if (client.listQueue().none { it.id == itemId }) return
        client.removeFromQueue(itemId)
        val status = client.accountStatus()
        if (status.signedIn && status.remoteResetState == null) client.syncSpace()
    }

    override suspend fun listQueue(): List<AutoEpisodeRecord> =
        client.listQueue().map(::summaryToAutoEpisode)

    override suspend fun listAutoPodcasts(): List<AutoPodcastRecord> =
        client.listAutoPodcasts().map(::podcastInfoToRecord)

    override suspend fun listAutoEpisodes(
        feedId: String?,
        downloadedOnly: Boolean,
        limit: Int,
        offset: Int,
        unplayedOnly: Boolean,
    ): List<AutoEpisodeRecord> =
        client
            .listItems(
                ItemQueryFilter(
                    scope = if (downloadedOnly) ItemScopeDto.DOWNLOADED else ItemScopeDto.PODCASTS,
                    feedId = feedId,
                    folderId = null,
                    query = null,
                    unreadOnly = unplayedOnly,
                    limit = limit.coerceAtLeast(0).toUInt(),
                    offset = offset.coerceAtLeast(0).toUInt(),
                ),
            )
            .map(::summaryToAutoEpisode)

    override suspend fun searchAudioItems(query: String, limit: Int): List<AutoEpisodeRecord> =
        client
            .searchAudioItems(query = query, limit = limit.coerceAtLeast(0).toUInt())
            .map(::summaryToAutoEpisode)

    override suspend fun getEpisode(itemId: String): AutoEpisodeRecord? {
        val candidates = client.listItems(
            ItemQueryFilter(
                scope = ItemScopeDto.ALL,
                feedId = null,
                folderId = null,
                query = null,
                unreadOnly = false,
                limit = 200u,
                offset = 0u,
            ),
        )
        val exact = candidates.firstOrNull { it.id == itemId }
        if (exact != null) return summaryToAutoEpisode(exact)
        return runCatching { summaryToAutoEpisode(client.getItemDetail(itemId).summary) }.getOrNull()
    }

    override suspend fun updatePlaybackProgress(
        itemId: String,
        positionMs: Long,
        durationMs: Long?,
        played: Boolean?,
    ) {
        client.updatePlaybackProgress(
            itemId = itemId,
            positionMs = positionMs.coerceAtLeast(0L).toULong(),
            durationMs = durationMs?.coerceAtLeast(0L)?.toULong(),
            played = played,
        )
    }

    override suspend fun getPlaybackSpeedFactor(): Float =
        client.getPreferences().defaultPlaybackSpeedMillis.toFloat() / 1000.0f

    override suspend fun getSkipForwardMs(): Long =
        client.getPreferences().skipForwardSeconds.toLong() * 1000L

    override suspend fun getSkipBackMs(): Long =
        client.getPreferences().skipBackSeconds.toLong() * 1000L

    private fun podcastInfoToRecord(info: AutoPodcastInfo): AutoPodcastRecord =
        AutoPodcastRecord(
            feedId = info.feedId,
            title = info.title,
            artworkUrl = info.artworkUrl,
            unplayedCount = info.unplayedCount.toInt(),
        )

    private fun summaryToAutoEpisode(s: FeedItemSummary): AutoEpisodeRecord =
        AutoEpisodeRecord(
            id = s.id,
            feedId = s.feedId,
            feedTitle = s.feedTitle,
            title = s.title,
            summary = s.summary,
            artworkUrl = s.artworkUrl,
            audioUrl = s.audioUrl,
            audioMime = s.audioMime,
            durationMs = s.durationMs?.toLong(),
            publishedAt = s.publishedAt,
            positionMs = s.positionMs.toLong(),
            isPlayed = s.isPlayed,
            downloadedPath = s.downloadedPath,
        )
}

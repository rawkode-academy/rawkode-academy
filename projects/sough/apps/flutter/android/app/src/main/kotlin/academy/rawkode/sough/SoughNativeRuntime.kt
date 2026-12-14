package academy.rawkode.sough

internal data class BackgroundFeedRefreshResult(
    val allSucceeded: Boolean,
    val anySucceeded: Boolean,
)

internal interface SoughNativeRuntime {
    /** Refresh feed metadata only, without syncing the PDS or downloading audio. */
    suspend fun refreshFeedMetadata(): BackgroundFeedRefreshResult =
        BackgroundFeedRefreshResult(allSucceeded = false, anySucceeded = false)
    suspend fun consumeQueueEntry(itemId: String) {}
    suspend fun listQueue(): List<AutoEpisodeRecord>
    suspend fun listAutoPodcasts(): List<AutoPodcastRecord>
    suspend fun listAutoEpisodes(
        feedId: String?,
        downloadedOnly: Boolean,
        limit: Int,
        offset: Int = 0,
        unplayedOnly: Boolean = false,
    ): List<AutoEpisodeRecord>

    suspend fun searchAudioItems(query: String, limit: Int): List<AutoEpisodeRecord>
    suspend fun getEpisode(itemId: String): AutoEpisodeRecord?
    suspend fun updatePlaybackProgress(
        itemId: String,
        positionMs: Long,
        durationMs: Long?,
        played: Boolean?,
    )

    suspend fun getPlaybackSpeedFactor(): Float
    suspend fun getSkipForwardMs(): Long
    suspend fun getSkipBackMs(): Long
}

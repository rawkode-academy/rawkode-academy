package academy.rawkode.sough

internal interface SoughNativeRuntime {
    /** Refresh feed metadata only; true only if every feed was fetched successfully. */
    suspend fun refreshFeedMetadata(): Boolean = false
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

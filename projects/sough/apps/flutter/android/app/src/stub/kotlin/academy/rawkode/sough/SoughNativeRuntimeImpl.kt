package academy.rawkode.sough

import java.io.File

internal fun createNativeRuntime(
    @Suppress("UNUSED_PARAMETER") dataDir: File,
): SoughNativeRuntime = StubSoughNativeRuntime

private object StubSoughNativeRuntime : SoughNativeRuntime {
    override suspend fun listQueue(): List<AutoEpisodeRecord> = emptyList()
    override suspend fun listAutoPodcasts(): List<AutoPodcastRecord> = emptyList()
    override suspend fun listAutoEpisodes(
        feedId: String?,
        downloadedOnly: Boolean,
        limit: Int,
        offset: Int,
        unplayedOnly: Boolean,
    ): List<AutoEpisodeRecord> = emptyList()

    override suspend fun searchAudioItems(query: String, limit: Int): List<AutoEpisodeRecord> =
        emptyList()

    override suspend fun getEpisode(itemId: String): AutoEpisodeRecord? = null

    override suspend fun updatePlaybackProgress(
        itemId: String,
        positionMs: Long,
        durationMs: Long?,
        played: Boolean?,
    ) {}

    override suspend fun getPlaybackSpeedFactor(): Float = 1.0f
    override suspend fun getSkipForwardMs(): Long = 30_000L
    override suspend fun getSkipBackMs(): Long = 15_000L
}

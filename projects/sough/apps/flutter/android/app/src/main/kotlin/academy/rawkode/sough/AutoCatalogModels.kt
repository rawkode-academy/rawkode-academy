package academy.rawkode.sough

import io.flutter.plugin.common.MethodCall

internal data class AutoPodcastRecord(
    val feedId: String,
    val title: String,
    val artworkUrl: String?,
    val unplayedCount: Int,
)

internal data class AutoEpisodeRecord(
    val id: String,
    val feedId: String,
    val feedTitle: String,
    val title: String,
    val summary: String,
    val artworkUrl: String?,
    val audioUrl: String?,
    val audioMime: String?,
    val durationMs: Long?,
    val publishedAt: Long,
    val positionMs: Long,
    val isPlayed: Boolean,
    val downloadedPath: String?,
) {
    companion object {
        @Suppress("UNCHECKED_CAST")
        fun fromMap(map: Map<String, Any?>): AutoEpisodeRecord {
            return AutoEpisodeRecord(
                id = map["id"] as? String ?: "",
                feedId = map["feedId"] as? String ?: "",
                feedTitle = map["feedTitle"] as? String ?: "",
                title = map["title"] as? String ?: "Podcast Episode",
                summary = map["summary"] as? String ?: "",
                artworkUrl = map["artworkUrl"] as? String,
                audioUrl = map["audioUrl"] as? String,
                audioMime = map["audioMime"] as? String,
                durationMs = (map["durationMs"] as? Number)?.toLong(),
                publishedAt = (map["publishedAt"] as? Number)?.toLong() ?: 0L,
                positionMs = (map["positionMs"] as? Number)?.toLong() ?: 0L,
                isPlayed = map["isPlayed"] as? Boolean ?: false,
                downloadedPath = map["downloadedPath"] as? String,
            )
        }
    }
}

internal interface SoughNativeDispatcher {
    suspend fun dispatch(call: MethodCall): Any?
}

internal class SoughSessionExpiredException(
    message: String,
    cause: Throwable? = null,
) : Exception(message, cause)

internal class SoughBridgeFailedException(
    message: String,
    cause: Throwable? = null,
) : Exception(message, cause)

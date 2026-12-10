package academy.rawkode.sough

import android.app.PendingIntent
import android.content.Intent
import android.net.Uri
import android.os.Bundle
import android.os.Handler
import android.os.Looper
import androidx.annotation.OptIn
import androidx.media3.common.AudioAttributes
import androidx.media3.common.C
import androidx.media3.common.MediaItem
import androidx.media3.common.MediaMetadata
import androidx.media3.common.PlaybackException
import androidx.media3.common.Player
import androidx.media3.common.util.UnstableApi
import androidx.media3.exoplayer.ExoPlayer
import androidx.media3.session.DefaultMediaNotificationProvider
import androidx.media3.session.LibraryResult
import androidx.media3.session.MediaConstants
import androidx.media3.session.MediaLibraryService
import androidx.media3.session.MediaSession
import androidx.media3.session.SessionError
import com.google.common.collect.ImmutableList
import com.google.common.util.concurrent.Futures
import com.google.common.util.concurrent.ListenableFuture
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.cancel
import kotlinx.coroutines.guava.future
import kotlinx.coroutines.launch
import java.io.File

/**
 * Jetpack Media3 [MediaLibraryService] powering background podcast playback,
 * notification media controls, Android System UI playback resumption, and
 * Android Auto browsable + searchable podcast library trees.
 */
@OptIn(UnstableApi::class)
class SoughMediaLibraryService : MediaLibraryService() {

    private val serviceScope = CoroutineScope(SupervisorJob() + Dispatchers.Main.immediate)
    private val mainHandler = Handler(Looper.getMainLooper())
    private var exoPlayer: ExoPlayer? = null
    private var mediaLibrarySession: MediaLibrarySession? = null

    private val runtime: SoughNativeRuntime
        get() = (application as SoughApplication).runtime

    private val checkpointRunnable = object : Runnable {
        override fun run() {
            checkpointActiveEpisode(force = false)
            if (exoPlayer?.isPlaying == true) {
                mainHandler.postDelayed(this, CHECKPOINT_INTERVAL_MS)
            }
        }
    }

    override fun onCreate() {
        super.onCreate()

        val audioAttributes = AudioAttributes.Builder()
            .setUsage(C.USAGE_MEDIA)
            .setContentType(C.AUDIO_CONTENT_TYPE_SPEECH)
            .build()

        val player = ExoPlayer.Builder(this)
            .setAudioAttributes(audioAttributes, true)
            .setHandleAudioBecomingNoisy(true)
            .setWakeMode(C.WAKE_MODE_NETWORK)
            .setSeekBackIncrementMs(DEFAULT_SKIP_BACK_MS)
            .setSeekForwardIncrementMs(DEFAULT_SKIP_FORWARD_MS)
            .build()

        player.addListener(object : Player.Listener {
            override fun onIsPlayingChanged(isPlaying: Boolean) {
                mainHandler.removeCallbacks(checkpointRunnable)
                if (isPlaying) {
                    mainHandler.postDelayed(checkpointRunnable, CHECKPOINT_INTERVAL_MS)
                } else {
                    checkpointActiveEpisode(force = true)
                }
            }

            override fun onMediaItemTransition(mediaItem: MediaItem?, reason: Int) {
                checkpointActiveEpisode(force = true)
            }

            override fun onPlaybackStateChanged(playbackState: Int) {
                if (playbackState == Player.STATE_ENDED) {
                    val item = player.currentMediaItem
                    val epId = extractEpisodeId(item?.mediaId)
                    if (epId != null) {
                        val dur = player.duration.takeIf { it > 0L }
                        serviceScope.launch(Dispatchers.IO) {
                            runCatching {
                                runtime.updatePlaybackProgress(
                                    itemId = epId,
                                    positionMs = dur ?: player.currentPosition.coerceAtLeast(0L),
                                    durationMs = dur,
                                    played = true,
                                )
                            }
                        }
                    }
                }
            }

            override fun onPlayerError(error: PlaybackException) {
                checkpointActiveEpisode(force = true)
            }
        })

        val notificationProvider = DefaultMediaNotificationProvider.Builder(this)
            .build()
            .apply {
                setSmallIcon(R.drawable.ic_sough_notification)
            }
        setMediaNotificationProvider(notificationProvider)

        val sessionActivityIntent = Intent(this, MainActivity::class.java).apply {
            addFlags(Intent.FLAG_ACTIVITY_SINGLE_TOP or Intent.FLAG_ACTIVITY_CLEAR_TOP)
        }
        val sessionActivityPendingIntent = PendingIntent.getActivity(
            this,
            100,
            sessionActivityIntent,
            PendingIntent.FLAG_UPDATE_CURRENT or PendingIntent.FLAG_IMMUTABLE,
        )

        val session = MediaLibrarySession.Builder(this, player, LibraryCallback())
            .setId(SESSION_ID)
            .setSessionActivity(sessionActivityPendingIntent)
            .build()

        exoPlayer = player
        mediaLibrarySession = session

        serviceScope.launch {
            runCatching {
                val speed = runtime.getPlaybackSpeedFactor().coerceIn(0.5f, 3.0f)
                player.setPlaybackSpeed(speed)
            }
        }
    }

    override fun onGetSession(controllerInfo: MediaSession.ControllerInfo): MediaLibrarySession? {
        return mediaLibrarySession
    }

    override fun onDestroy() {
        mainHandler.removeCallbacks(checkpointRunnable)
        checkpointActiveEpisode(force = true)
        mediaLibrarySession?.release()
        mediaLibrarySession = null
        exoPlayer?.release()
        exoPlayer = null
        serviceScope.cancel()
        super.onDestroy()
    }

    private fun checkpointActiveEpisode(@Suppress("UNUSED_PARAMETER") force: Boolean) {
        val player = exoPlayer ?: return
        val epId = extractEpisodeId(player.currentMediaItem?.mediaId) ?: return
        val positionMs = player.currentPosition.coerceAtLeast(0L)
        val durationMs = player.duration.takeIf { it > 0L }
        serviceScope.launch(Dispatchers.IO) {
            runCatching {
                runtime.updatePlaybackProgress(
                    itemId = epId,
                    positionMs = positionMs,
                    durationMs = durationMs,
                    played = null,
                )
            }
        }
    }

    private inner class LibraryCallback : MediaLibrarySession.Callback {

        override fun onGetLibraryRoot(
            session: MediaLibrarySession,
            browser: MediaSession.ControllerInfo,
            params: LibraryParams?,
        ): ListenableFuture<LibraryResult<MediaItem>> {
            val rootExtras = Bundle().apply {
                putBoolean("android.media.browse.SEARCH_SUPPORTED", true)
                putInt(
                    MediaConstants.EXTRAS_KEY_CONTENT_STYLE_BROWSABLE,
                    MediaConstants.EXTRAS_VALUE_CONTENT_STYLE_LIST_ITEM,
                )
                putInt(
                    MediaConstants.EXTRAS_KEY_CONTENT_STYLE_PLAYABLE,
                    MediaConstants.EXTRAS_VALUE_CONTENT_STYLE_LIST_ITEM,
                )
            }
            val root = MediaItem.Builder()
                .setMediaId(ROOT_ID)
                .setMediaMetadata(
                    MediaMetadata.Builder()
                        .setTitle("Sough")
                        .setIsBrowsable(true)
                        .setIsPlayable(false)
                        .setMediaType(MediaMetadata.MEDIA_TYPE_FOLDER_MIXED)
                        .setExtras(rootExtras)
                        .build(),
                )
                .build()

            val responseParams = LibraryParams.Builder()
                .setOffline(false)
                .setSuggested(false)
                .setRecent(false)
                .setExtras(rootExtras)
                .build()
            return Futures.immediateFuture(LibraryResult.ofItem(root, responseParams))
        }

        override fun onGetChildren(
            session: MediaLibrarySession,
            browser: MediaSession.ControllerInfo,
            parentId: String,
            page: Int,
            pageSize: Int,
            params: LibraryParams?,
        ): ListenableFuture<LibraryResult<ImmutableList<MediaItem>>> {
            val safeLimit = pageSize.coerceIn(1, 100)
            return serviceScope.future(Dispatchers.IO) {
                val items: List<MediaItem> = when {
                    parentId == ROOT_ID -> rootCategories()
                    parentId == QUEUE_ID -> runtime.listQueue().map(::episodeToMediaItem)
                    parentId == DOWNLOADS_ID -> runtime
                        .listAutoEpisodes(feedId = null, downloadedOnly = true, limit = safeLimit)
                        .map(::episodeToMediaItem)
                    parentId == LATEST_ID -> runtime
                        .listAutoEpisodes(feedId = null, downloadedOnly = false, limit = safeLimit)
                        .map(::episodeToMediaItem)
                    parentId == PODCASTS_ID -> runtime.listAutoPodcasts().map(::podcastToMediaItem)
                    parentId.startsWith(FEED_PREFIX) -> {
                        val feedId = parentId.removePrefix(FEED_PREFIX)
                        runtime
                            .listAutoEpisodes(feedId = feedId, downloadedOnly = false, limit = safeLimit)
                            .map(::episodeToMediaItem)
                    }
                    else -> emptyList()
                }
                val start = (page * safeLimit).coerceAtMost(items.size)
                val end = (start + safeLimit).coerceAtMost(items.size)
                val pageItems = ImmutableList.copyOf(items.subList(start, end))
                LibraryResult.ofItemList(pageItems, params)
            }
        }

        override fun onGetItem(
            session: MediaLibrarySession,
            browser: MediaSession.ControllerInfo,
            mediaId: String,
        ): ListenableFuture<LibraryResult<MediaItem>> {
            val epId = extractEpisodeId(mediaId)
                ?: return Futures.immediateFuture(LibraryResult.ofError(SessionError.ERROR_BAD_VALUE))
            return serviceScope.future(Dispatchers.IO) {
                val ep = runtime.getEpisode(epId)
                if (ep == null) {
                    LibraryResult.ofError(SessionError.ERROR_BAD_VALUE)
                } else {
                    LibraryResult.ofItem(episodeToMediaItem(ep), null)
                }
            }
        }

        override fun onSearch(
            session: MediaLibrarySession,
            browser: MediaSession.ControllerInfo,
            query: String,
            params: LibraryParams?,
        ): ListenableFuture<LibraryResult<Void>> {
            return serviceScope.future(Dispatchers.IO) {
                val results = runtime.searchAudioItems(query, 30)
                mainHandler.post {
                    session.notifySearchResultChanged(browser, query, results.size, params)
                }
                LibraryResult.ofVoid()
            }
        }

        override fun onGetSearchResult(
            session: MediaLibrarySession,
            browser: MediaSession.ControllerInfo,
            query: String,
            page: Int,
            pageSize: Int,
            params: LibraryParams?,
        ): ListenableFuture<LibraryResult<ImmutableList<MediaItem>>> {
            val safeLimit = pageSize.coerceIn(1, 50)
            return serviceScope.future(Dispatchers.IO) {
                val results = runtime.searchAudioItems(query, safeLimit).map(::episodeToMediaItem)
                val start = (page * safeLimit).coerceAtMost(results.size)
                val end = (start + safeLimit).coerceAtMost(results.size)
                LibraryResult.ofItemList(ImmutableList.copyOf(results.subList(start, end)), params)
            }
        }

        override fun onAddMediaItems(
            mediaSession: MediaSession,
            controller: MediaSession.ControllerInfo,
            mediaItems: MutableList<MediaItem>,
        ): ListenableFuture<MutableList<MediaItem>> {
            return serviceScope.future(Dispatchers.IO) {
                val resolved = mutableListOf<MediaItem>()
                for (item in mediaItems) {
                    resolved.add(resolveMediaItem(item))
                }
                resolved
            }
        }

        override fun onSetMediaItems(
            mediaSession: MediaSession,
            controller: MediaSession.ControllerInfo,
            mediaItems: MutableList<MediaItem>,
            startIndex: Int,
            startPositionMs: Long,
        ): ListenableFuture<MediaSession.MediaItemsWithStartPosition> {
            return serviceScope.future(Dispatchers.IO) {
                val resolved = mutableListOf<MediaItem>()
                var resumePos = startPositionMs
                for ((idx, item) in mediaItems.withIndex()) {
                    val epId = extractEpisodeId(item.mediaId)
                    val ep = epId?.let { runtime.getEpisode(it) }
                    val finalItem = if (ep != null) {
                        if (idx == (startIndex.coerceAtLeast(0)) &&
                            (resumePos == C.TIME_UNSET || resumePos <= 0L) &&
                            ep.positionMs > 0L
                        ) {
                            resumePos = ep.positionMs
                        }
                        episodeToMediaItem(ep)
                    } else {
                        item
                    }
                    resolved.add(finalItem)
                }
                MediaSession.MediaItemsWithStartPosition(
                    resolved,
                    startIndex.coerceAtLeast(0),
                    resumePos,
                )
            }
        }

        override fun onPlaybackResumption(
            mediaSession: MediaSession,
            controller: MediaSession.ControllerInfo,
            isForPlayback: Boolean,
        ): ListenableFuture<MediaSession.MediaItemsWithStartPosition> {
            return serviceScope.future(Dispatchers.IO) {
                val queue = runtime.listQueue()
                val candidate = queue.firstOrNull()
                    ?: runtime.listAutoEpisodes(feedId = null, downloadedOnly = false, limit = 1).firstOrNull()
                if (candidate == null) {
                    MediaSession.MediaItemsWithStartPosition(emptyList(), 0, C.TIME_UNSET)
                } else {
                    MediaSession.MediaItemsWithStartPosition(
                        listOf(episodeToMediaItem(candidate)),
                        0,
                        candidate.positionMs.coerceAtLeast(0L),
                    )
                }
            }
        }

        private suspend fun resolveMediaItem(item: MediaItem): MediaItem {
            if (item.localConfiguration != null) return item
            val epId = extractEpisodeId(item.mediaId) ?: return item
            val ep = runtime.getEpisode(epId) ?: return item
            return episodeToMediaItem(ep)
        }
    }

    private fun rootCategories(): List<MediaItem> = listOf(
        browsableFolderItem(QUEUE_ID, "Up Next", MediaMetadata.MEDIA_TYPE_FOLDER_PLAYLISTS),
        browsableFolderItem(DOWNLOADS_ID, "Downloads", MediaMetadata.MEDIA_TYPE_FOLDER_ALBUMS),
        browsableFolderItem(LATEST_ID, "Latest Episodes", MediaMetadata.MEDIA_TYPE_FOLDER_PODCASTS),
        browsableFolderItem(PODCASTS_ID, "Podcasts", MediaMetadata.MEDIA_TYPE_FOLDER_PODCASTS),
    )

    private fun browsableFolderItem(id: String, title: String, mediaType: Int): MediaItem =
        MediaItem.Builder()
            .setMediaId(id)
            .setMediaMetadata(
                MediaMetadata.Builder()
                    .setTitle(title)
                    .setIsBrowsable(true)
                    .setIsPlayable(false)
                    .setMediaType(mediaType)
                    .build(),
            )
            .build()

    private fun podcastToMediaItem(podcast: AutoPodcastRecord): MediaItem {
        val subtitle = if (podcast.unplayedCount > 0) {
            "${podcast.unplayedCount} unplayed"
        } else {
            "Up to date"
        }
        val mdBuilder = MediaMetadata.Builder()
            .setTitle(podcast.title)
            .setSubtitle(subtitle)
            .setIsBrowsable(true)
            .setIsPlayable(false)
            .setMediaType(MediaMetadata.MEDIA_TYPE_FOLDER_PODCASTS)

        podcast.artworkUrl?.takeIf { it.isNotBlank() }?.let {
            runCatching { Uri.parse(it) }.getOrNull()?.let { uri -> mdBuilder.setArtworkUri(uri) }
        }
        return MediaItem.Builder()
            .setMediaId("$FEED_PREFIX${podcast.feedId}")
            .setMediaMetadata(mdBuilder.build())
            .build()
    }

    private fun episodeToMediaItem(ep: AutoEpisodeRecord): MediaItem {
        val localFile = ep.downloadedPath?.let(::File)?.takeIf { it.exists() && it.length() > 0L }
        val streamUri: Uri = if (localFile != null) {
            Uri.fromFile(localFile)
        } else {
            runCatching { Uri.parse(ep.audioUrl ?: "") }.getOrNull() ?: Uri.EMPTY
        }

        val extras = Bundle().apply {
            putString(EXTRA_FEED_ID, ep.feedId)
            putString(EXTRA_EPISODE_ID, ep.id)
            putString(EXTRA_AUDIO_URL, ep.audioUrl)
            putLong(EXTRA_SAVED_POS_MS, ep.positionMs)
            ep.durationMs?.let { putLong(EXTRA_DURATION_MS, it) }

            val completionStatus = when {
                ep.isPlayed -> MediaConstants.EXTRAS_VALUE_COMPLETION_STATUS_FULLY_PLAYED
                ep.positionMs > 0L -> MediaConstants.EXTRAS_VALUE_COMPLETION_STATUS_PARTIALLY_PLAYED
                else -> MediaConstants.EXTRAS_VALUE_COMPLETION_STATUS_NOT_PLAYED
            }
            putInt(MediaConstants.EXTRAS_KEY_COMPLETION_STATUS, completionStatus)
            val dur = ep.durationMs ?: 0L
            if (dur > 0L && ep.positionMs > 0L) {
                putDouble(
                    MediaConstants.EXTRAS_KEY_COMPLETION_PERCENTAGE,
                    (ep.positionMs.toDouble() / dur.toDouble()).coerceIn(0.0, 1.0),
                )
            }
        }

        val mdBuilder = MediaMetadata.Builder()
            .setTitle(ep.title)
            .setArtist(ep.feedTitle)
            .setAlbumTitle(ep.feedTitle)
            .setDescription(ep.summary)
            .setIsBrowsable(false)
            .setIsPlayable(streamUri != Uri.EMPTY)
            .setMediaType(MediaMetadata.MEDIA_TYPE_PODCAST_EPISODE)
            .setExtras(extras)

        ep.artworkUrl?.takeIf { it.isNotBlank() }?.let {
            runCatching { Uri.parse(it) }.getOrNull()?.let { uri -> mdBuilder.setArtworkUri(uri) }
        }

        return MediaItem.Builder()
            .setMediaId("$EPISODE_PREFIX${ep.id}")
            .setUri(streamUri)
            .apply {
                ep.audioMime?.takeIf { it.isNotBlank() }?.let(::setMimeType)
            }
            .setMediaMetadata(mdBuilder.build())
            .build()
    }

    companion object {
        private const val SESSION_ID = "sough_media_session"
        private const val ROOT_ID = "sough://root"
        private const val QUEUE_ID = "sough://queue"
        private const val DOWNLOADS_ID = "sough://downloads"
        private const val LATEST_ID = "sough://latest"
        private const val PODCASTS_ID = "sough://podcasts"
        private const val FEED_PREFIX = "sough://feed/"
        const val EPISODE_PREFIX = "sough://episode/"
        const val EXTRA_FEED_ID = "sough.feedId"
        const val EXTRA_EPISODE_ID = "sough.episodeId"
        const val EXTRA_AUDIO_URL = "sough.audioUrl"
        const val EXTRA_SAVED_POS_MS = "sough.savedPositionMs"
        const val EXTRA_DURATION_MS = "sough.durationMs"

        private const val CHECKPOINT_INTERVAL_MS = 10_000L
        private const val DEFAULT_SKIP_BACK_MS = 15_000L
        private const val DEFAULT_SKIP_FORWARD_MS = 30_000L

        fun extractEpisodeId(mediaId: String?): String? {
            if (mediaId.isNullOrBlank()) return null
            return if (mediaId.startsWith(EPISODE_PREFIX)) {
                mediaId.removePrefix(EPISODE_PREFIX)
            } else {
                mediaId
            }
        }
    }
}

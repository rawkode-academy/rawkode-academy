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
import androidx.media3.session.CommandButton
import androidx.media3.session.DefaultMediaNotificationProvider
import androidx.media3.session.LibraryResult
import androidx.media3.session.MediaConstants
import androidx.media3.session.MediaLibraryService
import androidx.media3.session.MediaSession
import androidx.media3.session.SessionCommand
import androidx.media3.session.SessionError
import androidx.media3.session.SessionResult
import com.google.common.collect.ImmutableList
import com.google.common.util.concurrent.Futures
import com.google.common.util.concurrent.ListenableFuture
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.cancel
import kotlinx.coroutines.guava.future
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import java.io.File
import java.text.DateFormat
import java.util.Date

/**
 * Jetpack Media3 [MediaLibraryService] powering background podcast playback,
 * notification media controls, Android System UI playback resumption, and
 * Android Auto browsable + searchable podcast library trees.
 */
@OptIn(UnstableApi::class)
class SoughMediaLibraryService : MediaLibraryService() {

    private val briefings: AutoBriefings get() = (application as SoughApplication).briefings
    private val generateBriefing = SessionCommand(GENERATE_BRIEFING, Bundle.EMPTY)

    private fun isCar(session: MediaSession, controller: MediaSession.ControllerInfo): Boolean =
        controller.isTrusted && controller.isPackageNameVerified && session.isAutoCompanionController(controller)

    private fun supportsBriefings(session: MediaSession, controller: MediaSession.ControllerInfo): Boolean =
        isCar(session, controller) && controller.maxCommandsForMediaItems > 0

    private val markPlayed = SessionCommand("academy.rawkode.sough.MARK_PLAYED", Bundle.EMPTY)

    private fun playedButton(played: Boolean): CommandButton =
        CommandButton.Builder(
            if (played) CommandButton.ICON_CHECK_CIRCLE_FILLED else CommandButton.ICON_CHECK_CIRCLE_UNFILLED,
        )
            .setDisplayName(if (played) "Played" else "Mark played")
            .setSessionCommand(markPlayed)
            .setSlots(CommandButton.SLOT_FORWARD_SECONDARY, CommandButton.SLOT_OVERFLOW)
            .build()

    private val serviceScope = CoroutineScope(SupervisorJob() + Dispatchers.Main.immediate)
    private val mainHandler = Handler(Looper.getMainLooper())
    private val finishingEpisodes = mutableSetOf<String>()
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

            private var previousId: String? = null

            override fun onMediaItemTransition(mediaItem: MediaItem?, reason: Int) {
                val finished = previousId
                previousId = extractEpisodeId(mediaItem?.mediaId)
                if (reason == Player.MEDIA_ITEM_TRANSITION_REASON_AUTO && finished != null) {
                    serviceScope.launch(Dispatchers.IO) {
                        runCatching { runtime.consumeQueueEntry(finished) }
                        (application as SoughApplication).queueChanged.emit(Unit)
                    }
                }
                val status = mediaItem?.mediaMetadata?.extras?.getInt(MediaConstants.EXTRAS_KEY_COMPLETION_STATUS)
                mediaLibrarySession?.setMediaButtonPreferences(
                    if (mediaItem?.mediaId?.startsWith(BRIEFING_PREFIX) == true) emptyList()
                    else listOf(playedButton(status == MediaConstants.EXTRAS_VALUE_COMPLETION_STATUS_FULLY_PLAYED)),
                )
                checkpointActiveEpisode(force = true)
            }

            override fun onPlaybackStateChanged(playbackState: Int) {
                if (playbackState == Player.STATE_ENDED) {
                    val item = player.currentMediaItem
                    val epId = extractEpisodeId(item?.mediaId)
                    if (epId != null) {
                        val dur = player.duration.takeIf { it > 0L }
                        val position = dur ?: player.currentPosition.coerceAtLeast(0L)
                        serviceScope.launch(Dispatchers.IO) {
                            runCatching {
                                runtime.updatePlaybackProgress(
                                    itemId = epId,
                                    positionMs = position,
                                    durationMs = dur,
                                    played = true,
                                )
                                runtime.consumeQueueEntry(epId)
                                (application as SoughApplication).queueChanged.emit(Unit)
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
            .setCommandButtonsForMediaItems(
                listOf(
                    CommandButton.Builder(CommandButton.ICON_RADIO)
                        .setIconUri(Uri.parse("android.resource://$packageName/${R.drawable.ic_sough_notification}"))
                        .setDisplayName("Generate all unread · paid")
                        .setSessionCommand(generateBriefing)
                        .build(),
                ),
            )
            .setMediaButtonPreferences(listOf(playedButton(false)))
            .setSessionActivity(sessionActivityPendingIntent)
            .build()

        exoPlayer = player
        mediaLibrarySession = session

        serviceScope.launch {
            briefings.changes.collect {
                session.notifyChildrenChanged(QUEUE_ID, Int.MAX_VALUE, null)
                session.notifyChildrenChanged(BRIEFINGS_ID, Int.MAX_VALUE, null)
            }
        }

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

        override fun onConnectAsync(
            session: MediaSession,
            controller: MediaSession.ControllerInfo,
        ): ListenableFuture<MediaSession.ConnectionResult> {
            val result = MediaSession.ConnectionResult.AcceptedResultBuilder(session, controller)
            if (controller.isTrusted) {
                result.setAvailableSessionCommands(
                    MediaSession.ConnectionResult.DEFAULT_SESSION_AND_LIBRARY_COMMANDS
                        .buildUpon().add(markPlayed)
                        .apply { if (supportsBriefings(session, controller)) add(generateBriefing) }
                        .build(),
                )
            }
            return Futures.immediateFuture(result.build())
        }

        override fun onCustomCommand(
            session: MediaSession,
            controller: MediaSession.ControllerInfo,
            customCommand: SessionCommand,
            args: Bundle,
        ): ListenableFuture<SessionResult> {
            // This is the only dispatch point. Browsing, media resolution,
            // search, reconnection and playback resumption are read-only.
            if (customCommand == generateBriefing) {
                val allowed = supportsBriefings(session, controller) &&
                    args.getString(MediaConstants.EXTRA_KEY_MEDIA_ID) == BRIEFINGS_ID
                val code = when {
                    !allowed || !briefings.enabled() -> SessionError.ERROR_NOT_SUPPORTED
                    !briefings.start() -> SessionError.ERROR_INVALID_STATE
                    else -> SessionResult.RESULT_SUCCESS
                }
                return Futures.immediateFuture(SessionResult(code))
            }
            if (customCommand != markPlayed || !controller.isTrusted) {
                return Futures.immediateFuture(SessionResult(SessionError.ERROR_NOT_SUPPORTED))
            }
            val player = session.player
            val id = extractEpisodeId(player.currentMediaItem?.mediaId)
                ?: return Futures.immediateFuture(SessionResult(SessionError.ERROR_INVALID_STATE))
            val position = player.currentPosition.coerceAtLeast(0L)
            val duration = player.duration.takeIf { it > 0L }
            return serviceScope.future {
                if (!finishingEpisodes.add(id)) {
                    return@future SessionResult(SessionError.ERROR_INVALID_STATE)
                }
                try {
                    val next = withContext(Dispatchers.IO) {
                        val queue = runtime.listQueue()
                        val index = queue.indexOfFirst { it.id == id }
                        runtime.updatePlaybackProgress(id, position, duration, played = true)
                        if (index >= 0) runtime.consumeQueueEntry(id)
                        queue.getOrNull(index + 1)
                    }
                    // The driver or natural completion may have moved on already.
                    if (id == extractEpisodeId(player.currentMediaItem?.mediaId)) {
                        if (next != null && player.playWhenReady) {
                            val nextMediaIndex = player.nextMediaItemIndex
                            if (nextMediaIndex != C.INDEX_UNSET &&
                                extractEpisodeId(player.getMediaItemAt(nextMediaIndex).mediaId) == next.id
                            ) {
                                player.seekToNextMediaItem()
                            } else {
                                player.setMediaItem(episodeToMediaItem(next), next.positionMs.coerceAtLeast(0L))
                                player.prepare()
                            }
                            player.play()
                        } else {
                            player.pause()
                            session.setMediaButtonPreferences(listOf(playedButton(true)))
                        }
                    }
                    (application as SoughApplication).playedEpisodes.emit(id)
                    mediaLibrarySession?.notifyChildrenChanged(QUEUE_ID, Int.MAX_VALUE, null)
                    mediaLibrarySession?.notifyChildrenChanged(LATEST_ID, Int.MAX_VALUE, null)
                    mediaLibrarySession?.notifyChildrenChanged(PODCASTS_ID, Int.MAX_VALUE, null)
                    SessionResult(SessionResult.RESULT_SUCCESS)
                } catch (e: CancellationException) {
                    throw e
                } catch (_: Exception) {
                    SessionResult(SessionError.ERROR_IO)
                } finally {
                    finishingEpisodes.remove(id)
                }
            }
        }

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
                val offset = browseOffset(page, safeLimit)
                val items = when {
                    parentId == ROOT_ID -> rootCategories().drop(offset).take(safeLimit)
                    parentId == QUEUE_ID -> {
                        val folder = briefingFolder(session, browser)
                        val queue = runtime.listQueue()
                        val first = if (folder == null) 0 else 1
                        buildList {
                            if (offset == 0 && folder != null) add(folder)
                            addAll(queue.drop((offset - first).coerceAtLeast(0))
                                .take(safeLimit - size).map(::episodeToMediaItem))
                        }
                    }
                    parentId == BRIEFINGS_ID && isCar(session, browser) && briefings.enabled() ->
                        BriefingStorage.directory(applicationContext).listFiles().orEmpty()
                            .filter { it.isFile && it.length() > 0L && BRIEFING_FILE.matches(it.name) }
                            .sortedByDescending { it.lastModified() }.drop(offset).take(safeLimit)
                            .map(::briefingItem)
                    parentId == PODCASTS_ID -> runtime.listAutoPodcasts()
                        .sortedWith(
                            compareByDescending<AutoPodcastRecord> { it.unplayedCount > 0 }
                                .thenBy(String.CASE_INSENSITIVE_ORDER) { it.title },
                        )
                        .drop(offset).take(safeLimit).map(::podcastToMediaItem)
                    parentId == DOWNLOADS_ID || parentId == LATEST_ID || parentId.startsWith(FEED_PREFIX) ->
                        runtime.listAutoEpisodes(
                            feedId = parentId.takeIf { it.startsWith(FEED_PREFIX) }?.removePrefix(FEED_PREFIX),
                            downloadedOnly = parentId == DOWNLOADS_ID,
                            unplayedOnly = parentId == LATEST_ID,
                            limit = safeLimit,
                            offset = offset,
                        ).map(::episodeToMediaItem)
                    else -> emptyList()
                }
                LibraryResult.ofItemList(ImmutableList.copyOf(items), params)
            }
        }

        override fun onGetItem(
            session: MediaLibrarySession,
            browser: MediaSession.ControllerInfo,
            mediaId: String,
        ): ListenableFuture<LibraryResult<MediaItem>> {
            if (mediaId == BRIEFINGS_ID || mediaId.startsWith(BRIEFING_PREFIX)) {
                return serviceScope.future(Dispatchers.IO) {
                    val item = if (mediaId == BRIEFINGS_ID) briefingFolder(session, browser)
                        else localBriefing(session, browser, mediaId)
                    if (item == null) LibraryResult.ofError(SessionError.ERROR_BAD_VALUE)
                    else LibraryResult.ofItem(item, null)
                }
            }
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
                val results = runtime.searchAudioItems(query, 30)
                    .drop(browseOffset(page, safeLimit)).take(safeLimit).map(::episodeToMediaItem)
                LibraryResult.ofItemList(ImmutableList.copyOf(results), params)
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
                    if (item.mediaId.startsWith(BRIEFING_PREFIX)) {
                        resolved.add(requireNotNull(localBriefing(mediaSession, controller, item.mediaId)))
                    } else {
                        resolved.add(resolveMediaItem(item))
                    }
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
                    if (item.mediaId.startsWith(BRIEFING_PREFIX)) {
                        resolved.add(requireNotNull(localBriefing(mediaSession, controller, item.mediaId)))
                        continue
                    }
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
                    ?: runtime.listAutoEpisodes(feedId = null, downloadedOnly = false, limit = 1, unplayedOnly = true).firstOrNull()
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

    private fun briefingFolder(session: MediaSession, browser: MediaSession.ControllerInfo): MediaItem? {
        if (!isCar(session, browser) || !briefings.enabled()) return null
        val supported = supportsBriefings(session, browser)
        val metadata = MediaMetadata.Builder()
            .setTitle("Audio briefings")
            .setSubtitle(if (supported) briefings.status else "Generation unavailable on this display")
            .setIsBrowsable(true)
            .setIsPlayable(false)
            .setMediaType(MediaMetadata.MEDIA_TYPE_FOLDER_PODCASTS)
        if (supported && briefings.status != AutoBriefings.BUSY) {
            metadata.setSupportedCommands(listOf(GENERATE_BRIEFING))
        }
        return MediaItem.Builder().setMediaId(BRIEFINGS_ID).setMediaMetadata(metadata.build()).build()
    }

    private fun localBriefing(
        session: MediaSession,
        controller: MediaSession.ControllerInfo,
        mediaId: String,
    ): MediaItem? {
        if (controller.uid != applicationInfo.uid && !(isCar(session, controller) && briefings.enabled())) return null
        val name = mediaId.removePrefix(BRIEFING_PREFIX) + ".mp3"
        if (!BRIEFING_FILE.matches(name)) return null
        val file = File(BriefingStorage.directory(applicationContext), name)
        return if (file.isFile && file.length() > 0L) briefingItem(file) else null
    }

    private fun briefingItem(file: File): MediaItem {
        val date = DateFormat.getDateTimeInstance(DateFormat.SHORT, DateFormat.SHORT).format(Date(file.lastModified()))
        return MediaItem.Builder()
            .setMediaId(BRIEFING_PREFIX + file.nameWithoutExtension)
            .setUri(Uri.fromFile(file))
            .setMimeType("audio/mpeg")
            .setMediaMetadata(
                MediaMetadata.Builder()
                    .setTitle("Briefing · $date")
                    .setArtist("Sough · ElevenLabs")
                    .setIsBrowsable(false)
                    .setIsPlayable(true)
                    .setMediaType(MediaMetadata.MEDIA_TYPE_PODCAST_EPISODE)
                    .build(),
            )
            .build()
    }

    private fun rootCategories(): List<MediaItem> = listOf(
        browsableFolderItem(QUEUE_ID, "Up Next", MediaMetadata.MEDIA_TYPE_FOLDER_PLAYLISTS),
        browsableFolderItem(LATEST_ID, "Unplayed", MediaMetadata.MEDIA_TYPE_FOLDER_PODCASTS),
        browsableFolderItem(DOWNLOADS_ID, "Downloads", MediaMetadata.MEDIA_TYPE_FOLDER_ALBUMS),
        browsableFolderItem(PODCASTS_ID, "Shows", MediaMetadata.MEDIA_TYPE_FOLDER_PODCASTS),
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
            .setSubtitle(ep.browseSubtitle())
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
        private const val BRIEFINGS_ID = "sough://briefings"
        private const val GENERATE_BRIEFING = "academy.rawkode.sough.GENERATE_UNREAD"
        private val BRIEFING_FILE = Regex("[A-Za-z0-9_-]{1,128}[.]mp3")
        private const val DOWNLOADS_ID = "sough://downloads"
        private const val LATEST_ID = "sough://latest"
        private const val PODCASTS_ID = "sough://podcasts"
        private const val FEED_PREFIX = "sough://feed/"
        const val EPISODE_PREFIX = "sough://episode/"
        const val BRIEFING_PREFIX = "${EPISODE_PREFIX}briefing:"
        const val EXTRA_FEED_ID = "sough.feedId"
        const val EXTRA_EPISODE_ID = "sough.episodeId"
        const val EXTRA_AUDIO_URL = "sough.audioUrl"
        const val EXTRA_SAVED_POS_MS = "sough.savedPositionMs"
        const val EXTRA_DURATION_MS = "sough.durationMs"

        private const val CHECKPOINT_INTERVAL_MS = 10_000L
        private const val DEFAULT_SKIP_BACK_MS = 15_000L
        private const val DEFAULT_SKIP_FORWARD_MS = 30_000L

        fun extractEpisodeId(mediaId: String?): String? {
            // Device-only briefings are not library episodes. Never checkpoint,
            // mark played, or consume a synced queue entry for one.
            if (mediaId.isNullOrBlank() || mediaId.startsWith(BRIEFING_PREFIX)) return null
            return if (mediaId.startsWith(EPISODE_PREFIX)) {
                mediaId.removePrefix(EPISODE_PREFIX)
            } else {
                mediaId
            }
        }
    }
}

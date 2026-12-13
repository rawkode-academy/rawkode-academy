package academy.rawkode.sough

import android.content.ComponentName
import android.content.Context
import android.net.Uri
import android.os.Bundle
import android.os.Handler
import android.os.Looper
import androidx.core.content.ContextCompat
import androidx.media3.common.MediaItem
import androidx.media3.common.MediaMetadata
import androidx.media3.common.PlaybackParameters
import androidx.media3.common.Player
import androidx.media3.session.MediaController
import androidx.media3.session.SessionToken
import com.google.common.util.concurrent.ListenableFuture
import io.flutter.plugin.common.EventChannel
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.launch

/**
 * Bridges Flutter playback calls to [SoughMediaLibraryService] via [MediaController]
 * and streams live [Player] state updates back over Flutter's EventChannel.
 */
internal class SoughMediaControllerBridge(
    private val context: Context,
    private val runtime: SoughNativeRuntime,
    private val scope: CoroutineScope,
) : EventChannel.StreamHandler {

    private val mainHandler = Handler(Looper.getMainLooper())
    private var eventSink: EventChannel.EventSink? = null
    private var controllerFuture: ListenableFuture<MediaController>? = null
    private var controller: MediaController? = null

    private var sleepEndOfEpisode = false
    private var sleepDeadlineMs: Long? = null

    private val ticker = object : Runnable {
        override fun run() {
            checkSleepTimer()
            emitState()
            if (controller?.isPlaying == true || sleepDeadlineMs != null) {
                mainHandler.postDelayed(this, 1000L)
            }
        }
    }

    private val playerListener = object : Player.Listener {
        override fun onIsPlayingChanged(isPlaying: Boolean) {
            scheduleOrCancelTicker()
            emitState()
        }

        override fun onPlaybackStateChanged(playbackState: Int) {
            if (playbackState == Player.STATE_ENDED && sleepEndOfEpisode) {
                sleepEndOfEpisode = false
                controller?.pause()
            }
            emitState()
        }

        override fun onMediaItemTransition(mediaItem: MediaItem?, reason: Int) {
            if (sleepEndOfEpisode && reason == Player.MEDIA_ITEM_TRANSITION_REASON_AUTO) {
                sleepEndOfEpisode = false
                controller?.pause()
            }
            emitState()
        }

        override fun onPlaybackParametersChanged(playbackParameters: PlaybackParameters) {
            emitState()
        }
    }

    override fun onListen(arguments: Any?, events: EventChannel.EventSink?) {
        eventSink = events
        ensureConnected {
            emitState()
            scheduleOrCancelTicker()
        }
    }

    override fun onCancel(arguments: Any?) {
        eventSink = null
    }

    fun playEpisode(map: Map<String, Any?>) {
        val ep = AutoEpisodeRecord.fromMap(map)
        ensureConnected { ctrl ->
            val streamUri = ep.downloadedPath?.let { java.io.File(it) }
                ?.takeIf { it.exists() && it.length() > 0L }
                ?.let { Uri.fromFile(it) }
                ?: (runCatching { Uri.parse(ep.audioUrl ?: "") }.getOrNull() ?: Uri.EMPTY)

            val extras = Bundle().apply {
                putString(SoughMediaLibraryService.EXTRA_FEED_ID, ep.feedId)
                putString(SoughMediaLibraryService.EXTRA_EPISODE_ID, ep.id)
                putString(SoughMediaLibraryService.EXTRA_AUDIO_URL, ep.audioUrl)
                putLong(SoughMediaLibraryService.EXTRA_SAVED_POS_MS, ep.positionMs)
                ep.durationMs?.let { putLong(SoughMediaLibraryService.EXTRA_DURATION_MS, it) }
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

            val mediaItem = MediaItem.Builder()
                .setMediaId("${SoughMediaLibraryService.EPISODE_PREFIX}${ep.id}")
                .setUri(streamUri)
                .apply {
                    ep.audioMime?.takeIf { it.isNotBlank() }?.let(::setMimeType)
                }
                .setMediaMetadata(mdBuilder.build())
                .build()

            ctrl.setMediaItem(mediaItem, ep.positionMs.coerceAtLeast(0L))
            ctrl.prepare()
            ctrl.play()
            scheduleOrCancelTicker()
            emitState()
        }
    }

    fun pause() {
        ensureConnected { ctrl ->
            ctrl.pause()
            checkpointFromPlayer(ctrl)
            emitState()
        }
    }

    fun resume() {
        ensureConnected { ctrl ->
            if (ctrl.currentMediaItem == null) {
                scope.launch(Dispatchers.IO) {
                    val queue = runCatching { runtime.listQueue() }.getOrDefault(emptyList())
                    val first = queue.firstOrNull() ?: return@launch
                    mainHandler.post {
                        playEpisode(
                            mapOf(
                                "id" to first.id,
                                "feedId" to first.feedId,
                                "feedTitle" to first.feedTitle,
                                "title" to first.title,
                                "summary" to first.summary,
                                "artworkUrl" to first.artworkUrl,
                                "audioUrl" to first.audioUrl,
                                "audioMime" to first.audioMime,
                                "durationMs" to first.durationMs,
                                "publishedAt" to first.publishedAt,
                                "positionMs" to first.positionMs,
                                "isPlayed" to first.isPlayed,
                                "downloadedPath" to first.downloadedPath,
                            ),
                        )
                    }
                }
                return@ensureConnected
            }
            ctrl.play()
            scheduleOrCancelTicker()
            emitState()
        }
    }

    fun seekTo(positionMs: Long) {
        ensureConnected { ctrl ->
            ctrl.seekTo(positionMs.coerceAtLeast(0L))
            checkpointFromPlayer(ctrl)
            emitState()
        }
    }

    fun skipBy(deltaMs: Long) {
        ensureConnected { ctrl ->
            val dur = ctrl.duration.takeIf { it > 0L } ?: Long.MAX_VALUE
            val target = (ctrl.currentPosition + deltaMs).coerceIn(0L, dur)
            ctrl.seekTo(target)
            checkpointFromPlayer(ctrl)
            emitState()
        }
    }

    fun setSpeed(speed: Double) {
        ensureConnected { ctrl ->
            ctrl.setPlaybackSpeed(speed.toFloat().coerceIn(0.5f, 3.0f))
            emitState()
        }
    }

    fun setSleepTimer(minutes: Int?, endOfEpisode: Boolean) {
        sleepEndOfEpisode = endOfEpisode
        sleepDeadlineMs = if (!endOfEpisode && minutes != null && minutes > 0) {
            System.currentTimeMillis() + minutes * 60_000L
        } else {
            null
        }
        scheduleOrCancelTicker()
        emitState()
    }

    fun playNext() {
        ensureConnected { ctrl ->
            if (ctrl.hasNextMediaItem()) {
                ctrl.seekToNextMediaItem()
            } else {
                scope.launch(Dispatchers.IO) {
                    val queue = runCatching { runtime.listQueue() }.getOrDefault(emptyList())
                    val currentId = SoughMediaLibraryService.extractEpisodeId(ctrl.currentMediaItem?.mediaId)
                    val idx = queue.indexOfFirst { it.id == currentId }
                    val next = queue.getOrNull(idx + 1) ?: return@launch
                    mainHandler.post { playRecord(next) }
                }
            }
        }
    }

    fun playPrevious() {
        ensureConnected { ctrl ->
            if (ctrl.currentPosition > 4000L) {
                ctrl.seekTo(0L)
            } else if (ctrl.hasPreviousMediaItem()) {
                ctrl.seekToPreviousMediaItem()
            } else {
                scope.launch(Dispatchers.IO) {
                    val queue = runCatching { runtime.listQueue() }.getOrDefault(emptyList())
                    val currentId = SoughMediaLibraryService.extractEpisodeId(ctrl.currentMediaItem?.mediaId)
                    val idx = queue.indexOfFirst { it.id == currentId }
                    val prev = if (idx > 0) queue[idx - 1] else return@launch
                    mainHandler.post { playRecord(prev) }
                }
            }
        }
    }

    fun dispose() {
        mainHandler.removeCallbacks(ticker)
        controller?.removeListener(playerListener)
        controllerFuture?.let { MediaController.releaseFuture(it) }
        controllerFuture = null
        controller = null
        eventSink = null
    }

    private fun playRecord(ep: AutoEpisodeRecord) {
        playEpisode(
            mapOf(
                "id" to ep.id,
                "feedId" to ep.feedId,
                "feedTitle" to ep.feedTitle,
                "title" to ep.title,
                "summary" to ep.summary,
                "artworkUrl" to ep.artworkUrl,
                "audioUrl" to ep.audioUrl,
                "audioMime" to ep.audioMime,
                "durationMs" to ep.durationMs,
                "publishedAt" to ep.publishedAt,
                "positionMs" to ep.positionMs,
                "isPlayed" to ep.isPlayed,
                "downloadedPath" to ep.downloadedPath,
            ),
        )
    }

    private fun ensureConnected(onReady: (MediaController) -> Unit) {
        controller?.let {
            onReady(it)
            return
        }
        val future = controllerFuture ?: MediaController.Builder(
            context,
            SessionToken(context, ComponentName(context, SoughMediaLibraryService::class.java)),
        ).buildAsync().also { controllerFuture = it }

        future.addListener(
            {
                runCatching { future.get() }.onSuccess { ctrl ->
                    if (controller == null) {
                        controller = ctrl
                        ctrl.addListener(playerListener)
                    }
                    onReady(ctrl)
                }
            },
            ContextCompat.getMainExecutor(context),
        )
    }

    private fun scheduleOrCancelTicker() {
        mainHandler.removeCallbacks(ticker)
        if (controller?.isPlaying == true || sleepDeadlineMs != null) {
            mainHandler.postDelayed(ticker, 1000L)
        }
    }

    private fun checkSleepTimer() {
        val deadline = sleepDeadlineMs ?: return
        if (System.currentTimeMillis() >= deadline) {
            sleepDeadlineMs = null
            pause()
        }
    }

    private fun checkpointFromPlayer(ctrl: MediaController) {
        val epId = SoughMediaLibraryService.extractEpisodeId(ctrl.currentMediaItem?.mediaId) ?: return
        val pos = ctrl.currentPosition.coerceAtLeast(0L)
        val dur = ctrl.duration.takeIf { it > 0L }
        scope.launch(Dispatchers.IO) {
            runCatching {
                runtime.updatePlaybackProgress(
                    itemId = epId,
                    positionMs = pos,
                    durationMs = dur,
                    played = null,
                )
            }
        }
    }

    private fun emitState() {
        val sink = eventSink ?: return
        val ctrl = controller
        val item = ctrl?.currentMediaItem
        val meta = item?.mediaMetadata
        val extras = meta?.extras
        val episodeId = item?.mediaId?.removePrefix(SoughMediaLibraryService.EPISODE_PREFIX)
        val feedId = extras?.getString(SoughMediaLibraryService.EXTRA_FEED_ID)
        val audioUrl = extras?.getString(SoughMediaLibraryService.EXTRA_AUDIO_URL)
        val extraDur = extras?.getLong(SoughMediaLibraryService.EXTRA_DURATION_MS, -1L)?.takeIf { it > 0L }
        val durationMs = ctrl?.duration?.takeIf { it > 0L } ?: extraDur ?: 0L
        val sleepRem = sleepDeadlineMs?.let { (it - System.currentTimeMillis()).coerceAtLeast(0L) }

        sink.success(
            mapOf(
                "episodeId" to episodeId,
                "feedId" to feedId,
                "title" to meta?.title?.toString(),
                "podcastTitle" to (meta?.artist?.toString() ?: meta?.albumTitle?.toString()),
                "artworkUrl" to meta?.artworkUri?.toString(),
                "audioUrl" to audioUrl,
                "isPlaying" to (ctrl?.isPlaying == true),
                "isBuffering" to (ctrl?.playbackState == Player.STATE_BUFFERING),
                "positionMs" to (ctrl?.currentPosition?.coerceAtLeast(0L) ?: 0L),
                "durationMs" to durationMs,
                "speed" to ((ctrl?.playbackParameters?.speed ?: 1.0f).toDouble()),
                "sleepTimerRemainingMs" to sleepRem,
                "queueIds" to emptyList<String>(),
            ),
        )
    }
}

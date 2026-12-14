package academy.rawkode.sough

import android.content.ComponentName
import android.content.Context
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.media3.common.MediaItem
import androidx.media3.common.Player
import androidx.media3.session.MediaController
import androidx.media3.session.SessionToken
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.guava.await

/** Main-thread controller. The service owns playback beyond the activity lifetime. */
internal class Playback : Player.Listener {
    private var controller: MediaController? = null
    var connected by mutableStateOf(false)
        private set
    var activeId by mutableStateOf<String?>(null)
        private set
    var playing by mutableStateOf(false)
        private set
    var error by mutableStateOf(false)
        private set

    suspend fun connect(context: Context) {
        val token = SessionToken(context, ComponentName(context, SoughMediaLibraryService::class.java))
        val future = MediaController.Builder(context, token).buildAsync()
        try {
            val player = future.await()
            connected = true
            controller = player
            player.addListener(this)
            update(player)
        } catch (e: CancellationException) {
            MediaController.releaseFuture(future)
            throw e
        } catch (_: Exception) {
            error = true
        }
    }

    override fun onEvents(player: Player, events: Player.Events) = update(player)

    private fun update(player: Player) {
        activeId = SoughMediaLibraryService.extractEpisodeId(player.currentMediaItem?.mediaId)
        playing = player.isPlaying
        error = player.playerError != null
    }

    fun toggle(id: String) {
        val player = controller ?: return
        if (id == activeId && playing && !error) {
            player.pause()
            return
        }
        if (id != activeId || error || player.playbackState == Player.STATE_ENDED) {
            // The service resolves the download/stream and resume position from Rust.
            val mediaId = SoughMediaLibraryService.EPISODE_PREFIX + id
            player.setMediaItem(MediaItem.Builder().setMediaId(mediaId).build())
            player.prepare()
        }
        player.play()
    }

    fun disconnect() {
        controller?.removeListener(this)
        controller?.release()
        connected = false
        controller = null
    }
}

package academy.rawkode.sough

import androidx.compose.foundation.layout.*
import androidx.compose.material3.*
import androidx.compose.runtime.*
import androidx.compose.ui.Modifier
import androidx.compose.ui.unit.dp
import androidx.media3.common.Player
import androidx.media3.session.MediaController
import androidx.media3.session.SessionToken
import android.content.ComponentName
import kotlinx.coroutines.*
import kotlinx.coroutines.isActive
import kotlinx.coroutines.guava.await

// This controller outlives the activity, including rotation and screen-off.
private object SleepTimer {
    private val scope = CoroutineScope(SupervisorJob() + Dispatchers.Main.immediate)
    private var job: Job? = null
    var choice by mutableStateOf("Off")
    fun set(app: SoughApplication, value: String) {
        job?.cancel()
        choice = value
        if (value == "Off") return
        job = scope.launch {
            val token = SessionToken(app, ComponentName(app, SoughMediaLibraryService::class.java))
            val future = MediaController.Builder(app, token).buildAsync()
            try {
                val player = future.await()
                val minutes = value.toIntOrNull()
                if (minutes != null) delay(minutes * 60000L)
                else {
                    val id = player.currentMediaItem?.mediaId ?: return@launch
                    while (player.currentMediaItem?.mediaId == id && player.playbackState != Player.STATE_ENDED) delay(250)
                }
                player.pause()
            } catch (_: Exception) {
                // Losing the service also cancels the timer.
            } finally {
                if (isActive) choice = "Off"
                MediaController.releaseFuture(future)
            }
        }
    }
}

@Composable
internal fun PlayerBar(player: Playback, queue: List<Story>, w: WorkspaceModel) {
    val id = player.activeId ?: return
    var expanded by remember { mutableStateOf(false) }
    val entry = queue.find { it.id == id }
    val feed = w.subscriptions.find { it.id == entry?.item?.feedId }
    val speed = feed?.playbackSpeedMillis ?: w.prefs?.defaultPlaybackSpeedMillis
    LaunchedEffect(id, speed) {
        if (speed != null && player.connected) player.speed((speed.toFloat() / 1000).coerceIn(0.5f, 3f))
    }
    Surface(tonalElevation = 4.dp) {
        Column(Modifier.navigationBarsPadding().padding(horizontal = 12.dp)) {
            Row(Modifier.fillMaxWidth()) {
                TextButton({ expanded = !expanded }, Modifier.weight(1f)) {
                    Text(entry?.title ?: player.title.ifBlank { "Now playing" }, maxLines = 2)
                }
                FilledTonalButton({ player.toggle(id) }, enabled = player.connected) {
                    Text(if (player.playing && !player.error) "Pause" else "Play")
                }
            }
            if (expanded) {
                var drag by remember(id) { mutableStateOf<Float?>(null) }
                val max = player.duration.coerceAtLeast(1).toFloat()
                Text("${player.position / 1000}s / ${player.duration / 1000}s")
                Slider(drag ?: player.position.toFloat().coerceIn(0f, max), { drag = it },
                    valueRange = 0f..max, onValueChangeFinished = {
                        drag?.let { player.seek(it.toLong()) }
                        drag = null
                    })
                val back = w.prefs?.skipBackSeconds?.toLong() ?: 15
                val forward = w.prefs?.skipForwardSeconds?.toLong() ?: 30
                Strip {
                    TextButton({ player.previous(queue) }) { Text("Previous") }
                    TextButton({ player.next(queue) }) { Text("Next") }
                    TextButton({ player.seek(player.position - back * 1000) }) { Text("−${back}s") }
                    TextButton({ player.seek(player.position + forward * 1000) }) { Text("+${forward}s") }
                    Choice("Speed", player.rate, rates.map { it.toFloat() / 1000 }) { player.speed(it) }
                    if (!id.startsWith("briefing:")) TextButton(player::markPlayed) { Text("Mark played") }
                    Choice("Sleep", SleepTimer.choice, listOf("Off", "10", "15", "30", "60", "End of episode")) {
                        SleepTimer.set(w.app, it)
                    }
                }
            }
        }
    }
}

package academy.rawkode.sough

import androidx.compose.foundation.*
import androidx.compose.foundation.layout.*
import androidx.compose.material3.*
import androidx.compose.runtime.*
import androidx.compose.ui.Modifier
import androidx.compose.ui.text.input.PasswordVisualTransformation
import androidx.lifecycle.compose.collectAsStateWithLifecycle
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.withContext
import java.util.Date

@Composable
internal fun Briefings(w: WorkspaceModel, player: Playback) {
    val jobs = w.app.briefings
    val store = jobs.storage
    val revision by jobs.changes.collectAsStateWithLifecycle()
    val running = jobs.status == AutoBriefings.BUSY
    val ready = !w.busy && !running
    val pending = remember(revision) { jobs.pending.exists() }
    val files = remember(revision) {
        jobs.directory.listFiles().orEmpty().filter { it.name.matches(Regex("""[a-zA-Z0-9_-]{1,128}\.mp3""")) }
            .sortedByDescending { it.lastModified() }
    }
    Text(jobs.status)
    if (running) TextButton(jobs::cancel) { Text("Cancel generation") }
    fun configure(block: BriefingStorage.() -> Unit) {
        w.runAction {
            store.block()
            jobs.changed()
        }
    }
    BriefingStorage.Provider.entries.forEach { provider ->
        val name = if (provider == BriefingStorage.Provider.ELEVEN) "ElevenLabs" else "Gemini"
        var key by remember { mutableStateOf("") }
        OutlinedTextField(key, { key = it }, singleLine = true, visualTransformation = PasswordVisualTransformation(),
            label = { Text("$name API key" + if (store.hasKey(provider)) " · saved" else "") })
        Strip {
            TextButton({
                val value = key.trim()
                key = ""
                configure { setKey(value, provider) }
            }, enabled = ready && key.isNotBlank()) { Text("Save encrypted key") }
            if (store.hasKey(provider)) Confirm("Remove key", "Remove the $name key and disable car generation?", ready) {
                configure { setKey(null, provider) }
            }
        }
    }
    var first by remember { mutableStateOf(jobs.voices()[0]) }
    var second by remember { mutableStateOf(jobs.voices()[1]) }
    OutlinedTextField(first, { first = it }, label = { Text("Host A voice ID") })
    OutlinedTextField(second, { second = it }, label = { Text("Host B voice ID") })
    TextButton({ configure { setVoices(first.trim(), second.trim()) } }, enabled = ready) { Text("Save voices") }
    val canGenerate = ready && !BuildConfig.MIGRATION_TEST && store.hasKey() && store.hasKey(BriefingStorage.Provider.GEMINI)
    if (store.autoEnabled()) {
        TextButton({ configure { setAutoEnabled(false) } }, enabled = !w.busy) { Text("Disable generation in Android Auto") }
    } else Confirm("Enable generation in Android Auto",
        "Each explicit car request may send unread article text to Gemini and generated speech to ElevenLabs. Both can charge you. Uses one host.",
        canGenerate) { configure { setAutoEnabled(true) } }
    if (pending) {
        Text("An earlier request may have cost money. Check both providers before clearing.")
        TextButton({ jobs.resume() }, enabled = ready && store.hasKey()) { Text("Check existing Studio project") }
        Confirm("Clear pending", "Forget only the local request marker? This cannot cancel provider charges.", ready) {
            w.runAction { check(jobs.pending.delete()); jobs.changed() }
        }
    } else {
        var folder by remember { mutableStateOf<String?>(null) }
        var hosts by remember { mutableIntStateOf(1) }
        var instructions by remember { mutableStateOf("") }
        var review by remember { mutableStateOf<List<String>?>(null) }
        val options = w.folders.associate { it.name to it.id }
        Choice("Folder", options.entries.find { it.value == folder }?.key ?: "All", listOf("All") + options.keys) {
            folder = options[it]
        }
        Choice("Hosts", hosts, listOf(1, 2)) { hosts = it }
        OutlinedTextField(instructions, { instructions = it.take(3000) }, label = { Text("Optional directions") })
        TextButton({
            val selected = folder
            w.runAction {
                val articles = unreadText(selected, false)
                withContext(Dispatchers.Main) {
                    if (articles.isEmpty()) w.message = "No unread articles." else review = articles
                }
            }
        }, enabled = canGenerate) { Text("Review briefing") }
        review?.let { articles ->
            AlertDialog(
                shape = MaterialTheme.shapes.large,
                onDismissRequest = { review = null },
                title = { Text("Generate a paid briefing?") },
                text = {
                    Column(Modifier.verticalScroll(rememberScrollState())) {
                        Text("Gemini receives these articles and directions. ElevenLabs receives the script and saved voice IDs. Both may charge you.")
                        Text(jobs.voices().take(hosts).joinToString())
                        Text(instructions)
                        articles.forEach { Text(it); HorizontalDivider() }
                    }
                },
                confirmButton = { Button(shape = MaterialTheme.shapes.small, onClick = {
                    review = null
                    jobs.phone(articles, hosts, instructions)
                }, enabled = canGenerate) { Text("Generate") } },
                dismissButton = { TextButton({ review = null }) { Text("Cancel") } },
            )
        }
    }
    files.forEach { file ->
        val id = "briefing:" + file.nameWithoutExtension
        Text(Date(file.lastModified()).toString())
        Strip {
            TextButton({ player.toggle(id) }, enabled = player.connected) {
                Text(if (player.activeId == id && player.playing) "Pause" else "Play")
            }
            Confirm("Delete", "Delete this recording?", ready && player.activeId != id) {
                w.runAction { check(file.delete()); jobs.changed() }
            }
        }
    }
}

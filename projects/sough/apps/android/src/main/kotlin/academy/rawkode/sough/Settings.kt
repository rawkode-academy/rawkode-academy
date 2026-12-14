package academy.rawkode.sough

import android.net.Uri
import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.activity.result.contract.ActivityResultContracts.*
import androidx.browser.customtabs.CustomTabsIntent
import androidx.compose.foundation.*
import androidx.compose.foundation.layout.*
import androidx.compose.material3.*
import androidx.compose.runtime.*
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.unit.dp
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.withContext

@Composable
internal fun AccountPrompts(w: WorkspaceModel) {
    val context = LocalContext.current
    w.authUrl?.let { url ->
        var callback by remember(url) { mutableStateOf("") }
        AlertDialog(
            onDismissRequest = { w.finishAuth(null) }, title = { Text("Finish sign-in") },
            text = {
                Column {
                    Text("Return here after authorising. If the browser cannot redirect, paste the full localhost URL.")
                    TextButton({ runCatching { CustomTabsIntent.Builder().build().launchUrl(context, Uri.parse(url)) } }) {
                        Text("Reopen browser")
                    }
                    OutlinedTextField(callback, { callback = it }, singleLine = true, label = { Text("Redirect URL") })
                    w.message?.let { Text(it) }
                }
            },
            confirmButton = { Button({ w.finishAuth(callback.trim()) }, enabled = callback.isNotBlank()) { Text("Continue") } },
            dismissButton = { TextButton({ w.finishAuth(null) }) { Text("Cancel") } },
        )
    }
    w.importPreview?.let { (xml, summary) ->
        AlertDialog(
            onDismissRequest = { w.importPreview = null }, title = { Text("Import subscriptions") },
            text = {
                Text("${summary.newFeeds} new · ${summary.duplicateFeeds} duplicates\n" +
                    summary.folders.joinToString() + "\n" + summary.warnings.joinToString("\n"),
                    Modifier.verticalScroll(rememberScrollState()))
            },
            confirmButton = {
                Button({
                    w.importPreview = null
                    w.edit { w.app.feedRefresh.serially { importOpml(xml, true) } }
                }, enabled = !w.busy && summary.newFeeds > 0u) { Text("Import and refresh") }
            },
            dismissButton = { TextButton({ w.importPreview = null }) { Text("Cancel") } },
        )
    }
    if (w.lookback) AlertDialog(
        onDismissRequest = { w.catchUp(null) },
        title = { Text("Where should unread items begin?") },
        text = { Column { CatchUp(w) } },
        confirmButton = { TextButton({ w.catchUp(null) }) { Text("Keep all") } },
    )
}

@Composable
private fun CatchUp(w: WorkspaceModel) {
    w.cutoff?.let { Text("Caught up through ${java.util.Date(it * 1000)}") }
    Strip {
        listOf(0, 1, 7, 30, 90).forEach { days ->
            val time = System.currentTimeMillis() / 1000 - days * 86400L
            Confirm(if (days == 0) "Now" else "$days days",
                "Mark older items caught up through ${java.util.Date(time * 1000)}? This syncs across devices.",
                !w.busy && time > (w.cutoff ?: 0)) { w.catchUp(time) }
        }
    }
}

@Composable
private fun Account(w: WorkspaceModel) {
    val status = w.account ?: return
    if (status.signedIn) {
        Text(status.handle.orEmpty() + " · ${status.pendingMutations} pending")
        status.lastSyncAt?.let { Text("Last sync ${java.util.Date(it * 1000)}") }
        Strip {
            Button({ w.sync() }, enabled = !w.busy && status.remoteResetState == null && !BuildConfig.MIGRATION_TEST) {
                Text("Sync now")
            }
            Confirm("Sign out", "Disconnect this device? Pending changes may not sync.", !w.busy) {
                w.accountChange(null)
            }
        }
        status.remoteResetState?.let { Text("Sync paused · $it") }
        status.did?.let { did ->
            var typed by remember(did) { mutableStateOf("") }
            var show by remember { mutableStateOf(false) }
            TextButton({ show = !show }) { Text("Manage remote records") }
            if (show) {
                Text("Enter $did to confirm changes to remote Sough records.")
                OutlinedTextField(typed, { typed = it }, label = { Text("Account DID") })
                val allowed = typed == did && !w.busy && !BuildConfig.MIGRATION_TEST
                Confirm("Clear remote records", "Delete Sough records from this account and pause sync?", allowed) {
                    w.accountChange(did)
                    typed = ""
                }
                Confirm("Rebuild remote records", "Repopulate this account from the local library?",
                    allowed && status.remoteResetState != null) {
                    w.accountChange(did, true)
                    typed = ""
                }
            }
        }
    } else {
        var handle by remember { mutableStateOf("") }
        OutlinedTextField(handle, { handle = it }, label = { Text("AT Protocol handle") }, singleLine = true)
        Button({ w.sync(handle.trim().removePrefix("@")) }, enabled = !w.busy && handle.isNotBlank() && !BuildConfig.MIGRATION_TEST) {
            Text("Sign in")
        }
    }
}

@Composable
internal fun Settings(w: WorkspaceModel, player: Playback) {
    val open = rememberLauncherForActivityResult(OpenDocument()) { it?.let(w::preview) }
    val save = rememberLauncherForActivityResult(CreateDocument("text/xml")) { it?.let(w::export) }
    Column(Modifier.fillMaxSize().verticalScroll(rememberScrollState()).padding(16.dp),
        verticalArrangement = Arrangement.spacedBy(8.dp)) {
        Heading("Account and sync")
        Account(w)
        Heading("Catch up")
        CatchUp(w)
        Heading("Feeds")
        var minutes by remember { mutableIntStateOf(w.app.feedRefresh.minutes) }
        Choice("Refresh minutes (0 off)", minutes, listOf(0, 60, 360, 1440)) { value ->
            runCatching { w.app.feedRefresh.setMinutes(value) }.onSuccess { minutes = value }
                .onFailure { w.message = "Could not schedule background refresh." }
        }
        Strip {
            TextButton({ open.launch(arrayOf("*/*")) }, enabled = !w.busy) { Text("Import OPML") }
            TextButton({ save.launch("sough.opml") }, enabled = !w.busy) { Text("Export OPML") }
        }
        Heading("Playback")
        w.prefs?.let { settings ->
            val rate = settings.defaultPlaybackSpeedMillis
            val back = settings.skipBackSeconds
            val forward = settings.skipForwardSeconds
            val steps = listOf(5u, 10u, 15u, 20u, 30u, 45u, 60u, 90u)
            Choice("Speed ×1000", rate, rates) { w.edit { updatePreferences(it, forward, back) } }
            Choice("Skip back seconds", back, steps) { w.edit { updatePreferences(rate, forward, it) } }
            Choice("Skip forward seconds", forward, steps) { w.edit { updatePreferences(rate, it, back) } }
        }
        Heading("Appearance")
        fun applyTheme() {
            w.appearance.edit().putString("themePreset", w.preset).putString("themeMode", w.mode)
                .putString("darkFlavor", w.flavour).apply()
        }
        Choice("Theme", w.preset, listOf("materialYou") + palettes.keys) {
            w.preset = it
            w.flavour = ""
            applyTheme()
        }
        Choice("Mode", w.mode, listOf("system", "light", "dark")) { w.mode = it; applyTheme() }
        palettes[w.preset]?.keys?.drop(1)?.takeIf { it.size > 1 }?.let { variants ->
            Choice("Dark variant", w.flavour.ifEmpty { variants.first() }, variants) { w.flavour = it; applyTheme() }
        }
        Heading("Article priority")
        var prompt by remember { mutableStateOf(w.priority.getString("prompt", "").orEmpty()) }
        OutlinedTextField(prompt, { prompt = it.take(1200) }, label = { Text("On-device ranking preferences") })
        TextButton({
            w.priority.edit().putString("prompt", prompt.trim()).apply()
            w.ranks = emptyMap()
            w.message = "Ranking preferences saved."
        }) { Text("Save preferences") }
        Heading("NotebookLM")
        Notebook(w)
        Heading("Audio briefings")
        Briefings(w, player)
    }
}

@Composable
internal fun Heading(text: String) {
    HorizontalDivider()
    Text(text, style = MaterialTheme.typography.titleLarge)
}

@Composable
private fun Notebook(w: WorkspaceModel) {
    if (BuildConfig.NOTEBOOK_PROJECT.isEmpty()) {
        Text("Export requires a configured Google project.")
        return
    }
    val activity = LocalContext.current as MainActivity
    var review by remember { mutableStateOf<String?>(null) }
    var link by remember { mutableStateOf<String?>(null) }
    TextButton({
        w.runAction {
            val text = unreadText(null, true).joinToString("\n\n-----\n\n")
            withContext(Dispatchers.Main) {
                if (text.isBlank()) w.message = "No unread articles." else review = text
            }
        }
    }, enabled = !w.busy) { Text("Review unread articles") }
    Link(link, w)
    review?.let { text ->
        AlertDialog(
            onDismissRequest = { review = null }, title = { Text("Send this text to Google NotebookLM?") },
            text = { Text(text, Modifier.verticalScroll(rememberScrollState())) },
            confirmButton = { Button({
                review = null
                link = null
                activity.authoriseNotebook { token ->
                    if (token == null) w.message = "Google authorisation cancelled."
                    else w.runAction { uploadNotebook(text, token) { link = it } }
                }
            }, enabled = !w.busy) { Text("Authorise and send") } },
            dismissButton = { TextButton({ review = null }) { Text("Cancel") } },
        )
    }
}

package academy.rawkode.sough

import android.net.Uri
import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.activity.result.contract.ActivityResultContracts.*
import androidx.browser.customtabs.CustomTabsIntent
import androidx.compose.foundation.*
import androidx.compose.foundation.text.KeyboardActions
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.filled.*
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.ui.platform.LocalFocusManager
import androidx.compose.ui.text.input.ImeAction
import androidx.compose.ui.text.input.KeyboardType
import androidx.compose.foundation.layout.*
import androidx.compose.material3.*
import androidx.compose.runtime.*
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.withContext

@Composable
internal fun AccountPrompts(w: WorkspaceModel) {
    val context = LocalContext.current
    w.authUrl?.let { url ->
        var callback by remember(url) { mutableStateOf("") }
        AlertDialog(
            shape = MaterialTheme.shapes.large,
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
            confirmButton = { Button({ w.finishAuth(callback.trim()) }, enabled = callback.isNotBlank(), shape = MaterialTheme.shapes.small) { Text("Continue") } },
            dismissButton = { TextButton({ w.finishAuth(null) }) { Text("Cancel") } },
        )
    }
    w.importPreview?.let { (xml, summary) ->
        AlertDialog(
            shape = MaterialTheme.shapes.large,
            onDismissRequest = { w.importPreview = null }, title = { Text("Import subscriptions") },
            text = {
                Text("${summary.newFeeds} new · ${summary.duplicateFeeds} duplicates\n" +
                    summary.folders.joinToString() + "\n" + summary.warnings.joinToString("\n"),
                    Modifier.verticalScroll(rememberScrollState()))
            },
            confirmButton = {
                Button(shape = MaterialTheme.shapes.small, onClick = {
                    w.importPreview = null
                    w.edit { w.app.feedRefresh.serially { importOpml(xml, true) } }
                }, enabled = !w.busy && summary.newFeeds > 0u) { Text("Import and refresh") }
            },
            dismissButton = { TextButton({ w.importPreview = null }) { Text("Cancel") } },
        )
    }
    if (w.lookback) AlertDialog(
        shape = MaterialTheme.shapes.large,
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
            Confirm(when (days) { 0 -> "Now"; 1 -> "1 day"; else -> "$days days" },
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
            Button({ w.sync() }, shape = MaterialTheme.shapes.small,
                enabled = !w.busy && status.remoteResetState == null && !BuildConfig.MIGRATION_TEST) {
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
        SignInForm(!w.busy && !BuildConfig.MIGRATION_TEST, w.signingIn, w.accountError,
            { w.accountError = null }, { w.sync(it) })
    }
}

@Composable
internal fun SignInForm(enabled: Boolean, working: Boolean, failure: String?, clearError: () -> Unit,
                        submit: (String) -> Unit) {
    var handle by rememberSaveable { mutableStateOf("") }
    var invalid by rememberSaveable { mutableStateOf(false) }
    val focus = LocalFocusManager.current
    val identifier = accountIdentifier(handle)
    fun start() {
        if (!enabled || handle.isBlank()) return
        invalid = identifier == null
        if (identifier != null) {
            handle = identifier
            focus.clearFocus()
            submit(identifier)
        }
    }
    Text("Sync your library across devices with your AT Protocol account.",
        style = MaterialTheme.typography.bodyMedium, color = MaterialTheme.colorScheme.onSurfaceVariant)
    val problem = if (invalid) "Enter a handle like name.example or a DID." else failure
    OutlinedTextField(handle, { handle = it; invalid = false; clearError() },
        modifier = Modifier.fillMaxWidth(), enabled = !working,
        label = { Text("Handle or DID") }, placeholder = { Text("name.example") },
        isError = problem != null, singleLine = true,
        supportingText = if (problem != null) {{ Text(problem) }} else null,
        keyboardOptions = KeyboardOptions(keyboardType = KeyboardType.Uri, autoCorrectEnabled = false,
            imeAction = ImeAction.Go),
        keyboardActions = KeyboardActions(onGo = { start() }))
    Button(::start, Modifier.fillMaxWidth(), enabled = enabled && handle.isNotBlank(), shape = MaterialTheme.shapes.small) {
        Text(if (working) "Signing in…" else "Sign in")
    }
}

@Composable
internal fun PreferenceGroup(title: String, detail: String, startOpen: Boolean = false, content: @Composable ColumnScope.() -> Unit) {
    var expanded by rememberSaveable { mutableStateOf(startOpen) }
    OutlinedCard(colors = CardDefaults.outlinedCardColors(containerColor = MaterialTheme.colorScheme.surfaceContainerLow),
        border = BorderStroke(1.dp, MaterialTheme.colorScheme.outlineVariant)) {
        ListItem(
            headlineContent = { Text(title, style = MaterialTheme.typography.titleMedium) },
            supportingContent = { Text(detail) },
            trailingContent = {
                Icon(if (expanded) Icons.Default.KeyboardArrowUp else Icons.Default.KeyboardArrowDown,
                    if (expanded) "Collapse" else "Expand")
            },
            colors = ListItemDefaults.colors(containerColor = androidx.compose.ui.graphics.Color.Transparent),
            modifier = Modifier.clickable { expanded = !expanded },
        )
        if (expanded) Column(Modifier.fillMaxWidth().padding(start = 16.dp, end = 16.dp, bottom = 16.dp),
            verticalArrangement = Arrangement.spacedBy(8.dp), content = content)
    }
}

@Composable
internal fun AccountCard(content: @Composable ColumnScope.() -> Unit) {
    OutlinedCard(colors = CardDefaults.outlinedCardColors(containerColor = MaterialTheme.colorScheme.surfaceContainerHigh),
        border = BorderStroke(1.dp, MaterialTheme.colorScheme.outlineVariant)) {
        Column(Modifier.fillMaxWidth().padding(18.dp), verticalArrangement = Arrangement.spacedBy(12.dp)) {
            Text("Account and sync", style = MaterialTheme.typography.titleLarge)
            content()
        }
    }
}

@Composable
internal fun SectionLabel(text: String) {
    Text(text.uppercase(), Modifier.padding(top = 16.dp, bottom = 4.dp, start = 4.dp), style = MaterialTheme.typography.labelMedium,
        color = MaterialTheme.colorScheme.primary, letterSpacing = 1.2.sp)
}

@Composable
internal fun Settings(w: WorkspaceModel, player: Playback) {
    val open = rememberLauncherForActivityResult(OpenDocument()) { it?.let(w::preview) }
    val save = rememberLauncherForActivityResult(CreateDocument("text/xml")) { it?.let(w::export) }
    Column(Modifier.fillMaxSize().imePadding().verticalScroll(rememberScrollState()).padding(16.dp),
        verticalArrangement = Arrangement.spacedBy(8.dp)) {
        AccountCard { Account(w) }
        SectionLabel("Preferences")
        PreferenceGroup("Catch up", "Choose where new items begin") {
            CatchUp(w)
        }
        PreferenceGroup("Feeds", "Background refresh and OPML") {
            var minutes by remember { mutableIntStateOf(w.app.feedRefresh.minutes) }
            Choice("Refresh minutes (0 off)", minutes, listOf(0, 60, 360, 1440)) { value ->
                runCatching { w.app.feedRefresh.setMinutes(value) }.onSuccess { minutes = value }
                    .onFailure { w.message = "Could not schedule background refresh." }
            }
            Strip {
                TextButton({ open.launch(arrayOf("*/*")) }, enabled = !w.busy) { Text("Import OPML") }
                TextButton({ save.launch("sough.opml") }, enabled = !w.busy) { Text("Export OPML") }
            }
        }
        PreferenceGroup("Playback", "Speed and skip intervals") {
            w.prefs?.let { settings ->
                val rate = settings.defaultPlaybackSpeedMillis
                val back = settings.skipBackSeconds
                val forward = settings.skipForwardSeconds
                val steps = listOf(5u, 10u, 15u, 20u, 30u, 45u, 60u, 90u)
                val speeds = rates.associateBy { "${it.toFloat() / 1000}×" }
                Choice("Speed", "${rate.toFloat() / 1000}×", speeds.keys.toList()) { speed ->
                    w.edit { updatePreferences(speeds.getValue(speed), forward, back) }
                }
                Choice("Skip back seconds", back, steps) { w.edit { updatePreferences(rate, forward, it) } }
                Choice("Skip forward seconds", forward, steps) { w.edit { updatePreferences(rate, it, back) } }
            }
        }
        PreferenceGroup("Appearance", "Theme and colour mode") {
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
        }
        PreferenceGroup("Article priority", "On-device ranking") {
            var prompt by remember { mutableStateOf(w.priority.getString("prompt", "").orEmpty()) }
            OutlinedTextField(prompt, { prompt = it.take(1200) }, label = { Text("On-device ranking preferences") })
            TextButton({
                w.priority.edit().putString("prompt", prompt.trim()).apply()
                w.ranks = emptyMap()
                w.message = "Ranking preferences saved."
            }) { Text("Save preferences") }
        }
        PreferenceGroup("NotebookLM", "Export articles") {
            Notebook(w)
        }
        PreferenceGroup("Audio briefings", "Voices, providers and recordings") {
            Briefings(w, player)
        }
    }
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
            shape = MaterialTheme.shapes.large,
            onDismissRequest = { review = null }, title = { Text("Send this text to Google NotebookLM?") },
            text = { Text(text, Modifier.verticalScroll(rememberScrollState())) },
            confirmButton = { Button(shape = MaterialTheme.shapes.small, onClick = {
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

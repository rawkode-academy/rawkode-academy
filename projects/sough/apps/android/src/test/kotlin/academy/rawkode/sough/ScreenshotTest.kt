package academy.rawkode.sough

import androidx.compose.foundation.layout.*
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.verticalScroll
import androidx.compose.material.icons.filled.Home
import androidx.compose.material.icons.filled.PlayArrow
import androidx.compose.material.icons.filled.FavoriteBorder
import androidx.compose.material.icons.filled.DateRange
import androidx.compose.material.icons.filled.Share
import androidx.compose.material.icons.filled.Refresh
import androidx.compose.material3.*
import androidx.compose.runtime.Composable
import androidx.compose.ui.Modifier
import android.graphics.Bitmap
import android.graphics.Canvas
import android.view.View
import androidx.compose.ui.platform.LocalView
import androidx.compose.ui.test.junit4.createComposeRule
import androidx.compose.ui.unit.dp
import java.io.File
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config
import org.robolectric.annotation.GraphicsMode

// Renders stateless screens to PNGs for design review. CI uploads build/test-results/screens.
@RunWith(RobolectricTestRunner::class)
@GraphicsMode(GraphicsMode.Mode.NATIVE)
@Config(sdk = [35], qualifiers = "w390dp-h844dp-xxhdpi")
class ScreenshotTest {
    @get:Rule val rule = createComposeRule()

    private fun shot(name: String, dark: Boolean, content: @Composable () -> Unit) {
        capture(name, dark) {
            SoughTheme(palette("rawkode", "default", dark)) { Surface(Modifier.fillMaxSize()) { content() } }
        }
    }

    private fun capture(name: String, dark: Boolean, content: @Composable () -> Unit) {
        lateinit var host: View
        rule.mainClock.autoAdvance = false
        rule.setContent {
            host = LocalView.current
            content()
        }
        rule.mainClock.advanceTimeBy(600)
        // Robolectric has no hardware frame commit for captureToImage to await.
        // Draw the laid-out Compose host on the UI thread using native graphics.
        val image = rule.runOnIdle {
            check(host.isLaidOut)
            Bitmap.createBitmap(host.width, host.height, Bitmap.Config.ARGB_8888).also {
                host.draw(Canvas(it))
            }
        }
        val out = File("build/test-results/screens").apply { mkdirs() }
        File(out, "$name-${if (dark) "dark" else "light"}.png").outputStream().use {
            check(image.compress(Bitmap.CompressFormat.PNG, 100, it))
        }
    }

    @OptIn(ExperimentalMaterial3Api::class)
    @Composable private fun Home() = Scaffold(
        topBar = { TopAppBar({ Text("Unread") }) },
        bottomBar = {
            Column {
                MiniPlayer("Why the control plane keeps falling over", "Rawkode Live", true, true, 0.38f, {}, {})
                ShelfNavigation(Shelf.Unread, 3) {}
            }
        },
    ) { padding ->
        Column(Modifier.padding(padding).verticalScroll(rememberScrollState())) {
            Text("12 articles · 4 episodes · 2 videos", Modifier.padding(horizontal = 16.dp, vertical = 4.dp),
                style = MaterialTheme.typography.labelMedium)
            SearchField("", "Search") {}
            Strip {
                FilterChip(true, {}, { Text("Unread only") })
                AssistChip({}, { Text("Refresh") }, leadingIcon = { androidx.compose.material3.Icon(androidx.compose.material.icons.Icons.Default.Refresh, null) })
                Choice("Mark read", "Age", listOf("All", "1 day"), showValue = false) {}
            }
            ItemRow("The New Stack", "Kubernetes 1.36 finally ships in-place pod resize to everyone", "14 Dec 2026", true, note = "Worth reading", onClick = {})
            ItemRow("Rawkode Live", "Building a Cloudflare-native error collector with Besley and Figtree", "14 Dec 2026 · 12:04 in", true, onClick = {}) {
                IconButton({}) { androidx.compose.material3.Icon(PauseIcon, "Pause") }
            }
            ItemRow("Julia Evans", "How containers really work, again", "Read · 12 Dec 2026", false, faded = true, onClick = {})
            ItemRow("Changelog", "A very long episode title that needs to wrap over a couple of lines to show how rows behave", "11 Dec 2026", true, onClick = {})
        }
    }

    @Composable private fun Reader() = Column(Modifier.padding(20.dp).verticalScroll(rememberScrollState())) {
        ArticleHeader("The New Stack", "Kubernetes 1.36 finally ships in-place pod resize to everyone")
        Strip {
            Button({}, shape = MaterialTheme.shapes.small) {
                androidx.compose.material3.Icon(androidx.compose.material.icons.Icons.Default.PlayArrow, null, Modifier.size(18.dp))
                Spacer(Modifier.width(6.dp)); Text("Play")
            }
            ActionChip("Bookmark", icon = androidx.compose.material.icons.Icons.Default.FavoriteBorder) {}
            ActionChip("Read later", icon = androidx.compose.material.icons.Icons.Default.DateRange) {}
            ActionChip("Share", icon = androidx.compose.material.icons.Icons.Default.Share) {}
        }
        Spacer(Modifier.height(16.dp))
        Text(List(6) { "Pods can now change their CPU and memory without a restart, which removes one of the oldest reasons teams over-provisioned. " }.joinToString(""),
            style = MaterialTheme.typography.bodyLarge)
    }

    @OptIn(ExperimentalMaterial3Api::class)
    @Composable private fun SettingsPage(error: String? = null) = Scaffold(
        topBar = { TopAppBar({ Text("Settings") }) },
        bottomBar = { ShelfNavigation(Shelf.Settings, 3) {} },
    ) { padding ->
        Column(Modifier.padding(padding).verticalScroll(rememberScrollState()).padding(16.dp),
            verticalArrangement = Arrangement.spacedBy(8.dp)) {
            AccountCard { SignInForm(true, false, error, {}, {}) }
            SectionLabel("Preferences")
            PreferenceGroup("Catch up", "Choose where new items begin") { Text("Caught up through 12 Dec 2026") }
            PreferenceGroup("Playback", "Speed and skip intervals", startOpen = true) {
                Choice("Speed", "1.25×", listOf("1×", "1.25×")) {}
                Choice("Skip back seconds", 15, listOf(15, 30)) {}
            }
            PreferenceGroup("Appearance", "Theme and colour mode") {}
            PreferenceGroup("Audio briefings", "Voices, providers and recordings") {}
        }
    }

    @Test fun settingsLight() = shot("settings", false) { SettingsPage() }
    @Test fun settingsDark() = shot("settings", true) { SettingsPage() }
    @Test fun signInErrorLight() = shot("settings-error", false) { SettingsPage("Could not reach the sign-in service.") }
    @Test fun signInErrorDark() = shot("settings-error", true) { SettingsPage("Could not reach the sign-in service.") }

    // The previous look, kept for before/after comparison only: stock M3 theme, ListItem rows and text buttons.
    @OptIn(ExperimentalMaterial3Api::class)
    @Composable private fun Before() = Scaffold(
        topBar = { TopAppBar({ Text("Unread") }, actions = { TextButton({}) { Text("Add feed") } }) },
        bottomBar = {
            Column {
                Surface(tonalElevation = 4.dp) {
                    Row(Modifier.fillMaxWidth().padding(horizontal = 12.dp)) {
                        TextButton({}, Modifier.weight(1f)) { Text("Why the control plane keeps falling over", maxLines = 2) }
                        FilledTonalButton({}) { Text("Pause") }
                    }
                }
                NavigationBar {
                    listOf("Unread", "Episodes", "Up Next (3)", "Library", "Settings").forEachIndexed { i, l ->
                        NavigationBarItem(i == 0, {}, icon = { androidx.compose.material3.Icon(androidx.compose.material.icons.Icons.Filled.Home, null) },
                            label = { Text(l, maxLines = 1) })
                    }
                }
            }
        },
    ) { padding ->
        Column(Modifier.padding(padding)) {
            Text("12 articles · 4 episodes · 2 videos", Modifier.padding(horizontal = 16.dp))
            OutlinedTextField("", {}, Modifier.fillMaxWidth().padding(horizontal = 16.dp), singleLine = true, label = { Text("Search") })
            listOf("Kubernetes 1.36 finally ships in-place pod resize to everyone" to "The New Stack",
                "Building a Cloudflare-native error collector" to "Rawkode Live",
                "How containers really work, again" to "Julia Evans").forEach { (t, f) ->
                ListItem(overlineContent = { Text(f) }, headlineContent = { Text(t) }, supportingContent = { Text("14 Dec 2026") },
                    trailingContent = { TextButton({}) { Text("Queue") } })
                HorizontalDivider()
            }
        }
    }

    private fun legacy(dark: Boolean) = capture("before-home", dark) {
        MaterialTheme(colorScheme = palette("sough", "default", dark)) { Surface(Modifier.fillMaxSize()) { Before() } }
    }

    @Test fun beforeLight() = legacy(false)
    @Test fun beforeDark() = legacy(true)
    @Test fun homeLight() = shot("home", false) { Home() }
    @Test fun homeDark() = shot("home", true) { Home() }
    @Test fun readerLight() = shot("reader", false) { Reader() }
    @Test fun readerDark() = shot("reader", true) { Reader() }
}

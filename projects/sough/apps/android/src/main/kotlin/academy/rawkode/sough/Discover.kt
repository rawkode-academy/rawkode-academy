package academy.rawkode.sough

import academy.rawkode.sough.core.*
import android.content.Intent
import android.net.Uri
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.automirrored.filled.ArrowBack
import androidx.compose.material.icons.automirrored.filled.KeyboardArrowRight
import androidx.compose.material.icons.filled.*
import androidx.compose.material3.*
import androidx.compose.runtime.*
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.unit.dp
import androidx.compose.ui.window.Dialog
import androidx.compose.ui.window.DialogProperties
import java.net.URI
import java.text.DateFormat
import java.util.Date
import java.util.Locale

internal data class DiscoverSource(val name: String, val description: String, val url: String)

/** A starter list of RSS and Atom sources. Nothing is fetched until one is opened. */
internal val discoverCatalog: List<Pair<String, List<DiscoverSource>>> = listOf(
    "Cloud native" to listOf(
        DiscoverSource("Kubernetes Blog", "Project announcements, release features and technical write-ups.", "https://kubernetes.io/feed.xml"),
        DiscoverSource("CNCF Blog", "Announcements and engineering stories from the wider ecosystem.", "https://www.cncf.io/feed/"),
    ),
    "Linux internals" to listOf(
        DiscoverSource("LWN.net", "Kernel development and Linux systems reporting. Some stories are paywalled.", "https://lwn.net/headlines/rss"),
        DiscoverSource("Linux kernel releases", "New kernel versions direct from kernel.org.", "https://www.kernel.org/feeds/kdist.xml"),
    ),
    "Upstream releases" to listOf(
        DiscoverSource("Kubernetes releases", "Upstream release notes, including prereleases.", "https://github.com/kubernetes/kubernetes/releases.atom"),
        DiscoverSource("Cilium releases", "Networking and eBPF release notes, including prereleases.", "https://github.com/cilium/cilium/releases.atom"),
        DiscoverSource("containerd releases", "Container runtime release notes, including prereleases.", "https://github.com/containerd/containerd/releases.atom"),
        DiscoverSource("runc releases", "OCI runtime release notes, including prereleases.", "https://github.com/opencontainers/runc/releases.atom"),
    ),
)

/** Compares feed URLs the way a person would: scheme and host case, a trailing slash and a fragment do not matter. */
internal fun sameFeedUrl(a: String, b: String): Boolean = normalFeedUrl(a) == normalFeedUrl(b)

private fun normalFeedUrl(url: String): String {
    val uri = runCatching { URI(url.trim()) }.getOrNull() ?: return url.trim()
    val path = uri.rawPath.orEmpty().trimEnd('/')
    return "${uri.scheme.orEmpty().lowercase()}://${uri.host.orEmpty().lowercase()}$path?${uri.rawQuery.orEmpty()}"
}

/** Only plain http(s) links to a named host and without credentials may be opened. */
internal fun openableStoryLink(link: String?): String? {
    val uri = link?.let { runCatching { URI(it.trim()) }.getOrNull() } ?: return null
    val ok = uri.scheme?.lowercase() in listOf("https", "http") && !uri.host.isNullOrEmpty() && uri.userInfo.isNullOrEmpty()
    return if (ok) uri.toString() else null
}

@OptIn(ExperimentalMaterial3Api::class)
@Composable
internal fun DiscoverFeeds(w: WorkspaceModel, addByUrl: () -> Unit, close: () -> Unit) {
    var source by remember { mutableStateOf<DiscoverSource?>(null) }
    Dialog(close, DialogProperties(usePlatformDefaultWidth = false)) {
        Surface(Modifier.fillMaxSize()) {
            Scaffold(topBar = {
                TopAppBar(
                    title = { Text(source?.name ?: "Discover feeds") },
                    navigationIcon = {
                        IconButton({ if (source != null) source = null else close() }) {
                            Icon(Icons.AutoMirrored.Filled.ArrowBack, "Back")
                        }
                    },
                )
            }) { padding ->
                Box(Modifier.padding(padding)) {
                    val open = source
                    if (open == null) DiscoverList(w, addByUrl) { source = it }
                    else SourcePreview(w, open)
                }
            }
        }
    }
}

@Composable
private fun DiscoverList(w: WorkspaceModel, addByUrl: () -> Unit, open: (DiscoverSource) -> Unit) {
    LazyColumn(contentPadding = PaddingValues(16.dp)) {
        item {
            Text("Browse a starter list of cloud-native and Linux sources.")
            TextButton(addByUrl) { Text("Add a feed by URL") }
        }
        discoverCatalog.forEach { (category, sources) ->
            item(category) { Text(category, style = MaterialTheme.typography.titleLarge, modifier = Modifier.padding(top = 16.dp)) }
            items(sources, key = { it.url }) { item ->
                val subscribed = w.subscriptions.any { sameFeedUrl(it.feedUrl, item.url) }
                ListItem(
                    headlineContent = { Text(item.name) },
                    supportingContent = { Text(item.description) },
                    trailingContent = {
                        if (subscribed) Icon(Icons.Default.Check, "Subscribed") else Icon(Icons.AutoMirrored.Filled.KeyboardArrowRight, null)
                    },
                    modifier = Modifier.clickable { open(item) },
                )
            }
        }
    }
}

@Composable
private fun SourcePreview(w: WorkspaceModel, source: DiscoverSource) {
    var attempt by remember { mutableIntStateOf(0) }
    var stories by remember { mutableStateOf<List<FeedPreviewStoryInfo>?>(null) }
    var failed by remember { mutableStateOf(false) }
    LaunchedEffect(source.url, attempt) {
        stories = null
        failed = false
        w.previewFeed(source.url).onSuccess { stories = it }.onFailure { failed = true }
    }
    val context = LocalContext.current
    val subscribed = w.subscriptions.any { sameFeedUrl(it.feedUrl, source.url) }
    LazyColumn(contentPadding = PaddingValues(16.dp)) {
        item {
            Text(source.description)
            Spacer(Modifier.height(12.dp))
            if (subscribed) Text("Subscribed")
            else Button({ w.subscribe(source.url, emptyList(), null) }, enabled = stories != null && !w.busy) {
                Text(if (w.busy) "Subscribing…" else "Subscribe")
            }
            Spacer(Modifier.height(16.dp))
            Text("Recent stories", style = MaterialTheme.typography.titleLarge)
        }
        val list = stories
        when {
            failed -> item {
                Text("Couldn’t load this feed. Check your connection and try again.")
                TextButton({ attempt++ }) { Text("Retry preview") }
            }
            list == null -> item { CircularProgressIndicator(Modifier.padding(16.dp)) }
            list.isEmpty() -> item { Text("No recent stories were returned.") }
            else -> items(list, key = { it.link ?: it.title }) { story ->
                val link = openableStoryLink(story.link)
                ListItem(
                    headlineContent = { Text(story.title) },
                    supportingContent = storyDate(story.publishedAt)?.let { { Text(it) } },
                    trailingContent = link?.let { { Icon(Icons.Default.Share, "Open story") } },
                    modifier = if (link == null) Modifier else Modifier.clickable {
                        runCatching { context.startActivity(Intent(Intent.ACTION_VIEW, Uri.parse(link)).addCategory(Intent.CATEGORY_BROWSABLE)) }
                            .onFailure { w.message = "No app could open the link." }
                    },
                )
            }
        }
    }
}

private fun storyDate(seconds: Long): String? =
    if (seconds in 1..8_640_000_000_000L) DateFormat.getDateInstance(DateFormat.MEDIUM, Locale.getDefault()).format(Date(seconds * 1000)) else null

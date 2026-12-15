package academy.rawkode.sough

import academy.rawkode.sough.core.*
import android.net.Uri
import org.json.JSONArray
import org.json.JSONObject
import java.io.ByteArrayOutputStream
import java.io.InputStream
import java.net.URL
import javax.net.ssl.HttpsURLConnection

internal fun InputStream.bounded(max: Int): ByteArray {
    val output = ByteArrayOutputStream()
    val buffer = ByteArray(8192)
    while (true) {
        val count = read(buffer)
        if (count < 0) return output.toByteArray()
        require(output.size() + count <= max)
        output.write(buffer, 0, count)
    }
}

internal fun <T> request(
    url: String,
    headers: Map<String, String>,
    data: JSONObject?,
    read: (HttpsURLConnection, InputStream) -> T,
): T {
    val connection = URL(url).openConnection() as HttpsURLConnection
    try {
        connection.instanceFollowRedirects = false
        connection.connectTimeout = 20_000
        connection.readTimeout = 90_000
        headers.forEach { (key, value) -> connection.setRequestProperty(key, value) }
        if (data != null) {
            val bytes = data.toString().toByteArray()
            connection.requestMethod = "POST"
            connection.doOutput = true
            connection.setFixedLengthStreamingMode(bytes.size)
            connection.setRequestProperty("Content-Type", "application/json")
            connection.outputStream.use { it.write(bytes) }
        }
        check(connection.responseCode in 200..299)
        return connection.inputStream.use { read(connection, it) }
    } finally {
        connection.disconnect()
    }
}

internal fun jsonRequest(
    url: String,
    headers: Map<String, String>,
    data: JSONObject? = null,
    limit: Int = 1024 * 1024,
) = request(url, headers, data) { _, input -> JSONObject(input.bounded(limit).decodeToString()) }

internal suspend fun resolveFeed(input: String): String {
    val url = Uri.parse(input)
    val host = url.host ?: return input
    if (host != "youtube.com" && !host.endsWith(".youtube.com")) return input
    if (url.path == "/feeds/videos.xml") return input
    val feed = "https://www.youtube.com/feeds/videos.xml"
    url.getQueryParameter("list")?.takeIf { it.isNotBlank() }?.let {
        return "$feed?playlist_id=${Uri.encode(it)}"
    }
    val direct = Regex("^/channel/(UC[\\w-]{20,})").find(url.path.orEmpty())
    val id = direct?.groupValues?.get(1) ?: runCatching {
        // Resolve handles only on a fixed host. Never forward a user-supplied authority.
        request("https://www.youtube.com${url.encodedPath}", emptyMap(), null) { _, stream ->
            val html = stream.bounded(4_194_304).decodeToString()
            Regex(""""(?:externalId|channelId)":"(UC[\w-]{20,})"""").find(html)?.groupValues?.get(1)
        }
    }.getOrNull()
    return if (id == null) input else "$feed?channel_id=$id"
}

internal suspend fun SoughClientInterface.unreadText(folder: String?, notebook: Boolean): List<String> {
    val ids = linkedSetOf<String>()
    var offset = 0u
    val size = if (notebook) 50u else 200u
    do {
        val page = listItems(ItemQueryFilter(ItemScopeDto.ARTICLES, null, folder, null, true, size, offset))
        for (item in page) if (!item.isRead && (!notebook || item.audioUrl == null)) ids.add(item.id)
        offset += size
        require(ids.size <= 100000 / 128)
    } while (!notebook && page.size == size.toInt())
    val articles = mutableListOf<String>()
    var remaining = 900000
    for (id in ids) {
        val detail = getItemDetail(id)
        if (detail.summary.isRead && notebook) continue
        check(!detail.summary.isRead)
        val body = detail.contentText.trim().ifEmpty { detail.summary.summary }
        val title = detail.summary.title
        if (notebook) {
            val article = "$title\n\n$body".replace(Regex("""(?i)\b[a-z][a-z0-9+.-]*://\S+"""), "[link omitted]").trim()
            val bytes = article.toByteArray().size + if (articles.isEmpty()) 0 else 9
            if (article.isNotEmpty() && bytes <= remaining) {
                remaining -= bytes
                articles.add(article)
            }
        } else {
            val text = "$title\n$body".replace(Regex("""(?i)https?://\S+"""), "[link]").trim()
            require(text.isNotEmpty())
            val limit = 100000 / ids.size - 3
            articles.add(if (text.length <= limit) text else
                text.take(limit - 1).dropLastWhile { it.isHighSurrogate() } + "…")
        }
    }
    return articles
}

internal fun uploadNotebook(text: String, token: String, created: (String) -> Unit) {
    val project = BuildConfig.NOTEBOOK_PROJECT
    require(project.isNotBlank() && text.isNotBlank() && token.isNotBlank())
    val headers = mapOf("Authorization" to "Bearer $token", "x-goog-user-project" to project)
    fun post(path: String, fields: JSONObject): String {
        val result = jsonRequest("https://notebook.googleapis.com/v1/$path", headers,
            fields.put("displayName", "Sough unread articles"))
        check(result.optString("state") != "FAILED")
        return result.getString("name")
    }
    val name = post("notebooks", JSONObject())
    require(name.matches(Regex("notebooks/[a-zA-Z0-9_-]+")))
    created("https://notebooklm.google.com/notebook/${name.substringAfter('/')}")
    val source = post("$name/sources", JSONObject().put("mimeType", "text/plain")
        .put("textContent", JSONObject().put("content", text)))
    check(source.startsWith("$name/sources/"))
}

internal fun JSONArray.objects() = (0 until length()).map(::getJSONObject)

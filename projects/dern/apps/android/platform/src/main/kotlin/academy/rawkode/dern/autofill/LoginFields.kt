package academy.rawkode.dern.autofill

// Browser titles are untrusted suggestions. Never use them for origin matching.
private val address = Regex("""(?i)^(?:[a-z][a-z0-9+.-]*://|www\.|\S+\.\S+$|\S+/\S+$)""")

internal fun cleanPageTitle(raw: String?): String? {
    val title = raw?.trim()?.takeIf { it.length in 1..128 } ?: return null
    if (title.any { it.isISOControl() || it in '\u202a'..'\u202e' || it in '\u2066'..'\u2069' }) return null
    if (address.containsMatchIn(title) || title.lowercase() in setOf(
            "chrome", "google chrome", "firefox", "brave", "webview", "about:blank", "new tab",
        )
    ) return null
    return title
}

internal fun suggestedLoginName(domain: String?, title: String?, appName: String): String =
    if (domain.isNullOrBlank()) appName else cleanPageTitle(title).orEmpty()

internal fun loginUsername(fields: Map<String, String>): String? =
    listOf("username", "email", "user").firstNotNullOfOrNull { key ->
        fields[key]?.takeIf { it.isNotBlank() }
    }

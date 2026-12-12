package academy.rawkode.dern.autofill

import java.util.regex.Pattern

private const val MAX_FILTER_CANDIDATES = 4
private const val MAX_FILTER_CODE_POINTS = 64

private val SECRET_FIELD_KEYS = setOf(
    "password",
    "passphrase",
    "secret",
    "token",
    "apikey",
    "api_key",
    "privatekey",
    "private_key",
    "key",
    "cvc",
    "cvv",
    "pin",
    "number",
    "recoverykey",
    "recovery_key",
    "seed",
    "mnemonic",
    "totp",
)

/**
 * Builds a ReDoS-free prefix-matching regex [Pattern] from non-secret
 * candidates (for example `username` and item `name`). Android matches inline
 * and dropdown filters with full-string `Matcher.matches()` on whatever text
 * the user has typed so far, so this matches `""` and any case-insensitive
 * non-empty prefix of any candidate.
 */
fun prefixFilterPattern(vararg candidates: String?): Pattern? {
    val normalized = candidates.asSequence()
        .mapNotNull { it?.trim()?.takeIf(String::isNotEmpty) }
        .distinctBy { it.lowercase() }
        .take(MAX_FILTER_CANDIDATES)
        .map { buildPrefixAlternative(it) }
        .filter { it.isNotEmpty() }
        .toList()
    if (normalized.isEmpty()) return null
    val joined = normalized.joinToString("|")
    return Pattern.compile("^(?:|$joined)$", Pattern.CASE_INSENSITIVE or Pattern.UNICODE_CASE)
}

private fun buildPrefixAlternative(candidate: String): String {
    val cps = takeCodePoints(candidate, MAX_FILTER_CODE_POINTS)
    if (cps.isEmpty()) return ""
    var nested = ""
    for (i in cps.lastIndex downTo 0) {
        val escaped = escapeCodePoint(cps[i])
        nested = if (nested.isEmpty()) escaped else "$escaped(?:$nested)?"
    }
    return nested
}

private fun takeCodePoints(input: String, maxCodePoints: Int): IntArray {
    val out = ArrayList<Int>(minOf(input.length, maxCodePoints))
    var i = 0
    while (i < input.length && out.size < maxCodePoints) {
        val cp = input.codePointAt(i)
        out.add(cp)
        i += Character.charCount(cp)
    }
    return out.toIntArray()
}

private fun escapeCodePoint(cp: Int): String {
    if (cp < 128) {
        return when (val ch = cp.toChar()) {
            '\\', '.', '^', '$', '|', '?', '*', '+', '(', ')', '[', ']', '{', '}' -> "\\$ch"
            else -> ch.toString()
        }
    }
    return String(Character.toChars(cp))
}

/**
 * Origin-checked context extracted from a `FillContext` during `onSaveRequest`
 * to carry usernames across split username → password sign-in screens without
 * cross-origin or cross-app leakage.
 */
data class DelayedSaveContext(
    val packageName: String?,
    val webDomain: String?,
    val webScheme: String?,
    val conflictingWebDomain: Boolean,
    val username: String?,
)

/**
 * Returns the username to save: directly from [latest] when present, or from
 * the newest entry in [previousNewestFirst] whose verified package name,
 * `webDomain`, and `webScheme` match [latest] without conflicting domains.
 */
fun resolveDelayedUsername(
    latest: DelayedSaveContext,
    previousNewestFirst: List<DelayedSaveContext>,
): String? {
    if (latest.conflictingWebDomain) return null
    latest.username?.takeIf { it.isNotBlank() }?.let { return it }
    for (prev in previousNewestFirst) {
        if (prev.conflictingWebDomain) continue
        if (prev.packageName != latest.packageName) continue
        if (prev.webDomain != latest.webDomain) continue
        if (prev.webScheme != latest.webScheme) continue
        prev.username?.takeIf { it.isNotBlank() }?.let { return it }
    }
    return null
}

/** Whether [key] holds sensitive secret material that should stay masked in pickers. */
fun isSecretFieldKey(key: String): Boolean =
    key.trim().lowercase() in SECRET_FIELD_KEYS

/**
 * Returns `true` when [appUrl] should be appended to an item's `urls` bindings
 * because neither the item's primary `url` field nor any existing URL binding
 * already carries it.
 */
fun mergeAppUrlBinding(
    existingPrimaryUrl: String?,
    existingUrls: List<Pair<String, String>>,
    appUrl: String,
): Boolean {
    val target = appUrl.trim()
    if (target.isEmpty()) return false
    if (existingPrimaryUrl?.trim() == target) return false
    return existingUrls.none { (url, _) -> url.trim() == target }
}

private const val MAX_PROCESS_TEXT_QUERY_CHARS = 64
private val WHITESPACE_RUN = Regex("\\s+")

/**
 * Normalises text passed via `Intent.EXTRA_PROCESS_TEXT` into a safe
 * single-line initial search query for the item chooser.
 */
fun sanitizeProcessTextQuery(raw: CharSequence?): String {
    if (raw.isNullOrBlank()) return ""
    return raw.toString()
        .trim()
        .replace(WHITESPACE_RUN, " ")
        .take(MAX_PROCESS_TEXT_QUERY_CHARS)
        .trim()
}

/**
 * Matches a multi-word [query] against any number of nullable text fields
 * by requiring every whitespace-separated term to appear case-insensitively
 * in at least one haystack.
 */
fun matchesSearchQuery(query: String, vararg haystacks: String?): Boolean {
    val normalized = query.trim().lowercase()
    if (normalized.isEmpty()) return true
    val terms = normalized.split(WHITESPACE_RUN).filter { it.isNotEmpty() }
    if (terms.isEmpty()) return true
    val lowerHaystacks = haystacks.mapNotNull { it?.takeIf(String::isNotBlank)?.lowercase() }
    if (lowerHaystacks.isEmpty()) return false
    return terms.all { term -> lowerHaystacks.any { it.contains(term) } }
}

/** Android shows only the datasets for the focused field. Reserve a chooser
 * slot and start at the first presentation spec for each group of fields. */
internal class InlineSlots(maxSuggestions: Int) {
    private val room = (maxSuggestions - 1).coerceAtLeast(0)
    var index = 0
        private set
    var pinChooser = room == 0
        private set
    val full get() = index >= room

    fun recordSuggestion() {
        index++
        pinChooser = true
    }

    fun startGroup() {
        index = 0
    }
}

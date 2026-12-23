package academy.rawkode.dern.feature.vaults

import academy.rawkode.dern.core.SearchItemSummary
import java.util.Locale

/**
 * The quick search, in memory: an item matches when every word of the
 * query appears, ignoring case, in its name, its type, a tag, a URL or its
 * user name, or is the end of its card number. The index is read from Rust once (`searchItems("")`) and after
 * each change, so typing never calls Rust. Items in Trash are never hits;
 * archived ones are.
 * A name that starts with what was typed comes before one that only holds
 * it, and both before an item that matches some other way.
 */
object ItemSearch {
    /** The hits for [query] in [index], best first; an empty list for a blank query. */
    fun filter(index: List<SearchItemSummary>, query: String): List<SearchItemSummary> {
        val words = words(query)
        if (words.isEmpty()) return emptyList()
        return index.filter { item -> !item.trashed && words.all { word -> item.matches(word) } }
            .sortedBy { it.rank(words.first()) }
    }

    /** Where the first word of [query] is in [name], or `null`: what a hit highlights. */
    fun match(name: String, query: String): IntRange? {
        val word = words(query).firstOrNull() ?: return null
        val start = name.indexOf(word, ignoreCase = true)
        return if (start < 0) null else start until start + word.length
    }

    private fun words(query: String): List<String> =
        query.lowercase(Locale.ROOT).split(Regex("\\s+")).filter { it.isNotEmpty() }

    private fun SearchItemSummary.rank(word: String): Int = when {
        name.startsWith(word, ignoreCase = true) -> 0
        name.contains(" $word", ignoreCase = true) -> 1
        name.contains(word, ignoreCase = true) -> 2
        else -> 3
    }

    private fun SearchItemSummary.matches(word: String): Boolean =
        name.lowercase(Locale.ROOT).contains(word) ||
            kind.lowercase(Locale.ROOT).contains(word) ||
            tags.any { it.lowercase(Locale.ROOT).contains(word) } ||
            urls.any { it.lowercase(Locale.ROOT).contains(word) } ||
            username?.lowercase(Locale.ROOT)?.contains(word) == true ||
            cardEnding == word
}

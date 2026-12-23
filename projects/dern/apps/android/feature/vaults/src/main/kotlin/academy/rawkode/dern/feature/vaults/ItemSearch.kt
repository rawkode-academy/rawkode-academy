package academy.rawkode.dern.feature.vaults

import academy.rawkode.dern.core.SearchItemSummary
import java.util.Locale

/**
 * The quick search, in memory: an item matches when every word of the
 * query appears, ignoring case, in its name, its type, a tag, a URL or its
 * user name. The index is read from Rust once (`searchItems("")`) and after
 * each change, so typing never calls Rust. Items in Trash are never hits;
 * archived ones are.
 */
object ItemSearch {
    /** The hits for [query] in [index]; an empty list for a blank query. */
    fun filter(index: List<SearchItemSummary>, query: String): List<SearchItemSummary> {
        val words = words(query)
        if (words.isEmpty()) return emptyList()
        return index.filter { item -> !item.trashed && words.all { word -> item.matches(word) } }
    }

    private fun words(query: String): List<String> =
        query.lowercase(Locale.ROOT).split(Regex("\\s+")).filter { it.isNotEmpty() }

    private fun SearchItemSummary.matches(word: String): Boolean =
        name.lowercase(Locale.ROOT).contains(word) ||
            kind.lowercase(Locale.ROOT).contains(word) ||
            tags.any { it.lowercase(Locale.ROOT).contains(word) } ||
            urls.any { it.lowercase(Locale.ROOT).contains(word) } ||
            username?.lowercase(Locale.ROOT)?.contains(word) == true
}

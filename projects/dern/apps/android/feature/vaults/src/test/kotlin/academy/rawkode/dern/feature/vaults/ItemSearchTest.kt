package academy.rawkode.dern.feature.vaults

import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

/** The in-memory quick search over names, types, tags, URLs and user names. */
class ItemSearchTest {
    private val index = listOf(
        searchItem("GitHub", urls = listOf("https://github.com/login"), username = "Sam@example.com"),
        searchItem("Bank of Example", kind = "#CreditCard", tags = listOf("finance"), cardEnding = "4417"),
        searchItem("Archived bank", tags = listOf("finance"), archived = true),
        searchItem("Trashed bank", tags = listOf("finance"), trashed = true),
        searchItem("Home Wi-Fi", kind = "#WiFi"),
    )

    private fun names(query: String) = ItemSearch.filter(index, query).map { it.name }

    @Test
    fun aBlankQueryHasNoHits() {
        assertTrue(names("").isEmpty())
        assertTrue(names("   ").isEmpty())
    }

    @Test
    fun matchesNamesTypesTagsAndUrlsIgnoringCase() {
        assertEquals(listOf("GitHub"), names("GITHUB"))
        assertEquals(listOf("GitHub"), names("github.com/log"))
        assertEquals(listOf("Bank of Example"), names("creditcard"))
        assertEquals(listOf("Home Wi-Fi"), names("wifi"))
        assertEquals(listOf("Bank of Example", "Archived bank"), names("finance"))
    }

    @Test
    fun aUserNameIsAHit() {
        assertEquals(listOf("GitHub"), names("sam@"))
    }

    @Test
    fun theEndOfACardNumberIsAHit() {
        assertEquals(listOf("Bank of Example"), names("4417"))
        assertTrue("part of it says nothing", names("44").isEmpty())
    }

    @Test
    fun aNameThatStartsWithTheQueryComesFirst() {
        assertEquals(listOf("Bank of Example", "Archived bank"), names("bank"))
    }

    @Test
    fun aHitShowsWhereItsNameMatched() {
        assertEquals(3..5, ItemSearch.match("GitHub", "HUB"))
        assertNull("it matched elsewhere", ItemSearch.match("GitHub", "sam@"))
        assertNull(ItemSearch.match("GitHub", " "))
    }

    @Test
    fun everyWordMustMatch() {
        assertEquals(listOf("Bank of Example"), names("bank example"))
        assertTrue(names("bank github").isEmpty())
    }

    @Test
    fun trashIsNeverAHit() {
        assertTrue(names("trashed").isEmpty())
    }
}

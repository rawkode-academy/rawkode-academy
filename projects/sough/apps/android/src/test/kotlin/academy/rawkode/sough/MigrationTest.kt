package academy.rawkode.sough

import academy.rawkode.sough.core.ItemScopeDto
import org.junit.Assert.*
import org.junit.Test

class MigrationTest {
    @Test fun bulkFiltersPreserveScopeAndOffset() {
        val filter = Filter(Shelf.Articles, Source("folder", "News", true), query = "  rust ", bookmarks = true)
        val page = filter.items(200u, 400u)
        assertEquals(ItemScopeDto.BOOKMARKS, page.scope)
        assertEquals("folder", page.folderId)
        assertNull(page.feedId)
        assertEquals("rust", page.query)
        assertEquals(400u, page.offset)
        assertTrue(page.unreadOnly)
        assertFalse(Filter(Shelf.Episodes).items(50u).unreadOnly)
    }

    @Test fun rejectUngroundedOrUnsafeSpeechBeforeSendingToProvider() {
        val sources = listOf("Example news item.")
        val line = Turn("A", "Hello", 1, "Example")
        validateScript(listOf(line), sources, 1)
        validateScript(listOf(line, line.copy(speaker = "B")), sources, 2)
        listOf(line.copy(evidence = "Invented"), line.copy(source = 0), line.copy(text = "https://example.test"),
            line.copy(text = "[music]"), line.copy(text = "a".repeat(2001)), line.copy(speaker = "B")).forEach {
            assertThrows(IllegalArgumentException::class.java) { validateScript(listOf(it), sources, 1) }
        }
        assertThrows(IllegalArgumentException::class.java) { validateScript(listOf(line, line), sources, 2) }
        assertThrows(IllegalArgumentException::class.java) { validateScript(List(17) { line }, sources, 1) }
    }
}

package academy.rawkode.sough

import org.junit.Assert.*
import org.junit.Test

class DiscoverTest {
    @Test fun catalogHasEightUniqueHttpsSources() {
        val urls = discoverCatalog.flatMap { it.second }.map { it.url }
        assertEquals(8, urls.size)
        assertEquals(urls.size, urls.toSet().size)
        assertTrue(urls.all { it.startsWith("https://") })
    }

    @Test fun subscribedFeedsMatchDespiteCaseSlashAndFragment() {
        assertTrue(sameFeedUrl("HTTPS://Kubernetes.IO/feed.xml#top", "https://kubernetes.io/feed.xml"))
        assertTrue(sameFeedUrl(" https://www.cncf.io/feed ", "https://www.cncf.io/feed/"))
        assertFalse(sameFeedUrl("https://kubernetes.io/feed.xml", "https://kubernetes.io/other.xml"))
        assertFalse(sameFeedUrl("https://a.example/feed?x=1", "https://a.example/feed?x=2"))
    }

    @Test fun onlyPlainWebLinksOpen() {
        assertEquals("https://example.org/post", openableStoryLink("https://example.org/post"))
        assertEquals("http://example.org/post", openableStoryLink("http://example.org/post"))
        listOf(null, "", "mailto:a@example.org", "javascript:alert(1)", "file:///etc/passwd",
            "https://user:pass@example.org/", "https:///nohost", "not a url").forEach {
            assertNull(it, openableStoryLink(it))
        }
    }
}

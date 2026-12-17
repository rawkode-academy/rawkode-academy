package academy.rawkode.dern.data

import academy.rawkode.dern.core.LockReason
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.runBlocking
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Assert.fail
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config

/** [WebsiteIcons]: Rust's opt-in decides, nothing is asked while off, and the cache never outlives a lock. */
@RunWith(RobolectricTestRunner::class)
@Config(sdk = [35], manifest = Config.NONE)
class WebsiteIconsTest {
    /** Decodes the fake icon bytes into a label, as ImageDecoder would into a bitmap. */
    private val decoder = IconDecoder { bytes -> "icon:${bytes.size}" }

    private fun icons(fakes: Fakes, capacity: Int = WebsiteIcons.DEFAULT_CAPACITY) = WebsiteIcons(
        repository = fakes.repository(Dispatchers.Unconfined),
        lock = fakes.lock,
        decoder = decoder,
        capacity = capacity,
    )

    private fun fakes(enabled: Boolean, extra: Map<String, (Array<out Any?>) -> Any?> = emptyMap()) = Fakes(
        clientBehaviour = mapOf<String, (Array<out Any?>) -> Any?>(
            "websiteIconsEnabled" to { _ -> enabled },
            "websiteIcon" to { _ -> ByteArray(3) { 1 } },
        ) + extra,
    )

    @Test
    fun withIconsOffNoIconIsAskedFor() {
        val fakes = fakes(enabled = false)
        val icons = icons(fakes)

        assertNull(runBlocking { icons.icon("vault", "item") })
        assertNull(runBlocking { icons.icon("vault", "other") })

        assertEquals(listOf("websiteIconsEnabled"), fakes.recorder.clientNames())
        assertEquals(0, icons.cachedCount)
    }

    @Test
    fun withIconsOnEachItemIsAskedForOnceAndDecoded() {
        val fakes = fakes(enabled = true)
        val icons = icons(fakes)

        assertEquals("icon:3", runBlocking { icons.icon("vault", "item") })
        assertEquals("icon:3", runBlocking { icons.icon("vault", "item") })

        assertEquals(listOf("websiteIconsEnabled", "websiteIcon"), fakes.recorder.clientNames())
    }

    @Test
    fun anItemWithoutAnIconIsRememberedAsAMonogram() {
        val fakes = fakes(enabled = true, extra = mapOf("websiteIcon" to { _ -> null }))
        val icons = icons(fakes)

        assertNull(runBlocking { icons.icon("vault", "item") })
        assertNull(runBlocking { icons.icon("vault", "item") })

        assertEquals(1, fakes.recorder.clientNames().count { it == "websiteIcon" })
    }

    @Test
    fun undecodableBytesShowAMonogram() {
        val fakes = fakes(enabled = true)
        val icons = WebsiteIcons(fakes.repository(Dispatchers.Unconfined), fakes.lock, IconDecoder<String> {
            throw IllegalArgumentException("not an image")
        })

        assertNull(runBlocking { icons.icon("vault", "item") })
    }

    @Test
    fun theCacheIsEmptyAfterALockAndTheOptInIsReadAgain() {
        val fakes = fakes(enabled = true)
        val icons = icons(fakes)
        runBlocking { icons.icon("vault", "item") }
        assertEquals(1, icons.cachedCount)

        fakes.lock.lockNow(LockReason.EXPLICIT)

        assertEquals(0, icons.cachedCount)
        assertNull(icons.enabled.value)
    }

    @Test
    fun anIconThatArrivesAfterALockIsNotKept() {
        lateinit var fakes: Fakes
        fakes = fakes(
            enabled = true,
            extra = mapOf(
                "websiteIcon" to { _ ->
                    fakes.lock.lockNow(LockReason.EXPLICIT)
                    ByteArray(3)
                },
            ),
        )
        val icons = icons(fakes)

        try {
            runBlocking { icons.icon("vault", "item") }
            fail("an icon across a lock must be dropped")
        } catch (_: DernFailure.Locked) {
            // Expected: the repository's epoch guard drops it.
        }
        assertEquals(0, icons.cachedCount)
    }

    @Test
    fun turningIconsOffDropsTheCacheAndStopsAsking() {
        val fakes = fakes(enabled = true)
        val icons = icons(fakes)
        runBlocking { icons.icon("vault", "item") }

        runBlocking { icons.setEnabled(false) }

        assertEquals(0, icons.cachedCount)
        assertNull(runBlocking { icons.icon("vault", "second") })
        assertEquals(1, fakes.recorder.clientNames().count { it == "websiteIcon" })
        assertTrue("setWebsiteIconsEnabled" in fakes.recorder.clientNames())
    }

    @Test
    fun theCacheKeepsOnlyTheMostRecentlyUsedIcons() {
        val fakes = fakes(enabled = true)
        val icons = icons(fakes, capacity = 2)

        runBlocking {
            icons.icon("vault", "first")
            icons.icon("vault", "second")
            icons.icon("vault", "first")
            icons.icon("vault", "third")
            // "second" was the least recently used: asked for again.
            icons.icon("vault", "second")
            icons.icon("vault", "third")
        }

        assertEquals(2, icons.cachedCount)
        assertEquals(4, fakes.recorder.clientNames().count { it == "websiteIcon" })
    }

    @Test
    fun turningIconsOffMidFetchDoesNotCacheTheIcon() {
        lateinit var icons: WebsiteIcons<String>
        val fakes = fakes(
            enabled = true,
            extra = mapOf(
                "websiteIcon" to { _ ->
                    runBlocking { icons.setEnabled(false) }
                    ByteArray(3) { 2 }
                },
            ),
        )
        icons = icons(fakes)

        assertNull(runBlocking { icons.icon("vault", "item") })
        assertEquals(0, icons.cachedCount)
    }
}

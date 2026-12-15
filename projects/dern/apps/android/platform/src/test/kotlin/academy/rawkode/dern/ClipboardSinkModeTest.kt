package academy.rawkode.dern

import android.app.AlarmManager
import android.app.Application
import android.content.ClipData
import android.content.ClipDescription
import android.content.ClipboardManager
import android.os.Looper
import org.junit.After
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.RuntimeEnvironment
import org.robolectric.Shadows.shadowOf
import org.robolectric.annotation.Config
import java.time.Duration

/**
 * [DernClipboard] as the platform half of Rust's clipboard sink: the
 * sensitive flag, the ownership answer Rust's wipe relies on, the clear,
 * and the timer that asks Rust to expire the clip.
 */
@RunWith(RobolectricTestRunner::class)
@Config(application = Application::class, sdk = [35])
class ClipboardSinkModeTest {
    private val app: Application
        get() = RuntimeEnvironment.getApplication()

    private val clipboard: ClipboardManager
        get() = app.getSystemService(ClipboardManager::class.java)

    private var dueCalls = 0

    @After
    fun forget() {
        runCatching { DernClipboard.clearForSink(app) }
    }

    private fun write(value: String, sensitive: Boolean = true, expiresInMs: Long? = 30_000L): String? =
        DernClipboard.writeForSink(app, value, sensitive, expiresInMs) { dueCalls += 1 }

    @Test
    fun aSensitiveWriteIsMarkedSensitive() {
        val token = write("hunter2")

        val clip = clipboard.primaryClip!!
        assertEquals("hunter2", clip.getItemAt(0).text.toString())
        assertTrue(clip.description.extras!!.getBoolean(ClipDescription.EXTRA_IS_SENSITIVE))
        assertNotNull(token)
    }

    @Test
    fun aPublicWriteIsNotMarkedAndKeepsNoRecord() {
        val token = write("https://example.com", sensitive = false, expiresInMs = null)

        val extras = clipboard.primaryClip!!.description.extras
        assertFalse(extras?.getBoolean(ClipDescription.EXTRA_IS_SENSITIVE) ?: false)
        assertNull(token)
        assertNull(shadowOf(app.getSystemService(AlarmManager::class.java)).peekNextScheduledAlarm())
    }

    @Test
    fun theClipItWroteIsOwned() {
        val token = write("hunter2")

        assertEquals(ClipOwnership.Owned, DernClipboard.ownership(app, token))
    }

    @Test
    fun aClipTheUserReplacedIsNotOwned() {
        val token = write("hunter2")
        clipboard.setPrimaryClip(ClipData.newPlainText("note", "the user's own text"))

        assertEquals(ClipOwnership.NotOwned, DernClipboard.ownership(app, token))
    }

    @Test
    fun withoutATokenOwnershipIsUnknownSoRustClears() {
        write("hunter2")

        assertEquals(ClipOwnership.Unknown, DernClipboard.ownership(app, null))
    }

    @Test
    fun clearEmptiesTheClipboardAndForgetsTheClip() {
        val token = write("hunter2")

        DernClipboard.clearForSink(app)

        assertFalse(clipboard.hasPrimaryClip())
        assertFalse(DernClipboard.sinkClipDue())
        assertNull(shadowOf(app.getSystemService(AlarmManager::class.java)).peekNextScheduledAlarm())
        // A later clip with an old token is not taken for Dern's.
        shadowOf(Looper.getMainLooper()).idleFor(Duration.ofSeconds(2))
        clipboard.setPrimaryClip(ClipData.newPlainText("note", "later"))
        assertTrue(DernClipboard.ownership(app, token) != ClipOwnership.Owned)
    }

    @Test
    fun theTimerAsksRustToExpireTheClipAtItsTtlAndArmsTheAlarm() {
        write("hunter2", expiresInMs = 30_000L)
        assertNotNull(shadowOf(app.getSystemService(AlarmManager::class.java)).peekNextScheduledAlarm())

        shadowOf(Looper.getMainLooper()).idleFor(Duration.ofSeconds(29))
        assertEquals(0, dueCalls)
        shadowOf(Looper.getMainLooper()).idleFor(Duration.ofSeconds(2))

        assertEquals(1, dueCalls)
        // The timer only asks Rust: the clip stays until Rust clears it.
        assertEquals("hunter2", clipboard.primaryClip!!.getItemAt(0).text.toString())
    }

    @Test
    fun anOverdueSinkClipAsksRustRatherThanClearingItself() {
        write("hunter2", expiresInMs = 30_000L)
        shadowOf(Looper.getMainLooper()).idleFor(Duration.ofSeconds(31))
        dueCalls = 0

        assertTrue(DernClipboard.sinkClipDue())
        DernClipboard.clearIfExpired(app)

        assertEquals(1, dueCalls)
        assertEquals("hunter2", clipboard.primaryClip!!.getItemAt(0).text.toString())
    }

    @Test
    fun theLockHookStillClearsAClipRustCouldNotClear() {
        write("hunter2")

        // Defence in depth: the runtime's lock hook clears Dern's own clip.
        DernClipboard.clearIfSensitive(app)

        assertFalse(clipboard.hasPrimaryClip())
    }

    @Test
    fun theLockHookKeepsAClipTheUserReplaced() {
        write("hunter2")
        clipboard.setPrimaryClip(ClipData.newPlainText("note", "the user's own text"))

        DernClipboard.clearIfSensitive(app)

        assertEquals("the user's own text", clipboard.primaryClip!!.getItemAt(0).text.toString())
    }
}

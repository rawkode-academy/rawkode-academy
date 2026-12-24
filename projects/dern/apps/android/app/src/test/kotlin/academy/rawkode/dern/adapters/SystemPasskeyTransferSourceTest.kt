package academy.rawkode.dern.adapters

import academy.rawkode.dern.data.DernFailure
import academy.rawkode.dern.root.RecordingForeignActivities
import android.app.Activity
import android.app.Application
import androidx.credentials.providerevents.exception.ImportCredentialsCancellationException
import androidx.credentials.providerevents.exception.ImportCredentialsNoExportOptionException
import androidx.fragment.app.FragmentActivity
import androidx.test.core.app.ApplicationProvider
import androidx.test.ext.junit.runners.AndroidJUnit4
import java.io.File
import kotlinx.coroutines.runBlocking
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertThrows
import org.junit.Assert.assertTrue
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.Robolectric
import org.robolectric.annotation.Config

/** The passkey transfer keeps Dern unlocked while the other app is open, and leaves nothing behind however it ends. */
@RunWith(AndroidJUnit4::class)
@Config(application = Application::class)
class SystemPasskeyTransferSourceTest {
    private val application: Application = ApplicationProvider.getApplicationContext()
    private val foreignActivities = RecordingForeignActivities()
    private val host = ActivityHost(foreignActivities)
    private val directory = File(application.cacheDir, SystemPasskeyTransferSource.TRANSFER_DIRECTORY)

    private fun source(transfer: suspend (Activity) -> String): SystemPasskeyTransferSource {
        host.attach(Robolectric.buildActivity(FragmentActivity::class.java).setup().get())
        return SystemPasskeyTransferSource(application.cacheDir, host, transfer)
    }

    private fun leaveAFile() {
        directory.mkdirs()
        File(directory, "transfer.json").writeText("secret")
    }

    @Test
    fun theDocumentComesBackAndItsFileIsGone() {
        val source = source {
            assertEquals("announced before the other app opens", listOf("expect"), foreignActivities.calls)
            leaveAFile()
            "{}"
        }

        assertEquals("{}", runBlocking { source.receive() }!!.decodeToString())
        assertEquals(listOf("expect", "stop"), foreignActivities.calls)
        assertFalse(directory.exists())
    }

    @Test
    fun cancellingIsNotAFailure() {
        assertNull(runBlocking { source { throw ImportCredentialsCancellationException("closed") }.receive() })
        assertEquals(listOf("expect", "stop"), foreignActivities.calls)
    }

    @Test
    fun aFailureSaysWhatHappenedAndNeverQuotesTheLibrary() {
        val refused = source {
            leaveAFile()
            throw ImportCredentialsNoExportOptionException("secret detail")
        }
        val failure = assertThrows(DernFailure.Failed::class.java) { runBlocking { refused.receive() } }
        assertEquals(SystemPasskeyTransferSource.NO_APP_TEXT, failure.userMessage)
        assertFalse(directory.exists())

        val broken = source { throw IllegalStateException("secret detail") }
        val unknown = assertThrows(DernFailure.Failed::class.java) { runBlocking { broken.receive() } }
        assertEquals(SystemPasskeyTransferSource.FAILED_TEXT, unknown.userMessage)
    }

    @Test
    fun whatAKilledTransferLeftIsDeleted() {
        leaveAFile()
        assertTrue(directory.exists())

        runBlocking { source { "{}" }.deleteLeftovers() }

        assertFalse(directory.exists())
    }
}

package academy.rawkode.dern.data

import academy.rawkode.dern.DernClipboard
import academy.rawkode.dern.DernClipboardSink
import academy.rawkode.dern.core.DernClient
import academy.rawkode.dern.core.DeviceStatus
import academy.rawkode.dern.core.SecretCopyKind
import academy.rawkode.dern.core.SessionConfiguration
import academy.rawkode.dern.core.SessionProcess
import android.content.ClipDescription
import android.content.ClipboardManager
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.runBlocking
import org.junit.After
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Before
import org.junit.Rule
import org.junit.Test
import org.junit.rules.TemporaryFolder
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.RuntimeEnvironment
import org.robolectric.annotation.Config
import java.io.File

/**
 * What the pairing screen needs from the real core on a device that is not
 * set up yet: Rust copies the pairing ticket as a secret (S8, S28) and
 * encodes its QR code, with no keyring to unlock.
 */
@RunWith(RobolectricTestRunner::class)
@Config(sdk = [35], manifest = Config.NONE)
class RealCorePairingTest {
    @get:Rule
    val home = TemporaryFolder()

    private lateinit var client: DernClient

    private val clipboardManager: ClipboardManager
        get() = RuntimeEnvironment.getApplication().getSystemService(ClipboardManager::class.java)

    @Before
    fun newDevice() {
        val library = File(System.getProperty("uniffi.component.dern_mobile.libraryOverride").orEmpty())
        assertTrue("build the host dern-mobile with scripts/android.sh: missing $library", library.isFile)
        client = runBlocking {
            DernClient.withSession(home.newFolder("dern").path, SessionConfiguration(null, SessionProcess.APP))
        }
        client.registerClipboardSink(DernClipboardSink(RuntimeEnvironment.getApplication()) {})
    }

    @After
    fun closeClient() {
        DernClipboard.clearIfSensitive(RuntimeEnvironment.getApplication())
        client.close()
    }

    private fun repository(): DernRepository {
        val fakes = Fakes()
        return DernRepository(
            handle = { client },
            lock = fakes.lock,
            autofillCaches = fakes.autofill,
            sync = fakes.sync,
            deviceKeys = fakes.deviceKeys,
            signIn = fakes.signIn,
            recovery = fakes.recovery,
            approvals = PendingApprovals(fakes.lock),
            io = Dispatchers.IO,
        )
    }

    @Test
    fun pairingTicketCopyIsSensitiveBeforeSetUp() {
        val repository = repository()
        assertEquals(DeviceStatus.NOT_SET_UP, runBlocking { repository.status() })

        val status = runBlocking { repository.copySecret(SecretCopyKind.PAIRING_TICKET, "dern-pair:example") }

        val clip = clipboardManager.primaryClip!!
        assertEquals("dern-pair:example", clip.getItemAt(0).text.toString())
        assertTrue(clip.description.extras!!.getBoolean(ClipDescription.EXTRA_IS_SENSITIVE))
        assertTrue("Rust wipes it after its expiry", status.expiresInSecs != null)
    }

    @Test
    fun rustEncodesThePairingTicketAsASquareQrCode() {
        val matrix = runBlocking { repository().qrMatrix("dern-pair:example") }

        val width = matrix.width.toInt()
        assertTrue(width >= 21)
        assertEquals(width * width, matrix.modules.size)
        // The top-left finder pattern's corner module is dark.
        assertTrue(matrix.modules[0])
    }
}

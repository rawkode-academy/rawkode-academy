package academy.rawkode.dern.data

import academy.rawkode.dern.DernClipboard
import academy.rawkode.dern.DernClipboardSink
import academy.rawkode.dern.LockHooks
import academy.rawkode.dern.LockStage
import academy.rawkode.dern.core.DernClient
import academy.rawkode.dern.core.LockListener
import academy.rawkode.dern.core.LockReason
import academy.rawkode.dern.core.Protection
import academy.rawkode.dern.core.SecretCopyKind
import academy.rawkode.dern.core.SessionConfiguration
import academy.rawkode.dern.core.SessionProcess
import academy.rawkode.dern.core.UnlockOrigin
import android.content.ClipData
import android.content.ClipDescription
import android.content.ClipboardManager
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.runBlocking
import org.junit.After
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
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
 * The clipboard against the real core (S8): `DernClipboard` registered as
 * Rust's sink on a `withSession` client from the host build of
 * dern-mobile, on the enrolled fixture device. Rust decides what is a
 * secret and the TTL; the sink marks the clip sensitive, tells Rust who
 * owns it, and clears it.
 */
@RunWith(RobolectricTestRunner::class)
@Config(sdk = [35], manifest = Config.NONE)
class RealCoreClipboardTest {
    @get:Rule
    val home = TemporaryFolder()

    private lateinit var client: DernClient
    private val lock = ListenerLockController()
    private var now = 5_000_000L
    private var dueCalls = 0

    private val clipboardManager: ClipboardManager
        get() = RuntimeEnvironment.getApplication().getSystemService(ClipboardManager::class.java)

    /** The app's lock state, wired to Rust's lock listener as DernApplication wires it. */
    private inner class ListenerLockController : LockController {
        val epoch = MutableStateFlow(0L)
        val hooks = LockHooks()
        override val lockEpoch: StateFlow<Long> = epoch
        override val screenCaptureAllowed = MutableStateFlow(false)
        override fun allowScreenCapture(allowed: Boolean) {}
        override fun lockNow(reason: LockReason) = runBlocking { client.lockWithReason(reason) }
        override fun registerLockHook(stage: LockStage, name: String, hook: () -> Unit) = hooks.register(stage, name, hook)
        override fun onUnlocked(origin: UnlockOrigin) {}
        override fun onAccountReset() {}

        fun onLocked() {
            epoch.value += 1
            hooks.runAll { it.run() }
        }
    }

    @Before
    fun enrolAndUnlock() {
        val library = File(System.getProperty("uniffi.component.dern_mobile.libraryOverride").orEmpty())
        assertTrue("build the host dern-mobile with scripts/android.sh: missing $library", library.isFile)
        val fixture = File(System.getProperty("dern.enrolledKeyring").orEmpty())
        assertTrue("build the enrolled_keyring example with scripts/android.sh: missing $fixture", fixture.canExecute())
        val directory = home.newFolder("dern")
        val process = ProcessBuilder(fixture.path, directory.path).redirectErrorStream(true).start()
        val output = process.inputStream.bufferedReader().readText()
        assertEquals(output, 0, process.waitFor())
        client = runBlocking {
            DernClient.withSession(directory.path, SessionConfiguration(null, SessionProcess.APP))
        }
        client.registerLockListener(
            object : LockListener {
                override fun onLocked(reason: LockReason) = lock.onLocked()
            },
        )
        client.registerClipboardSink(DernClipboardSink(RuntimeEnvironment.getApplication()) { dueCalls += 1 })
        runBlocking { client.unlockFrom(Protection.DeviceKey(ByteArray(32) { 7 }), UnlockOrigin.APP) }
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
            lock = lock,
            autofillCaches = fakes.autofill,
            sync = fakes.sync,
            deviceKeys = fakes.deviceKeys,
            signIn = fakes.signIn,
            recovery = fakes.recovery,
            approvals = PendingApprovals(lock),
            io = Dispatchers.IO,
        )
    }

    private fun sensitiveClipboard(): RustSensitiveClipboard = RustSensitiveClipboard(repository(), lock) { now }

    private fun clipText(): String? {
        val clip = clipboardManager.primaryClip ?: return null
        return if (clip.itemCount > 0) clip.getItemAt(0).text?.toString() else null
    }

    @Test
    fun aSensitiveCopyReachesTheSinkMarkedSensitiveAndTheCountdownIsRustsTtl() {
        val clipboard = sensitiveClipboard()

        runBlocking { clipboard.copySecret(SecretCopyKind.GENERATED_SECRET, "correct horse battery") }

        val clip = clipboardManager.primaryClip!!
        assertEquals("correct horse battery", clipText())
        assertTrue(clip.description.extras!!.getBoolean(ClipDescription.EXTRA_IS_SENSITIVE))
        // dern-session's SENSITIVE_CLIPBOARD_TTL_SECS (30 s on every
        // platform): the app shows what Rust returns and picks no TTL.
        val remaining = clipboard.expiry.value!! - now
        assertTrue("remaining $remaining ms", remaining in 29_000L..30_000L)
        assertEquals(remaining / 1_000L, runBlocking { client.clipboardStatus() }.expiresInSecs!!.toLong())
    }

    @Test
    fun theExpirySettingsShowIsRustsTtl() {
        // The Account & Security screen shows this value; it never has its own.
        val ttl = runBlocking { repository().sensitiveClipboardTtlSeconds() }
        assertEquals(30uL, ttl)

        runBlocking { client.copySecret(SecretCopyKind.GENERATED_SECRET, "correct horse battery") }
        assertEquals(ttl, runBlocking { client.clipboardStatus() }.expiresInSecs)
    }

    @Test
    fun aPublicCopyIsNotSensitiveAndStartsNoCountdown() {
        val clipboard = sensitiveClipboard()

        runBlocking { clipboard.copyPublic("did:plc:example") }

        assertEquals("did:plc:example", clipText())
        assertFalse(clipboardManager.primaryClip!!.description.extras?.getBoolean(ClipDescription.EXTRA_IS_SENSITIVE) ?: false)
        assertNull(clipboard.expiry.value)
    }

    @Test
    fun aLockWipesTheSecretClip() {
        val clipboard = sensitiveClipboard()
        runBlocking { clipboard.copySecret(SecretCopyKind.TOTP_CODE, "123456") }

        lock.lockNow(LockReason.EXPLICIT)

        assertNull(clipText())
        assertNull(clipboard.expiry.value)
        assertNull(runBlocking { client.clipboardStatus() }.expiresInSecs)
    }

    @Test
    fun aClipReplacedByTheUserIsNotWiped() {
        val clipboard = sensitiveClipboard()
        runBlocking { clipboard.copySecret(SecretCopyKind.GENERATED_SECRET, "hunter2") }
        clipboardManager.setPrimaryClip(ClipData.newPlainText("note", "the user's own text"))

        runBlocking { clipboard.clearNow() }
        assertEquals("the user's own text", clipText())

        runBlocking { clipboard.copySecret(SecretCopyKind.GENERATED_SECRET, "hunter2") }
        clipboardManager.setPrimaryClip(ClipData.newPlainText("note", "the user's own text"))
        lock.lockNow(LockReason.EXPLICIT)

        assertEquals("the user's own text", clipText())
        // Rust forgot the clip: nothing is left for a later wipe either.
        assertNull(runBlocking { client.clipboardStatus() }.expiresInSecs)
    }

    @Test
    fun wipeNowClearsDernsOwnClip() {
        val clipboard = sensitiveClipboard()
        runBlocking { clipboard.copySecret(SecretCopyKind.SHAMIR_SHARE, "share") }

        runBlocking { clipboard.clearNow() }

        assertNull(clipText())
        assertNull(clipboard.expiry.value)
    }
}

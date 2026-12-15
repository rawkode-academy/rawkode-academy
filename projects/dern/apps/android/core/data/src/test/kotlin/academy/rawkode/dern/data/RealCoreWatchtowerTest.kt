package academy.rawkode.dern.data

import academy.rawkode.dern.LockHooks
import academy.rawkode.dern.LockStage
import academy.rawkode.dern.core.DernClient
import academy.rawkode.dern.core.DernClientInterface
import academy.rawkode.dern.core.LockListener
import academy.rawkode.dern.core.LockReason
import academy.rawkode.dern.core.Protection
import academy.rawkode.dern.core.SessionConfiguration
import academy.rawkode.dern.core.SessionProcess
import academy.rawkode.dern.core.UnlockOrigin
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.runBlocking
import org.junit.After
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Before
import org.junit.Rule
import org.junit.Test
import org.junit.rules.TemporaryFolder
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config
import java.io.File
import java.lang.reflect.InvocationTargetException
import java.lang.reflect.Proxy
import java.util.Collections

/**
 * Watchtower's breach check against the real core (design D2): off by
 * default, the choice sealed in the keyring so it is remembered on this
 * device, and every audit goes through `run_watchtower_audit`, which reads
 * that choice in Rust, never through the flag-taking `run_watchtower`.
 */
@RunWith(RobolectricTestRunner::class)
@Config(sdk = [35], manifest = Config.NONE)
class RealCoreWatchtowerTest {
    @get:Rule
    val home = TemporaryFolder()

    private lateinit var client: DernClient
    private val calls: MutableList<String> = Collections.synchronizedList(mutableListOf())
    private val lock = ListenerLockController()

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
        runBlocking { client.unlockFrom(Protection.DeviceKey(ByteArray(32) { 7 }), UnlockOrigin.APP) }
    }

    @After
    fun closeClient() {
        client.close()
    }

    /** The real client, recording the name of every call the repository makes. */
    private fun recordingRealClient(): DernClientInterface = Proxy.newProxyInstance(
        DernClientInterface::class.java.classLoader,
        arrayOf(DernClientInterface::class.java),
    ) { _, method, arguments ->
        calls += method.kotlinName
        try {
            method.invoke(client, *(arguments ?: emptyArray()))
        } catch (e: InvocationTargetException) {
            throw e.targetException
        }
    } as DernClientInterface

    /**
     * A repository over the real client; recording its calls unless
     * [recording] is false (the reflective proxy cannot rethrow Rust's
     * checked errors, so the refusal tests use the client itself).
     */
    private fun repository(recording: Boolean = true): DernRepository {
        val fakes = Fakes()
        val real: DernClientInterface = if (recording) recordingRealClient() else client
        return DernRepository(
            handle = { real },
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

    private fun unlock() = runBlocking { client.unlockFrom(Protection.DeviceKey(ByteArray(32) { 7 }), UnlockOrigin.APP) }

    @Test
    fun theBreachCheckIsOffByDefaultAndTheAuditSkipsIt() {
        val repository = repository()

        assertFalse(runBlocking { repository.watchtowerBreachCheckEnabled() })
        val report = runBlocking { repository.runWatchtower(includeArchived = false) }

        assertTrue(report.summary.hibpUnavailable)
        assertEquals(0u, report.summary.breachedPasswords)
        assertEquals(listOf("watchtowerBreachCheckEnabled", "runWatchtowerAudit"), calls.toList())
    }

    @Test
    fun theChoiceIsRememberedOnThisDevice() {
        val repository = repository()

        runBlocking { repository.setWatchtowerBreachCheckEnabled(true) }
        lock.lockNow(LockReason.EXPLICIT)
        unlock()
        assertTrue(runBlocking { repository().watchtowerBreachCheckEnabled() })

        runBlocking { repository.setWatchtowerBreachCheckEnabled(false) }
        lock.lockNow(LockReason.EXPLICIT)
        unlock()
        assertFalse(runBlocking { repository().watchtowerBreachCheckEnabled() })
        assertFalse(calls.contains("runWatchtower"))
    }

    @Test
    fun nothingChangesWhileLocked() {
        val repository = repository(recording = false)
        lock.lockNow(LockReason.EXPLICIT)

        val refusedChange = runCatching { runBlocking { repository.setWatchtowerBreachCheckEnabled(true) } }
        val refusedAudit = runCatching { runBlocking { repository.runWatchtower(includeArchived = false) } }

        assertTrue("$refusedChange", refusedChange.exceptionOrNull() is DernFailure.Locked)
        assertTrue("$refusedAudit", refusedAudit.exceptionOrNull() is DernFailure.Locked)

        unlock()
        assertFalse(runBlocking { repository.watchtowerBreachCheckEnabled() })
    }
}

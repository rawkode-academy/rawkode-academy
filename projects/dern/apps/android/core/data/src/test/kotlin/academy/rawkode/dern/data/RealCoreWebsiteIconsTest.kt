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
import android.content.Context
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
import java.lang.reflect.InvocationTargetException
import java.lang.reflect.Proxy
import java.util.Collections

/**
 * Website icons against the real core (S17): the opt-in is Rust's, sealed
 * in the keyring and off by default; with it off no `website_icon` call is
 * made; and the Flutter build's explicit opt-in moves into Rust once.
 */
@RunWith(RobolectricTestRunner::class)
@Config(sdk = [35], manifest = Config.NONE)
class RealCoreWebsiteIconsTest {
    @get:Rule
    val home = TemporaryFolder()

    private lateinit var client: DernClient
    private val calls: MutableList<String> = Collections.synchronizedList(mutableListOf())
    private val lock = ListenerLockController()

    private val context: Context
        get() = RuntimeEnvironment.getApplication()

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

    private fun icons(): WebsiteIcons<String> {
        val fakes = Fakes()
        val real = recordingRealClient()
        val repository = DernRepository(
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
        return WebsiteIcons(repository, PreferencesStore.open(context), lock, IconDecoder { "icon" })
    }

    private fun storeLegacyOptIn(value: Boolean) {
        context.getSharedPreferences(PreferencesStore.NAME, Context.MODE_PRIVATE).edit()
            .putBoolean(PreferencesStore.SHOW_WEBSITE_ICONS_OPT_IN, value).commit()
    }

    @Test
    fun iconsAreOffByDefaultAndNoIconIsAskedFor() {
        val icons = icons()

        assertNull(runBlocking { icons.icon("at://did:plc:example/academy.rawkode.dern.vault/self", "item") })

        assertEquals(listOf("websiteIconsEnabled"), calls.toList())
        assertEquals(false, icons.enabled.value)
    }

    @Test
    fun aLegacyShowWebsiteIconsAloneLeavesRustOff() {
        context.getSharedPreferences(PreferencesStore.NAME, Context.MODE_PRIVATE).edit()
            .putBoolean(PreferencesStore.LEGACY_SHOW_WEBSITE_ICONS, true).commit()
        val icons = icons()

        runBlocking { icons.migrateLegacyOptIn() }

        assertFalse(runBlocking { client.websiteIconsEnabled() })
        assertFalse(
            context.getSharedPreferences(PreferencesStore.NAME, Context.MODE_PRIVATE)
                .contains(PreferencesStore.LEGACY_SHOW_WEBSITE_ICONS),
        )
    }

    @Test
    fun anExplicitOptInMovesIntoTheKeyringOnceAndIsDeleted() {
        storeLegacyOptIn(true)
        val icons = icons()

        runBlocking { icons.migrateLegacyOptIn() }

        assertTrue(runBlocking { client.websiteIconsEnabled() })
        assertFalse(PreferencesStore.open(context).hasLegacyWebsiteIconsOptIn())
        // Sealed in the keyring: it survives a lock and an unlock.
        lock.lockNow(LockReason.EXPLICIT)
        runBlocking { client.unlockFrom(Protection.DeviceKey(ByteArray(32) { 7 }), UnlockOrigin.APP) }
        assertTrue(runBlocking { client.websiteIconsEnabled() })
    }

    @Test
    fun aFalseOptInLeavesRustOffAndIsDeleted() {
        storeLegacyOptIn(false)
        val icons = icons()

        runBlocking { icons.migrateLegacyOptIn() }

        assertFalse(runBlocking { client.websiteIconsEnabled() })
        assertFalse(PreferencesStore.open(context).hasLegacyWebsiteIconsOptIn())
        assertEquals(emptyList<String>(), calls.toList())
    }

    @Test
    fun aLockedMigrationKeepsTheOptIn() {
        storeLegacyOptIn(true)
        lock.lockNow(LockReason.EXPLICIT)
        val icons = icons()

        try {
            runBlocking { icons.migrateLegacyOptIn() }
        } catch (_: DernFailure) {
            // Locked: Rust refuses.
        }

        assertTrue(PreferencesStore.open(context).legacyWebsiteIconsOptIn())
    }
}

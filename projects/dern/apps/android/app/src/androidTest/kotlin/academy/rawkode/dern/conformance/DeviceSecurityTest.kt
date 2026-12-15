package academy.rawkode.dern.conformance

import academy.rawkode.dern.AndroidKeystoreWrapper
import academy.rawkode.dern.DernApplication
import academy.rawkode.dern.MainActivity
import academy.rawkode.dern.autofill.AutofillActivity
import academy.rawkode.dern.client
import academy.rawkode.dern.core.DeviceStatus
import android.app.Activity
import android.content.Intent
import android.os.SystemClock
import android.security.keystore.KeyInfo
import android.system.Os
import android.util.Log
import android.system.OsConstants
import android.view.WindowManager
import androidx.test.core.app.ActivityScenario
import androidx.test.ext.junit.runners.AndroidJUnit4
import androidx.test.platform.app.InstrumentationRegistry
import kotlinx.coroutines.runBlocking
import org.junit.After
import org.junit.Assert.assertArrayEquals
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Test
import org.junit.runner.RunWith
import java.io.File
import java.security.KeyStore
import javax.crypto.SecretKey
import javax.crypto.SecretKeyFactory
import kotlin.concurrent.thread

/**
 * The device half of the security conformance suite (Android design A24):
 * what Robolectric cannot show, run nightly on the Gradle managed devices
 * `pixelApi35` and `pixelApi35SixteenKilobytePages` (the androidDevices
 * pipeline), and before a release on the device checklist when no
 * emulator is at hand. `SecurityConformanceTest` holds the JVM half.
 */
@RunWith(AndroidJUnit4::class)
class DeviceSecurityTest {
    private val instrumentation = InstrumentationRegistry.getInstrumentation()
    private val application = instrumentation.targetContext.applicationContext as DernApplication
    private var pinSet = false

    @After
    fun clearScreenLock() {
        if (pinSet) shell("locksettings clear --old $PIN")
    }

    private fun shell(command: String): String {
        val output = instrumentation.uiAutomation.executeShellCommand(command)
        return android.os.ParcelFileDescriptor.AutoCloseInputStream(output).use { it.readBytes().decodeToString() }
    }

    private fun <A : Activity> ActivityScenario<A>.activity(): A {
        var activity: A? = null
        onActivity { activity = it }
        return activity!!
    }

    /** Types the screen-lock PIN into the system's credential prompt until [done]. */
    private fun answerPrompts(done: () -> Boolean) = thread(isDaemon = true) {
        val deadline = SystemClock.uptimeMillis() + PROMPT_TIMEOUT_MILLIS
        while (!done() && SystemClock.uptimeMillis() < deadline) {
            SystemClock.sleep(2_000)
            if (done()) break
            shell("input text $PIN")
            shell("input keyevent KEYCODE_ENTER")
        }
    }

    /**
     * S1, S2 and the 16 KB boot: the app starts and loads its Rust core on
     * either page size. A library that is not 16 KB aligned fails to load
     * on `pixelApi35SixteenKilobytePages`, so reaching Rust is the proof.
     */
    @Test
    fun theAppStartsAndLoadsItsCoreOnFourAndSixteenKilobytePages() {
        val pageSize = Os.sysconf(OsConstants._SC_PAGESIZE)
        val device = shell("getprop ro.boot.qemu.avd_name").trim()
        Log.i(TAG, "page size $pageSize on '$device'")
        assertTrue("page size $pageSize", pageSize == 4_096L || pageSize == 16_384L)
        // The 16 KB managed device boots the ps16k system image.
        if ("ps16k" in device) assertEquals(16_384L, pageSize)

        val status = runBlocking { application.client.status() }

        assertEquals(DeviceStatus.NOT_SET_UP, status)
        ActivityScenario.launch(MainActivity::class.java).use { scenario ->
            assertTrue(scenario.activity().window.attributes.flags and WindowManager.LayoutParams.FLAG_SECURE != 0)
        }
    }

    /** S22: the core's temporary and home paths stay inside the app's private storage. */
    @Test
    fun temporaryPathsArePinnedInsideAppStorage() {
        assertEquals(application.cacheDir.path, Os.getenv("TMPDIR"))
        assertEquals(application.filesDir.path, Os.getenv("HOME"))
        assertEquals(application.cacheDir.path, Os.getenv("XDG_CACHE_HOME"))
        assertEquals(File(application.cacheDir, "cue").path, Os.getenv("CUE_CACHE_DIR"))
    }

    /** S18, S21, S27: the main window is secure and open only to accessibility tools, on a real window manager. */
    @Test
    fun theMainWindowIsSecureAndAccessibilitySensitive() {
        ActivityScenario.launch(MainActivity::class.java).use { scenario ->
            val activity = scenario.activity()
            assertTrue(activity.window.attributes.flags and WindowManager.LayoutParams.FLAG_SECURE != 0)
            assertTrue(activity.window.decorView.isAccessibilityDataSensitive)
            assertTrue(activity.window.decorView.filterTouchesWhenObscured)
        }
    }

    /** S13, S21, S27: the autofill sheet's window is hardened before it shows anything. */
    @Test
    fun theAutofillSheetIsSecureAndAccessibilitySensitive() {
        val intent = Intent(application, AutofillActivity::class.java)
            .putExtra("package", "com.android.chrome")
            .putExtra("webDomain", "example.com")
            .putExtra("webScheme", "https")
        ActivityScenario.launch<AutofillActivity>(intent).use { scenario ->
            var flags = 0
            var sensitive = false
            var filtered = false
            scenario.onActivity {
                flags = it.window.attributes.flags
                sensitive = it.window.decorView.isAccessibilityDataSensitive
                filtered = it.window.decorView.filterTouchesWhenObscured
            }
            assertTrue("FLAG_SECURE", flags and WindowManager.LayoutParams.FLAG_SECURE != 0)
            assertTrue("accessibility data sensitive", sensitive)
            assertTrue("obscured touches dropped", filtered)
        }
    }

    /**
     * S19: the device key is sealed by a Keystore key that needs the screen
     * lock for every use, and it unwraps to the same bytes only behind the
     * prompt.
     */
    @Test
    fun theKeystoreSealsTheDeviceKeyBehindTheScreenLock() {
        shell("locksettings set-pin $PIN")
        pinSet = true
        ActivityScenario.launch(MainActivity::class.java).use { scenario ->
            val activity = scenario.activity()
            val directory = File(application.cacheDir, "keystore-test").apply { mkdirs() }
            val wrapper = AndroidKeystoreWrapper(activity, directory)
            assertTrue("a screen lock is set", wrapper.available)

            var created: ByteArray? = null
            val creating = answerPrompts { created != null }
            val staged = runBlocking { wrapper.create(biometricOnly = false) }
            created = staged.key.copyOf()
            staged.commit()
            creating.join()
            assertTrue(wrapper.stored)

            var unwrapped: ByteArray? = null
            val unwrapping = answerPrompts { unwrapped != null }
            unwrapped = runBlocking { wrapper.unwrap() }
            unwrapping.join()
            assertArrayEquals(created, unwrapped)

            val keyStore = KeyStore.getInstance("AndroidKeyStore").apply { load(null) }
            val sealing = keyStore.aliases().toList().filter { it.startsWith("dern-keyring-v2") }
            assertTrue("a sealing key exists", sealing.isNotEmpty())
            for (alias in sealing) {
                val key = keyStore.getKey(alias, null) as SecretKey
                val info = SecretKeyFactory.getInstance(key.algorithm, "AndroidKeyStore")
                    .getKeySpec(key, KeyInfo::class.java) as KeyInfo
                assertTrue("$alias needs the user", info.isUserAuthenticationRequired)
            }
            wrapper.deleteStoredKey()
        }
    }

    private companion object {
        const val TAG = "DeviceSecurityTest"
        const val PIN = "1111"
        const val PROMPT_TIMEOUT_MILLIS = 60_000L
    }
}

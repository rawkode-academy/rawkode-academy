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
import android.security.keystore.KeyProperties
import android.system.Os
import android.system.OsConstants
import android.util.Log
import android.view.WindowManager
import androidx.test.core.app.ActivityScenario
import androidx.test.ext.junit.runners.AndroidJUnit4
import androidx.test.platform.app.InstrumentationRegistry
import kotlinx.coroutines.runBlocking
import org.junit.After
import org.junit.Assert.assertArrayEquals
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertTrue
import org.junit.Test
import org.junit.runner.RunWith
import java.io.File
import java.security.KeyStore
import java.util.concurrent.atomic.AtomicInteger
import javax.crypto.Cipher
import javax.crypto.SecretKey
import javax.crypto.SecretKeyFactory
import kotlin.concurrent.thread

/**
 * The device half of the security conformance suite (Android design A24):
 * what Robolectric cannot show, run nightly on the Gradle managed devices
 * `pixelApi35` and `pixelApi35SixteenKilobytePages` (the androidDevices
 * pipeline, which a publish needs green on its commit), and on real
 * phones as device check A7. `SecurityConformanceTest` holds the JVM half.
 *
 * Every run states the page size it expects with the instrumentation
 * argument `expectedPageSize` (4096 or 16384): the androidDevices task
 * passes it per managed device, and device check A7 per phone, so a 16 KB
 * device can never pass as a 4 KB one.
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

    /**
     * Types the screen-lock PIN into the system's credential prompt until
     * [done], counting in [prompts] each time a window other than Dern's had
     * the focus (the system's prompt) when the PIN was typed.
     */
    private fun answerPrompts(prompts: AtomicInteger = AtomicInteger(), done: () -> Boolean) = thread(isDaemon = true) {
        val deadline = SystemClock.uptimeMillis() + PROMPT_TIMEOUT_MILLIS
        while (!done() && SystemClock.uptimeMillis() < deadline) {
            SystemClock.sleep(2_000)
            if (done()) break
            val focus = shell("dumpsys window").lineSequence().firstOrNull { "mCurrentFocus" in it }.orEmpty()
            Log.i(TAG, "typing the PIN with focus $focus")
            if (application.packageName !in focus) prompts.incrementAndGet()
            shell("input text $PIN")
            shell("input keyevent KEYCODE_ENTER")
        }
    }

    /** The page size this run must boot with, stated by whoever runs it. */
    private fun expectedPageSize(): Long {
        val argument = InstrumentationRegistry.getArguments().getString(EXPECTED_PAGE_SIZE)
        assertNotNull(
            "pass -e $EXPECTED_PAGE_SIZE 4096 or 16384 (the androidDevices task does, per managed device)",
            argument,
        )
        val expected = argument!!.toLongOrNull()
        assertTrue("$EXPECTED_PAGE_SIZE is \"$argument\", not 4096 or 16384", expected == 4_096L || expected == 16_384L)
        return expected!!
    }

    /**
     * S1, S2 and the 16 KB boot: the app starts and loads its Rust core on
     * either page size. A library that is not 16 KB aligned fails to load
     * on `pixelApi35SixteenKilobytePages`, so reaching Rust is the proof.
     */
    @Test
    fun theAppStartsAndLoadsItsCoreOnFourAndSixteenKilobytePages() {
        val expected = expectedPageSize()
        val pageSize = Os.sysconf(OsConstants._SC_PAGESIZE)
        val device = shell("getprop ro.boot.qemu.avd_name").trim()
        Log.i(TAG, "page size $pageSize on '$device', expected $expected")
        assertEquals("the page size this device booted with", expected, pageSize)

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
     * S19, M15: the device key is sealed by a Keystore key that needs the
     * screen lock or a class-3 biometric, the app asks for it on every
     * unwrap, and the key cannot be used without a new authentication. With
     * a class-3 biometric enrolled the key is per use (validity 0); without
     * one it is the 15 s time-bound key of device check A3, and the test
     * fails if a device that could hold the per-use key got that one.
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
            val perUse = wrapper.strongBiometricAvailable
            Log.i(TAG, if (perUse) "class-3 biometric: per-use key" else "no class-3 biometric: 15 s time-bound key")

            var created: ByteArray? = null
            val creating = answerPrompts { created != null }
            val staged = runBlocking { wrapper.create(biometricOnly = false) }
            created = staged.key.copyOf()
            staged.commit()
            creating.join()
            assertTrue(wrapper.stored)

            // Two unwraps in a row, well inside the 15 s window: each one
            // still waits for the system's prompt.
            repeat(2) { attempt ->
                var unwrapped: ByteArray? = null
                val prompts = AtomicInteger()
                val unwrapping = answerPrompts(prompts) { unwrapped != null }
                unwrapped = runBlocking { wrapper.unwrap() }
                unwrapping.join()
                assertArrayEquals(created, unwrapped)
                assertTrue("unwrap ${attempt + 1} waited for the system's prompt", prompts.get() > 0)
            }

            val keyStore = KeyStore.getInstance("AndroidKeyStore").apply { load(null) }
            val sealing = keyStore.aliases().toList().filter { it.startsWith("dern-keyring-v2") }
            assertEquals("one sealing key", 1, sealing.size)
            val key = keyStore.getKey(sealing.single(), null) as SecretKey
            val info = SecretKeyFactory.getInstance(key.algorithm, "AndroidKeyStore")
                .getKeySpec(key, KeyInfo::class.java) as KeyInfo
            assertTrue("the key needs the user", info.isUserAuthenticationRequired)
            assertEquals(
                "a class-3 biometric or the screen lock, nothing weaker",
                KeyProperties.AUTH_BIOMETRIC_STRONG or KeyProperties.AUTH_DEVICE_CREDENTIAL,
                info.userAuthenticationType,
            )
            assertEquals(
                if (perUse) "per use" else "the 15 s time-bound key",
                if (perUse) 0 else TIME_BOUND_SECONDS,
                info.userAuthenticationValidityDurationSeconds,
            )
            assertFalse("not biometric-only, so a new enrolment does not invalidate it", info.isInvalidatedByBiometricEnrollment)

            // Past the window, the Keystore itself refuses the key until
            // the user authenticates again.
            if (!perUse) SystemClock.sleep((TIME_BOUND_SECONDS + 2) * 1_000L)
            val used = runCatching {
                Cipher.getInstance("AES/GCM/NoPadding").apply { init(Cipher.ENCRYPT_MODE, key) }.doFinal(ByteArray(32))
            }
            assertTrue("the key cannot be used without a new authentication", used.isFailure)
            wrapper.deleteStoredKey()
        }
    }

    private companion object {
        const val TAG = "DeviceSecurityTest"
        const val PIN = "1111"
        const val PROMPT_TIMEOUT_MILLIS = 60_000L
        const val EXPECTED_PAGE_SIZE = "expectedPageSize"
        // KeystoreKey's TIME_BOUND_AUTH_SECONDS, the A3 key without class-3 biometrics.
        const val TIME_BOUND_SECONDS = 15
    }
}

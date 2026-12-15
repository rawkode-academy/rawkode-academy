package academy.rawkode.dern

import academy.rawkode.dern.adapters.ApplicationLockController
import androidx.test.core.app.ApplicationProvider
import androidx.test.ext.junit.runners.AndroidJUnit4
import org.junit.Assert.assertFalse
import org.junit.Assert.assertSame
import org.junit.Assert.assertTrue
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.annotation.Config

/**
 * The native app runs the application its manifest names, with Rust owning
 * the session, and its lock controller registers hooks in that
 * application's fan-out.
 */
@RunWith(AndroidJUnit4::class)
@Config(sdk = [35])
class NativeDernApplicationTest {
    private val application: DernApplication
        get() = ApplicationProvider.getApplicationContext()

    @Test
    fun theManifestsApplicationLetsRustOwnTheSession() {
        assertTrue(application is NativeDernApplication)
        assertTrue(application.rustOwnsSession)
    }

    @Test
    fun theLockControllerUsesTheApplicationsHooksAndCaptureState() {
        val controller = ApplicationLockController(application)
        var ran = false
        controller.registerLockHook(LockStage.Caches, "probe") { ran = true }

        application.lockHooks.runAll { it.run() }

        assertTrue(ran)
        assertSame(application.lockEpoch, controller.lockEpoch)
        controller.allowScreenCapture(true)
        assertTrue(controller.screenCaptureAllowed.value)
        controller.allowScreenCapture(false)
        assertFalse(controller.screenCaptureAllowed.value)
    }
}

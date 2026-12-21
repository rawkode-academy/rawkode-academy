package academy.rawkode.dern

import academy.rawkode.dern.autofill.AutofillActivity
import academy.rawkode.dern.autofill.AutofillSaveActivity
import academy.rawkode.dern.autofill.ProcessTextActivity
import android.app.Activity
import android.os.Looper
import android.view.WindowManager
import org.junit.After
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.Robolectric
import org.robolectric.RobolectricTestRunner
import org.robolectric.RuntimeEnvironment
import org.robolectric.Shadows.shadowOf
import org.robolectric.annotation.Config

/**
 * Drives [DernApplication]'s own lifecycle wiring (not only the pure
 * [screenCaptureAllowed] rule): a sheet resumed while the user allows
 * screenshots keeps `FLAG_SECURE`, and only MainActivity drops it.
 */
@RunWith(RobolectricTestRunner::class)
@Config(application = SessionTestApplication::class, sdk = [35])
class ScreenCaptureWiringTest {
    private val app: SessionTestApplication
        get() = RuntimeEnvironment.getApplication() as SessionTestApplication

    @After fun resetOptIn() {
        app.allowScreenCapture(false)
        idleMainLooper()
    }

    @Test fun sheetsResumedWhileScreenshotsAreAllowedKeepFlagSecure() {
        app.allowScreenCapture(true)
        idleMainLooper()

        // A window that is not MainActivity, taken through the real activity
        // lifecycle, so the callbacks DernApplication registers in onCreate
        // are what resume it.
        val standIn = Robolectric.buildActivity(SheetStandInActivity::class.java).setup().get()
        assertTrue(isSecure(standIn))

        // The real sheet classes. Their onCreate needs the native client and
        // window permissions, so they are attached and then resumed through
        // the application's own callbacks.
        val sheets = listOf(
            Robolectric.buildActivity(AutofillActivity::class.java).get(),
            Robolectric.buildActivity(AutofillSaveActivity::class.java).get(),
            Robolectric.buildActivity(ProcessTextActivity::class.java).get(),
        )
        for (sheet in sheets) {
            app.lifecycleCallbacks.onActivityResumed(sheet)
            assertTrue(sheet.javaClass.name, isSecure(sheet))
        }

        // Re-applying the opt-in to every resumed window must not reach them.
        app.allowScreenCapture(true)
        idleMainLooper()
        assertTrue(isSecure(standIn))
        for (sheet in sheets) {
            assertTrue(sheet.javaClass.name, isSecure(sheet))
        }
    }

    @Test fun onlyTheMainWindowFollowsTheOptInAndLockRestoresIt() {
        assertEquals(MAIN_ACTIVITY_CLASS, MainActivity::class.java.name)
        // The stand-in below carries MainActivity's class name, which is all
        // the rule reads. Attached but not created, as the real one is, and
        // resumed through the application's callbacks.
        val main = Robolectric.buildActivity(MainActivity::class.java).get()
        main.window.addFlags(WindowManager.LayoutParams.FLAG_SECURE)
        val sheet = Robolectric.buildActivity(SheetStandInActivity::class.java).setup().get()

        app.allowScreenCapture(true)
        app.lifecycleCallbacks.onActivityResumed(main)
        idleMainLooper()
        assertFalse(isSecure(main))
        assertTrue(isSecure(sheet))

        // lockNow only asks Rust to lock; the window rule runs when Rust's
        // lock listener calls back.
        app.lockNow()
        app.fake.rustLocked()
        idleMainLooper()
        assertTrue(isSecure(main))
        assertTrue(isSecure(sheet))

        app.allowScreenCapture(true)
        idleMainLooper()
        app.lifecycleCallbacks.onActivityPaused(main)
        assertTrue(isSecure(main))
    }

    private fun isSecure(activity: Activity): Boolean =
        (activity.window.attributes.flags and WindowManager.LayoutParams.FLAG_SECURE) != 0

    private fun idleMainLooper() {
        shadowOf(Looper.getMainLooper()).idle()
    }
}

/** Stands in for any window other than MainActivity. */
class SheetStandInActivity : Activity()

/**
 * Stands in for the app's main window. The apps that depend on this module
 * define the real `academy.rawkode.dern.MainActivity`; this module does not,
 * so its tests name one with the same class name, [MAIN_ACTIVITY_CLASS].
 */
class MainActivity : Activity()

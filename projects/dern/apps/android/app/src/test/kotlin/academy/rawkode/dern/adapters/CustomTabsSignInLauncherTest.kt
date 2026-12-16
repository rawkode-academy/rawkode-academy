package academy.rawkode.dern.adapters

import academy.rawkode.dern.core.DernClientInterface
import academy.rawkode.dern.core.LockReason
import academy.rawkode.dern.data.SignInState
import academy.rawkode.dern.root.FakeLockController
import academy.rawkode.dern.root.RecordingForeignActivities
import android.app.Application
import android.content.Intent
import android.net.Uri
import android.os.Looper
import androidx.browser.customtabs.CustomTabsIntent
import androidx.fragment.app.FragmentActivity
import androidx.test.core.app.ApplicationProvider
import androidx.test.ext.junit.runners.AndroidJUnit4
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.Robolectric
import org.robolectric.Shadows.shadowOf
import org.robolectric.annotation.Config
import java.lang.reflect.Proxy

/**
 * The sign-in launcher opens only `https` pages, in a Custom Tab with
 * sharing off, and ends the pending sign-in on every lock.
 */
@RunWith(AndroidJUnit4::class)
@Config(application = Application::class)
class CustomTabsSignInLauncherTest {
    private val application: Application = ApplicationProvider.getApplicationContext()
    private val clientCalls = mutableListOf<String>()
    private val client = Proxy.newProxyInstance(
        DernClientInterface::class.java.classLoader,
        arrayOf(DernClientInterface::class.java),
    ) { _, method, _ ->
        clientCalls += method.name
        null
    } as DernClientInterface
    private val keepAliveEvents = mutableListOf<String>()
    private val keepAlive = object : SignInKeepAlive {
        override fun start() {
            keepAliveEvents += "start"
        }

        override fun stop() {
            keepAliveEvents += "stop"
        }
    }
    private val foreignActivities = RecordingForeignActivities()
    private val host = ActivityHost(foreignActivities)
    private val state = SignInState()
    private val lock = FakeLockController()

    private fun launcher(customTabsPackage: String? = CHROME): CustomTabsSignInLauncher = CustomTabsSignInLauncher(
        application = application,
        host = host,
        handle = { client },
        state = state,
        lock = lock,
        keepAlive = keepAlive,
        customTabsPackage = { customTabsPackage },
    )

    private fun nextStarted(): Intent? {
        shadowOf(Looper.getMainLooper()).idle()
        return shadowOf(application).nextStartedActivity
    }

    @Test
    fun aPlainHttpPageIsRefusedAndThePendingSignInCancelled() {
        val launcher = launcher()

        launcher.open("http://pds.example/oauth/authorize?request_uri=urn%3Aexample")

        assertEquals(listOf("cancelPendingOauth"), clientCalls)
        assertEquals(CustomTabsSignInLauncher.REFUSED_TEXT, launcher.takeRefusal()?.userMessage)
        assertNull("a refusal is reported once", launcher.takeRefusal())
        assertNull(state.pendingSignInUrl.value)
        assertTrue("nothing keeps the process alive for a refused page", keepAliveEvents.isEmpty())
        assertNull("no page opens", nextStarted())
    }

    @Test
    fun everyPageThatIsNotHttpsWithAHostIsRefused() {
        val refused = listOf(
            "",
            "pds.example/oauth/authorize",
            "javascript:alert(1)",
            "file:///data/data/academy.rawkode.dern/files/dern/keyring",
            "content://academy.rawkode.dern/keyring",
            "intent://pds.example#Intent;scheme=https;end",
            "https:///oauth/authorize",
            "https://pds.example/oauth authorize",
            "ftp://pds.example/",
        )
        for (url in refused) assertNull(url, signInUri(url))
        assertEquals("pds.example", signInUri("https://pds.example/oauth/authorize?state=x")?.host)
        assertEquals("pds.example", signInUri("HTTPS://pds.example/oauth/authorize")?.host)
    }

    @Test
    fun anHttpsPageOpensInACustomTabWithSharingOff() {
        val launcher = launcher()
        val url = "https://pds.example/oauth/authorize?request_uri=urn%3Aexample"

        launcher.open(url)

        assertEquals(listOf("start"), keepAliveEvents)
        assertEquals(url, state.pendingSignInUrl.value)
        assertTrue(clientCalls.isEmpty())
        assertNull(launcher.takeRefusal())
        val intent = nextStarted()!!
        assertEquals(Intent.ACTION_VIEW, intent.action)
        assertEquals(Uri.parse(url), intent.data)
        assertEquals(CHROME, intent.`package`)
        assertTrue(intent.hasExtra(CustomTabsIntent.EXTRA_SESSION))
        assertEquals(CustomTabsIntent.SHARE_STATE_OFF, intent.getIntExtra(CustomTabsIntent.EXTRA_SHARE_STATE, -1))
        assertTrue("no activity is attached", intent.flags and Intent.FLAG_ACTIVITY_NEW_TASK != 0)
        assertTrue("a tab in its own task covers no Dern window", foreignActivities.calls.isEmpty())
    }

    @Test
    fun theCustomTabOpensFromTheAttachedActivity() {
        val activity = Robolectric.buildActivity(FragmentActivity::class.java).setup().get()
        host.attach(activity)

        launcher().open("https://pds.example/oauth/authorize")
        shadowOf(Looper.getMainLooper()).idle()

        val intent = shadowOf(activity).nextStartedActivity!!
        assertEquals(CustomTabsIntent.SHARE_STATE_OFF, intent.getIntExtra(CustomTabsIntent.EXTRA_SHARE_STATE, -1))
        assertEquals(0, intent.flags and Intent.FLAG_ACTIVITY_NEW_TASK)
        // The tab covers the main activity: its stop must not lock the
        // session and cancel this sign-in.
        assertEquals(listOf("expect"), foreignActivities.calls)
    }

    @Test
    fun withoutACustomTabsBrowserAnyBrowserOpensThePage() {
        launcher(customTabsPackage = null).open("https://pds.example/oauth/authorize")

        val intent = nextStarted()!!
        assertEquals(Intent.ACTION_VIEW, intent.action)
        assertTrue(intent.hasCategory(Intent.CATEGORY_BROWSABLE))
        assertFalse(intent.hasExtra(CustomTabsIntent.EXTRA_SESSION))
    }

    @Test
    fun thePendingPageOpensAgainOnlyWhileTheSignInIsPending() {
        val launcher = launcher()
        launcher.open("https://pds.example/oauth/authorize")
        nextStarted()

        launcher.reopen()
        assertEquals(Uri.parse("https://pds.example/oauth/authorize"), nextStarted()?.data)

        launcher.signInEnded()
        launcher.reopen()
        assertNull(nextStarted())
    }

    @Test
    fun anEndedSignInStopsTheKeepAliveAndClearsThePendingPage() {
        val launcher = launcher()
        launcher.open("https://pds.example/oauth/authorize")

        launcher.signInEnded()

        assertEquals(listOf("start", "stop"), keepAliveEvents)
        assertNull(state.pendingSignInUrl.value)
    }

    @Test
    fun aLockEndsThePendingSignIn() {
        launcher().open("https://pds.example/oauth/authorize")

        lock.lockNow(LockReason.IDLE)

        assertEquals(listOf("start", "stop"), keepAliveEvents)
        assertNull(state.pendingSignInUrl.value)
        assertNull(nextStarted())
        assertTrue(foreignActivities.calls.isEmpty())
    }

    @Test
    fun queuedLaunchIsDroppedWhenSignInEndsBeforeMainLooperRuns() {
        val activity = Robolectric.buildActivity(FragmentActivity::class.java).setup().get()
        host.attach(activity)
        val launcher = launcher()

        launcher.open("https://pds.example/oauth/authorize")
        launcher.signInEnded()
        shadowOf(Looper.getMainLooper()).idle()

        assertNull(shadowOf(activity).nextStartedActivity)
        assertTrue(foreignActivities.calls.isEmpty())
    }

    private companion object {
        const val CHROME = "com.android.chrome"
    }
}

package academy.rawkode.dern.adapters

import android.app.Application
import android.net.Uri
import android.os.Build
import android.provider.Settings
import academy.rawkode.dern.root.RecordingForeignActivities
import androidx.fragment.app.FragmentActivity
import androidx.test.core.app.ApplicationProvider
import androidx.test.ext.junit.runners.AndroidJUnit4
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.Robolectric
import org.robolectric.Shadows.shadowOf
import org.robolectric.annotation.Config

/** The Autofill & Passkeys card's settings pages and status. */
@RunWith(AndroidJUnit4::class)
@Config(application = Application::class)
class SystemAutofillSettingsIntentsTest {
    private val application: Application = ApplicationProvider.getApplicationContext()
    private val foreignActivities = RecordingForeignActivities()
    private val host = ActivityHost(foreignActivities)
    private val intents = SystemAutofillSettingsIntents(application, host)

    private fun attachedActivity(): FragmentActivity =
        Robolectric.buildActivity(FragmentActivity::class.java).setup().get().also(host::attach)

    @Test
    fun theAutofillPromptNamesThisPackage() {
        val activity = attachedActivity()

        assertTrue(intents.requestSetAutofillService())

        val started = shadowOf(activity).nextStartedActivity
        assertEquals(Settings.ACTION_REQUEST_SET_AUTOFILL_SERVICE, started.action)
        assertEquals(Uri.parse("package:${application.packageName}"), started.data)
    }

    @Test
    fun everySettingsPageIsAnnouncedAsAForeignActivityBeforeItOpens() {
        attachedActivity()

        assertTrue(intents.requestSetAutofillService())
        assertTrue(intents.openCredentialProviderSettings())

        // Announced once per page, and never ended early: the page opened.
        assertEquals(listOf("expect", "expect"), foreignActivities.calls)
    }

    @Test
    fun anAnnouncementEndsAtOnceWhenNothingOpened() {
        attachedActivity()

        assertFalse(intents.openChromeAutofillSettings("com.android.chrome"))

        assertEquals(listOf("expect", "stop"), foreignActivities.calls)
    }

    @Test
    @Config(sdk = [Build.VERSION_CODES.UPSIDE_DOWN_CAKE])
    fun theCredentialProviderSettingsOpenOnAndroid14() {
        val activity = attachedActivity()

        assertTrue(intents.openCredentialProviderSettings())

        assertEquals(
            SystemAutofillSettingsIntents.CREDENTIAL_PROVIDER_SETTINGS,
            shadowOf(activity).nextStartedActivity.action,
        )
    }

    @Test
    @Config(sdk = [Build.VERSION_CODES.TIRAMISU])
    fun beforeAndroid14TheAutofillPromptOpensInstead() {
        val activity = attachedActivity()

        assertTrue(intents.openCredentialProviderSettings())

        assertEquals(Settings.ACTION_REQUEST_SET_AUTOFILL_SERVICE, shadowOf(activity).nextStartedActivity.action)
    }

    @Test
    fun nothingOpensWithoutAnAttachedActivity() {
        assertFalse(intents.requestSetAutofillService())
        assertFalse(intents.openCredentialProviderSettings())
        assertFalse(intents.openChromeAutofillSettings("com.android.chrome"))
        assertEquals(null, shadowOf(application).nextStartedActivity)
        // Nothing announced either: no window covers the app.
        assertTrue(foreignActivities.calls.isEmpty())
    }

    @Test
    fun anUnverifiedChromeIsNeitherListedNorOpened() {
        val activity = attachedActivity()

        assertTrue(intents.chromeChannels().isEmpty())
        assertFalse(intents.openChromeAutofillSettings("com.android.chrome"))
        assertFalse(intents.openChromeAutofillSettings(" "))
        assertEquals(null, shadowOf(activity).nextStartedActivity)
    }

    @Test
    fun theStatusIsReadWithoutAnActivity() {
        val status = intents.autofillStatus()
        assertFalse(status.enabled && !status.supported)
    }
}

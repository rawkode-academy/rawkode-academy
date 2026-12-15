package academy.rawkode.dern.adapters

import academy.rawkode.dern.autofill.ChromeAutofillHelper
import academy.rawkode.dern.autofill.ChromeChannelStatus
import academy.rawkode.dern.data.AutofillServiceStatus
import academy.rawkode.dern.data.AutofillSettingsIntents
import android.content.ActivityNotFoundException
import android.content.Context
import android.content.Intent
import android.os.Build
import android.provider.Settings
import android.view.autofill.AutofillManager
import androidx.core.net.toUri

/**
 * [AutofillSettingsIntents] salvaged from the Flutter bridge. The status
 * reads the application context, so the card can refresh on resume; the
 * settings pages open from the attached activity and report `false` when
 * none is attached or nothing could open.
 *
 * Every settings page is announced to [ActivityHost.foreignActivities]
 * first, like the pickers and the sign-in tab: the page covers the main
 * activity, and its stop is not a trip to the background, so the card's
 * refresh on resume lands on the unlocked screen. The exemption is the
 * same bounded one (one stop, within its window, the idle deadline still
 * running, screen-off still locking), and it ends at once when nothing
 * opened.
 */
class SystemAutofillSettingsIntents(
    private val application: Context,
    private val host: ActivityHost,
) : AutofillSettingsIntents {
    override fun autofillStatus(): AutofillServiceStatus {
        val manager = application.getSystemService(AutofillManager::class.java)
        val supported = runCatching { manager?.isAutofillSupported == true }.getOrDefault(false)
        val enabled = supported && runCatching { manager?.hasEnabledAutofillServices() == true }.getOrDefault(false)
        return AutofillServiceStatus(supported = supported, enabled = enabled)
    }

    override fun requestSetAutofillService(): Boolean {
        val activity = host.current() ?: return false
        return announced { openAutofillServiceSettings(activity) }
    }

    override fun openCredentialProviderSettings(): Boolean {
        val activity = host.current() ?: return false
        return announced {
            (
                Build.VERSION.SDK_INT >= Build.VERSION_CODES.UPSIDE_DOWN_CAKE &&
                    start(activity, Intent(CREDENTIAL_PROVIDER_SETTINGS))
                ) ||
                openAutofillServiceSettings(activity)
        }
    }

    override fun chromeChannels(): List<ChromeChannelStatus> =
        runCatching { ChromeAutofillHelper.inspectInstalledChrome(application) }.getOrDefault(emptyList())

    override fun openChromeAutofillSettings(packageName: String): Boolean {
        val activity = host.current() ?: return false
        val channel = packageName.trim()
        if (channel.isEmpty()) return false
        // The helper opens only Chrome channels whose signing certificate it verified.
        return announced {
            runCatching { ChromeAutofillHelper.openChromeAutofillSettings(activity, channel) }.getOrDefault(false)
        }
    }

    private fun openAutofillServiceSettings(activity: Context): Boolean =
        start(activity, setAutofillServiceIntent(activity.packageName)) ||
            start(activity, Intent(Settings.ACTION_SETTINGS))

    /**
     * Announces the settings page [open] starts over the main activity,
     * right before it starts, and ends the announcement when nothing opened.
     */
    private inline fun announced(open: () -> Boolean): Boolean {
        host.foreignActivities?.expectForeignActivity()
        val opened = open()
        if (!opened) host.foreignActivities?.stopExpectingForeignActivity()
        return opened
    }

    private fun start(context: Context, intent: Intent): Boolean = try {
        context.startActivity(intent)
        true
    } catch (_: ActivityNotFoundException) {
        false
    } catch (_: SecurityException) {
        false
    }

    companion object {
        /** Android 14's passkey and password provider settings. */
        const val CREDENTIAL_PROVIDER_SETTINGS = "android.settings.CREDENTIAL_PROVIDER"
    }
}

/** The system prompt that makes [packageName] the autofill service. */
internal fun setAutofillServiceIntent(packageName: String): Intent =
    Intent(Settings.ACTION_REQUEST_SET_AUTOFILL_SERVICE, "package:$packageName".toUri())

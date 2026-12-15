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
        return start(activity, setAutofillServiceIntent(activity.packageName)) ||
            start(activity, Intent(Settings.ACTION_SETTINGS))
    }

    override fun openCredentialProviderSettings(): Boolean {
        val activity = host.current() ?: return false
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.UPSIDE_DOWN_CAKE &&
            start(activity, Intent(CREDENTIAL_PROVIDER_SETTINGS))
        ) {
            return true
        }
        return requestSetAutofillService()
    }

    override fun chromeChannels(): List<ChromeChannelStatus> =
        runCatching { ChromeAutofillHelper.inspectInstalledChrome(application) }.getOrDefault(emptyList())

    override fun openChromeAutofillSettings(packageName: String): Boolean {
        val activity = host.current() ?: return false
        val channel = packageName.trim()
        if (channel.isEmpty()) return false
        // The helper opens only Chrome channels whose signing certificate it verified.
        return runCatching { ChromeAutofillHelper.openChromeAutofillSettings(activity, channel) }.getOrDefault(false)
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

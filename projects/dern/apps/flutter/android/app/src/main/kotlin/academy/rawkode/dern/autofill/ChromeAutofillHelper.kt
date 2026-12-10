package academy.rawkode.dern.autofill

import android.app.Activity
import android.content.ContentResolver
import android.content.Context
import android.content.Intent
import android.net.Uri

enum class ChromeThirdPartyMode {
    ENABLED,
    DISABLED,
    UNKNOWN,
}

data class ChromeChannelStatus(
    val packageName: String,
    val displayName: String,
    val mode: ChromeThirdPartyMode,
)

/**
 * Queries Chrome 135+'s third-party autofill ContentProvider and deep-links to
 * Chrome's Autofill Services settings page for verified Chrome channels only.
 */
object ChromeAutofillHelper {
    private data class ChannelDef(val packageName: String, val displayName: String)

    private val CHANNELS = listOf(
        ChannelDef("com.android.chrome", "Chrome"),
        ChannelDef("com.chrome.beta", "Chrome Beta"),
        ChannelDef("com.chrome.dev", "Chrome Dev"),
        ChannelDef("com.chrome.canary", "Chrome Canary"),
    )

    private const val CONTENT_PROVIDER_SUFFIX = ".AutofillThirdPartyModeContentProvider"
    private const val THIRD_PARTY_MODE_PATH = "autofill_third_party_mode"
    private const val THIRD_PARTY_MODE_COLUMN = "autofill_third_party_state"

    internal fun parseThirdPartyState(raw: Int?): ChromeThirdPartyMode = when (raw) {
        1 -> ChromeThirdPartyMode.ENABLED
        0 -> ChromeThirdPartyMode.DISABLED
        else -> ChromeThirdPartyMode.UNKNOWN
    }

    /**
     * Returns the third-party autofill state for every installed Chrome channel
     * whose APK signing certificate passes [TrustedBrowsers.isTrustedBrowser].
     */
    fun inspectInstalledChrome(context: Context): List<ChromeChannelStatus> =
        CHANNELS.mapNotNull { channel ->
            if (!TrustedBrowsers.isTrustedBrowser(context, channel.packageName)) {
                return@mapNotNull null
            }
            val uri = Uri.Builder()
                .scheme(ContentResolver.SCHEME_CONTENT)
                .authority(channel.packageName + CONTENT_PROVIDER_SUFFIX)
                .path(THIRD_PARTY_MODE_PATH)
                .build()
            val rawState = runCatching {
                context.contentResolver.query(
                    uri,
                    arrayOf(THIRD_PARTY_MODE_COLUMN),
                    null,
                    null,
                    null,
                )?.use { cursor ->
                    if (!cursor.moveToFirst()) return@use null
                    val col = cursor.getColumnIndex(THIRD_PARTY_MODE_COLUMN)
                    if (col == -1 || cursor.isNull(col)) return@use null
                    cursor.getInt(col)
                }
            }.getOrNull()
            ChromeChannelStatus(
                packageName = channel.packageName,
                displayName = channel.displayName,
                mode = parseThirdPartyState(rawState),
            )
        }

    /**
     * Opens Chrome's Autofill Services settings screen for [packageName] after
     * confirming it passes [TrustedBrowsers.isTrustedBrowser].
     */
    fun openChromeAutofillSettings(context: Context, packageName: String): Boolean {
        if (!TrustedBrowsers.isTrustedBrowser(context, packageName)) return false
        val intent = Intent(Intent.ACTION_APPLICATION_PREFERENCES).apply {
            addCategory(Intent.CATEGORY_DEFAULT)
            addCategory(Intent.CATEGORY_APP_BROWSER)
            addCategory(Intent.CATEGORY_PREFERENCE)
            setPackage(packageName)
            if (context !is Activity) {
                addFlags(Intent.FLAG_ACTIVITY_NEW_TASK)
            }
        }
        return runCatching {
            context.startActivity(intent)
            true
        }.getOrDefault(false)
    }
}

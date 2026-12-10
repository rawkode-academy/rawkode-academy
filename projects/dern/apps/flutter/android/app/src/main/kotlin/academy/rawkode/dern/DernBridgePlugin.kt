package academy.rawkode.dern

import android.content.Context
import android.content.Intent
import android.net.Uri
import android.os.Build
import android.os.Handler
import android.os.Looper
import android.provider.Settings
import android.view.autofill.AutofillManager
import androidx.annotation.RequiresApi
import androidx.browser.customtabs.CustomTabsClient
import androidx.browser.customtabs.CustomTabsIntent
import androidx.fragment.app.FragmentActivity
import io.flutter.plugin.common.MethodCall
import io.flutter.plugin.common.MethodChannel
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.cancel
import kotlinx.coroutines.launch
import java.io.File
import java.util.concurrent.atomic.AtomicBoolean

internal interface DernNativeDispatcher {
    suspend fun dispatch(call: MethodCall): Any?
}

internal class DernSessionExpiredException(
    message: String,
    cause: Throwable? = null,
) : Exception(message, cause)

internal class DernBridgeFailedException(
    message: String,
    cause: Throwable? = null,
) : Exception(message, cause)

/**
 * Platform MethodChannel handler for `academy.rawkode.dern/bridge`.
 *
 * Provides:
 * - Shared [AndroidKeystoreWrapper] + StrongBox AES-256-GCM device key wrapping
 *   gated by [androidx.biometric.BiometricPrompt.CryptoObject].
 * - Shared [DernClipboard] sensitive copies (`ClipDescription.EXTRA_IS_SENSITIVE`)
 *   with automatic wipe and on-lock wipe.
 * - Android Autofill / Passkey provider status and settings prompt.
 * - Chrome Custom Tabs sign-in URL launching + [OAuthKeepAliveService] for ATProto OAuth flows.
 * - Compile-time typed dispatch into `academy.rawkode.dern.core.DernClient`
 *   via [DernNativeDispatcher] (`src/uniffi/kotlin` when bundled, or
 *   `src/stub/kotlin` otherwise).
 */
class DernBridgePlugin(
    private val activity: FragmentActivity,
) : MethodChannel.MethodCallHandler {

    private val scope = CoroutineScope(SupervisorJob() + Dispatchers.Main.immediate)
    private val handler = Handler(Looper.getMainLooper())
    private val dataDir = keyringDir(activity)
    private val keystore = AndroidKeystoreWrapper(activity, dataDir)
    private var channel: MethodChannel? = null
    private val dispatcher: DernNativeDispatcher by lazy {
        createNativeDispatcher(
            activity = activity,
            dataDir = dataDir,
            keystore = keystore,
            openUrl = ::openSignInUrl,
            onSignInEnded = ::notifySignInFinished,
            onLock = ::clearSensitiveClipboardNow,
        )
    }

    fun attachChannel(channel: MethodChannel) {
        this.channel = channel
    }

    override fun onMethodCall(call: MethodCall, result: MethodChannel.Result) {
        val replied = AtomicBoolean(false)
        fun replySuccess(value: Any?) {
            if (replied.compareAndSet(false, true)) {
                result.success(value)
            }
        }
        fun replyError(code: String, message: String?, details: Any?) {
            if (replied.compareAndSet(false, true)) {
                result.error(code, message, details)
            }
        }

        when (call.method) {
            "copyToClipboard" -> {
                val text = call.argument<String>("text") ?: ""
                val sensitive = call.argument<Boolean>("sensitive") ?: false
                val ttlSecs = (call.argument<Number>("ttlSeconds")?.toLong() ?: 60L).coerceAtLeast(5L)
                DernClipboard.copy(
                    context = activity,
                    value = text,
                    sensitive = sensitive,
                    label = "Dern",
                    ttlMs = ttlSecs * 1000L,
                )
                replySuccess(null)
            }
            "clearClipboard" -> {
                clearSensitiveClipboardNow()
                replySuccess(null)
            }
            "autofillStatus" -> {
                val am = activity.getSystemService(AutofillManager::class.java)
                val supported = runCatching { am?.isAutofillSupported == true }.getOrDefault(false)
                val enabled = runCatching {
                    supported && am?.hasEnabledAutofillServices() == true
                }.getOrDefault(false)
                replySuccess(
                    mapOf(
                        "supported" to supported,
                        "enabled" to enabled,
                    ),
                )
            }
            "requestSetAutofillService" -> {
                replySuccess(requestSetAutofillService())
            }
            "requestOpenCredentialProviderSettings" -> {
                replySuccess(requestOpenCredentialProviderSettings())
            }
            "chromeAutofillStatus" -> {
                val channels = academy.rawkode.dern.autofill.ChromeAutofillHelper.inspectInstalledChrome(activity).map { ch ->
                    mapOf(
                        "packageName" to ch.packageName,
                        "displayName" to ch.displayName,
                        "mode" to ch.mode.name.lowercase(),
                    )
                }
                replySuccess(channels)
            }
            "openChromeAutofillSettings" -> {
                val pkg = call.argument<String>("packageName")?.trim()
                val opened = !pkg.isNullOrBlank() &&
                    !activity.isFinishing &&
                    !activity.isDestroyed &&
                    academy.rawkode.dern.autofill.ChromeAutofillHelper.openChromeAutofillSettings(activity, pkg)
                replySuccess(opened)
            }
            "getDynamicColorPalette" -> {
                replySuccess(readDynamicColorPalette())
            }
            "loadAppearancePrefs" -> {
                replySuccess(loadAppearancePrefs())
            }
            "saveAppearancePrefs" -> {
                saveAppearancePrefs(
                    themePreset = call.argument<String>("themePreset"),
                    darkFlavor = call.argument<String>("darkFlavor"),
                    themeMode = call.argument<String>("themeMode"),
                )
                replySuccess(null)
            }
            "openSignInUrl" -> {
                val url = (call.argument<String>("url") ?: "").trim()
                val parsed = runCatching { Uri.parse(url) }.getOrNull()
                if (url.isEmpty() || parsed == null || !parsed.scheme.equals("https", ignoreCase = true)) {
                    replyError("DERN_ERROR", "Sign-in URL must use https://.", null)
                } else {
                    openSignInUrl(url)
                    replySuccess(null)
                }
            }
            else -> {
                scope.launch {
                    try {
                        val value = dispatcher.dispatch(call)
                        replySuccess(value)
                    } catch (e: UnsupportedOperationException) {
                        replyError("UNIMPLEMENTED", e.message ?: "Method not implemented", null)
                    } catch (e: DernSessionExpiredException) {
                        replyError("SESSION_EXPIRED", e.message ?: "Session expired", null)
                    } catch (e: DernBridgeFailedException) {
                        val msg = e.message ?: "Operation failed"
                        val code = if (msg.contains("session expired", ignoreCase = true)) {
                            "SESSION_EXPIRED"
                        } else {
                            "DERN_ERROR"
                        }
                        replyError(code, msg, null)
                    } catch (e: Exception) {
                        val msg = e.message ?: e.javaClass.simpleName
                        val code = if (
                            e.javaClass.name == "academy.rawkode.dern.core.DernException\$SessionExpired" ||
                            msg.contains("session expired", ignoreCase = true)
                        ) {
                            "SESSION_EXPIRED"
                        } else {
                            "DERN_ERROR"
                        }
                        replyError(code, msg, null)
                    }
                }
            }
        }
    }

    private fun readDynamicColorPalette(): Map<String, Any>? {
        if (Build.VERSION.SDK_INT < Build.VERSION_CODES.S) return null
        return runCatching { readDynamicColorPaletteApi31() }.getOrNull()
    }

    @RequiresApi(Build.VERSION_CODES.S)
    private fun readDynamicColorPaletteApi31(): Map<String, Any> {
        fun resolveGroup(ids: List<Pair<String, Int>>): Map<String, Int> =
            ids.associate { (tone, resId) ->
                tone to activity.resources.getColor(resId, activity.theme)
            }

        return mapOf(
            "accent1" to resolveGroup(
                listOf(
                    "0" to android.R.color.system_accent1_0,
                    "10" to android.R.color.system_accent1_10,
                    "50" to android.R.color.system_accent1_50,
                    "100" to android.R.color.system_accent1_100,
                    "200" to android.R.color.system_accent1_200,
                    "300" to android.R.color.system_accent1_300,
                    "400" to android.R.color.system_accent1_400,
                    "500" to android.R.color.system_accent1_500,
                    "600" to android.R.color.system_accent1_600,
                    "700" to android.R.color.system_accent1_700,
                    "800" to android.R.color.system_accent1_800,
                    "900" to android.R.color.system_accent1_900,
                    "1000" to android.R.color.system_accent1_1000,
                ),
            ),
            "accent2" to resolveGroup(
                listOf(
                    "0" to android.R.color.system_accent2_0,
                    "10" to android.R.color.system_accent2_10,
                    "50" to android.R.color.system_accent2_50,
                    "100" to android.R.color.system_accent2_100,
                    "200" to android.R.color.system_accent2_200,
                    "300" to android.R.color.system_accent2_300,
                    "400" to android.R.color.system_accent2_400,
                    "500" to android.R.color.system_accent2_500,
                    "600" to android.R.color.system_accent2_600,
                    "700" to android.R.color.system_accent2_700,
                    "800" to android.R.color.system_accent2_800,
                    "900" to android.R.color.system_accent2_900,
                    "1000" to android.R.color.system_accent2_1000,
                ),
            ),
            "accent3" to resolveGroup(
                listOf(
                    "0" to android.R.color.system_accent3_0,
                    "10" to android.R.color.system_accent3_10,
                    "50" to android.R.color.system_accent3_50,
                    "100" to android.R.color.system_accent3_100,
                    "200" to android.R.color.system_accent3_200,
                    "300" to android.R.color.system_accent3_300,
                    "400" to android.R.color.system_accent3_400,
                    "500" to android.R.color.system_accent3_500,
                    "600" to android.R.color.system_accent3_600,
                    "700" to android.R.color.system_accent3_700,
                    "800" to android.R.color.system_accent3_800,
                    "900" to android.R.color.system_accent3_900,
                    "1000" to android.R.color.system_accent3_1000,
                ),
            ),
            "neutral1" to resolveGroup(
                listOf(
                    "0" to android.R.color.system_neutral1_0,
                    "10" to android.R.color.system_neutral1_10,
                    "50" to android.R.color.system_neutral1_50,
                    "100" to android.R.color.system_neutral1_100,
                    "200" to android.R.color.system_neutral1_200,
                    "300" to android.R.color.system_neutral1_300,
                    "400" to android.R.color.system_neutral1_400,
                    "500" to android.R.color.system_neutral1_500,
                    "600" to android.R.color.system_neutral1_600,
                    "700" to android.R.color.system_neutral1_700,
                    "800" to android.R.color.system_neutral1_800,
                    "900" to android.R.color.system_neutral1_900,
                    "1000" to android.R.color.system_neutral1_1000,
                ),
            ),
            "neutral2" to resolveGroup(
                listOf(
                    "0" to android.R.color.system_neutral2_0,
                    "10" to android.R.color.system_neutral2_10,
                    "50" to android.R.color.system_neutral2_50,
                    "100" to android.R.color.system_neutral2_100,
                    "200" to android.R.color.system_neutral2_200,
                    "300" to android.R.color.system_neutral2_300,
                    "400" to android.R.color.system_neutral2_400,
                    "500" to android.R.color.system_neutral2_500,
                    "600" to android.R.color.system_neutral2_600,
                    "700" to android.R.color.system_neutral2_700,
                    "800" to android.R.color.system_neutral2_800,
                    "900" to android.R.color.system_neutral2_900,
                    "1000" to android.R.color.system_neutral2_1000,
                ),
            ),
        )
    }

    private fun loadAppearancePrefs(): Map<String, String>? {
        val prefs = activity.getSharedPreferences(APPEARANCE_PREFS_NAME, Context.MODE_PRIVATE)
        val out = LinkedHashMap<String, String>(3)
        prefs.getString("themePreset", null)?.let { out["themePreset"] = it }
        prefs.getString("darkFlavor", null)?.let { out["darkFlavor"] = it }
        prefs.getString("themeMode", null)?.let { out["themeMode"] = it }
        return if (out.isEmpty()) null else out
    }

    private fun saveAppearancePrefs(
        themePreset: String?,
        darkFlavor: String?,
        themeMode: String?,
    ) {
        val editor = activity.getSharedPreferences(APPEARANCE_PREFS_NAME, Context.MODE_PRIVATE).edit()
        if (themePreset != null) editor.putString("themePreset", themePreset) else editor.remove("themePreset")
        if (darkFlavor != null) editor.putString("darkFlavor", darkFlavor) else editor.remove("darkFlavor")
        if (themeMode != null) editor.putString("themeMode", themeMode) else editor.remove("themeMode")
        editor.apply()
    }

    private fun requestSetAutofillService(): Boolean {
        if (activity.isFinishing || activity.isDestroyed) return false
        val intent = Intent(
            Settings.ACTION_REQUEST_SET_AUTOFILL_SERVICE,
            Uri.parse("package:${activity.packageName}"),
        )
        return runCatching {
            activity.startActivity(intent)
            true
        }.recoverCatching {
            activity.startActivity(Intent(Settings.ACTION_SETTINGS))
            true
        }.getOrDefault(false)
    }

    private fun requestOpenCredentialProviderSettings(): Boolean {
        if (activity.isFinishing || activity.isDestroyed) return false
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.UPSIDE_DOWN_CAKE) {
            val opened = runCatching {
                activity.startActivity(Intent("android.settings.CREDENTIAL_PROVIDER"))
                true
            }.getOrDefault(false)
            if (opened) return true
        }
        return requestSetAutofillService()
    }

    internal fun openSignInUrl(url: String) {
        val uri = runCatching { Uri.parse(url) }.getOrNull() ?: return
        if (!uri.scheme.equals("https", ignoreCase = true)) return
        OAuthKeepAliveService.start(activity.applicationContext)
        handler.post {
            channel?.invokeMethod("onSignInPending", mapOf("url" to url))
            if (activity.isFinishing || activity.isDestroyed) return@post
            val customTabPkg = runCatching { CustomTabsClient.getPackageName(activity, null) }.getOrNull()
            val launchedWithPkg = if (!customTabPkg.isNullOrBlank()) {
                runCatching {
                    val customTabsIntent = CustomTabsIntent.Builder()
                        .setShowTitle(true)
                        .setShareState(CustomTabsIntent.SHARE_STATE_ON)
                        .build()
                    customTabsIntent.intent.setPackage(customTabPkg)
                    customTabsIntent.launchUrl(activity, uri)
                    true
                }.getOrDefault(false)
            } else {
                false
            }
            if (!launchedWithPkg) {
                runCatching {
                    CustomTabsIntent.Builder()
                        .setShowTitle(true)
                        .setShareState(CustomTabsIntent.SHARE_STATE_ON)
                        .build()
                        .launchUrl(activity, uri)
                }.recoverCatching {
                    activity.startActivity(Intent(Intent.ACTION_VIEW, uri))
                }
            }
        }
    }

    private fun notifySignInFinished() {
        OAuthKeepAliveService.stop(activity.applicationContext)
        handler.post {
            channel?.invokeMethod("onSignInFinished", null)
        }
    }

    private fun clearSensitiveClipboardNow() {
        DernClipboard.clearIfSensitive(activity)
    }

    fun onResume() {
        DernClipboard.clearIfExpired(activity)
    }

    fun clearClipboardIfExpired() {
        DernClipboard.clearIfExpired(activity)
    }

    fun dispose() {
        OAuthKeepAliveService.forceStop(activity.applicationContext)
        channel = null
        scope.cancel()
    }

    companion object {
        const val CHANNEL_NAME = "academy.rawkode.dern/bridge"
        private const val APPEARANCE_PREFS_NAME = "dern_appearance_prefs"
    }
}

package academy.rawkode.dern

import android.content.Intent
import android.net.Uri
import android.os.Build
import android.os.Handler
import android.os.Looper
import android.provider.Settings
import android.view.autofill.AutofillManager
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
 * - Chrome Custom Tabs sign-in URL launching for ATProto OAuth flows.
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
    private val dispatcher: DernNativeDispatcher by lazy {
        createNativeDispatcher(
            activity = activity,
            dataDir = dataDir,
            keystore = keystore,
            openUrl = ::openSignInUrl,
            onLock = ::clearSensitiveClipboardNow,
        )
    }

    override fun onMethodCall(call: MethodCall, result: MethodChannel.Result) {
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
                result.success(null)
            }
            "clearClipboard" -> {
                clearSensitiveClipboardNow()
                result.success(null)
            }
            "autofillStatus" -> {
                val am = activity.getSystemService(AutofillManager::class.java)
                val supported = runCatching { am?.isAutofillSupported == true }.getOrDefault(false)
                val enabled = runCatching {
                    supported && am?.hasEnabledAutofillServices() == true
                }.getOrDefault(false)
                result.success(
                    mapOf(
                        "supported" to supported,
                        "enabled" to enabled,
                    ),
                )
            }
            "requestSetAutofillService" -> {
                result.success(requestSetAutofillService())
            }
            "requestOpenCredentialProviderSettings" -> {
                result.success(requestOpenCredentialProviderSettings())
            }
            else -> {
                scope.launch {
                    try {
                        val value = dispatcher.dispatch(call)
                        result.success(value)
                    } catch (e: UnsupportedOperationException) {
                        result.error("UNIMPLEMENTED", e.message ?: "Method not implemented", null)
                    } catch (e: DernSessionExpiredException) {
                        result.error("SESSION_EXPIRED", e.message ?: "Session expired", null)
                    } catch (e: DernBridgeFailedException) {
                        val msg = e.message ?: "Operation failed"
                        val code = if (msg.contains("session expired", ignoreCase = true)) {
                            "SESSION_EXPIRED"
                        } else {
                            "DERN_ERROR"
                        }
                        result.error(code, msg, null)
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
                        result.error(code, msg, null)
                    }
                }
            }
        }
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
        handler.post {
            if (activity.isFinishing || activity.isDestroyed) return@post
            runCatching {
                CustomTabsIntent.Builder().build().launchUrl(activity, uri)
            }.recoverCatching {
                activity.startActivity(Intent(Intent.ACTION_VIEW, uri))
            }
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
        scope.cancel()
    }

    companion object {
        const val CHANNEL_NAME = "academy.rawkode.dern/bridge"
    }
}

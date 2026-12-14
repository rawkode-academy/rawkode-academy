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
import android.app.Activity
import android.provider.ContactsContract
import android.provider.OpenableColumns
import androidx.activity.result.ActivityResultLauncher
import androidx.activity.result.contract.ActivityResultContracts
import java.io.ByteArrayOutputStream
import java.util.concurrent.atomic.AtomicBoolean

internal interface DernNativeDispatcher {
    suspend fun dispatch(call: MethodCall): Any?
}

internal class DernSessionExpiredException(
    message: String,
    cause: Throwable? = null,
) : Exception(message, cause)

internal class PasskeyOperationException(val description: String) : Exception()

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
    private val pickerLock = Any()
    private var pendingFileResult: MethodChannel.Result? = null
    private var pendingContactResult: MethodChannel.Result? = null
    private val filePickerLauncher: ActivityResultLauncher<Intent> =
        activity.activityResultRegistry.register(
            "dern_import_file_picker",
            ActivityResultContracts.StartActivityForResult(),
        ) { res ->
            val pending = synchronized(pickerLock) {
                pendingFileResult.also { pendingFileResult = null }
            } ?: return@register
            val uri = res.data?.data
            if (res.resultCode != Activity.RESULT_OK || uri == null) {
                pending.success(null)
                return@register
            }
            scope.launch(kotlinx.coroutines.Dispatchers.IO) {
                try {
                    val payload = readPickedImportFile(uri)
                    handler.post { pending.success(payload) }
                } catch (e: Throwable) {
                    handler.post {
                        pending.error("DERN_FILE_PICK_ERROR", e.message ?: "Failed to read picked file.", null)
                    }
                }
            }
        }
    private val contactPickerLauncher: ActivityResultLauncher<Intent> =
        activity.activityResultRegistry.register(
            "dern_contact_picker",
            ActivityResultContracts.StartActivityForResult(),
        ) { res ->
            val pending = synchronized(pickerLock) {
                pendingContactResult.also { pendingContactResult = null }
            } ?: return@register
            val uri = res.data?.data
            if (res.resultCode != Activity.RESULT_OK || uri == null) {
                pending.success(null)
                return@register
            }
            scope.launch(kotlinx.coroutines.Dispatchers.IO) {
                try {
                    val payload = readPickedContact(uri)
                    handler.post { pending.success(payload) }
                } catch (e: Throwable) {
                    handler.post {
                        pending.error("DERN_CONTACT_PICK_ERROR", e.message ?: "Failed to read selected contact.", null)
                    }
                }
            }
        }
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
        scope.launch {
            (activity.application as DernApplication).runtime.syncChanges.collect {
                channel.invokeMethod("onVaultSync", null)
            }
        }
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
            "localDeviceName" -> {
                val configured = runCatching {
                    Settings.Global.getString(activity.contentResolver, Settings.Global.DEVICE_NAME)
                }.getOrNull()
                replySuccess(configured?.trim()?.takeIf { it.isNotEmpty() } ?: Build.MODEL)
            }
            "setScreenshotsAllowed" -> {
                val app = activity.application as DernApplication
                app.allowScreenCapture(call.argument<Boolean>("allowed") == true)
                replySuccess(app.screenshotsAllowed)
            }
            "autofillStatus" -> {
                val am = activity.getSystemService(AutofillManager::class.java)
                val supported = runCatching { am?.isAutofillSupported == true }.getOrDefault(false)
                val enabled = runCatching {
                    supported && am?.hasEnabledAutofillServices() == true
                }.getOrDefault(false)
                replySuccess(
                    mapOf(
                        "screenshotsAllowed" to (activity.application as DernApplication).screenshotsAllowed,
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
                    showWebsiteIconsOptIn = call.argument<Boolean>("showWebsiteIconsOptIn"),
                )
                replySuccess(null)
            }
            "loadGeneratorPrefs" -> {
                replySuccess(loadGeneratorPrefs())
            }
            "saveGeneratorPrefs" -> {
                saveGeneratorPrefs(call.argument<String>("json"))
                replySuccess(null)
            }
            "loadContactCardPrefs" -> {
                replySuccess(loadContactCardPrefs())
            }
            "saveContactCardPrefs" -> {
                saveContactCardPrefs(call.argument<String>("json"))
                replySuccess(null)
            }
            "pickImportFile" -> {
                launchImportFilePicker(result)
            }
            "pickSystemContact" -> {
                launchContactPicker(result)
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
                    } catch (_: LinkageError) {
                        // Native loading failures are Errors and bypass the Exception handler.
                        replyError("NATIVE_UNAVAILABLE", "Dern could not load its native library. Check for an app update.", null)
                    } catch (e: UnsupportedOperationException) {
                        replyError("UNIMPLEMENTED", e.message ?: "Method not implemented", null)
                    } catch (e: DernSessionExpiredException) {
                        replyError("SESSION_EXPIRED", e.message ?: "Session expired", null)
                    } catch (e: PasskeyOperationException) {
                        replyError("PASSKEY_FAILED", e.description, null)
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
        val out = LinkedHashMap<String, String>(4)
        prefs.getString("themePreset", null)?.let { out["themePreset"] = it }
        prefs.getString("darkFlavor", null)?.let { out["darkFlavor"] = it }
        prefs.getString("themeMode", null)?.let { out["themeMode"] = it }
        // Only the explicit opt-in key counts. Older builds stored
        // "showWebsiteIcons" = true alongside every appearance change, so that
        // legacy value is not evidence the user ever chose to send domains out.
        if (prefs.contains(SHOW_WEBSITE_ICONS_OPT_IN_KEY)) {
            out["showWebsiteIconsOptIn"] = prefs.getBoolean(SHOW_WEBSITE_ICONS_OPT_IN_KEY, false).toString()
        }
        return if (out.isEmpty()) null else out
    }

    private fun saveAppearancePrefs(
        themePreset: String?,
        darkFlavor: String?,
        themeMode: String?,
        showWebsiteIconsOptIn: Boolean?,
    ) {
        val editor = activity.getSharedPreferences(APPEARANCE_PREFS_NAME, Context.MODE_PRIVATE).edit()
        if (themePreset != null) editor.putString("themePreset", themePreset) else editor.remove("themePreset")
        if (darkFlavor != null) editor.putString("darkFlavor", darkFlavor) else editor.remove("darkFlavor")
        if (themeMode != null) editor.putString("themeMode", themeMode) else editor.remove("themeMode")
        editor.remove(LEGACY_SHOW_WEBSITE_ICONS_KEY)
        if (showWebsiteIconsOptIn != null) {
            editor.putBoolean(SHOW_WEBSITE_ICONS_OPT_IN_KEY, showWebsiteIconsOptIn)
        }
        editor.apply()
    }

    private fun loadGeneratorPrefs(): String? {
        val prefs = activity.getSharedPreferences(APPEARANCE_PREFS_NAME, Context.MODE_PRIVATE)
        return prefs.getString("generatorPrefsJson", null)
    }

    private fun saveGeneratorPrefs(json: String?) {
        val editor = activity.getSharedPreferences(APPEARANCE_PREFS_NAME, Context.MODE_PRIVATE).edit()
        if (json.isNullOrBlank()) editor.remove("generatorPrefsJson") else editor.putString("generatorPrefsJson", json)
        editor.apply()
    }

    private fun loadContactCardPrefs(): String? {
        val prefs = activity.getSharedPreferences(APPEARANCE_PREFS_NAME, Context.MODE_PRIVATE)
        return prefs.getString("contactCardPrefsJson", null)
    }

    private fun saveContactCardPrefs(json: String?) {
        val editor = activity.getSharedPreferences(APPEARANCE_PREFS_NAME, Context.MODE_PRIVATE).edit()
        if (json.isNullOrBlank()) editor.remove("contactCardPrefsJson") else editor.putString("contactCardPrefsJson", json)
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

    private fun launchImportFilePicker(result: MethodChannel.Result) {
        if (activity.isFinishing || activity.isDestroyed) {
            result.success(null)
            return
        }
        synchronized(pickerLock) {
            if (pendingFileResult != null) {
                result.error("DERN_PICKER_BUSY", "A file picker dialog is already open.", null)
                return
            }
            pendingFileResult = result
        }
        handler.post {
            val intent = Intent(Intent.ACTION_OPEN_DOCUMENT).apply {
                addCategory(Intent.CATEGORY_OPENABLE)
                type = "*/*"
            }
            runCatching {
                filePickerLauncher.launch(intent)
            }.onFailure { err ->
                val pending = synchronized(pickerLock) {
                    pendingFileResult.also { pendingFileResult = null }
                }
                pending?.error("DERN_FILE_PICK_ERROR", err.message ?: "Unable to open file picker.", null)
            }
        }
    }

    private fun launchContactPicker(result: MethodChannel.Result) {
        if (activity.isFinishing || activity.isDestroyed) {
            result.success(null)
            return
        }
        synchronized(pickerLock) {
            if (pendingContactResult != null) {
                result.error("DERN_PICKER_BUSY", "A contact picker dialog is already open.", null)
                return
            }
            pendingContactResult = result
        }
        handler.post {
            val intent = Intent(Intent.ACTION_PICK, ContactsContract.Contacts.CONTENT_URI)
            runCatching {
                contactPickerLauncher.launch(intent)
            }.onFailure { err ->
                val pending = synchronized(pickerLock) {
                    pendingContactResult.also { pendingContactResult = null }
                }
                pending?.error("DERN_CONTACT_PICK_ERROR", err.message ?: "Unable to open contact picker.", null)
            }
        }
    }

    private fun readPickedImportFile(uri: Uri): Map<String, Any> {
        var filename = uri.lastPathSegment ?: "import.bin"
        activity.contentResolver.query(
            uri,
            arrayOf(OpenableColumns.DISPLAY_NAME),
            null,
            null,
            null,
        )?.use { cursor ->
            if (cursor.moveToFirst()) {
                val idx = cursor.getColumnIndex(OpenableColumns.DISPLAY_NAME)
                if (idx >= 0) {
                    val resolved = cursor.getString(idx)
                    if (!resolved.isNullOrBlank()) {
                        filename = resolved
                    }
                }
            }
        }
        val maxBytes = 50 * 1024 * 1024
        val out = ByteArrayOutputStream()
        activity.contentResolver.openInputStream(uri)?.use { stream ->
            val buf = ByteArray(16 * 1024)
            while (true) {
                val n = stream.read(buf)
                if (n < 0) break
                if (out.size() + n > maxBytes) {
                    throw IllegalStateException("Import file exceeds 50 MB limit.")
                }
                out.write(buf, 0, n)
            }
        } ?: throw IllegalStateException("Unable to open selected file.")

        return mapOf(
            "filename" to filename,
            "bytes" to out.toByteArray(),
        )
    }

    private fun readPickedContact(uri: Uri): Map<String, Any?> {
        var displayName: String? = null
        var lookupKey: String? = null
        var givenName: String? = null
        var familyName: String? = null
        var company: String? = null
        var jobTitle: String? = null
        var street: String? = null
        var city: String? = null
        var state: String? = null
        var postalCode: String? = null
        var country: String? = null
        var website: String? = null
        var note: String? = null
        val emails = mutableListOf<String>()
        val phones = mutableListOf<String>()

        activity.contentResolver.query(
            uri,
            arrayOf(
                ContactsContract.Contacts.DISPLAY_NAME_PRIMARY,
                ContactsContract.Contacts.LOOKUP_KEY,
            ),
            null,
            null,
            null,
        )?.use { cursor ->
            if (cursor.moveToFirst()) {
                val nameIdx = cursor.getColumnIndex(ContactsContract.Contacts.DISPLAY_NAME_PRIMARY)
                if (nameIdx >= 0) {
                    displayName = cursor.getString(nameIdx)?.trim()?.takeIf { it.isNotEmpty() }
                }
                val keyIdx = cursor.getColumnIndex(ContactsContract.Contacts.LOOKUP_KEY)
                if (keyIdx >= 0) {
                    lookupKey = cursor.getString(keyIdx)?.trim()?.takeIf { it.isNotEmpty() }
                }
            }
        }

        runCatching {
            val entityUri = Uri.withAppendedPath(uri, ContactsContract.Contacts.Entity.CONTENT_DIRECTORY)
            val cols = arrayOf(
                ContactsContract.Contacts.Entity.MIMETYPE,
                ContactsContract.Contacts.Entity.DATA1,
                ContactsContract.Contacts.Entity.DATA2,
                ContactsContract.Contacts.Entity.DATA3,
                ContactsContract.Contacts.Entity.DATA4,
                ContactsContract.Contacts.Entity.DATA7,
                ContactsContract.Contacts.Entity.DATA8,
                ContactsContract.Contacts.Entity.DATA9,
                ContactsContract.Contacts.Entity.DATA10,
            )
            activity.contentResolver.query(entityUri, cols, null, null, null)?.use { c ->
                val mimeIdx = c.getColumnIndex(ContactsContract.Contacts.Entity.MIMETYPE)
                val d1Idx = c.getColumnIndex(ContactsContract.Contacts.Entity.DATA1)
                val d2Idx = c.getColumnIndex(ContactsContract.Contacts.Entity.DATA2)
                val d3Idx = c.getColumnIndex(ContactsContract.Contacts.Entity.DATA3)
                val d4Idx = c.getColumnIndex(ContactsContract.Contacts.Entity.DATA4)
                val d7Idx = c.getColumnIndex(ContactsContract.Contacts.Entity.DATA7)
                val d8Idx = c.getColumnIndex(ContactsContract.Contacts.Entity.DATA8)
                val d9Idx = c.getColumnIndex(ContactsContract.Contacts.Entity.DATA9)
                val d10Idx = c.getColumnIndex(ContactsContract.Contacts.Entity.DATA10)
                while (c.moveToNext()) {
                    val mime = if (mimeIdx >= 0) c.getString(mimeIdx) else null
                    val d1 = if (d1Idx >= 0) c.getString(d1Idx)?.trim()?.takeIf { it.isNotEmpty() } else null
                    when (mime) {
                        ContactsContract.CommonDataKinds.StructuredName.CONTENT_ITEM_TYPE -> {
                            val d2 = if (d2Idx >= 0) c.getString(d2Idx)?.trim()?.takeIf { it.isNotEmpty() } else null
                            val d3 = if (d3Idx >= 0) c.getString(d3Idx)?.trim()?.takeIf { it.isNotEmpty() } else null
                            if (givenName == null) givenName = d2
                            if (familyName == null) familyName = d3
                            if (displayName == null) displayName = d1
                        }
                        ContactsContract.CommonDataKinds.Email.CONTENT_ITEM_TYPE -> {
                            if (d1 != null && !emails.contains(d1)) emails.add(d1)
                        }
                        ContactsContract.CommonDataKinds.Phone.CONTENT_ITEM_TYPE -> {
                            if (d1 != null && !phones.contains(d1)) phones.add(d1)
                        }
                        ContactsContract.CommonDataKinds.Organization.CONTENT_ITEM_TYPE -> {
                            val d4 = if (d4Idx >= 0) c.getString(d4Idx)?.trim()?.takeIf { it.isNotEmpty() } else null
                            if (company == null) company = d1
                            if (jobTitle == null) jobTitle = d4
                        }
                        ContactsContract.CommonDataKinds.StructuredPostal.CONTENT_ITEM_TYPE -> {
                            val d4 = if (d4Idx >= 0) c.getString(d4Idx)?.trim()?.takeIf { it.isNotEmpty() } else null
                            val d7 = if (d7Idx >= 0) c.getString(d7Idx)?.trim()?.takeIf { it.isNotEmpty() } else null
                            val d8 = if (d8Idx >= 0) c.getString(d8Idx)?.trim()?.takeIf { it.isNotEmpty() } else null
                            val d9 = if (d9Idx >= 0) c.getString(d9Idx)?.trim()?.takeIf { it.isNotEmpty() } else null
                            val d10 = if (d10Idx >= 0) c.getString(d10Idx)?.trim()?.takeIf { it.isNotEmpty() } else null
                            if (street == null) street = d4 ?: d1
                            if (city == null) city = d7
                            if (state == null) state = d8
                            if (postalCode == null) postalCode = d9
                            if (country == null) country = d10
                        }
                        ContactsContract.CommonDataKinds.Website.CONTENT_ITEM_TYPE -> {
                            if (website == null) website = d1
                        }
                        ContactsContract.CommonDataKinds.Note.CONTENT_ITEM_TYPE -> {
                            if (note == null) note = d1
                        }
                    }
                }
            }
        }

        return mapOf(
            "contactUri" to uri.toString(),
            "lookupKey" to lookupKey,
            "displayName" to (displayName ?: emails.firstOrNull() ?: phones.firstOrNull() ?: "My Contact Card"),
            "givenName" to givenName,
            "familyName" to familyName,
            "emails" to emails,
            "phones" to phones,
            "company" to company,
            "jobTitle" to jobTitle,
            "street" to street,
            "city" to city,
            "state" to state,
            "postalCode" to postalCode,
            "country" to country,
            "website" to website,
            "note" to note,
        )
    }

    fun onResume() {
        DernClipboard.clearIfExpired(activity)
    }

    fun clearClipboardIfExpired() {
        DernClipboard.clearIfExpired(activity)
    }

    fun dispose() {
        runCatching { filePickerLauncher.unregister() }
        runCatching { contactPickerLauncher.unregister() }
        synchronized(pickerLock) {
            pendingFileResult?.success(null)
            pendingFileResult = null
            pendingContactResult?.success(null)
            pendingContactResult = null
        }
        OAuthKeepAliveService.forceStop(activity.applicationContext)
        channel = null
        scope.cancel()
    }

    companion object {
        const val CHANNEL_NAME = "academy.rawkode.dern/bridge"
        private const val APPEARANCE_PREFS_NAME = "dern_appearance_prefs"
        private const val SHOW_WEBSITE_ICONS_OPT_IN_KEY = "showWebsiteIconsOptIn"
        private const val LEGACY_SHOW_WEBSITE_ICONS_KEY = "showWebsiteIcons"
    }
}

package academy.rawkode.sough

import android.app.Activity
import android.content.Context
import android.content.Intent
import android.net.Uri
import android.os.Build
import android.os.Handler
import android.os.Looper
import android.provider.OpenableColumns
import androidx.activity.result.ActivityResultLauncher
import androidx.activity.result.contract.ActivityResultContracts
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
import kotlinx.coroutines.withContext
import java.io.ByteArrayOutputStream
import java.util.concurrent.atomic.AtomicBoolean

/**
 * Platform MethodChannel handler for `academy.rawkode.sough/bridge`.
 *
 * Handles Material You API 31+ tonal palette extraction, appearance preference persistence,
 * OPML file picking/saving, Chrome Custom Tabs for ATProto OAuth + external article links,
 * playback control delegation to [SoughMediaControllerBridge], and UniFFI Rust calls.
 */
class SoughBridgePlugin(
    private val activity: FragmentActivity,
) : MethodChannel.MethodCallHandler {

    private val scope = CoroutineScope(SupervisorJob() + Dispatchers.Main.immediate)
    private val handler = Handler(Looper.getMainLooper())
    private val app: SoughApplication
        get() = activity.application as SoughApplication

    private var channel: MethodChannel? = null
    private val pickerLock = Any()
    private var pendingFileResult: MethodChannel.Result? = null
    private var pendingSaveResult: MethodChannel.Result? = null
    private var pendingSaveContent: String? = null

    internal val mediaBridge: SoughMediaControllerBridge by lazy {
        SoughMediaControllerBridge(
            context = activity.applicationContext,
            runtime = app.runtime,
            scope = scope,
        )
    }

    private val openOpmlLauncher: ActivityResultLauncher<Intent> =
        activity.activityResultRegistry.register(
            "sough_open_opml_picker",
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
            scope.launch(Dispatchers.IO) {
                try {
                    val payload = readPickedOpmlFile(uri)
                    handler.post { pending.success(payload) }
                } catch (e: Throwable) {
                    handler.post {
                        pending.error("SOUGH_FILE_PICK_ERROR", e.message ?: "Failed to read OPML file.", null)
                    }
                }
            }
        }

    private val saveOpmlLauncher: ActivityResultLauncher<Intent> =
        activity.activityResultRegistry.register(
            "sough_save_opml_picker",
            ActivityResultContracts.StartActivityForResult(),
        ) { res ->
            val (pending, xml) = synchronized(pickerLock) {
                val p = pendingSaveResult
                val x = pendingSaveContent
                pendingSaveResult = null
                pendingSaveContent = null
                p to x
            }
            if (pending == null) return@register
            val uri = res.data?.data
            if (res.resultCode != Activity.RESULT_OK || uri == null || xml == null) {
                pending.success(false)
                return@register
            }
            scope.launch(Dispatchers.IO) {
                try {
                    activity.contentResolver.openOutputStream(uri)?.use { out ->
                        out.write(xml.toByteArray(Charsets.UTF_8))
                    } ?: error("Unable to open output destination.")
                    handler.post { pending.success(true) }
                } catch (e: Throwable) {
                    handler.post {
                        pending.error("SOUGH_FILE_SAVE_ERROR", e.message ?: "Failed to save OPML file.", null)
                    }
                }
            }
        }

    private val dispatcher: SoughNativeDispatcher by lazy {
        createNativeDispatcher(
            app = app,
            openUrl = ::openSignInUrl,
            onSignInEnded = ::notifySignInFinished,
        )
    }

    fun attachChannel(channel: MethodChannel) {
        this.channel = channel
        scope.launch {
            app.playedEpisodes.collect { id -> channel.invokeMethod("onEpisodePlayed", id) }
        }
        scope.launch {
            app.feedsRefreshed.collect { channel.invokeMethod("onBackgroundFeedsRefreshed", null) }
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
            "acquireBriefing" -> replySuccess(app.briefings.acquire(this))
            "releaseBriefing" -> {
                app.briefings.release(this)
                replySuccess(null)
            }
            "autoBriefingsEnabled", "setAutoBriefingsEnabled",
            "briefingVoices", "setBriefingVoices",
            "hasGeminiKey", "readGeminiKey", "setGeminiKey",
            "briefingDirectory", "hasElevenLabsKey", "readElevenLabsKey", "setElevenLabsKey" -> {
                scope.launch {
                    try {
                        val value = withContext(Dispatchers.IO) {
                            val store = BriefingStorage(activity.applicationContext)
                            when (call.method) {
                                "briefingDirectory" -> BriefingStorage.directory(activity).absolutePath
                                "autoBriefingsEnabled" -> store.autoEnabled()
                                "setAutoBriefingsEnabled" -> {
                                    store.setAutoEnabled(call.arguments == true)
                                    null
                                }
                                "briefingVoices" -> store.voices()
                                "setBriefingVoices" -> {
                                    store.setVoices(requireNotNull(call.argument<String>("first")),
                                        requireNotNull(call.argument<String>("second")))
                                    null
                                }
                                "hasGeminiKey" -> store.hasKey(BriefingStorage.Provider.GEMINI)
                                "readGeminiKey" -> store.readKey(BriefingStorage.Provider.GEMINI)
                                "setGeminiKey" -> {
                                    store.setKey(call.argument<String>("key"), BriefingStorage.Provider.GEMINI)
                                    null
                                }
                                "hasElevenLabsKey" -> store.hasKey()
                                "readElevenLabsKey" -> store.readKey()
                                else -> {
                                    store.setKey(call.argument<String>("key"))
                                    null
                                }
                            }
                        }
                        if (call.method == "setBriefingVoices" || call.method == "setAutoBriefingsEnabled" || call.method == "setElevenLabsKey" || call.method == "setGeminiKey") {
                            app.briefings.settingsChanged()
                        }
                        replySuccess(value)
                    } catch (_: Exception) {
                        replyError("BRIEFING_STORAGE", "Cannot access private briefing storage.", null)
                    }
                }
            }
            "backgroundFeedRefreshMinutes" -> replySuccess(app.feedRefresh.minutes)
            "setBackgroundFeedRefreshMinutes" -> {
                val minutes = call.argument<Int>("minutes")
                try {
                    app.feedRefresh.setMinutes(requireNotNull(minutes))
                    replySuccess(null)
                } catch (_: Exception) {
                    replyError("FEED_REFRESH_SCHEDULE", "Could not change the feed refresh schedule.", null)
                }
            }
            "getDynamicColorPalette" -> replySuccess(readDynamicColorPalette())
            "loadAppearancePrefs" -> replySuccess(loadAppearancePrefs())
            "saveAppearancePrefs" -> {
                saveAppearancePrefs(
                    themePreset = call.argument<String>("themePreset"),
                    darkFlavor = call.argument<String>("darkFlavor"),
                    themeMode = call.argument<String>("themeMode"),
                )
                replySuccess(null)
            }
            "pickOpmlFile" -> launchOpenOpmlPicker(result)
            "saveOpmlFile" -> {
                val filename = call.argument<String>("filename") ?: "sough-subscriptions.opml"
                val xmlContent = call.argument<String>("xmlContent") ?: ""
                launchSaveOpmlPicker(filename, xmlContent, result)
            }
            "openExternalUrl", "reopenSignInUrl" -> {
                val url = (call.argument<String>("url") ?: "").trim()
                val parsed = runCatching { Uri.parse(url) }.getOrNull()
                val scheme = parsed?.scheme?.lowercase()
                if (url.isEmpty() || (scheme != "https" && scheme != "http")) {
                    replyError("SOUGH_ERROR", "URL must use http:// or https://.", null)
                } else {
                    if (call.method == "reopenSignInUrl") {
                        openSignInUrl(url)
                    } else {
                        launchCustomTabOrBrowser(url)
                    }
                    replySuccess(null)
                }
            }
            "playEpisode" -> {
                val ep = call.argument<Map<String, Any?>>("episode") ?: emptyMap()
                mediaBridge.playEpisode(ep)
                replySuccess(null)
            }
            "pausePlayback" -> {
                mediaBridge.pause()
                replySuccess(null)
            }
            "resumePlayback" -> {
                mediaBridge.resume()
                replySuccess(null)
            }
            "seekTo" -> {
                val pos = (call.argument<Number>("positionMs")?.toLong() ?: 0L).coerceAtLeast(0L)
                mediaBridge.seekTo(pos)
                replySuccess(null)
            }
            "skipBy" -> {
                val delta = call.argument<Number>("deltaMs")?.toLong() ?: 0L
                mediaBridge.skipBy(delta)
                replySuccess(null)
            }
            "setPlaybackSpeed" -> {
                val speed = call.argument<Number>("speed")?.toDouble() ?: 1.0
                mediaBridge.setSpeed(speed)
                replySuccess(null)
            }
            "setSleepTimerMinutes" -> {
                val minutes = call.argument<Number>("minutes")?.toInt()
                val endOfEpisode = call.argument<Boolean>("endOfEpisode") ?: false
                mediaBridge.setSleepTimer(minutes, endOfEpisode)
                replySuccess(null)
            }
            "playNext" -> {
                mediaBridge.playNext()
                replySuccess(null)
            }
            "playPrevious" -> {
                mediaBridge.playPrevious()
                replySuccess(null)
            }
            else -> {
                scope.launch {
                    try {
                        val value = withContext(Dispatchers.IO) { dispatcher.dispatch(call) }
                        replySuccess(value)
                    } catch (e: UnsupportedOperationException) {
                        replyError("UNIMPLEMENTED", e.message ?: "Method not implemented", null)
                    } catch (e: SoughSessionExpiredException) {
                        replyError("SESSION_EXPIRED", e.message ?: "Session expired", null)
                    } catch (e: SoughBridgeFailedException) {
                        val msg = e.message ?: "Operation failed"
                        val code = if (msg.contains("session expired", ignoreCase = true)) {
                            "SESSION_EXPIRED"
                        } else {
                            "SOUGH_ERROR"
                        }
                        replyError(code, msg, null)
                    } catch (e: Exception) {
                        val msg = e.message ?: e.javaClass.simpleName
                        val code = if (
                            e.javaClass.name == "academy.rawkode.sough.core.SoughException\$SessionExpired" ||
                            msg.contains("session expired", ignoreCase = true)
                        ) {
                            "SESSION_EXPIRED"
                        } else {
                            "SOUGH_ERROR"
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

    internal fun openSignInUrl(url: String) {
        val uri = runCatching { Uri.parse(url) }.getOrNull() ?: return
        if (!uri.scheme.equals("https", ignoreCase = true)) return
        OAuthKeepAliveService.start(activity.applicationContext)
        handler.post {
            channel?.invokeMethod("onSignInPending", mapOf("url" to url))
            launchCustomTabOrBrowser(url)
        }
    }

    private fun launchCustomTabOrBrowser(url: String) {
        val uri = runCatching { Uri.parse(url) }.getOrNull() ?: return
        if (activity.isFinishing || activity.isDestroyed) return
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

    private fun notifySignInFinished() {
        OAuthKeepAliveService.stop(activity.applicationContext)
        handler.post {
            channel?.invokeMethod("onSignInFinished", null)
        }
    }

    private fun launchOpenOpmlPicker(result: MethodChannel.Result) {
        if (activity.isFinishing || activity.isDestroyed) {
            result.success(null)
            return
        }
        synchronized(pickerLock) {
            if (pendingFileResult != null) {
                result.error("SOUGH_PICKER_BUSY", "A file picker dialog is already open.", null)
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
                openOpmlLauncher.launch(intent)
            }.onFailure { err ->
                val pending = synchronized(pickerLock) {
                    pendingFileResult.also { pendingFileResult = null }
                }
                pending?.error("SOUGH_FILE_PICK_ERROR", err.message ?: "Unable to open file picker.", null)
            }
        }
    }

    private fun launchSaveOpmlPicker(
        filename: String,
        xmlContent: String,
        result: MethodChannel.Result,
    ) {
        if (activity.isFinishing || activity.isDestroyed) {
            result.success(false)
            return
        }
        synchronized(pickerLock) {
            if (pendingSaveResult != null) {
                result.error("SOUGH_PICKER_BUSY", "A save dialog is already open.", null)
                return
            }
            pendingSaveResult = result
            pendingSaveContent = xmlContent
        }
        handler.post {
            val intent = Intent(Intent.ACTION_CREATE_DOCUMENT).apply {
                addCategory(Intent.CATEGORY_OPENABLE)
                type = "text/xml"
                putExtra(Intent.EXTRA_TITLE, filename)
            }
            runCatching {
                saveOpmlLauncher.launch(intent)
            }.onFailure { err ->
                val pending = synchronized(pickerLock) {
                    pendingSaveContent = null
                    pendingSaveResult.also { pendingSaveResult = null }
                }
                pending?.error("SOUGH_FILE_SAVE_ERROR", err.message ?: "Unable to open save dialog.", null)
            }
        }
    }

    private fun readPickedOpmlFile(uri: Uri): Map<String, Any> {
        var filename = uri.lastPathSegment ?: "feeds.opml"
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
        val maxBytes = 25 * 1024 * 1024
        val out = ByteArrayOutputStream()
        activity.contentResolver.openInputStream(uri)?.use { stream ->
            val buf = ByteArray(16 * 1024)
            while (true) {
                val n = stream.read(buf)
                if (n < 0) break
                if (out.size() + n > maxBytes) {
                    throw IllegalStateException("OPML file exceeds 25 MB limit.")
                }
                out.write(buf, 0, n)
            }
        } ?: throw IllegalStateException("Unable to open selected file.")

        return mapOf(
            "filename" to filename,
            "bytes" to out.toByteArray(),
        )
    }

    fun dispose() {
        runCatching { openOpmlLauncher.unregister() }
        runCatching { saveOpmlLauncher.unregister() }
        synchronized(pickerLock) {
            pendingFileResult?.success(null)
            pendingFileResult = null
            pendingSaveResult?.success(false)
            pendingSaveResult = null
            pendingSaveContent = null
        }
        app.briefings.release(this)
        mediaBridge.dispose()
        OAuthKeepAliveService.forceStop(activity.applicationContext)
        channel = null
        scope.cancel()
    }

    companion object {
        const val CHANNEL_NAME = "academy.rawkode.sough/bridge"
        const val PLAYBACK_CHANNEL_NAME = "academy.rawkode.sough/playback"
        private const val APPEARANCE_PREFS_NAME = "sough_appearance_prefs"
    }
}

package academy.rawkode.sough

import io.flutter.FlutterInjector
import io.flutter.embedding.engine.FlutterEngine
import io.flutter.embedding.engine.dart.DartExecutor
import io.flutter.plugin.common.MethodChannel
import kotlinx.coroutines.CompletableDeferred
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.coroutineScope
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import kotlinx.coroutines.withTimeout

/**
 * One owner across phone activities and the media service. A car tap runs
 * once in the application process, not in an Activity or a scheduled worker.
 * The session can reconnect and observe the same job without submitting it.
 */
internal class AutoBriefings(private val app: SoughApplication) {
    private val scope = CoroutineScope(SupervisorJob() + Dispatchers.Main)
    private val store = BriefingStorage(app)
    private var owner: Any? = null
    @Volatile
    var status = IDLE
        private set
    val changes = MutableStateFlow(0L)

    @Synchronized
    fun acquire(token: Any): Boolean {
        if (owner != null) return false
        owner = token
        status = BUSY
        changes.value++
        return true
    }

    @Synchronized
    fun release(token: Any, message: String = IDLE) {
        if (owner !== token) return
        owner = null
        status = message
        changes.value++
    }

    fun enabled() = store.autoEnabled()

    @Synchronized
    fun settingsChanged() {
        if (owner == null) status = IDLE
        changes.value++
    }

    fun start(): Boolean {
        if (!enabled()) return false
        val token = Any()
        if (!acquire(token)) return false
        scope.launch {
            var message = "Check briefing and billing when parked"
            try {
                // Pending IDs survive an interrupted engine. No timer retries
                // a create: resumption requires a new, explicit user action.
                val outcome = withTimeout(12 * 60_000L) { runOnce() }
                message = when (outcome) {
                    "ready" -> "Ready · open to play"
                    "empty" -> "No unread articles"
                    "large" -> "Too many articles · choose a folder when parked"
                    "unchanged" -> "Already requested · no new charge"
                    "phone" -> "Check previous request when parked"
                    "voices" -> "Check briefing voices when parked"
                    "script" -> "Script failed · no audio requested"
                    "disabled" -> "Disabled in Settings"
                    else -> message
                }
            } catch (_: Exception) {
                // Only fixed status strings cross the media session boundary.
            } finally {
                release(token, message)
            }
        }
        return true
    }

    private suspend fun runOnce(): String = coroutineScope {
        val dispatcher = createNativeDispatcher(app, { error("No activity") }, {})
        val done = CompletableDeferred<String>()
        val engine = FlutterEngine(app)
        val channel = MethodChannel(engine.dartExecutor.binaryMessenger, SoughBridgePlugin.CHANNEL_NAME)
        try {
            channel.setMethodCallHandler { call, result ->
                if (call.method == "finishAutoBriefing") {
                    result.success(null)
                    done.complete(call.arguments as? String ?: "failed")
                } else {
                    launch {
                        try {
                            val value = withContext(Dispatchers.IO) {
                                check(store.autoEnabled())
                                when (call.method) {
                                    "briefingDirectory" -> BriefingStorage.directory(app).absolutePath
                                    "autoBriefingsEnabled" -> store.autoEnabled()
                                    "readElevenLabsKey" -> store.readKey()
                                    "briefingVoices" -> store.voices()
                                    "readGeminiKey" -> store.readKey(BriefingStorage.Provider.GEMINI)
                                    "listItems", "getItemDetail" -> dispatcher.dispatch(call)
                                    else -> error("Unsupported briefing operation")
                                }
                            }
                            result.success(value)
                        } catch (_: Exception) {
                            result.error("BRIEFING_FAILED", "Unavailable", null)
                        }
                    }
                }
            }
            val loader = FlutterInjector.instance().flutterLoader()
            engine.dartExecutor.executeDartEntrypoint(
                DartExecutor.DartEntrypoint(loader.findAppBundlePath(), "autoBriefingMain"),
            )
            done.await()
        } finally {
            channel.setMethodCallHandler(null)
            engine.destroy()
        }
    }

    companion object {
        const val IDLE = "Generate all unread · uses credits"
        const val BUSY = "Briefing in progress"
    }
}

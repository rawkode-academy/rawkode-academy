package academy.rawkode.dern

import android.app.Activity
import android.app.AlarmManager
import android.app.Application
import android.app.PendingIntent
import android.content.BroadcastReceiver
import android.content.Context
import android.content.Intent
import android.content.IntentFilter
import android.os.Build
import android.os.Bundle
import android.os.SystemClock
import android.system.Os
import androidx.core.content.ContextCompat
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.flow.update
import java.io.File

/**
 * The app's launcher activity. Each app that uses this module declares an
 * activity with this exact class name: the autofill and credential provider
 * settings, the auto-lock and the notifications all point at it.
 */
internal const val MAIN_ACTIVITY_CLASS = "academy.rawkode.dern.MainActivity"

/**
 * The process's native client and the work around it. The session calls
 * are no-ops on a legacy client, whose deadline [DernApplication] keeps.
 */
interface DernNativeRuntime {
    fun scheduleSync() {}
    val syncChanges: kotlinx.coroutines.flow.Flow<Unit> get() = kotlinx.coroutines.flow.emptyFlow()
    fun clearAutofillCaches()

    /**
     * The lock work outside Rust: stops the sync and drops the autofill
     * caches, pending saves and the sensitive clip. Never locks the client.
     */
    fun onLock(context: Context)

    /** The same wipe after a full local account reset. */
    fun onAccountReset(context: Context)

    /**
     * Locks the client explicitly. A session client then calls its lock
     * listener, which runs the fan-out.
     */
    fun lockClient() {}

    /** Locks a session client for an account reset; a legacy client was locked by the reset itself. */
    fun lockClientForAccountReset() {}

    /** The screen turned off: a session client locks. */
    fun osLocked() {}

    /** The main app went to the background. */
    fun appBackgrounded() {}

    /** The main app came to the foreground. */
    fun appForegrounded() {}

    /**
     * Has a session client check its deadline (Rust locks when it passed),
     * then hands [onChecked] the `elapsedRealtime` millisecond of the next
     * wake-up, or `null` when nothing needs one. A legacy client answers
     * `null` at once.
     */
    fun checkSession(onChecked: (Long?) -> Unit) {
        onChecked(null)
    }

    /**
     * Has a session client wipe its secret clip when its deadline passed
     * (Rust's `expireClipboard`, which asks the clipboard sink who owns the
     * clip and clears through it), then runs [onDone], on any thread. The
     * clipboard alarm and the sink's own timer call it. A legacy client
     * runs [onDone] at once: [DernClipboard] keeps its own deadline.
     */
    fun expireClipboard(onDone: () -> Unit) {
        onDone()
    }

    /**
     * Returns once every session event reported so far reached Rust, so a
     * status read after it sees them: the main activity coming to the
     * foreground after a sheet unlock locks before the root reads the
     * status. Returns at once on a legacy client.
     */
    suspend fun awaitSessionEvents() {}
}

/**
 * Told when the app itself is about to cover the main activity with
 * another app's window that hands a result back: a document or contact
 * picker, a sign-in Custom Tab, a Credential Manager ceremony.
 */
interface ForeignActivityLaunches {
    /** The app is about to start the window; call on the main thread, right before it. */
    fun expectForeignActivity()

    /** The window did not start, or its result arrived: the expectation ends. */
    fun stopExpectingForeignActivity()
}

/** Told by a session client's lock listener about every lock, on any thread. */
fun interface SessionLockSink {
    /** The client locked, whatever the cause. */
    fun onLocked()
}

/**
 * Holds the single shared [DernNativeRuntime] / native `DernClient` across
 * the main activity, the Android Autofill service, and the Android 14+
 * Credential Provider service, and runs the lock fan-out.
 *
 * Two modes, picked by [rustOwnsSession]:
 * - **Rust owns the session** (the native app): the client is made with
 *   `withSession`, Rust keeps the idle and background deadlines, and every
 *   lock, whatever its cause, reaches Kotlin through the client's lock
 *   listener ([SessionLockSink]). Kotlin reports lifecycle events, locks on
 *   screen-off through `osLocked`, wakes the process for Rust's deadline
 *   with an alarm, and [lockNow] only asks Rust to lock.
 * - **Legacy** (the Flutter app, until it is deleted): the client is made
 *   with `new`, Kotlin keeps the five-minute background deadline and runs
 *   the fan-out before locking the client itself.
 *
 * Either way the fan-out bumps [lockEpoch] first and then runs [lockHooks].
 */
open class DernApplication : Application(), ForeignActivityLaunches {
    /**
     * Whether Rust owns the session. The native app's application turns it
     * on; the Flutter app keeps the legacy client.
     */
    open val rustOwnsSession: Boolean
        get() = false

    val runtime: DernNativeRuntime by lazy {
        val sink = if (rustOwnsSession) SessionLockSink { onSessionLocked() } else null
        createRuntime(File(filesDir, "dern"), sink)
    }

    /**
     * Builds the runtime; a session client calls [sink] on every lock and
     * registers [DernClipboard] as Rust's clipboard sink. Tests replace it.
     */
    protected open fun createRuntime(dataDir: File, sink: SessionLockSink?): DernNativeRuntime =
        createNativeRuntime(this, dataDir, sink)

    private val _lockEpoch = MutableStateFlow(0L)

    /** Increments synchronously every time Dern locks so UI state wipes immediately. */
    val lockEpoch: StateFlow<Long> = _lockEpoch.asStateFlow()

    /** What every lock runs after [lockEpoch] moved, in [LockStage] order. */
    val lockHooks = LockHooks()

    @Volatile
    private var lockDeadlineMs: Long = 0L

    @Volatile
    private var mainForegroundCount: Int = 0

    /** When the app last said it is starting a foreign activity (`elapsedRealtime`), or 0. */
    @Volatile
    private var foreignActivityExpectedAtMs: Long = 0L

    private val screenOffReceiver = object : BroadcastReceiver() {
        override fun onReceive(context: Context?, intent: Intent?) {
            if (intent?.action == Intent.ACTION_SCREEN_OFF) {
                if (rustOwnsSession) runtime.osLocked() else lockNow()
            }
        }
    }

    override fun onCreate() {
        super.onCreate()
        // Keep TMPDIR/HOME/XDG pointing inside app-private storage as defense in depth.
        val cache = cacheDir.path
        val files = filesDir.path
        runCatching {
            Os.setenv("TMPDIR", cache, true)
            Os.setenv("HOME", files, true)
            Os.setenv("XDG_CONFIG_HOME", File(filesDir, "config").path, true)
            Os.setenv("XDG_CACHE_HOME", cache, true)
            Os.setenv("CUE_CACHE_DIR", File(cacheDir, "cue").path, true)
        }
        File(filesDir, "dern").mkdirs()
        registerBuiltInLockHooks()
        // Materialize the single shared native runtime now that app-private env vars are set.
        runtime.clearAutofillCaches()

        registerActivityLifecycleCallbacks(lifecycleCallbacks)
        ContextCompat.registerReceiver(
            this,
            screenOffReceiver,
            IntentFilter(Intent.ACTION_SCREEN_OFF),
            ContextCompat.RECEIVER_NOT_EXPORTED,
        )
    }

    private fun registerBuiltInLockHooks() {
        if (rustOwnsSession) {
            // Rust cancelled the pending sign-in; nothing is left to keep alive.
            // A legacy client keeps a sign-in across a screen-off lock, so the
            // Flutter app keeps its keep-alive too.
            lockHooks.register(LockStage.SignIn, "sign-in keep-alive") { OAuthKeepAliveService.stop(this) }
        }
        lockHooks.register(LockStage.Caches, "runtime caches") { runtime.onLock(this) }
        lockHooks.register(LockStage.Window, "screen capture and alarm") {
            allowScreenCapture(false)
            cancelAutoLock()
        }
    }

    /**
     * Marks Dern unlocked and schedules a sync. With Rust owning the
     * session, the wake-up alarm is re-armed from Rust's deadline (an
     * extension unlock arms the background deadline in Rust). Otherwise, if
     * the main app is in the background (e.g. unlocked inside autofill or
     * credential provider), arms the bounded auto-lock deadline.
     */
    fun onUnlocked() {
        runtime.scheduleSync()
        if (rustOwnsSession) {
            checkSessionDeadline()
            return
        }
        if (mainForegroundCount == 0) {
            scheduleAutoLock()
        } else {
            cancelAutoLock()
        }
    }

    /**
     * Locks now. With Rust owning the session this only asks Rust to lock:
     * Rust runs its fan-out and then the lock listener runs Kotlin's. The
     * request joins the session-event queue, so it returns before Rust
     * locks; until Rust runs it, Rust's generation guard is what refuses a
     * secret result, and [lockEpoch] moves when the listener runs.
     * [awaitSessionEvents] returns once it has. A
     * legacy lock bumps [lockEpoch] first, so every collector and the
     * repository's lock-epoch guard see the lock before anything else
     * happens, runs [lockHooks], and then locks the native client.
     */
    fun lockNow() {
        if (rustOwnsSession) {
            runtime.lockClient()
            return
        }
        runLockFanOut()
        runtime.lockClient()
    }

    /**
     * The local account was reset (e.g. PDS purge). With Rust owning the
     * session, Rust locks for the reset and the listener runs the fan-out.
     * Otherwise this bumps [lockEpoch] first, then synchronously clears
     * cached autofill, pending save and clipboard state.
     */
    fun onAccountReset() {
        if (rustOwnsSession) {
            runtime.lockClientForAccountReset()
            return
        }
        _lockEpoch.update { it + 1 }
        allowScreenCapture(false)
        cancelAutoLock()
        runtime.onAccountReset(this)
    }

    /**
     * Returns once the lifecycle and lock events reported so far reached
     * Rust. The root reads the device status after it, so it never shows
     * a session that a reported foreground or screen-off is about to lock.
     */
    suspend fun awaitSessionEvents() = runtime.awaitSessionEvents()

    /**
     * Has Rust wipe the secret clip if its deadline passed, then runs
     * [onDone]. With Rust owning the session, Rust's record decides (it
     * survives process death); a legacy client's clip is [DernClipboard]'s
     * own, which [onDone] callers clear themselves.
     */
    fun expireClipboard(onDone: () -> Unit = {}) {
        if (rustOwnsSession) runtime.expireClipboard(onDone) else onDone()
    }

    /**
     * The app is about to open a picker, a sign-in Custom Tab or a
     * Credential Manager ceremony over the main activity. If the last main
     * activity stops within [FOREIGN_ACTIVITY_WINDOW_MS], that stop is not
     * reported to Rust as a trip to the background, so the result comes
     * back to the session that asked for it instead of to a locked app:
     * under the default grace of 0, an export, an import, a sign-in while
     * unlocked or a passkey ceremony could otherwise never complete.
     *
     * The exemption is bounded: it covers one stop, only one the app
     * started itself; Rust's idle deadline keeps running (nothing records
     * activity in the other app's window) and still locks; screen-off
     * still locks at once; and the next main-activity start or any lock
     * ends it. Only with Rust owning the session; the legacy client keeps
     * its own five-minute deadline.
     */
    override fun expectForeignActivity() {
        if (!rustOwnsSession) return
        foreignActivityExpectedAtMs = SystemClock.elapsedRealtime()
    }

    override fun stopExpectingForeignActivity() {
        foreignActivityExpectedAtMs = 0L
    }

    /** Whether a stop now is the foreign activity the app said it is starting; ends the expectation. */
    private fun takeForeignActivityExpectation(): Boolean {
        val expectedAt = foreignActivityExpectedAtMs
        foreignActivityExpectedAtMs = 0L
        return expectedAt > 0L && SystemClock.elapsedRealtime() - expectedAt <= FOREIGN_ACTIVITY_WINDOW_MS
    }

    /** The session client's lock listener: Kotlin's half of every lock. */
    private fun onSessionLocked() {
        runLockFanOut()
    }

    /**
     * Kotlin's lock fan-out. Idempotent: bumps [lockEpoch] first, on the
     * calling thread, then runs every hook; [LockStage.Interface] hooks are
     * posted to the main thread.
     */
    private fun runLockFanOut() {
        _lockEpoch.update { it + 1 }
        foreignActivityExpectedAtMs = 0L
        lockHooks.runAll { mainHandler.post(it) }
    }

    /**
     * Checks whether the background auto-lock deadline has elapsed. A
     * legacy client locks immediately if so and returns `true`. With Rust
     * owning the session, Rust checks its own deadline (and locks through
     * the listener) off this thread, and this returns `false`: the lock
     * arrives through [lockEpoch].
     */
    fun checkAutoLockDeadline(): Boolean {
        if (rustOwnsSession) {
            checkSessionDeadline()
            return false
        }
        val deadline = lockDeadlineMs
        if (deadline > 0L && SystemClock.elapsedRealtime() >= deadline) {
            lockNow()
            return true
        }
        return false
    }

    /**
     * Has Rust check its deadline (`sessionState`, which locks when it
     * passed), re-arms the wake-up alarm for the next one, then runs
     * [onDone]. Only for a client Rust owns the session of.
     */
    fun checkSessionDeadline(onDone: () -> Unit = {}) {
        runtime.checkSession { nextWakeMs ->
            try {
                armWakeAlarm(nextWakeMs)
            } finally {
                onDone()
            }
        }
    }

    /**
     * Wakes the process at [elapsedRealtimeMs] (Rust's boot clock) so the
     * receiver can ask Rust to check its deadline even in Doze, where the
     * process's own timer does not run; `null` cancels it.
     */
    private fun armWakeAlarm(elapsedRealtimeMs: Long?) {
        val am = getSystemService(AlarmManager::class.java) ?: return
        if (elapsedRealtimeMs == null) {
            am.cancel(autoLockAlarmIntent())
        } else {
            am.setAndAllowWhileIdle(AlarmManager.ELAPSED_REALTIME_WAKEUP, elapsedRealtimeMs, autoLockAlarmIntent())
        }
    }

    private fun scheduleAutoLock() {
        val deadline = SystemClock.elapsedRealtime() + AUTO_LOCK_MS
        lockDeadlineMs = deadline
        val am = getSystemService(AlarmManager::class.java) ?: return
        am.setAndAllowWhileIdle(AlarmManager.ELAPSED_REALTIME_WAKEUP, deadline, autoLockAlarmIntent())
    }

    private fun cancelAutoLock() {
        lockDeadlineMs = 0L
        val am = getSystemService(AlarmManager::class.java) ?: return
        am.cancel(autoLockAlarmIntent())
    }

    private fun autoLockAlarmIntent(): PendingIntent {
        val intent = Intent(this, AutoLockReceiver::class.java).apply {
            action = AutoLockReceiver.ACTION_AUTO_LOCK
        }
        return PendingIntent.getBroadcast(
            this,
            REQUEST_AUTO_LOCK,
            intent,
            PendingIntent.FLAG_UPDATE_CURRENT or PendingIntent.FLAG_IMMUTABLE,
        )
    }

    // Only the resumed main app window may opt out of capture protection for
    // this unlock; autofill, credential and process-text sheets never do.
    private val _screenCaptureAllowed = MutableStateFlow(false)

    /** Whether the user allowed screenshots of the main window until the next lock. */
    val screenCaptureAllowed: StateFlow<Boolean> = _screenCaptureAllowed.asStateFlow()

    /** [screenCaptureAllowed] now. */
    val screenshotsAllowed: Boolean
        get() = _screenCaptureAllowed.value

    private val resumed = mutableSetOf<Activity>()
    private val mainHandler by lazy { android.os.Handler(mainLooper) }

    fun allowScreenCapture(allowed: Boolean) {
        _screenCaptureAllowed.value = allowed
        mainHandler.post { resumed.forEach { protectWindow(it, !captureAllowed(it)) } }
    }

    private fun captureAllowed(activity: Activity): Boolean =
        screenCaptureAllowed(activity.javaClass.name, screenshotsAllowed)

    private fun protectWindow(activity: Activity, secure: Boolean) {
        val flag = android.view.WindowManager.LayoutParams.FLAG_SECURE
        if (secure) activity.window.addFlags(flag) else activity.window.clearFlags(flag)
    }

    // Internal so a Robolectric test can drive a stand-in MainActivity,
    // which this module does not define, through the same callbacks.
    internal val lifecycleCallbacks = object : ActivityLifecycleCallbacks {
        override fun onActivityCreated(activity: Activity, savedInstanceState: Bundle?) {
            if (Build.VERSION.SDK_INT >= 33) activity.setRecentsScreenshotEnabled(false)
        }

        override fun onActivityStarted(activity: Activity) {
            if (rustOwnsSession) {
                onSessionActivityStarted(activity)
                return
            }
            checkAutoLockDeadline()
            if (activity.javaClass.name == MAIN_ACTIVITY_CLASS) {
                mainForegroundCount += 1
                if (mainForegroundCount == 1) {
                    cancelAutoLock()
                }
            }
            // Autofill and Credential sheets never cancel or extend
            // MainActivity's pending background auto-lock deadline.
        }

        override fun onActivityResumed(activity: Activity) {
            checkAutoLockDeadline()
            resumed.add(activity)
            protectWindow(activity, !captureAllowed(activity))
        }

        override fun onActivityPaused(activity: Activity) {
            resumed.remove(activity)
            protectWindow(activity, true)
        }

        override fun onActivityStopped(activity: Activity) {
            if (rustOwnsSession) {
                onSessionActivityStopped(activity)
                return
            }
            if (activity.javaClass.name == MAIN_ACTIVITY_CLASS) {
                mainForegroundCount = (mainForegroundCount - 1).coerceAtLeast(0)
                if (mainForegroundCount == 0) {
                    scheduleAutoLock()
                }
            }
            val name = activity.javaClass.name
            val isAutofillSheet = name == AUTOFILL_ACTIVITY_CLASS || name == AUTOFILL_SAVE_ACTIVITY_CLASS
            // Guard API 34+ class names safely so CredentialCreateActivity / CredentialGetActivity
            // are never loaded below Android 14 (API 34).
            val isCredentialSheet = Build.VERSION.SDK_INT >= Build.VERSION_CODES.UPSIDE_DOWN_CAKE &&
                (name == CREDENTIAL_CREATE_ACTIVITY_CLASS || name == CREDENTIAL_GET_ACTIVITY_CLASS)
            if ((isAutofillSheet || isCredentialSheet) &&
                mainForegroundCount == 0 &&
                lockDeadlineMs == 0L
            ) {
                scheduleAutoLock()
            }
        }

        override fun onActivitySaveInstanceState(activity: Activity, outState: Bundle) {}
        override fun onActivityDestroyed(activity: Activity) { resumed.remove(activity) }
    }

    /**
     * The main activity coming to the foreground tells Rust, which locks
     * when a deadline passed in the background and never extends one. Any
     * other window (the sheets) only has Rust check its deadline: sheets
     * never extend the main app's session. The main activity coming back
     * ends any foreign-activity expectation.
     */
    private fun onSessionActivityStarted(activity: Activity) {
        if (activity.javaClass.name == MAIN_ACTIVITY_CLASS) {
            foreignActivityExpectedAtMs = 0L
            mainForegroundCount += 1
            if (mainForegroundCount == 1) runtime.appForegrounded()
        }
        checkSessionDeadline()
    }

    /**
     * The last main activity stopping tells Rust the app went to the
     * background; under the default grace of 0 Rust locks at once. A
     * configuration change recreates the activity without leaving the
     * foreground, and a foreign activity the app itself just started
     * ([expectForeignActivity]) is not a trip to the background either.
     */
    private fun onSessionActivityStopped(activity: Activity) {
        if (activity.javaClass.name == MAIN_ACTIVITY_CLASS) {
            mainForegroundCount = (mainForegroundCount - 1).coerceAtLeast(0)
            if (mainForegroundCount == 0 && !activity.isChangingConfigurations) {
                if (!takeForeignActivityExpectation()) runtime.appBackgrounded()
            }
        }
        checkSessionDeadline()
    }

    private companion object {
        const val AUTO_LOCK_MS = 5 * 60 * 1000L

        /** How soon after [expectForeignActivity] the main activity's stop must come to be exempt. */
        const val FOREIGN_ACTIVITY_WINDOW_MS = 10_000L
        const val REQUEST_AUTO_LOCK = 9001
        const val AUTOFILL_ACTIVITY_CLASS = "academy.rawkode.dern.autofill.AutofillActivity"
        const val AUTOFILL_SAVE_ACTIVITY_CLASS = "academy.rawkode.dern.autofill.AutofillSaveActivity"
        const val CREDENTIAL_CREATE_ACTIVITY_CLASS = "academy.rawkode.dern.credential.CredentialCreateActivity"
        const val CREDENTIAL_GET_ACTIVITY_CLASS = "academy.rawkode.dern.credential.CredentialGetActivity"
    }
}

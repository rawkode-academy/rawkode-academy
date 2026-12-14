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

interface DernNativeRuntime {
    fun scheduleSync() {}
    val syncChanges: kotlinx.coroutines.flow.Flow<Unit> get() = kotlinx.coroutines.flow.emptyFlow()
    fun clearAutofillCaches()
    fun onLock(context: Context)
    fun onAccountReset(context: Context)
}

/**
 * Holds the single shared [DernNativeRuntime] / native `DernClient` across
 * the Flutter activity, Android Autofill service, and Android 14+ Credential
 * Provider service, enforcing bounded auto-lock and instant cache wiping.
 */
class DernApplication : Application() {
    val runtime: DernNativeRuntime by lazy {
        createNativeRuntime(File(filesDir, "dern"))
    }

    private val _lockEpoch = MutableStateFlow(0L)

    /** Increments synchronously every time Dern locks so UI state wipes immediately. */
    val lockEpoch: StateFlow<Long> = _lockEpoch.asStateFlow()

    @Volatile
    private var lockDeadlineMs: Long = 0L

    @Volatile
    private var mainForegroundCount: Int = 0

    private val screenOffReceiver = object : BroadcastReceiver() {
        override fun onReceive(context: Context?, intent: Intent?) {
            if (intent?.action == Intent.ACTION_SCREEN_OFF) {
                lockNow()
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

    /**
     * Marks Dern unlocked. If the main app is in the background (e.g. unlocked
     * inside autofill or credential provider), arms the bounded auto-lock deadline.
     */
    fun onUnlocked() {
        runtime.scheduleSync()
        if (mainForegroundCount == 0) {
            scheduleAutoLock()
        } else {
            cancelAutoLock()
        }
    }

    /**
     * Bumps [lockEpoch] first, so every collector and the repository's
     * lock-epoch guard see the lock before anything else happens, then
     * synchronously wipes in-memory autofill caches, pending save tokens and
     * sensitive clipboard entries, and locks the native client.
     */
    fun lockNow() {
        _lockEpoch.update { it + 1 }
        allowScreenCapture(false)
        cancelAutoLock()
        runtime.onLock(this)
    }

    /**
     * Bumps [lockEpoch] first, then synchronously clears cached autofill,
     * pending save and clipboard state after a full local account reset
     * (e.g. PDS purge).
     */
    fun onAccountReset() {
        _lockEpoch.update { it + 1 }
        allowScreenCapture(false)
        cancelAutoLock()
        runtime.onAccountReset(this)
    }

    /**
     * Checks whether the background auto-lock deadline has elapsed and locks
     * immediately if so. Returns `true` if a lock was triggered.
     */
    fun checkAutoLockDeadline(): Boolean {
        val deadline = lockDeadlineMs
        if (deadline > 0L && SystemClock.elapsedRealtime() >= deadline) {
            lockNow()
            return true
        }
        return false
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
    @Volatile
    var screenshotsAllowed = false
        private set
    private val resumed = mutableSetOf<Activity>()
    private val mainHandler by lazy { android.os.Handler(mainLooper) }

    fun allowScreenCapture(allowed: Boolean) {
        screenshotsAllowed = allowed
        mainHandler.post { resumed.forEach { protectWindow(it, !captureAllowed(it)) } }
    }

    private fun captureAllowed(activity: Activity): Boolean =
        screenCaptureAllowed(activity.javaClass.name, screenshotsAllowed)

    private fun protectWindow(activity: Activity, secure: Boolean) {
        val flag = android.view.WindowManager.LayoutParams.FLAG_SECURE
        if (secure) activity.window.addFlags(flag) else activity.window.clearFlags(flag)
    }

    // Internal so a Robolectric test can resume MainActivity, whose Flutter
    // onCreate cannot run off device, through the same callbacks.
    internal val lifecycleCallbacks = object : ActivityLifecycleCallbacks {
        override fun onActivityCreated(activity: Activity, savedInstanceState: Bundle?) {
            if (Build.VERSION.SDK_INT >= 33) activity.setRecentsScreenshotEnabled(false)
        }

        override fun onActivityStarted(activity: Activity) {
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

    private companion object {
        const val AUTO_LOCK_MS = 5 * 60 * 1000L
        const val REQUEST_AUTO_LOCK = 9001
        const val AUTOFILL_ACTIVITY_CLASS = "academy.rawkode.dern.autofill.AutofillActivity"
        const val AUTOFILL_SAVE_ACTIVITY_CLASS = "academy.rawkode.dern.autofill.AutofillSaveActivity"
        const val CREDENTIAL_CREATE_ACTIVITY_CLASS = "academy.rawkode.dern.credential.CredentialCreateActivity"
        const val CREDENTIAL_GET_ACTIVITY_CLASS = "academy.rawkode.dern.credential.CredentialGetActivity"
    }
}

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
import academy.rawkode.dern.autofill.AutofillActivity
import academy.rawkode.dern.autofill.AutofillSaveActivity
import academy.rawkode.dern.autofill.LoginIndex
import academy.rawkode.dern.autofill.PendingSaveRegistry
import academy.rawkode.dern.core.DernClient
import academy.rawkode.dern.credential.CredentialCreateActivity
import academy.rawkode.dern.credential.CredentialGetActivity
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.flow.update
import kotlinx.coroutines.launch
import java.io.File

/**
 * Holds the one [DernClient] of the app, shared by the activity and the
 * autofill service so that unlocking once unlocks both.
 */
class DernApplication : Application() {
    lateinit var client: DernClient
        private set

    private val appScope = CoroutineScope(SupervisorJob() + Dispatchers.Main.immediate)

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
        // dern-cue-bridge evaluates purely in memory; keep TMPDIR/HOME/XDG
        // pointing inside app-private storage as defense in depth.
        val cache = cacheDir.path
        Os.setenv("TMPDIR", cache, true)
        Os.setenv("HOME", filesDir.path, true)
        Os.setenv("XDG_CONFIG_HOME", File(filesDir, "config").path, true)
        Os.setenv("XDG_CACHE_HOME", cache, true)
        Os.setenv("CUE_CACHE_DIR", File(cacheDir, "cue").path, true)
        client = DernClient(File(filesDir, "dern").path)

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
     * inside autofill), starts the bounded auto-lock deadline so autofill does
     * not keep Dern unlocked indefinitely.
     */
    fun onUnlocked() {
        if (mainForegroundCount == 0) {
            scheduleAutoLock()
        } else {
            cancelAutoLock()
        }
    }

    /**
     * Synchronously wipes in-memory caches, pending save tokens, clipboard
     * secrets, and increments [lockEpoch] before locking the Rust client.
     */
    fun lockNow() {
        cancelAutoLock()
        LoginIndex.clear()
        PendingSaveRegistry.clear()
        ClipboardHelper.clearIfSensitive(this)
        _lockEpoch.update { it + 1 }
        appScope.launch {
            client.lock()
        }
    }

    /**
     * Synchronously clears cached autofill, pending save, and clipboard state
     * and bumps [lockEpoch] after a full local account reset (e.g. PDS purge).
     */
    fun onAccountReset() {
        cancelAutoLock()
        LoginIndex.clear()
        PendingSaveRegistry.clear()
        ClipboardHelper.clearIfSensitive(this)
        _lockEpoch.update { it + 1 }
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

    private val lifecycleCallbacks = object : ActivityLifecycleCallbacks {
        override fun onActivityCreated(activity: Activity, savedInstanceState: Bundle?) {}

        override fun onActivityStarted(activity: Activity) {
            checkAutoLockDeadline()
            if (activity is MainActivity) {
                mainForegroundCount += 1
                if (mainForegroundCount == 1) {
                    cancelAutoLock()
                }
            }
            // AutofillActivity and AutofillSaveActivity never cancel or extend
            // MainActivity's pending background auto-lock deadline.
        }

        override fun onActivityResumed(activity: Activity) {
            checkAutoLockDeadline()
        }

        override fun onActivityPaused(activity: Activity) {}

        override fun onActivityStopped(activity: Activity) {
            if (activity is MainActivity) {
                mainForegroundCount = (mainForegroundCount - 1).coerceAtLeast(0)
                if (mainForegroundCount == 0) {
                    scheduleAutoLock()
                }
            }
            // If an autofill or credential sheet stops while MainActivity is
            // backgrounded and no deadline was active yet, arm one so it stays bounded.
            val isCredentialSheet = Build.VERSION.SDK_INT >= Build.VERSION_CODES.UPSIDE_DOWN_CAKE &&
                (activity is CredentialCreateActivity || activity is CredentialGetActivity)
            if ((activity is AutofillActivity || activity is AutofillSaveActivity || isCredentialSheet) &&
                mainForegroundCount == 0 &&
                lockDeadlineMs == 0L
            ) {
                scheduleAutoLock()
            }
        }

        override fun onActivitySaveInstanceState(activity: Activity, outState: Bundle) {}
        override fun onActivityDestroyed(activity: Activity) {}
    }

    private companion object {
        const val AUTO_LOCK_MS = 5 * 60 * 1000L
        const val REQUEST_AUTO_LOCK = 9001
    }
}

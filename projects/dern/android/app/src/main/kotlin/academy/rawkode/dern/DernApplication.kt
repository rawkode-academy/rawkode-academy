package academy.rawkode.dern

import android.app.Application
import android.os.Handler
import android.os.Looper
import android.system.Os
import androidx.lifecycle.DefaultLifecycleObserver
import androidx.lifecycle.LifecycleOwner
import androidx.lifecycle.ProcessLifecycleOwner
import academy.rawkode.dern.autofill.LoginIndex
import academy.rawkode.dern.core.DernClient
import kotlinx.coroutines.MainScope
import kotlinx.coroutines.launch
import java.io.File

/**
 * Holds the one [DernClient] of the app, shared by the activity and the
 * autofill service so that unlocking once unlocks both.
 */
class DernApplication : Application() {
    lateinit var client: DernClient
        private set

    override fun onCreate() {
        super.onCreate()
        // The CUE evaluator writes each evaluation to a temporary directory
        // and CUE looks for its config and cache under HOME and XDG_*.
        // Android sets none of these to anywhere an app can write.
        val cache = cacheDir.path
        Os.setenv("TMPDIR", cache, true)
        Os.setenv("HOME", filesDir.path, true)
        Os.setenv("XDG_CONFIG_HOME", File(filesDir, "config").path, true)
        Os.setenv("XDG_CACHE_HOME", cache, true)
        Os.setenv("CUE_CACHE_DIR", File(cacheDir, "cue").path, true)
        client = DernClient(File(filesDir, "dern").path)
        ProcessLifecycleOwner.get().lifecycle.addObserver(autoLock)
    }

    /**
     * Locks Dern five minutes after its last screen (the app's or an
     * autofill one) leaves the foreground, so the autofill service cannot
     * keep handing out logins from a phone left unlocked.
     */
    private val autoLock = object : DefaultLifecycleObserver {
        private val handler = Handler(Looper.getMainLooper())
        private val lock = Runnable {
            MainScope().launch {
                client.lock()
                LoginIndex.clear()
            }
        }

        override fun onStart(owner: LifecycleOwner) = handler.removeCallbacks(lock)

        override fun onStop(owner: LifecycleOwner) {
            handler.postDelayed(lock, AUTO_LOCK_MS)
        }
    }

    private companion object {
        const val AUTO_LOCK_MS = 5 * 60 * 1000L
    }
}

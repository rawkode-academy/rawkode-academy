package academy.rawkode.dern

import android.app.Application
import android.system.Os
import academy.rawkode.dern.core.DernClient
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
    }
}

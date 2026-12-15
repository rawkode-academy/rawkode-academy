package academy.rawkode.sough

import android.app.Application
import kotlinx.coroutines.flow.MutableSharedFlow
import java.io.File

class SoughApplication : Application() {
    override fun onCreate() {
        super.onCreate()
        // Restore a chosen cadence if Android dropped the persisted job.
        runCatching { feedRefresh.reconcile() }
    }

    internal val feedRefresh by lazy { FeedRefreshScheduler(this) }
    internal val feedsRefreshed = MutableSharedFlow<Unit>()
    internal val briefings by lazy { AutoBriefings(this) }
    internal val playedEpisodes = MutableSharedFlow<String>()
    internal val queueChanged = MutableSharedFlow<Unit>()

    val soughDataDir: File by lazy {
        File(filesDir, "sough").apply { mkdirs() }
    }

    internal val runtime: SoughNativeRuntime by lazy {
        createNativeRuntime(soughDataDir)
    }
}

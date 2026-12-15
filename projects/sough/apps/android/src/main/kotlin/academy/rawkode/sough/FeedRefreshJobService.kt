package academy.rawkode.sough

import android.app.job.JobParameters
import android.app.job.JobService
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.CoroutineStart
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.Job
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.cancel
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext

class FeedRefreshJobService : JobService() {
    private val scope = CoroutineScope(SupervisorJob() + Dispatchers.Main.immediate)
    private var active: Pair<JobParameters, Job>? = null

    override fun onStartJob(params: JobParameters): Boolean {
        val app = application as SoughApplication
        val interval = params.extras.getInt(FeedRefreshScheduler.INTERVAL_KEY)
        val schedule = params.extras.getString(FeedRefreshScheduler.SCHEDULE_KEY) ?: return false
        val previous = active
        active = null
        previous?.second?.cancel()
        val run = scope.launch(start = CoroutineStart.LAZY) {
            try {
                val ran = withContext(Dispatchers.IO) {
                    app.feedRefresh.runScheduled(interval, schedule) { app.runtime.refreshFeedMetadata() }
                }
                if (ran) app.feedsRefreshed.emit(Unit)
            } catch (e: CancellationException) {
                throw e
            } catch (_: Exception) {
                // A failed poll is retried on the next regular window. Never log feed URLs.
            } finally {
                if (active?.first === params) {
                    active = null
                    jobFinished(params, false)
                }
            }
        }
        active = params to run
        run.start()
        return true
    }

    override fun onStopJob(params: JobParameters): Boolean {
        val run = active?.takeIf {
            it.first.jobId == params.jobId &&
                it.first.extras.getString(FeedRefreshScheduler.SCHEDULE_KEY) ==
                params.extras.getString(FeedRefreshScheduler.SCHEDULE_KEY)
        }
        if (run != null) {
            active = null
            run.second.cancel()
        }
        // The periodic job already has a future window. Off/replacement must not retry.
        return false
    }

    override fun onDestroy() {
        active = null
        scope.cancel()
        super.onDestroy()
    }
}

package academy.rawkode.sough

import android.app.job.JobInfo
import android.app.job.JobScheduler
import android.content.ComponentName
import android.content.Context
import android.os.PersistableBundle
import kotlinx.coroutines.sync.Mutex
import kotlinx.coroutines.sync.withLock

/** One device-local Android job, never a second application runtime. */
internal class FeedRefreshScheduler(context: Context) {
    private val jobScheduler = requireNotNull(context.getSystemService(JobScheduler::class.java))
    private val service = ComponentName(context, FeedRefreshJobService::class.java)
    private val preferences = context.getSharedPreferences("feed_refresh", Context.MODE_PRIVATE)
    private val refreshMutex = Mutex()

    val minutes: Int
        get() = preferences.getInt(INTERVAL_KEY, 0)

    fun reconcile() = schedule(minutes)

    fun setMinutes(minutes: Int) {
        require(minutes in INTERVALS)
        schedule(minutes)
        preferences.edit().putInt(INTERVAL_KEY, minutes).apply()
    }

    private fun schedule(minutes: Int) {
        val pending = jobScheduler.getPendingJob(JOB_ID)
        if (minutes == 0) {
            if (pending != null) jobScheduler.cancel(JOB_ID)
            return
        }
        if (pending?.extras?.getInt(INTERVAL_KEY) == minutes) return
        val job = JobInfo.Builder(JOB_ID, service)
            .setRequiredNetworkType(JobInfo.NETWORK_TYPE_ANY)
            .setRequiresBatteryNotLow(true)
            .setPeriodic(minutes * 60_000L)
            .setPersisted(true)
            .setExtras(PersistableBundle().apply { putInt(INTERVAL_KEY, minutes) })
            .build()
        check(jobScheduler.schedule(job) == JobScheduler.RESULT_SUCCESS)
    }

    fun recordSuccess() {
        preferences.edit().putLong("last_success_ms", System.currentTimeMillis()).apply()
    }

    fun recentWithin(intervalMinutes: Int): Boolean {
        val previous = preferences.getLong("last_success_ms", 0)
        val elapsed = System.currentTimeMillis() - previous
        return intervalMinutes > 0 && previous > 0 && elapsed >= 0 && elapsed < intervalMinutes * 60_000L
    }

    suspend fun <T> serially(block: suspend () -> T): T = refreshMutex.withLock { block() }

    /** Skip a periodic run if an explicit or very recent refresh already covered it. */
    suspend fun runScheduled(interval: Int, refresh: suspend () -> Boolean): Boolean {
        if (!refreshMutex.tryLock()) return false
        try {
            if (interval <= 0 || interval != minutes || recentWithin(15)) return false
            if (refresh()) recordSuccess()
            return true
        } finally {
            refreshMutex.unlock()
        }
    }

    companion object {
        // Stable across app updates; replacing a cadence replaces the existing job.
        const val JOB_ID = 1662109
        const val INTERVAL_KEY = "minutes"
        private val INTERVALS = setOf(0, 60, 360, 1440)
    }
}

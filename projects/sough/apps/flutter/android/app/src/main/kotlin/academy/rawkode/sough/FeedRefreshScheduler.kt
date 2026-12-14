package academy.rawkode.sough

import android.app.job.JobInfo
import android.app.job.JobScheduler
import android.content.ComponentName
import android.content.Context
import android.os.PersistableBundle
import java.util.UUID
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
            jobScheduler.cancel(JOB_ID)
            return
        }
        if (pending != null && pending.extras.getInt(INTERVAL_KEY) == minutes &&
            pending.extras.getString(SCHEDULE_KEY) != null
        ) return
        val job = JobInfo.Builder(JOB_ID, service)
            .setRequiredNetworkType(JobInfo.NETWORK_TYPE_ANY)
            .setRequiresBatteryNotLow(true)
            .setPeriodic(minutes * 60_000L)
            .setPersisted(true)
            .setExtras(PersistableBundle().apply {
                putInt(INTERVAL_KEY, minutes)
                putString(SCHEDULE_KEY, UUID.randomUUID().toString())
            })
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

    /** Return whether at least one feed completed. Failed feeds don't hide partial updates. */
    suspend fun runScheduled(
        interval: Int,
        schedule: String,
        refresh: suspend () -> BackgroundFeedRefreshResult,
    ): Boolean {
        if (!refreshMutex.tryLock()) return false
        try {
            val currentSchedule = jobScheduler.getPendingJob(JOB_ID)?.extras?.getString(SCHEDULE_KEY)
            if (interval <= 0 || interval != minutes || schedule != currentSchedule ||
                recentWithin(15)
            ) return false
            val result = refresh()
            if (result.allSucceeded) recordSuccess()
            return result.anySucceeded
        } finally {
            refreshMutex.unlock()
        }
    }

    companion object {
        // Stable across app updates; replacing a cadence replaces the existing job.
        const val JOB_ID = 1662109
        const val INTERVAL_KEY = "minutes"
        const val SCHEDULE_KEY = "schedule_token"
        private val INTERVALS = setOf(0, 60, 360, 1440)
    }
}

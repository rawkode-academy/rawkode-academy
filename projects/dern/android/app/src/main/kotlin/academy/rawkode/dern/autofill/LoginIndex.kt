package academy.rawkode.dern.autofill

import android.os.SystemClock
import academy.rawkode.dern.core.DernClient
import academy.rawkode.dern.core.DeviceStatus
import academy.rawkode.dern.core.LoginEntry
import kotlinx.coroutines.sync.Mutex
import kotlinx.coroutines.sync.withLock
import java.util.concurrent.atomic.AtomicLong

/**
 * The logins this device can read, without secrets, kept in memory while
 * Dern is unlocked so that autofill requests need no network. Never
 * written to disk.
 */
object LoginIndex {
    private const val MAX_AGE_MS = 5 * 60 * 1000L
    private val mutex = Mutex()
    private val generation = AtomicLong(0L)

    @Volatile
    private var entries: List<LoginEntry>? = null

    @Volatile
    private var loadedAt = 0L

    suspend fun get(client: DernClient): List<LoginEntry> = mutex.withLock {
        val startGen = generation.get()
        val cached = entries
        if (cached != null && SystemClock.elapsedRealtime() - loadedAt < MAX_AGE_MS) {
            return cached
        }
        val loaded = client.logins()
        if (generation.get() == startGen && client.status() == DeviceStatus.UNLOCKED) {
            entries = loaded
            loadedAt = SystemClock.elapsedRealtime()
        }
        loaded
    }

    /** Forgets the logins: on lock, and after anything is written. */
    fun clear() {
        generation.incrementAndGet()
        entries = null
        loadedAt = 0L
    }
}

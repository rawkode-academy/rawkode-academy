package academy.rawkode.dern.autofill

import android.os.SystemClock
import academy.rawkode.dern.core.DernClient
import academy.rawkode.dern.core.LoginEntry
import kotlinx.coroutines.sync.Mutex
import kotlinx.coroutines.sync.withLock

/**
 * The logins this device can read, without secrets, kept in memory while
 * Dern is unlocked so that autofill requests need no network. Never
 * written to disk.
 */
object LoginIndex {
    private const val MAX_AGE_MS = 5 * 60 * 1000L
    private val mutex = Mutex()
    private var entries: List<LoginEntry>? = null
    private var loadedAt = 0L

    suspend fun get(client: DernClient): List<LoginEntry> = mutex.withLock {
        val cached = entries
        if (cached != null && SystemClock.elapsedRealtime() - loadedAt < MAX_AGE_MS) return cached
        client.logins().also {
            entries = it
            loadedAt = SystemClock.elapsedRealtime()
        }
    }

    /** Forgets the logins: on lock, and after anything is written. */
    fun clear() {
        entries = null
    }
}

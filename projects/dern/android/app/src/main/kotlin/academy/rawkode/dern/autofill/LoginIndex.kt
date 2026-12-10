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

    /** What is loaded now, or nothing. */
    fun cached(): List<LoginEntry> = entries.orEmpty()

    /** Forgets the logins: on lock, and after anything is written. */
    fun clear() {
        entries = null
    }
}

/** The email addresses among [logins]' user names, most used first. No secrets. */
fun emailsOf(logins: List<LoginEntry>): List<String> =
    logins.mapNotNull { it.username?.trim() }
        .filter { it.matches(EMAIL) }
        .groupingBy { it.lowercase() }.eachCount()
        .entries.sortedByDescending { it.value }
        .map { it.key }

private val EMAIL = Regex("[^@\\s]+@[^@\\s]+\\.[^@\\s]+")

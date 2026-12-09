package academy.rawkode.dern.autofill

import android.os.SystemClock
import academy.rawkode.dern.core.CardEntry
import academy.rawkode.dern.core.DernClient
import academy.rawkode.dern.core.DeviceStatus
import academy.rawkode.dern.core.IdentityEntry
import academy.rawkode.dern.core.LoginEntry
import kotlinx.coroutines.sync.Mutex
import kotlinx.coroutines.sync.withLock
import java.util.concurrent.atomic.AtomicLong

/**
 * Non-secret autofill summaries (logins, payment cards, and identities)
 * kept in memory while Dern is unlocked so autofill queries need no network.
 * Never written to disk and cleared synchronously on lock or mutation.
 */
object LoginIndex {
    private const val MAX_AGE_MS = 5 * 60 * 1000L
    private val mutex = Mutex()
    private val generation = AtomicLong(0L)

    @Volatile
    private var entries: List<LoginEntry>? = null

    @Volatile
    private var cardEntries: List<CardEntry>? = null

    @Volatile
    private var identityEntries: List<IdentityEntry>? = null

    @Volatile
    private var loadedAt = 0L

    @Volatile
    private var cardsLoadedAt = 0L

    @Volatile
    private var identitiesLoadedAt = 0L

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

    suspend fun cards(client: DernClient): List<CardEntry> = mutex.withLock {
        val startGen = generation.get()
        val cached = cardEntries
        if (cached != null && SystemClock.elapsedRealtime() - cardsLoadedAt < MAX_AGE_MS) {
            return cached
        }
        val loaded = client.creditCards()
        if (generation.get() == startGen && client.status() == DeviceStatus.UNLOCKED) {
            cardEntries = loaded
            cardsLoadedAt = SystemClock.elapsedRealtime()
        }
        loaded
    }

    suspend fun identities(client: DernClient): List<IdentityEntry> = mutex.withLock {
        val startGen = generation.get()
        val cached = identityEntries
        if (cached != null && SystemClock.elapsedRealtime() - identitiesLoadedAt < MAX_AGE_MS) {
            return cached
        }
        val loaded = client.identities()
        if (generation.get() == startGen && client.status() == DeviceStatus.UNLOCKED) {
            identityEntries = loaded
            identitiesLoadedAt = SystemClock.elapsedRealtime()
        }
        loaded
    }

    /** Forgets all cached autofill entries: on lock, and after anything is written. */
    fun clear() {
        generation.incrementAndGet()
        entries = null
        cardEntries = null
        identityEntries = null
        loadedAt = 0L
        cardsLoadedAt = 0L
        identitiesLoadedAt = 0L
    }
}

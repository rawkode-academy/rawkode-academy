package academy.rawkode.dern.autofill

import android.os.SystemClock
import java.security.SecureRandom
import java.util.concurrent.ConcurrentHashMap

/** Pending autofill save credentials kept strictly in-process behind an opaque token. */
class PendingSave(
    val username: String?,
    val password: CharArray,
    val webDomain: String?,
    val webScheme: String?,
    val packageName: String?,
    val certSha256: String?,
    val pageTitle: String? = null,
    /** The page the app names, believed only once the user is known to trust the app. */
    val claimedPage: ClaimedPage? = null,
) {
    fun wipe() {
        password.fill('\u0000')
    }
}

/**
 * In-process ephemeral registry for autofill save requests so passwords are
 * never placed inside [android.app.PendingIntent] extras. Tokens are single-use,
 * expire after 5 minutes, and are wiped on lock.
 */
object PendingSaveRegistry {
    private const val TTL_MS = 5 * 60 * 1000L
    private const val MAX_ENTRIES = 16

    private data class Entry(val payload: PendingSave, val createdAtMs: Long)

    private val entries = ConcurrentHashMap<String, Entry>()
    private val rng = SecureRandom()

    fun put(payload: PendingSave): String {
        val now = SystemClock.elapsedRealtime()
        prune(now)
        while (entries.size >= MAX_ENTRIES) {
            val oldest = entries.entries.minByOrNull { it.value.createdAtMs } ?: break
            entries.remove(oldest.key)?.payload?.wipe()
        }
        val bytes = ByteArray(24)
        rng.nextBytes(bytes)
        val token = bytes.joinToString("") { "%02x".format(it) }
        entries[token] = Entry(payload, now)
        return token
    }

    fun take(token: String?): PendingSave? {
        if (token.isNullOrBlank()) return null
        val entry = entries.remove(token) ?: return null
        if (SystemClock.elapsedRealtime() - entry.createdAtMs > TTL_MS) {
            entry.payload.wipe()
            return null
        }
        return entry.payload
    }

    fun clear() {
        val keys = entries.keys.toList()
        for (k in keys) {
            entries.remove(k)?.payload?.wipe()
        }
    }

    private fun prune(now: Long) {
        val it = entries.entries.iterator()
        while (it.hasNext()) {
            val e = it.next()
            if (now - e.value.createdAtMs > TTL_MS) {
                it.remove()
                e.value.payload.wipe()
            }
        }
    }
}

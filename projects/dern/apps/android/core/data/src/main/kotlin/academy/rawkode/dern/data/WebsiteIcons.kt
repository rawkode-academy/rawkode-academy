package academy.rawkode.dern.data

import academy.rawkode.dern.LockStage
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow

/** Turns icon bytes from Rust into what the UI draws; `null` when they are not a usable image. */
fun interface IconDecoder<T : Any> {
    fun decode(bytes: ByteArray): T?
}

/**
 * Website icons over Rust's `website_icon` (S17). Rust owns the opt-in
 * (sealed in the keyring, off by default), the host policy and the fetch:
 * Kotlin has no favicon policy and opens no connection. With icons off,
 * [icon] answers `null` (the UI shows a monogram) without asking Rust for
 * an icon at all.
 *
 * Decoded icons live in an in-memory LRU of [capacity] entries, never on
 * disk (the icon set reveals the user's sites), cleared on every lock and
 * when icons are turned off.
 */
class WebsiteIcons<T : Any>(
    private val repository: DernRepository,
    private val lock: LockController,
    private val decoder: IconDecoder<T>,
    private val capacity: Int = DEFAULT_CAPACITY,
) {
    /** A decoded icon, or the knowledge that the item has none. */
    private class Entry<T>(val icon: T?)

    private val cache = object : LinkedHashMap<String, Entry<T>>(INITIAL_CAPACITY, LOAD_FACTOR, true) {
        override fun removeEldestEntry(eldest: MutableMap.MutableEntry<String, Entry<T>>): Boolean = size > capacity
    }

    private val enabledState = MutableStateFlow<Boolean?>(null)

    /** Whether icons are on, as Rust last said since the unlock; `null` before the first read. */
    val enabled: StateFlow<Boolean?> = enabledState.asStateFlow()

    init {
        lock.registerLockHook(LockStage.Caches, "website icons") {
            synchronized(cache) {
                enabledState.value = null
                cache.clear()
            }
        }
    }

    /** Reads the opt-in from Rust. */
    suspend fun refreshEnabled(): Boolean {
        val epoch = lock.lockEpoch.value
        val enabled = repository.websiteIconsEnabled()
        synchronized(cache) {
            if (lock.lockEpoch.value == epoch) {
                enabledState.value = enabled
            }
        }
        return enabled
    }

    /** Turns icons on or off in Rust; off drops every decoded icon. */
    suspend fun setEnabled(enabled: Boolean) {
        if (!enabled) {
            synchronized(cache) {
                enabledState.value = false
                cache.clear()
            }
        }
        val epoch = lock.lockEpoch.value
        repository.setWebsiteIconsEnabled(enabled)
        synchronized(cache) {
            if (lock.lockEpoch.value == epoch) {
                enabledState.value = enabled
                if (!enabled) cache.clear()
            }
        }
    }

    /**
     * The icon of [item] in [vault], or `null` for a monogram: when icons
     * are off, when the item has no public `https` URL, or when there is
     * no usable icon.
     */
    suspend fun icon(vault: String, item: String): T? {
        val on = synchronized(cache) { enabledState.value } ?: refreshEnabled()
        if (!on) return null
        val key = "$vault\u0000$item"
        synchronized(cache) { cache[key] }?.let { return it.icon }
        val epoch = lock.lockEpoch.value
        val bytes = repository.websiteIcon(vault, item)
        val icon = try {
            bytes?.let(decoder::decode)
        } catch (e: CancellationException) {
            throw e
        } catch (_: Exception) {
            null
        } finally {
            bytes?.fill(0)
        }
        // Not kept across a lock, nor once icons were turned off meanwhile.
        val cached = synchronized(cache) {
            if (lock.lockEpoch.value != epoch) throw DernFailure.Locked()
            if (enabledState.value != true) return@synchronized false
            cache[key] = Entry(icon)
            true
        }
        return if (cached) icon else null
    }

    /** Drops every decoded icon. */
    fun clear() {
        synchronized(cache) { cache.clear() }
    }

    /** How many items the cache holds an answer for. */
    val cachedCount: Int
        get() = synchronized(cache) { cache.size }

    companion object {
        /** The most decoded icons kept in memory. */
        const val DEFAULT_CAPACITY = 200

        private const val INITIAL_CAPACITY = 16
        private const val LOAD_FACTOR = 0.75f
    }
}

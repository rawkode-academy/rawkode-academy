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
    private val preferences: PreferencesStore,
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
            enabledState.value = null
            clear()
        }
    }

    /**
     * Not called: design-core S17 and WP-C5 keep icons off after the
     * upgrade, whatever the Flutter build stored, and the owner has not
     * decided otherwise (open question 6). Kept for that decision.
     *
     * Moves the Flutter build's explicit opt-in into Rust, once: a stored
     * `true` turns icons on in the keyring, and then the preference key is
     * deleted; a `false` key is just deleted, leaving Rust's default (off).
     * Needs the app unlocked; when Rust refuses, the key stays for the next
     * unlock.
     */
    suspend fun migrateLegacyOptIn() {
        if (!preferences.hasLegacyWebsiteIconsOptIn()) return
        if (preferences.legacyWebsiteIconsOptIn()) {
            repository.setWebsiteIconsEnabled(true)
            enabledState.value = true
        }
        preferences.forgetLegacyWebsiteIconsOptIn()
    }

    /** Reads the opt-in from Rust. */
    suspend fun refreshEnabled(): Boolean = repository.websiteIconsEnabled().also { enabledState.value = it }

    /** Turns icons on or off in Rust; off drops every decoded icon. */
    suspend fun setEnabled(enabled: Boolean) {
        if (!enabled) {
            enabledState.value = false
            clear()
        }
        repository.setWebsiteIconsEnabled(enabled)
        enabledState.value = enabled
    }

    /**
     * The icon of [item] in [vault], or `null` for a monogram: when icons
     * are off, when the item has no public `https` URL, or when there is
     * no usable icon.
     */
    suspend fun icon(vault: String, item: String): T? {
        val on = enabledState.value ?: refreshEnabled()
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
        if (lock.lockEpoch.value != epoch) throw DernFailure.Locked()
        if (enabledState.value != true) return null
        synchronized(cache) { cache[key] = Entry(icon) }
        return icon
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

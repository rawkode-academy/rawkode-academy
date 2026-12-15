package academy.rawkode.dern.data

import academy.rawkode.dern.LockStage
import academy.rawkode.dern.core.ClipboardStatus
import academy.rawkode.dern.core.SecretCopyKind
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow

/** A clock that never jumps: `SystemClock.elapsedRealtime` in the app. */
fun interface MonotonicClock {
    /** Milliseconds since some fixed point. */
    fun nowMillis(): Long
}

/**
 * The only copy API the screens use (S8). Rust owns the policy: it decides
 * whether a copy is a secret, writes it through the registered clipboard
 * sink marked sensitive, and wipes it after its TTL, on every lock and
 * after the process dies, unless the user replaced it. The app never picks
 * a TTL: [expiry] comes from what Rust returns.
 */
interface SensitiveClipboard {
    /**
     * When the live secret clip is wiped, in [MonotonicClock] milliseconds,
     * or `null` when no secret clip is live. Set from Rust's remaining TTL
     * after every copy and check; `null` after every lock.
     */
    val expiry: StateFlow<Long?>

    /** Copies an item field. Rust reads the value and decides whether it is a secret. */
    suspend fun copyField(vault: String, item: String, field: String)

    /**
     * Copies field [field] of an item's custom section [section], counted
     * from 0, while that position still holds section [sectionTitle] and
     * label [label], the field the user saw. Rust reads the value and
     * always copies it as a secret. The default refuses, so a clipboard
     * that cannot do this never copies in clear.
     */
    suspend fun copySectionField(
        vault: String,
        item: String,
        section: Int,
        field: Int,
        sectionTitle: String,
        label: String,
    ) {
        throw DernFailure.Failed("Copying a custom field is not available.")
    }

    /** Copies a secret that is not an item field: a TOTP code, generator output, a pairing ticket, a Shamir share. */
    suspend fun copySecret(kind: SecretCopyKind, value: String)

    /** Copies a public value: a URL, a trust anchor, a DID, a fingerprint. */
    suspend fun copyPublic(value: String)

    /** Wipes the live secret clip now, unless the user replaced it. */
    suspend fun clearNow()

    /** Has Rust wipe the secret clip if it is due, and refreshes [expiry]. */
    suspend fun refresh()
}

/**
 * [SensitiveClipboard] over the repository's WP-C3 calls. A copy that
 * finishes after a lock is wiped again: Rust's lock wipe may have run
 * before a copy that does not check the lock (a generated value or a
 * pairing ticket) wrote its clip.
 */
class RustSensitiveClipboard(
    private val repository: DernRepository,
    private val lock: LockController,
    private val clock: MonotonicClock,
) : SensitiveClipboard {
    private val deadline = MutableStateFlow<Long?>(null)

    override val expiry: StateFlow<Long?> = deadline.asStateFlow()

    init {
        // Rust wipes the clip in its own lock fan-out; the countdown goes too.
        lock.registerLockHook(LockStage.Caches, "clipboard countdown") { deadline.value = null }
    }

    override suspend fun copyField(vault: String, item: String, field: String) =
        copy { repository.copyItemField(vault, item, field) }

    override suspend fun copySectionField(
        vault: String,
        item: String,
        section: Int,
        field: Int,
        sectionTitle: String,
        label: String,
    ) = copy { repository.copyItemSectionField(vault, item, section, field, sectionTitle, label) }

    override suspend fun copySecret(kind: SecretCopyKind, value: String) =
        copy { repository.copySecret(kind, value) }

    override suspend fun copyPublic(value: String) = copy { repository.copyPublic(value) }

    override suspend fun clearNow() = publish(repository.clearClipboard())

    override suspend fun refresh() = publish(repository.expireClipboard())

    private suspend fun copy(block: suspend () -> ClipboardStatus) {
        val epoch = lock.lockEpoch.value
        val status = block()
        if (lock.lockEpoch.value != epoch) {
            deadline.value = null
            try {
                repository.clearClipboard()
            } catch (e: CancellationException) {
                throw e
            } catch (_: DernFailure) {
                // The record stays with Rust; the next start or lock wipes it.
            }
            throw DernFailure.Locked()
        }
        publish(status)
    }

    private fun publish(status: ClipboardStatus) {
        val seconds = status.expiresInSecs
        deadline.value = seconds?.let { clock.nowMillis() + it.toMillis() }
    }

    private fun ULong.toMillis(): Long =
        coerceAtMost((Long.MAX_VALUE / MILLIS_PER_SECOND / 2).toULong()).toLong() * MILLIS_PER_SECOND

    private companion object {
        const val MILLIS_PER_SECOND = 1_000L
    }
}

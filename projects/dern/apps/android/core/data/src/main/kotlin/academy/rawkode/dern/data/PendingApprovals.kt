package academy.rawkode.dern.data

import academy.rawkode.dern.LockStage
import android.os.Looper
import kotlinx.coroutines.CompletableDeferred
import kotlinx.coroutines.coroutineScope
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.flow.first
import kotlinx.coroutines.launch
import kotlinx.coroutines.runBlocking
import kotlinx.coroutines.withTimeoutOrNull
import kotlin.time.Duration
import kotlin.time.Duration.Companion.seconds

/**
 * What the user is asked to approve: a pairing code to compare, and who
 * asks, or a code to compare with another account's owner.
 */
data class ApprovalPrompt(
    /** The short authentication string both sides show. */
    val code: String,
    /** The new device's name, when a sponsor approves one. */
    val peerName: String? = null,
    /** The new device's kind (`full` or `machine`), when a sponsor approves one. */
    val peerKind: String? = null,
    /** The account (a DID) whose owner shows the same code, when confirming a teammate. */
    val account: String? = null,
)

/**
 * One question to the user, answered once. Answering after it resolved
 * (approved, rejected, timed out or locked) changes nothing.
 */
class PendingApproval internal constructor(val prompt: ApprovalPrompt) {
    private val decision = CompletableDeferred<Boolean>()

    /** Whether the question has been answered or abandoned. */
    val isResolved: Boolean
        get() = decision.isCompleted

    /** The user confirmed that the codes match. */
    fun approve() {
        decision.complete(true)
    }

    /** The user rejected, or the dialog went away. */
    fun reject() {
        decision.complete(false)
    }

    internal suspend fun await(): Boolean = decision.await()
}

/**
 * Rust's blocking approval callbacks (`approve_pairing_code`, the sponsor's
 * `approve`) wait here on Rust's worker thread while the UI shows
 * [current]. An approval resolves as refused when the user rejects, when
 * [timeout] passes and on every lock, so a pairing code can never be
 * accepted after a lock and a worker never waits forever with no UI. Rust
 * refuses an approval that resolves after a lock too; this is the client's
 * half: a [LockStage.Approvals] hook refuses whatever is pending, and the
 * request also watches the epoch.
 */
class PendingApprovals(
    private val lock: LockController,
    private val timeout: Duration = DEFAULT_TIMEOUT,
) {
    private val pending = MutableStateFlow<PendingApproval?>(null)

    init {
        lock.registerLockHook(LockStage.Approvals, "pending approvals") { rejectAll() }
    }

    /** The question the UI should show, or `null`. */
    val current: StateFlow<PendingApproval?> = pending.asStateFlow()

    /**
     * Shows [prompt] and blocks the calling worker thread until the user
     * answers, the timeout passes or Dern locks. Refuses at once on the
     * main thread, which must never block.
     */
    fun request(prompt: ApprovalPrompt): Boolean {
        if (isMainThread()) return false
        val startEpoch = lock.lockEpoch.value
        val approval = PendingApproval(prompt)
        pending.value = approval
        return try {
            runBlocking {
                withTimeoutOrNull(timeout) {
                    coroutineScope {
                        val lockWatch = launch {
                            lock.lockEpoch.first { it != startEpoch }
                            approval.reject()
                        }
                        val approved = approval.await()
                        lockWatch.cancel()
                        approved && lock.lockEpoch.value == startEpoch
                    }
                } ?: false
            }
        } finally {
            approval.reject()
            pending.compareAndSet(approval, null)
        }
    }

    /** Refuses whatever is pending, as a lock does. */
    fun rejectAll() {
        pending.value?.reject()
    }

    private fun isMainThread(): Boolean =
        runCatching { Looper.getMainLooper()?.thread === Thread.currentThread() }.getOrDefault(false)

    companion object {
        /** How long a pairing code waits for the user. */
        val DEFAULT_TIMEOUT: Duration = 120.seconds
    }
}

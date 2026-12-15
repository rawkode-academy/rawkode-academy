package academy.rawkode.dern.data

import academy.rawkode.dern.LockStage
import academy.rawkode.dern.core.DeviceStatus
import academy.rawkode.dern.core.DeviceSummary
import academy.rawkode.dern.security.SecretInput
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.CompletableDeferred
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.CoroutineStart
import kotlinx.coroutines.Job
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.flow.update
import kotlinx.coroutines.launch
import java.util.concurrent.atomic.AtomicReference

/** Where adding a device stands, as this phone (the sponsor) sees it. */
sealed interface SponsorState {
    /** Whether the session ended: nothing more happens in it. */
    val isFinished: Boolean
        get() = false

    /** Re-authenticating, then opening the pairing mailbox. */
    data object Starting : SponsorState

    /**
     * Waiting for the new device. [ticket] is the pairing ticket to show as
     * a QR code, or `null` when the user pasted the new device's ticket.
     */
    class WaitingForPeer(val ticket: String?) : SponsorState {
        // The ticket holds the pairing secret: never in a log or a crash report.
        override fun toString(): String = "WaitingForPeer(ticket=${if (ticket == null) "none" else "hidden"})"
    }

    /**
     * The new device [peerName] ([peerKind], `full` or `machine`) connected:
     * the user compares [code] with the one it shows, then approves or
     * rejects.
     */
    class AwaitingApproval(
        val ticket: String?,
        val peerName: String,
        val peerKind: String,
        val code: String,
    ) : SponsorState {
        override fun toString(): String = "AwaitingApproval(peerName=$peerName, peerKind=$peerKind)"
    }

    /** The device was added, and the vault keys were wrapped for it. */
    data class Added(val device: DeviceSummary) : SponsorState {
        override val isFinished: Boolean
            get() = true
    }

    /** Adding the device failed; [message] is safe to show. */
    data class Failed(val message: String) : SponsorState {
        override val isFinished: Boolean
            get() = true
    }

    /** The user rejected the new device: the codes did not match. */
    data object Rejected : SponsorState {
        override val isFinished: Boolean
            get() = true
    }

    /** The user cancelled, Dern locked or another session replaced this one. */
    data object Cancelled : SponsorState {
        override val isFinished: Boolean
            get() = true
    }
}

/**
 * What a sponsor session needs from Rust: the device status, and the
 * add-device call itself behind a fresh re-authentication.
 */
interface SponsorBackend {
    /** Not set up, locked or unlocked, after Rust's lazy deadline check. */
    suspend fun status(): DeviceStatus

    /**
     * Re-authenticates for [ReauthenticationScope.AddDevice] with
     * [passphrase] (`null` for a device key), then adds a device with the
     * Rust ticket. [onStarted] receives the ticket to show, or `null` when
     * the user brought [ticket]; the pairing code goes to [PendingApprovals].
     */
    suspend fun addDevice(passphrase: SecretInput?, ticket: String?, onStarted: (shownTicket: String?) -> Unit): DeviceSummary
}

/** [SponsorBackend] over the repository: every add-device call takes a fresh Rust ticket. */
class RepositorySponsorBackend(
    private val repository: DernRepository,
    private val protection: ProtectionProvider,
) : SponsorBackend {
    override suspend fun status(): DeviceStatus = repository.status()

    override suspend fun addDevice(
        passphrase: SecretInput?,
        ticket: String?,
        onStarted: (shownTicket: String?) -> Unit,
    ): DeviceSummary = protection.withReauthentication(ReauthenticationScope.AddDevice, passphrase) { reauthentication ->
        if (ticket != null) onStarted(null)
        repository.addDevice(reauthentication, ticket) { shown -> onStarted(shown) }
    }
}

/**
 * One attempt to add a device, started by [SponsorSessions.start].
 *
 * @property lockEpoch the lock epoch it started in; it is dead once the
 *   epoch moves.
 */
class SponsorSession internal constructor(val lockEpoch: Long) {
    private val mutableState = MutableStateFlow<SponsorState>(SponsorState.Starting)

    /** Where the session stands. Once finished, it never changes again. */
    val state: StateFlow<SponsorState> = mutableState.asStateFlow()

    /** Completes with the added device, or fails with a [DernFailure]. */
    internal val result = CompletableDeferred<DeviceSummary>()

    @Volatile
    internal var job: Job? = null

    @Volatile
    private var ticket: String? = null

    @Volatile
    private var approval: PendingApproval? = null

    internal fun started(shownTicket: String?) {
        ticket = shownTicket
        mutableState.update { if (it is SponsorState.Starting) SponsorState.WaitingForPeer(shownTicket) else it }
    }

    /** Rust asked to approve the new device: the codes go on screen. */
    internal fun awaitApproval(pending: PendingApproval) {
        val prompt = pending.prompt
        approval = pending
        mutableState.update {
            if (it.isFinished) {
                it
            } else {
                SponsorState.AwaitingApproval(ticket, prompt.peerName.orEmpty(), prompt.peerKind ?: "full", prompt.code)
            }
        }
        // A session that finished meanwhile never leaves Rust waiting.
        if (mutableState.value.isFinished) pending.reject()
    }

    /** Hands the user's approval to Rust's waiting callback. False when nothing is waiting. */
    internal fun approvePending(): Boolean {
        val pending = approval ?: return false
        if (pending.isResolved || mutableState.value !is SponsorState.AwaitingApproval) return false
        pending.approve()
        return true
    }

    internal fun added(device: DeviceSummary) {
        finish(SponsorState.Added(device))
        result.complete(device)
    }

    internal fun failed(failure: DernFailure) {
        finish(SponsorState.Failed(failure.userMessage))
        result.completeExceptionally(failure)
    }

    internal fun rejected() = end(SponsorState.Rejected, DernFailure.Failed(REJECTED_TEXT))

    internal fun cancel(failure: DernFailure = DernFailure.Failed(CANCELLED_TEXT)) = end(SponsorState.Cancelled, failure)

    /** Ends the session as [final]: Rust's waiting callback is refused and the call is cancelled. */
    private fun end(final: SponsorState, failure: DernFailure) {
        finish(final)
        approval?.reject()
        job?.cancel()
        result.completeExceptionally(failure)
    }

    private fun finish(final: SponsorState) {
        mutableState.update { if (it.isFinished) it else final }
    }

    internal companion object {
        const val REJECTED_TEXT = "The new device was rejected."
        const val CANCELLED_TEXT = "Adding the device was cancelled."
    }
}

/**
 * The sponsor side of adding a device, ported from the Flutter
 * dispatcher's `PendingSponsorSession` and `liveSponsor`: at most one
 * session at a time, which is cancelled on every lock and refuses an
 * approval once Dern locked or Rust reports it locked. Rust refuses a late
 * approval too (`wait_for_approval` checks the lock generation); this is
 * the client's half.
 */
class SponsorSessions(
    private val backend: SponsorBackend,
    private val approvals: PendingApprovals,
    private val lock: LockController,
    private val scope: CoroutineScope,
) {
    private val active = AtomicReference<SponsorSession?>(null)

    init {
        lock.registerLockHook(LockStage.Approvals, "sponsor session") {
            active.getAndSet(null)?.cancel(DernFailure.Locked())
        }
    }

    /**
     * Starts adding a device, replacing any session in progress. The
     * re-authentication for [ReauthenticationScope.AddDevice] runs first,
     * with [passphrase] (wiped once used) or a device-key prompt: no ticket
     * is shown and no mailbox opened without it. [ticket] is the new
     * device's pairing ticket when the user pasted one.
     */
    fun start(passphrase: SecretInput?, ticket: String?): SponsorSession {
        active.getAndSet(null)?.cancel()
        val session = SponsorSession(lock.lockEpoch.value)
        val pasted = ticket?.trim()?.takeIf { it.isNotEmpty() }
        val job = scope.launch(start = CoroutineStart.LAZY) {
            val watch = launch {
                approvals.current.collect { pending ->
                    if (pending != null && pending.prompt.peerName != null && !pending.isResolved) {
                        session.awaitApproval(pending)
                    }
                }
            }
            try {
                session.added(backend.addDevice(passphrase, pasted, session::started))
            } catch (e: CancellationException) {
                session.cancel()
                throw e
            } catch (e: DernFailure) {
                session.failed(e)
            } catch (_: Exception) {
                session.failed(DernFailure.Failed(DernFailure.GENERIC_TEXT))
            } finally {
                watch.cancel()
                active.compareAndSet(session, null)
            }
        }
        // A session cancelled before its job ran still wipes the passphrase.
        job.invokeOnCompletion { passphrase?.wipe() }
        session.job = job
        active.set(session)
        // A lock between the epoch read above and here already ran its hook.
        if (lock.lockEpoch.value != session.lockEpoch) {
            active.compareAndSet(session, null)
            session.cancel(DernFailure.Locked())
        }
        job.start()
        return session
    }

    /**
     * The session in progress while Dern has stayed unlocked since it
     * started (the lock epoch did not move and Rust reports
     * [DeviceStatus.UNLOCKED]); otherwise it is cancelled and `null`
     * returned. The add-device screen polls this.
     */
    suspend fun live(): SponsorSession? {
        val session = active.get() ?: return null
        val unlocked = session.lockEpoch == lock.lockEpoch.value && try {
            backend.status() == DeviceStatus.UNLOCKED
        } catch (e: CancellationException) {
            throw e
        } catch (_: Exception) {
            false
        }
        if (unlocked && session.lockEpoch == lock.lockEpoch.value) return session
        active.compareAndSet(session, null)
        session.cancel(DernFailure.Locked())
        return null
    }

    /**
     * Approves [session]'s new device once the user compared the codes,
     * and returns it once its vault keys are wrapped. Refused with
     * [DernFailure.Locked] once Dern locked since the session started: the
     * session kept the engine it started with, and approving wraps every
     * vault key for the new device.
     */
    suspend fun approve(session: SponsorSession): DeviceSummary {
        if (live() !== session || session.lockEpoch != lock.lockEpoch.value) {
            session.cancel(DernFailure.Locked())
            throw DernFailure.Locked()
        }
        if (!session.approvePending()) {
            // A session Rust already ended reports how it ended.
            if (session.state.value.isFinished) return session.result.await()
            throw DernFailure.Failed(NOTHING_TO_APPROVE_TEXT)
        }
        return try {
            session.result.await()
        } finally {
            active.compareAndSet(session, null)
        }
    }

    /** Rejects [session]'s new device: the codes did not match. */
    fun reject(session: SponsorSession) {
        active.compareAndSet(session, null)
        session.rejected()
    }

    /** Cancels the session in progress, if any. */
    fun cancel() {
        active.getAndSet(null)?.cancel()
    }

    private companion object {
        const val NOTHING_TO_APPROVE_TEXT = "The new device has not connected yet."
    }
}

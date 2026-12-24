package academy.rawkode.dern.feature.passkeys

import academy.rawkode.dern.core.PasskeyChoice
import academy.rawkode.dern.core.PasskeyChoiceResult
import academy.rawkode.dern.core.ReceivedPasskey
import academy.rawkode.dern.data.DernFailure
import academy.rawkode.dern.data.DernRepository
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Job
import kotlinx.coroutines.NonCancellable
import kotlinx.coroutines.async
import kotlinx.coroutines.cancelAndJoin
import kotlinx.coroutines.delay
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext

/** Asks Android for the passkeys of another password manager. */
fun interface PasskeyTransferSource {
    /**
     * Opens the other app and waits for it. Returns the FIDO CXF document it
     * sent, for the caller to wipe, or `null` when the user cancelled. Fails
     * with a [DernFailure] that says why nothing arrived.
     */
    suspend fun receive(): ByteArray?
}

/** Where a transfer from another password manager stands. */
sealed interface PasskeyTransferState {
    /** None is under way, and nothing waits. */
    data object Idle : PasskeyTransferState

    /** The other app is open. */
    data object Receiving : PasskeyTransferState

    /** [count] passkeys arrived and wait for a vault. */
    data class Waiting(val count: Int) : PasskeyTransferState

    /** The last transfer brought nothing, or what it brought is gone; [message] says why, until it was read. */
    data class Ended(val message: String) : PasskeyTransferState
}

/**
 * Passkeys on their way from another password manager into vaults.
 *
 * It belongs to the process, not to a session: the other app covers Dern
 * while it sends them, which can lock it. Rust holds what arrived, in memory,
 * for ten minutes after a lock; only the number is known while locked.
 */
interface PasskeyTransfers {
    /** Where the transfer stands. Holds nothing about the passkeys but their number. */
    val state: StateFlow<PasskeyTransferState>

    /**
     * Opens the other app, unless passkeys still wait. A transfer whose
     * window went away without an answer is given up for the new one.
     */
    fun start()

    /** The user read why the last transfer [ended][PasskeyTransferState.Ended]. */
    fun acknowledge()

    /** Checks whether the passkeys are still there; returns whether any wait. */
    suspend fun refresh(): Boolean

    /** The passkeys that wait. Needs an unlocked session. */
    suspend fun received(): List<ReceivedPasskey>

    /** Saves each chosen passkey in its vault. What could not be saved still waits. */
    suspend fun save(choices: List<PasskeyChoice>): List<PasskeyChoiceResult>

    /** Wipes the passkeys that still wait. The other app keeps its own. */
    suspend fun forget()
}

/** [PasskeyTransfers] over [source] and the repository, running in the process's [scope]. */
class RepositoryPasskeyTransfers(
    private val repository: DernRepository,
    private val source: PasskeyTransferSource,
    private val scope: CoroutineScope,
) : PasskeyTransfers {
    private val mutableState = MutableStateFlow<PasskeyTransferState>(PasskeyTransferState.Idle)
    private var transfer: Job? = null
    private var watch: Job? = null

    override val state: StateFlow<PasskeyTransferState> = mutableState.asStateFlow()

    @Synchronized
    override fun start() {
        if (mutableState.value is PasskeyTransferState.Waiting) return
        val previous = transfer
        transfer = scope.launch {
            previous?.cancelAndJoin()
            // The one before may have arrived after all.
            if (mutableState.value is PasskeyTransferState.Waiting) return@launch
            mutableState.value = PasskeyTransferState.Receiving
            var ended: PasskeyTransferState = PasskeyTransferState.Idle
            try {
                ended = receive()
            } catch (e: DernFailure) {
                ended = PasskeyTransferState.Ended(e.userMessage)
            } finally {
                mutableState.value = ended
            }
            if (ended is PasskeyTransferState.Waiting) watchForTheEnd()
        }
    }

    override fun acknowledge() {
        val before = mutableState.value
        if (before is PasskeyTransferState.Ended) mutableState.compareAndSet(before, PasskeyTransferState.Idle)
    }

    private suspend fun receive(): PasskeyTransferState {
        val document = source.receive() ?: return PasskeyTransferState.Idle
        // What arrived is never dropped halfway: the user would have to send it again.
        val count = withContext(NonCancellable) {
            try {
                repository.receivePasskeys(document)
            } catch (_: DernFailure) {
                throw DernFailure.Failed(UNREADABLE_TEXT)
            } finally {
                document.fill(0)
            }
        }
        return if (count == 0) PasskeyTransferState.Ended(NONE_TEXT) else PasskeyTransferState.Waiting(count)
    }

    /** Notices when Rust has wiped what waited, so that no screen goes on promising it. */
    private fun watchForTheEnd() {
        watch?.cancel()
        watch = scope.launch {
            while (true) {
                val waiting = try {
                    refresh()
                } catch (_: DernFailure) {
                    true
                }
                if (!waiting) return@launch
                delay(WATCH_INTERVAL_MS)
            }
        }
    }

    override suspend fun refresh(): Boolean {
        val before = mutableState.value as? PasskeyTransferState.Waiting ?: return false
        val count = repository.receivedPasskeyCount()
        val after = if (count == 0) PasskeyTransferState.Ended(EXPIRED_TEXT) else PasskeyTransferState.Waiting(count)
        // A save or a new transfer that got in between knows better.
        mutableState.compareAndSet(before, after)
        return mutableState.value is PasskeyTransferState.Waiting
    }

    override suspend fun received(): List<ReceivedPasskey> = repository.receivedPasskeys()

    // In the process's scope: leaving the screen must not stop it halfway.
    override suspend fun save(choices: List<PasskeyChoice>): List<PasskeyChoiceResult> = scope.async {
        val results = repository.importReceivedPasskeys(choices)
        settle(repository.receivedPasskeyCount())
        results
    }.await()

    override suspend fun forget() {
        repository.discardReceivedPasskeys()
        settle(0)
    }

    private fun settle(count: Int) {
        mutableState.value =
            if (count == 0) PasskeyTransferState.Idle else PasskeyTransferState.Waiting(count)
    }

    companion object {
        private const val WATCH_INTERVAL_MS = 30_000L

        internal const val NONE_TEXT = "The other app sent no passkeys."
        internal const val UNREADABLE_TEXT = "Dern could not read what the other app sent. Nothing was saved."
        internal const val EXPIRED_TEXT =
            "The passkeys waited too long and Dern forgot them. Nothing was saved. " +
                "The other app still has them, so you can transfer them again."
    }
}

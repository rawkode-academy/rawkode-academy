package academy.rawkode.dern.root

import academy.rawkode.dern.core.DeviceStatus
import academy.rawkode.dern.data.DernFailure
import academy.rawkode.dern.data.LockController
import androidx.lifecycle.ViewModel
import androidx.lifecycle.ViewModelProvider
import androidx.lifecycle.viewModelScope
import androidx.lifecycle.viewmodel.initializer
import androidx.lifecycle.viewmodel.viewModelFactory
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.Job
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.launch

/** Which graph the root shows. */
sealed interface Root {
    /** Waiting for the first status read, or for an account switch: the shield shows. */
    data object Loading : Root

    /** Nothing is stored: the onboarding graph. */
    data object NotSetUp : Root

    /** A keyring is stored and locked: the lock screen. */
    data object Locked : Root

    /** Unlocked: the unlocked graph, in [session]. */
    data class Unlocked(val session: SessionHolder) : Root
}

/**
 * The root's state.
 *
 * @property root the graph to show.
 * @property epoch the lock epoch [root] was decided in. While it differs
 *   from the controller's current epoch a lock has not reached the root
 *   yet, and the window shows the privacy shield.
 */
data class RootUiState(val root: Root, val epoch: Long)

/**
 * Picks the root graph from the device status, the lock epoch and the
 * active account, and owns the unlocked session's [SessionHolder].
 *
 * Activity-scoped, so it survives rotation. Every lock reaches it through
 * the epoch, on the main thread, and ends the session at once: the store is
 * cleared and the back stack emptied whether or not the activity is
 * started, because composition does not run while it is stopped. A refresh
 * whose answer arrives after a newer lock is dropped.
 */
class RootViewModel(
    private val source: RootSource,
    private val lock: LockController,
) : ViewModel() {
    private val mutableState = MutableStateFlow(RootUiState(Root.Loading, lock.lockEpoch.value))

    /** The root graph to show. */
    val state: StateFlow<RootUiState> = mutableState.asStateFlow()

    /** The unlocked session, while there is one. */
    var session: SessionHolder? = null
        private set

    private var seenEpoch = lock.lockEpoch.value
    private var refreshJob: Job? = null

    init {
        viewModelScope.launch {
            lock.lockEpoch.collect(::onEpoch)
        }
        viewModelScope.launch {
            source.sessionExpiries.collect(::onSessionExpired)
        }
        refresh()
    }

    /**
     * Reads the status again and moves the root to match: on every start
     * of the activity, after an account switch and after a repository call
     * failed with [DernFailure.Locked].
     */
    fun refresh() {
        refreshJob?.cancel()
        refreshJob = viewModelScope.launch {
            val epoch = lock.lockEpoch.value
            val resolved = resolve()
            // A lock while Rust answered: the epoch collector ends the
            // session and refreshes again.
            if (lock.lockEpoch.value != epoch || epoch != seenEpoch) return@launch
            apply(resolved, epoch)
        }
    }

    /**
     * Ends the session: clears its ViewModels and back stack, and shows the
     * lock screen until the next refresh says otherwise. Main thread.
     */
    fun endSession() {
        session?.end()
        session = null
        if (mutableState.value.root is Root.Unlocked) {
            mutableState.value = RootUiState(Root.Locked, mutableState.value.epoch)
        }
    }

    /**
     * Switches the active account to [did]. The current session ends first,
     * so the old account's decrypted state is gone before the switch runs;
     * the new account gets a new session.
     */
    fun switchAccount(did: String, onFailure: (DernFailure) -> Unit = {}) {
        refreshJob?.cancel()
        endSession()
        mutableState.value = RootUiState(Root.Loading, lock.lockEpoch.value)
        viewModelScope.launch {
            try {
                source.switchAccount(did)
            } catch (e: CancellationException) {
                throw e
            } catch (e: DernFailure) {
                onFailure(e)
            }
            refresh()
        }
    }

    /**
     * A repository call started in lock epoch [epoch] failed with
     * [DernFailure.SessionExpired]: show the banner, keep the root. A
     * failure from before the last lock belongs to a session that is gone.
     */
    fun onSessionExpired(epoch: Long = lock.lockEpoch.value) {
        val current = session ?: return
        if (current.isActive && current.epoch == epoch) current.sessionExpired = true
    }

    /**
     * Signs the active account in again from the banner or Account &
     * Security. The keyring stays unlocked and the root does not change;
     * success hides the banner, and a failure shows in the session.
     */
    fun signInAgain() {
        val current = session ?: return
        if (!current.isActive || current.signingIn) return
        current.signingIn = true
        current.signInMessage = null
        viewModelScope.launch {
            try {
                source.reauthorize()
                current.sessionExpired = false
            } catch (e: CancellationException) {
                throw e
            } catch (e: DernFailure) {
                if (current.isActive) current.signInMessage = e.userMessage
            } finally {
                current.signingIn = false
            }
        }
    }

    override fun onCleared() {
        session?.end()
        session = null
    }

    private fun onEpoch(epoch: Long) {
        if (epoch == seenEpoch) return
        seenEpoch = epoch
        refreshJob?.cancel()
        session?.end()
        session = null
        // A lock always leaves the unlocked graph; the refresh tells a
        // locked device from one an account reset left not set up.
        mutableState.value = RootUiState(Root.Locked, epoch)
        refresh()
    }

    private suspend fun resolve(): Resolved = try {
        when (source.status()) {
            DeviceStatus.NOT_SET_UP -> Resolved.NotSetUp
            DeviceStatus.LOCKED -> Resolved.Locked
            DeviceStatus.UNLOCKED -> Resolved.Unlocked(source.activeAccountDid())
        }
    } catch (e: CancellationException) {
        throw e
    } catch (_: DernFailure) {
        // Locked, or a status Rust could not give: the lock screen is the
        // safe answer, and unlocking reads the status again.
        Resolved.Locked
    }

    private fun apply(resolved: Resolved, epoch: Long) {
        val root = when (resolved) {
            Resolved.NotSetUp -> Root.NotSetUp.also { endSession() }
            Resolved.Locked -> Root.Locked.also { endSession() }
            is Resolved.Unlocked -> {
                val current = session
                val holder = if (current != null && current.isActive && current.did == resolved.did && current.epoch == epoch) {
                    current
                } else {
                    current?.end()
                    SessionHolder(epoch, resolved.did)
                }
                session = holder
                Root.Unlocked(holder)
            }
        }
        mutableState.value = RootUiState(root, epoch)
    }

    private sealed interface Resolved {
        data object NotSetUp : Resolved

        data object Locked : Resolved

        data class Unlocked(val did: String) : Resolved
    }

    companion object {
        /** Builds the root ViewModel over [dependencies]. */
        fun factory(dependencies: RootDependencies): ViewModelProvider.Factory = viewModelFactory {
            initializer { RootViewModel(dependencies.rootSource, dependencies.lockController) }
        }
    }
}

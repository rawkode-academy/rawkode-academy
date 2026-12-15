package academy.rawkode.dern.feature.lock

import academy.rawkode.dern.core.UnlockMethod
import academy.rawkode.dern.data.DernFailure
import academy.rawkode.dern.security.SecretInput
import androidx.lifecycle.ViewModel
import androidx.lifecycle.ViewModelProvider
import androidx.lifecycle.viewModelScope
import androidx.lifecycle.viewmodel.initializer
import androidx.lifecycle.viewmodel.viewModelFactory
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.Job
import kotlinx.coroutines.channels.Channel
import kotlinx.coroutines.flow.Flow
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.flow.receiveAsFlow
import kotlinx.coroutines.flow.update
import kotlinx.coroutines.launch

/**
 * What the lock screen needs from the app: how the stored keyring is
 * sealed, and opening it. `:app` implements it over `ProtectionProvider`
 * (a fresh device-key prompt every time, the passphrase checked and counted
 * by Rust), so the screen's tests run without the Rust core.
 */
interface UnlockSource {
    /** How the stored keyring is sealed. */
    suspend fun unlockMethod(): UnlockMethod

    /**
     * Opens the keyring with [method]: the device key behind a prompt, or
     * [passphrase], which is wiped whatever the result. Throws a
     * [DernFailure] with user-safe text, Rust's wrong-secret backoff among
     * them, when the keyring stays locked.
     */
    suspend fun unlock(method: UnlockMethod, passphrase: SecretInput?)
}

/**
 * The lock screen's state.
 *
 * @property method how the keyring opens; `null` until it is known.
 * @property unlocking true while an unlock runs: the controls are disabled.
 * @property message why the last unlock failed, as Rust worded it (a wrong
 *   passphrase, or how long its backoff still makes the user wait).
 */
data class LockUiState(
    val method: UnlockMethod? = null,
    val unlocking: Boolean = false,
    val message: String? = null,
)

/** What the user does on the lock screen. */
sealed interface LockEvent {
    /** The screen appeared: read how the keyring opens. */
    data object Load : LockEvent

    /** Unlock with [passphrase], read from the field and already cleared from it. */
    class UnlockWithPassphrase(val passphrase: SecretInput) : LockEvent {
        override fun toString(): String = "UnlockWithPassphrase($passphrase)"
    }

    /** Unlock with the device key, behind a biometric or screen-lock prompt. */
    data object UnlockWithDeviceKey : LockEvent
}

/** One-shot results of the lock screen. */
sealed interface LockEffect {
    /** The keyring is open: the root reads the status again and starts a new session. */
    data object Unlocked : LockEffect
}

/**
 * The lock screen's logic. It holds no secret: a passphrase arrives as a
 * [SecretInput], goes to [UnlockSource.unlock] and is wiped whatever
 * happens, also when an unlock is already running. Its failures are shown
 * as Rust words them, and nothing here counts or delays attempts: Rust's
 * wrong-secret limiter does, on the boot clock.
 */
class LockViewModel(private val source: UnlockSource) : ViewModel() {
    private val mutableState = MutableStateFlow(LockUiState())

    /** What the screen draws. */
    val state: StateFlow<LockUiState> = mutableState.asStateFlow()

    private val effectChannel = Channel<LockEffect>(Channel.BUFFERED)

    /** One-shot results, collected by the screen. */
    val effects: Flow<LockEffect> = effectChannel.receiveAsFlow()

    private var loadJob: Job? = null
    private var unlockJob: Job? = null

    /** Handles [event]. */
    fun onEvent(event: LockEvent) {
        when (event) {
            LockEvent.Load -> load()
            is LockEvent.UnlockWithPassphrase -> unlock(UnlockMethod.PASSPHRASE, event.passphrase)
            LockEvent.UnlockWithDeviceKey -> unlock(UnlockMethod.DEVICE_KEY, null)
        }
    }

    private fun load() {
        if (unlockJob?.isActive == true) return
        loadJob?.cancel()
        loadJob = viewModelScope.launch {
            val method = try {
                source.unlockMethod()
            } catch (e: CancellationException) {
                throw e
            } catch (_: Exception) {
                // Rust could not say: the passphrase field is the answer
                // that never prompts for a key that may not exist, and Rust
                // refuses a wrong protection with its own message.
                UnlockMethod.PASSPHRASE
            }
            mutableState.update { it.copy(method = method) }
        }
    }

    private fun unlock(method: UnlockMethod, passphrase: SecretInput?) {
        if (unlockJob?.isActive == true) {
            passphrase?.wipe()
            return
        }
        loadJob?.cancel()
        mutableState.update { it.copy(method = method, unlocking = true, message = null) }
        unlockJob = viewModelScope.launch {
            try {
                source.unlock(method, passphrase)
                mutableState.value = LockUiState(method = method)
                effectChannel.send(LockEffect.Unlocked)
            } catch (e: CancellationException) {
                throw e
            } catch (e: DernFailure) {
                mutableState.update { it.copy(unlocking = false, message = e.userMessage) }
            } catch (_: Exception) {
                mutableState.update { it.copy(unlocking = false, message = GENERIC_FAILURE_TEXT) }
            } finally {
                passphrase?.wipe()
                mutableState.update { it.copy(unlocking = false) }
            }
        }
    }

    companion object {
        /** Shown for a failure that carries no user-safe text. */
        const val GENERIC_FAILURE_TEXT = "Dern could not unlock. Try again."

        /** Builds the lock screen's ViewModel over [source]. */
        fun factory(source: UnlockSource): ViewModelProvider.Factory = viewModelFactory {
            initializer { LockViewModel(source) }
        }
    }
}

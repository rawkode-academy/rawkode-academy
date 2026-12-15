package academy.rawkode.dern.purge

import academy.rawkode.dern.core.PdsPurgeSummary
import academy.rawkode.dern.data.DernFailure
import academy.rawkode.dern.data.ReauthenticationMethod
import academy.rawkode.dern.security.SecretInput
import academy.rawkode.dern.ui.text.typedConfirmationMatches
import androidx.lifecycle.ViewModel
import androidx.lifecycle.viewModelScope
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.Job
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.flow.update
import kotlinx.coroutines.launch
import java.util.concurrent.atomic.AtomicInteger

/** Which purge the sheet runs. */
enum class PurgeMode {
    /** From the Danger Zone: the unlocked account, behind a fresh re-authentication. */
    SignedIn,

    /** From the welcome screen: any account, after signing in to its PDS. */
    SignedOut,
}

/**
 * What a purge would delete, as the sheet shows it. [did] is the account
 * the user must type to confirm; the rest are counts.
 */
data class PurgePlan(
    val did: String,
    val publicRecords: Int,
    val vaultSpaces: Int,
    val pairingSpaces: Int,
    val spaceRecords: Int,
    val sharedSpacesKept: Int,
) {
    companion object {
        /** The plan of Rust's preview [summary]. */
        fun of(summary: PdsPurgeSummary) = PurgePlan(
            did = summary.did,
            publicRecords = summary.publicRecordCount.toInt(),
            vaultSpaces = summary.ownedVaultSpaces.size,
            pairingSpaces = summary.pairingSpaces.size,
            spaceRecords = summary.spaceRecordCount.toInt(),
            sharedSpacesKept = summary.sharedVaultSpaces.size,
        )
    }
}

/**
 * The purge sheet.
 *
 * @property handle the handle or DID to sign in as (signed out only).
 * @property plan what the purge would delete, once previewed.
 * @property confirmation the DID the user typed.
 * @property passphraseRequired whether the sheet shows a passphrase field
 *   (signed in, with a passphrase keyring); otherwise the device prompt.
 * @property finished the purge ran; the sheet closes and the summary shows.
 */
data class PdsPurgeUiState(
    val mode: PurgeMode,
    val handle: String = "",
    val plan: PurgePlan? = null,
    val confirmation: String = "",
    val passphraseRequired: Boolean = false,
    val inspecting: Boolean = false,
    val purging: Boolean = false,
    val finished: Boolean = false,
    val errorMessage: String? = null,
) {
    /** A preview or the purge is running. */
    val busy: Boolean
        get() = inspecting || purging

    /** The typed DID is exactly the previewed account's: no trimming, no case folding. */
    val confirmed: Boolean
        get() = plan != null && typedConfirmationMatches(plan.did, confirmation)

    /** Whether "Inspect" may run: signed out, a handle typed, nothing previewed yet. */
    val canInspect: Boolean
        get() = mode == PurgeMode.SignedOut && plan == null && handle.isNotBlank() && !busy

    /**
     * Whether the purge button is enabled: the DID matches exactly and,
     * when the keyring has a passphrase, one was typed ([passphraseGiven]).
     */
    fun canPurge(passphraseGiven: Boolean): Boolean =
        confirmed && !busy && !finished && (!passphraseRequired || passphraseGiven)
}

/** What the purge sheet asks of its view model. */
sealed interface PdsPurgeEvent {
    /** The handle or DID to sign in as changed. */
    data class HandleChanged(val handle: String) : PdsPurgeEvent

    /** Signs in to the handle's PDS and previews the purge. */
    data object Inspect : PdsPurgeEvent

    /** Previews the signed-in account's purge again, after a failure. */
    data object Retry : PdsPurgeEvent

    /** The typed DID changed. */
    data class ConfirmationChanged(val confirmation: String) : PdsPurgeEvent

    /**
     * Purges. [passphrase] is the current passphrase for a passphrase
     * keyring, `null` for the device prompt; it is wiped whatever happens.
     */
    class Purge(val passphrase: SecretInput?) : PdsPurgeEvent

    /** Hands Rust the address the browser ended on. */
    data class SubmitSignInCallback(val callbackUrl: String) : PdsPurgeEvent

    /** Cancels the sign-in waiting in the browser. */
    data object CancelSignIn : PdsPurgeEvent

    /** The sheet is closing: a sign-in it started ends with it. */
    data object Close : PdsPurgeEvent
}

/**
 * The PDS purge, signed in (from the Danger Zone) or signed out (from the
 * welcome screen), ported from the Flutter `PdsPurgeSheet`.
 *
 * - The purge button stays disabled until the typed DID matches the
 *   previewed one exactly; Rust checks the DID again.
 * - Signed in, the purge runs only with a Rust `Purge` ticket from a fresh
 *   re-authentication; the repository then deletes the Keystore key and
 *   resets the app.
 * - The purge runs in [runner]'s scope, which outlives the session the
 *   purge ends, and its summary (counts only) goes to [runner] before the
 *   sheet hears of it, so it shows after the reset.
 * - Closing the sheet, or clearing it by any other way out (an activity
 *   recreated under it), cancels a sign-in it started and is still waiting
 *   on, at once: a sign-in started after it closed is never cancelled.
 * - Every lock drops what the sheet shows.
 */
class PdsPurgeViewModel(
    mode: PurgeMode,
    private val service: PurgeService,
    private val runner: PurgeRunner,
) : ViewModel() {
    private val mutableState = MutableStateFlow(PdsPurgeUiState(mode))
    private var inspection: Job? = null

    /** The sign-ins this sheet started that have not returned yet. */
    private val signInsInFlight = AtomicInteger(0)

    /** The sheet closed: it starts no sign-in, and cancels its own once. */
    @Volatile
    private var closed = false

    /** The sheet's state. */
    val state: StateFlow<PdsPurgeUiState> = mutableState.asStateFlow()

    init {
        viewModelScope.launch {
            var seen = service.lockEpoch.value
            service.lockEpoch.collect { epoch ->
                if (epoch != seen) {
                    seen = epoch
                    inspection?.cancel()
                    mutableState.update { PdsPurgeUiState(it.mode, purging = it.purging) }
                }
            }
        }
        if (mode == PurgeMode.SignedIn) loadSignedInPlan()
    }

    /** Handles [event] from the sheet. Main thread. */
    fun onEvent(event: PdsPurgeEvent) {
        when (event) {
            is PdsPurgeEvent.HandleChanged -> mutableState.update {
                if (it.plan == null && !it.busy) it.copy(handle = event.handle) else it
            }
            PdsPurgeEvent.Inspect -> inspect()
            PdsPurgeEvent.Retry -> if (mutableState.value.mode == PurgeMode.SignedIn) loadSignedInPlan()
            is PdsPurgeEvent.ConfirmationChanged -> mutableState.update {
                if (it.purging) it else it.copy(confirmation = event.confirmation)
            }
            is PdsPurgeEvent.Purge -> purge(event.passphrase)
            is PdsPurgeEvent.SubmitSignInCallback -> runner.launch {
                quietly { service.submitSignInCallback(event.callbackUrl) }
            }
            PdsPurgeEvent.CancelSignIn -> if (!closed) cancelOwnSignIn()
            PdsPurgeEvent.Close -> close()
        }
    }

    override fun onCleared() {
        // Cleared without Close, as when the activity is recreated under
        // the sheet: the sign-in it started ends with it all the same.
        close()
    }

    private fun close() {
        if (closed) return
        closed = true
        if (mutableState.value.mode != PurgeMode.SignedOut) return
        cancelOwnSignIn()
        // Dropping the preview's Rust call also ends a sign-in it had not
        // registered yet, and only its own.
        inspection?.cancel()
    }

    private fun loadSignedInPlan() {
        if (mutableState.value.busy) return
        mutableState.update { it.copy(inspecting = true, errorMessage = null) }
        inspection = viewModelScope.launch {
            try {
                val method = service.reauthenticationMethod()
                val plan = PurgePlan.of(service.preview())
                mutableState.update {
                    it.copy(
                        inspecting = false,
                        plan = plan,
                        passphraseRequired = method == ReauthenticationMethod.Passphrase,
                    )
                }
            } catch (e: CancellationException) {
                throw e
            } catch (e: Exception) {
                mutableState.update { it.copy(inspecting = false, errorMessage = failureMessage(e)) }
            }
        }
    }

    private fun inspect() {
        val current = mutableState.value
        if (!current.canInspect) return
        val handle = current.handle.trim()
        mutableState.update { it.copy(inspecting = true, errorMessage = null) }
        inspection = viewModelScope.launch {
            try {
                val plan = PurgePlan.of(owningSignIn { service.previewWithSignIn(handle) })
                mutableState.update { it.copy(inspecting = false, plan = plan) }
            } catch (e: CancellationException) {
                throw e
            } catch (e: Exception) {
                mutableState.update { it.copy(inspecting = false, errorMessage = failureMessage(e)) }
            }
        }
    }

    private fun purge(passphrase: SecretInput?) {
        val current = mutableState.value
        val plan = current.plan
        val passphraseGiven = passphrase != null && !passphrase.isEmpty
        if (plan == null || !current.canPurge(passphraseGiven)) {
            passphrase?.wipe()
            return
        }
        val confirmDid = current.confirmation
        val handle = current.handle.trim()
        val mode = current.mode
        mutableState.update { it.copy(purging = true, errorMessage = null) }
        runner.launch {
            try {
                val summary = when (mode) {
                    PurgeMode.SignedIn -> service.purge(confirmDid, if (current.passphraseRequired) passphrase else null)
                    PurgeMode.SignedOut -> {
                        passphrase?.wipe()
                        owningSignIn { service.purgeWithSignIn(handle, confirmDid) }
                    }
                }
                // The summary first: the reset may already have cleared this
                // view model, and the summary must survive it.
                runner.publish(PurgeSummary.of(summary))
                mutableState.update { it.copy(purging = false, finished = true) }
            } catch (e: CancellationException) {
                throw e
            } catch (e: Exception) {
                mutableState.update { it.copy(purging = false, errorMessage = failureMessage(e)) }
            } finally {
                passphrase?.wipe()
            }
        }
    }

    /**
     * Runs [block], a call that signs in, as one of this sheet's own
     * sign-ins; none starts once the sheet closed, as nothing would cancel it.
     */
    private suspend fun <T> owningSignIn(block: suspend () -> T): T {
        signInsInFlight.incrementAndGet()
        try {
            if (closed) throw CancellationException("the purge sheet closed")
            return block()
        } finally {
            signInsInFlight.decrementAndGet()
        }
    }

    /**
     * Cancels the sign-in this sheet is waiting on, synchronously, and only
     * while one of its own is in flight: Rust holds one pending sign-in, and
     * a cancel that landed later could end someone else's.
     */
    private fun cancelOwnSignIn() {
        if (signInsInFlight.get() == 0) return
        try {
            service.cancelPendingSignIn()
        } catch (_: Exception) {
            // A sign-in that already ended has nothing to cancel.
        }
    }

    private suspend fun quietly(block: suspend () -> Unit) {
        try {
            block()
        } catch (e: CancellationException) {
            throw e
        } catch (_: Exception) {
            // A sign-in that already ended takes no callback.
        }
    }

    private fun failureMessage(failure: Throwable): String =
        (failure as? DernFailure)?.userMessage ?: GENERIC_FAILURE_TEXT
}

internal const val GENERIC_FAILURE_TEXT = "Something went wrong. Try again."

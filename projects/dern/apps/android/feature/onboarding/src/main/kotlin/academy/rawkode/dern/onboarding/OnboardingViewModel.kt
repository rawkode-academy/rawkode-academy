package academy.rawkode.dern.onboarding

import academy.rawkode.dern.data.DernFailure
import academy.rawkode.dern.data.PendingApproval
import academy.rawkode.dern.data.ProtectionChoice
import academy.rawkode.dern.security.SecretInput
import academy.rawkode.dern.ui.qr.QrMatrix
import androidx.lifecycle.ViewModel
import androidx.lifecycle.ViewModelProvider
import androidx.lifecycle.viewModelScope
import androidx.lifecycle.viewmodel.initializer
import androidx.lifecycle.viewmodel.viewModelFactory
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.CoroutineStart
import kotlinx.coroutines.Job
import kotlinx.coroutines.channels.Channel
import kotlinx.coroutines.flow.Flow
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.flow.receiveAsFlow
import kotlinx.coroutines.flow.update
import kotlinx.coroutines.launch

/** The onboarding screens, in the order the user reaches them. */
enum class OnboardingRoute {
    /** Create, pair, recover, or reset the account's data on its PDS. */
    Welcome,

    /** A new account with one or two recovery passkeys. */
    CreateAccount,

    /** This device joins an account through one of its enrolled devices. */
    Pair,

    /** The account comes back to this device through one of its passkeys. */
    Recover,
}

/** How this device's keyring is sealed. */
enum class KeyringProtection {
    /** A passphrase of at least 8 characters, typed on every unlock. */
    Passphrase,

    /** A Keystore key released by the screen lock or biometrics. */
    DeviceKey,
}

/**
 * What a set-up screen holds. The passphrase stays in its field until
 * submit. A pairing ticket the user pastes holds the pairing secret, so it
 * never prints: [toString] hides it.
 */
data class SetUpForm(
    val route: OnboardingRoute,
    val handle: String = "",
    val deviceName: String = "",
    /** The other device's `dernpair:` ticket; empty asks Rust for one to show instead. */
    val ticket: String = "",
    /** Create only: enrol a second passkey, so either one can recover the account. */
    val backupPasskey: Boolean = false,
    val protection: KeyringProtection = KeyringProtection.Passphrase,
    /** A device key bound to the enrolled strong biometrics: re-pair when they change. */
    val biometricOnly: Boolean = false,
) {
    // The ticket holds the pairing secret: never in a log or a crash report.
    override fun toString(): String =
        "SetUpForm(route=$route, handle=$handle, deviceName=$deviceName, " +
            "ticket=${if (ticket.isEmpty()) "none" else "hidden"}, backupPasskey=$backupPasskey, " +
            "protection=$protection, biometricOnly=$biometricOnly)"
}

/**
 * The ticket this device shows while it waits for an enrolled device. It
 * holds the pairing secret: it lives in memory only, until the pairing
 * ends, the user leaves or Dern locks, and never prints.
 */
class PairingTicket(val text: String, val qr: QrMatrix?) {
    override fun toString(): String = "PairingTicket(${if (qr == null) "no QR" else "QR"})"
}

/** The onboarding graph's state. */
data class OnboardingUiState(
    val route: OnboardingRoute = OnboardingRoute.Welcome,
    val form: SetUpForm? = null,
    val busy: Boolean = false,
    val error: String? = null,
    val notice: String? = null,
    val pairingTicket: PairingTicket? = null,
    val pairingTicketVisible: Boolean = false,
    val deviceKeyAvailable: Boolean = false,
    val strongBiometricAvailable: Boolean = false,
    val purgeSheetOpen: Boolean = false,
)

/** What the onboarding screens tell their view model. */
sealed interface OnboardingEvent {
    data object OpenCreateAccount : OnboardingEvent

    data object OpenPair : OnboardingEvent

    data object OpenRecover : OnboardingEvent

    /** Back from a set-up screen: its sign-in, pairing code and operation end with it. */
    data object Back : OnboardingEvent

    data class HandleChanged(val handle: String) : OnboardingEvent

    data class DeviceNameChanged(val deviceName: String) : OnboardingEvent

    /** A pasted ticket holds the pairing secret, so it never prints. */
    class TicketChanged(val ticket: String) : OnboardingEvent {
        override fun toString(): String = "TicketChanged"
    }

    data class BackupPasskeyChanged(val enabled: Boolean) : OnboardingEvent

    data class ProtectionChanged(val protection: KeyringProtection) : OnboardingEvent

    data class BiometricOnlyChanged(val enabled: Boolean) : OnboardingEvent

    /**
     * Create, pair or recover. The view model owns [passphrase] and
     * [confirmation] from here and wipes them whatever happens.
     */
    class Submit(val passphrase: SecretInput?, val confirmation: SecretInput?) : OnboardingEvent {
        override fun toString(): String = "Submit"
    }

    /** Cancel the sign-in waiting in the browser. */
    data object CancelSignIn : OnboardingEvent

    /** The address the browser ended on; it carries a one-time code, so it never prints. */
    class SubmitSignInCallback(val callbackUrl: String) : OnboardingEvent {
        override fun toString(): String = "SubmitSignInCallback"
    }

    data object ShowPairingTicket : OnboardingEvent

    data object HidePairingTicket : OnboardingEvent

    data object CopyPairingTicket : OnboardingEvent

    /** "Reset existing Dern data on PDS". */
    data object OpenPurge : OnboardingEvent

    /**
     * The purge sheet closed. The sheet cancels a sign-in it started
     * itself, while it closes; a second cancel from here could land after
     * the user started another sign-in, and end that one.
     */
    data object ClosePurge : OnboardingEvent

    data object DismissMessage : OnboardingEvent
}

/** One-shot results the graph acts on. */
sealed interface OnboardingEffect {
    /**
     * Create, pair or recover ended. When it succeeded Dern is unlocked, so
     * the root reads the status again and shows the vaults; after a failure
     * it finds the device still not set up and nothing changes.
     */
    data object SetUpEnded : OnboardingEffect
}

/**
 * The onboarding graph's view model: its back stack, the set-up form, the
 * operation in flight and the pairing ticket.
 *
 * Activity-scoped, so an operation survives the root moving on while it
 * completes; it holds no secret beyond the pairing ticket, which goes when
 * the pairing ends. Every lock or account reset ([OnboardingService.lockEpoch])
 * starts onboarding again: the operation is cancelled, the ticket dropped
 * and the welcome screen shown, as Rust has already cancelled the sign-in
 * and refused the pairing code.
 */
class OnboardingViewModel(private val service: OnboardingService) : ViewModel() {
    private val mutableState = MutableStateFlow(OnboardingUiState())
    private val effects = Channel<OnboardingEffect>(Channel.BUFFERED)
    @Volatile
    private var operation: Job? = null

    /** The onboarding graph to show. */
    val state: StateFlow<OnboardingUiState> = mutableState.asStateFlow()

    /** The pairing code waiting for the user, shown above every onboarding screen. */
    val pendingApproval: StateFlow<PendingApproval?> = service.pendingApproval

    /** One-shot results: collect once. */
    val effect: Flow<OnboardingEffect> = effects.receiveAsFlow()

    init {
        viewModelScope.launch {
            val first = service.lockEpoch.value
            var seen = first
            service.lockEpoch.collect { epoch ->
                if (epoch != seen) {
                    seen = epoch
                    restart()
                }
            }
        }
    }

    /** Handles [event] from the screens. Main thread. */
    fun onEvent(event: OnboardingEvent) {
        when (event) {
            OnboardingEvent.OpenCreateAccount -> open(OnboardingRoute.CreateAccount)
            OnboardingEvent.OpenPair -> open(OnboardingRoute.Pair)
            OnboardingEvent.OpenRecover -> open(OnboardingRoute.Recover)
            OnboardingEvent.Back -> back()
            is OnboardingEvent.HandleChanged -> updateForm { it.copy(handle = event.handle) }
            is OnboardingEvent.DeviceNameChanged -> updateForm { it.copy(deviceName = event.deviceName) }
            is OnboardingEvent.TicketChanged -> updateForm { it.copy(ticket = event.ticket) }
            is OnboardingEvent.BackupPasskeyChanged -> updateForm { it.copy(backupPasskey = event.enabled) }
            is OnboardingEvent.ProtectionChanged -> changeProtection(event.protection)
            is OnboardingEvent.BiometricOnlyChanged -> updateForm {
                it.copy(biometricOnly = event.enabled && mutableState.value.strongBiometricAvailable)
            }
            is OnboardingEvent.Submit -> submit(event.passphrase, event.confirmation)
            OnboardingEvent.CancelSignIn -> launchQuietly { service.cancelPendingSignIn() }
            is OnboardingEvent.SubmitSignInCallback -> launchQuietly { service.submitSignInCallback(event.callbackUrl) }
            OnboardingEvent.ShowPairingTicket -> mutableState.update {
                it.copy(pairingTicketVisible = it.pairingTicket != null)
            }
            OnboardingEvent.HidePairingTicket -> mutableState.update { it.copy(pairingTicketVisible = false) }
            OnboardingEvent.CopyPairingTicket -> copyPairingTicket()
            OnboardingEvent.OpenPurge -> mutableState.update {
                if (it.route == OnboardingRoute.Welcome && !it.busy) it.copy(purgeSheetOpen = true) else it
            }
            OnboardingEvent.ClosePurge -> mutableState.update { it.copy(purgeSheetOpen = false) }
            OnboardingEvent.DismissMessage -> mutableState.update { it.copy(error = null, notice = null) }
        }
    }

    private fun open(route: OnboardingRoute) {
        if (mutableState.value.route != OnboardingRoute.Welcome || mutableState.value.busy) return
        val deviceKeyAvailable = service.deviceKeyAvailable
        mutableState.value = OnboardingUiState(
            route = route,
            // A phone with a screen lock unlocks with it by default: two
            // fewer fields on first set-up. A passphrase stays one tap away.
            form = SetUpForm(
                route = route,
                deviceName = service.suggestedDeviceName(),
                protection = if (deviceKeyAvailable) KeyringProtection.DeviceKey else KeyringProtection.Passphrase,
            ),
            deviceKeyAvailable = deviceKeyAvailable,
            strongBiometricAvailable = deviceKeyAvailable && service.strongBiometricAvailable,
        )
    }

    /**
     * Leaves a set-up screen. A sign-in waiting in the browser is cancelled
     * (Rust then fails the operation), a pairing code waiting for the user
     * refused, and the operation abandoned.
     */
    private fun back() {
        val current = mutableState.value
        if (current.route == OnboardingRoute.Welcome) return
        val running = operation
        operation = null
        if (current.busy || running?.isActive == true) {
            service.rejectPendingApproval()
            launchQuietly { service.cancelPendingSignIn() }
        }
        running?.cancel()
        mutableState.value = OnboardingUiState()
    }

    /** A lock or reset: everything in flight ends and onboarding starts at the welcome screen. */
    private fun restart() {
        operation?.cancel()
        operation = null
        mutableState.value = OnboardingUiState()
    }

    private fun changeProtection(protection: KeyringProtection) {
        if (protection == KeyringProtection.DeviceKey && !mutableState.value.deviceKeyAvailable) return
        updateForm { it.copy(protection = protection, biometricOnly = false) }
    }

    private fun updateForm(change: (SetUpForm) -> SetUpForm) {
        mutableState.update { state ->
            val form = state.form
            if (form == null || state.busy) state else state.copy(form = change(form), error = null)
        }
    }

    private fun submit(passphrase: SecretInput?, confirmation: SecretInput?) {
        val current = mutableState.value
        val form = current.form
        val choice = if (form == null || current.busy) {
            null
        } else {
            protectionChoice(form, current, passphrase, confirmation)
        }
        // From here only the choice may hold the passphrase.
        confirmation?.wipe()
        if (choice !is ProtectionChoice.Passphrase) passphrase?.wipe()
        if (form == null || choice == null) return

        val handle = form.handle.trim()
        val deviceName = form.deviceName.trim()
        val ticket = form.ticket.trim().ifEmpty { null }
        mutableState.update { it.copy(busy = true, error = null, notice = null) }
        val epoch = service.lockEpoch.value
        lateinit var job: Job
        // An operation the user left, or one a lock ended, may still finish
        // (a device key seals the keyring without being cancellable): it
        // then touches nothing on screen, but the root still reads the status.
        fun isCurrent() = operation === job && service.lockEpoch.value == epoch
        job = viewModelScope.launch(start = CoroutineStart.LAZY) {
            try {
                when (form.route) {
                    OnboardingRoute.CreateAccount ->
                        service.createAccount(handle, deviceName, if (form.backupPasskey) 2 else 1, choice)
                    OnboardingRoute.Recover -> service.recover(handle, deviceName, choice)
                    OnboardingRoute.Pair -> service.pair(handle, deviceName, choice, ticket) { shown ->
                        if (isCurrent()) showPairingTicket(shown, epoch)
                    }
                    OnboardingRoute.Welcome -> return@launch
                }
                if (isCurrent()) mutableState.value = OnboardingUiState()
            } catch (e: CancellationException) {
                throw e
            } catch (e: Exception) {
                val message = (e as? DernFailure)?.userMessage ?: GENERIC_FAILURE_TEXT
                if (isCurrent()) {
                    mutableState.update {
                        it.copy(busy = false, error = message, pairingTicket = null, pairingTicketVisible = false)
                    }
                }
            } finally {
                (choice as? ProtectionChoice.Passphrase)?.secret?.wipe()
                if (isCurrent()) {
                    operation = null
                    mutableState.update {
                        if (it.busy) it.copy(busy = false, pairingTicket = null, pairingTicketVisible = false) else it
                    }
                }
                // Also after a failure or an abandoned operation: a device key
                // seals the keyring even when the user left meanwhile.
                effects.trySend(OnboardingEffect.SetUpEnded)
            }
        }
        operation = job
        job.start()
    }

    /**
     * The protection [form] asks for, or `null` with the reason in the
     * state. These are the app's own rules (Rust checks the rest): every
     * field filled, a passphrase of at least 8 characters typed twice the
     * same, and a device key only where the device can make one.
     */
    private fun protectionChoice(
        form: SetUpForm,
        state: OnboardingUiState,
        passphrase: SecretInput?,
        confirmation: SecretInput?,
    ): ProtectionChoice? {
        val problem = when {
            form.handle.isBlank() -> HANDLE_MISSING_TEXT
            form.deviceName.isBlank() -> DEVICE_NAME_MISSING_TEXT
            form.protection == KeyringProtection.DeviceKey && !state.deviceKeyAvailable -> DEVICE_KEY_UNAVAILABLE_TEXT
            form.protection == KeyringProtection.DeviceKey && form.biometricOnly && !state.strongBiometricAvailable ->
                STRONG_BIOMETRIC_UNAVAILABLE_TEXT
            form.protection == KeyringProtection.Passphrase &&
                (passphrase == null || passphrase.length < ProtectionChoice.MINIMUM_PASSPHRASE_LENGTH) ->
                PASSPHRASE_SHORT_TEXT
            form.protection == KeyringProtection.Passphrase &&
                (confirmation == null || !passphrase!!.sameCharactersAs(confirmation)) -> PASSPHRASE_MISMATCH_TEXT
            else -> null
        }
        if (problem != null) {
            mutableState.update { it.copy(error = problem) }
            return null
        }
        return when (form.protection) {
            KeyringProtection.Passphrase -> ProtectionChoice.Passphrase(passphrase!!)
            KeyringProtection.DeviceKey -> ProtectionChoice.DeviceKey(form.biometricOnly)
        }
    }

    /** Rust's ticket for the enrolled device, from its worker thread, for the pairing started in [epoch]. */
    private fun showPairingTicket(ticket: String, epoch: Long) {
        mutableState.update { it.copy(pairingTicket = PairingTicket(ticket, qr = null), pairingTicketVisible = true) }
        viewModelScope.launch {
            val qr = try {
                service.pairingTicketQr(ticket)
            } catch (e: CancellationException) {
                throw e
            } catch (_: DernFailure) {
                // The ticket text and Copy still work without the QR code.
                return@launch
            }
            if (service.lockEpoch.value != epoch) return@launch
            mutableState.update { state ->
                if (state.pairingTicket?.text == ticket) state.copy(pairingTicket = PairingTicket(ticket, qr)) else state
            }
        }
    }

    private fun copyPairingTicket() {
        val ticket = mutableState.value.pairingTicket?.text ?: return
        viewModelScope.launch {
            try {
                service.copyPairingTicket(ticket)
                mutableState.update { it.copy(notice = TICKET_COPIED_TEXT, error = null) }
            } catch (e: CancellationException) {
                throw e
            } catch (e: DernFailure) {
                mutableState.update { it.copy(error = e.userMessage) }
            }
        }
    }

    /** Runs a side call whose failure the user sees as an error, without blocking the form. */
    private fun launchQuietly(block: suspend () -> Unit) {
        viewModelScope.launch {
            try {
                block()
            } catch (e: CancellationException) {
                throw e
            } catch (e: DernFailure) {
                mutableState.update { it.copy(error = e.userMessage) }
            }
        }
    }

    override fun onCleared() {
        if (mutableState.value.busy) {
            service.rejectPendingApproval()
        }
    }

    companion object {
        internal const val HANDLE_MISSING_TEXT = "Enter your handle or DID."
        internal const val DEVICE_NAME_MISSING_TEXT = "Enter a name for this device."
        internal const val DEVICE_KEY_UNAVAILABLE_TEXT =
            "Set up a screen lock on this device to protect Dern with it, or choose a passphrase."
        internal const val STRONG_BIOMETRIC_UNAVAILABLE_TEXT =
            "This device has no strong biometrics enrolled. Turn off \"Require re-pairing if biometrics change\"."
        internal const val PASSPHRASE_SHORT_TEXT = "Use a passphrase of at least 8 characters."
        internal const val PASSPHRASE_MISMATCH_TEXT = "The passphrases do not match."
        internal const val GENERIC_FAILURE_TEXT = "Something went wrong. Try again."
        internal const val TICKET_COPIED_TEXT = "Pairing ticket copied. Dern clears it from the clipboard soon."

        /** Builds the view model over [service]. */
        fun factory(service: OnboardingService): ViewModelProvider.Factory = viewModelFactory {
            initializer { OnboardingViewModel(service) }
        }
    }
}

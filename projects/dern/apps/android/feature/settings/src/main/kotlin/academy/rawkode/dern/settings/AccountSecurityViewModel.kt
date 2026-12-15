package academy.rawkode.dern.settings

import academy.rawkode.dern.autofill.ChromeChannelStatus
import academy.rawkode.dern.core.AccountInfo
import academy.rawkode.dern.core.AccountProfileSummary
import academy.rawkode.dern.core.LockReason
import academy.rawkode.dern.data.AutofillServiceStatus
import academy.rawkode.dern.data.AutofillSettingsIntents
import academy.rawkode.dern.data.DernFailure
import academy.rawkode.dern.data.LockController
import academy.rawkode.dern.data.ProtectionChoice
import academy.rawkode.dern.data.ReauthenticationMethod
import academy.rawkode.dern.data.SensitiveClipboard
import academy.rawkode.dern.data.SessionPolicySettings
import academy.rawkode.dern.security.SecretInput
import androidx.lifecycle.ViewModel
import androidx.lifecycle.ViewModelProvider
import androidx.lifecycle.viewModelScope
import androidx.lifecycle.viewmodel.initializer
import androidx.lifecycle.viewmodel.viewModelFactory
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.CoroutineDispatcher
import kotlinx.coroutines.Job
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.flow.update
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext

/** A dialog the Account & Security screen shows. None holds a secret: the fields live in the dialog. */
sealed interface AccountSecurityDialog {
    /** "Allow screenshots until Dern locks?", opened in lock epoch [epoch]. */
    data class ConfirmScreenshots(val epoch: Long) : AccountSecurityDialog

    /** A longer idle timeout of [seconds] needs the user to prove who they are first. */
    data class LoosenIdleTimeout(val seconds: ULong) : AccountSecurityDialog

    /** Keeping Dern unlocked briefly in the background needs the user to prove who they are first. */
    data object KeepUnlockedInBackground : AccountSecurityDialog

    /** Change how Dern unlocks. */
    data object ChangeProtection : AccountSecurityDialog
}

/** The Autofill & Passkeys card: Android's autofill service and the verified Chrome channels. */
data class AutofillCardState(
    val status: AutofillServiceStatus,
    val chromeChannels: List<ChromeChannelStatus>,
)

/**
 * What the Account & Security screen shows. The DID, device ID and trust
 * anchor are public identifiers, not secrets; nothing here is saved to
 * instance state.
 */
data class AccountSecurityUiState(
    val account: AccountInfo? = null,
    val profiles: List<AccountProfileSummary> = emptyList(),
    val trustAnchor: String? = null,
    val reauthenticationMethod: ReauthenticationMethod? = null,
    val deviceKeyAvailable: Boolean = false,
    val strongBiometricAvailable: Boolean = false,
    val idleTimeoutSeconds: ULong? = null,
    val backgroundGraceSeconds: ULong? = null,
    val clipboardExpirySeconds: ULong? = null,
    val screenshotsAllowed: Boolean = false,
    val autofill: AutofillCardState? = null,
    val dialog: AccountSecurityDialog? = null,
    val dialogError: String? = null,
    val busy: Boolean = false,
    val message: String? = null,
)

/**
 * The Account & Security screen. Every protection is Rust's or the
 * platform's: the timeout limits and its re-authentication, the clipboard
 * expiry, the keyring's re-seal, and the screenshot opt-in, which the lock
 * fan-out resets and which never reaches the autofill or credential sheets
 * (`ScreenCapturePolicy`). This only decides when to ask and what to show.
 */
class AccountSecurityViewModel(
    private val source: AccountSecuritySource,
    private val lock: LockController,
    private val clipboard: SensitiveClipboard,
    private val autofill: AutofillSettingsIntents,
    private val io: CoroutineDispatcher,
) : ViewModel() {
    private val mutableState = MutableStateFlow(AccountSecurityUiState())

    /** What the screen shows. */
    val state: StateFlow<AccountSecurityUiState> = mutableState.asStateFlow()

    private var operation: Job? = null

    init {
        viewModelScope.launch {
            lock.screenCaptureAllowed.collect { allowed -> mutableState.update { it.copy(screenshotsAllowed = allowed) } }
        }
        val epoch = lock.lockEpoch.value
        viewModelScope.launch {
            lock.lockEpoch.collect { if (it != epoch) onLocked() }
        }
        refresh()
    }

    /** Reads the account, its profiles, the trust anchor, the policy and the clipboard expiry. */
    fun refresh() {
        viewModelScope.launch {
            val account = attempt { source.account() }
            val profiles = attempt { source.profiles() }
            val trustAnchor = attempt { source.trustAnchor() }
            val method = attempt { source.reauthenticationMethod() }
            val timeout = attempt { source.idleTimeoutSeconds() }
            val grace = attempt { source.backgroundGraceSeconds() }
            val expiry = attempt { source.sensitiveClipboardTtlSeconds() }
            mutableState.update {
                it.copy(
                    account = account ?: it.account,
                    profiles = profiles ?: it.profiles,
                    trustAnchor = trustAnchor ?: it.trustAnchor,
                    reauthenticationMethod = method ?: it.reauthenticationMethod,
                    deviceKeyAvailable = source.deviceKeyAvailable,
                    strongBiometricAvailable = source.strongBiometricAvailable,
                    idleTimeoutSeconds = timeout ?: it.idleTimeoutSeconds,
                    backgroundGraceSeconds = grace ?: it.backgroundGraceSeconds,
                    clipboardExpirySeconds = expiry ?: it.clipboardExpirySeconds,
                )
            }
        }
    }

    // ── Screenshots ─────────────────────────────────────────────────────────

    /** The switch: turning it on asks first, turning it off applies at once. */
    fun onScreenshotsToggled(allow: Boolean) {
        if (allow) {
            openDialog(AccountSecurityDialog.ConfirmScreenshots(lock.lockEpoch.value))
        } else {
            lock.allowScreenCapture(false)
        }
    }

    /**
     * The user confirmed. The opt-in lasts until the next lock: a lock
     * since the dialog opened refuses it, and a lock that lands while it is
     * being applied takes it back, because the lock fan-out may already
     * have run its reset.
     */
    fun confirmScreenshots() {
        val dialog = mutableState.value.dialog as? AccountSecurityDialog.ConfirmScreenshots ?: return
        closeDialog()
        if (lock.lockEpoch.value != dialog.epoch) return
        lock.allowScreenCapture(true)
        if (lock.lockEpoch.value != dialog.epoch) lock.allowScreenCapture(false)
    }

    // ── Idle timeout ────────────────────────────────────────────────────────

    /**
     * The user picked an idle timeout. A shorter one applies at once; a
     * longer one asks the user to prove who they are first, and Rust takes
     * it only with the ticket that proof earns.
     */
    fun onIdleTimeoutPicked(seconds: ULong) {
        if (seconds == mutableState.value.idleTimeoutSeconds) return
        launchOperation {
            if (source.idleTimeoutLoosens(seconds)) {
                openDialog(AccountSecurityDialog.LoosenIdleTimeout(seconds))
            } else {
                applyIdleTimeout(seconds, passphrase = null)
            }
        }
    }

    /** The re-authentication for a longer timeout: [passphrase] for a passphrase keyring, `null` for the prompt. */
    fun confirmLongerIdleTimeout(passphrase: SecretInput?) {
        val dialog = mutableState.value.dialog as? AccountSecurityDialog.LoosenIdleTimeout
        if (dialog == null || mutableState.value.busy) {
            passphrase?.wipe()
            return
        }
        launchOperation(inDialog = true) {
            applyIdleTimeout(dialog.seconds, passphrase)
            closeDialog()
        }
    }

    private suspend fun applyIdleTimeout(seconds: ULong, passphrase: SecretInput?) {
        val stored = source.setIdleTimeout(seconds, passphrase)
        // The background grace follows the idle timeout while it is on: show Rust's.
        val grace = attempt { source.backgroundGraceSeconds() }
        mutableState.update {
            it.copy(
                idleTimeoutSeconds = stored,
                backgroundGraceSeconds = grace ?: it.backgroundGraceSeconds,
                message = "Dern locks after ${describeSeconds(stored)} without activity.",
            )
        }
    }

    // ── Keep unlocked briefly in background ─────────────────────────────────

    /**
     * The "keep unlocked briefly in background" switch. Off applies at
     * once; on is a loosening, so it asks the user to prove who they are
     * first, and Rust takes it only with the ticket that proof earns.
     */
    fun onKeepUnlockedInBackgroundToggled(keep: Boolean) {
        val grace = mutableState.value.backgroundGraceSeconds ?: return
        if (keep == grace > 0uL) return
        launchOperation {
            if (source.keepUnlockedInBackgroundLoosens(keep)) {
                openDialog(AccountSecurityDialog.KeepUnlockedInBackground)
            } else {
                applyKeepUnlockedInBackground(keep, passphrase = null)
            }
        }
    }

    /** The re-authentication for keeping Dern unlocked in the background: [passphrase] for a passphrase keyring, `null` for the prompt. */
    fun confirmKeepUnlockedInBackground(passphrase: SecretInput?) {
        if (mutableState.value.dialog != AccountSecurityDialog.KeepUnlockedInBackground || mutableState.value.busy) {
            passphrase?.wipe()
            return
        }
        launchOperation(inDialog = true) {
            applyKeepUnlockedInBackground(true, passphrase)
            closeDialog()
        }
    }

    private suspend fun applyKeepUnlockedInBackground(keep: Boolean, passphrase: SecretInput?) {
        val stored = source.setKeepUnlockedInBackground(keep, passphrase)
        val text = if (stored > 0uL) {
            "Dern stays unlocked for up to ${describeSeconds(stored)} after you leave it."
        } else {
            "Dern locks as soon as you leave it."
        }
        mutableState.update { it.copy(backgroundGraceSeconds = stored, message = text) }
    }

    // ── Keyring protection ──────────────────────────────────────────────────

    /** Opens the change-protection dialog. */
    fun onChangeProtection() = openDialog(AccountSecurityDialog.ChangeProtection)

    /**
     * Re-seals the keyring with [choice], after Rust checked the current
     * protection: [currentPassphrase] for a passphrase keyring, the system
     * prompt for a device key. Every passphrase is wiped whatever happens.
     */
    fun changeProtection(currentPassphrase: SecretInput?, choice: ProtectionChoice) {
        if (mutableState.value.dialog != AccountSecurityDialog.ChangeProtection || mutableState.value.busy) {
            currentPassphrase?.wipe()
            (choice as? ProtectionChoice.Passphrase)?.secret?.wipe()
            return
        }
        launchOperation(inDialog = true) {
            source.changeProtection(currentPassphrase, choice)
            val method = attempt { source.reauthenticationMethod() }
            val text = when (choice) {
                is ProtectionChoice.Passphrase -> "Dern now unlocks with your new passphrase."
                is ProtectionChoice.DeviceKey -> "Dern now unlocks with your fingerprint, face or screen lock."
            }
            closeDialog()
            mutableState.update { it.copy(reauthenticationMethod = method ?: it.reauthenticationMethod, message = text) }
        }
    }

    // ── Dialogs ─────────────────────────────────────────────────────────────

    /** Closes the open dialog, unless an operation in it is still running. */
    fun dismissDialog() {
        if (!mutableState.value.busy) closeDialog()
    }

    private fun openDialog(dialog: AccountSecurityDialog) {
        mutableState.update { it.copy(dialog = dialog, dialogError = null) }
    }

    private fun closeDialog() {
        mutableState.update { it.copy(dialog = null, dialogError = null) }
    }

    // ── Clipboard, lock and public copies ───────────────────────────────────

    /** Wipes the live secret clip now, unless the user replaced it. */
    fun clearClipboard() = launchOperation {
        clipboard.clearNow()
        mutableState.update { it.copy(message = "The clipboard holds no Dern secret.") }
    }

    /** Locks Dern now. */
    fun lockNow() = lock.lockNow(LockReason.EXPLICIT)

    /** Copies the trust anchor, a public fingerprint, without a wipe. */
    fun copyTrustAnchor() {
        val anchor = mutableState.value.trustAnchor ?: return
        launchOperation {
            clipboard.copyPublic(anchor)
            mutableState.update { it.copy(message = "Trust anchor copied.") }
        }
    }

    /** Copies the account's DID, a public identifier. */
    fun copyDid() {
        val did = mutableState.value.account?.did ?: return
        launchOperation {
            clipboard.copyPublic(did)
            mutableState.update { it.copy(message = "DID copied.") }
        }
    }

    /** The message was shown. */
    fun messageShown() {
        mutableState.update { it.copy(message = null) }
    }

    // ── Autofill & Passkeys ─────────────────────────────────────────────────

    /** Reads the autofill service and Chrome's third-party mode again: on every resume. */
    fun refreshAutofill() {
        viewModelScope.launch {
            val card = withContext(io) { AutofillCardState(autofill.autofillStatus(), autofill.chromeChannels()) }
            mutableState.update { it.copy(autofill = card) }
        }
    }

    /** Asks Android to make Dern the autofill service. */
    fun setAsAutofillService() = opened(autofill.requestSetAutofillService())

    /** Opens Android's passwords and passkeys provider settings. */
    fun openCredentialProviderSettings() = opened(autofill.openCredentialProviderSettings())

    /** Opens the autofill settings of the verified Chrome channel [packageName]. */
    fun openChromeAutofillSettings(packageName: String) = opened(autofill.openChromeAutofillSettings(packageName))

    private fun opened(opened: Boolean) {
        if (!opened) mutableState.update { it.copy(message = "Android's settings could not be opened.") }
    }

    // ── Plumbing ────────────────────────────────────────────────────────────

    private fun onLocked() {
        operation?.cancel()
        mutableState.value = AccountSecurityUiState(screenshotsAllowed = lock.screenCaptureAllowed.value)
    }

    /**
     * Runs [block] as the one operation in flight. A failure shows in the
     * open dialog when [inDialog], else as a message.
     */
    private fun launchOperation(inDialog: Boolean = false, block: suspend () -> Unit) {
        if (inDialog) mutableState.update { it.copy(busy = true, dialogError = null) }
        operation = viewModelScope.launch {
            try {
                block()
            } catch (e: CancellationException) {
                throw e
            } catch (e: DernFailure) {
                mutableState.update {
                    if (inDialog && it.dialog != null) it.copy(dialogError = e.userMessage) else it.copy(message = e.userMessage)
                }
            } finally {
                if (inDialog) mutableState.update { it.copy(busy = false) }
            }
        }
    }

    private suspend fun <T> attempt(block: suspend () -> T): T? = try {
        block()
    } catch (e: CancellationException) {
        throw e
    } catch (_: DernFailure) {
        null
    }

    companion object {
        /** The idle timeouts offered, in seconds. */
        val IDLE_TIMEOUT_CHOICES: List<ULong> = SessionPolicySettings.IDLE_TIMEOUT_CHOICES

        /** Builds the screen's ViewModel over [dependencies]. */
        fun factory(dependencies: SettingsDependencies): ViewModelProvider.Factory = viewModelFactory {
            initializer {
                AccountSecurityViewModel(
                    source = dependencies.accountSecurity,
                    lock = dependencies.lock,
                    clipboard = dependencies.clipboard,
                    autofill = dependencies.autofill,
                    io = dependencies.io,
                )
            }
        }
    }
}

/** "1 minute", "5 minutes", "30 seconds". */
fun describeSeconds(seconds: ULong): String = when {
    seconds >= 60uL && seconds % 60uL == 0uL -> {
        val minutes = seconds / 60uL
        if (minutes == 1uL) "1 minute" else "$minutes minutes"
    }
    seconds == 1uL -> "1 second"
    else -> "$seconds seconds"
}

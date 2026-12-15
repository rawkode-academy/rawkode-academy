package academy.rawkode.dern.onboarding

import academy.rawkode.dern.core.PasskeySetup
import academy.rawkode.dern.core.SecretCopyKind
import academy.rawkode.dern.data.DernRepository
import academy.rawkode.dern.data.DeviceKeyVault
import academy.rawkode.dern.data.DeviceName
import academy.rawkode.dern.data.LockController
import academy.rawkode.dern.data.PendingApproval
import academy.rawkode.dern.data.ProtectionChoice
import academy.rawkode.dern.data.ProtectionProvider
import academy.rawkode.dern.data.SensitiveClipboard
import academy.rawkode.dern.ui.qr.QrMatrix
import kotlinx.coroutines.flow.StateFlow

/**
 * What the onboarding screens need from the Rust core and the platform. A
 * narrow view of [DernRepository] and its helpers, so the screens' tests
 * run without the core; [RepositoryOnboardingService] is the real one.
 */
interface OnboardingService {
    /** Increments on every lock and account reset: onboarding starts again. */
    val lockEpoch: StateFlow<Long>

    /** The pairing code waiting for the user to compare, or `null`. */
    val pendingApproval: StateFlow<PendingApproval?>

    /** Whether a screen lock or a strong biometric is enrolled, so a device key can protect the keyring. */
    val deviceKeyAvailable: Boolean

    /** Whether a class 3 biometric is enrolled, which a biometric-only device key needs. */
    val strongBiometricAvailable: Boolean

    /** The name this device goes by, to prefill set-up. */
    fun suggestedDeviceName(): String

    /**
     * Creates an account with [passkeys] new recovery passkeys and seals
     * this device's keyring with [protection].
     */
    suspend fun createAccount(handle: String, deviceName: String, passkeys: Int, protection: ProtectionChoice)

    /** Recovers the account behind [handle] with one of its passkeys, sealing the keyring with [protection]. */
    suspend fun recover(handle: String, deviceName: String, protection: ProtectionChoice)

    /**
     * Pairs this device with an enrolled one. Without a [ticket], Rust hands
     * the ticket to show to [onTicket], on its worker thread; the pairing
     * code to compare arrives in [pendingApproval].
     */
    suspend fun pair(
        handle: String,
        deviceName: String,
        protection: ProtectionChoice,
        ticket: String?,
        onTicket: (String) -> Unit,
    )

    /** Cancels the sign-in waiting in the browser, if any. */
    suspend fun cancelPendingSignIn()

    /** Hands Rust the address the browser ended on; Rust checks its state and port. */
    suspend fun submitSignInCallback(callbackUrl: String)

    /** Refuses the pairing code waiting for the user, as leaving the screen does. */
    fun rejectPendingApproval()

    /** Copies [ticket] as a secret: marked sensitive, and wiped by Rust after its expiry and on lock. */
    suspend fun copyPairingTicket(ticket: String)

    /** [ticket] as a QR code Rust encoded. */
    suspend fun pairingTicketQr(ticket: String): QrMatrix
}

/** [OnboardingService] over the repository, the protection helpers and the platform. */
class RepositoryOnboardingService(
    private val repository: DernRepository,
    private val protection: ProtectionProvider,
    private val deviceKeys: DeviceKeyVault,
    private val deviceName: DeviceName,
    private val clipboard: SensitiveClipboard,
    lock: LockController,
) : OnboardingService {
    override val lockEpoch: StateFlow<Long> = lock.lockEpoch

    override val pendingApproval: StateFlow<PendingApproval?> = repository.approvals.current

    override val deviceKeyAvailable: Boolean
        get() = deviceKeys.available

    override val strongBiometricAvailable: Boolean
        get() = deviceKeys.strongBiometricAvailable

    override fun suggestedDeviceName(): String = deviceName.deviceName()

    override suspend fun createAccount(handle: String, deviceName: String, passkeys: Int, protection: ProtectionChoice) {
        val setup = PasskeySetup.Create(passkeys.toUByte())
        this.protection.withNewProtection(protection) { sealed ->
            repository.setupWithPasskeys(handle, deviceName, setup, sealed)
        }
    }

    override suspend fun recover(handle: String, deviceName: String, protection: ProtectionChoice) {
        this.protection.withNewProtection(protection) { sealed ->
            repository.setupWithPasskeys(handle, deviceName, PasskeySetup.Recover, sealed)
        }
    }

    override suspend fun pair(
        handle: String,
        deviceName: String,
        protection: ProtectionChoice,
        ticket: String?,
        onTicket: (String) -> Unit,
    ) {
        this.protection.withNewProtection(protection) { sealed ->
            repository.pair(handle, deviceName, sealed, ticket, onTicket)
        }
    }

    override suspend fun cancelPendingSignIn() = repository.cancelPendingOauth()

    override suspend fun submitSignInCallback(callbackUrl: String) = repository.submitOauthCallback(callbackUrl)

    override fun rejectPendingApproval() = repository.approvals.rejectAll()

    override suspend fun copyPairingTicket(ticket: String) =
        clipboard.copySecret(SecretCopyKind.PAIRING_TICKET, ticket)

    override suspend fun pairingTicketQr(ticket: String): QrMatrix {
        val encoded = repository.qrMatrix(ticket)
        return QrMatrix(encoded.width.toInt(), encoded.modules.toBooleanArray())
    }
}

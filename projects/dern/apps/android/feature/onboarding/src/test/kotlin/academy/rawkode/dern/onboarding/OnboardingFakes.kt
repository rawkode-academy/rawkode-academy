package academy.rawkode.dern.onboarding

import academy.rawkode.dern.LockStage
import academy.rawkode.dern.core.LockReason
import academy.rawkode.dern.core.UnlockOrigin
import academy.rawkode.dern.data.DernFailure
import academy.rawkode.dern.data.LockController
import academy.rawkode.dern.data.PendingApproval
import academy.rawkode.dern.data.PendingApprovals
import academy.rawkode.dern.data.ProtectionChoice
import academy.rawkode.dern.ui.qr.QrMatrix
import kotlinx.coroutines.CompletableDeferred
import kotlinx.coroutines.NonCancellable
import kotlinx.coroutines.withContext
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.update
import java.util.concurrent.CopyOnWriteArrayList

/** A lock controller whose lock runs the epoch bump and then the hooks, as Rust's listener does. */
class FakeLockController : LockController {
    private val epoch = MutableStateFlow(0L)
    private val hooks = CopyOnWriteArrayList<() -> Unit>()

    override val lockEpoch: StateFlow<Long> = epoch
    override val screenCaptureAllowed: StateFlow<Boolean> = MutableStateFlow(false)

    override fun allowScreenCapture(allowed: Boolean) {}

    override fun lockNow(reason: LockReason) {
        epoch.update { it + 1 }
        hooks.forEach { it() }
    }

    override fun registerLockHook(stage: LockStage, name: String, hook: () -> Unit): AutoCloseable {
        hooks += hook
        return AutoCloseable { hooks -= hook }
    }

    override fun onUnlocked(origin: UnlockOrigin) {}

    override fun onAccountReset() = lockNow(LockReason.ACCOUNT_RESET)
}

/** What a set-up call received. */
data class SetUpCall(
    val operation: String,
    val handle: String,
    val deviceName: String,
    val protection: ProtectionChoice,
    val passkeys: Int? = null,
    val ticket: String? = null,
)

/**
 * An onboarding service that records every call. A set-up waits for
 * [gate] when set, and fails with [failure] when set.
 */
class FakeOnboardingService(
    val lock: FakeLockController = FakeLockController(),
    val approvals: PendingApprovals = PendingApprovals(lock),
    override var deviceKeyAvailable: Boolean = true,
    override var strongBiometricAvailable: Boolean = true,
) : OnboardingService {
    val setUps = CopyOnWriteArrayList<SetUpCall>()
    val cancelledSignIns = CopyOnWriteArrayList<Unit>()
    val submittedCallbacks = CopyOnWriteArrayList<String>()
    val copiedTickets = CopyOnWriteArrayList<String>()
    var rejectedApprovals = 0

    /** When set, every set-up waits for it before returning. */
    @Volatile var gate: CompletableDeferred<Unit>? = null

    /** When set, every set-up fails with it after the gate. */
    @Volatile var failure: Exception? = null

    /** The ticket Rust hands the pairing listener, or `null` when the user brought one. */
    @Volatile var ticketToShow: String? = null

    /** The QR code of a ticket. */
    @Volatile var qr: QrMatrix? = QrMatrix(1, booleanArrayOf(true))

    override val lockEpoch: StateFlow<Long> = lock.lockEpoch
    override val pendingApproval: StateFlow<PendingApproval?> = approvals.current

    override fun suggestedDeviceName(): String = "Pixel 9"

    override suspend fun createAccount(handle: String, deviceName: String, passkeys: Int, protection: ProtectionChoice) {
        setUps += SetUpCall("create", handle, deviceName, protection, passkeys = passkeys)
        finish(protection)
    }

    override suspend fun recover(handle: String, deviceName: String, protection: ProtectionChoice) {
        setUps += SetUpCall("recover", handle, deviceName, protection)
        finish(protection)
    }

    override suspend fun pair(
        handle: String,
        deviceName: String,
        protection: ProtectionChoice,
        ticket: String?,
        onTicket: (String) -> Unit,
    ) {
        setUps += SetUpCall("pair", handle, deviceName, protection, ticket = ticket)
        ticketToShow?.let(onTicket)
        finish(protection)
    }

    /**
     * Uses the passphrase as the real protection helper does, then waits and
     * fails as told. Like `ProtectionProvider`, a device-key set-up runs to
     * completion even when its caller is cancelled.
     */
    private suspend fun finish(protection: ProtectionChoice) {
        if (protection is ProtectionChoice.Passphrase && !protection.secret.isWiped) {
            protection.secret.use { }
        }
        val waitFor = gate
        if (protection is ProtectionChoice.DeviceKey) {
            withContext(NonCancellable) { waitFor?.await() }
        } else {
            waitFor?.await()
        }
        failure?.let { throw it }
    }

    override suspend fun cancelPendingSignIn() {
        cancelledSignIns += Unit
    }

    override suspend fun submitSignInCallback(callbackUrl: String) {
        submittedCallbacks += callbackUrl
    }

    override fun rejectPendingApproval() {
        rejectedApprovals++
        approvals.rejectAll()
    }

    override suspend fun copyPairingTicket(ticket: String) {
        copiedTickets += ticket
    }

    override suspend fun pairingTicketQr(ticket: String): QrMatrix = qr ?: throw DernFailure.Failed("no QR")
}

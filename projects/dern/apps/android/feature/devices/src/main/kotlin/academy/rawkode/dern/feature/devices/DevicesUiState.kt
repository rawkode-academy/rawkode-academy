package academy.rawkode.dern.feature.devices

import academy.rawkode.dern.core.DeviceSummary
import academy.rawkode.dern.core.MemberInfo
import academy.rawkode.dern.core.PendingWriteSummary
import academy.rawkode.dern.core.RecoveryPasskeys
import academy.rawkode.dern.core.RevokePreview
import academy.rawkode.dern.ui.qr.QrMatrix

/** The most recovery passkeys an account holds. */
const val MAXIMUM_RECOVERY_PASSKEYS = 8

/** Everything the Devices & Sync screen shows. Holds no decrypted item value. */
data class DevicesUiState(
    /** The account's devices. */
    val devices: List<DeviceSummary> = emptyList(),
    /** The recovery passkeys, once loaded and verified; `null` until then, and after an unconfirmed change. */
    val recovery: RecoveryPasskeys? = null,
    /** The recovery passkey a test identified just now. */
    val testedPasskey: String? = null,
    /** The trust anchor fingerprint; `null` while a recovery change may have replaced it. */
    val trustAnchor: String? = null,
    /** Adding a device from this phone, while a session runs. */
    val sponsor: SponsorUi? = null,
    /** Writes waiting to be published. */
    val pendingWrites: List<PendingWriteSummary> = emptyList(),
    /** Conflicting items, without their values. */
    val conflicts: List<ConflictUi> = emptyList(),
    /** The vaults whose members can be shown. */
    val vaults: List<VaultChoice> = emptyList(),
    /** The vault whose members are shown. */
    val selectedVault: VaultChoice? = null,
    /** The selected vault's members. */
    val members: List<MemberInfo> = emptyList(),
    /** An operation is running: every action waits for it. */
    val busy: Boolean = false,
    /** The destructive action waiting for the user's confirmation. */
    val confirmation: Confirmation? = null,
    /** The add-device dialog (an optional pasted ticket) is open. */
    val addDeviceDialogOpen: Boolean = false,
    /** Adding a device waits for the user to re-authenticate. */
    val reauthentication: ReauthenticationPrompt? = null,
    /** What the last action did, or why it failed; safe to show. */
    val message: String? = null,
)

/** A vault, by reference and name. */
data class VaultChoice(val reference: String, val name: String)

/** A conflicting item and its branches, without the fields and notes Rust returned with them. */
data class ConflictUi(
    val vault: String,
    val itemId: String,
    val itemName: String,
    val branches: List<ConflictBranchUi>,
)

/** One branch of a conflicting item. */
data class ConflictBranchUi(
    val digestHex: String,
    val version: ULong,
    val authorDevice: String,
    val isWinner: Boolean,
)

/** The re-authentication dialog before adding a device. */
data class ReauthenticationPrompt(
    /** True for a passphrase keyring (a secret field); false for a device key (the system prompt). */
    val passphraseRequired: Boolean,
    /** Why the last attempt failed. */
    val error: String? = null,
)

/** Adding a device from this phone, as the screen shows it. */
data class SponsorUi(
    val phase: SponsorPhase,
    /** The pairing ticket for the new device, or `null` when the user pasted the new device's. */
    val ticket: String? = null,
    /** The ticket as a QR code from Rust; `null` while it is made or when Rust could not encode it. */
    val qr: QrMatrix? = null,
    /** The new device's name, once it connected. */
    val peerName: String? = null,
    /** The new device's kind, `full` or `machine`. */
    val peerKind: String? = null,
    /** The pairing code to compare with the new device's. */
    val code: String? = null,
) {
    // The ticket and its QR code hold the pairing secret.
    override fun toString(): String = "SponsorUi(phase=$phase, peerName=$peerName, peerKind=$peerKind)"
}

/** Where adding a device stands. */
enum class SponsorPhase {
    /** Re-authenticating and opening the pairing mailbox. */
    Starting,

    /** Waiting for the new device to scan the QR code or use the ticket. */
    WaitingForPeer,

    /** The new device connected: compare the codes, then approve or reject. */
    AwaitingApproval,

    /** The approval was given; the vault keys are being wrapped. */
    Approving,
}

/** A destructive action the user is asked to confirm before it runs. */
sealed interface Confirmation {
    /** Add a recovery passkey. */
    data object AddRecoveryPasskey : Confirmation

    /** Retire [handle] and enrol a new recovery passkey in its place. */
    data class ReplaceRecoveryPasskey(val handle: String) : Confirmation

    /** Retire [handle], keeping the others. */
    data class RemoveRecoveryPasskey(val handle: String) : Confirmation

    /** Replace every recovery credential with one or two new ones. */
    data object ReplaceAllRecoveryPasskeys : Confirmation

    /**
     * Revoke [device], with what else the revocation takes ([preview]).
     * Refused when it would revoke this device.
     */
    data class RevokeDevice(val device: DeviceSummary, val preview: RevokePreview) : Confirmation

    /** Discard a queued write and its unsynced changes. */
    data class DiscardPendingWrite(val write: PendingWriteSummary) : Confirmation

    /** Keep one branch of a conflicting item, dropping the others. */
    data class PromoteBranch(val conflict: ConflictUi, val branch: ConflictBranchUi) : Confirmation

    /** Remove a member from a vault, which rotates its key. */
    data class RemoveMember(val vault: VaultChoice, val member: MemberInfo) : Confirmation

    /** Rotate a vault's key. */
    data class RotateVaultKey(val vault: VaultChoice) : Confirmation

    /** Remove every expired member's access to a vault. */
    data class SweepVault(val vault: VaultChoice) : Confirmation
}

package academy.rawkode.dern.feature.devices

import academy.rawkode.dern.core.DeviceSummary
import academy.rawkode.dern.core.MemberInfo
import academy.rawkode.dern.core.PendingWriteSummary
import academy.rawkode.dern.core.RecoveryAction
import academy.rawkode.dern.core.SecretCopyKind
import academy.rawkode.dern.data.DernFailure
import academy.rawkode.dern.data.ReauthenticationMethod
import academy.rawkode.dern.data.SensitiveClipboard
import academy.rawkode.dern.data.SponsorSession
import academy.rawkode.dern.data.SponsorSessions
import academy.rawkode.dern.data.SponsorState
import academy.rawkode.dern.security.SecretInput
import androidx.lifecycle.ViewModel
import androidx.lifecycle.viewModelScope
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.Job
import kotlinx.coroutines.delay
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.flow.update
import kotlinx.coroutines.isActive
import kotlinx.coroutines.launch
import kotlin.time.Duration.Companion.milliseconds

/**
 * Devices & Sync (Android design §5 row 21): recovery passkeys, devices,
 * adding a device, the outbox and conflicts, and a vault's members.
 *
 * Every destructive action is two steps: a `request…` call that only sets
 * [DevicesUiState.confirmation], then [confirm] (or [confirmReplaceAll]),
 * which runs it. Nothing destructive runs without a confirmation, and every
 * failure becomes [DevicesUiState.message] instead of a crash.
 *
 * The ViewModel lives in the unlocked session's store, so a lock clears it;
 * clearing it cancels a device being added.
 */
class DevicesViewModel(
    private val backend: DevicesBackend,
    private val sponsors: SponsorSessions,
    private val clipboard: SensitiveClipboard,
) : ViewModel() {
    private val mutableState = MutableStateFlow(DevicesUiState())

    /** What the screen shows. */
    val state: StateFlow<DevicesUiState> = mutableState.asStateFlow()

    private var sponsor: SponsorSession? = null
    private var pollJob: Job? = null

    /** The ticket the user pasted, held only until the session starts or the dialog closes. */
    private var pastedTicket: String? = null

    init {
        operation {
            loadTrustAnchor()
            try {
                refreshDevices()
            } finally {
                refreshOutboxAndVaults()
            }
        }
    }

    /** Clears the last message. */
    fun dismissMessage() = mutableState.update { it.copy(message = null) }

    /** Closes the confirmation without running anything. */
    fun dismissConfirmation() = mutableState.update { it.copy(confirmation = null) }

    // ── Recovery passkeys ───────────────────────────────────────────────────

    /** Loads and verifies the recovery passkeys. */
    fun loadRecovery() = operation {
        mutableState.update { it.copy(testedPasskey = null) }
        val snapshot = try {
            backend.recoveryPasskeys()
        } catch (e: DernFailure) {
            mutableState.update { it.copy(recovery = null) }
            throw DernFailure.Failed(RECOVERY_UNVERIFIED_TEXT.withReason(e))
        }
        mutableState.update { it.copy(recovery = snapshot) }
    }

    /** Identifies a working recovery passkey without changing anything; no confirmation needed. */
    fun testRecoveryPasskey() = operation {
        val current = mutableState.value.recovery ?: return@operation
        mutableState.update { it.copy(testedPasskey = null) }
        val handle = try {
            backend.manageRecoveryPasskey(RecoveryAction.TEST, current.revision, null).handle
        } catch (e: DernFailure) {
            throw DernFailure.Failed(TEST_FAILED_TEXT.withReason(e))
        }
        if (handle == null || handle !in current.handles) throw DernFailure.Failed(TEST_FAILED_TEXT)
        mutableState.update { it.copy(testedPasskey = handle) }
    }

    /** Asks to add a recovery passkey. */
    fun requestAddRecoveryPasskey() {
        val current = mutableState.value.recovery ?: return
        if (current.handles.size >= MAXIMUM_RECOVERY_PASSKEYS) return
        ask(Confirmation.AddRecoveryPasskey)
    }

    /** Asks to replace [handle] with a new recovery passkey. */
    fun requestReplaceRecoveryPasskey(handle: String) {
        if (mutableState.value.recovery?.handles?.contains(handle) != true) return
        ask(Confirmation.ReplaceRecoveryPasskey(handle))
    }

    /** Asks to remove [handle]; the last recovery passkey cannot be removed. */
    fun requestRemoveRecoveryPasskey(handle: String) {
        val handles = mutableState.value.recovery?.handles ?: return
        if (handle !in handles || handles.size <= 1) return
        ask(Confirmation.RemoveRecoveryPasskey(handle))
    }

    /** Asks to replace every recovery credential. */
    fun requestReplaceAllRecoveryPasskeys() = ask(Confirmation.ReplaceAllRecoveryPasskeys)

    // ── Devices ─────────────────────────────────────────────────────────────

    /** Previews what revoking [device] takes with it, then asks to revoke it. */
    fun requestRevokeDevice(device: DeviceSummary) = operation {
        if (device.thisDevice || device.revoked) return@operation
        val preview = backend.previewRevokeDevice(device.id)
        mutableState.update { it.copy(confirmation = Confirmation.RevokeDevice(device, preview)) }
    }

    /** Reloads the devices. */
    fun reloadDevices() = operation { refreshDevices() }

    // ── Adding a device (sponsor) ───────────────────────────────────────────

    /** Opens the add-device dialog. */
    fun openAddDevice() {
        if (mutableState.value.busy || sponsor != null) return
        mutableState.update { it.copy(addDeviceDialogOpen = true) }
    }

    /** Closes the add-device dialog. */
    fun dismissAddDevice() {
        pastedTicket = null
        mutableState.update { it.copy(addDeviceDialogOpen = false) }
    }

    /**
     * Goes on from the add-device dialog with the new device's [ticket], or
     * `null` to show a ticket for it: the user re-authenticates first.
     */
    fun continueAddDevice(ticket: String?) = operation {
        pastedTicket = ticket?.trim()?.takeIf { it.isNotEmpty() }
        mutableState.update { it.copy(addDeviceDialogOpen = false) }
        val method = backend.reauthenticationMethod()
        mutableState.update {
            it.copy(reauthentication = ReauthenticationPrompt(passphraseRequired = method == ReauthenticationMethod.Passphrase))
        }
    }

    /** Closes the re-authentication dialog; nothing starts. */
    fun cancelReauthentication() {
        pastedTicket = null
        mutableState.update { it.copy(reauthentication = null) }
    }

    /**
     * Starts adding a device once the user re-authenticated: [passphrase]
     * for a passphrase keyring (wiped once used), `null` for a device key,
     * whose prompt Rust's ticket needs. Only from the re-authentication
     * dialog; the session re-authenticates before anything else, so no
     * ticket is shown without it.
     */
    fun startAddDevice(passphrase: SecretInput?) {
        if (mutableState.value.reauthentication == null || sponsor != null) {
            passphrase?.wipe()
            return
        }
        val session = sponsors.start(passphrase, pastedTicket)
        pastedTicket = null
        sponsor = session
        mutableState.update { it.copy(reauthentication = null, sponsor = SponsorUi(SponsorPhase.Starting)) }
        pollJob?.cancel()
        pollJob = viewModelScope.launch { poll(session) }
    }

    /**
     * Polls the session every [POLL_INTERVAL] until it ends, as the Flutter
     * screen did: each poll is `SponsorSessions.live`, which cancels the
     * session once Dern locked or Rust reports it locked.
     */
    private suspend fun poll(session: SponsorSession) {
        while (viewModelScope.isActive) {
            val live = try {
                sponsors.live()
            } catch (e: CancellationException) {
                throw e
            } catch (_: Exception) {
                null
            }
            val current = session.state.value
            if (live !== session || current.isFinished) {
                ended(session, current)
                return
            }
            show(session, current)
            delay(POLL_INTERVAL)
        }
    }

    private suspend fun show(session: SponsorSession, state: SponsorState) {
        if (sponsor !== session) return
        val previous = mutableState.value.sponsor
        val next = when (state) {
            SponsorState.Starting -> SponsorUi(SponsorPhase.Starting)
            is SponsorState.WaitingForPeer -> SponsorUi(SponsorPhase.WaitingForPeer, ticket = state.ticket)
            is SponsorState.AwaitingApproval -> SponsorUi(
                phase = if (previous?.phase == SponsorPhase.Approving) SponsorPhase.Approving else SponsorPhase.AwaitingApproval,
                ticket = state.ticket,
                peerName = state.peerName,
                peerKind = state.peerKind,
                code = state.code,
            )
            else -> return
        }
        val qr = when {
            next.ticket == null -> null
            previous?.ticket == next.ticket -> previous.qr
            else -> qrFor(next.ticket)
        }
        if (sponsor === session) mutableState.update { it.copy(sponsor = next.copy(qr = qr)) }
    }

    /** The ticket's QR code, or `null`: then the screen offers the ticket text and Copy only. */
    private suspend fun qrFor(ticket: String) = try {
        backend.qrMatrix(ticket)
    } catch (e: CancellationException) {
        throw e
    } catch (_: Exception) {
        null
    }

    private fun ended(session: SponsorSession, state: SponsorState) {
        if (sponsor !== session) return
        sponsor = null
        val message = when (state) {
            is SponsorState.Failed -> state.message
            SponsorState.Rejected -> REJECTED_TEXT
            is SponsorState.Added -> null
            else -> CANCELLED_TEXT
        }
        mutableState.update { it.copy(sponsor = null, message = message ?: it.message) }
    }

    /** Copies the pairing ticket; it is a secret, so Rust marks the clip sensitive and wipes it. */
    fun copyTicket() = operation(exclusive = false) {
        val ticket = mutableState.value.sponsor?.ticket ?: return@operation
        clipboard.copySecret(SecretCopyKind.PAIRING_TICKET, ticket)
        mutableState.update { it.copy(message = TICKET_COPIED_TEXT) }
    }

    /**
     * The codes match: approves the new device and waits for its vault
     * keys. Refused when Dern locked since the session started.
     */
    fun approveNewDevice() {
        val session = sponsor ?: return
        if (mutableState.value.busy || mutableState.value.sponsor?.phase != SponsorPhase.AwaitingApproval) return
        mutableState.update { it.copy(sponsor = it.sponsor?.copy(phase = SponsorPhase.Approving)) }
        operation {
            try {
                val added = sponsors.approve(session)
                finishSponsor(session)
                refreshDevices()
                mutableState.update { it.copy(message = "Added ${added.name}. Its vault keys are wrapped.") }
            } catch (e: Exception) {
                finishSponsor(session)
                throw e
            }
        }
    }

    /** The codes do not match: rejects the new device. */
    fun rejectNewDevice() {
        val session = sponsor ?: return
        sponsors.reject(session)
        finishSponsor(session)
        mutableState.update { it.copy(message = REJECTED_TEXT) }
    }

    /** Stops adding the device. */
    fun cancelAddDevice() {
        val session = sponsor ?: return
        sponsors.cancel()
        finishSponsor(session)
    }

    private fun finishSponsor(session: SponsorSession) {
        if (sponsor !== session) return
        sponsor = null
        pollJob?.cancel()
        mutableState.update { it.copy(sponsor = null) }
    }

    // ── Outbox and conflicts ────────────────────────────────────────────────

    /** Publishes the outbox now. */
    fun flushOutbox() = operation {
        val summary = backend.flushOutbox()
        refreshOutboxAndVaults()
        mutableState.update {
            it.copy(
                message = "Outbox flushed: ${summary.syncedCount} synced, ${summary.conflictCount} conflicts, " +
                    "${summary.deferredCount} deferred.",
            )
        }
    }

    /** Reloads the outbox and conflicts. */
    fun reloadOutbox() = operation { refreshOutboxAndVaults() }

    /** Asks to discard [write] and its unsynced changes. */
    fun requestDiscardPendingWrite(write: PendingWriteSummary) = ask(Confirmation.DiscardPendingWrite(write))

    /** Asks to keep [branch] of [conflict]. */
    fun requestPromoteBranch(conflict: ConflictUi, branch: ConflictBranchUi) =
        ask(Confirmation.PromoteBranch(conflict, branch))

    // ── Members ─────────────────────────────────────────────────────────────

    /** Shows [vault]'s members. */
    fun selectVault(vault: VaultChoice) = operation {
        mutableState.update { it.copy(selectedVault = vault, members = emptyList()) }
        loadMembers(vault)
    }

    /** Asks to remove [member] from the selected vault. */
    fun requestRemoveMember(member: MemberInfo) {
        val vault = mutableState.value.selectedVault ?: return
        if (member.me) return
        ask(Confirmation.RemoveMember(vault, member))
    }

    /** Asks to rotate the selected vault's key. */
    fun requestRotateVaultKey() {
        val vault = mutableState.value.selectedVault ?: return
        ask(Confirmation.RotateVaultKey(vault))
    }

    /** Asks to remove expired members from the selected vault. */
    fun requestSweepVault() {
        val vault = mutableState.value.selectedVault ?: return
        ask(Confirmation.SweepVault(vault))
    }

    // ── Confirmed actions ───────────────────────────────────────────────────

    /** Runs the action the user confirmed. Replacing every recovery credential uses [confirmReplaceAll]. */
    fun confirm() {
        val confirmation = mutableState.value.confirmation ?: return
        if (mutableState.value.busy || confirmation is Confirmation.ReplaceAllRecoveryPasskeys) return
        if (confirmation is Confirmation.RevokeDevice && confirmation.preview.wouldRevokeThisDevice) return
        mutableState.update { it.copy(confirmation = null) }
        operation { run(confirmation) }
    }

    /** Replaces every recovery credential with [count] (1 or 2) new ones, once confirmed. */
    fun confirmReplaceAll(count: Int) {
        val state = mutableState.value
        if (state.busy || state.confirmation != Confirmation.ReplaceAllRecoveryPasskeys || count !in 1..2) return
        mutableState.update { it.copy(confirmation = null) }
        operation {
            try {
                val failedVaults = withRecoveryRotation { backend.replacePasskeys(count) }
                mutableState.update {
                    it.copy(
                        recovery = null,
                        message = if (failedVaults.isEmpty()) REPLACED_ALL_TEXT else recoveryUpdatedNotice(failedVaults),
                    )
                }
            } catch (e: DernFailure.Locked) {
                throw e
            } catch (e: DernFailure) {
                mutableState.update { it.copy(recovery = null) }
                throw DernFailure.Failed(REPLACE_ALL_UNCONFIRMED_TEXT.withReason(e))
            }
        }
    }

    private suspend fun run(confirmation: Confirmation) {
        when (confirmation) {
            Confirmation.AddRecoveryPasskey -> changeRecovery(RecoveryAction.ADD, target = null)
            is Confirmation.ReplaceRecoveryPasskey -> changeRecovery(RecoveryAction.REPLACE, confirmation.handle)
            is Confirmation.RemoveRecoveryPasskey -> changeRecovery(RecoveryAction.REMOVE, confirmation.handle)
            Confirmation.ReplaceAllRecoveryPasskeys -> Unit
            is Confirmation.RevokeDevice -> revoke(confirmation)
            is Confirmation.DiscardPendingWrite -> {
                backend.dropPendingWrite(confirmation.write.id)
                refreshOutboxAndVaults()
                mutableState.update { it.copy(message = "Discarded the local changes to ${confirmation.write.itemName}.") }
            }
            is Confirmation.PromoteBranch -> {
                val conflict = confirmation.conflict
                backend.resolveVaultConflict(conflict.vault, conflict.itemId, confirmation.branch.digestHex)
                refreshOutboxAndVaults()
                mutableState.update {
                    it.copy(message = "Kept version ${confirmation.branch.version} of ${conflict.itemName}.")
                }
            }
            is Confirmation.RemoveMember -> {
                val epoch = backend.unshareVault(confirmation.vault.reference, confirmation.member.did)
                loadMembers(confirmation.vault)
                mutableState.update {
                    it.copy(message = "Removed ${confirmation.member.did}. The vault key is now at epoch $epoch.")
                }
            }
            is Confirmation.RotateVaultKey -> {
                val epoch = backend.rotateVault(confirmation.vault.reference)
                mutableState.update { it.copy(message = "Rotated the vault key to epoch $epoch.") }
            }
            is Confirmation.SweepVault -> {
                val removed = backend.sweepVault(confirmation.vault.reference)
                loadMembers(confirmation.vault)
                mutableState.update { it.copy(message = "Removed ${removed.size} expired member(s).") }
            }
        }
    }

    /** Adds, replaces or removes a recovery passkey; replacing and removing rotate the account. */
    private suspend fun changeRecovery(action: RecoveryAction, target: String?) {
        val current = mutableState.value.recovery ?: return
        mutableState.update { it.copy(testedPasskey = null) }
        try {
            val outcome = if (target == null) {
                backend.manageRecoveryPasskey(action, current.revision, null)
            } else {
                withRecoveryRotation { backend.manageRecoveryPasskey(action, current.revision, target) }
            }
            val updated = backend.recoveryPasskeys()
            mutableState.update {
                it.copy(
                    recovery = updated,
                    message = if (target == null) ADDED_TEXT else recoveryUpdatedNotice(outcome.failedVaults),
                )
            }
        } catch (e: DernFailure.Locked) {
            throw e
        } catch (e: DernFailure) {
            // The change may have taken effect: never leave the old set on screen.
            mutableState.update { it.copy(recovery = null) }
            throw DernFailure.Failed(CHANGE_UNCONFIRMED_TEXT.withReason(e))
        }
    }

    private suspend fun revoke(confirmation: Confirmation.RevokeDevice) {
        val result = try {
            backend.revokeDeviceWithPasskey(confirmation.device.id)
        } catch (e: DernFailure.Locked) {
            throw e
        } catch (e: DernFailure) {
            throw DernFailure.Failed(REVOKE_UNCONFIRMED_TEXT.withReason(e))
        } finally {
            refreshDevicesQuietly()
        }
        val failed = if (result.failedVaults.isEmpty()) {
            ""
        } else {
            " These vaults were not rotated; rotate them again: ${result.failedVaults.joinToString("; ")}"
        }
        mutableState.update {
            it.copy(message = "Revoked ${confirmation.device.name}; rotated ${result.rotatedVaults.size} vault(s).$failed")
        }
    }

    /**
     * Runs a recovery change that rotates the account. Rust may publish the
     * new root before a later vault rotation fails, so the old fingerprint
     * is hidden whatever happens and read again afterwards; when it cannot
     * be read, the change counts as unconfirmed. Ported from the Flutter
     * controller's `withRecoveryRotation`.
     */
    private suspend fun <T> withRecoveryRotation(rotate: suspend () -> T): T {
        val result = try {
            rotate()
        } finally {
            mutableState.update { it.copy(trustAnchor = null) }
            loadTrustAnchor()
        }
        if (mutableState.value.trustAnchor == null) throw DernFailure.Failed(ACCOUNT_UNCONFIRMED_TEXT)
        refreshDevicesQuietly()
        return result
    }

    // ── Loading ─────────────────────────────────────────────────────────────

    private suspend fun loadTrustAnchor() {
        val anchor = try {
            backend.trustAnchor()
        } catch (e: CancellationException) {
            throw e
        } catch (_: Exception) {
            null
        }
        mutableState.update { it.copy(trustAnchor = anchor) }
    }

    /** Copies the trust anchor fingerprint, a public value. */
    fun copyTrustAnchor() = operation(exclusive = false) {
        val anchor = mutableState.value.trustAnchor ?: return@operation
        clipboard.copyPublic(anchor)
        mutableState.update { it.copy(message = "Account fingerprint copied.") }
    }

    private suspend fun refreshDevices() {
        val devices = backend.devices()
        mutableState.update { it.copy(devices = devices) }
    }

    private suspend fun refreshDevicesQuietly() {
        try {
            refreshDevices()
        } catch (e: CancellationException) {
            throw e
        } catch (_: Exception) {
            // The action's own outcome is what the user sees.
        }
    }

    private suspend fun refreshOutboxAndVaults() {
        val vaults = backend.vaults().map { VaultChoice(it.reference, it.name) }
        val writes = backend.pendingWrites()
        val conflicts = vaults.flatMap { vault ->
            backend.vaultConflicts(vault.reference).map { entry ->
                ConflictUi(
                    vault = entry.vault,
                    itemId = entry.itemId,
                    itemName = entry.itemName,
                    // Only what the list shows: never the branches' fields or notes.
                    branches = entry.branches.map { ConflictBranchUi(it.digestHex, it.version, it.authorDevice, it.isWinner) },
                )
            }
        }
        val selected = mutableState.value.selectedVault?.takeIf { it in vaults } ?: vaults.firstOrNull()
        val reselected = selected != mutableState.value.selectedVault
        mutableState.update {
            it.copy(
                vaults = vaults,
                pendingWrites = writes,
                conflicts = conflicts,
                selectedVault = selected,
                members = if (selected == null) emptyList() else it.members,
            )
        }
        if (selected != null && reselected) loadMembers(selected)
    }

    private suspend fun loadMembers(vault: VaultChoice) {
        val members = backend.members(vault.reference)
        mutableState.update { if (it.selectedVault == vault) it.copy(members = members) else it }
    }

    // ── Plumbing ────────────────────────────────────────────────────────────

    private fun ask(confirmation: Confirmation) {
        if (mutableState.value.busy) return
        mutableState.update { it.copy(confirmation = confirmation) }
    }

    /**
     * Runs [block], one at a time when [exclusive], turning every failure
     * into a message the screen shows.
     */
    private fun operation(exclusive: Boolean = true, block: suspend () -> Unit) {
        if (exclusive && mutableState.value.busy) return
        if (exclusive) mutableState.update { it.copy(busy = true) }
        viewModelScope.launch {
            try {
                block()
            } catch (e: CancellationException) {
                throw e
            } catch (e: DernFailure) {
                mutableState.update { it.copy(message = e.userMessage) }
            } catch (_: Exception) {
                mutableState.update { it.copy(message = GENERIC_TEXT) }
            } finally {
                if (exclusive) mutableState.update { it.copy(busy = false) }
            }
        }
    }

    override fun onCleared() {
        pastedTicket = null
        pollJob?.cancel()
        // A device being added with no screen to show its code never waits for an approval.
        if (sponsor != null) sponsors.cancel()
        sponsor = null
    }

    companion object {
        /** How often the add-device screen polls its session, as Flutter did. */
        val POLL_INTERVAL = 500.milliseconds

        internal const val GENERIC_TEXT = "Something went wrong. Try again."
        internal const val RECOVERY_UNVERIFIED_TEXT =
            "Could not verify the current set. Check your connection and try again."
        internal const val TEST_FAILED_TEXT = "Could not verify that passkey. Choose an enrolled credential."
        internal const val ADDED_TEXT = "Passkey added. Test it from another device before relying on it."
        internal const val CHANGE_UNCONFIRMED_TEXT =
            "Change unconfirmed. Keep all passkeys. Reload and check your account and vaults before retrying."
        internal const val REPLACED_ALL_TEXT =
            "Recovery credentials replaced. Save the new account fingerprint independently."
        internal const val REPLACE_ALL_UNCONFIRMED_TEXT =
            "Replacement was not confirmed. Keep all credentials and verify account and vault access before continuing."
        internal const val ACCOUNT_UNCONFIRMED_TEXT = "Could not confirm the updated account."
        internal const val REVOKE_UNCONFIRMED_TEXT =
            "Revocation was not confirmed. Check device access before continuing."
        internal const val REJECTED_TEXT = "The new device was rejected. Nothing was added."
        internal const val CANCELLED_TEXT = "Adding the device was cancelled."
        internal const val TICKET_COPIED_TEXT = "Pairing ticket copied. Dern clears it from the clipboard shortly."
    }
}

/**
 * A recovery change takes effect even when some owned vaults could not be
 * rotated, so those are named alongside the success, never as a failure.
 */
internal fun recoveryUpdatedNotice(failedVaults: List<String>): String {
    val updated = "Recovery updated. Save the new account fingerprint independently."
    if (failedVaults.isEmpty()) return updated
    return "$updated These vaults were not rotated; rotate them again: ${failedVaults.joinToString("; ")}"
}

/** This text, then why Rust refused, when Rust said more than the generic text. */
private fun String.withReason(failure: DernFailure): String =
    if (failure.userMessage == DevicesViewModel.GENERIC_TEXT) this else "$this (${failure.userMessage})"

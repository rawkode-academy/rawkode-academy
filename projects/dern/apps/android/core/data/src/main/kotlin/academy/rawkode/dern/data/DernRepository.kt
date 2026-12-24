package academy.rawkode.dern.data

import academy.rawkode.dern.core.AccountCheck
import academy.rawkode.dern.core.AccountInfo
import academy.rawkode.dern.core.AccountProfileSummary
import academy.rawkode.dern.core.AttachmentSummary
import academy.rawkode.dern.core.ClipboardStatus
import academy.rawkode.dern.core.DernBackupExport
import academy.rawkode.dern.core.DernBackupHeaderInfo
import academy.rawkode.dern.core.DernClientInterface
import academy.rawkode.dern.core.DeviceStatus
import academy.rawkode.dern.core.DeviceSummary
import academy.rawkode.dern.core.GeneratedSecretInfo
import academy.rawkode.dern.core.GeneratorHistoryInfo
import academy.rawkode.dern.core.GeneratorParams
import academy.rawkode.dern.core.GeneratorStrengthInfo
import academy.rawkode.dern.core.ImportApplyResult
import academy.rawkode.dern.core.ImportDestinationChoice
import academy.rawkode.dern.core.ImportDuplicatePolicy
import academy.rawkode.dern.core.ImportPreviewInfo
import academy.rawkode.dern.core.ImportSourceFormat
import academy.rawkode.dern.core.ItemDetail
import academy.rawkode.dern.core.ItemHistoryVersion
import academy.rawkode.dern.core.ItemSummary
import academy.rawkode.dern.core.ItemTypeInfo
import academy.rawkode.dern.core.ItemVersionDiffEntry
import academy.rawkode.dern.core.LockReason
import academy.rawkode.dern.core.MemberInfo
import academy.rawkode.dern.core.OutboxFlushSummary
import academy.rawkode.dern.core.PasskeyChoice
import academy.rawkode.dern.core.PasskeyChoiceResult
import academy.rawkode.dern.core.PasskeyCreateParams
import academy.rawkode.dern.core.PasskeyCreatedResult
import academy.rawkode.dern.core.PasskeySetup
import academy.rawkode.dern.core.PasskeySetupResult
import academy.rawkode.dern.core.PasskeySummary
import academy.rawkode.dern.core.PdsPurgeSummary
import academy.rawkode.dern.core.PendingWriteSummary
import academy.rawkode.dern.core.QrMatrix
import academy.rawkode.dern.core.PlaintextExportResult
import academy.rawkode.dern.core.Protection
import academy.rawkode.dern.core.RecoveryAction
import academy.rawkode.dern.core.RecoveryPasskeyResult
import academy.rawkode.dern.core.RecoveryPasskeys
import academy.rawkode.dern.core.ReauthChallenge
import academy.rawkode.dern.core.ReauthProof
import academy.rawkode.dern.core.ReauthScope
import academy.rawkode.dern.core.ReceivedPasskey
import academy.rawkode.dern.core.ReauthTicket
import academy.rawkode.dern.core.RevokeDeviceResult
import academy.rawkode.dern.core.RevokePreview
import academy.rawkode.dern.core.RichItemInput
import academy.rawkode.dern.core.SearchItemSummary
import academy.rawkode.dern.core.SecretCopyKind
import academy.rawkode.dern.core.SessionPolicy
import academy.rawkode.dern.core.SessionPolicyLimits
import academy.rawkode.dern.core.SessionState
import academy.rawkode.dern.core.ShamirSecretInfo
import academy.rawkode.dern.core.ShamirSplitInfo
import academy.rawkode.dern.core.ShareInvite
import academy.rawkode.dern.core.SetupListener
import academy.rawkode.dern.core.SignInListener
import academy.rawkode.dern.core.IntroductionListener
import academy.rawkode.dern.core.SponsorListener
import academy.rawkode.dern.core.SshKeyAlgorithm
import academy.rawkode.dern.core.SshKeyCheck
import academy.rawkode.dern.core.TotpCode
import academy.rawkode.dern.core.TrustedApp
import academy.rawkode.dern.core.UnlockMethod
import academy.rawkode.dern.core.UnlockOrigin
import academy.rawkode.dern.core.VaultConflictEntry
import academy.rawkode.dern.core.VaultItemSummary
import academy.rawkode.dern.core.VaultSummary
import academy.rawkode.dern.core.WatchtowerReportInfo
import academy.rawkode.dern.security.SecretInput
import android.util.Log
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.CoroutineDispatcher
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.channels.BufferOverflow
import kotlinx.coroutines.channels.Channel
import kotlinx.coroutines.flow.Flow
import kotlinx.coroutines.flow.MutableSharedFlow
import kotlinx.coroutines.flow.asSharedFlow
import kotlinx.coroutines.flow.channelFlow
import kotlinx.coroutines.flow.map
import kotlinx.coroutines.flow.merge
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import java.security.SecureRandom
import java.util.Base64

/** A vault list, and whether it was verified against the PDS or read from the local cache. */
data class VaultList(val vaults: List<VaultSummary>, val verified: Boolean)

/**
 * Typed `suspend` functions for every `DernClient` call the native app
 * makes. Screens and view models call this, never the client.
 *
 * Every call goes through [call]:
 * - it runs on [io], never on the caller's thread, so nothing from the
 *   bindings blocks the main thread;
 * - errors become [DernFailure], with user-safe text, and import errors are
 *   redacted;
 * - post-operation hooks ([PostOperation]) run inside the repository after
 *   a success, so no screen can forget them;
 * - a result that may carry a secret is dropped with [DernFailure.Locked]
 *   when [LockController.lockEpoch] changed while the call ran. Rust's own
 *   lock-generation guard refuses such results first; this is the client's
 *   defence in depth, sound because the lock fan-out bumps the epoch before
 *   anything else.
 */
class DernRepository(
    private val handle: ClientHandle,
    private val lock: LockController,
    private val autofillCaches: AutofillCaches,
    private val sync: SyncScheduler,
    private val deviceKeys: DeviceKeyStorage,
    private val signIn: SignInLauncher,
    private val recovery: RecoveryCeremonies,
    val approvals: PendingApprovals,
    private val functions: DernFunctions = BindingsFunctions,
    private val io: CoroutineDispatcher = Dispatchers.IO,
    private val random: SecureRandom = SecureRandom(),
) : ReauthenticationAuthority, SessionPolicyStore, WatchtowerAudits, KeyringProtectionStore {
    /** Emits whenever a background sync changed what the vaults hold. */
    val syncChanges: Flow<Unit>
        get() = sync.syncChanges

    private val expiredSignIns = MutableSharedFlow<Long>(
        extraBufferCapacity = 1,
        onBufferOverflow = BufferOverflow.DROP_OLDEST,
    )

    /**
     * Emits the lock epoch a call started in whenever it failed with
     * [DernFailure.SessionExpired]: the stored sign-in expired while the
     * app was unlocked. The unlocked shell offers to sign in again; the
     * epoch lets it ignore a call from a session that has since locked.
     */
    val sessionExpiries: Flow<Long> = expiredSignIns.asSharedFlow()

    private val verifiedVaultLists = MutableSharedFlow<List<VaultSummary>>(
        extraBufferCapacity = 1,
        onBufferOverflow = BufferOverflow.DROP_OLDEST,
    )

    /**
     * Emits whenever the outbox's pending writes may have changed: a write
     * was queued, a background sync ran or a verification finished. It
     * carries no value: readers ask [pendingWrites] again.
     */
    val outboxChanges: Flow<Unit>
        get() = merge(sync.syncChanges, verifiedVaultLists.map {})

    // ── The call wrapper ────────────────────────────────────────────────────

    /**
     * Runs [block] against the client as [kind] describes. See the class
     * documentation for what every call guarantees.
     */
    suspend fun <T> call(kind: CallKind, block: suspend (DernClientInterface) -> T): T {
        val epoch = lock.lockEpoch.value
        val result = withContext(io) {
            val value = try {
                block(handle.client())
            } catch (e: CancellationException) {
                throw e
            } catch (e: Throwable) {
                val failure = e.toFailure(kind.redaction)
                if (failure is DernFailure.SessionExpired) expiredSignIns.tryEmit(epoch)
                throw failure
            }
            runHooks(kind.after)
            value
        }
        if (kind.mayReturnSecrets && lock.lockEpoch.value != epoch) {
            wipe(result)
            throw DernFailure.Locked()
        }
        return result
    }

    /** Like [call], for the bindings' free functions. */
    private suspend fun <T> function(kind: CallKind, block: (DernFunctions) -> T): T =
        call(kind) { block(functions) }

    private fun runHooks(hooks: List<PostOperation>) {
        for (hook in hooks) {
            // One failing hook never stops the others: an account reset must
            // still run when deleting the Keystore key failed.
            try {
                when (hook) {
                    PostOperation.ClearLoginIndex -> autofillCaches.clearLoginIndex()
                    PostOperation.ScheduleSync -> sync.scheduleSync()
                    PostOperation.Unlocked -> lock.onUnlocked(UnlockOrigin.APP)
                    PostOperation.DeleteStoredDeviceKey -> deviceKeys.deleteStoredKey()
                    PostOperation.AccountReset -> {
                        try {
                            deviceKeys.deleteStoredKey()
                        } finally {
                            lock.onAccountReset()
                        }
                    }
                }
            } catch (e: CancellationException) {
                throw e
            } catch (_: Exception) {
                Log.w(TAG, "A post-operation hook failed")
            }
        }
    }

    /** Zeroes a dropped result where the JVM allows it (byte arrays; strings are immutable). */
    private fun wipe(result: Any?) {
        if (result is ByteArray) result.fill(0)
    }

    // ── Status, unlock and the session ──────────────────────────────────────

    /** Where this device is: not set up, locked or unlocked. */
    suspend fun status(): DeviceStatus = call(CallKind.Read) { it.status() }

    /** How the stored keyring is sealed, or `null` when none is stored. */
    override suspend fun unlockMethod(): UnlockMethod? = call(CallKind.Read) { it.unlockMethod() }

    /** Whether [protection] opens the stored keyring. */
    override suspend fun keyringOpensWith(protection: Protection): Boolean =
        call(CallKind.Read) { it.keyringOpensWith(protection) }

    /**
     * Opens the keyring from the main app. With [presencePublicKey], Rust
     * also seals it as this device's presence key with the same secret,
     * unless the keyring holds it already; if that fails, Rust locks again
     * and the unlock fails.
     */
    override suspend fun unlock(protection: Protection, presencePublicKey: ByteArray?): AccountInfo =
        call(CallKind.change(PostOperation.ClearLoginIndex, PostOperation.Unlocked)) {
            if (presencePublicKey == null) {
                it.unlockFrom(protection, UnlockOrigin.APP)
            } else {
                it.unlockEnrollingPresenceKey(protection, UnlockOrigin.APP, presencePublicKey)
            }
        }

    // ── Re-authentication (WP-C4) ───────────────────────────────────────────

    /**
     * A challenge for [scope] on the active account. [acknowledgedRisk]
     * records the user's acknowledgement of an export's risk in it.
     */
    override suspend fun beginReauthentication(scope: ReauthScope, acknowledgedRisk: Boolean): ReauthChallenge =
        call(CallKind.change()) { it.beginReauth(scope, acknowledgedRisk) }

    /**
     * Answers the challenge [nonce] with [proof]. Rust checks it (a
     * passphrase counts against the wrong-secret limit) and returns a
     * single-use ticket; a failed proof spends the challenge.
     */
    override suspend fun completeReauthentication(nonce: ByteArray, proof: ReauthProof): ReauthTicket =
        call(CallKind.change()) { it.completeReauth(nonce, proof) }

    /** Whether the keyring's presence key is [publicKey]. */
    override suspend fun presenceKeyEnrolled(publicKey: ByteArray): Boolean =
        call(CallKind.Read) { it.presenceKeyEnrolledIs(publicKey) }

    /** Seals [publicKey] as this device's presence key; [current] must open the keyring. */
    override suspend fun enrolPresenceKey(current: Protection, publicKey: ByteArray) =
        call(CallKind.change()) { it.enrolPresenceKey(current, publicKey) }

    /**
     * Locks now through the one lock path: asks Rust to lock and returns
     * once Rust locked and its listener ran the fan-out (the epoch first,
     * then the hooks, pending approvals among them).
     */
    suspend fun lock() {
        lock.lockNow(LockReason.EXPLICIT)
        lock.awaitLockRequests()
    }

    /** The session now; a passed deadline locks here. */
    suspend fun sessionState(): SessionState = call(CallKind.Read) { it.sessionState() }

    /** The session policy in force. */
    override suspend fun sessionPolicy(): SessionPolicy = call(CallKind.Read) { it.sessionPolicy() }

    /** The range Rust clamps the policy to. */
    suspend fun sessionPolicyLimits(): SessionPolicyLimits =
        function(CallKind.Read) { it.sessionPolicyLimits() }

    /** How long a secret copy stays on the clipboard before Rust wipes it, in seconds. */
    suspend fun sensitiveClipboardTtlSeconds(): ULong =
        function(CallKind.Read) { it.sensitiveClipboardTtlSeconds() }

    /**
     * Changes the session policy. Tightening needs nothing; loosening needs
     * [reauthentication], a [ReauthScope.LOOSEN_POLICY] ticket Rust redeems.
     */
    override suspend fun setSessionPolicy(policy: SessionPolicy, reauthentication: ReauthTicket?): SessionPolicy =
        call(CallKind.change()) { it.setSessionPolicyWithReauth(policy, reauthentication) }

    /** The apps the user trusts to name the website they show, on this phone. */
    suspend fun trustedApps(): List<TrustedApp> = call(CallKind.Read) { it.trustedApps() }

    /**
     * Trusts [packageName], signed with [certSha256s], to name the website it
     * shows, authorised by [reauthentication], a [ReauthScope.TRUST_APP]
     * ticket: autofill then offers it any login.
     */
    suspend fun trustApp(packageName: String, certSha256s: List<String>, reauthentication: ReauthTicket) =
        call(CallKind.change()) { it.trustApp(packageName, certSha256s, reauthentication) }

    /** Stops trusting [packageName] at once; it needs no proof. */
    suspend fun untrustApp(packageName: String) = call(CallKind.change()) { it.untrustApp(packageName) }

    /**
     * Re-seals the keyring with [protection], authorised by
     * [reauthentication], a [ReauthScope.CHANGE_PROTECTION] ticket.
     */
    override suspend fun changeProtection(reauthentication: ReauthTicket, protection: Protection) {
        // A keyring that moves to a passphrase leaves no Keystore key behind.
        val kind = if (protection is Protection.Passphrase) {
            CallKind.change(PostOperation.DeleteStoredDeviceKey)
        } else {
            CallKind.change()
        }
        call(kind) { it.changeProtectionWithReauth(reauthentication, protection) }
    }

    // ── Sign-in ─────────────────────────────────────────────────────────────

    /** Signs in again after the stored session expired. Needs an unlocked client. */
    suspend fun reauthorize() = signingIn {
        call(CallKind.change()) { it.reauthorize(signInListener()) }
    }

    /** Hands Rust a callback URL the user pasted; Rust checks its state and port. */
    suspend fun submitOauthCallback(callbackUrl: String) =
        call(CallKind.change()) { it.submitOauthCallback(callbackUrl) }

    /** Cancels the pending sign-in. */
    suspend fun cancelPendingOauth() {
        try {
            call(CallKind.change()) { it.cancelPendingOauth() }
        } finally {
            signIn.signInEnded()
        }
    }

    /**
     * Cancels the pending sign-in at once, on the calling thread: when it
     * returns, Rust has ended the sign-in that was pending, so no sign-in
     * started afterwards can be the one it cancels.
     */
    fun cancelPendingOauthNow() {
        try {
            handle.client().cancelPendingOauth()
        } catch (_: Exception) {
            // No client, or nothing pending: nothing to cancel.
        } finally {
            signIn.signInEnded()
        }
    }

    /**
     * Runs an OAuth-bearing [block] and ends the sign-in whatever happens.
     * When the launcher refused the sign-in page (not `https`), the
     * operation fails with that refusal rather than Rust's cancellation.
     */
    private suspend fun <T> signingIn(block: suspend () -> T): T {
        // A refusal left over from an earlier sign-in is not this one's.
        signIn.takeRefusal()
        return try {
            block()
        } catch (e: DernFailure) {
            throw signIn.takeRefusal() ?: e
        } finally {
            signIn.signInEnded()
        }
    }

    private fun signInListener(): SignInListener = object : SignInListener {
        override fun openSignIn(url: String) = signIn.open(url)
    }

    // ── Set-up, pairing and accounts ────────────────────────────────────────

    /**
     * Creates an account with recovery passkeys, or recovers one with a
     * passkey ([mode]), sealing the keyring with [protection].
     */
    suspend fun setupWithPasskeys(
        handle: String,
        deviceName: String,
        mode: PasskeySetup,
        protection: Protection,
    ): PasskeySetupResult = signingIn {
        val ceremony = recovery.create()
        call(CallKind.change(PostOperation.ClearLoginIndex, PostOperation.Unlocked)) { client ->
            ceremony.perform {
                client.setupWithPasskeys(
                    handle,
                    ceremony.settings(deviceName),
                    mode,
                    protection,
                    signInOnlySetupListener(),
                    ceremony.provider,
                )
            }
        }
    }

    /**
     * Pairs this device with an enrolled one. [onTicket] receives the ticket
     * to show when the user did not bring one; the pairing code goes to
     * [approvals].
     */
    suspend fun pair(
        handle: String,
        deviceName: String,
        protection: Protection,
        ticket: String?,
        onTicket: (String) -> Unit,
    ): AccountInfo = signingIn {
        val listener = object : SetupListener {
            override fun openSignIn(url: String) = signIn.open(url)

            override fun showTicket(ticket: String) {
                signIn.signInEnded()
                onTicket(ticket)
            }

            override fun approvePairingCode(code: String): Boolean {
                signIn.signInEnded()
                return approvals.request(ApprovalPrompt(code))
            }
        }
        call(CallKind.change(PostOperation.ClearLoginIndex, PostOperation.Unlocked)) {
            it.pair(handle, deviceName, protection, ticket, listener)
        }
    }

    private fun signInOnlySetupListener(): SetupListener = object : SetupListener {
        override fun openSignIn(url: String) = signIn.open(url)
        override fun showTicket(ticket: String) {}
        override fun approvePairingCode(code: String): Boolean = false
    }

    /**
     * [text], a pairing ticket or a Shamir share, as the QR module matrix
     * `QrCode` draws: Rust encodes it, Kotlin never does. The matrix encodes
     * the secret, so it is dropped when a lock lands while Rust encodes it.
     */
    suspend fun qrMatrix(text: String): QrMatrix = function(CallKind.Secret) { it.qrMatrix(text) }

    /** The account and device the app is unlocked as. */
    suspend fun account(): AccountInfo = call(CallKind.Read) { it.account() }

    /** The account profiles in this device's keyring. */
    suspend fun listAccounts(): List<AccountProfileSummary> = call(CallKind.Read) { it.listAccounts() }

    /** Switches the active account. */
    suspend fun switchAccount(did: String): AccountInfo =
        call(CallKind.change(PostOperation.ClearLoginIndex, PostOperation.Unlocked)) { it.switchAccount(did) }

    /** The account's trust anchor fingerprint, to compare out of band. */
    suspend fun trustAnchor(): String = call(CallKind.Read) { it.trustAnchor() }

    // ── PDS purge ───────────────────────────────────────────────────────────

    /** What a purge of the signed-in account would delete. */
    suspend fun previewPurgePds(): PdsPurgeSummary = call(CallKind.Read) { it.previewPurgePds() }

    /** What a purge would delete, signing in to [handle] first. */
    suspend fun previewPurgePdsWithSignIn(handle: String): PdsPurgeSummary = signingIn {
        call(CallKind.Read) { it.previewPurgePdsWithSignIn(handle, signInListener()) }
    }

    /**
     * Deletes the account's Dern data from its PDS, authorised by
     * [reauthentication] (a [ReauthScope.PURGE] ticket) and the typed DID.
     * With [wipeLocal] this device is reset too.
     */
    suspend fun purgePdsAndReset(
        confirmDid: String,
        reauthentication: ReauthTicket,
        wipeLocal: Boolean,
    ): PdsPurgeSummary {
        val kind = if (wipeLocal) CallKind.change(PostOperation.AccountReset) else CallKind.change()
        return call(kind) { it.purgePdsAndResetWithReauth(confirmDid, reauthentication, wipeLocal) }
    }

    /** Purges the account behind [handle] after signing in, and resets this device. */
    suspend fun purgePdsWithSignIn(handle: String, confirmDid: String): PdsPurgeSummary = signingIn {
        call(CallKind.change(PostOperation.AccountReset)) {
            it.purgePdsWithSignIn(handle, confirmDid, signInListener())
        }
    }

    // ── Vaults ──────────────────────────────────────────────────────────────

    /**
     * The vaults, verified against the PDS. Every [observeVaults] collector
     * gets the verified list too, so a refresh from the app bar reaches the
     * vaults home without a second verification. Nothing is replayed: a
     * list never outlives the call's lock epoch in the flow.
     */
    suspend fun vaults(): List<VaultSummary> = verifyVaults().also { verifiedVaultLists.tryEmit(it) }

    private suspend fun verifyVaults(): List<VaultSummary> =
        call(CallKind.change(PostOperation.ClearLoginIndex)) { it.vaults() }

    /** The vaults from the local cache, without the network. */
    suspend fun cachedVaults(): List<VaultSummary> = call(CallKind.Read) { it.cachedVaults() }

    /**
     * Local-first vaults: the cached list at once, then the verified one, and
     * the verified one again after every background sync that changed
     * something and after every other [vaults] call. A failed cache read is
     * skipped; a failed verification ends the flow with its [DernFailure].
     */
    fun observeVaults(): Flow<VaultList> = channelFlow {
        val reloads = Channel<Unit>(Channel.CONFLATED)
        launch { sync.syncChanges.collect { reloads.send(Unit) } }
        launch { verifiedVaultLists.collect { send(VaultList(it, verified = true)) } }
        val cached = try {
            cachedVaults()
        } catch (e: DernFailure.Locked) {
            throw e
        } catch (_: DernFailure) {
            null
        }
        if (cached != null) send(VaultList(cached, verified = false))
        send(VaultList(verifyVaults(), verified = true))
        for (unit in reloads) send(VaultList(verifyVaults(), verified = true))
    }

    /** Fetches one vault's latest records. */
    suspend fun syncVault(vault: String): VaultSummary =
        call(CallKind.change(PostOperation.ClearLoginIndex)) { it.syncVault(vault) }

    /** Creates a vault; a personal vault can never be shared. */
    suspend fun createVault(name: String, personal: Boolean): VaultSummary =
        call(CallKind.change(PostOperation.ClearLoginIndex)) { it.createVault(name, personal) }

    /** The owner of a shared vault, to compare its fingerprint before joining. */
    suspend fun checkVaultOwner(reference: String): AccountCheck =
        call(CallKind.Read) { it.checkVaultOwner(reference) }

    /** Joins a vault shared with this account. */
    suspend fun joinVault(reference: String, fingerprint: String?): VaultSummary =
        call(CallKind.change(PostOperation.ClearLoginIndex)) { it.joinVault(reference, fingerprint) }

    /** Another account's root key fingerprint, to compare out of band before confirming it. */
    suspend fun checkAccount(account: String): AccountCheck = call(CallKind.Read) { it.checkAccount(account) }

    /**
     * Pins [did]'s root key once the user compared [fingerprint], authorised
     * by [reauthentication], a [ReauthScope.CONFIRM_ACCOUNT] ticket.
     */
    suspend fun confirmAccount(did: String, fingerprint: String, reauthentication: ReauthTicket) =
        call(CallKind.change()) { it.confirmAccountWithReauth(did, fingerprint, reauthentication) }

    /**
     * Confirms [account] (a DID or handle) by comparing a six-digit code
     * with its owner, who runs the same exchange naming this account.
     * The code goes to [approvals], whose answer pins the account only
     * when the user says the codes match. Authorised by [reauthentication],
     * a [ReauthScope.CONFIRM_ACCOUNT] ticket Rust spends before anything is
     * sent. Returns the confirmed DID.
     */
    suspend fun confirmAccountWithCode(account: String, reauthentication: ReauthTicket): String {
        val listener = object : IntroductionListener {
            // The screen shows the waiting state from the start.
            override fun waiting(other: String) = Unit

            override fun approve(code: String): Boolean =
                approvals.request(ApprovalPrompt(code, account = account))
        }
        return call(CallKind.change()) { it.confirmAccountWithCode(account, reauthentication, listener) }
    }

    /**
     * Shares a vault with a confirmed account as [role] (`reader`, `writer`
     * or `owner`). Granting `owner` needs [reauthentication], a
     * [ReauthScope.GRANT_OWNER] ticket; other roles need none.
     */
    suspend fun shareVault(
        vault: String,
        did: String,
        role: String,
        expiresInSeconds: ULong?,
        reauthentication: ReauthTicket?,
    ): ShareInvite = call(CallKind.change(PostOperation.ClearLoginIndex)) {
        it.shareVaultWithReauth(vault, did, role, expiresInSeconds, reauthentication)
    }

    /**
     * Shares one item with a confirmed account; it moves into a vault of its
     * own. Granting `owner` needs [reauthentication], as [shareVault] does.
     */
    suspend fun shareItem(
        vault: String,
        name: String,
        did: String,
        role: String,
        expiresInSeconds: ULong?,
        reauthentication: ReauthTicket?,
    ): ShareInvite = call(CallKind.change(PostOperation.ClearLoginIndex)) {
        it.shareItemWithReauth(vault, name, did, role, expiresInSeconds, reauthentication)
    }

    /** A vault's members. */
    suspend fun members(vault: String): List<MemberInfo> = call(CallKind.Read) { it.members(vault) }

    /** Removes a member; returns the new key epoch. */
    suspend fun unshareVault(vault: String, did: String): ULong =
        call(CallKind.change(PostOperation.ClearLoginIndex)) { it.unshareVault(vault, did) }

    /** Rotates a vault's key; returns the new key epoch. */
    suspend fun rotateVault(vault: String): ULong =
        call(CallKind.change(PostOperation.ClearLoginIndex)) { it.rotateVault(vault) }

    /** Removes revoked members' access; returns who was removed. */
    suspend fun sweepVault(vault: String): List<String> =
        call(CallKind.change(PostOperation.ClearLoginIndex)) { it.sweepVault(vault) }

    // ── Items ───────────────────────────────────────────────────────────────

    /** The live items of a vault. */
    suspend fun items(vault: String): List<ItemSummary> = call(CallKind.Read) { it.items(vault) }

    /** The archived items of a vault. */
    suspend fun archivedItems(vault: String): List<ItemSummary> = call(CallKind.Read) { it.archivedItems(vault) }

    /** The items in a vault's Trash. */
    suspend fun trashedItems(vault: String): List<ItemSummary> = call(CallKind.Read) { it.trashedItems(vault) }

    /** The archived items of every vault. */
    suspend fun allArchivedItems(): List<VaultItemSummary> = call(CallKind.Read) { it.allArchivedItems() }

    /** The items in every vault's Trash. */
    suspend fun allTrashedItems(): List<VaultItemSummary> = call(CallKind.Read) { it.allTrashedItems() }

    /** Searches the encrypted local index (names, kinds, tags, URLs; no secrets). */
    suspend fun searchItems(query: String): List<SearchItemSummary> = call(CallKind.Read) { it.searchItems(query) }

    /** One item, decrypted. Dropped when Dern locks while it loads. */
    suspend fun item(vault: String, nameOrId: String): ItemDetail = call(CallKind.Secret) { it.item(vault, nameOrId) }

    /**
     * Whether the `#SshKey` item [nameOrId] holds a usable keypair. Rust
     * reads the key; the answer carries none of it.
     */
    suspend fun checkSshKey(vault: String, nameOrId: String): SshKeyCheck =
        call(CallKind.Read) { it.checkSshKey(vault, nameOrId) }

    /** The item types a vault's CUE defines. */
    suspend fun itemTypes(vault: String): List<ItemTypeInfo> = call(CallKind.Read) { it.itemTypes(vault) }

    /** The secret fields of an item type. */
    suspend fun secretFields(vault: String, kind: String): List<String> =
        call(CallKind.Read) { it.secretFields(vault, kind) }

    /** Whether a field is secret; Rust decides, and unknown fields are secret. */
    suspend fun isSecretField(kind: String, key: String): Boolean =
        function(CallKind.Read) { it.isSecretField(kind, key) }

    /** Whether a custom field of kind [fieldKind] is masked; Rust decides. */
    suspend fun isSecretCustomField(kind: String, fieldKind: String): Boolean =
        function(CallKind.Read) { it.isSecretCustomField(kind, fieldKind) }

    /**
     * Saves an item through the offline outbox: the write is queued locally
     * and published in the background. With [edited] it replaces the version
     * the user edited, and Rust refuses an item that changed since; without,
     * it creates an item in [vault], and Rust refuses a name already in use.
     */
    suspend fun saveItem(vault: String, edited: EditedItem?, input: RichItemInput): PendingWriteSummary =
        queueOfflineWrite(edited?.vault ?: vault, edited?.itemId, edited?.version, "save", input)

    /** Deletes an item outright (the app's UI uses Trash instead). */
    suspend fun deleteItem(vault: String, name: String) =
        call(CallKind.change(PostOperation.ClearLoginIndex)) { it.deleteItem(vault, name) }

    /** Moves an item to Trash. */
    suspend fun trashItem(vault: String, nameOrId: String) =
        call(CallKind.change(PostOperation.ClearLoginIndex)) { it.trashItem(vault, nameOrId) }

    /** Restores an item from Trash. */
    suspend fun restoreTrashedItem(vault: String, nameOrId: String) =
        call(CallKind.change(PostOperation.ClearLoginIndex)) { it.restoreTrashedItem(vault, nameOrId) }

    /** Deletes an item in Trash for good. */
    suspend fun purgeTrashedItem(vault: String, nameOrId: String) =
        call(CallKind.change(PostOperation.ClearLoginIndex)) { it.purgeTrashedItem(vault, nameOrId) }

    /** Pins or unpins an item as a favourite. */
    suspend fun setItemFavorite(vault: String, nameOrId: String, favorite: Boolean) =
        call(CallKind.change(PostOperation.ClearLoginIndex)) { it.setItemFavorite(vault, nameOrId, favorite) }

    /** Archives or unarchives an item. */
    suspend fun setItemArchived(vault: String, nameOrId: String, archived: Boolean) =
        call(CallKind.change(PostOperation.ClearLoginIndex)) { it.setItemArchived(vault, nameOrId, archived) }

    /** An item's versions. */
    suspend fun itemHistory(vault: String, nameOrId: String): List<ItemHistoryVersion> =
        call(CallKind.Secret) { it.itemHistory(vault, nameOrId) }

    /** What changed between two versions; secret values show only as changed. */
    suspend fun itemVersionDiff(
        vault: String,
        nameOrId: String,
        fromVersion: ULong,
        toVersion: ULong,
    ): List<ItemVersionDiffEntry> =
        call(CallKind.Secret) { it.itemVersionDiff(vault, nameOrId, fromVersion, toVersion) }

    /** Restores an earlier version as the newest. */
    suspend fun restoreItemVersion(vault: String, nameOrId: String, version: ULong): ItemDetail =
        call(CallKind.secretChange(PostOperation.ClearLoginIndex)) {
            it.restoreItemVersion(vault, nameOrId, version)
        }

    /** Encrypts and attaches a file. */
    suspend fun uploadAttachment(
        vault: String,
        nameOrId: String,
        filename: String,
        mimeType: String,
        data: ByteArray,
    ): AttachmentSummary = call(CallKind.change(PostOperation.ClearLoginIndex)) {
        it.uploadAttachment(vault, nameOrId, filename, mimeType, data)
    }

    /** An attachment, decrypted. Dropped (and zeroed) when Dern locks while it loads. */
    suspend fun downloadAttachment(vault: String, nameOrId: String, blobId: String): ByteArray =
        call(CallKind.Secret) { it.downloadAttachment(vault, nameOrId, blobId) }

    /** Removes an attachment. */
    suspend fun deleteAttachment(vault: String, nameOrId: String, blobId: String) =
        call(CallKind.change(PostOperation.ClearLoginIndex)) { it.deleteAttachment(vault, nameOrId, blobId) }

    // ── Outbox and conflicts ────────────────────────────────────────────────

    /** Writes waiting to be published, for one vault or all. */
    suspend fun pendingWrites(vault: String?): List<PendingWriteSummary> =
        call(CallKind.Read) { it.pendingWrites(vault) }

    /** Queues a write locally and schedules its publication. */
    suspend fun queueOfflineWrite(
        vault: String,
        itemId: String?,
        itemVersion: ULong?,
        opKind: String,
        item: RichItemInput?,
    ): PendingWriteSummary = call(CallKind.change(PostOperation.ClearLoginIndex, PostOperation.ScheduleSync)) {
        it.queueOfflineWrite(vault, itemId, itemVersion, opKind, item)
    }

    /** Publishes the outbox now ("Sync now"). */
    suspend fun flushOutbox(vault: String?): OutboxFlushSummary =
        call(CallKind.change(PostOperation.ClearLoginIndex)) { it.flushOutbox(vault) }

    /** Discards a queued write. */
    suspend fun dropPendingWrite(writeId: String) =
        call(CallKind.change(PostOperation.ClearLoginIndex)) { it.dropPendingWrite(writeId) }

    /** Resolves a write that conflicted with the PDS. */
    suspend fun resolveOutboxConflict(writeId: String, keepLocal: Boolean) =
        call(CallKind.change(PostOperation.ClearLoginIndex)) { it.resolveOutboxConflict(writeId, keepLocal) }

    /**
     * A vault's conflicting item branches. Each branch carries the item's
     * fields and notes, so the result is dropped when Dern locks while it
     * loads.
     */
    suspend fun vaultConflicts(vault: String): List<VaultConflictEntry> =
        call(CallKind.Secret) { it.vaultConflicts(vault) }

    /** Keeps one branch of a conflicting item. */
    suspend fun resolveVaultConflict(vault: String, itemId: String, branchDigestHex: String) =
        call(CallKind.change(PostOperation.ClearLoginIndex)) {
            it.resolveVaultConflict(vault, itemId, branchDigestHex)
        }

    /** Asks the background publisher to run soon. */
    fun scheduleSync() = sync.scheduleSync()

    // ── Passkeys ────────────────────────────────────────────────────────────

    /** Stored passkeys, filtered by vault and relying party. */
    suspend fun listPasskeys(vault: String?, rpId: String?): List<PasskeySummary> =
        call(CallKind.Read) { it.listPasskeys(vault, rpId) }

    /**
     * Creates a passkey. The origin defaults to `https://<rpId>`, and the
     * challenge and user handle are random, as the Flutter dispatcher did.
     */
    suspend fun createPasskey(
        vault: String,
        rpId: String,
        userName: String,
        algorithm: Long = ML_DSA_65,
        rpName: String? = null,
        userDisplayName: String? = null,
        itemName: String? = null,
        attachToLogin: String? = null,
    ): PasskeyCreatedResult {
        val relyingParty = rpId.trim()
        val params = PasskeyCreateParams(
            vault = vault,
            rpId = relyingParty,
            rpName = rpName,
            origin = "https://$relyingParty",
            userHandleB64 = randomBase64Url(16),
            userName = userName,
            userDisplayName = userDisplayName,
            challengeB64 = randomBase64Url(32),
            pubKeyCredParams = listOf(algorithm),
            excludeCredentialsB64 = emptyList(),
            itemName = itemName,
            attachToLogin = attachToLogin,
            userVerified = true,
        )
        return call(CallKind.secretChange(PostOperation.ClearLoginIndex)) { it.createPasskey(params) }
    }

    /** Deletes a passkey, authorised by [reauthentication], a [ReauthScope.DELETE_PASSKEY] ticket. */
    suspend fun deletePasskey(
        vault: String,
        itemNameOrId: String,
        credentialIdB64: String?,
        reauthentication: ReauthTicket,
    ) = call(CallKind.change(PostOperation.ClearLoginIndex)) {
        it.deletePasskeyWithReauth(vault, itemNameOrId, credentialIdB64, reauthentication)
    }

    /**
     * Exports passkeys as CXF JSON, authorised by [reauthentication], an
     * [ReauthScope.EXPORT] ticket whose challenge recorded the risk
     * acknowledgement; written straight to a file.
     */
    suspend fun exportPasskeysCxf(vault: String?, reauthentication: ReauthTicket): String =
        call(CallKind.Secret) { it.exportPasskeysCxfWithReauth(vault, reauthentication) }

    /** Imports passkeys from CXF JSON. Errors never quote the input. */
    suspend fun importPasskeysCxf(vault: String, cxfJson: String): List<PasskeySummary> =
        call(CallKind.change(PostOperation.ClearLoginIndex).redactedAsImport()) {
            it.importPasskeysCxf(vault, cxfJson)
        }

    /**
     * Hands Rust the CXF [document] another password manager sent; returns
     * how many passkeys it holds. Rust keeps them in memory, for ten minutes
     * after a lock, and takes them while locked: the other app covers Dern as
     * it sends them. The caller wipes [document].
     */
    suspend fun receivePasskeys(document: ByteArray): Int =
        call(CallKind.change().redactedAsImport()) { it.receivePasskeys(document) }.toInt()

    /** How many received passkeys still wait for a vault. Works while locked. */
    suspend fun receivedPasskeyCount(): Int = call(CallKind.Read) { it.receivedPasskeyCount() }.toInt()

    /** The received passkeys that wait for a vault, without their keys. */
    suspend fun receivedPasskeys(): List<ReceivedPasskey> = call(CallKind.Read) { it.receivedPasskeys() }

    /** Saves each received passkey in the vault chosen for it; what fails still waits. */
    suspend fun importReceivedPasskeys(choices: List<PasskeyChoice>): List<PasskeyChoiceResult> =
        call(CallKind.change(PostOperation.ClearLoginIndex)) { it.importReceivedPasskeys(choices) }

    /** Wipes the received passkeys that still wait. */
    suspend fun discardReceivedPasskeys() = call(CallKind.change()) { it.discardReceivedPasskeys() }

    private fun randomBase64Url(numberOfBytes: Int): String {
        val bytes = ByteArray(numberOfBytes)
        random.nextBytes(bytes)
        return Base64.getUrlEncoder().withoutPadding().encodeToString(bytes)
    }

    // ── Watchtower, generator and TOTP ──────────────────────────────────────

    override suspend fun watchtowerBreachCheckEnabled(): Boolean =
        call(CallKind.Read) { it.watchtowerBreachCheckEnabled() }

    override suspend fun setWatchtowerBreachCheckEnabled(enabled: Boolean) =
        call(CallKind.change()) { it.setWatchtowerBreachCheckEnabled(enabled) }

    /**
     * Audits the vaults through Rust's `run_watchtower_audit`, which sends
     * hash prefixes to HIBP only when the user's sealed choice allows it.
     * The flag-taking `run_watchtower` is not offered here.
     */
    override suspend fun runWatchtower(includeArchived: Boolean): WatchtowerReportInfo =
        call(CallKind.Read) { it.runWatchtowerAudit(includeArchived) }

    override suspend fun dismissWatchtowerAlert(dismissalId: String, dismiss: Boolean) =
        call(CallKind.change()) { it.dismissWatchtowerAlert(dismissalId, dismiss) }

    /** Generates a secret, optionally recording it in the history. */
    suspend fun generateSecret(params: GeneratorParams, domain: String?, recordInHistory: Boolean): GeneratedSecretInfo =
        call(CallKind.Secret) { it.generateSecret(params, domain, recordInHistory) }

    /**
     * Generates an OpenSSH keypair of [algorithm] in Rust (`ssh-ed25519`, or
     * the post-quantum `ssh-mldsa44-ed25519`), optionally recording it in
     * the history. The private key PEM is the result's `value`.
     */
    suspend fun generateSshKey(
        algorithm: SshKeyAlgorithm,
        comment: String,
        domain: String?,
        recordInHistory: Boolean,
    ): GeneratedSecretInfo =
        call(CallKind.Secret) { it.generateSshKey(algorithm, comment, domain, recordInHistory) }

    /** Recently generated secrets. */
    suspend fun generatorHistory(limit: UInt?): List<GeneratorHistoryInfo> =
        call(CallKind.Secret) { it.generatorHistory(limit) }

    /** Forgets the generator history. */
    suspend fun clearGeneratorHistory() = call(CallKind.change()) { it.clearGeneratorHistory() }

    /** How strong a secret is (Rust's meter). */
    suspend fun measureSecretStrength(secret: String): GeneratorStrengthInfo =
        call(CallKind.Read) { it.measureSecretStrength(secret) }

    /**
     * How strong a typed secret is (Rust's meter). [secret] becomes a
     * `String` only at the UniFFI boundary and is wiped afterwards.
     */
    suspend fun measureSecretStrength(secret: SecretInput): GeneratorStrengthInfo =
        try {
            call(CallKind.Read) { client -> secret.use { client.measureSecretStrength(String(it)) } }
        } finally {
            secret.wipe()
        }

    /** The current TOTP code. */
    suspend fun totpNow(totp: String): TotpCode = function(CallKind.Secret) { it.totpNow(totp) }

    /** A TOTP secret, normalised; fails when it is invalid. */
    suspend fun validateTotpSecret(totp: String): String = function(CallKind.Secret) { it.validateTotpSecret(totp) }

    // ── Recovery shares (Shamir M-of-N, all of it in Rust) ──────────────────

    /**
     * Splits [secret] into [total] shares, any [threshold] of which recover
     * it (Rust checks `2 <= threshold <= total <= 16`). The shares are
     * secrets: the result is dropped after a lock. [secret] is wiped here.
     */
    suspend fun splitRecoveryShares(secret: SecretInput, threshold: Int, total: Int): ShamirSplitInfo {
        val text = secret.use { String(it) }
        return call(CallKind.Secret) { it.shamirSplit(text, threshold.toUInt(), total.toUInt()) }
    }

    /**
     * Recovers a secret from [shares], the pasted `dern-share:` texts, one
     * per line (from this app, another Dern client or the Flutter app).
     * Rust checks every share and the split's commitment. The recovered
     * secret is dropped after a lock. [shares] is wiped here.
     */
    suspend fun recoverSecretFromShares(shares: SecretInput): ShamirSecretInfo {
        val lines = shares.use { characters ->
            String(characters).lines().map(String::trim).filter(String::isNotEmpty)
        }
        return call(CallKind.Secret) { it.shamirCombine(lines) }
    }

    // ── Import, export and backup ───────────────────────────────────────────

    /** Parses import data and previews what would change. Errors never quote the input. */
    suspend fun previewImport(
        data: ByteArray,
        source: ImportSourceFormat,
        password: String?,
        keyfileBytes: ByteArray?,
        defaultVaultName: String?,
        destinations: List<ImportDestinationChoice>,
    ): ImportPreviewInfo = call(CallKind.Read.redactedAsImport()) {
        it.previewImport(data, source, password, keyfileBytes, defaultVaultName, destinations)
    }

    /** Imports data. Errors never quote the input. */
    suspend fun applyImport(
        data: ByteArray,
        source: ImportSourceFormat,
        password: String?,
        keyfileBytes: ByteArray?,
        defaultVaultName: String?,
        duplicatePolicy: ImportDuplicatePolicy,
        sharedNewVaults: Boolean,
        continueOnItemError: Boolean,
        destinations: List<ImportDestinationChoice>,
    ): ImportApplyResult = call(CallKind.change(PostOperation.ClearLoginIndex).redactedAsImport()) {
        it.applyImport(
            data,
            source,
            password,
            keyfileBytes,
            defaultVaultName,
            duplicatePolicy,
            sharedNewVaults,
            continueOnItemError,
            destinations,
        )
    }

    /**
     * An encrypted `.dern-backup`, authorised by [reauthentication], an
     * [ReauthScope.EXPORT] ticket; written straight to a file.
     */
    suspend fun exportDernBackup(reauthentication: ReauthTicket, backupPassword: String): DernBackupExport =
        call(CallKind.Secret) { it.exportDernBackupWithReauth(reauthentication, backupPassword) }

    /** A backup's unencrypted header. Errors never quote the input. */
    suspend fun inspectDernBackup(backupBytes: ByteArray): DernBackupHeaderInfo =
        function(CallKind.Read.redactedAsImport()) { it.inspectDernBackup(backupBytes) }

    /** Restores a `.dern-backup`. Errors never quote the input. */
    suspend fun restoreDernBackup(
        backupBytes: ByteArray,
        backupPassword: String,
        duplicatePolicy: ImportDuplicatePolicy,
        sharedNewVaults: Boolean,
        continueOnItemError: Boolean,
    ): ImportApplyResult = call(CallKind.change(PostOperation.ClearLoginIndex).redactedAsImport()) {
        it.restoreDernBackup(backupBytes, backupPassword, duplicatePolicy, sharedNewVaults, continueOnItemError)
    }

    /**
     * A plaintext export, authorised by [reauthentication], an
     * [ReauthScope.EXPORT] ticket whose challenge recorded the risk
     * acknowledgement. CSV is spreadsheet-safe unless [exactCsv].
     */
    suspend fun exportPlaintext(
        format: String,
        reauthentication: ReauthTicket,
        exactCsv: Boolean = false,
    ): PlaintextExportResult =
        call(CallKind.Secret) { it.exportPlaintextWithReauth(format, reauthentication, exactCsv) }

    // ── Devices and recovery passkeys ───────────────────────────────────────

    /** The account's devices. */
    suspend fun devices(): List<DeviceSummary> = call(CallKind.Read) { it.devices() }

    /** Which devices revoking [deviceId] would also revoke. */
    suspend fun previewRevokeDevice(deviceId: String): RevokePreview =
        call(CallKind.Read) { it.previewRevokeDevice(deviceId) }

    /** Revokes a device, approved with a recovery passkey, and rotates owned vaults. */
    suspend fun revokeDeviceWithPasskey(deviceId: String): RevokeDeviceResult {
        val ceremony = recovery.create()
        return call(CallKind.change(PostOperation.ClearLoginIndex)) { client ->
            ceremony.perform {
                client.revokeDeviceWithPasskey(deviceId, ceremony.settings(DEVICE_LABEL), ceremony.provider)
            }
        }
    }

    /** The account's recovery passkeys. */
    suspend fun recoveryPasskeys(): RecoveryPasskeys = call(CallKind.Read) { it.recoveryPasskeys() }

    /** Adds, tests, replaces or removes one recovery passkey. */
    suspend fun manageRecoveryPasskey(action: RecoveryAction, revision: String, target: String?): RecoveryPasskeyResult {
        val ceremony = recovery.create()
        val kind = if (action == RecoveryAction.TEST) {
            CallKind.change()
        } else {
            CallKind.change(PostOperation.ClearLoginIndex)
        }
        return call(kind) { client ->
            ceremony.perform {
                client.manageRecoveryPasskey(action, revision, target, ceremony.settings(DEVICE_LABEL), ceremony.provider)
            }
        }
    }

    /** Replaces every recovery passkey with [count] new ones; returns vaults that failed to rewrap. */
    suspend fun replacePasskeys(count: UByte): List<String> {
        val ceremony = recovery.create()
        return call(CallKind.change(PostOperation.ClearLoginIndex)) { client ->
            ceremony.perform {
                client.replacePasskeys(count, ceremony.settings(DEVICE_LABEL), ceremony.provider)
            }
        }
    }

    /**
     * Enrols a new device as its sponsor. [onTicket] receives the ticket to
     * show when the user did not paste one; the pairing code goes to
     * [approvals]. Authorised by [reauthentication], a
     * [ReauthScope.ADD_DEVICE] ticket Rust spends before any ticket is shown.
     */
    suspend fun addDevice(
        reauthentication: ReauthTicket,
        ticket: String?,
        onTicket: (String) -> Unit,
    ): DeviceSummary {
        val listener = object : SponsorListener {
            override fun showTicket(ticket: String) = onTicket(ticket)

            override fun approve(name: String, kind: String, code: String): Boolean =
                approvals.request(ApprovalPrompt(code, peerName = name, peerKind = kind))
        }
        return call(CallKind.change()) { it.addDeviceWithReauth(reauthentication, ticket, listener) }
    }

    /**
     * The item's current one-time code. Its TOTP secret never leaves Rust,
     * and a code that arrives after a lock is dropped.
     */
    suspend fun totpCode(vault: String, item: String): TotpCode = call(CallKind.Secret) { it.totpCode(vault, item) }

    // ── Clipboard (Rust owns the policy and the deadline) ───────────────────

    /** Copies an item field; Rust reads the value and decides its sensitivity. */
    suspend fun copyItemField(vault: String, item: String, field: String): ClipboardStatus =
        call(CallKind.Read) { it.copyItemField(vault, item, field) }

    /**
     * Copies field [field] of custom section [section] (both counted from 0,
     * in the order [item] returns them), only while that position still
     * holds section [sectionTitle] and label [label]: a sync or a restore
     * that moved the fields fails the copy instead of copying another value.
     * Rust reads the value and copies it as a secret: every custom field is
     * an open value.
     */
    suspend fun copyItemSectionField(
        vault: String,
        item: String,
        section: Int,
        field: Int,
        sectionTitle: String,
        label: String,
    ): ClipboardStatus = call(CallKind.Read) {
        it.copyItemSectionFieldLabelled(vault, item, section.toUInt(), field.toUInt(), sectionTitle, label)
    }

    /** Copies a secret the app holds (a TOTP code, a generated value, a pairing ticket, a recovery share). */
    suspend fun copySecret(kind: SecretCopyKind, value: String): ClipboardStatus =
        call(CallKind.Read) { it.copySecret(kind, value) }

    /** Copies a public value (a URL, a DID, a fingerprint). */
    suspend fun copyPublic(value: String): ClipboardStatus = call(CallKind.Read) { it.copyPublic(value) }

    /** Wipes a secret clip whose deadline passed. */
    suspend fun expireClipboard(): ClipboardStatus = call(CallKind.Read) { it.expireClipboard() }

    /** Wipes the secret clip now. */
    suspend fun clearClipboard(): ClipboardStatus = call(CallKind.Read) { it.clearClipboard() }

    /** The live secret clip, if any, and when it expires. */
    suspend fun clipboardStatus(): ClipboardStatus = call(CallKind.Read) { it.clipboardStatus() }

    // ── Website icons (Rust owns the opt-in, the policy and the fetch) ──────

    /** Whether the user opted in to website icons; sealed in the keyring, off by default. */
    suspend fun websiteIconsEnabled(): Boolean = call(CallKind.Read) { it.websiteIconsEnabled() }

    /** Turns website icons on or off; turning them off drops Rust's icon cache. */
    suspend fun setWebsiteIconsEnabled(enabled: Boolean) =
        call(CallKind.change()) { it.setWebsiteIconsEnabled(enabled) }

    /**
     * The item's website icon as image bytes, or `null`. Rust fetches
     * nothing while icons are off. The icon set reveals the user's sites,
     * so a result that completes after a lock is dropped.
     */
    suspend fun websiteIcon(vault: String, item: String): ByteArray? =
        call(CallKind.Secret) { it.websiteIcon(vault, item) }

    companion object {
        private const val TAG = "DernRepository"

        /** COSE algorithm identifier of ML-DSA-65, the default passkey algorithm. */
        const val ML_DSA_65: Long = -49L

        /** The device name recovery ceremonies after set-up pass to the relying party. */
        private const val DEVICE_LABEL = "Device"
    }
}

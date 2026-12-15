package academy.rawkode.dern.feature.devices

import academy.rawkode.dern.core.DeviceSummary
import academy.rawkode.dern.core.MemberInfo
import academy.rawkode.dern.core.OutboxFlushSummary
import academy.rawkode.dern.core.PendingWriteSummary
import academy.rawkode.dern.core.RecoveryAction
import academy.rawkode.dern.core.RecoveryPasskeyResult
import academy.rawkode.dern.core.RecoveryPasskeys
import academy.rawkode.dern.core.RevokeDeviceResult
import academy.rawkode.dern.core.RevokePreview
import academy.rawkode.dern.core.VaultConflictEntry
import academy.rawkode.dern.core.VaultSummary
import academy.rawkode.dern.data.DernRepository
import academy.rawkode.dern.data.ProtectionProvider
import academy.rawkode.dern.data.ReauthenticationMethod
import academy.rawkode.dern.ui.qr.QrMatrix

/**
 * The repository calls the Devices & Sync screen makes: a narrow view of
 * [DernRepository], so the screen's tests run without the Rust core.
 * Adding a device is not here: it goes through
 * [academy.rawkode.dern.data.SponsorSessions], behind a re-authentication.
 */
interface DevicesBackend {
    /** The account's devices. */
    suspend fun devices(): List<DeviceSummary>

    /** Which devices revoking [deviceId] would also revoke. */
    suspend fun previewRevokeDevice(deviceId: String): RevokePreview

    /** Revokes a device, approved with a recovery passkey, and rotates owned vaults. */
    suspend fun revokeDeviceWithPasskey(deviceId: String): RevokeDeviceResult

    /** The account's recovery passkeys. */
    suspend fun recoveryPasskeys(): RecoveryPasskeys

    /** Adds, tests, replaces or removes one recovery passkey. */
    suspend fun manageRecoveryPasskey(action: RecoveryAction, revision: String, target: String?): RecoveryPasskeyResult

    /** Replaces every recovery passkey with [count] new ones; returns vaults that failed to rotate. */
    suspend fun replacePasskeys(count: Int): List<String>

    /** The account's trust anchor fingerprint, to compare out of band. */
    suspend fun trustAnchor(): String

    /** The vaults from the local cache, for the members and conflicts lists. */
    suspend fun vaults(): List<VaultSummary>

    /** Writes waiting to be published, for every vault. */
    suspend fun pendingWrites(): List<PendingWriteSummary>

    /** A vault's conflicting item branches. */
    suspend fun vaultConflicts(vault: String): List<VaultConflictEntry>

    /** Publishes the outbox now. */
    suspend fun flushOutbox(): OutboxFlushSummary

    /** Discards a queued write. */
    suspend fun dropPendingWrite(writeId: String)

    /** Keeps one branch of a conflicting item. */
    suspend fun resolveVaultConflict(vault: String, itemId: String, branchDigestHex: String)

    /** A vault's members. */
    suspend fun members(vault: String): List<MemberInfo>

    /** Removes a member; returns the new key epoch. */
    suspend fun unshareVault(vault: String, did: String): ULong

    /** Rotates a vault's key; returns the new key epoch. */
    suspend fun rotateVault(vault: String): ULong

    /** Removes expired members' access; returns who was removed. */
    suspend fun sweepVault(vault: String): List<String>

    /** [text] as a QR code Rust encoded. */
    suspend fun qrMatrix(text: String): QrMatrix

    /** Whether a re-authentication asks for the passphrase or shows the device-key prompt. */
    suspend fun reauthenticationMethod(): ReauthenticationMethod
}

/** [DevicesBackend] over the repository and the protection helpers. */
class RepositoryDevicesBackend(
    private val repository: DernRepository,
    private val protection: ProtectionProvider,
) : DevicesBackend {
    override suspend fun devices(): List<DeviceSummary> = repository.devices()

    override suspend fun previewRevokeDevice(deviceId: String): RevokePreview = repository.previewRevokeDevice(deviceId)

    override suspend fun revokeDeviceWithPasskey(deviceId: String): RevokeDeviceResult =
        repository.revokeDeviceWithPasskey(deviceId)

    override suspend fun recoveryPasskeys(): RecoveryPasskeys = repository.recoveryPasskeys()

    override suspend fun manageRecoveryPasskey(
        action: RecoveryAction,
        revision: String,
        target: String?,
    ): RecoveryPasskeyResult = repository.manageRecoveryPasskey(action, revision, target)

    override suspend fun replacePasskeys(count: Int): List<String> = repository.replacePasskeys(count.toUByte())

    override suspend fun trustAnchor(): String = repository.trustAnchor()

    override suspend fun vaults(): List<VaultSummary> = repository.cachedVaults()

    override suspend fun pendingWrites(): List<PendingWriteSummary> = repository.pendingWrites(null)

    override suspend fun vaultConflicts(vault: String): List<VaultConflictEntry> = repository.vaultConflicts(vault)

    override suspend fun flushOutbox(): OutboxFlushSummary = repository.flushOutbox(null)

    override suspend fun dropPendingWrite(writeId: String) = repository.dropPendingWrite(writeId)

    override suspend fun resolveVaultConflict(vault: String, itemId: String, branchDigestHex: String) =
        repository.resolveVaultConflict(vault, itemId, branchDigestHex)

    override suspend fun members(vault: String): List<MemberInfo> = repository.members(vault)

    override suspend fun unshareVault(vault: String, did: String): ULong = repository.unshareVault(vault, did)

    override suspend fun rotateVault(vault: String): ULong = repository.rotateVault(vault)

    override suspend fun sweepVault(vault: String): List<String> = repository.sweepVault(vault)

    override suspend fun qrMatrix(text: String): QrMatrix {
        val matrix = repository.qrMatrix(text)
        return QrMatrix(matrix.width.toInt(), matrix.modules.toBooleanArray())
    }

    override suspend fun reauthenticationMethod(): ReauthenticationMethod = protection.reauthenticationMethod()
}

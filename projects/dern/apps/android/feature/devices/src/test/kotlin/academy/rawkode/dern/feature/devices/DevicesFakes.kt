package academy.rawkode.dern.feature.devices

import academy.rawkode.dern.LockHooks
import academy.rawkode.dern.LockStage
import academy.rawkode.dern.core.ConflictBranch
import academy.rawkode.dern.core.DeviceStatus
import academy.rawkode.dern.core.DeviceSummary
import academy.rawkode.dern.core.ItemField
import academy.rawkode.dern.core.LockReason
import academy.rawkode.dern.core.MemberInfo
import academy.rawkode.dern.core.OutboxFlushSummary
import academy.rawkode.dern.core.PendingWriteSummary
import academy.rawkode.dern.core.RecoveryAction
import academy.rawkode.dern.core.RecoveryPasskeyResult
import academy.rawkode.dern.core.RecoveryPasskeys
import academy.rawkode.dern.core.RevokeDeviceResult
import academy.rawkode.dern.core.RevokePreview
import academy.rawkode.dern.core.SecretCopyKind
import academy.rawkode.dern.core.UnlockOrigin
import academy.rawkode.dern.core.VaultConflictEntry
import academy.rawkode.dern.core.VaultSummary
import academy.rawkode.dern.data.ApprovalPrompt
import academy.rawkode.dern.data.DernFailure
import academy.rawkode.dern.data.LockController
import academy.rawkode.dern.data.PendingApprovals
import academy.rawkode.dern.data.ReauthenticationMethod
import academy.rawkode.dern.data.SensitiveClipboard
import academy.rawkode.dern.data.SponsorBackend
import academy.rawkode.dern.security.SecretInput
import academy.rawkode.dern.ui.qr.QrMatrix
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.withContext
import java.util.Collections
import java.util.concurrent.LinkedBlockingQueue

/** A lock controller whose lock runs the fan-out as the app's listener does: the epoch, then the hooks. */
class FakeLockController : LockController {
    val epoch = MutableStateFlow(0L)
    override val lockEpoch: StateFlow<Long> = epoch
    override val screenCaptureAllowed = MutableStateFlow(false)
    val hooks = LockHooks()

    override fun allowScreenCapture(allowed: Boolean) {
        screenCaptureAllowed.value = allowed
    }

    override fun lockNow(reason: LockReason) {
        epoch.value += 1
        hooks.runAll { it.run() }
    }

    override fun registerLockHook(stage: LockStage, name: String, hook: () -> Unit): AutoCloseable =
        hooks.register(stage, name, hook)

    override fun onUnlocked(origin: UnlockOrigin) {}

    override fun onAccountReset() = lockNow(LockReason.EXPLICIT)
}

/** Records every copy and which kind of copy it was. */
class FakeClipboard : SensitiveClipboard {
    val copies: MutableList<String> = Collections.synchronizedList(mutableListOf())
    override val expiry = MutableStateFlow<Long?>(null)

    override suspend fun copyField(vault: String, item: String, field: String) {
        copies += "field:$field"
    }

    override suspend fun copySecret(kind: SecretCopyKind, value: String) {
        copies += "secret:$kind:$value"
    }

    override suspend fun copyPublic(value: String) {
        copies += "public:$value"
    }

    override suspend fun clearNow() {}

    override suspend fun refresh() {}
}

fun device(id: String, name: String, thisDevice: Boolean = false, issuer: String? = null) = DeviceSummary(
    id = id,
    name = name,
    kind = "full",
    thisDevice = thisDevice,
    issuerId = issuer,
    issuerName = issuer,
    revoked = false,
)

/** Plays Rust's part of adding a device: a ticket, then a blocking approval on a worker thread. */
class FakeSponsorRust(private val approvals: PendingApprovals) : SponsorBackend {
    @Volatile
    var status = DeviceStatus.UNLOCKED
    val answers = LinkedBlockingQueue<Boolean>()
    val started: MutableList<String?> = Collections.synchronizedList(mutableListOf())
    val passphrases: MutableList<SecretInput?> = Collections.synchronizedList(mutableListOf())
    val added = device("device-new", "Laptop", issuer = "Phone")

    override suspend fun status(): DeviceStatus = status

    override suspend fun addDevice(
        passphrase: SecretInput?,
        ticket: String?,
        onStarted: (shownTicket: String?) -> Unit,
    ): DeviceSummary {
        passphrases += passphrase
        passphrase?.wipe()
        started += ticket
        onStarted(if (ticket == null) "dernpair:shown-ticket" else null)
        val approved = withContext(Dispatchers.IO) {
            approvals.request(ApprovalPrompt("314159", peerName = "Laptop", peerKind = "full")).also { answers += it }
        }
        if (!approved) throw DernFailure.Failed("pairing rejected")
        return added
    }
}

/** A backend over fixed data that records every call; [failures] makes a call throw. */
class FakeDevicesBackend : DevicesBackend {
    val calls: MutableList<String> = Collections.synchronizedList(mutableListOf())
    val failures: MutableMap<String, Throwable> = Collections.synchronizedMap(mutableMapOf())

    var devices = listOf(
        device("device-1", "Phone", thisDevice = true),
        device("device-2", "Tablet", issuer = "Phone"),
    )
    var preview = RevokePreview("device-2", "Tablet", emptyList(), wouldRevokeThisDevice = false)
    var recovery = RecoveryPasskeys("revision-1", listOf("handle-aaaaaaaaaaaa", "handle-bbbbbbbbbbbb"))
    var trustAnchors = ArrayDeque(listOf("anchor-1"))
    var lastTrustAnchor = "anchor-1"
    val vault = VaultSummary("at:space/vault-1", "Personal", "did:plc:me", 2u, emptyList(), "owner")
    val write = PendingWriteSummary(
        id = "write-1",
        vault = "at:space/vault-1",
        vaultName = "Personal",
        itemId = "item-1",
        itemName = "Email",
        opKind = "upsert",
        baseVersion = 1u,
        createdAt = 0u,
        conflict = null,
    )
    val conflict = VaultConflictEntry(
        vault = "at:space/vault-1",
        itemId = "item-2",
        itemName = "Bank",
        branches = listOf(branch("digest-a", 3u, winner = true), branch("digest-b", 4u, winner = false)),
    )
    val member = MemberInfo("did:plc:friend", "writer", null, expired = false, confirmed = true, me = false)
    val me = MemberInfo("did:plc:me", "owner", null, expired = false, confirmed = true, me = true)
    val qr = QrMatrix(21, BooleanArray(21 * 21))

    private fun record(name: String, argument: Any? = null) {
        calls += if (argument == null) name else "$name:$argument"
        failures[name]?.let { throw it }
    }

    override suspend fun devices(): List<DeviceSummary> = devices.also { record("devices") }

    override suspend fun previewRevokeDevice(deviceId: String): RevokePreview =
        preview.also { record("previewRevokeDevice", deviceId) }

    override suspend fun revokeDeviceWithPasskey(deviceId: String): RevokeDeviceResult {
        record("revokeDeviceWithPasskey", deviceId)
        return RevokeDeviceResult(listOf("at:space/vault-1"), emptyList(), emptyList())
    }

    override suspend fun recoveryPasskeys(): RecoveryPasskeys = recovery.also { record("recoveryPasskeys") }

    override suspend fun manageRecoveryPasskey(
        action: RecoveryAction,
        revision: String,
        target: String?,
    ): RecoveryPasskeyResult {
        record("manageRecoveryPasskey", "$action:$revision:$target")
        return RecoveryPasskeyResult(if (action == RecoveryAction.TEST) recovery.handles.first() else null, emptyList())
    }

    override suspend fun replacePasskeys(count: Int): List<String> {
        record("replacePasskeys", count)
        return emptyList()
    }

    override suspend fun trustAnchor(): String {
        record("trustAnchor")
        lastTrustAnchor = trustAnchors.removeFirstOrNull() ?: lastTrustAnchor
        return lastTrustAnchor
    }

    override suspend fun vaults(): List<VaultSummary> = listOf(vault).also { record("vaults") }

    override suspend fun pendingWrites(): List<PendingWriteSummary> = listOf(write).also { record("pendingWrites") }

    override suspend fun vaultConflicts(vault: String): List<VaultConflictEntry> =
        listOf(conflict).also { record("vaultConflicts", vault) }

    override suspend fun flushOutbox(): OutboxFlushSummary {
        record("flushOutbox")
        return OutboxFlushSummary(1u, 0u, 0u, emptyList(), emptyList())
    }

    override suspend fun dropPendingWrite(writeId: String) = record("dropPendingWrite", writeId)

    override suspend fun resolveVaultConflict(vault: String, itemId: String, branchDigestHex: String) =
        record("resolveVaultConflict", "$itemId:$branchDigestHex")

    override suspend fun members(vault: String): List<MemberInfo> = listOf(me, member).also { record("members", vault) }

    override suspend fun unshareVault(vault: String, did: String): ULong {
        record("unshareVault", did)
        return 2u
    }

    override suspend fun rotateVault(vault: String): ULong {
        record("rotateVault", vault)
        return 3u
    }

    override suspend fun sweepVault(vault: String): List<String> {
        record("sweepVault", vault)
        return listOf("did:plc:old")
    }

    override suspend fun qrMatrix(text: String): QrMatrix = qr.also { record("qrMatrix", text) }

    var method = ReauthenticationMethod.Passphrase

    override suspend fun reauthenticationMethod(): ReauthenticationMethod = method.also { record("reauthenticationMethod") }

    private fun branch(digest: String, version: ULong, winner: Boolean) = ConflictBranch(
        digestHex = digest,
        version = version,
        authorDid = "did:plc:me",
        authorDevice = "device-1",
        updatedAt = 0u,
        name = "Bank",
        fields = listOf(ItemField("password", "hunter2", false)),
        notes = "secret notes",
        isWinner = winner,
    )
}

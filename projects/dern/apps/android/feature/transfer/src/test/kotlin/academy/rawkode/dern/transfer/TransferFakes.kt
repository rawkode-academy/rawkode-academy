package academy.rawkode.dern.transfer

import academy.rawkode.dern.LockStage
import academy.rawkode.dern.core.DernBackupExport
import academy.rawkode.dern.core.DernBackupHeaderInfo
import academy.rawkode.dern.core.ImportApplyResult
import academy.rawkode.dern.core.ImportConflictInfo
import academy.rawkode.dern.core.ImportDestinationChoice
import academy.rawkode.dern.core.ImportDuplicatePolicy
import academy.rawkode.dern.core.ImportPreviewInfo
import academy.rawkode.dern.core.ImportSourceFormat
import academy.rawkode.dern.core.ImportSourceVaultInfo
import academy.rawkode.dern.core.ImportTargetVaultInfo
import academy.rawkode.dern.core.ImportWarningInfo
import academy.rawkode.dern.core.LockReason
import academy.rawkode.dern.core.PlaintextExportResult
import academy.rawkode.dern.core.PlannedImportVaultInfo
import academy.rawkode.dern.core.ReauthTicket
import academy.rawkode.dern.core.UnlockOrigin
import academy.rawkode.dern.data.BoundedBytes
import academy.rawkode.dern.data.DocumentIo
import academy.rawkode.dern.data.LockController
import academy.rawkode.dern.data.ReauthenticationMethod
import academy.rawkode.dern.data.ReauthenticationScope
import academy.rawkode.dern.security.SecretInput
import android.net.Uri
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow

/** Everything the fakes saw, in order, across all of them. */
class Steps {
    val all = mutableListOf<String>()

    operator fun plusAssign(step: String) {
        all += step
    }
}

class FakeLock : LockController {
    override val lockEpoch = MutableStateFlow(0L)
    override val screenCaptureAllowed: StateFlow<Boolean> = MutableStateFlow(false)

    /** What a Rust lock does to Kotlin first: the epoch moves. */
    fun lock() {
        lockEpoch.value += 1
    }

    override fun allowScreenCapture(allowed: Boolean) = Unit

    override fun lockNow(reason: LockReason) = lock()

    override fun registerLockHook(stage: LockStage, name: String, hook: () -> Unit) = AutoCloseable {}

    override fun onUnlocked(origin: UnlockOrigin) = Unit

    override fun onAccountReset() = lock()
}

class FakeDocuments(private val steps: Steps) : DocumentIo {
    val destination: Uri = Uri.parse("content://documents/document/picked")
    var pickedForCreate: Uri? = destination
    var opened: BoundedBytes? = null
    var openFailure: Exception? = null
    var created: Triple<String, String, Boolean>? = null
    var writtenArray: ByteArray? = null
    var written: ByteArray? = null
    var deleted = false

    override suspend fun pickForCreate(name: String, mimeType: String, localOnly: Boolean): Uri? {
        steps += "pick"
        created = Triple(name, mimeType, localOnly)
        return pickedForCreate
    }

    override suspend fun write(uri: Uri, bytes: ByteArray) {
        steps += "write"
        writtenArray = bytes
        written = bytes.copyOf()
    }

    override suspend fun delete(uri: Uri) {
        steps += "delete"
        deleted = true
    }

    override suspend fun pickForOpen(mimeTypes: List<String>): BoundedBytes? {
        steps += "open"
        openFailure?.let { throw it }
        return opened
    }
}

/** Every call recorded; [onCall] runs inside each, for a lock mid-call. */
class FakeOperations(private val steps: Steps) : TransferOperations {
    var onCall: (String) -> Unit = {}
    var failure: Exception? = null
    var plaintextBody = "name,password\nmail,correct-horse-battery"
    var lastPlaintextResult: PlaintextExportResult? = null
    var backupWarnings: List<String> = emptyList()
    var exactCsvSeen: Boolean? = null
    var formatSeen: String? = null
    var backupBytes = byteArrayOf(0x44, 0x45, 0x52, 0x4E, 9, 9, 9)
    var backupPasswordSeen: String? = null
    var previewPasswordSeen: String? = null
    var applyPasswordSeen: String? = null
    var dataSeen: ByteArray? = null
    var formatSeenForImport: ImportSourceFormat? = null
    var policySeen: ImportDuplicatePolicy? = null
    var restoreBytesSeen: ByteArray? = null
    var plaintextSource = true
    var asksDestination = false
    var previewDestinationsSeen: List<ImportDestinationChoice>? = null
    var applyDestinationsSeen: List<ImportDestinationChoice>? = null

    private fun record(name: String) {
        steps += name
        onCall(name)
        failure?.let { throw it }
    }

    override suspend fun previewImport(
        data: ByteArray,
        source: ImportSourceFormat,
        password: String?,
        destinations: List<ImportDestinationChoice>,
    ): ImportPreviewInfo {
        previewDestinationsSeen = destinations
        dataSeen = data.copyOf()
        formatSeenForImport = source
        previewPasswordSeen = password
        record("preview")
        return preview(plaintextSource, asksDestination)
    }

    override suspend fun applyImport(
        data: ByteArray,
        source: ImportSourceFormat,
        password: String?,
        duplicatePolicy: ImportDuplicatePolicy,
        destinations: List<ImportDestinationChoice>,
    ): ImportApplyResult {
        applyDestinationsSeen = destinations
        dataSeen = data.copyOf()
        applyPasswordSeen = password
        policySeen = duplicatePolicy
        record("apply")
        return applied()
    }

    override suspend fun exportDernBackup(reauthentication: ReauthTicket, backupPassword: String): DernBackupExport {
        backupPasswordSeen = backupPassword
        record("backup")
        return DernBackupExport(backupBytes.copyOf(), backupWarnings)
    }

    override suspend fun inspectDernBackup(backupBytes: ByteArray): DernBackupHeaderInfo {
        record("inspect")
        return DernBackupHeaderInfo("dern-backup", 1u, 1_765_800_000uL, "did:plc:example", "argon2id-v19", "xchacha20-poly1305")
    }

    override suspend fun restoreDernBackup(
        backupBytes: ByteArray,
        backupPassword: String,
        duplicatePolicy: ImportDuplicatePolicy,
    ): ImportApplyResult {
        restoreBytesSeen = backupBytes.copyOf()
        backupPasswordSeen = backupPassword
        policySeen = duplicatePolicy
        record("restore")
        return applied()
    }

    override suspend fun exportPlaintext(format: String, reauthentication: ReauthTicket, exactCsv: Boolean): PlaintextExportResult {
        formatSeen = format
        exactCsvSeen = exactCsv
        record("plaintext")
        return PlaintextExportResult(format, plaintextBody, "This file is not encrypted.").also { lastPlaintextResult = it }
    }

    companion object {
        fun preview(plaintext: Boolean, asksDestination: Boolean = false) = ImportPreviewInfo(
            source = "browserCsv",
            sourceLabel = "Browser CSV",
            isPlaintextSource = plaintext,
            asksDestination = asksDestination,
            sourceVaults = listOf(ImportSourceVaultInfo("Private", 1u, null), ImportSourceVaultInfo("Work", 1u, null)),
            targetVaults = listOf(ImportTargetVaultInfo("at:space/did:plc:me/vault/home", "Home")),
            plannedVaults = listOf(PlannedImportVaultInfo("Imported", 2u, 0u, 0u, emptyList())),
            totalItems = 2u,
            totalAttachments = 0u,
            totalAttachmentBytes = 0uL,
            totalPasskeys = 0u,
            typeBreakdown = emptyList(),
            conflicts = listOf(
                ImportConflictInfo("Imported", 0u, "Mail", "#Login", "item-1", "Mail", "sameName", ImportDuplicatePolicy.MERGE),
            ),
            warnings = listOf(ImportWarningInfo(null, null, "note", "x".repeat(500))),
            securityReminder = "Delete the export file.",
        )

        fun applied() = ImportApplyResult(listOf("Imported"), 2u, 0u, 0u, 0u, 0u, emptyList())
    }
}

/**
 * Proof of presence as `ProtectionProvider` gives it: records the call,
 * wipes the passphrase and passes a ticket to [block].
 */
class FakeReauthenticator(private val steps: Steps) : Reauthenticator {
    var method = ReauthenticationMethod.DeviceKey
    var passphraseSeen: String? = null
    var acknowledgedRiskSeen: Boolean? = null
    var scopeSeen: ReauthenticationScope? = null

    override suspend fun method(): ReauthenticationMethod {
        steps += "method"
        return method
    }

    override suspend fun <T> withReauthentication(
        scope: ReauthenticationScope,
        passphrase: SecretInput?,
        acknowledgedRisk: Boolean,
        block: suspend (ReauthTicket) -> T,
    ): T {
        steps += "reauthenticate"
        scopeSeen = scope
        acknowledgedRiskSeen = acknowledgedRisk
        passphraseSeen = passphrase?.takeUnless { it.isEmpty }?.use { String(it) }
        passphrase?.wipe()
        return block(ReauthTicket(ByteArray(16), scope.rustScope))
    }
}

/** A typed secret, as a field hands it over. */
fun secret(text: String): SecretInput = SecretInput.adopt(text.toCharArray())

/** Fakes wired together. */
class TransferHarness {
    val steps = Steps()
    val lock = FakeLock()
    val documents = FakeDocuments(steps)
    val operations = FakeOperations(steps)
    val reauthenticator = FakeReauthenticator(steps)
    val dependencies = TransferDependencies(operations, reauthenticator, documents, lock)
}

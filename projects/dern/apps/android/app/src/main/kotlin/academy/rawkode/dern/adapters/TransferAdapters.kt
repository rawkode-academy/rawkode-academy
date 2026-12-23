package academy.rawkode.dern.adapters

import academy.rawkode.dern.core.DernBackupExport
import academy.rawkode.dern.core.DernBackupHeaderInfo
import academy.rawkode.dern.core.ImportApplyResult
import academy.rawkode.dern.core.ImportDestinationChoice
import academy.rawkode.dern.core.ImportDuplicatePolicy
import academy.rawkode.dern.core.ImportPreviewInfo
import academy.rawkode.dern.core.ImportSourceFormat
import academy.rawkode.dern.core.PlaintextExportResult
import academy.rawkode.dern.core.ReauthTicket
import academy.rawkode.dern.data.DernRepository
import academy.rawkode.dern.data.ProtectionProvider
import academy.rawkode.dern.data.ReauthenticationMethod
import academy.rawkode.dern.data.ReauthenticationScope
import academy.rawkode.dern.security.SecretInput
import academy.rawkode.dern.transfer.Reauthenticator
import academy.rawkode.dern.transfer.TransferOperations

/**
 * [TransferOperations] over the repository. New vaults an import creates
 * are personal, and one item that fails does not stop the rest (the
 * Flutter defaults); KeePass key files are not offered.
 */
class RepositoryTransferOperations(private val repository: DernRepository) : TransferOperations {
    override suspend fun previewImport(
        data: ByteArray,
        source: ImportSourceFormat,
        password: String?,
        destinations: List<ImportDestinationChoice>,
    ): ImportPreviewInfo =
        repository.previewImport(data, source, password, keyfileBytes = null, defaultVaultName = null, destinations = destinations)

    override suspend fun applyImport(
        data: ByteArray,
        source: ImportSourceFormat,
        password: String?,
        duplicatePolicy: ImportDuplicatePolicy,
        destinations: List<ImportDestinationChoice>,
    ): ImportApplyResult = repository.applyImport(
        data,
        source,
        password,
        keyfileBytes = null,
        defaultVaultName = null,
        duplicatePolicy = duplicatePolicy,
        sharedNewVaults = false,
        continueOnItemError = true,
        destinations = destinations,
    )

    override suspend fun exportDernBackup(reauthentication: ReauthTicket, backupPassword: String): DernBackupExport =
        repository.exportDernBackup(reauthentication, backupPassword)

    override suspend fun inspectDernBackup(backupBytes: ByteArray): DernBackupHeaderInfo =
        repository.inspectDernBackup(backupBytes)

    override suspend fun restoreDernBackup(
        backupBytes: ByteArray,
        backupPassword: String,
        duplicatePolicy: ImportDuplicatePolicy,
    ): ImportApplyResult = repository.restoreDernBackup(
        backupBytes,
        backupPassword,
        duplicatePolicy,
        sharedNewVaults = false,
        continueOnItemError = true,
    )

    override suspend fun exportPlaintext(
        format: String,
        reauthentication: ReauthTicket,
        exactCsv: Boolean,
    ): PlaintextExportResult = repository.exportPlaintext(format, reauthentication, exactCsv)
}

/** [Reauthenticator] over [ProtectionProvider]: a fresh prompt or passphrase check every call. */
class ProtectionReauthenticator(private val protection: ProtectionProvider) : Reauthenticator {
    override suspend fun method(): ReauthenticationMethod = protection.reauthenticationMethod()

    override suspend fun <T> withReauthentication(
        scope: ReauthenticationScope,
        passphrase: SecretInput?,
        acknowledgedRisk: Boolean,
        block: suspend (ReauthTicket) -> T,
    ): T = protection.withReauthentication(scope, passphrase, acknowledgedRisk, block)
}

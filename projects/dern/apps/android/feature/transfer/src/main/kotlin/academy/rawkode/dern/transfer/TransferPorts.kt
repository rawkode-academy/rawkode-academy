package academy.rawkode.dern.transfer

import academy.rawkode.dern.core.DernBackupExport
import academy.rawkode.dern.core.DernBackupHeaderInfo
import academy.rawkode.dern.core.ImportApplyResult
import academy.rawkode.dern.core.ImportDestinationChoice
import academy.rawkode.dern.core.ImportDuplicatePolicy
import academy.rawkode.dern.core.ImportPreviewInfo
import academy.rawkode.dern.core.ImportSourceFormat
import academy.rawkode.dern.core.PlaintextExportResult
import academy.rawkode.dern.core.ReauthTicket
import academy.rawkode.dern.data.DocumentIo
import academy.rawkode.dern.data.LockController
import academy.rawkode.dern.data.ReauthenticationMethod
import academy.rawkode.dern.data.ReauthenticationScope
import academy.rawkode.dern.security.SecretInput

/**
 * The repository calls the transfer screens make. `:app` implements it over
 * `DernRepository`, which runs each call off the main thread, redacts import
 * errors, clears the autofill index after an import and drops an export's
 * result when Dern locked while it ran.
 */
interface TransferOperations {
    /**
     * Parses [data] as [source] and previews what an import would change,
     * with its vaults going to [destinations] (all of them, or none yet).
     */
    suspend fun previewImport(
        data: ByteArray,
        source: ImportSourceFormat,
        password: String?,
        destinations: List<ImportDestinationChoice>,
    ): ImportPreviewInfo

    /** Imports [data] as [source] into [destinations], resolving duplicates with [duplicatePolicy]. */
    suspend fun applyImport(
        data: ByteArray,
        source: ImportSourceFormat,
        password: String?,
        duplicatePolicy: ImportDuplicatePolicy,
        destinations: List<ImportDestinationChoice>,
    ): ImportApplyResult

    /** An encrypted `.dern-backup` sealed with [backupPassword], authorised by an export ticket. */
    suspend fun exportDernBackup(reauthentication: ReauthTicket, backupPassword: String): DernBackupExport

    /** A backup's unencrypted, authenticated header. */
    suspend fun inspectDernBackup(backupBytes: ByteArray): DernBackupHeaderInfo

    /** Restores a `.dern-backup` into the active account. */
    suspend fun restoreDernBackup(
        backupBytes: ByteArray,
        backupPassword: String,
        duplicatePolicy: ImportDuplicatePolicy,
    ): ImportApplyResult

    /**
     * Every item as unencrypted [format] (`csv` or `json`), authorised by an
     * export ticket whose challenge recorded the risk acknowledgement. CSV
     * is spreadsheet-safe unless [exactCsv].
     */
    suspend fun exportPlaintext(format: String, reauthentication: ReauthTicket, exactCsv: Boolean): PlaintextExportResult
}

/**
 * Fresh proof that the user is present, as `ProtectionProvider` gives it:
 * every call asks again, and Rust issues and redeems the ticket.
 */
interface Reauthenticator {
    /** Whether the user proves it with a passphrase or a device-key prompt. */
    suspend fun method(): ReauthenticationMethod

    /**
     * Runs [block] with a single-use Rust ticket for [scope]. [passphrase] is
     * wiped whatever happens. [acknowledgedRisk] is the user's
     * acknowledgement of an export's risk, which Rust binds to the ticket.
     */
    suspend fun <T> withReauthentication(
        scope: ReauthenticationScope,
        passphrase: SecretInput?,
        acknowledgedRisk: Boolean,
        block: suspend (ReauthTicket) -> T,
    ): T
}

/** What the transfer screens need, built by `:app`'s container. */
class TransferDependencies(
    val operations: TransferOperations,
    val reauthenticator: Reauthenticator,
    val documents: DocumentIo,
    val lock: LockController,
)

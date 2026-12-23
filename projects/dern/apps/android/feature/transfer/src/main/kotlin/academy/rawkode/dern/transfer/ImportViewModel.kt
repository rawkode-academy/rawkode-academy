package academy.rawkode.dern.transfer

import academy.rawkode.dern.core.ImportDestinationChoice
import academy.rawkode.dern.core.ImportDuplicatePolicy
import academy.rawkode.dern.core.ImportPreviewInfo
import academy.rawkode.dern.core.ImportSourceFormat
import academy.rawkode.dern.data.DocumentIo
import academy.rawkode.dern.security.SecretInput
import androidx.lifecycle.ViewModel
import androidx.lifecycle.viewModelScope
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.Job
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.flow.update
import kotlinx.coroutines.launch

/** The data an import reads: a picked file or pasted text. Its bytes stay in the view model. */
data class ImportSelection(val displayName: String, val byteCount: Int, val fromFile: Boolean)

/** A vault in the import file. [previousVault] is the one an earlier import of it went into. */
data class ImportSourceVault(val name: String, val itemCount: Int, val previousVault: String?)

/** Where a vault in the file can go: an existing vault, or a new one if [reference] is null. */
data class ImportTarget(val reference: String?, val name: String)

/** The new vault every import can go into. */
val NEW_VAULT_TARGET = ImportTarget(reference = null, name = "A new vault")

/** A dry run's findings, as the preview card shows them. Item and vault names only, no values. */
data class ImportPreviewSummary(
    val sourceLabel: String,
    val totalItems: Int,
    val totalPasskeys: Int,
    val totalAttachments: Int,
    val plannedVaults: List<String>,
    val conflictCount: Int,
    val conflicts: List<String>,
    val warnings: List<String>,
    val securityReminder: String,
    val plaintextSource: Boolean,
    val asksDestination: Boolean,
    val sourceVaults: List<ImportSourceVault>,
    val targets: List<ImportTarget>,
)

/**
 * The import screen.
 *
 * @property preview the dry run of the current data and format; an import
 *   applies only after one.
 * @property destinations where each vault in the file goes, by its name there.
 * @property suggestDeletingSource the import came from an unencrypted file,
 *   which the user should now delete.
 */
data class ImportUiState(
    val selection: ImportSelection? = null,
    val format: ImportSourceFormat = ImportSourceFormat.ONE_PASSWORD1_PUX,
    val duplicatePolicy: ImportDuplicatePolicy = DEFAULT_DUPLICATE_POLICY,
    val preview: ImportPreviewSummary? = null,
    val destinations: Map<String, ImportTarget> = emptyMap(),
    val result: ImportResultSummary? = null,
    val suggestDeletingSource: Boolean = false,
    val busy: Boolean = false,
    val errorMessage: String? = null,
) {
    /** Whether the format is encrypted and needs its password. */
    val needsPassword: Boolean
        get() = format.needsPassword

    /** Whether a dry run may start. */
    val canPreview: Boolean
        get() = selection != null && !busy

    /** Whether the user still has to say where a vault in the file goes. */
    val needsDestination: Boolean
        get() = preview != null && preview.asksDestination && preview.sourceVaults.any { it.name !in destinations }

    /** Whether the import may be applied: only after a dry run of the same data, format and destinations. */
    val canApply: Boolean
        get() = selection != null && preview != null && !needsDestination && !busy
}

/** Pasted text gets this name in the selection. */
internal const val PASTED_DATA_NAME = "Pasted data"

/** Shown after an import from an unencrypted file. */
const val DELETE_SOURCE_TEXT =
    "The file you imported is not encrypted. Delete it from this device and any cloud folder now."

/**
 * Imports from another password manager, a developer file or a backup:
 * the data comes from a picked file (refused over 64 MB) or pasted text,
 * its format is detected and can be changed, a dry run previews the
 * import, and only then is it applied. The data is held only until the
 * import is applied, the selection changes, Dern locks or the screen
 * closes, and is zeroed then.
 */
class ImportViewModel(private val dependencies: TransferDependencies) : ViewModel() {
    private val mutableState = MutableStateFlow(ImportUiState())
    private var job: Job? = null
    private var data: ByteArray? = null

    /** The screen's state. */
    val state: StateFlow<ImportUiState> = mutableState.asStateFlow()

    init {
        onEveryLock(dependencies.lock) {
            job?.cancel()
            dropData()
            mutableState.value = ImportUiState()
        }
    }

    private val busy: Boolean
        get() = job?.isActive == true

    /** Whether import data is held, for tests. */
    internal val holdsData: Boolean
        get() = data != null

    /**
     * Asks for a file to import. [preferOnePassword] reads an ambiguous
     * CSV as a 1Password export.
     */
    fun chooseFile(preferOnePassword: Boolean = false) {
        if (busy) return
        mutableState.update { it.copy(errorMessage = null) }
        job = viewModelScope.launch {
            try {
                val picked = dependencies.documents.pickForOpen(emptyList()) ?: return@launch
                val format = detectImportFormat(picked.displayName, picked.bytes, preferOnePassword)
                select(picked.bytes, ImportSelection(picked.displayName ?: "Chosen file", picked.bytes.size, fromFile = true), format)
            } catch (e: CancellationException) {
                throw e
            } catch (e: Exception) {
                mutableState.update { it.copy(errorMessage = failureMessage(e)) }
            }
        }
    }

    /** Uses pasted [text] as the import data; the characters are wiped. */
    fun usePastedText(text: SecretInput) {
        if (busy || text.isEmpty) {
            text.wipe()
            return
        }
        val bytes = text.toUtf8()
        if (bytes.size > DocumentIo.MAXIMUM_DOCUMENT_BYTES) {
            bytes.fill(0)
            dropData()
            mutableState.update {
                it.copy(
                    selection = null,
                    preview = null,
                    result = null,
                    suggestDeletingSource = false,
                    errorMessage = "That pasted data is larger than ${DocumentIo.MAXIMUM_DOCUMENT_BYTES / (1024 * 1024)} MB.",
                )
            }
            return
        }
        select(bytes, ImportSelection(PASTED_DATA_NAME, bytes.size, fromFile = false), detectPastedFormat(bytes))
    }

    private fun select(bytes: ByteArray, selection: ImportSelection, format: ImportSourceFormat) {
        dropData()
        data = bytes
        mutableState.update {
            it.copy(
                selection = selection,
                format = format,
                preview = null,
                destinations = emptyMap(),
                result = null,
                suggestDeletingSource = false,
                errorMessage = null,
            )
        }
    }

    /** Forgets the chosen data. */
    fun clearSelection() {
        if (busy) return
        dropData()
        mutableState.update { it.copy(selection = null, preview = null) }
    }

    /** Overrides the detected format; the dry run must run again. */
    fun selectFormat(format: ImportSourceFormat) {
        if (busy) return
        mutableState.update { it.copy(format = format, preview = null, destinations = emptyMap()) }
    }

    /**
     * Sends the file's vault [source] to [target]. Once every vault has a
     * destination the dry run runs again, as the duplicates depend on it.
     * [password] (KeePass) is wiped.
     */
    fun chooseDestination(source: String, target: ImportTarget, password: SecretInput?) {
        if (busy) {
            password?.wipe()
            return
        }
        mutableState.update { it.copy(destinations = it.destinations + (source to target)) }
        if (mutableState.value.needsDestination) password?.wipe() else preview(password)
    }

    /** Chooses what happens to items the vaults already have. */
    fun selectDuplicatePolicy(policy: ImportDuplicatePolicy) {
        mutableState.update { it.copy(duplicatePolicy = policy) }
    }

    /** Runs the dry run. [password] (KeePass, backup) is wiped. */
    fun preview(password: SecretInput?) {
        val bytes = data
        if (bytes == null || busy) {
            password?.wipe()
            return
        }
        val format = mutableState.value.format
        val secret = passwordFor(format, password)
        val destinations = mutableState.value.destinationChoices()
        mutableState.update { it.copy(busy = true, preview = null, result = null, errorMessage = null) }
        job = viewModelScope.launch {
            try {
                val preview = dependencies.operations.previewImport(bytes, format, secret, destinations)
                mutableState.update { it.copy(busy = false, preview = preview.toSummary()) }
            } catch (e: CancellationException) {
                throw e
            } catch (e: Exception) {
                mutableState.update { it.copy(busy = false, errorMessage = failureMessage(e)) }
            }
        }
    }

    /** Applies the previewed import. [password] (KeePass, backup) is wiped. */
    fun apply(password: SecretInput?) {
        val bytes = data
        val current = mutableState.value
        if (bytes == null || !current.canApply || busy) {
            password?.wipe()
            return
        }
        val secret = passwordFor(current.format, password)
        val fromPlaintextFile = current.selection?.fromFile == true && current.preview?.plaintextSource == true
        mutableState.update { it.copy(busy = true, result = null, errorMessage = null) }
        job = viewModelScope.launch {
            try {
                val result = dependencies.operations.applyImport(
                    bytes,
                    current.format,
                    secret,
                    current.duplicatePolicy,
                    current.destinationChoices(),
                )
                dropData()
                mutableState.update {
                    it.copy(
                        busy = false,
                        selection = null,
                        preview = null,
                        destinations = emptyMap(),
                        result = result.toSummary(),
                        suggestDeletingSource = fromPlaintextFile,
                    )
                }
            } catch (e: CancellationException) {
                throw e
            } catch (e: Exception) {
                mutableState.update { it.copy(busy = false, errorMessage = failureMessage(e)) }
            }
        }
    }

    /** Hides the error. */
    fun dismissError() {
        mutableState.update { it.copy(errorMessage = null) }
    }

    /** The password as UniFFI takes it, only for a format that has one; wiped either way. */
    private fun passwordFor(format: ImportSourceFormat, password: SecretInput?): String? =
        if (format.needsPassword) {
            password.takeOptional()
        } else {
            password?.wipe()
            null
        }

    private fun dropData() {
        data?.fill(0)
        data = null
    }

    override fun onCleared() {
        dropData()
    }
}

/** Every vault's destination, or none while one is still to be chosen. */
private fun ImportUiState.destinationChoices(): List<ImportDestinationChoice> =
    if (needsDestination) {
        emptyList()
    } else {
        destinations.map { (source, target) -> ImportDestinationChoice(source, target.reference) }
    }

/** The longest warning text a card shows. */
private const val MAXIMUM_WARNING_LENGTH = 200

/** How many conflicts the preview card names; the rest are counted. */
private const val SHOWN_CONFLICTS = 5

internal fun String.capped(): String =
    if (length <= MAXIMUM_WARNING_LENGTH) this else take(MAXIMUM_WARNING_LENGTH - 1) + "…"

internal fun ImportPreviewInfo.toSummary() = ImportPreviewSummary(
    sourceLabel = sourceLabel,
    totalItems = totalItems.toInt(),
    totalPasskeys = totalPasskeys.toInt(),
    totalAttachments = totalAttachments.toInt(),
    plannedVaults = plannedVaults.map { "${it.name}: ${it.itemCount} items" },
    conflictCount = conflicts.size,
    conflicts = conflicts.take(SHOWN_CONFLICTS).map { "${it.importedName} matches “${it.existingName}”" },
    warnings = shownWarnings(warnings.map { it.message }),
    securityReminder = securityReminder,
    plaintextSource = isPlaintextSource,
    asksDestination = asksDestination,
    sourceVaults = sourceVaults.map { ImportSourceVault(it.name, it.itemCount.toInt(), it.previousVault) },
    targets = listOf(NEW_VAULT_TARGET) + targetVaults.map { ImportTarget(it.reference, it.name) },
)

package academy.rawkode.dern.transfer

import academy.rawkode.dern.data.DocumentContent
import academy.rawkode.dern.data.ReauthenticationMethod
import academy.rawkode.dern.data.ReauthenticationScope
import academy.rawkode.dern.data.exportToDocument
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
import java.time.LocalDate

/** The formats a plaintext export can take. */
enum class PlaintextFormat(val code: String, val mimeType: String, val label: String) {
    Csv("csv", "text/csv", "CSV"),
    Json("json", "application/json", "JSON"),
}

/**
 * The plaintext export screen. It never holds the export's contents: they
 * go from Rust straight to the document the user picked.
 *
 * @property exactCsv whether CSV keeps exact values instead of neutralising
 *   spreadsheet formulas; off unless the user turns it on.
 * @property acknowledging the risk dialog is open.
 * @property saved the last export was written to its document.
 */
data class PlaintextExportUiState(
    val format: PlaintextFormat = PlaintextFormat.Csv,
    val exactCsv: Boolean = false,
    val acknowledging: Boolean = false,
    val busy: Boolean = false,
    val saved: Boolean = false,
    val securityWarning: String? = null,
    val errorMessage: String? = null,
)

/** What the risk dialog says before a plaintext export. */
val PLAINTEXT_EXPORT_CONSEQUENCES = listOf(
    "The file holds every password, secret and note in your vaults, unencrypted.",
    "Anyone or any app that can read the file can read them all.",
    "Save it to this device, not a cloud folder: a cloud provider would upload it in clear.",
    "Delete the file as soon as you no longer need it.",
)

/**
 * Exports every item as CSV or JSON to a document, in the one safe order:
 * the risk acknowledgement, then the destination, then re-authentication,
 * then the Rust export, then the write. A lock, a cancelled dialog or any
 * failure deletes the document the picker created, and the error is shown,
 * never thrown.
 */
class PlaintextExportViewModel(
    private val dependencies: TransferDependencies,
    private val today: () -> LocalDate = LocalDate::now,
) : ViewModel() {
    private val prompts = TransferPrompts()
    private val mutableState = MutableStateFlow(PlaintextExportUiState())
    private var job: Job? = null

    /** The screen's state. */
    val state: StateFlow<PlaintextExportUiState> = mutableState.asStateFlow()

    /** The re-authentication dialog the export waits on, if any. */
    val prompt: StateFlow<TransferPrompt?> = prompts.current

    init {
        onEveryLock(dependencies.lock) {
            job?.cancel()
            prompts.dismiss()
            mutableState.value = PlaintextExportUiState()
        }
    }

    /** Chooses CSV or JSON. */
    fun selectFormat(format: PlaintextFormat) {
        mutableState.update { it.copy(format = format, saved = false) }
    }

    /** Turns exact CSV values on or off. */
    fun setExactCsv(exact: Boolean) {
        mutableState.update { it.copy(exactCsv = exact, saved = false) }
    }

    /** Opens the risk dialog. */
    fun requestExport() {
        if (job?.isActive == true) return
        mutableState.update { it.copy(acknowledging = true, saved = false, errorMessage = null) }
    }

    /** The user closed the risk dialog without acknowledging. */
    fun cancelAcknowledgement() {
        mutableState.update { it.copy(acknowledging = false) }
    }

    /**
     * Runs the export once the user ticked the risk box. [acknowledgedRisk]
     * comes from the dialog; without it nothing is exported.
     */
    fun export(acknowledgedRisk: Boolean) {
        mutableState.update { it.copy(acknowledging = false) }
        if (!acknowledgedRisk || job?.isActive == true) return
        val current = mutableState.value
        val format = current.format
        val exactCsv = current.exactCsv && format == PlaintextFormat.Csv
        mutableState.update { it.copy(busy = true, saved = false, securityWarning = null, errorMessage = null) }
        job = viewModelScope.launch {
            var warning: String? = null
            try {
                val document = dependencies.documents.exportToDocument(
                    lock = dependencies.lock,
                    name = "dern-export-${fileDate(today())}.${format.code}",
                    mimeType = format.mimeType,
                    content = DocumentContent.Plaintext,
                ) {
                    val scope = ReauthenticationScope.ExportPlaintext
                    val passphraseRequired = dependencies.reauthenticator.method() == ReauthenticationMethod.Passphrase
                    val passphrase = prompts.reauthenticate(scope, passphraseRequired)
                    val result = dependencies.reauthenticator.withReauthentication(scope, passphrase, acknowledgedRisk) {
                        dependencies.operations.exportPlaintext(format.code, it, exactCsv)
                    }
                    warning = result.securityWarning
                    val bytes = result.contents.toByteArray(Charsets.UTF_8)
                    // The record is mutable: drop its reference to the contents.
                    result.contents = ""
                    bytes
                }
                mutableState.update {
                    it.copy(busy = false, saved = document != null, securityWarning = warning.takeIf { document != null })
                }
            } catch (e: CancellationException) {
                throw e
            } catch (_: PromptDismissed) {
                mutableState.update { it.copy(busy = false) }
            } catch (e: Exception) {
                mutableState.update { it.copy(busy = false, errorMessage = failureMessage(e)) }
            }
        }
    }

    /** The user confirmed the re-authentication dialog. */
    fun answerPrompt(passphrase: SecretInput?) = prompts.answer(passphrase)

    /** The user closed the re-authentication dialog: the export stops. */
    fun dismissPrompt() = prompts.dismiss()

    /** Hides the error. */
    fun dismissError() {
        mutableState.update { it.copy(errorMessage = null) }
    }

    override fun onCleared() {
        prompts.dismiss()
    }
}

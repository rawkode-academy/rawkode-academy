package academy.rawkode.dern.feature.passkeys

import academy.rawkode.dern.core.PasskeySummary
import academy.rawkode.dern.core.VaultSummary
import academy.rawkode.dern.data.DernFailure
import academy.rawkode.dern.data.ReauthenticationMethod
import academy.rawkode.dern.security.SecretInput
import androidx.lifecycle.ViewModel
import androidx.lifecycle.viewModelScope
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.flow.update
import kotlinx.coroutines.launch

/** A vault a passkey can go into. */
data class VaultChoice(val reference: String, val name: String)

/** The dialog the Passkeys screen shows, if any. */
sealed interface PasskeysDialog {
    /** Create a passkey; [error] is the last attempt's failure. */
    data class Create(val error: String? = null) : PasskeysDialog

    /** "Delete this passkey?" */
    data class ConfirmDelete(val passkey: PasskeySummary) : PasskeysDialog

    /** The re-authentication that authorises deleting [passkey]. */
    data class ReauthenticateDelete(
        val passkey: PasskeySummary,
        val passphraseRequired: Boolean,
        val error: String? = null,
    ) : PasskeysDialog

    /** What a CXF export exposes, with the box to tick. */
    data object ExportRisk : PasskeysDialog

    /**
     * The re-authentication before the CXF export. It exists only once the
     * risk box was ticked, which is what [acknowledgedRisk] records.
     */
    data class ReauthenticateExport(
        val passphraseRequired: Boolean,
        val acknowledgedRisk: Boolean,
        val error: String? = null,
    ) : PasskeysDialog

    /** Import from a file or a paste; [error] is the last attempt's failure. */
    data class Import(val error: String? = null) : PasskeysDialog
}

/**
 * What the Passkeys screen shows. Nothing here is secret: passkey
 * summaries carry no private key, and neither a CXF export nor a pasted
 * import ever enters this state.
 */
data class PasskeysUiState(
    val loading: Boolean = true,
    val passkeys: List<PasskeySummary> = emptyList(),
    val vaults: List<VaultChoice> = emptyList(),
    val loadError: String? = null,
    val dialog: PasskeysDialog? = null,
    val busy: Boolean = false,
    /** A one-off confirmation or error for the snackbar, until [PasskeysViewModel.messageShown]. */
    val message: String? = null,
)

/**
 * The Passkeys screen's state and actions. A session ViewModel: the
 * session clears it on every lock.
 *
 * Deleting goes confirm → re-authenticate → [PasskeysService.delete]; the
 * CXF export goes risk box → re-authenticate → picker → export → write, in
 * [PasskeysService.exportCxf]. Neither can skip a step: the export dialog
 * that leads to the service exists only after the box was ticked, and the
 * service refuses an unacknowledged export and makes its own Rust ticket.
 */
class PasskeysViewModel(private val service: PasskeysService) : ViewModel() {
    private val mutableState = MutableStateFlow(PasskeysUiState())

    /** The screen's state. */
    val state: StateFlow<PasskeysUiState> = mutableState.asStateFlow()

    init {
        refresh()
    }

    /** Loads the passkeys and the writable vaults again. */
    fun refresh() {
        viewModelScope.launch {
            mutableState.update { it.copy(loading = true, loadError = null) }
            val passkeys = attempt { service.passkeys() }
            val vaults = attempt { service.writableVaults() }
            mutableState.update { current ->
                current.copy(
                    loading = false,
                    passkeys = passkeys.getOrDefault(current.passkeys),
                    vaults = vaults.getOrNull()?.map(VaultSummary::toChoice) ?: current.vaults,
                    loadError = passkeys.exceptionOrNull()?.userText(),
                )
            }
        }
    }

    /** The snackbar showed [PasskeysUiState.message]. */
    fun messageShown() = mutableState.update { it.copy(message = null) }

    /** Closes the open dialog, unless an operation is running. */
    fun dismissDialog() {
        if (!mutableState.value.busy) mutableState.update { it.copy(dialog = null) }
    }

    // ── Create ──────────────────────────────────────────────────────────────

    /** Opens the Create dialog. */
    fun startCreate() = open(PasskeysDialog.Create())

    /** Creates the passkey [creation] describes. */
    fun create(creation: PasskeyCreation) = run<PasskeysDialog.Create>(
        onFailure = { dialog, error -> dialog.copy(error = error) },
    ) {
        val created = service.create(creation)
        finish("Passkey created for ${created.rpId}.")
    }

    // ── Delete ──────────────────────────────────────────────────────────────

    /** Asks to delete [passkey]. */
    fun startDelete(passkey: PasskeySummary) = open(PasskeysDialog.ConfirmDelete(passkey))

    /** The user confirmed the deletion: the re-authentication comes next. */
    fun confirmDelete() {
        val dialog = mutableState.value.dialog as? PasskeysDialog.ConfirmDelete ?: return
        reauthenticateThen { passphraseRequired ->
            PasskeysDialog.ReauthenticateDelete(dialog.passkey, passphraseRequired)
        }
    }

    /** Deletes the passkey after the re-authentication with [passphrase] (`null` for the device prompt). */
    fun delete(passphrase: SecretInput?) {
        val dialog = mutableState.value.dialog as? PasskeysDialog.ReauthenticateDelete
        if (dialog == null) {
            passphrase?.wipe()
            return
        }
        run<PasskeysDialog.ReauthenticateDelete>(
            onFailure = { current, error -> current.copy(error = error) },
            afterwards = { passphrase?.wipe() },
        ) {
            service.delete(dialog.passkey, passphrase)
            finish("Passkey deleted.")
        }
    }

    // ── CXF export ──────────────────────────────────────────────────────────

    /** Shows what a CXF export exposes. */
    fun startExport() = open(PasskeysDialog.ExportRisk)

    /**
     * The risk dialog's Continue: [acknowledgedRisk] is its box. Without
     * the box ticked the export goes no further.
     */
    fun acknowledgeExportRisk(acknowledgedRisk: Boolean) {
        if (mutableState.value.dialog != PasskeysDialog.ExportRisk) return
        if (!acknowledgedRisk) return
        reauthenticateThen { passphraseRequired ->
            PasskeysDialog.ReauthenticateExport(passphraseRequired, acknowledgedRisk = true)
        }
    }

    /**
     * Picks the destination, then re-authenticates with [passphrase] (`null`
     * for the device prompt), exports and writes. The CXF body goes from
     * Rust to the document and is never handed to this ViewModel.
     */
    fun export(passphrase: SecretInput?) {
        val dialog = mutableState.value.dialog as? PasskeysDialog.ReauthenticateExport
        if (dialog == null) {
            passphrase?.wipe()
            return
        }
        run<PasskeysDialog.ReauthenticateExport>(
            onFailure = { current, error -> current.copy(error = error) },
            afterwards = { passphrase?.wipe() },
        ) {
            val written = service.exportCxf(dialog.acknowledgedRisk, passphrase)
            if (written) {
                finish("Passkeys exported. Delete the file once you have imported it elsewhere.")
            } else {
                // The user closed the picker: nothing was exported.
                mutableState.update { it.copy(busy = false, dialog = null) }
            }
        }
    }

    // ── CXF import ──────────────────────────────────────────────────────────

    /** Opens the Import dialog. */
    fun startImport() = open(PasskeysDialog.Import())

    /** Imports the pasted CXF [json] into [vault]. */
    fun importPasted(vault: String, json: SecretInput) {
        if (mutableState.value.dialog !is PasskeysDialog.Import) {
            json.wipe()
            return
        }
        run<PasskeysDialog.Import>(
            onFailure = { dialog, error -> dialog.copy(error = error) },
            afterwards = { json.wipe() },
        ) {
            finish(importedText(service.importCxf(vault, json)))
        }
    }

    /** Asks for a CXF file and imports it into [vault]. */
    fun importFile(vault: String) = run<PasskeysDialog.Import>(
        onFailure = { dialog, error -> dialog.copy(error = error) },
    ) {
        val imported = service.importCxfFile(vault)
        if (imported == null) {
            mutableState.update { it.copy(busy = false) }
        } else {
            finish(importedText(imported))
        }
    }

    // ── Helpers ─────────────────────────────────────────────────────────────

    private fun open(dialog: PasskeysDialog) {
        if (!mutableState.value.busy) mutableState.update { it.copy(dialog = dialog) }
    }

    /** Asks Rust how the user re-authenticates, then shows the dialog [next] builds. */
    private fun reauthenticateThen(next: (passphraseRequired: Boolean) -> PasskeysDialog) {
        if (mutableState.value.busy) return
        val from = mutableState.value.dialog
        mutableState.update { it.copy(busy = true) }
        viewModelScope.launch {
            val method = attempt { service.reauthenticationMethod() }
            mutableState.update { current ->
                if (current.dialog !== from) return@update current.copy(busy = false)
                method.fold(
                    onSuccess = { current.copy(busy = false, dialog = next(it == ReauthenticationMethod.Passphrase)) },
                    onFailure = { current.copy(busy = false, dialog = null, message = it.userText()) },
                )
            }
        }
    }

    /**
     * Runs [block] while the [D] dialog is open, marking the screen busy. A
     * failure stays in the dialog through [onFailure], except a lock, which
     * closes it. [afterwards] runs once it is over, whether [block] ran,
     * failed, was cancelled or never started (the dialog had changed, or the
     * ViewModel was cleared), so a secret handed in is always wiped.
     */
    private inline fun <reified D : PasskeysDialog> run(
        crossinline onFailure: (D, String) -> D,
        noinline afterwards: () -> Unit = {},
        crossinline block: suspend () -> Unit,
    ) {
        if (mutableState.value.busy || mutableState.value.dialog !is D) {
            afterwards()
            return
        }
        mutableState.update { it.copy(busy = true) }
        val job = viewModelScope.launch {
            try {
                block()
            } catch (e: CancellationException) {
                throw e
            } catch (e: Exception) {
                mutableState.update { current ->
                    val dialog = current.dialog
                    when {
                        e is DernFailure.Locked -> current.copy(busy = false, dialog = null, message = e.userText())
                        dialog is D -> current.copy(busy = false, dialog = onFailure(dialog, e.userText()))
                        else -> current.copy(busy = false, message = e.userText())
                    }
                }
            }
        }
        job.invokeOnCompletion { afterwards() }
    }

    /** Closes the dialog with [message] and reloads the list. */
    private fun finish(message: String) {
        mutableState.update { it.copy(busy = false, dialog = null, message = message) }
        refresh()
    }

    private fun importedText(count: Int): String =
        if (count == 1) "Imported 1 passkey." else "Imported $count passkeys."

    private suspend fun <T> attempt(block: suspend () -> T): Result<T> = try {
        Result.success(block())
    } catch (e: CancellationException) {
        throw e
    } catch (e: Exception) {
        Result.failure(e)
    }
}

private fun VaultSummary.toChoice() = VaultChoice(reference = reference, name = name)

/** Text that is safe to show: a [DernFailure]'s own, never a raw exception's message. */
private fun Throwable.userText(): String = (this as? DernFailure)?.userMessage ?: GENERIC_FAILURE_TEXT

private const val GENERIC_FAILURE_TEXT = "Something went wrong. Try again."

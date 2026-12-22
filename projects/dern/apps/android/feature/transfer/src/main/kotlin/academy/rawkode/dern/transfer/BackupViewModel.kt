package academy.rawkode.dern.transfer

import academy.rawkode.dern.core.DernBackupHeaderInfo
import academy.rawkode.dern.core.ImportDuplicatePolicy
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
import java.time.Instant
import java.time.LocalDate
import java.time.ZoneId
import java.time.format.DateTimeFormatter
import java.time.format.FormatStyle

/** A backup's unencrypted header, as the screen shows it. Nothing in it is secret. */
data class BackupHeaderSummary(val createdAt: String, val accountDid: String?, val version: Int)

/** The backup file chosen for a restore: its name and header; its bytes stay in the view model. */
data class BackupSelection(val displayName: String, val header: BackupHeaderSummary)

/**
 * The backup screen.
 *
 * @property saved the header of the backup just written to a file.
 * @property savedWarnings why that backup may be missing items.
 * @property selection the backup file chosen for a restore.
 * @property restored what the last restore wrote.
 */
data class BackupUiState(
    val creating: Boolean = false,
    val saved: BackupHeaderSummary? = null,
    val savedWarnings: List<String> = emptyList(),
    val selection: BackupSelection? = null,
    val duplicatePolicy: ImportDuplicatePolicy = DEFAULT_DUPLICATE_POLICY,
    val restoring: Boolean = false,
    val restored: ImportResultSummary? = null,
    val errorMessage: String? = null,
) {
    /** Whether a restore may start. */
    val canRestore: Boolean
        get() = selection != null && !restoring && !creating
}

/** The shortest backup password the screen accepts. */
const val MINIMUM_BACKUP_PASSWORD_LENGTH = 8

internal const val SHORT_BACKUP_PASSWORD_TEXT = "Use a backup password of at least 8 characters."
internal const val BACKUP_PASSWORD_MISMATCH_TEXT = "The two backup passwords do not match."
internal const val EMPTY_BACKUP_PASSWORD_TEXT = "Enter the backup's password."

/**
 * Creates an encrypted `.dern-backup` in a file the user picks, and
 * restores one from a file. Creating follows the export order: the
 * destination first, then re-authentication, then Rust, then the write; the
 * bytes are zeroed once written and never kept. A lock, a cancelled dialog
 * or any failure deletes the picked document.
 */
class BackupViewModel(
    private val dependencies: TransferDependencies,
    private val today: () -> LocalDate = LocalDate::now,
    private val zone: () -> ZoneId = ZoneId::systemDefault,
) : ViewModel() {
    private val prompts = TransferPrompts()
    private val mutableState = MutableStateFlow(BackupUiState())
    private var job: Job? = null

    /** The backup chosen for a restore, encrypted; zeroed when dropped. */
    private var restoreBytes: ByteArray? = null

    /** The screen's state. */
    val state: StateFlow<BackupUiState> = mutableState.asStateFlow()

    /** The re-authentication dialog a backup waits on, if any. */
    val prompt: StateFlow<TransferPrompt?> = prompts.current

    init {
        onEveryLock(dependencies.lock) {
            job?.cancel()
            prompts.dismiss()
            dropRestoreBytes()
            mutableState.value = BackupUiState()
        }
    }

    private val busy: Boolean
        get() = job?.isActive == true

    /**
     * Saves a new backup sealed with [password]. [confirmation] must match.
     * Both are wiped whatever happens.
     */
    fun createBackup(password: SecretInput, confirmation: SecretInput) {
        val problem = when {
            busy -> ""
            password.length < MINIMUM_BACKUP_PASSWORD_LENGTH -> SHORT_BACKUP_PASSWORD_TEXT
            else -> null
        }
        if (problem != null) {
            password.wipe()
            confirmation.wipe()
            if (problem.isNotEmpty()) mutableState.update { it.copy(errorMessage = problem) }
            return
        }
        val backupPassword = matchingPassword(password, confirmation) ?: run {
            mutableState.update { it.copy(errorMessage = BACKUP_PASSWORD_MISMATCH_TEXT) }
            return
        }
        mutableState.update { it.copy(creating = true, saved = null, savedWarnings = emptyList(), restored = null, errorMessage = null) }
        job = viewModelScope.launch {
            var header: BackupHeaderSummary? = null
            var warnings = emptyList<String>()
            try {
                val document = dependencies.documents.exportToDocument(
                    lock = dependencies.lock,
                    name = "dern-${fileDate(today())}.dern-backup",
                    mimeType = BACKUP_MIME_TYPE,
                    content = DocumentContent.Encrypted,
                ) {
                    val scope = ReauthenticationScope.ExportBackup
                    val passphraseRequired = dependencies.reauthenticator.method() == ReauthenticationMethod.Passphrase
                    val passphrase = prompts.reauthenticate(scope, passphraseRequired)
                    val backup = dependencies.reauthenticator.withReauthentication(scope, passphrase, false) { ticket ->
                        dependencies.operations.exportDernBackup(ticket, backupPassword.text())
                    }
                    val bytes = backup.contents
                    warnings = backup.warnings
                    // The header is unencrypted and authenticated; reading it
                    // checks the bytes before they are written.
                    header = try {
                        dependencies.operations.inspectDernBackup(bytes).toSummary()
                    } catch (e: CancellationException) {
                        bytes.fill(0)
                        throw e
                    } catch (e: Exception) {
                        bytes.fill(0)
                        throw e
                    }
                    bytes
                }
                mutableState.update {
                    if (document == null) {
                        it.copy(creating = false)
                    } else {
                        it.copy(creating = false, saved = header, savedWarnings = warnings)
                    }
                }
            } catch (e: CancellationException) {
                throw e
            } catch (_: PromptDismissed) {
                mutableState.update { it.copy(creating = false) }
            } catch (e: Exception) {
                mutableState.update { it.copy(creating = false, errorMessage = failureMessage(e)) }
            } finally {
                backupPassword.wipe()
            }
        }
    }

    /** Asks for a `.dern-backup` file (50 MB at most) and reads its header. */
    fun chooseBackupFile() {
        if (busy) return
        mutableState.update { it.copy(errorMessage = null, restored = null) }
        job = viewModelScope.launch {
            try {
                val picked = dependencies.documents.pickForOpen(emptyList()) ?: return@launch
                val header = try {
                    dependencies.operations.inspectDernBackup(picked.bytes).toSummary()
                } catch (e: Exception) {
                    picked.bytes.fill(0)
                    throw e
                }
                dropRestoreBytes()
                restoreBytes = picked.bytes
                val name = picked.displayName ?: "Backup file"
                mutableState.update { it.copy(selection = BackupSelection(name, header)) }
            } catch (e: CancellationException) {
                throw e
            } catch (e: Exception) {
                mutableState.update { it.copy(errorMessage = failureMessage(e)) }
            }
        }
    }

    /** Chooses what a restore does with items the account already has. */
    fun selectDuplicatePolicy(policy: ImportDuplicatePolicy) {
        mutableState.update { it.copy(duplicatePolicy = policy) }
    }

    /** Forgets the chosen backup file. */
    fun clearSelection() {
        if (busy) return
        dropRestoreBytes()
        mutableState.update { it.copy(selection = null) }
    }

    /** Restores the chosen backup with its [password], which is wiped. */
    fun restore(password: SecretInput) {
        val bytes = restoreBytes
        if (bytes == null || busy) {
            password.wipe()
            return
        }
        if (password.isEmpty) {
            password.wipe()
            mutableState.update { it.copy(errorMessage = EMPTY_BACKUP_PASSWORD_TEXT) }
            return
        }
        val policy = mutableState.value.duplicatePolicy
        mutableState.update { it.copy(restoring = true, restored = null, errorMessage = null) }
        job = viewModelScope.launch {
            try {
                val result = dependencies.operations.restoreDernBackup(bytes, password.text(), policy)
                dropRestoreBytes()
                mutableState.update {
                    it.copy(restoring = false, selection = null, restored = result.toSummary())
                }
            } catch (e: CancellationException) {
                throw e
            } catch (e: Exception) {
                // The bytes stay for another try with the right password.
                mutableState.update { it.copy(restoring = false, errorMessage = failureMessage(e)) }
            } finally {
                password.wipe()
            }
        }
    }

    /** The user confirmed the re-authentication dialog. */
    fun answerPrompt(passphrase: SecretInput?) = prompts.answer(passphrase)

    /** The user closed the re-authentication dialog: the backup stops. */
    fun dismissPrompt() = prompts.dismiss()

    /** Hides the error. */
    fun dismissError() {
        mutableState.update { it.copy(errorMessage = null) }
    }

    /** Whether the backup chosen for a restore is still held, for tests. */
    internal val holdsRestoreBytes: Boolean
        get() = restoreBytes != null

    private fun dropRestoreBytes() {
        restoreBytes?.fill(0)
        restoreBytes = null
    }

    /**
     * [password] as a new [SecretInput] when [confirmation] holds the same
     * characters, else `null`. Both inputs are wiped.
     */
    private fun matchingPassword(password: SecretInput, confirmation: SecretInput): SecretInput? {
        val characters = password.use { it.copyOf() }
        val same = confirmation.use { it.contentEquals(characters) }
        if (same) return SecretInput.adopt(characters)
        characters.fill('\u0000')
        return null
    }

    private fun DernBackupHeaderInfo.toSummary() = BackupHeaderSummary(
        createdAt = DateTimeFormatter.ofLocalizedDateTime(FormatStyle.MEDIUM)
            .format(Instant.ofEpochSecond(createdAt.toLong()).atZone(zone())),
        accountDid = accountDid,
        version = version.toInt(),
    )

    override fun onCleared() {
        prompts.dismiss()
        dropRestoreBytes()
    }

    companion object {
        /** A `.dern-backup` is binary and encrypted. */
        const val BACKUP_MIME_TYPE = "application/octet-stream"
    }
}

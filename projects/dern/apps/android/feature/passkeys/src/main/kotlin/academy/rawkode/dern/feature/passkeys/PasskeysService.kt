package academy.rawkode.dern.feature.passkeys

import academy.rawkode.dern.core.PasskeyCreatedResult
import academy.rawkode.dern.core.PasskeySummary
import academy.rawkode.dern.core.VaultSummary
import academy.rawkode.dern.data.DernFailure
import academy.rawkode.dern.data.DernRepository
import academy.rawkode.dern.data.DocumentContent
import academy.rawkode.dern.data.DocumentIo
import academy.rawkode.dern.data.LockController
import academy.rawkode.dern.data.ProtectionProvider
import academy.rawkode.dern.data.ReauthenticationMethod
import academy.rawkode.dern.data.ReauthenticationScope
import academy.rawkode.dern.data.exportToDocument
import academy.rawkode.dern.security.SecretInput
import java.nio.ByteBuffer
import java.nio.CharBuffer
import java.nio.charset.CharacterCodingException
import java.nio.charset.CodingErrorAction

/** A passkey to create in the app: where it goes, for which site and user, and its algorithm. */
data class PasskeyCreation(
    val vault: String,
    val rpId: String,
    val userName: String,
    val algorithm: PasskeyAlgorithm = PasskeyAlgorithm.Default,
)

/**
 * What the Passkeys screen does, each operation with its gates built in:
 * - deleting runs only with a Rust ticket for `DeletePasskey`, made from a
 *   fresh re-authentication (D7, S10);
 * - the CXF export runs only after the risk was acknowledged (S11) and the
 *   user re-authenticated, and its body goes straight to the document the
 *   user picked, never back to the caller (D10, S20);
 * - imports never quote their input in an error.
 *
 * The repository clears the autofill login index after every mutation.
 */
interface PasskeysService {
    /** Every stored passkey, by site and user name. */
    suspend fun passkeys(): List<PasskeySummary>

    /** The vaults a passkey can be created in or imported into: every vault this account may write. */
    suspend fun writableVaults(): List<VaultSummary>

    /** How the re-authentication dialogs ask: a passphrase field, or only Continue before the system prompt. */
    suspend fun reauthenticationMethod(): ReauthenticationMethod

    /** Creates a passkey. */
    suspend fun create(creation: PasskeyCreation): PasskeyCreatedResult

    /**
     * Deletes [passkey] (or detaches it from its login) after a fresh
     * re-authentication with [passphrase], or the device prompt when it is
     * `null`. [passphrase] is wiped whatever happens.
     */
    suspend fun delete(passkey: PasskeySummary, passphrase: SecretInput?)

    /**
     * Exports every passkey as FIDO CXF to a document the user picks.
     * Refused before anything is asked unless [acknowledgedRisk]. The
     * destination is picked first; then the re-authentication (with
     * [passphrase], or the device prompt when it is `null`) and the export
     * run, and the bytes are written and zeroed. Returns false when the user
     * cancelled the picker. [passphrase] is wiped whatever happens.
     */
    suspend fun exportCxf(acknowledgedRisk: Boolean, passphrase: SecretInput?): Boolean

    /** Imports the pasted CXF [json] into [vault]; returns how many passkeys arrived. [json] is wiped. */
    suspend fun importCxf(vault: String, json: SecretInput): Int

    /** Asks for a CXF file and imports it into [vault]; returns how many passkeys arrived, or `null` when cancelled. */
    suspend fun importCxfFile(vault: String): Int?
}

/** [PasskeysService] over the repository, the re-authentication helper and the Storage Access Framework. */
class RepositoryPasskeysService(
    private val repository: DernRepository,
    private val protection: ProtectionProvider,
    private val documents: DocumentIo,
    private val lock: LockController,
) : PasskeysService {
    override suspend fun passkeys(): List<PasskeySummary> =
        repository.listPasskeys(vault = null, rpId = null)
            .sortedWith(compareBy<PasskeySummary>({ it.rpId.lowercase() }, { it.userName.lowercase() }))

    override suspend fun writableVaults(): List<VaultSummary> =
        repository.cachedVaults()
            .ifEmpty { repository.vaults() }
            .filter { it.role != READER_ROLE }

    override suspend fun reauthenticationMethod(): ReauthenticationMethod = protection.reauthenticationMethod()

    override suspend fun create(creation: PasskeyCreation): PasskeyCreatedResult {
        val rpId = creation.rpId.trim()
        val userName = creation.userName.trim()
        if (rpId.isEmpty() || userName.isEmpty()) throw DernFailure.Failed(MISSING_FIELDS_TEXT)
        return repository.createPasskey(
            vault = creation.vault,
            rpId = rpId,
            userName = userName,
            algorithm = creation.algorithm.coseIdentifier,
        )
    }

    override suspend fun delete(passkey: PasskeySummary, passphrase: SecretInput?) {
        protection.withReauthentication(ReauthenticationScope.DeletePasskey, passphrase) { ticket ->
            repository.deletePasskey(passkey.vault, passkey.itemId, passkey.credentialIdB64, ticket)
        }
    }

    override suspend fun exportCxf(acknowledgedRisk: Boolean, passphrase: SecretInput?): Boolean {
        try {
            // Refused before the picker opens; Rust refuses the ticket too.
            if (!acknowledgedRisk) throw DernFailure.Failed(RISK_TEXT)
            val document = documents.exportToDocument(
                lock = lock,
                name = CXF_FILE_NAME,
                mimeType = CXF_MIME_TYPE,
                content = DocumentContent.Plaintext,
            ) {
                protection.withReauthentication(
                    ReauthenticationScope.ExportPasskeys,
                    passphrase,
                    acknowledgedRisk = true,
                ) { ticket ->
                    repository.exportPasskeysCxf(vault = null, reauthentication = ticket).encodeToByteArray()
                }
            }
            return document != null
        } finally {
            passphrase?.wipe()
        }
    }

    override suspend fun importCxf(vault: String, json: SecretInput): Int {
        if (json.isEmpty) {
            json.wipe()
            throw DernFailure.Failed(EMPTY_IMPORT_TEXT)
        }
        val text = json.use { String(it) }
        return repository.importPasskeysCxf(vault, text).size
    }

    override suspend fun importCxfFile(vault: String): Int? {
        val epoch = lock.lockEpoch.value
        val document = documents.pickForOpen(CXF_OPEN_MIME_TYPES) ?: return null
        try {
            // A lock while the picker was open ends the import here.
            if (lock.lockEpoch.value != epoch) throw DernFailure.Locked()
            val text = decodeUtf8(document.bytes)
            return repository.importPasskeysCxf(vault, text).size
        } finally {
            document.bytes.fill(0)
        }
    }

    /** The document as UTF-8 text; a file that is not text fails with a fixed message, never its bytes. */
    private fun decodeUtf8(bytes: ByteArray): String {
        val decoder = Charsets.UTF_8.newDecoder()
            .onMalformedInput(CodingErrorAction.REPORT)
            .onUnmappableCharacter(CodingErrorAction.REPORT)
        val characters: CharBuffer = try {
            decoder.decode(ByteBuffer.wrap(bytes))
        } catch (_: CharacterCodingException) {
            throw DernFailure.ImportFailed(recordNumber = null)
        }
        try {
            return characters.toString()
        } finally {
            if (characters.hasArray()) characters.array().fill('\u0000')
        }
    }

    companion object {
        /** The name the save picker suggests. Fixed: it never carries a vault or account name. */
        const val CXF_FILE_NAME = "dern-passkeys.cxf.json"

        /** A CXF document is JSON. */
        const val CXF_MIME_TYPE = "application/json"

        /** What the open picker offers: JSON, and plain text for providers that label it so. */
        val CXF_OPEN_MIME_TYPES = listOf("application/json", "text/plain")

        /** A vault this account can only read. */
        private const val READER_ROLE = "reader"

        internal const val RISK_TEXT = "Confirm that you understand the risk of this export first."
        internal const val MISSING_FIELDS_TEXT = "Enter the site and the user name."
        internal const val EMPTY_IMPORT_TEXT = "Paste the CXF JSON or choose a file."
    }
}

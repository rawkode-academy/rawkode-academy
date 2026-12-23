package academy.rawkode.dern.feature.vaults

import academy.rawkode.dern.core.GeneratedSecretInfo
import academy.rawkode.dern.core.ItemDetail
import academy.rawkode.dern.core.ItemTypeInfo
import academy.rawkode.dern.core.PendingWriteSummary
import academy.rawkode.dern.core.RichItemInput
import academy.rawkode.dern.core.SshKeyAlgorithm
import academy.rawkode.dern.core.VaultSummary
import academy.rawkode.dern.data.DernRepository
import academy.rawkode.dern.data.DocumentIo
import academy.rawkode.dern.data.EditedItem
import academy.rawkode.dern.data.FieldSecrecy
import academy.rawkode.dern.security.SecretInput
import kotlinx.coroutines.flow.StateFlow

/**
 * What the item editor reads and saves: a narrow view of [DernRepository],
 * so its tests run without the Rust core. Every call throws
 * [academy.rawkode.dern.data.DernFailure] with user-safe text.
 */
interface ItemEditorSource {
    /** The vaults a new item can go to: the ones this account can write to. */
    suspend fun writableVaults(): List<VaultSummary>

    /** The item types the vault's CUE defines, with their fields. */
    suspend fun itemTypes(vault: String): List<ItemTypeInfo>

    /** The item to edit, decrypted. Dropped when Dern locks while it loads. */
    suspend fun item(vault: String, itemId: String): ItemDetail

    /**
     * Which of [keys] an item of [kind] holds as secrets, by Rust's rules
     * (S16): the editor types them into secret fields. Every key is secret
     * when Rust cannot tell.
     */
    suspend fun secretKeys(vault: String, kind: String, keys: Collection<String>): Set<String>

    /**
     * Saves the item through the offline outbox (`queueOfflineWrite`, then
     * the repository schedules the sync and clears the autofill login
     * index). With [edited] the save replaces that version of the item, and
     * fails if the item changed since; without, it creates an item, and
     * fails if the name is in use.
     */
    suspend fun save(vault: String, edited: EditedItem?, input: RichItemInput): PendingWriteSummary

    /**
     * Publishes [write] now, since only a published item can take a file.
     * Returns whether it was: without a connection, or after a conflict, it
     * stays in the outbox.
     */
    suspend fun publish(write: PendingWriteSummary): Boolean

    /** Encrypts [data] and attaches it to the item [write] saved. */
    suspend fun attach(write: PendingWriteSummary, filename: String, mimeType: String, data: ByteArray)
}

/** [ItemEditorSource] over the app's [DernRepository]. */
class RepositoryItemEditorSource(private val repository: DernRepository) : ItemEditorSource {
    private val secrecy = FieldSecrecy(repository)

    override suspend fun writableVaults(): List<VaultSummary> =
        repository.cachedVaults().filter { it.role != READER_ROLE }

    override suspend fun itemTypes(vault: String): List<ItemTypeInfo> = repository.itemTypes(vault)

    override suspend fun item(vault: String, itemId: String): ItemDetail = repository.item(vault, itemId)

    override suspend fun secretKeys(vault: String, kind: String, keys: Collection<String>): Set<String> =
        secrecy.secretKeys(vault, kind, keys)

    override suspend fun save(vault: String, edited: EditedItem?, input: RichItemInput): PendingWriteSummary =
        repository.saveItem(vault, edited, input)

    override suspend fun publish(write: PendingWriteSummary): Boolean {
        repository.flushOutbox(write.vault)
        return repository.pendingWrites(write.vault).none { it.id == write.id }
    }

    override suspend fun attach(write: PendingWriteSummary, filename: String, mimeType: String, data: ByteArray) {
        repository.uploadAttachment(write.vault, write.itemId, filename, mimeType, data)
    }
}

/** A password made elsewhere in the app for a new login, and how strong Rust calls it. */
class PasswordForLogin(val value: SecretInput, val strength: String) {
    override fun toString(): String = "PasswordForLogin"
}

/** A kind the editor's "Generate" options offer for one field. Holds no secret. */
enum class FieldGenerator(val label: String) {
    Password("Password"),
    Passphrase("Passphrase"),
    Pin("PIN"),
    ApiToken("API token"),
}

/** What the editor asks Rust to generate into a field. Holds no secret. */
sealed interface FieldGeneration {
    /** The generator's saved default kind; a password when that default is an SSH key. */
    data object SavedDefault : FieldGeneration

    /** A passphrase when that is the saved default kind, else a password. */
    data object PasswordOrPassphrase : FieldGeneration

    /** One kind, with the generator's saved options for it. */
    data class Of(val generator: FieldGenerator) : FieldGeneration

    /** An OpenSSH keypair of the editor's chosen algorithm: the private key goes into the field. */
    data object SshKeypair : FieldGeneration
}

/** The SSH key kind and comment the generator saved, for the editor's SSH keypair card. */
data class SshKeyDefaults(val algorithm: SshKeyAlgorithm, val comment: String)

/**
 * Generating secrets for the editor, in Rust, with the generator tab's
 * saved options. `:app` implements it over the repository and the saved
 * generator defaults; Kotlin has no randomness, wordlist or key code.
 */
interface ItemSecretGenerator {
    /** The saved SSH key kind and comment. */
    fun sshDefaults(): SshKeyDefaults

    /** What [generator] makes with the saved options, such as "20 characters". */
    fun describe(generator: FieldGenerator): String

    /**
     * Generates a secret as [generation] asks (never [FieldGeneration.SshKeypair])
     * with [domain] (the item's first URL) as its label. With [record] it
     * goes in the generator history; a value the user did not ask for, and
     * may never use, does not.
     */
    suspend fun generate(generation: FieldGeneration, domain: String?, record: Boolean): GeneratedSecretInfo

    /** Generates an OpenSSH keypair in one step: the private key, the public key and its fingerprint. */
    suspend fun generateSshKey(algorithm: SshKeyAlgorithm, comment: String): GeneratedSecretInfo
}

/**
 * What the item editor needs from the app.
 *
 * @property documents the Storage Access Framework, for picking a file to
 *   attach.
 * @property lockEpoch the lock signal: the editor wipes every value it
 *   holds when it moves.
 */
class ItemEditorDependencies(
    val source: ItemEditorSource,
    val generator: ItemSecretGenerator,
    val documents: DocumentIo,
    val lockEpoch: StateFlow<Long>,
)

/** Where the item editor leads. Route keys only. */
interface ItemEditorNavigator {
    /** Leaves the editor, when the user cancelled or discarded the changes. */
    fun close()

    /**
     * Leaves the editor after the item was queued. The shell shows
     * [notice] ("Saved on this device. Sync pending"), which must outlive
     * the editor's own snackbar scope.
     */
    fun saved(notice: String)

    /** A call failed because the stored sign-in expired: the shell offers to sign in again. */
    fun onSessionExpired()
}

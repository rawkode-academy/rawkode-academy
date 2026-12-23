package academy.rawkode.dern.feature.vaults

import academy.rawkode.dern.core.AttachmentSummary
import academy.rawkode.dern.core.GeneratedSecretInfo
import academy.rawkode.dern.core.ItemDetail
import academy.rawkode.dern.core.ItemHistoryVersion
import academy.rawkode.dern.core.ItemTypeInfo
import academy.rawkode.dern.core.ItemVersionDiffEntry
import academy.rawkode.dern.core.RichItemInput
import academy.rawkode.dern.core.SshKeyAlgorithm
import academy.rawkode.dern.core.SshKeyCheck
import academy.rawkode.dern.core.TotpCode
import academy.rawkode.dern.data.ContactPicker
import academy.rawkode.dern.data.DernRepository
import academy.rawkode.dern.data.DocumentIo
import academy.rawkode.dern.data.EditedItem
import academy.rawkode.dern.data.FieldSecrecy
import academy.rawkode.dern.data.LockController
import academy.rawkode.dern.data.SensitiveClipboard
import androidx.compose.ui.graphics.ImageBitmap

/**
 * What the item detail reads and changes: a narrow view of
 * [DernRepository], so its tests run without the Rust core. Every call
 * throws [academy.rawkode.dern.data.DernFailure] with user-safe text, and
 * every call that returns a secret is dropped when Dern locks meanwhile.
 */
interface ItemDetailSource {
    /** The item, decrypted. */
    suspend fun item(vault: String, itemId: String): ItemDetail

    /** The name of [vault], or `null` when it is not known here. */
    suspend fun vaultName(vault: String): String?

    /** The item types the vault defines, for the field tiers. */
    suspend fun itemTypes(vault: String): List<ItemTypeInfo>

    /** The keys of [item]'s fields that Rust calls secret (S16). */
    suspend fun secretKeys(item: ItemDetail): Set<String>

    /** The kinds of [item]'s custom fields that Rust says to mask (S16). */
    suspend fun secretCustomKinds(item: ItemDetail): Set<String>

    /** The current code of a TOTP secret, computed in Rust. */
    suspend fun totpNow(secret: String): TotpCode

    /** Pins or unpins the item as a favourite. */
    suspend fun setFavorite(vault: String, itemId: String, favorite: Boolean)

    /** Archives or unarchives the item. */
    suspend fun setArchived(vault: String, itemId: String, archived: Boolean)

    /** Moves the item to Trash. */
    suspend fun trash(vault: String, itemId: String)

    /** The item's versions, newest first. */
    suspend fun history(vault: String, itemId: String): List<ItemHistoryVersion>

    /** What changed from [fromVersion] to [toVersion]; Rust flags the secret entries. */
    suspend fun versionDiff(vault: String, itemId: String, fromVersion: ULong, toVersion: ULong): List<ItemVersionDiffEntry>

    /** Makes [version] the newest version again. */
    suspend fun restoreVersion(vault: String, itemId: String, version: ULong): ItemDetail

    /** Encrypts [data] and attaches it to the item. */
    suspend fun uploadAttachment(vault: String, itemId: String, filename: String, mimeType: String, data: ByteArray): AttachmentSummary

    /** An attachment's bytes, decrypted. The caller zeroes them once written. */
    suspend fun downloadAttachment(vault: String, itemId: String, blobId: String): ByteArray

    /** Removes an attachment. */
    suspend fun deleteAttachment(vault: String, itemId: String, blobId: String)

    /**
     * Saves over the version of the item in [edited] through the offline
     * outbox and reads it back. Fails if the item changed since.
     */
    suspend fun saveItem(edited: EditedItem, input: RichItemInput): ItemDetail

    /** Whether the `#SshKey` item holds a usable keypair, as Rust judges it; no key material in the answer. */
    suspend fun checkSshKey(vault: String, itemId: String): SshKeyCheck

    /**
     * A new OpenSSH keypair from Rust's generator (WP-C7), to replace one
     * that never worked. Not recorded in the generator history: the item's
     * own history keeps it.
     */
    suspend fun generateSshKey(algorithm: SshKeyAlgorithm, comment: String): GeneratedSecretInfo
}

/** [ItemDetailSource] over the app's [DernRepository]. */
class RepositoryItemDetailSource(private val repository: DernRepository) : ItemDetailSource {
    private val secrecy = FieldSecrecy(repository)

    override suspend fun item(vault: String, itemId: String): ItemDetail = repository.item(vault, itemId)

    override suspend fun vaultName(vault: String): String? =
        repository.cachedVaults().firstOrNull { it.reference == vault }?.name

    override suspend fun itemTypes(vault: String): List<ItemTypeInfo> = repository.itemTypes(vault)

    override suspend fun secretKeys(item: ItemDetail): Set<String> = secrecy.secretKeys(item)

    override suspend fun secretCustomKinds(item: ItemDetail): Set<String> = secrecy.secretCustomKinds(item)

    override suspend fun totpNow(secret: String): TotpCode = repository.totpNow(secret)

    override suspend fun setFavorite(vault: String, itemId: String, favorite: Boolean) {
        repository.setItemFavorite(vault, itemId, favorite)
    }

    override suspend fun setArchived(vault: String, itemId: String, archived: Boolean) {
        repository.setItemArchived(vault, itemId, archived)
    }

    override suspend fun trash(vault: String, itemId: String) {
        repository.trashItem(vault, itemId)
    }

    override suspend fun history(vault: String, itemId: String): List<ItemHistoryVersion> =
        repository.itemHistory(vault, itemId)

    override suspend fun versionDiff(
        vault: String,
        itemId: String,
        fromVersion: ULong,
        toVersion: ULong,
    ): List<ItemVersionDiffEntry> = repository.itemVersionDiff(vault, itemId, fromVersion, toVersion)

    override suspend fun restoreVersion(vault: String, itemId: String, version: ULong): ItemDetail =
        repository.restoreItemVersion(vault, itemId, version)

    override suspend fun uploadAttachment(
        vault: String,
        itemId: String,
        filename: String,
        mimeType: String,
        data: ByteArray,
    ): AttachmentSummary = repository.uploadAttachment(vault, itemId, filename, mimeType, data)

    override suspend fun downloadAttachment(vault: String, itemId: String, blobId: String): ByteArray =
        repository.downloadAttachment(vault, itemId, blobId)

    override suspend fun deleteAttachment(vault: String, itemId: String, blobId: String) {
        repository.deleteAttachment(vault, itemId, blobId)
    }

    override suspend fun saveItem(edited: EditedItem, input: RichItemInput): ItemDetail {
        repository.saveItem(edited.vault, edited, input)
        return repository.item(edited.vault, edited.itemId)
    }

    override suspend fun checkSshKey(vault: String, itemId: String): SshKeyCheck = repository.checkSshKey(vault, itemId)

    override suspend fun generateSshKey(algorithm: SshKeyAlgorithm, comment: String): GeneratedSecretInfo =
        repository.generateSshKey(algorithm, comment, domain = null, recordInHistory = false)
}

/**
 * What the item detail needs from the app.
 *
 * @property clipboard the only copy API: Rust reads item fields itself and
 *   decides what is a secret.
 * @property documents the Storage Access Framework, for attaching a file
 *   and saving an attachment to one.
 * @property lock the lock epoch: the screen drops the item when it moves,
 *   and an attachment download is abandoned (its document deleted).
 * @property contactPicker the system contact picker, for "Sync from system contact".
 * @property contactCardLinks where the default contact card is kept.
 * @property websiteIcon the item's website icon, `null` while icons are off.
 */
class ItemDetailDependencies(
    val source: ItemDetailSource,
    val clipboard: SensitiveClipboard,
    val documents: DocumentIo,
    val lock: LockController,
    val contactPicker: ContactPicker,
    val contactCardLinks: ContactCardLinkStore,
    val websiteIcon: (suspend (vault: String, itemId: String) -> ImageBitmap?)? = null,
)

/** Where the item detail leads. Route keys only. */
interface ItemDetailNavigator {
    /** Opens the editor for the item. */
    fun editItem(vault: String, itemId: String)

    /** Leaves the item, after it went to Trash. */
    fun close()

    /** A call failed because the stored sign-in expired: the shell offers to sign in again. */
    fun onSessionExpired()
}

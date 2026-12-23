package academy.rawkode.dern.feature.vaults

import academy.rawkode.dern.core.AccountCheck
import academy.rawkode.dern.core.ItemDetail
import academy.rawkode.dern.core.ItemSummary
import academy.rawkode.dern.core.PendingWriteSummary
import academy.rawkode.dern.core.RichItemInput
import academy.rawkode.dern.core.SearchItemSummary
import academy.rawkode.dern.core.VaultItemSummary
import academy.rawkode.dern.core.VaultSummary
import academy.rawkode.dern.data.DernFailure
import academy.rawkode.dern.data.DernRepository
import academy.rawkode.dern.data.EditedItem
import academy.rawkode.dern.data.PendingApproval
import academy.rawkode.dern.data.ProtectionProvider
import academy.rawkode.dern.data.ReauthenticationMethod
import academy.rawkode.dern.data.ReauthenticationScope
import academy.rawkode.dern.data.VaultList
import academy.rawkode.dern.security.SecretInput
import kotlinx.coroutines.flow.Flow
import kotlinx.coroutines.flow.emptyFlow
import kotlinx.coroutines.flow.map

/**
 * What the vaults screens read and change: a narrow view of
 * [DernRepository], so their tests run without the Rust core. Every call
 * throws [academy.rawkode.dern.data.DernFailure] with user-safe text.
 */
interface VaultsSource {
    /**
     * Local-first vaults: the cached list at once, then the verified one,
     * and the verified one again after every background sync.
     */
    fun observeVaults(): Flow<VaultList>

    /** The vaults from the local cache, without the network. */
    suspend fun cachedVaults(): List<VaultSummary>

    /** The vaults, verified against the PDS. */
    suspend fun vaults(): List<VaultSummary>

    /**
     * Every item of every vault, for the in-memory search: names, types,
     * tags, URLs and user name, never a secret value.
     */
    suspend fun searchIndex(): List<SearchItemSummary>

    /** A vault's archived items. */
    suspend fun archivedItems(vault: String): List<ItemSummary>

    /** A vault's items in Trash. */
    suspend fun trashedItems(vault: String): List<ItemSummary>

    /** The archived items of every vault. */
    suspend fun allArchivedItems(): List<VaultItemSummary>

    /** The items in Trash of every vault. */
    suspend fun allTrashedItems(): List<VaultItemSummary>

    /** Restores an item from Trash. */
    suspend fun restoreTrashedItem(vault: String, itemId: String)

    /** Deletes an item in Trash for good. */
    suspend fun purgeTrashedItem(vault: String, itemId: String)

    /** An item's current one-time code; the secret behind it stays in Rust. */
    suspend fun totpCode(vault: String, itemId: String): String

    /** Writes waiting to be published, of every vault. */
    suspend fun pendingWrites(): List<PendingWriteSummary>

    /** Creates a vault; a personal vault can never be shared. */
    suspend fun createVault(name: String, personal: Boolean): VaultSummary

    /** The owner of a shared vault, whose fingerprint the user compares before joining. */
    suspend fun checkVaultOwner(reference: String): AccountCheck

    /** Joins a shared vault once the user compared its owner's [fingerprint]. */
    suspend fun joinVault(reference: String, fingerprint: String): VaultSummary

    /** Whether confirming an account with a code asks for the passphrase (else a device-key prompt). */
    suspend fun codeNeedsPassphrase(): Boolean = false

    /**
     * Confirms [account] by comparing a six-digit code with its owner, who
     * runs the same exchange naming this account. Re-authenticates first
     * with [passphrase] (wiped once used) or a device-key prompt. The code
     * to compare appears in [codeApproval]. Pins the account only when the
     * user says the codes match.
     */
    suspend fun confirmAccountWithCode(account: String, passphrase: SecretInput?) {
        passphrase?.wipe()
        throw DernFailure.Failed(CODE_UNAVAILABLE_TEXT)
    }

    /** The code the user is asked to compare with an account's owner, while one is pending. */
    val codeApproval: Flow<PendingApproval?>
        get() = emptyFlow()

    /** One item, decrypted: the contact card, to merge a system contact into. */
    suspend fun item(vault: String, itemId: String): ItemDetail

    /**
     * Saves an item through the offline outbox and reads it back. With
     * [edited] the save replaces that version of the item, else it creates one.
     */
    suspend fun saveItem(vault: String, edited: EditedItem?, input: RichItemInput): ItemDetail
}

internal const val CODE_UNAVAILABLE_TEXT = "Confirming with a code is not available here."

/** [VaultsSource] over the app's [DernRepository]. */
class RepositoryVaultsSource(
    private val repository: DernRepository,
    private val protection: ProtectionProvider,
) : VaultsSource {
    override fun observeVaults(): Flow<VaultList> = repository.observeVaults()

    override suspend fun cachedVaults(): List<VaultSummary> = repository.cachedVaults()

    override suspend fun vaults(): List<VaultSummary> = repository.vaults()

    override suspend fun searchIndex(): List<SearchItemSummary> = repository.searchItems("")

    override suspend fun archivedItems(vault: String): List<ItemSummary> = repository.archivedItems(vault)

    override suspend fun trashedItems(vault: String): List<ItemSummary> = repository.trashedItems(vault)

    override suspend fun allArchivedItems(): List<VaultItemSummary> = repository.allArchivedItems()

    override suspend fun allTrashedItems(): List<VaultItemSummary> = repository.allTrashedItems()

    override suspend fun restoreTrashedItem(vault: String, itemId: String) {
        repository.restoreTrashedItem(vault, itemId)
    }

    override suspend fun purgeTrashedItem(vault: String, itemId: String) {
        repository.purgeTrashedItem(vault, itemId)
    }

    override suspend fun totpCode(vault: String, itemId: String): String = repository.totpCode(vault, itemId).code

    override suspend fun pendingWrites(): List<PendingWriteSummary> = repository.pendingWrites(null)

    override suspend fun createVault(name: String, personal: Boolean): VaultSummary =
        repository.createVault(name, personal)

    override suspend fun checkVaultOwner(reference: String): AccountCheck = repository.checkVaultOwner(reference)

    override suspend fun joinVault(reference: String, fingerprint: String): VaultSummary =
        repository.joinVault(reference, fingerprint)

    override suspend fun codeNeedsPassphrase(): Boolean =
        protection.reauthenticationMethod() == ReauthenticationMethod.Passphrase

    override suspend fun confirmAccountWithCode(account: String, passphrase: SecretInput?) {
        protection.withReauthentication(ReauthenticationScope.ConfirmAccount, passphrase) { ticket ->
            repository.confirmAccountWithCode(account, ticket)
        }
    }

    // Only the account codes: a device pairing code is the pairing screens' to show.
    override val codeApproval: Flow<PendingApproval?> =
        repository.approvals.current.map { pending -> pending?.takeIf { it.prompt.account != null } }

    override suspend fun item(vault: String, itemId: String): ItemDetail = repository.item(vault, itemId)

    override suspend fun saveItem(vault: String, edited: EditedItem?, input: RichItemInput): ItemDetail {
        repository.saveItem(vault, edited, input)
        return repository.item(edited?.vault ?: vault, edited?.itemId ?: input.name.trim())
    }
}

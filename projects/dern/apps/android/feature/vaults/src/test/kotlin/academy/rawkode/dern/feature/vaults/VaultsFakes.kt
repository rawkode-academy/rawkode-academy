package academy.rawkode.dern.feature.vaults

import academy.rawkode.dern.core.AccountCheck
import academy.rawkode.dern.core.ItemDetail
import academy.rawkode.dern.core.ItemSummary
import academy.rawkode.dern.core.PendingWriteSummary
import academy.rawkode.dern.core.RichItemInput
import academy.rawkode.dern.core.SearchItemSummary
import academy.rawkode.dern.core.VaultItemSummary
import academy.rawkode.dern.core.VaultSummary
import academy.rawkode.dern.data.ContactPicker
import academy.rawkode.dern.data.DernFailure
import academy.rawkode.dern.data.EditedItem
import academy.rawkode.dern.data.SystemContact
import academy.rawkode.dern.data.VaultList
import academy.rawkode.dern.security.SecretInput
import academy.rawkode.dern.ui.navigation.ItemShelf
import java.util.Collections
import kotlinx.coroutines.CompletableDeferred
import kotlinx.coroutines.flow.Flow
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.flow

fun vault(name: String, role: String = "owner", items: UInt = 0u) = VaultSummary(
    reference = "at:space/did:plc:owner/academy.rawkode.dern.vault/$name",
    name = name,
    owner = "did:plc:owner",
    itemCount = items,
    warnings = emptyList(),
    role = role,
)

fun searchItem(
    name: String,
    vault: String = vault("personal").reference,
    kind: String = "#Login",
    tags: List<String> = emptyList(),
    urls: List<String> = emptyList(),
    favorite: Boolean = false,
    archived: Boolean = false,
    trashed: Boolean = false,
    itemId: String = "id-$name",
    username: String? = null,
    hasTotp: Boolean = false,
    cardEnding: String? = null,
) = SearchItemSummary(
    vault = vault,
    itemId = itemId,
    name = name,
    kind = kind,
    tags = tags,
    urls = urls,
    favorite = favorite,
    archived = archived,
    trashed = trashed,
    hasTotp = hasTotp,
    updatedAt = 0u,
    username = username,
    cardEnding = cardEnding,
)

fun itemSummary(
    name: String,
    favorite: Boolean = false,
    archived: Boolean = false,
    trashed: Boolean = false,
    username: String? = null,
) = ItemSummary(
    itemId = "id-$name",
    name = name,
    kind = "#Login",
    needsRotation = false,
    tags = emptyList(),
    favorite = favorite,
    archived = archived,
    trashed = trashed,
    hasTotp = false,
    hasPasskey = false,
    updatedAt = 0u,
    deletedAt = if (trashed) 1u else null,
    username = username,
)

fun itemDetail(input: RichItemInput, vault: String, itemId: String) = ItemDetail(
    itemId = itemId,
    name = input.name,
    kind = input.kind,
    vault = vault,
    version = 1u,
    fields = input.fields,
    notes = input.notes,
    needsRotation = false,
    tags = input.tags,
    favorite = input.favorite,
    archived = input.archived,
    trashed = false,
    urls = input.urls,
    sections = input.sections,
    attachments = emptyList(),
    createdAt = 0u,
    updatedAt = 0u,
    deletedAt = null,
)

/**
 * A [VaultsSource] that records its calls. The verified vault list waits
 * on [verification] when set, so a test can look at the screen while
 * `vaults()` is still running: a slow repository.
 */
class FakeVaultsSource(
    var cached: List<VaultSummary> = listOf(vault("cached")),
    var verified: List<VaultSummary> = listOf(vault("verified")),
    var index: List<SearchItemSummary> = emptyList(),
) : VaultsSource {
    val calls: MutableList<String> = Collections.synchronizedList(mutableListOf())
    var verification: CompletableDeferred<Unit>? = null
    var trashed: MutableMap<String, List<ItemSummary>> = mutableMapOf()
    var archived: MutableMap<String, List<ItemSummary>> = mutableMapOf()
    var pending: List<PendingWriteSummary> = emptyList()
    var owner = AccountCheck(did = "did:plc:owner", fingerprint = "ab12 cd34 ef56", confirmed = false)
    var checkFailure: DernFailure? = null
    var joinFailure: DernFailure? = null
    var codePassphraseRequired = false
    var codeExchange: CompletableDeferred<DernFailure?>? = null
    val codeConfirmed = mutableListOf<String>()
    var details: MutableMap<String, ItemDetail> = mutableMapOf()
    val saved = mutableListOf<Triple<String, String?, RichItemInput>>()
    val joined = mutableListOf<Pair<String, String>>()
    val purged = mutableListOf<String>()
    val restored = mutableListOf<String>()

    fun count(name: String): Int = synchronized(calls) { calls.count { it == name } }

    override fun observeVaults(): Flow<VaultList> = flow {
        calls += "observeVaults"
        emit(VaultList(cachedVaults(), verified = false))
        emit(VaultList(vaults(), verified = true))
    }

    override suspend fun cachedVaults(): List<VaultSummary> {
        calls += "cachedVaults"
        return cached
    }

    override suspend fun vaults(): List<VaultSummary> {
        calls += "vaults"
        verification?.await()
        return verified
    }

    override suspend fun searchIndex(): List<SearchItemSummary> {
        calls += "searchIndex"
        return index
    }

    override suspend fun totpCode(vault: String, itemId: String): String {
        calls += "totpCode"
        return "482913"
    }

    override suspend fun archivedItems(vault: String): List<ItemSummary> {
        calls += "archivedItems"
        return archived[vault].orEmpty()
    }

    override suspend fun trashedItems(vault: String): List<ItemSummary> {
        calls += "trashedItems"
        return trashed[vault].orEmpty()
    }

    override suspend fun allArchivedItems(): List<VaultItemSummary> {
        calls += "allArchivedItems"
        return archived.flatMap { (vault, list) -> list.map { VaultItemSummary(vault, "name of $vault", it) } }
    }

    override suspend fun allTrashedItems(): List<VaultItemSummary> {
        calls += "allTrashedItems"
        return trashed.flatMap { (vault, list) -> list.map { VaultItemSummary(vault, "name of $vault", it) } }
    }

    override suspend fun restoreTrashedItem(vault: String, itemId: String) {
        calls += "restoreTrashedItem"
        restored += itemId
        trashed[vault] = trashed[vault].orEmpty().filterNot { it.itemId == itemId }
    }

    override suspend fun purgeTrashedItem(vault: String, itemId: String) {
        calls += "purgeTrashedItem"
        purged += itemId
        trashed[vault] = trashed[vault].orEmpty().filterNot { it.itemId == itemId }
    }

    override suspend fun pendingWrites(): List<PendingWriteSummary> {
        calls += "pendingWrites"
        return pending
    }

    override suspend fun createVault(name: String, personal: Boolean): VaultSummary {
        calls += "createVault"
        return vault(name).also { verified = verified + it }
    }

    override suspend fun checkVaultOwner(reference: String): AccountCheck {
        calls += "checkVaultOwner"
        checkFailure?.let { throw it }
        return owner
    }

    override suspend fun joinVault(reference: String, fingerprint: String): VaultSummary {
        calls += "joinVault"
        joinFailure?.let { throw it }
        joined += reference to fingerprint
        return vault("joined")
    }

    override suspend fun codeNeedsPassphrase(): Boolean = codePassphraseRequired

    override suspend fun confirmAccountWithCode(account: String, passphrase: SecretInput?) {
        calls += "confirmAccountWithCode"
        passphrase?.wipe()
        codeExchange?.await()?.let { throw it }
        codeConfirmed += account
    }

    override suspend fun item(vault: String, itemId: String): ItemDetail {
        calls += "item"
        return details.getValue(itemId)
    }

    override suspend fun saveItem(vault: String, edited: EditedItem?, input: RichItemInput): ItemDetail {
        calls += "saveItem"
        saved += Triple(vault, edited?.itemId, input)
        return itemDetail(input, vault, edited?.itemId ?: "new-card")
    }
}

/** A contact picker that answers [contact]. */
class FakeContactPicker(var contact: SystemContact? = null) : ContactPicker {
    var picks = 0

    override suspend fun pickContact(): SystemContact? {
        picks += 1
        return contact
    }
}

/** A link store in memory. */
class MemoryContactCardLinks(var link: ContactCardLink? = null) : ContactCardLinkStore {
    override fun load(): ContactCardLink? = link

    override fun save(link: ContactCardLink) {
        this.link = link
    }
}

fun systemContact(displayName: String = "Ada Lovelace") = SystemContact(
    contactUri = "content://com.android.contacts/contacts/1",
    lookupKey = "lookup-1",
    displayName = displayName,
    givenName = null,
    familyName = null,
    emails = listOf("ada@example.org"),
    phones = emptyList(),
    company = null,
    jobTitle = null,
    street = null,
    city = null,
    state = null,
    postalCode = null,
    country = null,
    website = "https://ada.example.org",
    note = null,
)

/** Dependencies over the fakes, with a lock epoch the test bumps. */
class FakeVaults(
    val source: FakeVaultsSource = FakeVaultsSource(),
    val picker: FakeContactPicker = FakeContactPicker(),
    val links: MemoryContactCardLinks = MemoryContactCardLinks(),
) {
    val lockEpoch = MutableStateFlow(0L)
    val clipboard = RecordingClipboard()
    val dependencies = dependencies(source)

    /** The same dependencies, reading from [source] instead. */
    fun dependencies(source: VaultsSource) = VaultsDependencies(source, lockEpoch, picker, links, clipboard)

    fun lock() {
        lockEpoch.value += 1
    }
}

/** A navigator that records where it was sent. */
class RecordingNavigator : VaultsNavigator {
    val opened = mutableListOf<String>()

    override fun openShelf(vault: String?, shelf: ItemShelf) {
        opened += "$shelf:$vault"
    }

    override fun openItem(vault: String, itemId: String) {
        opened += "item:$itemId"
    }

    override fun newItem(vault: String) {
        opened += "new:$vault"
    }

    override fun openImport() {
        opened += "import"
    }

    override fun onSessionExpired() {
        opened += "session-expired"
    }
}

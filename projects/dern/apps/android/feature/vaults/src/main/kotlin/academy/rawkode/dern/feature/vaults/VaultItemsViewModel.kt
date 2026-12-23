package academy.rawkode.dern.feature.vaults

import academy.rawkode.dern.core.ItemSummary
import academy.rawkode.dern.core.SearchItemSummary
import academy.rawkode.dern.core.VaultItemSummary
import academy.rawkode.dern.data.DernFailure
import androidx.lifecycle.ViewModel
import androidx.lifecycle.ViewModelProvider
import androidx.lifecycle.viewModelScope
import androidx.lifecycle.viewmodel.initializer
import androidx.lifecycle.viewmodel.viewModelFactory
import java.util.Locale
import kotlinx.coroutines.Job
import kotlinx.coroutines.channels.Channel
import kotlinx.coroutines.flow.Flow
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.flow.receiveAsFlow
import kotlinx.coroutines.flow.update
import kotlinx.coroutines.launch

/** Which items a list shows. */
enum class ItemFilter(val label: String) {
    Active("Active"),
    Favourites("Favourites"),
    Archived("Archived"),
    Trash("Trash"),
}

/**
 * One row of an item list: identifiers and what the row shows, never a
 * secret value.
 *
 * @property vaultName the vault's name, shown when the list spans vaults.
 * @property site the host of its first web address, when it has one.
 * @property username who it signs in as, when its type says so.
 * @property deletedAt when the item went to Trash, in Unix seconds.
 */
data class ItemRow(
    val vault: String,
    val vaultName: String?,
    val itemId: String,
    val name: String,
    val kind: String,
    val favorite: Boolean,
    val trashed: Boolean,
    val needsRotation: Boolean,
    val deletedAt: Long?,
    val site: String? = null,
    val username: String? = null,
)

/**
 * An item list.
 *
 * @property vault the vault listed, or `null` for every vault.
 * @property title the vault's name, or "All items".
 * @property canAddItems the vault is one this account may write to.
 * @property rows the items the [filter] selects, by name.
 * @property purgeCandidate the Trash item waiting for the user to confirm its permanent deletion.
 */
data class VaultItemsUiState(
    val vault: String?,
    val title: String = if (vault == null) ALL_ITEMS_TITLE else "",
    val canAddItems: Boolean = false,
    val filter: ItemFilter = ItemFilter.Active,
    val rows: List<ItemRow> = emptyList(),
    val loading: Boolean = true,
    val purgeCandidate: ItemRow? = null,
    val busy: Boolean = false,
)

/** The title of the list that spans every vault. */
const val ALL_ITEMS_TITLE = "All items"

/**
 * One vault's items, or every vault's, filtered to active, favourites,
 * archived or Trash. Trash rows restore, or delete permanently once the
 * user confirms.
 *
 * Session-scoped like the home; it also drops its rows on the first lock
 * epoch change and ignores answers that arrive after a lock.
 */
class VaultItemsViewModel(
    private val dependencies: VaultsDependencies,
    vault: String?,
) : ViewModel() {
    private val source = dependencies.source
    private val lockEpoch = dependencies.lockEpoch
    private val openedEpoch = lockEpoch.value
    private val mutableState = MutableStateFlow(VaultItemsUiState(vault))
    private val effects = Channel<VaultsEffect>(Channel.BUFFERED)
    private var locked = false
    private var loading: Job? = null

    /** What the screen shows. */
    val state: StateFlow<VaultItemsUiState> = mutableState.asStateFlow()

    /** Messages and failures, each delivered once. */
    val effect: Flow<VaultsEffect> = effects.receiveAsFlow()

    init {
        viewModelScope.launch {
            lockEpoch.collect { epoch -> if (epoch != openedEpoch) drop() }
        }
    }

    /** Lists [vault] instead (the wide layout's pane), from the active filter. */
    fun show(vault: String?) {
        if (locked || vault == mutableState.value.vault && !mutableState.value.loading) return
        mutableState.value = VaultItemsUiState(vault)
        reload()
    }

    /** Lists the items [filter] selects. */
    fun setFilter(filter: ItemFilter) {
        if (locked || filter == mutableState.value.filter) return
        mutableState.update { it.copy(filter = filter, rows = emptyList(), loading = true, purgeCandidate = null) }
        reload()
    }

    /** Reads the list again: when shown, and after a change. */
    fun reload() {
        if (locked) return
        loading?.cancel()
        val wanted = mutableState.value
        loading = viewModelScope.launch {
            val listed = guarded(lockEpoch, ::fail) { read(wanted.vault, wanted.filter) }
            if (locked || listed == null) return@launch
            mutableState.update { current ->
                if (current.vault != wanted.vault || current.filter != wanted.filter) return@update current
                val rows = listed.getOrNull()
                current.copy(
                    title = rows?.title ?: current.title,
                    canAddItems = rows?.canAddItems ?: current.canAddItems,
                    rows = rows?.rows ?: current.rows,
                    loading = false,
                )
            }
        }
    }

    /** Restores a Trash item. */
    fun restore(row: ItemRow) = change {
        source.restoreTrashedItem(row.vault, row.itemId)
        "Restored “${row.name}”"
    }

    /** Asks the user to confirm deleting a Trash item for good. Nothing is deleted yet. */
    fun requestPurge(row: ItemRow) {
        if (!locked && row.trashed) mutableState.update { it.copy(purgeCandidate = row) }
    }

    /** The user cancelled the permanent deletion. */
    fun dismissPurge() {
        mutableState.update { it.copy(purgeCandidate = null) }
    }

    /** The user confirmed: deletes the item waiting in [VaultItemsUiState.purgeCandidate] for good. */
    fun confirmPurge() {
        val row = mutableState.value.purgeCandidate ?: return
        mutableState.update { it.copy(purgeCandidate = null) }
        change {
            source.purgeTrashedItem(row.vault, row.itemId)
            "Deleted “${row.name}” permanently"
        }
    }

    override fun onCleared() {
        drop()
    }

    private fun change(block: suspend () -> String) {
        if (locked || mutableState.value.busy) return
        mutableState.update { it.copy(busy = true) }
        viewModelScope.launch {
            val message = guarded(lockEpoch, ::fail) { block() }
            if (locked || message == null) return@launch
            mutableState.update { it.copy(busy = false) }
            message.getOrNull()?.let { effects.trySend(VaultsEffect.Message(it)) }
            reload()
        }
    }

    private class Listing(val title: String, val canAddItems: Boolean, val rows: List<ItemRow>)

    private suspend fun read(vault: String?, filter: ItemFilter): Listing {
        val vaults = source.cachedVaults()
        val names = vaults.associate { it.reference to it.name }
        val rows = if (vault != null) {
            when (filter) {
                ItemFilter.Active -> source.items(vault).filter { !it.archived && !it.trashed }
                ItemFilter.Favourites -> source.items(vault).filter { it.favorite && !it.archived && !it.trashed }
                ItemFilter.Archived -> source.archivedItems(vault)
                ItemFilter.Trash -> source.trashedItems(vault)
            }.let { items ->
                val sites = sites(vault, filter)
                items.map { it.row(vault, vaultName = null).copy(site = sites[it.itemId]) }
            }
        } else {
            when (filter) {
                ItemFilter.Active -> source.searchIndex().filter { !it.archived && !it.trashed }.map { it.row(names) }
                ItemFilter.Favourites -> source.searchIndex()
                    .filter { it.favorite && !it.archived && !it.trashed }
                    .map { it.row(names) }
                ItemFilter.Archived -> source.allArchivedItems().map { it.row() }
                ItemFilter.Trash -> source.allTrashedItems().map { it.row() }
            }
        }
        val summary = vault?.let { reference -> vaults.firstOrNull { it.reference == reference } }
        return Listing(
            title = if (vault == null) ALL_ITEMS_TITLE else summary?.name ?: "Vault",
            canAddItems = summary != null && summary.role != "reader",
            rows = rows.sortedBy { it.name.lowercase(Locale.ROOT) },
        )
    }

    /** The site of each of [vault]'s items. The index leaves out Trash, whose rows show none. */
    private suspend fun sites(vault: String, filter: ItemFilter): Map<String, String> {
        if (filter == ItemFilter.Trash) return emptyMap()
        return try {
            source.searchIndex().filter { it.vault == vault }
                .mapNotNull { item -> siteName(item.urls)?.let { item.itemId to it } }
                .toMap()
        } catch (e: DernFailure.Locked) {
            throw e
        } catch (_: DernFailure) {
            // The site only helps to tell rows apart: the list is complete without it.
            emptyMap()
        }
    }

    private fun fail(failure: DernFailure) {
        if (!locked) effects.trySend(VaultsEffect.Failure(failure))
    }

    private fun drop() {
        locked = true
        loading?.cancel()
        mutableState.value = VaultItemsUiState(mutableState.value.vault, rows = emptyList(), loading = false)
    }

    companion object {
        /** Builds the list ViewModel for [vault] over [dependencies]. */
        fun factory(dependencies: VaultsDependencies, vault: String?): ViewModelProvider.Factory = viewModelFactory {
            initializer { VaultItemsViewModel(dependencies, vault) }
        }
    }
}

private fun ItemSummary.row(vault: String, vaultName: String?) = ItemRow(
    vault = vault,
    vaultName = vaultName,
    itemId = itemId,
    name = name,
    kind = kind,
    favorite = favorite,
    trashed = trashed,
    needsRotation = needsRotation,
    deletedAt = deletedAt?.toLong(),
    username = username,
)

private fun VaultItemSummary.row() = item.row(vault, vaultName)

private fun SearchItemSummary.row(names: Map<String, String>) = ItemRow(
    vault = vault,
    vaultName = names[vault],
    itemId = itemId,
    name = name,
    kind = kind,
    favorite = favorite,
    trashed = trashed,
    needsRotation = false,
    deletedAt = null,
    site = siteName(urls),
    username = username,
)

package academy.rawkode.dern.feature.vaults

import academy.rawkode.dern.core.ItemSummary
import academy.rawkode.dern.data.DernFailure
import academy.rawkode.dern.ui.navigation.ItemShelf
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

/**
 * One row of an item list: identifiers and what the row shows, never a
 * secret value.
 *
 * @property vaultName the vault's name, shown when the list spans vaults.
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
    val username: String? = null,
)

/**
 * The items put away on [shelf].
 *
 * @property vault the vault listed, or `null` for every vault.
 * @property vaultName the vault's name, once known.
 * @property rows the items, by name.
 * @property purgeCandidate the Trash item waiting for the user to confirm its permanent deletion.
 */
data class VaultItemsUiState(
    val vault: String?,
    val shelf: ItemShelf,
    val vaultName: String? = null,
    val rows: List<ItemRow> = emptyList(),
    val loading: Boolean = true,
    val purgeCandidate: ItemRow? = null,
    val busy: Boolean = false,
)

/**
 * One vault's archived items or its Trash, or every vault's. Trash rows
 * restore, or delete permanently once the user confirms.
 *
 * Session-scoped like the home; it also drops its rows on the first lock
 * epoch change and ignores answers that arrive after a lock.
 */
class VaultItemsViewModel(
    private val dependencies: VaultsDependencies,
    vault: String?,
    shelf: ItemShelf,
) : ViewModel() {
    private val source = dependencies.source
    private val lockEpoch = dependencies.lockEpoch
    private val openedEpoch = lockEpoch.value
    private val mutableState = MutableStateFlow(VaultItemsUiState(vault, shelf))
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

    /** Reads the list again: when shown, and after a change. */
    fun reload() {
        if (locked) return
        loading?.cancel()
        loading = viewModelScope.launch {
            val listed = guarded(lockEpoch, ::fail) { read(mutableState.value.vault, mutableState.value.shelf) }
            if (locked || listed == null) return@launch
            mutableState.update { current ->
                val listing = listed.getOrNull()
                current.copy(
                    vaultName = listing?.vaultName ?: current.vaultName,
                    rows = listing?.rows ?: current.rows,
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

    private class Listing(val vaultName: String?, val rows: List<ItemRow>)

    private suspend fun read(vault: String?, shelf: ItemShelf): Listing {
        val rows = if (vault == null) {
            when (shelf) {
                ItemShelf.Archived -> source.allArchivedItems()
                ItemShelf.Trash -> source.allTrashedItems()
            }.map { it.item.row(it.vault, it.vaultName) }
        } else {
            when (shelf) {
                ItemShelf.Archived -> source.archivedItems(vault)
                ItemShelf.Trash -> source.trashedItems(vault)
            }.map { it.row(vault, vaultName = null) }
        }
        return Listing(
            vaultName = vault?.let { source.cachedVaults().firstOrNull { summary -> summary.reference == it }?.name },
            rows = rows.sortedBy { it.name.lowercase(Locale.ROOT) },
        )
    }

    private fun fail(failure: DernFailure) {
        if (!locked) effects.trySend(VaultsEffect.Failure(failure))
    }

    private fun drop() {
        locked = true
        loading?.cancel()
        mutableState.value = mutableState.value.let { VaultItemsUiState(it.vault, it.shelf, loading = false) }
    }

    companion object {
        /** Builds the list ViewModel for [shelf] of [vault] over [dependencies]. */
        fun factory(dependencies: VaultsDependencies, vault: String?, shelf: ItemShelf): ViewModelProvider.Factory =
            viewModelFactory { initializer { VaultItemsViewModel(dependencies, vault, shelf) } }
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

package academy.rawkode.dern.feature.vaults

import academy.rawkode.dern.data.DernFailure
import academy.rawkode.dern.ui.components.EmptyState
import academy.rawkode.dern.ui.components.GroupGap
import academy.rawkode.dern.ui.components.ScreenBar
import academy.rawkode.dern.ui.components.SectionHeader
import academy.rawkode.dern.ui.components.groupShape
import academy.rawkode.dern.ui.icons.DernIcons
import academy.rawkode.dern.ui.icons.monogram
import academy.rawkode.dern.ui.window.ConfirmDialog
import academy.rawkode.dern.ui.window.LocalSnackbarHostState
import androidx.compose.foundation.horizontalScroll
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.lazy.itemsIndexed
import androidx.compose.foundation.rememberScrollState
import androidx.compose.material3.ExtendedFloatingActionButton
import androidx.compose.material3.FilterChip
import androidx.compose.material3.FilterChipDefaults
import androidx.compose.material3.Icon
import androidx.compose.material3.LinearProgressIndicator
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.collectAsState
import androidx.compose.runtime.getValue
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberUpdatedState
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.Shape
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.unit.dp
import androidx.lifecycle.viewmodel.compose.viewModel
import kotlinx.coroutines.flow.Flow
import kotlinx.coroutines.launch

/** Texts and tags of the item lists, shared with the tests. */
object VaultItemsTexts {
    const val NEW_ITEM = "New item"
    const val RESTORE = "Restore"
    const val DELETE_PERMANENTLY = "Delete permanently"
    const val PURGE_TITLE = "Delete permanently?"
    const val EMPTY = "No items here."
    const val LIST_TAG = "vault-items-list"

    /** The confirmation's text for [name]. */
    fun purgeMessage(name: String) =
        "“$name” will be deleted from every device. This cannot be undone."
}

/**
 * The item list of [vault], or of every vault when `null`: a screen of its
 * own on phones, the list pane beside the home on wide screens.
 */
@Composable
fun VaultItemsRoute(
    vault: String?,
    dependencies: VaultsDependencies,
    navigator: VaultsNavigator,
    modifier: Modifier = Modifier,
    viewModelKey: String? = null,
) {
    val viewModel: VaultItemsViewModel = viewModel(
        key = viewModelKey,
        factory = VaultItemsViewModel.factory(dependencies, vault),
    )
    val state by viewModel.state.collectAsState()
    LaunchedEffect(viewModel, vault) {
        if (viewModel.state.value.vault == vault) viewModel.reload() else viewModel.show(vault)
    }
    VaultsEffects(viewModel.effect, navigator, onShowVault = {})
    VaultItemsScreen(
        state = state,
        modifier = modifier,
        onFilter = viewModel::setFilter,
        onOpen = { row -> navigator.openItem(row.vault, row.itemId) },
        onNewItem = { state.vault?.let(navigator::newItem) },
        onRestore = viewModel::restore,
        onRequestPurge = viewModel::requestPurge,
        onConfirmPurge = viewModel::confirmPurge,
        onDismissPurge = viewModel::dismissPurge,
        websiteIcon = dependencies.websiteIcon,
    )
}

/** The item list for [state]. Trash rows restore, or delete permanently after a confirmation. */
@Composable
fun VaultItemsScreen(
    state: VaultItemsUiState,
    onFilter: (ItemFilter) -> Unit,
    onOpen: (ItemRow) -> Unit,
    onNewItem: () -> Unit,
    onRestore: (ItemRow) -> Unit,
    onRequestPurge: (ItemRow) -> Unit,
    onConfirmPurge: () -> Unit,
    onDismissPurge: () -> Unit,
    modifier: Modifier = Modifier,
    websiteIcon: WebsiteIconLoader? = null,
) {
    Box(modifier.fillMaxSize()) {
        Column(Modifier.fillMaxSize()) {
            ScreenBar(state.title)
            Row(
                modifier = Modifier.horizontalScroll(rememberScrollState()).padding(horizontal = 16.dp),
                horizontalArrangement = Arrangement.spacedBy(8.dp),
            ) {
                ItemFilter.entries.forEach { filter ->
                    FilterChip(
                        selected = state.filter == filter,
                        onClick = { onFilter(filter) },
                        label = { Text(filter.label) },
                        // One icon at a time, so every filter fits a phone's width.
                        leadingIcon = if (state.filter == filter) {
                            {
                                Icon(
                                    filter.icon,
                                    contentDescription = null,
                                    modifier = Modifier.size(FilterChipDefaults.IconSize),
                                )
                            }
                        } else {
                            null
                        },
                    )
                }
            }
            Box(Modifier.fillMaxWidth().height(4.dp)) {
                if (state.loading || state.busy) LinearProgressIndicator(Modifier.fillMaxWidth())
            }
            if (!state.loading && state.rows.isEmpty()) {
                EmptyState(icon = state.filter.icon, title = VaultItemsTexts.EMPTY, text = state.filter.emptyText)
            }
            ItemList(state, onOpen, onRestore, onRequestPurge, websiteIcon)
        }
        if (state.vault != null && state.canAddItems) {
            ExtendedFloatingActionButton(
                onClick = onNewItem,
                icon = { Icon(DernIcons.Add, contentDescription = null) },
                text = { Text(VaultItemsTexts.NEW_ITEM) },
                modifier = Modifier.align(Alignment.BottomEnd).padding(16.dp),
            )
        }
    }
    state.purgeCandidate?.let { row ->
        ConfirmDialog(
            title = VaultItemsTexts.PURGE_TITLE,
            message = VaultItemsTexts.purgeMessage(row.name),
            confirmLabel = VaultItemsTexts.DELETE_PERMANENTLY,
            onConfirm = onConfirmPurge,
            onDismissRequest = onDismissPurge,
            destructive = true,
        )
    }
}

/** From this many rows, a list is split up by first letter. */
private const val LETTER_HEADERS_FROM = 12

@Composable
private fun ItemList(
    state: VaultItemsUiState,
    onOpen: (ItemRow) -> Unit,
    onRestore: (ItemRow) -> Unit,
    onRequestPurge: (ItemRow) -> Unit,
    websiteIcon: WebsiteIconLoader?,
) {
    val sections = remember(state.rows) {
        if (state.rows.size < LETTER_HEADERS_FROM) {
            listOf(null to state.rows)
        } else {
            state.rows.groupBy { row -> monogram(row.name).takeIf { it.first().isLetter() } ?: "#" }.toList()
        }
    }
    LazyColumn(
        modifier = Modifier.fillMaxSize().testTag(VaultItemsTexts.LIST_TAG),
        // Room for the New item button under the last row.
        contentPadding = PaddingValues(start = 16.dp, end = 16.dp, top = 8.dp, bottom = 96.dp),
        verticalArrangement = Arrangement.spacedBy(GroupGap),
    ) {
        for ((letter, rows) in sections) {
            if (letter != null) {
                item(key = "letter\u0000$letter") { SectionHeader(letter, Modifier.padding(top = 8.dp)) }
            }
            itemsIndexed(rows, key = { _, it -> "${it.vault}\u0000${it.itemId}" }) { index, row ->
                ItemRowView(row, groupShape(index, rows.size), state.busy, onOpen, onRestore, onRequestPurge, websiteIcon)
            }
        }
    }
}

@Composable
private fun ItemRowView(
    row: ItemRow,
    shape: Shape,
    busy: Boolean,
    onOpen: (ItemRow) -> Unit,
    onRestore: (ItemRow) -> Unit,
    onRequestPurge: (ItemRow) -> Unit,
    websiteIcon: WebsiteIconLoader?,
) {
    ItemListRow(
        vault = row.vault,
        itemId = row.itemId,
        name = row.name,
        kind = row.kind,
        subtitle = itemSubtitle(row.kind, row.site, row.vaultName, "Needs rotation".takeIf { row.needsRotation }),
        websiteIcon = websiteIcon,
        shape = shape,
        favorite = row.favorite && !row.trashed,
        onClick = if (row.trashed) null else ({ onOpen(row) }),
        below = if (row.trashed) {
            {
                Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                    TextButton(onClick = { onRestore(row) }, enabled = !busy) { Text(VaultItemsTexts.RESTORE) }
                    TextButton(onClick = { onRequestPurge(row) }, enabled = !busy) {
                        Text(VaultItemsTexts.DELETE_PERMANENTLY, color = MaterialTheme.colorScheme.error)
                    }
                }
            }
        } else {
            null
        },
    )
}

private val ItemFilter.icon: ImageVector
    get() = when (this) {
        ItemFilter.Active -> DernIcons.AllItems
        ItemFilter.Favourites -> DernIcons.Star
        ItemFilter.Archived -> DernIcons.Archive
        ItemFilter.Trash -> DernIcons.Delete
    }

private val ItemFilter.emptyText: String
    get() = when (this) {
        ItemFilter.Active -> "Items you add show up here."
        ItemFilter.Favourites -> "Star an item to find it here."
        ItemFilter.Archived -> "Archive an item to keep it without seeing it every day."
        ItemFilter.Trash -> "Items you delete wait here until you delete them for good."
    }

/**
 * Shows [effect]'s messages and failures in the shell's snackbar host and
 * acts on the rest. A [DernFailure.Locked] shows nothing: the root is
 * already leaving for the lock screen.
 */
@Composable
internal fun VaultsEffects(effect: Flow<VaultsEffect>, navigator: VaultsNavigator, onShowVault: (String) -> Unit) {
    val snackbars = LocalSnackbarHostState.current
    val currentNavigator by rememberUpdatedState(navigator)
    val currentOnShowVault by rememberUpdatedState(onShowVault)
    LaunchedEffect(effect, snackbars) {
        // A snackbar waits for the one before it; navigation does not.
        fun show(text: String) {
            if (snackbars != null) launch { snackbars.showSnackbar(text) }
        }
        effect.collect { event ->
            when (event) {
                is VaultsEffect.Message -> show(event.text)
                is VaultsEffect.ShowVault -> currentOnShowVault(event.reference)
                is VaultsEffect.Failure -> when (val failure = event.failure) {
                    is DernFailure.Locked -> Unit
                    is DernFailure.SessionExpired -> {
                        currentNavigator.onSessionExpired()
                        show(failure.userMessage)
                    }
                    else -> show(failure.userMessage)
                }
            }
        }
    }
}

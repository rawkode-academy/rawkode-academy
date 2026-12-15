package academy.rawkode.dern.feature.vaults

import academy.rawkode.dern.data.DernFailure
import academy.rawkode.dern.ui.icons.ItemIcon
import academy.rawkode.dern.ui.window.ConfirmDialog
import academy.rawkode.dern.ui.window.LocalSnackbarHostState
import androidx.compose.foundation.clickable
import androidx.compose.foundation.horizontalScroll
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.rememberScrollState
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.filled.Add
import androidx.compose.material.icons.filled.Star
import androidx.compose.material3.FilterChip
import androidx.compose.material3.Icon
import androidx.compose.material3.LinearProgressIndicator
import androidx.compose.material3.ListItem
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.collectAsState
import androidx.compose.runtime.getValue
import androidx.compose.runtime.rememberUpdatedState
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.ImageBitmap
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.text.style.TextOverflow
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
    websiteIcon: (suspend (vault: String, itemId: String) -> ImageBitmap?)? = null,
) {
    Column(modifier.fillMaxSize()) {
        Row(
            modifier = Modifier.fillMaxWidth().padding(start = 16.dp, end = 8.dp, top = 8.dp),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            Text(
                state.title,
                style = MaterialTheme.typography.titleLarge,
                maxLines = 1,
                overflow = TextOverflow.Ellipsis,
                modifier = Modifier.weight(1f),
            )
            if (state.vault != null && state.canAddItems) {
                TextButton(onClick = onNewItem) {
                    Icon(Icons.Filled.Add, contentDescription = null)
                    Text(VaultItemsTexts.NEW_ITEM)
                }
            }
        }
        Row(
            modifier = Modifier.horizontalScroll(rememberScrollState()).padding(horizontal = 16.dp),
            horizontalArrangement = Arrangement.spacedBy(8.dp),
        ) {
            ItemFilter.entries.forEach { filter ->
                FilterChip(
                    selected = state.filter == filter,
                    onClick = { onFilter(filter) },
                    label = { Text(filter.label) },
                )
            }
        }
        if (state.loading || state.busy) LinearProgressIndicator(Modifier.fillMaxWidth())
        if (!state.loading && state.rows.isEmpty()) {
            Text(
                VaultItemsTexts.EMPTY,
                style = MaterialTheme.typography.bodyMedium,
                modifier = Modifier.padding(16.dp),
            )
        }
        LazyColumn(Modifier.fillMaxSize().testTag(VaultItemsTexts.LIST_TAG)) {
            items(state.rows, key = { "${it.vault}\u0000${it.itemId}" }) { row ->
                ItemRowView(
                    row = row,
                    busy = state.busy,
                    onOpen = onOpen,
                    onRestore = onRestore,
                    onRequestPurge = onRequestPurge,
                    websiteIcon = websiteIcon,
                )
            }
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

@Composable
private fun ItemRowView(
    row: ItemRow,
    busy: Boolean,
    onOpen: (ItemRow) -> Unit,
    onRestore: (ItemRow) -> Unit,
    onRequestPurge: (ItemRow) -> Unit,
    websiteIcon: (suspend (vault: String, itemId: String) -> ImageBitmap?)?,
) {
    val details = listOfNotNull(
        row.kind.removePrefix("#"),
        row.vaultName,
        "Needs rotation".takeIf { row.needsRotation },
    ).joinToString(" · ")
    ListItem(
        modifier = if (row.trashed) Modifier else Modifier.clickable { onOpen(row) },
        leadingContent = {
            ItemIcon(
                title = row.name,
                iconKey = row.vault to row.itemId,
                loadIcon = websiteIcon?.let { load -> { load(row.vault, row.itemId) } },
            )
        },
        headlineContent = { Text(row.name, maxLines = 1, overflow = TextOverflow.Ellipsis) },
        supportingContent = {
            Column {
                Text(details, maxLines = 1, overflow = TextOverflow.Ellipsis)
                if (row.trashed) {
                    Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                        TextButton(onClick = { onRestore(row) }, enabled = !busy) { Text(VaultItemsTexts.RESTORE) }
                        TextButton(onClick = { onRequestPurge(row) }, enabled = !busy) {
                            Text(VaultItemsTexts.DELETE_PERMANENTLY, color = MaterialTheme.colorScheme.error)
                        }
                    }
                }
            }
        },
        trailingContent = if (row.favorite && !row.trashed) {
            { Icon(Icons.Filled.Star, contentDescription = "Favourite") }
        } else {
            null
        },
    )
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

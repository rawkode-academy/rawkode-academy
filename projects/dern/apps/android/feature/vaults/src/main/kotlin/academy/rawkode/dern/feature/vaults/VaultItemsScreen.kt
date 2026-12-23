package academy.rawkode.dern.feature.vaults

import academy.rawkode.dern.data.DernFailure
import academy.rawkode.dern.ui.components.EmptyState
import academy.rawkode.dern.ui.components.ScreenBar
import academy.rawkode.dern.ui.icons.DernIcons
import academy.rawkode.dern.ui.navigation.ItemShelf
import academy.rawkode.dern.ui.window.ConfirmDialog
import academy.rawkode.dern.ui.window.LocalSnackbarHostState
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.material3.LinearProgressIndicator
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.collectAsState
import androidx.compose.runtime.getValue
import androidx.compose.runtime.rememberUpdatedState
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.unit.dp
import androidx.lifecycle.viewmodel.compose.viewModel
import kotlinx.coroutines.flow.Flow
import kotlinx.coroutines.launch

/** Texts and tags of the archived items and Trash, shared with the tests. */
object VaultItemsTexts {
    const val RESTORE = "Restore"
    const val DELETE_PERMANENTLY = "Delete permanently"
    const val PURGE_TITLE = "Delete permanently?"
    const val EMPTY = "No items here."
    const val LIST_TAG = "vault-items-list"

    /** The confirmation's text for [name]. */
    fun purgeMessage(name: String) =
        "“$name” will be deleted from every device. This cannot be undone."
}

/** The archived items or the Trash of [vault], or of every vault when `null`. */
@Composable
fun VaultItemsRoute(
    vault: String?,
    shelf: ItemShelf,
    dependencies: VaultsDependencies,
    navigator: VaultsNavigator,
) {
    val viewModel: VaultItemsViewModel = viewModel(factory = VaultItemsViewModel.factory(dependencies, vault, shelf))
    val state by viewModel.state.collectAsState()
    LaunchedEffect(viewModel) { viewModel.reload() }
    VaultsEffects(viewModel.effect, navigator, onShowVault = {})
    VaultItemsScreen(
        state = state,
        onOpen = { row -> navigator.openItem(row.vault, row.itemId) },
        onRestore = viewModel::restore,
        onRequestPurge = viewModel::requestPurge,
        onConfirmPurge = viewModel::confirmPurge,
        onDismissPurge = viewModel::dismissPurge,
        websiteIcon = dependencies.websiteIcon,
    )
}

/** The items put away for [state]. Trash rows restore, or delete permanently after a confirmation. */
@Composable
fun VaultItemsScreen(
    state: VaultItemsUiState,
    onOpen: (ItemRow) -> Unit,
    onRestore: (ItemRow) -> Unit,
    onRequestPurge: (ItemRow) -> Unit,
    onConfirmPurge: () -> Unit,
    onDismissPurge: () -> Unit,
    websiteIcon: WebsiteIconLoader? = null,
) {
    Column(Modifier.fillMaxSize()) {
        ScreenBar(listOfNotNull(state.shelf.label, state.vaultName).joinToString(" in "))
        BusyBar(state.loading || state.busy)
        LazyColumn(
            modifier = Modifier.fillMaxSize().testTag(VaultItemsTexts.LIST_TAG),
            contentPadding = PaddingValues(bottom = 24.dp),
        ) {
            if (!state.loading && state.rows.isEmpty()) {
                item { EmptyState(icon = state.shelf.icon, title = VaultItemsTexts.EMPTY, text = state.shelf.emptyText) }
            }
            items(state.rows, key = { "${it.vault}\u0000${it.itemId}" }) { row ->
                ItemRowView(row, state.busy, onOpen, onRestore, onRequestPurge, websiteIcon)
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

/** A thin bar while something runs. Its space is always there, so nothing below it jumps. */
@Composable
internal fun BusyBar(busy: Boolean) {
    Box(Modifier.fillMaxWidth().height(4.dp)) {
        if (busy) LinearProgressIndicator(Modifier.fillMaxWidth())
    }
}

@Composable
private fun ItemRowView(
    row: ItemRow,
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
        subtitle = itemSubtitle(
            row.kind,
            row.username,
            null,
            row.vaultName,
            "Needs rotation".takeIf { row.needsRotation },
        ),
        websiteIcon = websiteIcon,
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

private val ItemShelf.icon: ImageVector
    get() = when (this) {
        ItemShelf.Archived -> DernIcons.Archive
        ItemShelf.Trash -> DernIcons.Delete
    }

private val ItemShelf.emptyText: String
    get() = when (this) {
        ItemShelf.Archived -> "Archive an item to keep it without seeing it every day."
        ItemShelf.Trash -> "Items you delete wait here until you delete them for good."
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

package academy.rawkode.dern.feature.vaults

import academy.rawkode.dern.core.SearchItemSummary
import academy.rawkode.dern.ui.icons.ItemIcon
import academy.rawkode.dern.ui.reauthentication.ReauthenticationDialog
import academy.rawkode.dern.ui.text.TechnicalTextField
import academy.rawkode.dern.ui.window.DernDropdownMenu
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.BoxWithConstraints
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxHeight
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.LazyListScope
import androidx.compose.foundation.lazy.items
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.filled.MoreVert
import androidx.compose.material3.DropdownMenuItem
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.LinearProgressIndicator
import androidx.compose.material3.ListItem
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.material3.VerticalDivider
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.collectAsState
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.ImageBitmap
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import androidx.lifecycle.viewmodel.compose.viewModel

/** Texts and tags of the vaults home, shared with the tests. */
object VaultsHomeTexts {
    const val SEARCH_LABEL = "Search items"
    const val VAULT_ACTIONS = "Vault actions"
    const val CREATE_VAULT = "Create vault"
    const val JOIN_VAULT = "Join shared vault"
    const val IMPORT = "Import from 1Password"
    const val LINK_CONTACT_CARD = "Link system contact card"
    const val SYNC_CONTACT_CARD = "Sync from system contact"
    const val FAVOURITES = "Pinned favourites"
    const val NO_FAVOURITES = "No pinned favourites yet"
    const val CONTACT_CARD = "My contact card"
    const val VAULTS = "Vaults"
    const val ALL_ITEMS = ALL_ITEMS_TITLE
    const val NO_VAULTS = "No vaults yet"
    const val NO_HITS = "No items match."
    const val CHECKING = "Showing saved vaults. Checking for changes…"
    const val SELECT_LIST = "Select a vault to see its items."
    const val SEARCH_RESULTS_TAG = "vaults-search-results"
    const val HOME_LIST_TAG = "vaults-home-list"
    const val LIST_PANE_TAG = "vaults-list-pane"

    /** The pending writes badge's description. */
    fun pending(count: Int) = "$count ${if (count == 1) "change" else "changes"} waiting to sync"

    /** A vault row's details. */
    fun vaultDetails(itemCount: UInt, role: String) = "$itemCount ${if (itemCount == 1u) "item" else "items"} · $role"
}

/** From this width the home shows the item list beside it (Material's expanded window class). */
val WIDE_LAYOUT_MIN_WIDTH: Dp = 840.dp

/**
 * The Vaults tab: favourites, the contact card, the vaults, the quick
 * search and the vault actions. On wide screens the selected vault's items
 * show beside it; on phones a vault opens its own list.
 */
@Composable
fun VaultsHomeRoute(dependencies: VaultsDependencies, navigator: VaultsNavigator) {
    val viewModel: VaultsHomeViewModel = viewModel(factory = VaultsHomeViewModel.factory(dependencies))
    val state by viewModel.state.collectAsState()
    LaunchedEffect(viewModel) { viewModel.onShown() }
    BoxWithConstraints(Modifier.fillMaxSize()) {
        val wide = maxWidth >= WIDE_LAYOUT_MIN_WIDTH
        val showList: (String?) -> Unit = { vault ->
            if (wide) viewModel.select(ListSelection(vault)) else navigator.openItems(vault)
        }
        VaultsEffects(viewModel.effect, navigator, onShowVault = showList)
        VaultsHomeScreen(
            state = state,
            wide = wide,
            actions = VaultsHomeActions(
                onQueryChange = viewModel::onQueryChange,
                onShowList = showList,
                onOpenItem = navigator::openItem,
                onCreateVault = viewModel::openCreateVault,
                onJoinVault = viewModel::openJoinVault,
                onImport = navigator::openImport,
                onSyncContactCard = viewModel::syncContactCard,
            ),
            websiteIcon = dependencies.websiteIcon,
            listPane = { selection ->
                VaultItemsRoute(
                    vault = selection.vault,
                    dependencies = dependencies,
                    navigator = navigator,
                    viewModelKey = LIST_PANE_KEY,
                )
            },
        )
        when (val dialog = state.dialog) {
            is VaultDialog.CreateVault -> CreateVaultDialog(
                busy = dialog.busy,
                onCreate = viewModel::createVault,
                onDismiss = viewModel::dismissDialog,
            )
            is VaultDialog.JoinVault -> when (val code = dialog.code) {
                null -> JoinVaultDialog(
                    reference = dialog.reference,
                    owner = dialog.owner,
                    busy = dialog.busy,
                    onCheckOwner = viewModel::checkOwner,
                    onConfirm = viewModel::confirmJoin,
                    onDismiss = viewModel::dismissDialog,
                    onCompareCode = viewModel::compareCodeInstead,
                )
                is OwnerCode.Reauthenticate -> ReauthenticationDialog(
                    title = VaultDialogTexts.CODE_TITLE,
                    message = VaultDialogTexts.CODE_REAUTH_TEXT,
                    passphraseRequired = code.passphraseRequired,
                    busy = dialog.busy,
                    onConfirm = viewModel::confirmOwnerWithCode,
                    onDismissRequest = viewModel::cancelOwnerCode,
                )
                OwnerCode.Running -> OwnerCodeDialog(
                    owner = dialog.owner?.did.orEmpty(),
                    approval = null,
                    onCancel = viewModel::cancelOwnerCode,
                )
                is OwnerCode.Compare -> OwnerCodeDialog(
                    owner = dialog.owner?.did.orEmpty(),
                    approval = code.approval,
                    onCancel = viewModel::cancelOwnerCode,
                )
            }
            null -> Unit
        }
    }
}

private const val LIST_PANE_KEY = "vaults-list-pane"

/** What the home's controls do. */
class VaultsHomeActions(
    val onQueryChange: (String) -> Unit,
    val onShowList: (vault: String?) -> Unit,
    val onOpenItem: (vault: String, itemId: String) -> Unit,
    val onCreateVault: () -> Unit,
    val onJoinVault: () -> Unit,
    val onImport: () -> Unit,
    val onSyncContactCard: () -> Unit,
)

/** The home for [state]; [listPane] draws the selected list beside it when [wide]. */
@Composable
fun VaultsHomeScreen(
    state: VaultsHomeUiState,
    wide: Boolean,
    actions: VaultsHomeActions,
    listPane: @Composable (ListSelection) -> Unit,
    websiteIcon: (suspend (vault: String, itemId: String) -> ImageBitmap?)? = null,
) {
    if (!wide) {
        HomeList(state, actions, websiteIcon, Modifier.fillMaxSize())
        return
    }
    Row(Modifier.fillMaxSize()) {
        HomeList(state, actions, websiteIcon, Modifier.width(HOME_PANE_WIDTH).fillMaxHeight())
        VerticalDivider()
        Box(Modifier.weight(1f).fillMaxHeight().testTag(VaultsHomeTexts.LIST_PANE_TAG)) {
            val selection = state.selection
            if (selection == null) {
                Text(
                    VaultsHomeTexts.SELECT_LIST,
                    style = MaterialTheme.typography.bodyMedium,
                    modifier = Modifier.align(Alignment.Center).padding(24.dp),
                )
            } else {
                listPane(selection)
            }
        }
    }
}

private val HOME_PANE_WIDTH = 360.dp

@Composable
private fun HomeList(
    state: VaultsHomeUiState,
    actions: VaultsHomeActions,
    websiteIcon: (suspend (vault: String, itemId: String) -> ImageBitmap?)?,
    modifier: Modifier,
) {
    Column(modifier) {
        Toolbar(state, actions)
        if (state.busy || !state.loaded) LinearProgressIndicator(Modifier.fillMaxWidth())
        if (state.loaded && !state.verified) {
            Text(
                VaultsHomeTexts.CHECKING,
                style = MaterialTheme.typography.bodySmall,
                modifier = Modifier.padding(horizontal = 16.dp, vertical = 4.dp),
            )
        }
        TechnicalTextField(
            value = state.query,
            onValueChange = actions.onQueryChange,
            label = VaultsHomeTexts.SEARCH_LABEL,
            noLearning = true,
            modifier = Modifier.fillMaxWidth().padding(horizontal = 16.dp, vertical = 4.dp),
        )
        if (state.query.isNotBlank()) {
            LazyColumn(Modifier.fillMaxSize().testTag(VaultsHomeTexts.SEARCH_RESULTS_TAG)) {
                if (state.hits.isEmpty()) item { Text(VaultsHomeTexts.NO_HITS, Modifier.padding(16.dp)) }
                items(state.hits, key = { "${it.vault}\u0000${it.itemId}" }) { item ->
                    SearchItemRow(item, websiteIcon, actions.onOpenItem)
                }
            }
        } else {
            LazyColumn(Modifier.fillMaxSize().testTag(VaultsHomeTexts.HOME_LIST_TAG)) {
                homeSections(state, actions, websiteIcon)
            }
        }
    }
}

@Composable
private fun Toolbar(state: VaultsHomeUiState, actions: VaultsHomeActions) {
    var menuOpen by remember { mutableStateOf(false) }
    Row(
        modifier = Modifier.fillMaxWidth().padding(start = 16.dp, end = 4.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        // The shell's app bar names the tab and holds "Sync N" and Refresh.
        Spacer(Modifier.weight(1f))
        Box {
            IconButton(onClick = { menuOpen = true }) {
                Icon(Icons.Filled.MoreVert, contentDescription = VaultsHomeTexts.VAULT_ACTIONS)
            }
            DernDropdownMenu(expanded = menuOpen, onDismissRequest = { menuOpen = false }) {
                fun choose(action: () -> Unit) {
                    menuOpen = false
                    action()
                }
                DropdownMenuItem(
                    text = { Text(VaultsHomeTexts.CREATE_VAULT) },
                    onClick = { choose(actions.onCreateVault) },
                )
                DropdownMenuItem(text = { Text(VaultsHomeTexts.JOIN_VAULT) }, onClick = { choose(actions.onJoinVault) })
                DropdownMenuItem(text = { Text(VaultsHomeTexts.IMPORT) }, onClick = { choose(actions.onImport) })
                DropdownMenuItem(
                    text = {
                        Text(
                            if (state.contactCard == null) {
                                VaultsHomeTexts.LINK_CONTACT_CARD
                            } else {
                                VaultsHomeTexts.SYNC_CONTACT_CARD
                            },
                        )
                    },
                    onClick = { choose(actions.onSyncContactCard) },
                )
            }
        }
    }
    if (state.pendingWrites > 0) {
        Text(
            VaultsHomeTexts.pending(state.pendingWrites),
            style = MaterialTheme.typography.bodySmall,
            modifier = Modifier.padding(horizontal = 16.dp),
        )
    }
}

private fun LazyListScope.homeSections(
    state: VaultsHomeUiState,
    actions: VaultsHomeActions,
    websiteIcon: (suspend (vault: String, itemId: String) -> ImageBitmap?)?,
) {
    item { SectionTitle(VaultsHomeTexts.FAVOURITES) }
    if (state.favourites.isEmpty()) {
        item {
            ListItem(
                headlineContent = { Text(VaultsHomeTexts.NO_FAVOURITES) },
                supportingContent = { Text("Star any item to keep it pinned here.") },
            )
        }
    }
    items(state.favourites, key = { "favourite\u0000${it.vault}\u0000${it.itemId}" }) { item ->
        SearchItemRow(item, websiteIcon, actions.onOpenItem)
    }

    item { SectionTitle(VaultsHomeTexts.CONTACT_CARD) }
    item {
        val card = state.contactCard
        if (card == null) {
            ListItem(
                modifier = Modifier.clickable(onClick = actions.onSyncContactCard),
                headlineContent = { Text(VaultsHomeTexts.LINK_CONTACT_CARD) },
                supportingContent = { Text("Save your identity card from the device's contacts.") },
            )
        } else {
            ListItem(
                modifier = Modifier.clickable { actions.onOpenItem(card.vault, card.itemId) },
                leadingContent = {
                    ItemIcon(
                        title = card.name,
                        iconKey = card.vault to card.itemId,
                        loadIcon = websiteIcon?.let { load -> { load(card.vault, card.itemId) } },
                    )
                },
                headlineContent = { Text(card.name, maxLines = 1, overflow = TextOverflow.Ellipsis) },
                supportingContent = {
                    Text(
                        state.contactCardLinkedName?.let { "Linked to $it" } ?: "Default contact card",
                        maxLines = 1,
                        overflow = TextOverflow.Ellipsis,
                    )
                },
                trailingContent = {
                    TextButton(onClick = actions.onSyncContactCard, enabled = !state.busy) {
                        Text(VaultsHomeTexts.SYNC_CONTACT_CARD)
                    }
                },
            )
        }
    }

    item { SectionTitle(VaultsHomeTexts.VAULTS) }
    item {
        ListItem(
            modifier = Modifier.clickable { actions.onShowList(null) },
            headlineContent = { Text(VaultsHomeTexts.ALL_ITEMS) },
            supportingContent = {
                Text("${state.activeItemCount} active across ${state.vaults.size} ${if (state.vaults.size == 1) "vault" else "vaults"}")
            },
        )
    }
    if (state.loaded && state.vaults.isEmpty()) {
        item {
            ListItem(
                modifier = Modifier.clickable(onClick = actions.onCreateVault),
                headlineContent = { Text(VaultsHomeTexts.NO_VAULTS) },
                supportingContent = { Text("Tap to create your first vault.") },
            )
        }
    }
    items(state.vaults, key = { "vault\u0000${it.reference}" }) { vault ->
        ListItem(
            modifier = Modifier.clickable { actions.onShowList(vault.reference) },
            headlineContent = { Text(vault.name, maxLines = 1, overflow = TextOverflow.Ellipsis) },
            supportingContent = { Text(VaultsHomeTexts.vaultDetails(vault.itemCount, vault.role)) },
        )
    }

    item { SectionTitle("Quick actions") }
    item {
        ListItem(
            modifier = Modifier.clickable(onClick = actions.onImport),
            headlineContent = { Text(VaultsHomeTexts.IMPORT) },
            supportingContent = { Text("Bring vaults, passkeys and logins from .1pux or .csv") },
        )
    }
    item {
        ListItem(
            modifier = Modifier.clickable(onClick = actions.onCreateVault),
            headlineContent = { Text(VaultsHomeTexts.CREATE_VAULT) },
        )
    }
    item {
        ListItem(
            modifier = Modifier.clickable(onClick = actions.onJoinVault),
            headlineContent = { Text(VaultsHomeTexts.JOIN_VAULT) },
        )
        HorizontalDivider()
    }
}

@Composable
private fun SectionTitle(text: String) {
    Text(
        text,
        style = MaterialTheme.typography.titleSmall,
        color = MaterialTheme.colorScheme.primary,
        modifier = Modifier.padding(start = 16.dp, end = 16.dp, top = 16.dp, bottom = 4.dp),
    )
}

@Composable
private fun SearchItemRow(
    item: SearchItemSummary,
    websiteIcon: (suspend (vault: String, itemId: String) -> ImageBitmap?)?,
    onOpenItem: (vault: String, itemId: String) -> Unit,
) {
    ListItem(
        modifier = Modifier.clickable { onOpenItem(item.vault, item.itemId) },
        leadingContent = {
            ItemIcon(
                title = item.name,
                iconKey = item.vault to item.itemId,
                loadIcon = websiteIcon?.let { load -> { load(item.vault, item.itemId) } },
            )
        },
        headlineContent = { Text(item.name, maxLines = 1, overflow = TextOverflow.Ellipsis) },
        supportingContent = {
            val details = listOfNotNull(item.kind.removePrefix("#"), "Archived".takeIf { item.archived })
            Text(details.joinToString(" · "), maxLines = 1, overflow = TextOverflow.Ellipsis)
        },
    )
}

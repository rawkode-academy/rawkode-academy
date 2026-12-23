package academy.rawkode.dern.feature.vaults

import academy.rawkode.dern.core.SearchItemSummary
import academy.rawkode.dern.ui.components.DernRow
import academy.rawkode.dern.ui.components.EmptyState
import academy.rawkode.dern.ui.components.GroupGap
import academy.rawkode.dern.ui.components.LocalShellBars
import academy.rawkode.dern.ui.components.RowChevron
import academy.rawkode.dern.ui.components.RowIcon
import academy.rawkode.dern.ui.components.ScreenBar
import academy.rawkode.dern.ui.components.SectionHeader
import academy.rawkode.dern.ui.components.groupShape
import academy.rawkode.dern.ui.icons.DernIcons
import academy.rawkode.dern.ui.reauthentication.ReauthenticationDialog
import academy.rawkode.dern.ui.text.DernSearchField
import academy.rawkode.dern.ui.window.DernDropdownMenu
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.BoxWithConstraints
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxHeight
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.LazyListScope
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.lazy.itemsIndexed
import androidx.compose.material3.Button
import androidx.compose.material3.DropdownMenuItem
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.LinearProgressIndicator
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.material3.VerticalDivider
import androidx.compose.runtime.Composable
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.collectAsState
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberUpdatedState
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.Shape
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import androidx.lifecycle.viewmodel.compose.viewModel

/** Texts and tags of the vaults home, shared with the tests. */
object VaultsHomeTexts {
    const val SEARCH_LABEL = "Search items"
    const val VAULT_ACTIONS = "Vault actions"
    const val CREATE_VAULT = "Create vault"
    const val JOIN_VAULT = "Join shared vault"
    const val IMPORT = "Import items"
    const val LINK_CONTACT_CARD = "Link a contact card"
    const val SYNC_CONTACT_CARD = "Update from contacts"
    const val FAVOURITES = "Favourites"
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

    /** A vault row's details: the role only where it limits what this account can do. */
    fun vaultDetails(itemCount: UInt, role: String): String {
        val count = "$itemCount ${if (itemCount == 1u) "item" else "items"}"
        return if (role == OWNER_ROLE) count else "$count · $role"
    }

    private const val OWNER_ROLE = "owner"
}

/** From this width the home shows the item list beside it (Material's expanded window class). */
val WIDE_LAYOUT_MIN_WIDTH: Dp = 840.dp

/**
 * The Vaults tab: the quick search, favourites, the vaults, the contact
 * card and, in the app bar, the vault actions. On wide screens the selected vault's items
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
                // The home names the app bar: the pane beside it draws its own header.
                CompositionLocalProvider(LocalShellBars provides null) {
                    VaultItemsRoute(
                        vault = selection.vault,
                        dependencies = dependencies,
                        navigator = navigator,
                        viewModelKey = LIST_PANE_KEY,
                    )
                }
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
    websiteIcon: WebsiteIconLoader? = null,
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
                EmptyState(
                    icon = DernIcons.AllItems,
                    title = VaultsHomeTexts.SELECT_LIST,
                    modifier = Modifier.align(Alignment.Center),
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
    websiteIcon: WebsiteIconLoader?,
    modifier: Modifier,
) {
    val current by rememberUpdatedState(state)
    val currentActions by rememberUpdatedState(actions)
    Column(modifier) {
        ScreenBar(VaultsHomeTexts.VAULTS) { VaultActionsMenu(current, currentActions) }
        // The space is always there, so the list does not jump when the bar goes.
        Box(Modifier.fillMaxWidth().height(4.dp)) {
            if (state.busy || !state.loaded || !state.verified) LinearProgressIndicator(Modifier.fillMaxWidth())
        }
        DernSearchField(
            value = state.query,
            onValueChange = actions.onQueryChange,
            label = VaultsHomeTexts.SEARCH_LABEL,
            modifier = Modifier.fillMaxWidth().padding(horizontal = 16.dp, vertical = 8.dp),
        )
        val notices = listOfNotNull(
            VaultsHomeTexts.CHECKING.takeIf { state.loaded && !state.verified },
            VaultsHomeTexts.pending(state.pendingWrites).takeIf { state.pendingWrites > 0 },
        )
        for (notice in notices) {
            Text(
                notice,
                style = MaterialTheme.typography.bodySmall,
                color = MaterialTheme.colorScheme.onSurfaceVariant,
                modifier = Modifier.padding(horizontal = 20.dp, vertical = 2.dp),
            )
        }
        if (state.query.isNotBlank()) {
            SearchResults(state, actions, websiteIcon)
        } else {
            LazyColumn(
                modifier = Modifier.fillMaxSize().testTag(VaultsHomeTexts.HOME_LIST_TAG),
                contentPadding = PaddingValues(start = 16.dp, end = 16.dp, top = 8.dp, bottom = 24.dp),
                verticalArrangement = Arrangement.spacedBy(GroupGap),
            ) {
                homeSections(state, actions, websiteIcon)
            }
        }
    }
}

@Composable
private fun SearchResults(state: VaultsHomeUiState, actions: VaultsHomeActions, websiteIcon: WebsiteIconLoader?) {
    LazyColumn(
        modifier = Modifier.fillMaxSize().testTag(VaultsHomeTexts.SEARCH_RESULTS_TAG),
        contentPadding = PaddingValues(start = 16.dp, end = 16.dp, top = 8.dp, bottom = 24.dp),
        verticalArrangement = Arrangement.spacedBy(GroupGap),
    ) {
        if (state.hits.isEmpty()) {
            item { EmptyState(icon = DernIcons.Search, title = VaultsHomeTexts.NO_HITS) }
        }
        itemsIndexed(state.hits, key = { _, it -> "${it.vault}\u0000${it.itemId}" }) { index, item ->
            SearchItemRow(item, groupShape(index, state.hits.size), websiteIcon, actions.onOpenItem)
        }
    }
}

@Composable
private fun VaultActionsMenu(state: VaultsHomeUiState, actions: VaultsHomeActions) {
    var menuOpen by remember { mutableStateOf(false) }
    Box {
        IconButton(onClick = { menuOpen = true }) {
            Icon(DernIcons.Add, contentDescription = VaultsHomeTexts.VAULT_ACTIONS)
        }
        DernDropdownMenu(expanded = menuOpen, onDismissRequest = { menuOpen = false }) {
            @Composable
            fun Choice(label: String, icon: ImageVector, action: () -> Unit) {
                DropdownMenuItem(
                    text = { Text(label) },
                    leadingIcon = { Icon(icon, contentDescription = null) },
                    onClick = {
                        menuOpen = false
                        action()
                    },
                )
            }
            Choice(VaultsHomeTexts.CREATE_VAULT, DernIcons.Folder, actions.onCreateVault)
            Choice(VaultsHomeTexts.JOIN_VAULT, DernIcons.Group, actions.onJoinVault)
            Choice(VaultsHomeTexts.IMPORT, DernIcons.Download, actions.onImport)
            Choice(
                if (state.contactCard == null) VaultsHomeTexts.LINK_CONTACT_CARD else VaultsHomeTexts.SYNC_CONTACT_CARD,
                DernIcons.Contacts,
                actions.onSyncContactCard,
            )
        }
    }
}

private fun LazyListScope.homeSections(
    state: VaultsHomeUiState,
    actions: VaultsHomeActions,
    websiteIcon: WebsiteIconLoader?,
) {
    val card = state.contactCard
    // The contact card is a favourite too, and has a place of its own below.
    val favourites = state.favourites.filterNot { it.vault == card?.vault && it.itemId == card.itemId }
    if (favourites.isNotEmpty()) {
        item { SectionHeader(VaultsHomeTexts.FAVOURITES) }
        itemsIndexed(favourites, key = { _, it -> "favourite\u0000${it.vault}\u0000${it.itemId}" }) { index, item ->
            SearchItemRow(item, groupShape(index, favourites.size), websiteIcon, actions.onOpenItem)
        }
        item { Spacer(Modifier.height(SECTION_GAP)) }
    }

    if (state.loaded && state.vaults.isEmpty()) {
        item { NoVaults(actions) }
    } else {
        val rows = state.vaults.size + 1
        item { SectionHeader(VaultsHomeTexts.VAULTS) }
        item {
            DernRow(
                title = VaultsHomeTexts.ALL_ITEMS,
                subtitle = "${state.activeItemCount} ${if (state.activeItemCount == 1) "item" else "items"}",
                shape = groupShape(0, rows),
                onClick = { actions.onShowList(null) },
                leading = { RowIcon(DernIcons.AllItems) },
                trailing = { RowChevron() },
            )
        }
        itemsIndexed(state.vaults, key = { _, it -> "vault\u0000${it.reference}" }) { index, vault ->
            DernRow(
                title = vault.name,
                subtitle = VaultsHomeTexts.vaultDetails(vault.itemCount, vault.role),
                shape = groupShape(index + 1, rows),
                onClick = { actions.onShowList(vault.reference) },
                leading = { RowIcon(DernIcons.Folder) },
                trailing = { RowChevron() },
            )
        }
    }
    item { Spacer(Modifier.height(SECTION_GAP)) }

    item { SectionHeader(VaultsHomeTexts.CONTACT_CARD) }
    item {
        if (card == null) {
            DernRow(
                title = VaultsHomeTexts.LINK_CONTACT_CARD,
                subtitle = "Fill forms with your details from this device's contacts",
                shape = groupShape(0, 1),
                onClick = actions.onSyncContactCard,
                leading = { RowIcon(DernIcons.Contacts) },
            )
        } else {
            ItemListRow(
                vault = card.vault,
                itemId = card.itemId,
                name = card.name,
                kind = card.kind,
                subtitle = state.contactCardLinkedName?.let { "Linked to $it" } ?: "Used to fill forms",
                websiteIcon = websiteIcon,
                onClick = { actions.onOpenItem(card.vault, card.itemId) },
                action = {
                    IconButton(onClick = actions.onSyncContactCard, enabled = !state.busy) {
                        Icon(DernIcons.Sync, contentDescription = VaultsHomeTexts.SYNC_CONTACT_CARD)
                    }
                },
            )
        }
    }
}

private val SECTION_GAP = 14.dp

@Composable
private fun NoVaults(actions: VaultsHomeActions) {
    EmptyState(
        icon = DernIcons.Lock,
        title = VaultsHomeTexts.NO_VAULTS,
        text = "Create one to start saving logins, cards and notes, or bring them from another password manager.",
    ) {
        Button(onClick = actions.onCreateVault) { Text(VaultsHomeTexts.CREATE_VAULT) }
        TextButton(onClick = actions.onImport) { Text(VaultsHomeTexts.IMPORT) }
        TextButton(onClick = actions.onJoinVault) { Text(VaultsHomeTexts.JOIN_VAULT) }
    }
}

@Composable
private fun SearchItemRow(
    item: SearchItemSummary,
    shape: Shape,
    websiteIcon: WebsiteIconLoader?,
    onOpenItem: (vault: String, itemId: String) -> Unit,
) {
    ItemListRow(
        vault = item.vault,
        itemId = item.itemId,
        name = item.name,
        kind = item.kind,
        subtitle = itemSubtitle(item.kind, siteName(item.urls), "Archived".takeIf { item.archived }),
        websiteIcon = websiteIcon,
        shape = shape,
        onClick = { onOpenItem(item.vault, item.itemId) },
    )
}

package academy.rawkode.dern.feature.vaults

import academy.rawkode.dern.core.SearchItemSummary
import academy.rawkode.dern.ui.components.DernChip
import academy.rawkode.dern.ui.components.DernRow
import academy.rawkode.dern.ui.components.EmptyState
import academy.rawkode.dern.ui.components.LocalShellCommands
import academy.rawkode.dern.ui.components.RowChevron
import academy.rawkode.dern.ui.components.RowIcon
import academy.rawkode.dern.ui.components.ScreenBar
import academy.rawkode.dern.ui.components.ScreenTitle
import academy.rawkode.dern.ui.components.SectionHeader
import academy.rawkode.dern.ui.icons.DernIcons
import academy.rawkode.dern.ui.icons.ItemIcon
import academy.rawkode.dern.ui.icons.itemKindFilterLabel
import academy.rawkode.dern.ui.icons.itemKindIcon
import academy.rawkode.dern.ui.icons.itemKindLabel
import academy.rawkode.dern.ui.navigation.ItemShelf
import academy.rawkode.dern.ui.reauthentication.ReauthenticationDialog
import academy.rawkode.dern.ui.text.DernSearchField
import academy.rawkode.dern.ui.theme.DernRadius
import academy.rawkode.dern.ui.theme.LocalDernMetrics
import academy.rawkode.dern.ui.window.DernDropdownMenu
import academy.rawkode.dern.ui.window.MenuChoice
import androidx.activity.compose.BackHandler
import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.BoxWithConstraints
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ColumnScope
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.RowScope
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxHeight
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.LazyRow
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.Button
import androidx.compose.material3.DropdownMenuItem
import androidx.compose.material3.FilledTonalButton
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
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
import androidx.compose.runtime.rememberUpdatedState
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import androidx.lifecycle.viewmodel.compose.viewModel

/** Texts and tags of the vaults home, shared with the tests. */
object VaultsHomeTexts {
    const val CHOOSE_VAULT = "Choose a vault"
    const val FILTER = "Filter items"
    const val VAULT_ACTIONS = "Vault actions"
    const val CREATE_VAULT = "Create vault"
    const val JOIN_VAULT = "Join shared vault"
    const val IMPORT = "Import items"
    const val LINK_CONTACT_CARD = "Link a contact card"
    const val SYNC_CONTACT_CARD = "Update my card from contacts"
    const val REFRESH = "Check for changes"
    const val LOCK = "Lock Dern"
    const val ALL_VAULTS = "All vaults"
    const val ALL_ITEMS = "All items"
    const val ANY_TYPE = "Any type"
    const val NEW_ITEM = "Add item"
    const val OTHER_MATCHES = "Other matches"
    const val NO_VAULTS = "No vaults yet"
    const val NO_ITEMS = "Nothing here yet"
    const val NO_HITS = "No items match."
    const val CHECKING = "Showing saved vaults. Checking for changes…"
    const val UNCHECKED = "Showing saved vaults. Dern could not check for changes."
    const val SEARCH_RESULTS_TAG = "vaults-search-results"
    const val HOME_LIST_TAG = "vaults-home-list"
    const val VAULT_PANE_TAG = "vaults-vault-pane"

    /** The search button's text over [count] items. */
    fun search(count: Int) = "Search ${items(count)}"

    /** The pending writes line. */
    fun pending(count: Int) = "$count ${if (count == 1) "change" else "changes"} waiting to sync"

    /** The copy button's description: what it copies, and of which item. */
    fun copy(what: QuickCopy, item: String) = "Copy ${what.label.lowercase()} for $item"

    /** A vault's details: the role only where it limits what this account can do. */
    fun vaultDetails(itemCount: UInt, role: String): String =
        if (role == OWNER_ROLE) items(itemCount.toInt()) else "${items(itemCount.toInt())} · $role"

    /** [count] items, in words. */
    fun items(count: Int) = "$count ${if (count == 1) "item" else "items"}"

    private const val OWNER_ROLE = "owner"
}

/** From this width the vaults stand beside their items (Material's expanded window class). */
val WIDE_LAYOUT_MIN_WIDTH: Dp = 840.dp

/**
 * The Vaults tab: favourites, every item with a button that copies what it
 * is usually opened for, and the search within reach of a thumb. The title
 * chooses the vault; on wide screens the vaults stand beside their items.
 */
@Composable
fun VaultsHomeRoute(dependencies: VaultsDependencies, navigator: VaultsNavigator) {
    val viewModel: VaultsHomeViewModel = viewModel(factory = VaultsHomeViewModel.factory(dependencies))
    val state by viewModel.state.collectAsState()
    val commands = LocalShellCommands.current
    LaunchedEffect(viewModel) { viewModel.onShown() }
    BackHandler(enabled = state.searching) { viewModel.closeSearch() }
    VaultsEffects(viewModel.effect, navigator, onShowVault = viewModel::showVault)
    BoxWithConstraints(Modifier.fillMaxSize()) {
        VaultsHomeScreen(
            state = state,
            wide = maxWidth >= WIDE_LAYOUT_MIN_WIDTH,
            actions = VaultsHomeActions(
                onOpenSearch = viewModel::openSearch,
                onCloseSearch = viewModel::closeSearch,
                onQueryChange = viewModel::onQueryChange,
                onShowVault = viewModel::showVault,
                onShowKind = viewModel::showKind,
                onOpenShelf = { shelf -> navigator.openShelf(state.vault, shelf) },
                onOpenItem = { item -> navigator.openItem(item.vault, item.itemId) },
                onCopy = viewModel::copy,
                onNewItem = navigator::newItem,
                onCreateVault = viewModel::openCreateVault,
                onJoinVault = viewModel::openJoinVault,
                onImport = navigator::openImport,
                onSyncContactCard = viewModel::syncContactCard,
                onRefresh = commands?.refresh,
                onLock = commands?.lock,
            ),
            websiteIcon = dependencies.websiteIcon,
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

/** What the home's controls do. [onRefresh] and [onLock] are the shell's, when there is one. */
class VaultsHomeActions(
    val onOpenSearch: () -> Unit,
    val onCloseSearch: () -> Unit,
    val onQueryChange: (String) -> Unit,
    val onShowVault: (vault: String?) -> Unit,
    val onShowKind: (kind: String?) -> Unit,
    val onOpenShelf: (ItemShelf) -> Unit,
    val onOpenItem: (SearchItemSummary) -> Unit,
    val onCopy: (SearchItemSummary, QuickCopy) -> Unit,
    val onNewItem: (vault: String) -> Unit,
    val onCreateVault: () -> Unit,
    val onJoinVault: () -> Unit,
    val onImport: () -> Unit,
    val onSyncContactCard: () -> Unit,
    val onRefresh: (() -> Unit)? = null,
    val onLock: (() -> Unit)? = null,
)

/** The home for [state], with the vaults beside their items when [wide]. */
@Composable
fun VaultsHomeScreen(
    state: VaultsHomeUiState,
    wide: Boolean,
    actions: VaultsHomeActions,
    websiteIcon: WebsiteIconLoader? = null,
) {
    // The app bar draws these outside this composition.
    val current by rememberUpdatedState(state)
    val currentActions by rememberUpdatedState(actions)
    Column(Modifier.fillMaxSize()) {
        ScreenBar(
            title = state.vaultName,
            titleContent = if (wide) null else ({ VaultSwitcher(current, currentActions) }),
            hidden = state.searching && !wide,
        ) {
            FilterMenu(current, currentActions)
            VaultActionsMenu(current, currentActions)
        }
        Row(Modifier.weight(1f)) {
            if (wide) {
                VaultPane(state, actions, Modifier.width(VAULT_PANE_WIDTH).fillMaxHeight())
                VerticalDivider()
            }
            Column(Modifier.weight(1f).fillMaxHeight()) {
                if (state.searching || state.query.isNotBlank()) {
                    SearchPane(state, actions, websiteIcon)
                } else {
                    ItemsPane(state, actions, websiteIcon)
                }
            }
        }
    }
}

private val VAULT_PANE_WIDTH = 300.dp

private val VaultsHomeUiState.vaultName: String
    get() = vaults.firstOrNull { it.reference == vault }?.name ?: VaultsHomeTexts.ALL_VAULTS

@Composable
private fun ColumnScope.ItemsPane(state: VaultsHomeUiState, actions: VaultsHomeActions, websiteIcon: WebsiteIconLoader?) {
    BusyBar(state.busy || !state.loaded || !state.verified && !state.unchecked)
    val notices = listOfNotNull(
        when {
            !state.loaded || state.verified -> null
            state.unchecked -> VaultsHomeTexts.UNCHECKED
            else -> VaultsHomeTexts.CHECKING
        },
        VaultsHomeTexts.pending(state.pendingWrites).takeIf { state.pendingWrites > 0 },
    )
    if (notices.isNotEmpty()) {
        Column(Modifier.padding(horizontal = 16.dp).padding(top = 4.dp, bottom = 6.dp)) {
            for (notice in notices) {
                Text(
                    notice,
                    style = MaterialTheme.typography.bodySmall,
                    color = MaterialTheme.colorScheme.onSurfaceVariant,
                )
            }
        }
    }
    LazyColumn(
        modifier = Modifier.weight(1f).fillMaxWidth().testTag(VaultsHomeTexts.HOME_LIST_TAG),
        contentPadding = PaddingValues(bottom = 12.dp),
    ) {
        when {
            // The list keeps its first row in place: a heading here would hide what is read above it.
            !state.loaded -> Unit
            state.vaults.isEmpty() -> item { NoVaults(actions) }
            state.items.isEmpty() && state.kind == null -> item { NoItems(actions) }
            else -> {
                if (state.favourites.isNotEmpty() && state.kind == null) {
                    item(key = "favourites") { Favourites(state.favourites, websiteIcon, actions.onOpenItem) }
                }
                item(key = "heading") { ItemsHeading(state.kind, onClear = { actions.onShowKind(null) }) }
                items(state.items, key = { "${it.vault}\u0000${it.itemId}" }) { item ->
                    HomeItemRow(item, actions, websiteIcon)
                }
            }
        }
    }
    if (state.vaults.isNotEmpty()) SearchDock(state, actions)
}

@Composable
private fun ItemsHeading(kind: String?, onClear: () -> Unit) {
    SectionHeader(
        text = kind?.let(::itemKindLabel) ?: VaultsHomeTexts.ALL_ITEMS,
        modifier = Modifier.padding(horizontal = 12.dp),
        action = if (kind == null) null else ({ TextButton(onClick = onClear) { Text("Show all") } }),
    )
}

/** The favourites as a strip of tiles: what is used most is one tap away. */
@Composable
private fun Favourites(
    favourites: List<SearchItemSummary>,
    websiteIcon: WebsiteIconLoader?,
    onOpenItem: (SearchItemSummary) -> Unit,
) {
    BoxWithConstraints(Modifier.fillMaxWidth()) {
        // Five fill the width; more of them scroll, with the next one showing.
        val shown = if (favourites.size > STRIP_TILES) STRIP_TILES + 0.4f else STRIP_TILES.toFloat()
        val width = maxOf((maxWidth - 24.dp) / shown, 66.dp).coerceAtMost(104.dp)
        // Each tile is centred over its name: the first one starts where the rows' tiles do.
        val start = (16.dp - (width - LocalDernMetrics.current.stripTile) / 2).coerceAtLeast(0.dp)
        LazyRow(
            modifier = Modifier.fillMaxWidth(),
            contentPadding = PaddingValues(start = start, end = 12.dp, top = 4.dp, bottom = 10.dp),
        ) {
            items(favourites, key = { "${it.vault}\u0000${it.itemId}" }) { item ->
                Column(
                    modifier = Modifier
                        .width(width)
                        .clip(MaterialTheme.shapes.large)
                        .clickable { onOpenItem(item) }
                        .padding(horizontal = 4.dp, vertical = 4.dp),
                    horizontalAlignment = Alignment.CenterHorizontally,
                    verticalArrangement = Arrangement.spacedBy(6.dp),
                ) {
                    ItemIcon(
                        title = item.name,
                        kind = item.kind,
                        size = LocalDernMetrics.current.stripTile,
                        iconKey = item.vault to item.itemId,
                        loadIcon = websiteIcon?.let { load -> { load(item.vault, item.itemId) } },
                    )
                    Text(
                        item.name,
                        style = MaterialTheme.typography.labelSmall,
                        textAlign = TextAlign.Center,
                        maxLines = 2,
                        overflow = TextOverflow.Ellipsis,
                    )
                }
            }
        }
    }
}

private const val STRIP_TILES = 5

@Composable
private fun HomeItemRow(
    item: SearchItemSummary,
    actions: VaultsHomeActions,
    websiteIcon: WebsiteIconLoader?,
    query: String = "",
) {
    val copy = item.mainCopy
    ItemListRow(
        vault = item.vault,
        itemId = item.itemId,
        name = item.name,
        kind = item.kind,
        subtitle = itemSubtitle(item.kind, item.knownAs, siteName(item.urls), "Archived".takeIf { item.archived }),
        websiteIcon = websiteIcon,
        match = ItemSearch.match(item.name, query),
        onClick = { actions.onOpenItem(item) },
        action = if (copy == null) null else ({ CopyIcon(item, copy, actions) }),
    )
}

@Composable
private fun CopyIcon(item: SearchItemSummary, copy: QuickCopy, actions: VaultsHomeActions) {
    IconButton(onClick = { actions.onCopy(item, copy) }) {
        Icon(
            DernIcons.Copy,
            contentDescription = VaultsHomeTexts.copy(copy, item.name),
            tint = MaterialTheme.colorScheme.onSurfaceVariant,
            modifier = Modifier.size(22.dp),
        )
    }
}

/** The search and the add button, at the bottom where a thumb reaches them. */
@Composable
private fun SearchDock(state: VaultsHomeUiState, actions: VaultsHomeActions) {
    val scheme = MaterialTheme.colorScheme
    Row(
        modifier = Modifier.fillMaxWidth().padding(start = 16.dp, end = 16.dp, top = 8.dp, bottom = 12.dp),
        horizontalArrangement = Arrangement.spacedBy(10.dp),
    ) {
        Row(
            modifier = Modifier
                .weight(1f)
                .heightIn(min = 52.dp)
                .clip(CircleShape)
                .background(scheme.surfaceContainerHigh)
                .clickable(role = Role.Button, onClick = actions.onOpenSearch)
                .padding(horizontal = 18.dp),
            horizontalArrangement = Arrangement.spacedBy(12.dp),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            Icon(DernIcons.Search, contentDescription = null, tint = scheme.onSurfaceVariant, modifier = Modifier.size(22.dp))
            Text(
                VaultsHomeTexts.search(state.activeItemCount),
                style = MaterialTheme.typography.bodyLarge,
                color = scheme.onSurfaceVariant,
                maxLines = 1,
            )
        }
        val vault = state.newItemVault
        if (vault != null) {
            Box(
                modifier = Modifier
                    .size(52.dp)
                    .clip(RoundedCornerShape(17.dp))
                    .background(scheme.primaryContainer)
                    .clickable(role = Role.Button, onClick = { actions.onNewItem(vault) }),
                contentAlignment = Alignment.Center,
            ) {
                Icon(DernIcons.Add, contentDescription = VaultsHomeTexts.NEW_ITEM, tint = scheme.onPrimaryContainer)
            }
        }
    }
}

/** The search: the best match with everything to copy from it, the others, and the field above the keyboard. */
@Composable
private fun ColumnScope.SearchPane(state: VaultsHomeUiState, actions: VaultsHomeActions, websiteIcon: WebsiteIconLoader?) {
    LazyColumn(
        modifier = Modifier.weight(1f).fillMaxWidth().testTag(VaultsHomeTexts.SEARCH_RESULTS_TAG),
        contentPadding = PaddingValues(vertical = 8.dp),
    ) {
        if (state.query.isNotBlank() && state.hits.isEmpty()) {
            item { EmptyState(icon = DernIcons.Search, title = VaultsHomeTexts.NO_HITS) }
        }
        val best = state.hits.firstOrNull()
        if (best != null) {
            item(key = "best") { BestMatch(best, state.query, actions, websiteIcon) }
        }
        val others = state.hits.drop(1)
        if (others.isNotEmpty()) {
            item(key = "others") { SectionHeader(VaultsHomeTexts.OTHER_MATCHES, Modifier.padding(horizontal = 12.dp)) }
        }
        items(others, key = { "${it.vault}\u0000${it.itemId}" }) { item ->
            HomeItemRow(item, actions, websiteIcon, state.query)
        }
    }
    LazyRow(
        contentPadding = PaddingValues(horizontal = 16.dp),
        horizontalArrangement = Arrangement.spacedBy(8.dp),
        modifier = Modifier.fillMaxWidth(),
    ) {
        items(listOf<String?>(null) + state.kinds, key = { it.orEmpty() }) { kind ->
            DernChip(
                label = kind?.let(::itemKindFilterLabel) ?: VaultsHomeTexts.ANY_TYPE,
                selected = state.kind == kind,
                onClick = { actions.onShowKind(kind) },
            )
        }
    }
    DernSearchField(
        value = state.query,
        onValueChange = actions.onQueryChange,
        onClose = actions.onCloseSearch,
        label = VaultsHomeTexts.search(state.activeItemCount),
        modifier = Modifier.fillMaxWidth().padding(start = 16.dp, end = 16.dp, bottom = 10.dp),
    )
}

@Composable
private fun BestMatch(
    item: SearchItemSummary,
    query: String,
    actions: VaultsHomeActions,
    websiteIcon: WebsiteIconLoader?,
) {
    Column(
        modifier = Modifier
            .padding(start = 12.dp, end = 12.dp, bottom = 14.dp)
            .fillMaxWidth()
            .clip(RoundedCornerShape(DernRadius.Panel))
            .background(MaterialTheme.colorScheme.surfaceContainer)
            .padding(vertical = 6.dp),
    ) {
        ItemListRow(
            vault = item.vault,
            itemId = item.itemId,
            name = item.name,
            kind = item.kind,
            subtitle = itemSubtitle(item.kind, item.knownAs, siteName(item.urls), "Archived".takeIf { item.archived }),
            websiteIcon = websiteIcon,
            match = ItemSearch.match(item.name, query),
            onClick = { actions.onOpenItem(item) },
            trailing = { RowChevron() },
        )
        val copies = item.quickCopies
        if (copies.isNotEmpty()) {
            FlowRow(
                modifier = Modifier.padding(horizontal = 12.dp),
                horizontalArrangement = Arrangement.spacedBy(6.dp),
            ) {
                copies.forEachIndexed { index, copy ->
                    val description = VaultsHomeTexts.copy(copy, item.name)
                    val modifier = Modifier.weight(1f).heightIn(min = 48.dp).semantics { contentDescription = description }
                    val padding = PaddingValues(horizontal = 10.dp)
                    val label: @Composable RowScope.() -> Unit = {
                        Icon(DernIcons.Copy, contentDescription = null, modifier = Modifier.size(18.dp))
                        Spacer(Modifier.width(6.dp))
                        Text(copy.label, style = MaterialTheme.typography.titleSmall, maxLines = 1)
                    }
                    if (index == 0) {
                        Button({ actions.onCopy(item, copy) }, modifier, contentPadding = padding, content = label)
                    } else {
                        FilledTonalButton({ actions.onCopy(item, copy) }, modifier, contentPadding = padding, content = label)
                    }
                }
            }
        }
    }
}

/** The title of the tab, which is also the menu that chooses the vault. */
@Composable
private fun VaultSwitcher(state: VaultsHomeUiState, actions: VaultsHomeActions) {
    var open by remember { mutableStateOf(false) }
    Box {
        Row(
            modifier = Modifier
                .heightIn(min = 48.dp)
                .clip(MaterialTheme.shapes.medium)
                .clickable(onClickLabel = VaultsHomeTexts.CHOOSE_VAULT, role = Role.DropdownList) { open = true },
            verticalAlignment = Alignment.CenterVertically,
            horizontalArrangement = Arrangement.spacedBy(4.dp),
        ) {
            ScreenTitle(state.vaultName, Modifier.weight(1f, fill = false))
            Icon(DernIcons.ExpandMore, contentDescription = null, tint = MaterialTheme.colorScheme.onSurfaceVariant)
        }
        DernDropdownMenu(expanded = open, onDismissRequest = { open = false }) {
            VaultChoice(
                name = VaultsHomeTexts.ALL_VAULTS,
                details = VaultsHomeTexts.items(state.activeItemCount),
                selected = state.vault == null,
                onChoose = {
                    open = false
                    actions.onShowVault(null)
                },
            )
            for (vault in state.vaults) {
                VaultChoice(
                    name = vault.name,
                    details = VaultsHomeTexts.vaultDetails(vault.itemCount, vault.role),
                    selected = state.vault == vault.reference,
                    onChoose = {
                        open = false
                        actions.onShowVault(vault.reference)
                    },
                )
            }
        }
    }
}

@Composable
private fun VaultChoice(name: String, details: String, selected: Boolean, onChoose: () -> Unit) {
    DropdownMenuItem(
        text = {
            Column(Modifier.padding(vertical = 6.dp)) {
                Text(name, style = MaterialTheme.typography.bodyLarge)
                Text(
                    details,
                    style = MaterialTheme.typography.bodyMedium,
                    color = MaterialTheme.colorScheme.onSurfaceVariant,
                )
            }
        },
        trailingIcon = if (selected) ({ Icon(DernIcons.Check, contentDescription = "Shown") }) else null,
        onClick = onChoose,
    )
}

/** The vaults beside their items, on a wide screen. */
@Composable
private fun VaultPane(state: VaultsHomeUiState, actions: VaultsHomeActions, modifier: Modifier) {
    LazyColumn(
        modifier = modifier.testTag(VaultsHomeTexts.VAULT_PANE_TAG),
        contentPadding = PaddingValues(horizontal = 12.dp, vertical = 8.dp),
    ) {
        item {
            DernRow(
                title = VaultsHomeTexts.ALL_VAULTS,
                subtitle = VaultsHomeTexts.items(state.activeItemCount),
                shape = MaterialTheme.shapes.large,
                plain = true,
                selected = state.vault == null,
                onClick = { actions.onShowVault(null) },
                leading = { RowIcon(DernIcons.AllItems) },
            )
        }
        items(state.vaults, key = { it.reference }) { vault ->
            DernRow(
                title = vault.name,
                subtitle = VaultsHomeTexts.vaultDetails(vault.itemCount, vault.role),
                shape = MaterialTheme.shapes.large,
                plain = true,
                selected = state.vault == vault.reference,
                onClick = { actions.onShowVault(vault.reference) },
                leading = { RowIcon(DernIcons.Folder) },
            )
        }
    }
}

/** A type to list on its own, and what the list leaves out. */
@Composable
private fun FilterMenu(state: VaultsHomeUiState, actions: VaultsHomeActions) {
    var open by remember { mutableStateOf(false) }
    fun choose(action: () -> Unit): () -> Unit = {
        open = false
        action()
    }
    Box {
        IconButton(onClick = { open = true }) {
            Icon(
                DernIcons.Tune,
                contentDescription = VaultsHomeTexts.FILTER,
                tint = if (state.kind == null) MaterialTheme.colorScheme.onSurfaceVariant else MaterialTheme.colorScheme.primary,
            )
        }
        DernDropdownMenu(expanded = open, onDismissRequest = { open = false }) {
            MenuChoice(VaultsHomeTexts.ANY_TYPE, DernIcons.AllItems, choose { actions.onShowKind(null) })
            for (kind in state.kinds) {
                MenuChoice(itemKindLabel(kind), itemKindIcon(kind), choose { actions.onShowKind(kind) })
            }
            HorizontalDivider()
            MenuChoice(ItemShelf.Archived.label, DernIcons.Archive, choose { actions.onOpenShelf(ItemShelf.Archived) })
            MenuChoice(ItemShelf.Trash.label, DernIcons.Delete, choose { actions.onOpenShelf(ItemShelf.Trash) })
        }
    }
}

@Composable
private fun VaultActionsMenu(state: VaultsHomeUiState, actions: VaultsHomeActions) {
    var open by remember { mutableStateOf(false) }
    fun choose(action: () -> Unit): () -> Unit = {
        open = false
        action()
    }
    Box {
        IconButton(onClick = { open = true }) {
            Icon(
                DernIcons.MoreVert,
                contentDescription = VaultsHomeTexts.VAULT_ACTIONS,
                tint = MaterialTheme.colorScheme.onSurfaceVariant,
            )
        }
        DernDropdownMenu(expanded = open, onDismissRequest = { open = false }) {
            MenuChoice(VaultsHomeTexts.CREATE_VAULT, DernIcons.Folder, choose(actions.onCreateVault))
            MenuChoice(VaultsHomeTexts.JOIN_VAULT, DernIcons.Group, choose(actions.onJoinVault))
            MenuChoice(VaultsHomeTexts.IMPORT, DernIcons.Download, choose(actions.onImport))
            MenuChoice(
                if (state.contactCard == null) VaultsHomeTexts.LINK_CONTACT_CARD else VaultsHomeTexts.SYNC_CONTACT_CARD,
                DernIcons.Contacts,
                choose(actions.onSyncContactCard),
            )
            actions.onRefresh?.let { MenuChoice(VaultsHomeTexts.REFRESH, DernIcons.Refresh, choose(it)) }
            actions.onLock?.let { MenuChoice(VaultsHomeTexts.LOCK, DernIcons.Lock, choose(it)) }
        }
    }
}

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
private fun NoItems(actions: VaultsHomeActions) {
    EmptyState(
        icon = DernIcons.Key,
        title = VaultsHomeTexts.NO_ITEMS,
        text = "Add a login, a card or a note, or bring them from another password manager.",
    ) {
        TextButton(onClick = actions.onImport) { Text(VaultsHomeTexts.IMPORT) }
    }
}

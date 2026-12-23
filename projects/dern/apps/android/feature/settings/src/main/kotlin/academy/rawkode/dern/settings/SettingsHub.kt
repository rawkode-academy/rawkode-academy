package academy.rawkode.dern.settings

import academy.rawkode.dern.ui.components.DernGroup
import academy.rawkode.dern.ui.components.DernRow
import academy.rawkode.dern.ui.components.LocalShellCommands
import academy.rawkode.dern.ui.components.RowChevron
import academy.rawkode.dern.ui.components.RowIcon
import academy.rawkode.dern.ui.components.ScreenBar
import academy.rawkode.dern.ui.icons.DernIcons
import academy.rawkode.dern.ui.icons.ItemIcon
import academy.rawkode.dern.ui.navigation.DernRoute
import academy.rawkode.dern.ui.theme.DernRadius
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.BoxWithConstraints
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxHeight
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.material3.VerticalDivider
import androidx.compose.runtime.Composable
import androidx.compose.runtime.collectAsState
import androidx.compose.runtime.getValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.semantics.selected
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.unit.dp
import androidx.lifecycle.ViewModel
import androidx.lifecycle.ViewModelProvider
import androidx.lifecycle.compose.LifecycleResumeEffect
import androidx.lifecycle.viewModelScope
import androidx.lifecycle.viewmodel.compose.viewModel
import androidx.lifecycle.viewmodel.initializer
import androidx.lifecycle.viewmodel.viewModelFactory
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.flow.update
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext

/** A pane of the settings hub, and the route that shows it. */
enum class SettingsPane(val route: DernRoute, val title: String) {
    Account(DernRoute.Account, "Account"),
    Locking(DernRoute.Locking, "Locking"),
    Autofill(DernRoute.Autofill, "Autofill"),
    Appearance(DernRoute.Appearance, "Appearance"),
    DevicesSync(DernRoute.DevicesSync, "Devices and sync"),
    Passkeys(DernRoute.Passkeys, "Passkeys"),
    ImportBackup(DernRoute.ImportBackup, "Import and backup"),
    RecoveryShares(DernRoute.RecoveryShares, "Recovery shares"),
    // Travel Mode is not built (D4).
    ;

    companion object {
        /** The pane [route] shows, if it is one. */
        fun of(route: DernRoute): SettingsPane? = entries.firstOrNull { it.route == route }
    }
}

/**
 * The hub's state: the account, what is set in each pane, and the pane
 * shown beside the list on wide screens. Nothing here is secret.
 *
 * @property values what a pane's row says is set, so it need not be opened to see.
 */
data class SettingsHubUiState(
    val accountLabel: String? = null,
    val values: Map<SettingsPane, String> = emptyMap(),
    val selected: SettingsPane = SettingsPane.Appearance,
)

/** Loads what the hub's rows say and remembers the pane picked on a wide screen. */
class SettingsHubViewModel(private val dependencies: SettingsDependencies) : ViewModel() {
    private val lockEpoch = dependencies.lock.lockEpoch
    private val openedEpoch = lockEpoch.value
    private val mutableState = MutableStateFlow(SettingsHubUiState())

    /** What the hub shows. */
    val state: StateFlow<SettingsHubUiState> = mutableState.asStateFlow()

    init {
        viewModelScope.launch {
            // The session's store is cleared on a lock; this drops the
            // account label even before that.
            lockEpoch.collect { if (it != openedEpoch) mutableState.value = SettingsHubUiState() }
        }
        viewModelScope.launch {
            dependencies.appearance.appearance.collect { put(SettingsPane.Appearance, it.preset.label) }
        }
    }

    /** Reads what is set again. What cannot be read is left out. */
    fun refresh() {
        viewModelScope.launch {
            val label = quietly { dependencies.hub.accountLabel() }
            if (lockEpoch.value == openedEpoch) mutableState.update { it.copy(accountLabel = label) }
        }
        read(SettingsPane.Locking) { describeSeconds(dependencies.accountSecurity.idleTimeoutSeconds()) }
        read(SettingsPane.Autofill) {
            val status = withContext(dependencies.io) { dependencies.autofill.autofillStatus() }
            if (status.enabled) "On" else "Off"
        }
        read(SettingsPane.Passkeys) { dependencies.hub.passkeyCount().takeIf { it > 0 }?.toString() }
        read(SettingsPane.DevicesSync) { dependencies.hub.pendingSyncCount().takeIf { it > 0 }?.let { "$it waiting" } }
    }

    private fun read(pane: SettingsPane, value: suspend () -> String?) {
        viewModelScope.launch { put(pane, quietly { value() }) }
    }

    private fun put(pane: SettingsPane, value: String?) {
        if (lockEpoch.value != openedEpoch) return
        mutableState.update { it.copy(values = if (value == null) it.values - pane else it.values + (pane to value)) }
    }

    /** Shows [pane] beside the list on a wide screen. */
    fun select(pane: SettingsPane) {
        mutableState.update { it.copy(selected = pane) }
    }

    private suspend fun <T> quietly(block: suspend () -> T): T? = try {
        block()
    } catch (e: CancellationException) {
        throw e
    } catch (_: Exception) {
        null
    }

    companion object {
        /** Builds the hub's ViewModel over [dependencies]. */
        fun factory(dependencies: SettingsDependencies): ViewModelProvider.Factory = viewModelFactory {
            initializer { SettingsHubViewModel(dependencies) }
        }
    }
}

private const val SETTINGS_TITLE = "Settings"

/** Test tags of the hub. */
object SettingsHubTags {
    const val LIST = "settings-hub-list"
    const val DETAIL = "settings-hub-detail"
}

/** Wider than this, the hub shows the picked pane beside its list. */
val SETTINGS_LIST_DETAIL_WIDTH = 840.dp

/**
 * The settings hub. On a phone it is a list, and a pane opens as its own
 * screen through [onOpen]; on a wide screen the list stays on the left and
 * [paneContent] draws the picked pane beside it.
 */
@Composable
fun SettingsHubScreen(
    dependencies: SettingsDependencies,
    onOpen: (DernRoute) -> Unit,
    paneContent: @Composable (DernRoute) -> Unit,
) {
    val viewModel: SettingsHubViewModel = viewModel(factory = SettingsHubViewModel.factory(dependencies))
    val state by viewModel.state.collectAsState()
    LifecycleResumeEffect(viewModel) {
        // Also after a pane that changed something.
        viewModel.refresh()
        onPauseOrDispose {}
    }
    LocalShellCommands.current?.let { shell ->
        ScreenBar(SETTINGS_TITLE) {
            IconButton(onClick = shell.lock) {
                Icon(DernIcons.Lock, contentDescription = AccountSecurityLabels.LOCK_NOW)
            }
        }
    }
    BoxWithConstraints(Modifier.fillMaxSize()) {
        if (maxWidth >= SETTINGS_LIST_DETAIL_WIDTH) {
            Row(Modifier.fillMaxSize()) {
                SettingsHubList(
                    state = state,
                    highlighted = state.selected,
                    onPick = viewModel::select,
                    modifier = Modifier.width(360.dp).fillMaxHeight(),
                )
                VerticalDivider()
                Box(Modifier.weight(1f).fillMaxHeight().testTag(SettingsHubTags.DETAIL)) {
                    paneContent(state.selected.route)
                }
            }
        } else {
            SettingsHubList(
                state = state,
                highlighted = null,
                onPick = { onOpen(it.route) },
                modifier = Modifier.fillMaxSize(),
            )
        }
    }
}

/** The hub's groups, in the order they are listed: how it opens, how it is used, what it holds. */
private val HubGroups = listOf(
    listOf(SettingsPane.Locking, SettingsPane.Autofill),
    listOf(SettingsPane.Appearance, SettingsPane.DevicesSync, SettingsPane.Passkeys),
    listOf(SettingsPane.ImportBackup, SettingsPane.RecoveryShares),
)

private val SettingsPane.icon: ImageVector
    get() = when (this) {
        SettingsPane.Account -> DernIcons.Person
        SettingsPane.Locking -> DernIcons.Lock
        SettingsPane.Autofill -> DernIcons.Password
        SettingsPane.Appearance -> DernIcons.Palette
        SettingsPane.DevicesSync -> DernIcons.Devices
        SettingsPane.Passkeys -> DernIcons.Key
        SettingsPane.ImportBackup -> DernIcons.ImportExport
        SettingsPane.RecoveryShares -> DernIcons.Split
    }

@Composable
private fun SettingsHubList(
    state: SettingsHubUiState,
    highlighted: SettingsPane?,
    onPick: (SettingsPane) -> Unit,
    modifier: Modifier = Modifier,
) {
    Column(
        modifier = modifier
            .verticalScroll(rememberScrollState())
            .testTag(SettingsHubTags.LIST)
            .padding(start = 12.dp, end = 12.dp, top = 4.dp, bottom = 24.dp),
        verticalArrangement = Arrangement.spacedBy(14.dp),
    ) {
        val account = state.accountLabel
        DernRow(
            title = account ?: SettingsPane.Account.title,
            subtitle = if (account == null) null else SettingsPane.Account.title,
            modifier = Modifier.semantics { selected = highlighted == SettingsPane.Account },
            shape = RoundedCornerShape(DernRadius.Panel),
            plain = true,
            selected = highlighted == SettingsPane.Account,
            onClick = { onPick(SettingsPane.Account) },
            leading = { if (account == null) RowIcon(SettingsPane.Account.icon) else ItemIcon(account) },
            trailing = { RowChevron() },
        )
        for (panes in HubGroups) {
            DernGroup {
                for (pane in panes) {
                    DernRow(
                        title = pane.title,
                        modifier = Modifier.semantics { selected = pane == highlighted },
                        selected = pane == highlighted,
                        onClick = { onPick(pane) },
                        leading = { RowIcon(pane.icon) },
                        trailing = { ValueAndChevron(state.values[pane]) },
                    )
                }
            }
        }
    }
}

/** What is set, and the arrow to change it. */
@Composable
private fun ValueAndChevron(value: String?) {
    Row(verticalAlignment = Alignment.CenterVertically) {
        if (value != null) {
            Text(
                value,
                style = MaterialTheme.typography.bodyMedium,
                color = MaterialTheme.colorScheme.onSurfaceVariant,
                maxLines = 1,
            )
        }
        RowChevron()
    }
}

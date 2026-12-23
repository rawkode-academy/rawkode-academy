package academy.rawkode.dern.settings

import academy.rawkode.dern.data.LockController
import academy.rawkode.dern.ui.components.DernGroup
import academy.rawkode.dern.ui.components.DernRow
import academy.rawkode.dern.ui.components.RowChevron
import academy.rawkode.dern.ui.components.RowIcon
import academy.rawkode.dern.ui.icons.DernIcons
import academy.rawkode.dern.ui.navigation.DernRoute
import academy.rawkode.dern.ui.theme.DernSpacing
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
import androidx.compose.foundation.verticalScroll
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

/** A pane of the settings hub, and the route that shows it. */
enum class SettingsPane(val route: DernRoute, val title: String, val subtitle: String) {
    Appearance(DernRoute.Appearance, "Appearance", "Theme, colours and website icons"),
    AccountSecurity(DernRoute.AccountSecurity, "Account & security", "Auto-lock, unlocking and autofill"),
    Passkeys(DernRoute.Passkeys, "Passkeys", "The passkeys Dern signs you in with"),
    ImportBackup(DernRoute.ImportBackup, "Import & backup", "Move items in, or save a copy"),
    DevicesSync(DernRoute.DevicesSync, "Devices & sync", "Your devices, pending changes and members"),
    RecoveryShares(DernRoute.RecoveryShares, "Recovery shares", "Split a secret between people you trust"),
    // Travel Mode is not built (D4).
    ;

    companion object {
        /** The pane [route] shows, if it is one. */
        fun of(route: DernRoute): SettingsPane? = entries.firstOrNull { it.route == route }
    }
}

/**
 * The hub's state: the subtitles and badges, and the pane shown beside the
 * list on wide screens. Nothing here is secret.
 */
data class SettingsHubUiState(
    val accountLabel: String? = null,
    val passkeyCount: Int? = null,
    val pendingSyncCount: Int? = null,
    val selected: SettingsPane = SettingsPane.Appearance,
)

/** Loads the hub's badges and remembers the pane picked on a wide screen. */
class SettingsHubViewModel(
    private val source: SettingsHubSource,
    private val lock: LockController,
) : ViewModel() {
    private val mutableState = MutableStateFlow(SettingsHubUiState())

    /** What the hub shows. */
    val state: StateFlow<SettingsHubUiState> = mutableState.asStateFlow()

    init {
        val epoch = lock.lockEpoch.value
        viewModelScope.launch {
            // The session's store is cleared on a lock; this drops the
            // account label even before that.
            lock.lockEpoch.collect { if (it != epoch) mutableState.value = SettingsHubUiState() }
        }
        refresh()
    }

    /** Reads the badges again. A badge Rust cannot give is left out. */
    fun refresh() {
        viewModelScope.launch {
            val label = quietly { source.accountLabel() }
            val passkeys = quietly { source.passkeyCount() }
            val pending = quietly { source.pendingSyncCount() }
            mutableState.update { it.copy(accountLabel = label, passkeyCount = passkeys, pendingSyncCount = pending) }
        }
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
            initializer { SettingsHubViewModel(dependencies.hub, dependencies.lock) }
        }
    }
}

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

/** The hub's groups, in the order they are listed. */
private val HubGroups = listOf(
    "App" to listOf(SettingsPane.Appearance),
    "Security" to listOf(SettingsPane.AccountSecurity, SettingsPane.Passkeys, SettingsPane.RecoveryShares),
    "Your data" to listOf(SettingsPane.DevicesSync, SettingsPane.ImportBackup),
)

private val SettingsPane.icon: ImageVector
    get() = when (this) {
        SettingsPane.Appearance -> DernIcons.Palette
        SettingsPane.AccountSecurity -> DernIcons.ManageAccounts
        SettingsPane.Passkeys -> DernIcons.Fingerprint
        SettingsPane.ImportBackup -> DernIcons.ImportExport
        SettingsPane.DevicesSync -> DernIcons.Devices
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
            .padding(DernSpacing.Medium),
        verticalArrangement = Arrangement.spacedBy(DernSpacing.Medium),
    ) {
        for ((title, panes) in HubGroups) {
            DernGroup(title = title) {
                for (pane in panes) {
                    val badge = when (pane) {
                        SettingsPane.Passkeys -> state.passkeyCount?.takeIf { it > 0 }
                        SettingsPane.DevicesSync -> state.pendingSyncCount?.takeIf { it > 0 }
                        else -> null
                    }
                    DernRow(
                        title = pane.title,
                        subtitle = state.accountLabel.takeIf { pane == SettingsPane.AccountSecurity } ?: pane.subtitle,
                        modifier = Modifier.semantics { selected = pane == highlighted },
                        selected = pane == highlighted,
                        onClick = { onPick(pane) },
                        leading = { RowIcon(pane.icon) },
                        trailing = {
                            Row(verticalAlignment = Alignment.CenterVertically) {
                                if (badge != null) {
                                    Text(
                                        badge.toString(),
                                        style = MaterialTheme.typography.labelLarge,
                                        color = MaterialTheme.colorScheme.onSurfaceVariant,
                                    )
                                }
                                RowChevron()
                            }
                        },
                    )
                }
            }
        }
    }
}

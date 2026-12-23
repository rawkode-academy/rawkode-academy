package academy.rawkode.dern.root

import academy.rawkode.dern.data.DernFailure
import academy.rawkode.dern.settings.AccountSecurityScreen
import academy.rawkode.dern.settings.AppearanceScreen
import academy.rawkode.dern.settings.SettingsDependencies
import academy.rawkode.dern.settings.SettingsHubScreen
import academy.rawkode.dern.settings.SettingsPane
import academy.rawkode.dern.signin.PendingSignInCard
import academy.rawkode.dern.ui.components.LocalShellBars
import academy.rawkode.dern.ui.components.ScreenBar
import academy.rawkode.dern.ui.components.ShellBars
import academy.rawkode.dern.ui.icons.DernIcons
import academy.rawkode.dern.ui.navigation.DernRoute
import academy.rawkode.dern.ui.navigation.DernTab
import academy.rawkode.dern.ui.navigation.LocalLeaveGuards
import academy.rawkode.dern.ui.window.LocalSnackbarHostState
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Scaffold
import androidx.compose.material3.SnackbarHost
import androidx.compose.material3.SnackbarHostState
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.material3.TopAppBar
import androidx.compose.material3.adaptive.navigationsuite.NavigationSuiteScaffold
import androidx.compose.runtime.Composable
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.lifecycle.compose.LifecycleResumeEffect
import androidx.lifecycle.viewmodel.compose.viewModel
import androidx.navigation3.runtime.NavEntry
import androidx.navigation3.ui.NavDisplay
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.launch

/** The content description of the app bar's lock button. */
const val LOCK_ACTION_LABEL = "Lock"

/** The content description of the app bar's back button, shown above a tab's first screen. */
const val BACK_ACTION_LABEL = "Back"

/** The session-expired banner's text. */
const val SESSION_EXPIRED_TEXT = "Your sign-in expired. Sign in again to sync."

/**
 * What the unlocked shell's screens call on the root: locking, signing in
 * again, switching account. Each goes through [RootViewModel], which ends
 * the session before a switch and never changes the root for a sign-in.
 */
data class ShellActions(
    val onLock: () -> Unit,
    val onSignInAgain: (() -> Unit)? = null,
    val onSwitchAccount: (String) -> Unit = {},
)

/**
 * The unlocked app's frame: the tabs (a bottom bar on phones, a rail on
 * wide screens), the app bar with Back, the title and actions of the screen
 * shown ([ScreenBar]), "Sync N" and, on a tab's first screen, Refresh (both
 * over [sync]) and Lock, the [banner] slot (the
 * clipboard countdown), the session-expired banner, the [pendingSignIn]
 * slot, the snackbar host, and the session back stack drawn by
 * [routeContent].
 */
@OptIn(ExperimentalMaterial3Api::class)
@Composable
internal fun UnlockedShell(
    session: SessionHolder,
    onLock: () -> Unit,
    onSignInAgain: (() -> Unit)? = null,
    banner: @Composable () -> Unit = {},
    pendingSignIn: @Composable () -> Unit = {},
    routeContent: RouteContent = { route, _ -> PlaceholderRouteScreen(route) },
    sync: ShellSyncSource? = null,
) {
    val snackbars = remember(session) { SnackbarHostState() }
    val syncModel: ShellSyncViewModel? = sync?.let { viewModel(factory = ShellSyncViewModel.factory(it)) }
    if (syncModel != null) {
        LaunchedEffect(syncModel) { syncModel.notices.collect { session.notice = it } }
        // A save, a delete or a sync on another screen changes the count: read it on every move.
        val top = session.backStack.lastOrNull()
        LaunchedEffect(syncModel, session.backStack.size, top) { syncModel.recountSoon() }
        LifecycleResumeEffect(syncModel) {
            syncModel.recountSoon()
            onPauseOrDispose {}
        }
    }
    val failure = session.signInMessage
    LaunchedEffect(session, failure) {
        if (failure != null) {
            snackbars.showSnackbar(failure)
            session.signInMessage = null
        }
    }
    val notice = session.notice
    LaunchedEffect(session, notice) {
        if (notice != null) {
            snackbars.showSnackbar(notice)
            session.notice = null
        }
    }
    val bars = remember(session) { ShellBars() }
    val currentTab = DernTab.of(session.backStack.firstOrNull())
    NavigationSuiteScaffold(
        modifier = Modifier.testTag(RootTags.UNLOCKED),
        navigationSuiteItems = {
            DernTab.entries.forEach { tab ->
                item(
                    selected = tab == currentTab,
                    onClick = { session.leaveGuards.leave { session.selectTab(tab.route) } },
                    icon = { Icon(tab.icon, contentDescription = null) },
                    label = { Text(tab.label) },
                )
            }
        },
    ) {
        Scaffold(
            topBar = {
                TopAppBar(
                    title = {
                        Text(
                            bars.current?.title ?: session.backStack.lastOrNull()?.title.orEmpty(),
                            maxLines = 1,
                            overflow = TextOverflow.Ellipsis,
                        )
                    },
                    navigationIcon = {
                        if (session.backStack.size > 1) {
                            IconButton(onClick = { session.leaveGuards.leave { session.back() } }) {
                                Icon(DernIcons.Back, contentDescription = BACK_ACTION_LABEL)
                            }
                        }
                    },
                    actions = {
                        bars.current?.actions?.invoke(this)
                        if (bars.current?.task != true) {
                            if (syncModel != null) ShellSyncActions(syncModel, refresh = session.backStack.size <= 1)
                            IconButton(onClick = onLock) {
                                Icon(DernIcons.Lock, contentDescription = LOCK_ACTION_LABEL)
                            }
                        }
                    },
                )
            },
            snackbarHost = { SnackbarHost(snackbars) },
        ) { padding ->
            Column(Modifier.padding(padding).fillMaxSize()) {
                banner()
                if (session.sessionExpired) {
                    SessionExpiredBanner(if (session.signingIn) null else onSignInAgain)
                }
                pendingSignIn()
                CompositionLocalProvider(
                    LocalSnackbarHostState provides snackbars,
                    LocalLeaveGuards provides session.leaveGuards,
                    LocalShellBars provides bars,
                ) {
                    NavDisplay(
                        backStack = session.backStack,
                        onBack = { session.leaveGuards.leave { session.back() } },
                        entryDecorators = listOf(rememberSessionEntryDecorator(session)),
                        entryProvider = { route -> NavEntry(route) { routeContent(it, session) } },
                    )
                }
            }
        }
    }
}

/**
 * Shown while unlocked when the stored sign-in expired: the vaults stay
 * open and readable, and signing in again restores sync. Rust's
 * `SessionExpired` never locks or changes the root.
 */
@Composable
internal fun SessionExpiredBanner(onSignInAgain: (() -> Unit)?) {
    Surface(color = MaterialTheme.colorScheme.errorContainer, modifier = Modifier.fillMaxWidth()) {
        Row(
            modifier = Modifier.padding(horizontal = 16.dp, vertical = 8.dp),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            Text(
                text = SESSION_EXPIRED_TEXT,
                color = MaterialTheme.colorScheme.onErrorContainer,
                style = MaterialTheme.typography.bodyMedium,
                modifier = Modifier.weight(1f),
            )
            if (onSignInAgain != null) {
                TextButton(onClick = onSignInAgain) { Text("Sign in again") }
            }
        }
    }
}

/**
 * The screen for [route] with the settings screens wired over [settings];
 * every other route is [routeContent]'s. Settings panes open on the session
 * back stack; on a wide screen the hub draws them beside its list.
 */
@Composable
internal fun SessionRouteScreen(
    route: DernRoute,
    session: SessionHolder,
    settings: SettingsDependencies?,
    actions: ShellActions,
    routeContent: RouteContent,
) {
    if (settings == null) return routeContent(route, session)
    val pane: @Composable (DernRoute) -> Unit = { paneRoute ->
        when (paneRoute) {
            DernRoute.Appearance -> AppearanceScreen(settings)
            DernRoute.AccountSecurity -> AccountSecurityScreen(
                dependencies = settings,
                onSwitchAccount = actions.onSwitchAccount,
                onSignInAgain = { actions.onSignInAgain?.invoke() },
                onOpenPurge = { session.open(DernRoute.PdsPurge) },
            )
            else -> routeContent(paneRoute, session)
        }
    }
    when (route) {
        DernRoute.Settings -> SettingsHubScreen(settings, onOpen = session::open, paneContent = pane)
        DernRoute.Appearance, DernRoute.AccountSecurity -> pane(route)
        else -> routeContent(route, session)
    }
}

/** The app bar's title until the screen gives its own with [ScreenBar]. */
private val DernRoute.title: String
    get() = DernTab.of(this)?.label ?: SettingsPane.of(this)?.title ?: when (this) {
        DernRoute.Import -> "Import"
        DernRoute.Backup -> "Encrypted backup"
        DernRoute.PlaintextExport -> "Unencrypted export"
        DernRoute.PdsPurge -> "Delete Dern data"
        else -> ""
    }

private val DernTab.icon: ImageVector
    get() = when (this) {
        DernTab.Vaults -> DernIcons.Home
        DernTab.Watchtower -> DernIcons.Shield
        DernTab.Generator -> DernIcons.Password
        DernTab.Settings -> DernIcons.Settings
    }

/**
 * The pending sign-in card while signing in again: open the page again,
 * cancel, or paste the address the browser ended on. Rust validates the
 * address; a refusal reaches the waiting sign-in, which reports it.
 */
@Composable
fun ShellPendingSignInCard(pendingSignIn: PendingSignIn) {
    val scope = rememberCoroutineScope()
    PendingSignInCard(
        state = pendingSignIn.state,
        onReopen = pendingSignIn::reopen,
        onCancel = { scope.launch { ignoringFailure { pendingSignIn.cancel() } } },
        onSubmitCallback = { url -> scope.launch { ignoringFailure { pendingSignIn.submitCallback(url) } } },
        modifier = Modifier.padding(horizontal = 16.dp, vertical = 8.dp),
    )
}

private suspend fun ignoringFailure(block: suspend () -> Unit) {
    try {
        block()
    } catch (e: CancellationException) {
        throw e
    } catch (_: DernFailure) {
        // The waiting reauthorize call fails with Rust's reason, and the
        // shell shows that.
    }
}

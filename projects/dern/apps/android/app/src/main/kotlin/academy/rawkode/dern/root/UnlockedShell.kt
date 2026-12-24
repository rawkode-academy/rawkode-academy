package academy.rawkode.dern.root

import academy.rawkode.dern.data.DernFailure
import academy.rawkode.dern.settings.AccountSecurityPage
import academy.rawkode.dern.settings.AccountSecurityScreen
import academy.rawkode.dern.settings.AppearanceScreen
import academy.rawkode.dern.settings.SettingsDependencies
import academy.rawkode.dern.settings.SettingsHubScreen
import academy.rawkode.dern.settings.SettingsPane
import academy.rawkode.dern.signin.PendingSignInCard
import academy.rawkode.dern.ui.components.LocalShellBars
import academy.rawkode.dern.ui.components.LocalShellCommands
import academy.rawkode.dern.ui.components.ScreenBar
import academy.rawkode.dern.ui.components.ScreenTitle
import academy.rawkode.dern.ui.components.ShellBars
import academy.rawkode.dern.ui.components.ShellCommands
import academy.rawkode.dern.ui.icons.DernIcons
import academy.rawkode.dern.ui.navigation.DernRoute
import academy.rawkode.dern.ui.navigation.DernTab
import academy.rawkode.dern.ui.navigation.LocalLeaveGuards
import academy.rawkode.dern.ui.window.LocalSnackbarHostState
import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.BoxWithConstraints
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.WindowInsets
import androidx.compose.foundation.layout.WindowInsetsSides
import androidx.compose.foundation.layout.fillMaxHeight
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.ime
import androidx.compose.foundation.layout.imePadding
import androidx.compose.foundation.layout.navigationBars
import androidx.compose.foundation.layout.only
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.safeDrawing
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.statusBars
import androidx.compose.foundation.layout.windowInsetsBottomHeight
import androidx.compose.foundation.layout.windowInsetsPadding
import androidx.compose.foundation.layout.windowInsetsTopHeight
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.selection.selectable
import androidx.compose.foundation.selection.selectableGroup
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.LocalContentColor
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.NavigationRail
import androidx.compose.material3.NavigationRailItem
import androidx.compose.material3.SnackbarHost
import androidx.compose.material3.SnackbarHostState
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.heading
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import androidx.lifecycle.compose.LifecycleResumeEffect
import androidx.lifecycle.viewmodel.compose.viewModel
import androidx.navigation3.runtime.NavEntry
import androidx.navigation3.ui.NavDisplay
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.launch

/** The content description of the lock button. */
const val LOCK_ACTION_LABEL = "Lock"

/** The content description of the app bar's back button, shown above a tab's first screen. */
const val BACK_ACTION_LABEL = "Back"

/** The content description of the dot on a tab with something to fix. */
const val URGENT_TAB_LABEL = "Something to fix"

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
 * The unlocked app's frame: the tabs (a bar at the bottom of a tab's first
 * screen on phones, a rail on wide screens), the app bar with Back and the
 * title and actions of the screen shown ([ScreenBar]) and "Sync N" over
 * [sync], the session-expired banner, the [pendingSignIn] slot, the snackbar
 * host, the [banner] slot under the screen (what was just copied), and the
 * session back stack drawn by [routeContent]. Locking and refreshing are the
 * screens' to offer, through [LocalShellCommands]; a tab whose screen names
 * no bar gets both in the app bar.
 */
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
    val commands = remember(onLock, syncModel) { ShellCommands(lock = onLock, refresh = syncModel?.let { it::refresh }) }
    Surface(Modifier.fillMaxSize().testTag(RootTags.UNLOCKED), color = MaterialTheme.colorScheme.surface) {
        BoxWithConstraints(Modifier.windowInsetsPadding(WindowInsets.safeDrawing.only(WindowInsetsSides.Horizontal))) {
            val wide = maxWidth >= RAIL_MIN_WIDTH
            Row(Modifier.fillMaxSize()) {
                if (wide) ShellRail(session)
                Column(Modifier.weight(1f).fillMaxHeight().imePadding()) {
                    ShellTopBar(session, bars, syncModel, commands)
                    if (session.sessionExpired) {
                        SessionExpiredBanner(if (session.signingIn) null else onSignInAgain)
                    }
                    pendingSignIn()
                    Box(Modifier.weight(1f).fillMaxWidth()) {
                        CompositionLocalProvider(
                            LocalSnackbarHostState provides snackbars,
                            LocalLeaveGuards provides session.leaveGuards,
                            LocalShellBars provides bars,
                            LocalShellCommands provides commands,
                        ) {
                            NavDisplay(
                                backStack = session.backStack,
                                onBack = { session.leaveGuards.leave { session.back() } },
                                entryDecorators = listOf(rememberSessionEntryDecorator(session)),
                                entryProvider = { route ->
                                    NavEntry(route, contentKey = route.contentKey) { routeContent(it, session) }
                                },
                            )
                        }
                    }
                    // Under the screen, not over it: what is at its bottom stays in reach.
                    SnackbarHost(snackbars, Modifier.align(Alignment.CenterHorizontally))
                    banner()
                    // The keyboard needs the room more than the tabs do.
                    val typing = WindowInsets.ime.getBottom(LocalDensity.current) > 0
                    if (!wide && !typing && session.backStack.size <= 1) {
                        ShellNavigationBar(session)
                    } else {
                        Spacer(Modifier.windowInsetsBottomHeight(WindowInsets.navigationBars))
                    }
                }
            }
        }
    }
}

/** From this width the tabs stand beside the screen (Material's medium window class). */
private val RAIL_MIN_WIDTH = 600.dp

/** Back, the title and actions of the screen shown, and the writes that wait. */
@Composable
private fun ShellTopBar(
    session: SessionHolder,
    bars: ShellBars,
    syncModel: ShellSyncViewModel?,
    commands: ShellCommands,
) {
    val bar = bars.current
    if (bar?.hidden == true) {
        Spacer(Modifier.windowInsetsTopHeight(WindowInsets.statusBars))
        return
    }
    val first = session.backStack.size <= 1
    Row(
        modifier = Modifier
            .fillMaxWidth()
            .windowInsetsPadding(WindowInsets.statusBars)
            .heightIn(min = 52.dp)
            .padding(start = if (first) 16.dp else 4.dp, end = 4.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        if (!first) {
            IconButton(onClick = { session.leaveGuards.leave { session.back() } }) {
                Icon(if (bar?.task == true) DernIcons.Close else DernIcons.Back, contentDescription = BACK_ACTION_LABEL)
            }
        }
        Box(Modifier.weight(1f).padding(start = if (first) 0.dp else 4.dp)) {
            val titleContent = bar?.titleContent
            val title = bar?.title ?: session.backStack.lastOrNull()?.title.orEmpty()
            when {
                titleContent != null -> titleContent()
                first -> ScreenTitle(title)
                else -> Text(
                    title,
                    style = MaterialTheme.typography.titleMedium.copy(fontSize = 18.sp),
                    maxLines = 1,
                    overflow = TextOverflow.Ellipsis,
                    modifier = Modifier.semantics { heading() },
                )
            }
        }
        if (syncModel != null && bar?.task != true) {
            ShellSyncActions(syncModel, refresh = first && bar == null)
        }
        bar?.actions?.invoke(this)
        if (first && bar == null) {
            IconButton(onClick = commands.lock) { Icon(DernIcons.Lock, contentDescription = LOCK_ACTION_LABEL) }
        }
    }
}

@Composable
private fun ShellNavigationBar(session: SessionHolder) {
    val scheme = MaterialTheme.colorScheme
    val current = DernTab.of(session.backStack.firstOrNull())
    Row(
        modifier = Modifier
            .fillMaxWidth()
            .background(scheme.surfaceContainer)
            .windowInsetsPadding(WindowInsets.navigationBars)
            .padding(horizontal = 8.dp)
            .selectableGroup(),
    ) {
        DernTab.entries.forEach { tab ->
            val selected = tab == current
            Column(
                modifier = Modifier
                    .weight(1f)
                    .selectable(
                        selected = selected,
                        role = Role.Tab,
                        interactionSource = null,
                        indication = null,
                        onClick = { session.leaveGuards.leave { session.selectTab(tab.route) } },
                    )
                    .padding(top = 8.dp, bottom = 6.dp),
                horizontalAlignment = Alignment.CenterHorizontally,
                verticalArrangement = Arrangement.spacedBy(2.dp),
            ) {
                Box(
                    modifier = Modifier
                        .size(width = 56.dp, height = 30.dp)
                        .clip(CircleShape)
                        .background(if (selected) scheme.secondaryContainer else Color.Transparent),
                    contentAlignment = Alignment.Center,
                ) {
                    TabIcon(
                        tab = tab,
                        urgent = session.isUrgent(tab),
                        tint = if (selected) scheme.onSecondaryContainer else scheme.onSurfaceVariant,
                    )
                }
                Text(
                    tab.label,
                    style = MaterialTheme.typography.labelSmall,
                    fontWeight = if (selected) FontWeight.SemiBold else FontWeight.Medium,
                    color = if (selected) scheme.onSurface else scheme.onSurfaceVariant,
                    maxLines = 1,
                )
            }
        }
    }
}

/** Whether [tab] has something the user should see soon and is not looking at. */
private fun SessionHolder.isUrgent(tab: DernTab): Boolean =
    tab == DernTab.Watchtower && watchtowerUrgent && DernTab.of(backStack.firstOrNull()) != tab

/** A tab's icon, with a dot on it when something in the tab is [urgent]. */
@Composable
private fun TabIcon(tab: DernTab, urgent: Boolean, tint: Color) {
    Box {
        Icon(tab.icon, contentDescription = null, tint = tint, modifier = Modifier.size(22.dp))
        if (urgent) {
            Box(
                Modifier
                    .align(Alignment.TopEnd)
                    .size(8.dp)
                    .clip(CircleShape)
                    .background(MaterialTheme.colorScheme.error)
                    .semantics { contentDescription = URGENT_TAB_LABEL },
            )
        }
    }
}

@Composable
private fun ShellRail(session: SessionHolder) {
    val current = DernTab.of(session.backStack.firstOrNull())
    NavigationRail(
        modifier = Modifier.verticalScroll(rememberScrollState()),
        containerColor = MaterialTheme.colorScheme.surfaceContainer,
    ) {
        DernTab.entries.forEach { tab ->
            NavigationRailItem(
                selected = tab == current,
                onClick = { session.leaveGuards.leave { session.selectTab(tab.route) } },
                icon = { TabIcon(tab, urgent = session.isUrgent(tab), tint = LocalContentColor.current) },
                label = { Text(tab.label) },
            )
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
            DernRoute.Locking, DernRoute.Autofill, DernRoute.Account -> AccountSecurityScreen(
                dependencies = settings,
                page = when (paneRoute) {
                    DernRoute.Locking -> AccountSecurityPage.Locking
                    DernRoute.Autofill -> AccountSecurityPage.Autofill
                    else -> AccountSecurityPage.Account
                },
                onSwitchAccount = actions.onSwitchAccount,
                onSignInAgain = { actions.onSignInAgain?.invoke() },
                onOpenPurge = { session.open(DernRoute.PdsPurge) },
            )
            else -> routeContent(paneRoute, session)
        }
    }
    when (route) {
        DernRoute.Settings -> SettingsHubScreen(settings, onOpen = session::open, paneContent = pane)
        DernRoute.Appearance, DernRoute.Locking, DernRoute.Autofill, DernRoute.Account -> pane(route)
        else -> routeContent(route, session)
    }
}

/** The app bar's title until the screen gives its own with [ScreenBar]. */
private val DernRoute.title: String
    get() = DernTab.of(this)?.label ?: SettingsPane.of(this)?.title ?: when (this) {
        DernRoute.Import -> "Import"
        DernRoute.ReceivedPasskeys -> "Received passkeys"
        DernRoute.Backup -> "Encrypted backup"
        DernRoute.PlaintextExport -> "Unencrypted export"
        DernRoute.PdsPurge -> "Delete Dern data"
        else -> ""
    }

private val DernTab.icon: ImageVector
    get() = when (this) {
        DernTab.Vaults -> DernIcons.Key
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

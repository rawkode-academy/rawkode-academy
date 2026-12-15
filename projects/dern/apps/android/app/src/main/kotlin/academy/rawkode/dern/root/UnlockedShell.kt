package academy.rawkode.dern.root

import academy.rawkode.dern.ui.navigation.DernRoute
import academy.rawkode.dern.ui.navigation.DernTab
import academy.rawkode.dern.ui.window.LocalSnackbarHostState
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.automirrored.filled.ArrowBack
import androidx.compose.material.icons.filled.Build
import androidx.compose.material.icons.filled.Home
import androidx.compose.material.icons.filled.Lock
import androidx.compose.material.icons.filled.Settings
import androidx.compose.material.icons.filled.Warning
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
import androidx.compose.runtime.remember
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.unit.dp
import androidx.navigation3.runtime.NavEntry
import androidx.navigation3.ui.NavDisplay
import androidx.compose.foundation.layout.Row

/** The content description of the app bar's lock button. */
const val LOCK_ACTION_LABEL = "Lock"

/** The content description of the app bar's back button, shown above a tab's first screen. */
const val BACK_ACTION_LABEL = "Back"

/** The session-expired banner's text. */
const val SESSION_EXPIRED_TEXT = "Your sign-in expired. Sign in again to sync."

/**
 * The unlocked app's frame: the tabs (a bottom bar on phones, a rail on
 * wide screens), the app bar with Back and Lock, the [banner] slot (the
 * clipboard countdown), the session-expired banner slot, the snackbar host,
 * and the session back stack, whose entries [routeContent] draws.
 */
@OptIn(ExperimentalMaterial3Api::class)
@Composable
internal fun UnlockedShell(
    session: SessionHolder,
    onLock: () -> Unit,
    onSignInAgain: (() -> Unit)? = null,
    banner: @Composable () -> Unit = {},
    routeContent: @Composable (DernRoute) -> Unit = { PlaceholderRouteScreen(it) },
) {
    val snackbars = remember(session) { SnackbarHostState() }
    val currentTab = DernTab.of(session.backStack.firstOrNull())
    NavigationSuiteScaffold(
        modifier = Modifier.testTag(RootTags.UNLOCKED),
        navigationSuiteItems = {
            DernTab.entries.forEach { tab ->
                item(
                    selected = tab == currentTab,
                    onClick = { session.selectTab(tab.route) },
                    icon = { Icon(tab.icon, contentDescription = null) },
                    label = { Text(tab.label) },
                )
            }
        },
    ) {
        Scaffold(
            topBar = {
                TopAppBar(
                    title = { Text(currentTab?.label ?: "Dern") },
                    navigationIcon = {
                        if (session.backStack.size > 1) {
                            IconButton(onClick = { session.back() }) {
                                Icon(Icons.AutoMirrored.Filled.ArrowBack, contentDescription = BACK_ACTION_LABEL)
                            }
                        }
                    },
                    actions = {
                        IconButton(onClick = onLock) {
                            Icon(Icons.Filled.Lock, contentDescription = LOCK_ACTION_LABEL)
                        }
                    },
                )
            },
            snackbarHost = { SnackbarHost(snackbars) },
        ) { padding ->
            Column(Modifier.padding(padding).fillMaxSize()) {
                banner()
                if (session.sessionExpired) {
                    SessionExpiredBanner(onSignInAgain)
                }
                CompositionLocalProvider(LocalSnackbarHostState provides snackbars) {
                    NavDisplay(
                        backStack = session.backStack,
                        onBack = { session.back() },
                        entryDecorators = listOf(rememberSessionEntryDecorator(session)),
                        entryProvider = { route -> NavEntry(route) { routeContent(it) } },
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

/** A placeholder for [route], until its feature screen is built. */
@Composable
internal fun PlaceholderRouteScreen(route: DernRoute) {
    when (route) {
        DernRoute.Vaults -> RootPlaceholder("Vaults", "Your vaults appear here.")
        DernRoute.Watchtower -> RootPlaceholder("Watchtower", "Weak, reused and exposed passwords appear here.")
        DernRoute.Generator -> RootPlaceholder("Generator", "Generate passwords and passphrases here.")
        DernRoute.Settings -> RootPlaceholder("Settings", "Account, security and appearance settings appear here.")
        is DernRoute.VaultItems -> RootPlaceholder("Items", "This vault's items appear here.")
        is DernRoute.Item -> RootPlaceholder("Item", "The item's details appear here.")
        is DernRoute.NewItem -> RootPlaceholder("New item", "The item editor appears here.")
        DernRoute.Import -> RootPlaceholder("Import & Backup", "Import from 1Password and other managers here.")
    }
}

private val DernTab.icon: ImageVector
    get() = when (this) {
        DernTab.Vaults -> Icons.Filled.Home
        DernTab.Watchtower -> Icons.Filled.Warning
        DernTab.Generator -> Icons.Filled.Build
        DernTab.Settings -> Icons.Filled.Settings
    }

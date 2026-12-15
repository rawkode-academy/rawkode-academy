package academy.rawkode.dern.root

import academy.rawkode.dern.feature.vaults.VaultItemsRoute
import academy.rawkode.dern.feature.vaults.VaultsHomeRoute
import academy.rawkode.dern.feature.vaults.VaultsNavigator
import academy.rawkode.dern.ui.navigation.DernRoute
import androidx.compose.runtime.Composable
import androidx.compose.runtime.remember

/**
 * Draws [route] with its feature's screen, or a placeholder while that
 * feature is not built or [dependencies] do not provide it (tests).
 */
@Composable
internal fun FeatureRouteScreen(route: DernRoute, session: SessionHolder, dependencies: RootDependencies) {
    val vaults = dependencies.vaults
    val navigator = remember(session) { SessionVaultsNavigator(session) }
    when {
        vaults != null && route == DernRoute.Vaults -> VaultsHomeRoute(vaults, navigator)
        vaults != null && route is DernRoute.VaultItems -> VaultItemsRoute(route.vault, vaults, navigator)
        else -> PlaceholderRouteScreen(route)
    }
}

/** The vaults screens' navigation, as pushes on [session]'s back stack. */
internal class SessionVaultsNavigator(private val session: SessionHolder) : VaultsNavigator {
    override fun openItems(vault: String?) = session.open(DernRoute.VaultItems(vault))

    override fun openItem(vault: String, itemId: String) = session.open(DernRoute.Item(vault, itemId))

    override fun newItem(vault: String) = session.open(DernRoute.NewItem(vault))

    override fun openImport() = session.open(DernRoute.Import)

    override fun onSessionExpired() {
        if (session.isActive) session.sessionExpired = true
    }
}

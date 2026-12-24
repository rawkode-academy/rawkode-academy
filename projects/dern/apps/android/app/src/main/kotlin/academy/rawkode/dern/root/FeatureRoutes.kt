package academy.rawkode.dern.root

import academy.rawkode.dern.feature.devices.DevicesAndSyncScreen
import academy.rawkode.dern.feature.generator.GeneratorRoute
import academy.rawkode.dern.feature.vaults.ItemDetailNavigator
import academy.rawkode.dern.feature.vaults.ItemDetailRoute
import academy.rawkode.dern.feature.vaults.ItemEditorNavigator
import academy.rawkode.dern.feature.vaults.ItemEditorRoute
import academy.rawkode.dern.feature.vaults.PasswordForLogin
import academy.rawkode.dern.feature.vaults.VaultItemsRoute
import academy.rawkode.dern.feature.vaults.VaultsHomeRoute
import academy.rawkode.dern.feature.vaults.VaultsNavigator
import academy.rawkode.dern.purge.PurgeRunner
import academy.rawkode.dern.recovery.ShamirScreen
import academy.rawkode.dern.security.SecretInput
import academy.rawkode.dern.transfer.TransferRoute
import academy.rawkode.dern.transfer.isTransferRoute
import academy.rawkode.dern.ui.navigation.DernRoute
import academy.rawkode.dern.ui.navigation.ItemShelf
import academy.rawkode.dern.watchtower.WatchtowerRoute
import androidx.compose.runtime.Composable
import androidx.compose.runtime.remember

/** The screen the unlocked graph shows for a route of [session]'s back stack. */
typealias RouteContent = @Composable (route: DernRoute, session: SessionHolder) -> Unit

/**
 * Draws [route] with its feature's screen, or a placeholder while that
 * feature is not built or [dependencies] do not provide it (tests).
 *
 * Every screen runs inside the route's session-scoped ViewModel store, and
 * cross-feature navigation pushes a route key onto [SessionHolder.backStack]:
 * features never depend on each other. [purgeRunner] is the activity's
 * purge summary holder, which runs the purge outside the session it ends.
 */
@Composable
internal fun FeatureRouteScreen(
    route: DernRoute,
    session: SessionHolder,
    dependencies: RootDependencies,
    purgeRunner: PurgeRunner? = null,
) {
    val vaults = dependencies.vaults
    val watchtower = dependencies.watchtowerAudits
    val generator = dependencies.generator
    val transfer = dependencies.transfer
    val devices = dependencies.devices
    val recoveryShares = dependencies.recoveryShares
    val clipboard = dependencies.sensitiveClipboard
    val itemDetail = dependencies.itemDetail
    val itemEditor = dependencies.itemEditor
    val purge = dependencies.purge
    val navigator = remember(session) { SessionVaultsNavigator(session) }
    when {
        vaults != null && route == DernRoute.Vaults -> VaultsHomeRoute(vaults, navigator)
        vaults != null && route is DernRoute.VaultItems -> VaultItemsRoute(route.vault, route.shelf, vaults, navigator)
        itemDetail != null && route is DernRoute.Item -> ItemDetailRoute(
            vault = route.vault,
            itemId = route.itemId,
            dependencies = itemDetail,
            navigator = remember(session, route) { SessionItemDetailNavigator(session, route) },
        )
        itemEditor != null && route is DernRoute.NewItem -> ItemEditorRoute(
            vault = route.vault,
            itemId = null,
            dependencies = itemEditor,
            navigator = remember(session, route) { SessionItemEditorNavigator(session, route) },
            takePassword = session::takePassword,
        )
        itemEditor != null && route is DernRoute.EditItem -> ItemEditorRoute(
            vault = route.vault,
            itemId = route.itemId,
            dependencies = itemEditor,
            navigator = remember(session, route) { SessionItemEditorNavigator(session, route) },
        )
        watchtower != null && route == DernRoute.Watchtower -> WatchtowerRoute(
            audits = watchtower,
            lock = dependencies.lockController,
            onOpenItem = { vault, item -> session.open(DernRoute.Item(vault, item)) },
            onUrgent = { session.watchtowerUrgent = it },
        )
        generator != null && route == DernRoute.Generator -> GeneratorRoute(
            dependencies = generator,
            onUseInLogin = { made ->
                session.openLoginWith(PasswordForLogin(SecretInput.adopt(made.value.toCharArray()), made.strength.level))
            },
        )
        route == DernRoute.Passkeys -> PasskeysRoute(
            service = dependencies.passkeys,
            transfers = dependencies.passkeyTransfers,
            onOpenReceived = { session.open(DernRoute.ReceivedPasskeys) },
        )
        route == DernRoute.ReceivedPasskeys -> ReceivedPasskeysRoute(
            service = dependencies.passkeys,
            transfers = dependencies.passkeyTransfers,
            onClose = { if (session.backStack.lastOrNull() == route) session.back() },
        )
        transfer != null && route.isTransferRoute -> TransferRoute(route, transfer, session::open)
        devices != null && route == DernRoute.DevicesSync -> DevicesAndSyncScreen(devices)
        recoveryShares != null && clipboard != null && route == DernRoute.RecoveryShares ->
            ShamirScreen(recoveryShares, clipboard)
        purge != null && purgeRunner != null && route == DernRoute.PdsPurge ->
            PdsPurgeRoute(purge, purgeRunner, onClose = { session.back() })
        else -> PlaceholderRouteScreen(route)
    }
}

/** The vaults screens' navigation, as pushes on [session]'s back stack. */
internal class SessionVaultsNavigator(private val session: SessionHolder) : VaultsNavigator {
    override fun openShelf(vault: String?, shelf: ItemShelf) = session.open(DernRoute.VaultItems(vault, shelf))

    override fun openItem(vault: String, itemId: String) = session.open(DernRoute.Item(vault, itemId))

    override fun newItem(vault: String) = session.open(DernRoute.NewItem(vault))

    override fun openImport() = session.open(DernRoute.Import)

    override fun onSessionExpired() {
        if (session.isActive) session.sessionExpired = true
    }
}

/** The item detail's navigation, as pushes and pops on [session]'s back stack. */
internal class SessionItemDetailNavigator(
    private val session: SessionHolder,
    private val route: DernRoute.Item,
) : ItemDetailNavigator {
    override fun editItem(vault: String, itemId: String) = session.open(DernRoute.EditItem(vault, itemId))

    override fun close() {
        // Only this item's own entry leaves; a screen opened on top stays.
        if (session.backStack.lastOrNull() == route) session.back()
    }

    override fun onSessionExpired() {
        if (session.isActive) session.sessionExpired = true
    }
}

/**
 * The item editor's navigation on [session]: it leaves only its own entry
 * ([route], a new item or an edit), and a save's notice goes to the shell,
 * which outlives the editor.
 */
internal class SessionItemEditorNavigator(
    private val session: SessionHolder,
    private val route: DernRoute,
) : ItemEditorNavigator {
    override fun close() {
        if (session.backStack.lastOrNull() == route) session.back()
    }

    override fun saved(notice: String) {
        if (!session.isActive) return
        session.notice = notice
        close()
    }

    override fun onSessionExpired() {
        if (session.isActive) session.sessionExpired = true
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
        is DernRoute.VaultItems -> RootPlaceholder(route.shelf.label, "Items you put away appear here.")
        is DernRoute.Item -> RootPlaceholder("Item", "The item's details appear here.")
        is DernRoute.NewItem -> RootPlaceholder("New item", "The item editor appears here.")
        is DernRoute.EditItem -> RootPlaceholder("Edit item", "The item editor appears here.")
        DernRoute.Import -> RootPlaceholder("Import", "Import from 1Password and other managers here.")
        DernRoute.Appearance -> RootPlaceholder("Appearance", "Colour mode and theme.")
        DernRoute.Locking -> RootPlaceholder("Locking", "When Dern locks, and how it unlocks.")
        DernRoute.Autofill -> RootPlaceholder("Autofill", "Filling in other apps and in browsers.")
        DernRoute.Account -> RootPlaceholder("Account", "The account signed in, and deleting its data.")
        DernRoute.Passkeys -> RootPlaceholder("Passkeys", "Your passkeys appear here.")
        DernRoute.ReceivedPasskeys -> RootPlaceholder("Received passkeys", "Choose where received passkeys go here.")
        DernRoute.ImportBackup -> RootPlaceholder("Import & Backup", "Import from other password managers and back up.")
        DernRoute.Backup -> RootPlaceholder("Backup", "Save an encrypted backup to a file, and restore one.")
        DernRoute.PlaintextExport -> RootPlaceholder("Plaintext export", "Export every item, unencrypted, to a file.")
        DernRoute.DevicesSync -> RootPlaceholder("Devices & Sync", "Enrolled devices, pairing and the outbox.")
        DernRoute.RecoveryShares -> RootPlaceholder("Recovery shares", "Split a secret into shares and recover it here.")
        DernRoute.PdsPurge -> RootPlaceholder("Delete all Dern data", "Delete this account's Dern records from its PDS.")
    }
}

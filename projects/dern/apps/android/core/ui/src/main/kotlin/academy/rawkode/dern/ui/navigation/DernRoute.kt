package academy.rawkode.dern.ui.navigation

/**
 * A screen of the unlocked app, as the session back stack holds it.
 *
 * Features never depend on each other, so every route key lives here and
 * a feature opens another feature's screen by pushing its key. A key holds
 * identifiers only (a vault ID, an item ID), never a secret or a decrypted
 * value: the back stack outlives a screen's state, and a lock empties it.
 */
sealed interface DernRoute {
    /** The vault list, the first screen after unlocking. */
    data object Vaults : DernRoute

    /** The Watchtower audit. */
    data object Watchtower : DernRoute

    /** The password and passphrase generator. */
    data object Generator : DernRoute

    /** The settings hub. */
    data object Settings : DernRoute
}

/** The unlocked app's top-level destinations, in the order the navigation shows them. */
enum class DernTab(val route: DernRoute, val label: String) {
    Vaults(DernRoute.Vaults, "Vaults"),
    Watchtower(DernRoute.Watchtower, "Watchtower"),
    Generator(DernRoute.Generator, "Generator"),
    Settings(DernRoute.Settings, "Settings"),
    ;

    companion object {
        /** The tab whose stack starts with [route], if any. */
        fun of(route: DernRoute?): DernTab? = entries.firstOrNull { it.route == route }
    }
}

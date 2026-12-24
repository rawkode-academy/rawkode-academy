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

    /** The items put away in [vault] (an `at:space/...` reference), or in every vault when `null`. */
    data class VaultItems(val vault: String?, val shelf: ItemShelf) : DernRoute

    /** One item's detail. */
    data class Item(val vault: String, val itemId: String) : DernRoute

    /** The editor for a new item in [vault], or in the first vault that takes one. */
    data class NewItem(val vault: String?) : DernRoute

    /** The editor for an existing item. */
    data class EditItem(val vault: String, val itemId: String) : DernRoute

    /** Importing from another password manager, a developer file or a backup. */
    data object Import : DernRoute

    /** Settings: colour mode, theme presets and website icons. */
    data object Appearance : DernRoute

    /** Settings: when Dern locks, how it unlocks, and what others may see of it. */
    data object Locking : DernRoute

    /** Settings: filling in other apps and in browsers. */
    data object Autofill : DernRoute

    /** Settings: the account, its trust anchor, and deleting its Dern data. */
    data object Account : DernRoute

    /** Settings: the passkeys Dern holds. */
    data object Passkeys : DernRoute

    /** Choosing a vault for each passkey another password manager sent. */
    data object ReceivedPasskeys : DernRoute

    /** Settings: Import & Backup, the list of the import, backup and plaintext export screens. */
    data object ImportBackup : DernRoute

    /** Saving an encrypted `.dern-backup` to a file, and restoring one. */
    data object Backup : DernRoute

    /** Exporting every item, unencrypted, to a file. */
    data object PlaintextExport : DernRoute

    /** Settings: recovery passkeys, enrolled devices, the outbox and members. */
    data object DevicesSync : DernRoute

    /** Deleting the account's Dern data from its PDS, from the Danger Zone. */
    data object PdsPurge : DernRoute

    /** Recovery shares (Shamir M-of-N): split a secret, recover it. Opened from Settings. */
    data object RecoveryShares : DernRoute
}

/** Where items that the vault list leaves out are kept. */
enum class ItemShelf(val label: String) {
    Archived("Archived"),
    Trash("Trash"),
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

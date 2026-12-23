package academy.rawkode.dern.feature.vaults

import academy.rawkode.dern.data.ContactPicker
import academy.rawkode.dern.data.SensitiveClipboard
import academy.rawkode.dern.ui.navigation.ItemShelf
import androidx.compose.ui.graphics.ImageBitmap
import kotlinx.coroutines.flow.StateFlow

/**
 * What the vaults screens need from the app. `:app` builds one over the
 * repository, the lock controller, the contact picker and the preferences.
 *
 * @property source the vaults, items and their changes.
 * @property lockEpoch the lock signal: every screen drops what it holds
 *   when it moves, before the session store is cleared.
 * @property contactPicker the system contact picker, for the contact card.
 * @property contactCardLinks where the contact card link is kept.
 * @property clipboard the copy API, for the copy buttons in the list and in search.
 * @property websiteIcon an item's website icon, `null` while icons are off;
 *   `null` itself draws monograms only.
 */
class VaultsDependencies(
    val source: VaultsSource,
    val lockEpoch: StateFlow<Long>,
    val contactPicker: ContactPicker,
    val contactCardLinks: ContactCardLinkStore,
    val clipboard: SensitiveClipboard,
    val websiteIcon: (suspend (vault: String, itemId: String) -> ImageBitmap?)? = null,
)

/**
 * Where the vaults screens lead. Route keys only: the shell pushes them on
 * the session back stack.
 */
interface VaultsNavigator {
    /** Opens what was put away on [shelf] in [vault], or in every vault when `null`. */
    fun openShelf(vault: String?, shelf: ItemShelf)

    /** Opens an item's detail. */
    fun openItem(vault: String, itemId: String)

    /** Opens the editor for a new item in [vault]. */
    fun newItem(vault: String)

    /** Opens Import & Backup ("Import from 1Password"). */
    fun openImport()

    /** A call failed because the stored sign-in expired: the shell offers to sign in again. */
    fun onSessionExpired()
}

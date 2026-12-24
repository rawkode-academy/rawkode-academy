package academy.rawkode.dern.root

import academy.rawkode.dern.feature.vaults.PasswordForLogin
import academy.rawkode.dern.ui.navigation.DernRoute
import academy.rawkode.dern.ui.navigation.LeaveGuards
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateListOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.compose.runtime.snapshots.SnapshotStateList
import androidx.lifecycle.ViewModelStore
import androidx.lifecycle.ViewModelStoreOwner

/**
 * One unlocked session: the store that owns every ViewModel holding
 * decrypted data, and the back stack of the unlocked graph.
 *
 * [RootViewModel] creates one on every unlock and account switch and owns
 * it, not composition, so it survives rotation and is torn down by [end]
 * even while the activity is stopped and nothing recomposes. Nothing in it
 * is ever written to instance state.
 *
 * @property epoch the lock epoch the session was unlocked in.
 * @property did the account the session belongs to.
 */
class SessionHolder(val epoch: Long, val did: String) : ViewModelStoreOwner {
    override val viewModelStore: ViewModelStore = ViewModelStore()

    /** The unlocked graph's back stack, starting at the vault list. Route keys only. */
    val backStack: SnapshotStateList<DernRoute> = mutableStateListOf(DernRoute.Vaults)

    /** False once [end] ran: nothing may be shown or created from this session again. */
    var isActive: Boolean by mutableStateOf(true)
        private set

    /**
     * The stored sign-in expired while unlocked. The shell shows the
     * banner that offers to sign in again; the root does not change.
     */
    var sessionExpired: Boolean by mutableStateOf(false)

    /**
     * The last Watchtower check found something to fix first: the tab says so.
     */
    var watchtowerUrgent: Boolean by mutableStateOf(false)

    /**
     * Whether this session already took the user to the passkeys that wait
     * for a vault; `null` until the shell first looked.
     */
    var passkeysOffered: Boolean? = null

    /** True while signing in again runs. */
    var signingIn: Boolean by mutableStateOf(false)

    /** Why signing in again failed, until the shell showed it. */
    var signInMessage: String? by mutableStateOf(null)

    /**
     * A notice for the shell's snackbar from a screen that just left, such
     * as the editor's "Saved on this device. Sync pending". Never a secret.
     */
    var notice: String? by mutableStateOf(null)

    /**
     * The screens holding navigation away from themselves (an editor with
     * unsaved changes). The shell's Back, the back gesture and the tabs go
     * through [LeaveGuards.leave]; a lock and [end] never ask.
     */
    val leaveGuards: LeaveGuards = LeaveGuards()

    /**
     * A generated password on its way to the new login opened for it. The
     * route holds no secret, so it waits here; [takePassword] hands it over
     * once and [end] wipes it.
     */
    private var passwordForLogin: PasswordForLogin? = null

    /** Opens a new login that starts with [password]. */
    fun openLoginWith(password: PasswordForLogin) {
        if (!isActive) return password.value.wipe()
        passwordForLogin?.value?.wipe()
        passwordForLogin = password
        open(DernRoute.NewItem(vault = null))
    }

    /** The password the new login being opened starts with, once. */
    fun takePassword(): PasswordForLogin? = passwordForLogin.also { passwordForLogin = null }

    /**
     * Ends the session: clears every session ViewModel (each drops its
     * decrypted state in `onCleared`) and empties the back stack. Main
     * thread; idempotent.
     */
    fun end() {
        if (!isActive) return
        isActive = false
        takePassword()?.value?.wipe()
        backStack.clear()
        viewModelStore.clear()
    }

    /** Shows [route], a tab's screen, as the only entry of the back stack. */
    fun selectTab(route: DernRoute) {
        if (!isActive) return
        if (backStack.size == 1 && backStack.first() == route) return
        backStack.clear()
        backStack.add(route)
    }

    /** Pushes [route] on top of the back stack. */
    fun open(route: DernRoute) {
        if (isActive) backStack.add(route)
    }

    /** Pops the top entry; the first entry stays. Returns whether one was popped. */
    fun back(): Boolean {
        if (!isActive || backStack.size <= 1) return false
        backStack.removeAt(backStack.lastIndex)
        return true
    }
}

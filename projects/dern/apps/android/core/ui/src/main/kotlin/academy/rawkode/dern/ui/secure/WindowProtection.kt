package academy.rawkode.dern.ui.secure

import androidx.compose.runtime.Immutable
import androidx.compose.runtime.compositionLocalOf
import androidx.compose.ui.window.SecureFlagPolicy

/**
 * What the Dern dialog, sheet and menu wrappers need to protect their own
 * windows. `:app` provides it from `LockController` and the activity
 * lifecycle; the default is the safe one.
 *
 * @property captureAllowed the user's screenshot opt-in for the main app. It
 *   resets on every lock. False keeps `FLAG_SECURE` on every window.
 * @property shieldVisible true while the app is not resumed (or not focused in
 *   multi-window): every window then draws the opaque privacy shield.
 * @property lockEpoch the lock counter. A window drawn after a lock that
 *   happened while it was open shows the shield until it is torn down.
 */
@Immutable
data class WindowProtection(
    val captureAllowed: Boolean = false,
    val shieldVisible: Boolean = false,
    val lockEpoch: Long = 0,
) {
    /** The explicit secure-flag policy for a Compose window: never `Inherit`. */
    val securePolicy: SecureFlagPolicy
        get() = if (captureAllowed) SecureFlagPolicy.SecureOff else SecureFlagPolicy.SecureOn
}

/** The window protection in effect; secure and unshielded unless `:app` says otherwise. */
val LocalWindowProtection = compositionLocalOf { WindowProtection() }

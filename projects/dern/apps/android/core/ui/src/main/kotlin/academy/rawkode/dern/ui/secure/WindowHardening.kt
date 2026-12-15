package academy.rawkode.dern.ui.secure

import android.os.Build
import android.view.View
import android.view.ViewGroup
import android.view.Window
import android.view.WindowManager
import android.view.accessibility.AccessibilityEvent
import androidx.annotation.RequiresApi
import androidx.compose.runtime.Composable
import androidx.compose.runtime.SideEffect
import androidx.compose.ui.platform.LocalView
import androidx.compose.ui.window.DialogWindowProvider

/**
 * Hardens [window]: `FLAG_SECURE` unless [captureAllowed], other apps'
 * overlays hidden while it is visible (API 31+), and the decor view hardened
 * as in [hardenView].
 */
fun hardenWindow(window: Window, captureAllowed: Boolean) {
    if (captureAllowed) {
        window.clearFlags(WindowManager.LayoutParams.FLAG_SECURE)
    } else {
        window.addFlags(WindowManager.LayoutParams.FLAG_SECURE)
    }
    if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.S) {
        window.setHideOverlayWindows(true)
    }
    hardenView(window.decorView)
}

/**
 * Drops touches that arrive while another app's window covers this one
 * (tapjacking), keeps the view tree out of autofill (Dern never fills
 * itself or offers its fields to another provider), and on API 34+ lets only
 * accessibility tools (TalkBack, Switch Access) read it.
 *
 * The view flag covers views and the events they send, but Compose sends
 * its semantics nodes' events itself and overwrites their flag with the
 * node's own `isSensitiveData`, which is false almost everywhere. A view
 * group therefore also marks every event that passes up through it.
 */
fun hardenView(view: View) {
    view.filterTouchesWhenObscured = true
    view.importantForAutofill = View.IMPORTANT_FOR_AUTOFILL_NO_EXCLUDE_DESCENDANTS
    if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.UPSIDE_DOWN_CAKE) {
        view.setAccessibilityDataSensitive(View.ACCESSIBILITY_DATA_SENSITIVE_YES)
        // Never replaces a delegate the view already has (Compose's own).
        if (view is ViewGroup && view.accessibilityDelegate == null) {
            view.accessibilityDelegate = SensitiveAccessibilityEvents
        }
    }
}

/**
 * Marks every accessibility event a descendant sends as data sensitive, so
 * the system delivers it only to accessibility tools.
 */
@RequiresApi(Build.VERSION_CODES.UPSIDE_DOWN_CAKE)
internal object SensitiveAccessibilityEvents : View.AccessibilityDelegate() {
    override fun onRequestSendAccessibilityEvent(host: ViewGroup, child: View, event: AccessibilityEvent): Boolean {
        event.setAccessibilityDataSensitive(true)
        return super.onRequestSendAccessibilityEvent(host, child, event)
    }
}

/**
 * Hardens the window that hosts [view]: a dialog or sheet window through its
 * [DialogWindowProvider], or a popup (menus) through its root view's
 * `WindowManager.LayoutParams`. A popup has no `Window` of its own, so other
 * apps' overlays stay hidden by the activity window beneath it, which is
 * always visible while the popup is.
 */
internal fun hardenHostWindow(view: View, captureAllowed: Boolean) {
    val window = view.dialogWindow()
    if (window != null) {
        hardenWindow(window, captureAllowed)
        return
    }
    val root = view.rootView
    hardenView(root)
    val params = root.layoutParams as? WindowManager.LayoutParams ?: return
    val secure = WindowManager.LayoutParams.FLAG_SECURE
    val flags = if (captureAllowed) params.flags and secure.inv() else params.flags or secure
    if (flags != params.flags) {
        params.flags = flags
        if (root.isAttachedToWindow) {
            root.context.getSystemService(WindowManager::class.java).updateViewLayout(root, params)
        }
    }
}

private fun View.dialogWindow(): Window? {
    var current: Any? = this
    while (current is View) {
        if (current is DialogWindowProvider) return current.window
        current = current.parent
    }
    return null
}

/**
 * Re-applies [hardenHostWindow] to the window this composable is drawn in
 * after every composition, so a policy change (a lock resets the screenshot
 * opt-in) reaches windows that are already open.
 */
@Composable
internal fun HardenHostWindow(captureAllowed: Boolean) {
    val view = LocalView.current
    SideEffect { hardenHostWindow(view, captureAllowed) }
}

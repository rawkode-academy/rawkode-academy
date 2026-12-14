package academy.rawkode.dern.ui.secure

import androidx.compose.runtime.staticCompositionLocalOf
import androidx.compose.ui.Modifier
import androidx.compose.ui.input.key.onPreviewKeyEvent
import androidx.compose.ui.input.pointer.PointerEventPass
import androidx.compose.ui.input.pointer.pointerInput

/**
 * Reports user activity to the session clock in Rust (`recordActivity`),
 * which keeps the idle auto-lock from firing while the user works. `:app`
 * throttles the calls; the UI reports every touch, key and keystroke.
 *
 * Touches in a dialog, sheet or menu window never reach the activity's
 * `dispatchTouchEvent`, and soft-keyboard input never reaches
 * `dispatchKeyEvent`, so the Dern wrappers and text fields report their own.
 */
fun interface SessionActivity {
    /** The user did something. */
    fun recordActivity()

    companion object {
        /** Reports nowhere: previews, tests and the autofill sheets (which must never extend the session). */
        val None: SessionActivity = SessionActivity { }
    }
}

/** The session activity sink in effect. */
val LocalSessionActivity = staticCompositionLocalOf { SessionActivity.None }

/**
 * Reports every pointer event and key event inside this element to
 * [activity], without consuming them.
 */
fun Modifier.reportSessionActivity(activity: SessionActivity): Modifier = this
    .pointerInput(activity) {
        awaitPointerEventScope {
            while (true) {
                awaitPointerEvent(PointerEventPass.Initial)
                activity.recordActivity()
            }
        }
    }
    .onPreviewKeyEvent {
        activity.recordActivity()
        false
    }

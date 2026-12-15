package academy.rawkode.dern

import android.content.BroadcastReceiver
import android.content.Context
import android.content.Intent

/**
 * Receives AlarmManager deadlines for auto-lock and sensitive clipboard wipe.
 *
 * With Rust owning the session, the auto-lock alarm asks Rust for the
 * session state, which locks when the deadline passed (the lazy check), and
 * keeps the process alive until Rust answered and the next wake-up is armed.
 * A legacy client checks Kotlin's own deadline. The clipboard alarm has
 * Rust expire the secret clip on a session client, and clears
 * [DernClipboard]'s own clip on a legacy one.
 */
class AutoLockReceiver : BroadcastReceiver() {
    override fun onReceive(context: Context, intent: Intent?) {
        val app = context.applicationContext as? DernApplication ?: return
        when (intent?.action) {
            ACTION_AUTO_LOCK -> if (app.rustOwnsSession) {
                // Null only when called outside a broadcast, as tests do.
                val pending: PendingResult? = goAsync()
                app.checkSessionDeadline { pending?.finish() }
            } else {
                app.checkAutoLockDeadline()
            }
            ACTION_CLEAR_CLIPBOARD -> if (app.rustOwnsSession) {
                // Rust's record of the clip outlives the process: Rust asks
                // the sink who owns the clip and clears through it.
                val pending: PendingResult? = goAsync()
                app.expireClipboard { pending?.finish() }
            } else {
                intent?.let { DernClipboard.clearFromAlarm(app, it) }
            }
        }
    }

    companion object {
        const val ACTION_AUTO_LOCK = "academy.rawkode.dern.ACTION_AUTO_LOCK"
        const val ACTION_CLEAR_CLIPBOARD = "academy.rawkode.dern.ACTION_CLEAR_CLIPBOARD"
    }
}

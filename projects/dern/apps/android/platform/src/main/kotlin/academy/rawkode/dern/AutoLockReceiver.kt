package academy.rawkode.dern

import android.content.BroadcastReceiver
import android.content.Context
import android.content.Intent

/** Receives AlarmManager deadlines for auto-lock and sensitive clipboard wipe. */
class AutoLockReceiver : BroadcastReceiver() {
    override fun onReceive(context: Context, intent: Intent?) {
        val app = context.applicationContext as? DernApplication ?: return
        when (intent?.action) {
            ACTION_AUTO_LOCK -> app.checkAutoLockDeadline()
            ACTION_CLEAR_CLIPBOARD -> intent?.let { DernClipboard.clearFromAlarm(app, it) }
        }
    }

    companion object {
        const val ACTION_AUTO_LOCK = "academy.rawkode.dern.ACTION_AUTO_LOCK"
        const val ACTION_CLEAR_CLIPBOARD = "academy.rawkode.dern.ACTION_CLEAR_CLIPBOARD"
    }
}

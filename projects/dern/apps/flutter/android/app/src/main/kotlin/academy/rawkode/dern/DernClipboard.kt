package academy.rawkode.dern

import android.app.AlarmManager
import android.app.PendingIntent
import android.content.ClipData
import android.content.ClipDescription
import android.content.ClipboardManager
import android.content.Context
import android.content.Intent
import android.os.Build
import android.os.Handler
import android.os.Looper
import android.os.PersistableBundle
import android.os.SystemClock
import android.widget.Toast
import java.security.MessageDigest

/**
 * Copies secrets to the clipboard and ensures they are cleared after their TTL
 * (default 60 seconds) or immediately on lock, including on Android 10–15 where
 * background apps cannot read [ClipboardManager.getPrimaryClip].
 */
object DernClipboard {
    private const val DEFAULT_CLEAR_MS = 60_000L
    private const val REQUEST_CLEAR_CLIPBOARD = 9002
    private const val EXTRA_COPIED_WALL_TIME_MS = "academy.rawkode.dern.extra.COPIED_WALL_TIME_MS"

    private val lock = Any()
    private val handler = Handler(Looper.getMainLooper())
    private var clearRunnable: Runnable? = null

    @Volatile
    private var sensitiveDigest: ByteArray? = null

    @Volatile
    private var copiedWallTimeMs: Long = 0L

    @Volatile
    private var clearDeadlineMs: Long = 0L

    fun copy(
        context: Context,
        value: String,
        sensitive: Boolean,
        label: String = "Dern",
        ttlMs: Long = DEFAULT_CLEAR_MS,
        showPreTiramisuToast: Boolean = false,
    ) {
        val clipboard = context.getSystemService(ClipboardManager::class.java) ?: return
        val clip = ClipData.newPlainText(label, value)
        if (sensitive) {
            clip.description.extras = PersistableBundle().apply {
                if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.TIRAMISU) {
                    putBoolean(ClipDescription.EXTRA_IS_SENSITIVE, true)
                } else {
                    putBoolean("android.content.extra.IS_SENSITIVE", true)
                }
            }
        }
        clipboard.setPrimaryClip(clip)
        if (sensitive) {
            val effectiveTtlMs = ttlMs.coerceAtLeast(5_000L)
            val appCtx = context.applicationContext
            val digest = sha256(value)
            val nowWall = System.currentTimeMillis()
            val deadline = SystemClock.elapsedRealtime() + effectiveTtlMs
            synchronized(lock) {
                sensitiveDigest = digest
                copiedWallTimeMs = nowWall
                clearDeadlineMs = deadline
                clearRunnable?.let { handler.removeCallbacks(it) }
                val r = Runnable { clearIfExpired(appCtx) }
                clearRunnable = r
                handler.postDelayed(r, effectiveTtlMs)
            }
            scheduleAlarm(appCtx, deadline, nowWall)
        }
        if (showPreTiramisuToast && Build.VERSION.SDK_INT < Build.VERSION_CODES.TIRAMISU) {
            Toast.makeText(context, "Copied", Toast.LENGTH_SHORT).show()
        }
    }

    /** Clears the clipboard if our pending secret deadline has elapsed. */
    fun clearIfExpired(context: Context) {
        val deadline = clearDeadlineMs
        if (deadline > 0L && SystemClock.elapsedRealtime() >= deadline) {
            clearIfSensitive(context)
        }
    }

    /**
     * Handles the wipe alarm. The alarm outlives the process, so when Android
     * killed Dern after the copy, the in-memory state is gone. The alarm then
     * carries the copy time, and the clipboard is cleared if it still holds a
     * clip from that copy or earlier, or if its description is unreadable.
     */
    fun clearFromAlarm(context: Context, intent: Intent) {
        if (clearDeadlineMs > 0L) {
            clearIfExpired(context)
            return
        }
        val copiedAtWall = intent.getLongExtra(EXTRA_COPIED_WALL_TIME_MS, 0L)
        if (copiedAtWall <= 0L) return
        val clipboard = context.getSystemService(ClipboardManager::class.java) ?: return
        val clipTimestamp = runCatching { clipboard.primaryClipDescription?.timestamp }.getOrNull()
        if (clipIsFromCopy(clipTimestamp, copiedAtWall)) {
            runCatching { clipboard.clearPrimaryClip() }
        }
    }

    /**
     * Clears the clipboard if Dern currently holds a pending sensitive copy.
     *
     * On Android 10+, background apps receive `null` from `primaryClip` and
     * `primaryClipDescription`: in that case we clear unconditionally rather
     * than leaving the secret on the clipboard indefinitely.
     */
    fun clearIfSensitive(context: Context) {
        val expectedDigest: ByteArray
        val copiedAtWall: Long
        synchronized(lock) {
            expectedDigest = sensitiveDigest ?: return
            copiedAtWall = copiedWallTimeMs
            sensitiveDigest = null
            copiedWallTimeMs = 0L
            clearDeadlineMs = 0L
            clearRunnable?.let { handler.removeCallbacks(it) }
            clearRunnable = null
        }
        cancelAlarm(context.applicationContext)

        val clipboard = context.getSystemService(ClipboardManager::class.java) ?: return
        val current = runCatching { clipboard.primaryClip }.getOrNull()
        val shouldClear = if (current != null && current.itemCount > 0) {
            val text = current.getItemAt(0).text?.toString()
            text != null && MessageDigest.isEqual(sha256(text), expectedDigest)
        } else {
            val clipTimestamp = runCatching { clipboard.primaryClipDescription?.timestamp }.getOrNull()
            // Null description in background (Android 10+ restriction) -> clear.
            clipIsFromCopy(clipTimestamp, copiedAtWall)
        }
        if (shouldClear) {
            runCatching { clipboard.clearPrimaryClip() }
        }
    }

    private fun scheduleAlarm(context: Context, deadlineMs: Long, copiedAtWall: Long) {
        val am = context.getSystemService(AlarmManager::class.java) ?: return
        am.setAndAllowWhileIdle(
            AlarmManager.ELAPSED_REALTIME,
            deadlineMs,
            alarmIntent(context, copiedAtWall),
        )
    }

    private fun cancelAlarm(context: Context) {
        val am = context.getSystemService(AlarmManager::class.java) ?: return
        am.cancel(alarmIntent(context))
    }

    private fun alarmIntent(context: Context, copiedAtWall: Long = 0L): PendingIntent {
        val intent = Intent(context, AutoLockReceiver::class.java).apply {
            action = AutoLockReceiver.ACTION_CLEAR_CLIPBOARD
            // Only the copy time, never the secret or its digest.
            if (copiedAtWall > 0L) putExtra(EXTRA_COPIED_WALL_TIME_MS, copiedAtWall)
        }
        return PendingIntent.getBroadcast(
            context,
            REQUEST_CLEAR_CLIPBOARD,
            intent,
            PendingIntent.FLAG_UPDATE_CURRENT or PendingIntent.FLAG_IMMUTABLE,
        )
    }

    private fun sha256(value: String): ByteArray =
        MessageDigest.getInstance("SHA-256").digest(value.toByteArray(Charsets.UTF_8))
}

/** Allowed lag between the copy and the timestamp the system gives the clip. */
private const val CLIP_TIMESTAMP_SLACK_MS = 1_500L

/**
 * Whether the current clip may be the secret Dern copied at [copiedAtWall].
 * An unreadable timestamp (a background read on Android 10+) counts as yes, so
 * the secret is never left behind; a later clip belongs to someone else.
 */
internal fun clipIsFromCopy(clipTimestamp: Long?, copiedAtWall: Long): Boolean =
    clipTimestamp == null || clipTimestamp <= copiedAtWall + CLIP_TIMESTAMP_SLACK_MS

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
            scheduleAlarm(appCtx, deadline)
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
            clipTimestamp == null || clipTimestamp <= copiedAtWall + 1_500L
        }
        if (shouldClear) {
            runCatching { clipboard.clearPrimaryClip() }
        }
    }

    private fun scheduleAlarm(context: Context, deadlineMs: Long) {
        val am = context.getSystemService(AlarmManager::class.java) ?: return
        am.setAndAllowWhileIdle(AlarmManager.ELAPSED_REALTIME, deadlineMs, alarmIntent(context))
    }

    private fun cancelAlarm(context: Context) {
        val am = context.getSystemService(AlarmManager::class.java) ?: return
        am.cancel(alarmIntent(context))
    }

    private fun alarmIntent(context: Context): PendingIntent {
        val intent = Intent(context, AutoLockReceiver::class.java).apply {
            action = AutoLockReceiver.ACTION_CLEAR_CLIPBOARD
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

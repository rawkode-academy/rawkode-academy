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
 * or immediately on lock, including on Android 10–15 where background apps
 * cannot read [ClipboardManager.getPrimaryClip].
 *
 * Two callers:
 * - the native app registers it as Rust's clipboard sink ([writeForSink],
 *   [ownership], [clearForSink]): Rust owns the policy, the TTL and the
 *   record, and this object only writes, answers who owns the clip and
 *   clears. Its own digest still decides ownership while the process
 *   lives, and its timer and process-death alarm ask Rust to expire the
 *   clip ([onSinkClipDue]), as defence in depth;
 * - the Flutter app and the autofill sheets copy with [copy], which keeps
 *   its own 60 second deadline, until they move to the sink.
 */
object DernClipboard {
    private const val DEFAULT_CLEAR_MS = 60_000L
    private const val SINK_LABEL = "Dern"

    /** A sink token holding the system's stamp of the clip. */
    private const val STAMPED_TOKEN = "s"

    /** A sink token holding the wall time of the write, the stamp being unreadable. */
    private const val WALL_TIME_TOKEN = "w"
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

    /**
     * What the sink's timer and alarm run when a clip Rust asked to expire
     * is due: the runtime asks Rust to expire it. Null for [copy], whose
     * own deadline clears.
     */
    @Volatile
    private var onSinkClipDue: (() -> Unit)? = null

    /** Whether the last secret clip was written for Rust's sink. */
    @Volatile
    private var writtenForSink: Boolean = false

    /** The wall time (ms) of the live secret clip as the system stamped it, or 0. */
    @Volatile
    private var sinkToken: Long = 0L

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
        if (sensitive) clip.description.extras = sensitiveExtras()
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
                writtenForSink = false
                sinkToken = 0L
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

    /**
     * Rust's sink `write`: puts [value] on the clipboard, marked sensitive
     * when [sensitive]. For a sensitive clip it keeps the value's digest and
     * arms a timer and a process-death alarm for [expiresInMs] that run
     * [onDue] (the runtime then asks Rust to expire the clip, and Rust asks
     * [ownership] and calls [clearForSink]). Returns the token Rust keeps in
     * its record: `s` and the wall time the system stamped on the clip, or,
     * when the stamp cannot be read, `w` and the wall time of the write. A non-sensitive write leaves the state of a live
     * secret clip alone, so its wipe still runs and finds the clip replaced.
     */
    fun writeForSink(
        context: Context,
        value: String,
        sensitive: Boolean,
        expiresInMs: Long?,
        onDue: () -> Unit,
    ): String? {
        val clipboard = context.getSystemService(ClipboardManager::class.java)
            ?: throw IllegalStateException("no clipboard service")
        val clip = ClipData.newPlainText(SINK_LABEL, value)
        if (sensitive) clip.description.extras = sensitiveExtras()
        val nowWall = System.currentTimeMillis()
        clipboard.setPrimaryClip(clip)
        if (!sensitive) return null
        val stamped = runCatching { clipboard.primaryClipDescription?.timestamp }.getOrNull()?.takeIf { it > 0L }
        val token = stamped ?: nowWall
        val appCtx = context.applicationContext
        val digest = sha256(value)
        val deadline = expiresInMs?.let { SystemClock.elapsedRealtime() + it }
        synchronized(lock) {
            sensitiveDigest = digest
            copiedWallTimeMs = token
            clearDeadlineMs = deadline ?: 0L
            writtenForSink = true
            sinkToken = token
            onSinkClipDue = onDue
            clearRunnable?.let { handler.removeCallbacks(it) }
            clearRunnable = null
            if (expiresInMs != null) {
                val r = Runnable { onDue() }
                clearRunnable = r
                handler.postDelayed(r, expiresInMs)
            }
        }
        if (deadline != null) scheduleAlarm(appCtx, deadline, token)
        return if (stamped != null) "$STAMPED_TOKEN$stamped" else "$WALL_TIME_TOKEN$nowWall"
    }

    /**
     * Rust's sink `ownership`: whether the clipboard still holds the clip
     * whose write returned [token]. While this process holds the clip's
     * digest and can read the clipboard (in the foreground), the digest
     * decides. Otherwise the clip's timestamp does: later than the token
     * means the user or another app replaced it. When neither can be read
     * (Android 10+ hides the clipboard from background apps), or there is
     * no token (the process died before the write returned), the answer is
     * [ClipOwnership.Unknown], and Rust's wipe clears.
     */
    fun ownership(context: Context, token: String?): ClipOwnership {
        val stamped = token?.startsWith(STAMPED_TOKEN) == true
        val copiedAt = token?.drop(1)?.toLongOrNull()
            ?.takeIf { stamped || token.startsWith(WALL_TIME_TOKEN) }
            ?: return ClipOwnership.Unknown
        val clipboard = context.getSystemService(ClipboardManager::class.java) ?: return ClipOwnership.Unknown
        val expectedDigest = synchronized(lock) { sensitiveDigest.takeIf { writtenForSink && sinkToken == copiedAt } }
        val current = runCatching { clipboard.primaryClip }.getOrNull()
        if (expectedDigest != null && current != null) {
            val text = if (current.itemCount > 0) current.getItemAt(0).text?.toString() else null
            return if (text != null && MessageDigest.isEqual(sha256(text), expectedDigest)) {
                ClipOwnership.Owned
            } else {
                ClipOwnership.NotOwned
            }
        }
        val clipTimestamp = runCatching { clipboard.primaryClipDescription?.timestamp }.getOrNull()
            ?.takeIf { it > 0L }
            ?: return ClipOwnership.Unknown
        // The system's own stamp identifies the clip exactly; a wall time
        // taken before the write allows for the system's lag.
        val ours = if (stamped) clipTimestamp == copiedAt else clipIsFromCopy(clipTimestamp, copiedAt)
        return if (ours) ClipOwnership.Owned else ClipOwnership.NotOwned
    }

    /**
     * Rust's sink `clear`: clears the clipboard and forgets the secret
     * clip, its timer and its alarm. Rust asked [ownership] first. Throws
     * when the clipboard refuses, so Rust keeps its record and retries.
     */
    fun clearForSink(context: Context) {
        forgetSecretClip(context.applicationContext)
        val clipboard = context.getSystemService(ClipboardManager::class.java)
            ?: throw IllegalStateException("no clipboard service")
        clipboard.clearPrimaryClip()
    }

    /** Forgets the live secret clip's digest, timer and alarm without touching the clipboard. */
    private fun forgetSecretClip(context: Context) {
        synchronized(lock) {
            sensitiveDigest = null
            copiedWallTimeMs = 0L
            clearDeadlineMs = 0L
            writtenForSink = false
            sinkToken = 0L
            onSinkClipDue = null
            clearRunnable?.let { handler.removeCallbacks(it) }
            clearRunnable = null
        }
        cancelAlarm(context)
    }

    /**
     * Whether the sink holds a secret clip whose deadline passed, so the
     * runtime should ask Rust to expire it now.
     */
    fun sinkClipDue(): Boolean {
        val deadline = clearDeadlineMs
        return writtenForSink && deadline > 0L && SystemClock.elapsedRealtime() >= deadline
    }

    /** Clears the clipboard if our pending secret deadline has elapsed. */
    fun clearIfExpired(context: Context) {
        val deadline = clearDeadlineMs
        if (deadline > 0L && SystemClock.elapsedRealtime() >= deadline) {
            val onDue = onSinkClipDue
            // Rust owns a sink clip's expiry: ask it, and it clears through
            // the sink; a copy() clip clears here.
            if (writtenForSink && onDue != null) onDue() else clearIfSensitive(context)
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
            writtenForSink = false
            sinkToken = 0L
            onSinkClipDue = null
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

    /** Marks a clip sensitive for the keyboard, the clipboard preview and its history. */
    private fun sensitiveExtras(): PersistableBundle = PersistableBundle().apply {
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.TIRAMISU) {
            putBoolean(ClipDescription.EXTRA_IS_SENSITIVE, true)
        } else {
            putBoolean("android.content.extra.IS_SENSITIVE", true)
        }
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

/** Who owns the clipboard now, as [DernClipboard.ownership] sees it; Rust's `ClipboardOwnership`. */
enum class ClipOwnership {
    /** It still holds the clip Dern wrote. */
    Owned,

    /** The user or another app replaced it. */
    NotOwned,

    /** The platform cannot tell. */
    Unknown,
}

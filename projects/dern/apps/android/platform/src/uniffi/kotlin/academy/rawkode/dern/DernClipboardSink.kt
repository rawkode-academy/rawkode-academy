package academy.rawkode.dern

import academy.rawkode.dern.core.ClipboardOwnership
import academy.rawkode.dern.core.ClipboardSink
import academy.rawkode.dern.core.ClipboardSinkException
import academy.rawkode.dern.core.ClipboardSinkRecord
import android.content.Context
import kotlinx.coroutines.CancellationException

/**
 * [DernClipboard] as Rust's clipboard sink (WP-C3). Rust decides whether a
 * copy is a secret, keeps the record and the TTL, and calls this sink to
 * write, to ask who owns the clip and to clear it. Called on Rust's worker
 * threads while Rust holds the client's clipboard state, so nothing here
 * calls back into the client: [onDue] (Rust's `expireClipboard`) runs later,
 * from [DernClipboard]'s timer or alarm.
 *
 * Every failure reaches Rust as [ClipboardSinkException.Failed] with a
 * fixed reason, never the clipboard's own message.
 */
class DernClipboardSink(
    private val context: Context,
    private val onDue: () -> Unit,
) : ClipboardSink {
    /**
     * Writes [value], marked `EXTRA_IS_SENSITIVE` when [sensitive]. Android
     * has no local-only clipboard, so [localOnly] needs nothing more than
     * the sensitive flag, which keeps the clip out of cross-device sharing
     * and the clipboard preview.
     */
    override fun write(value: String, sensitive: Boolean, localOnly: Boolean, expiresInSecs: ULong?): String? =
        sinkCall("write") {
            DernClipboard.writeForSink(context, value, sensitive, expiresInSecs?.let(::secondsToMillis), onDue)
        }

    override fun ownership(record: ClipboardSinkRecord): ClipboardOwnership = sinkCall("ownership") {
        when (DernClipboard.ownership(context, record.platformToken)) {
            ClipOwnership.Owned -> ClipboardOwnership.OWNED
            ClipOwnership.NotOwned -> ClipboardOwnership.NOT_OWNED
            ClipOwnership.Unknown -> ClipboardOwnership.UNKNOWN
        }
    }

    override fun clear() = sinkCall("clear") { DernClipboard.clearForSink(context) }

    private inline fun <T> sinkCall(operation: String, block: () -> T): T = try {
        block()
    } catch (e: CancellationException) {
        throw e
    } catch (_: Exception) {
        throw ClipboardSinkException.Failed("the clipboard refused to $operation")
    }

    private companion object {
        const val MILLIS_PER_SECOND = 1_000L

        fun secondsToMillis(seconds: ULong): Long =
            seconds.coerceAtMost((Long.MAX_VALUE / MILLIS_PER_SECOND).toULong()).toLong() * MILLIS_PER_SECOND
    }
}

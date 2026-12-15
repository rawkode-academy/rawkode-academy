package academy.rawkode.dern.adapters

import academy.rawkode.dern.data.ClientHandle
import academy.rawkode.dern.data.SessionActivity
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.CoroutineDispatcher
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.launch
import java.util.concurrent.atomic.AtomicLong

/**
 * [SessionActivity] over `DernClient.recordActivity`, sent at most once per
 * [intervalMillis], off the caller's thread: touches and keystrokes arrive
 * far more often than the idle deadline needs.
 */
class ThrottledSessionActivity(
    private val handle: ClientHandle,
    private val scope: CoroutineScope,
    private val io: CoroutineDispatcher,
    private val intervalMillis: Long = DEFAULT_INTERVAL_MILLIS,
    private val clock: () -> Long = System::nanoTime,
) : SessionActivity {
    private val lastSentNanos = AtomicLong(Long.MIN_VALUE)

    override fun recordActivity() {
        val now = clock()
        val last = lastSentNanos.get()
        val due = last == Long.MIN_VALUE || now - last >= intervalMillis * NANOS_PER_MILLI
        if (!due || !lastSentNanos.compareAndSet(last, now)) return
        scope.launch(io) {
            try {
                handle.client().recordActivity()
            } catch (e: CancellationException) {
                throw e
            } catch (_: Exception) {
                // A locked or failing client has no deadline to move.
            }
        }
    }

    companion object {
        /** At most one report per second. */
        const val DEFAULT_INTERVAL_MILLIS = 1_000L
        private const val NANOS_PER_MILLI = 1_000_000L
    }
}

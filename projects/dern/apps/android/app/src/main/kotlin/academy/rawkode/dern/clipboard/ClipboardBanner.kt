package academy.rawkode.dern.clipboard

import academy.rawkode.dern.data.DernFailure
import academy.rawkode.dern.data.SensitiveClipboard
import android.os.SystemClock
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.collectAsState
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableLongStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.rememberUpdatedState
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.unit.dp
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.delay
import kotlinx.coroutines.launch

/** The test tag of the clipboard countdown. */
const val CLIPBOARD_BANNER_TAG = "clipboard-banner"

/** The label of the banner's wipe action. */
const val WIPE_NOW_LABEL = "Wipe now"

/** The banner's text for [seconds] left. */
fun clipboardCountdownText(seconds: Long): String = "Clipboard clears in ${seconds}s"

/**
 * The clipboard countdown over [clipboard]: shown while a secret clip is
 * live, counting down Rust's TTL. "Wipe now" clears it; at zero it has
 * Rust expire the clip, which also ends the countdown.
 */
@Composable
fun SensitiveClipboardBanner(clipboard: SensitiveClipboard, now: () -> Long = SystemClock::elapsedRealtime) {
    val expiry by clipboard.expiry.collectAsState()
    val scope = rememberCoroutineScope()
    fun run(action: suspend () -> Unit) {
        scope.launch {
            try {
                action()
            } catch (e: CancellationException) {
                throw e
            } catch (_: DernFailure) {
                // Locked: the lock wiped the clip and ended the countdown.
            }
        }
    }
    ClipboardBanner(
        expiry = expiry,
        now = now,
        onWipeNow = { run { clipboard.clearNow() } },
        onDue = { run { clipboard.refresh() } },
    )
}

/**
 * "Clipboard clears in Ns · Wipe now" while [expiry] (a [now] millisecond)
 * is set, and nothing otherwise. [onDue] runs once when the count reaches
 * zero.
 */
@Composable
fun ClipboardBanner(expiry: Long?, now: () -> Long, onWipeNow: () -> Unit, onDue: () -> Unit) {
    val deadline = expiry ?: return
    val currentNow by rememberUpdatedState(now)
    val currentOnDue by rememberUpdatedState(onDue)
    var seconds by remember(deadline) { mutableLongStateOf(secondsUntil(deadline, now())) }
    LaunchedEffect(deadline) {
        while (true) {
            seconds = secondsUntil(deadline, currentNow())
            if (seconds <= 0L) {
                currentOnDue()
                break
            }
            // Wake on the next whole second of the countdown.
            delay(((deadline - currentNow()) % MILLIS_PER_SECOND).let { if (it <= 0L) MILLIS_PER_SECOND else it })
        }
    }
    Surface(
        color = MaterialTheme.colorScheme.secondaryContainer,
        modifier = Modifier.fillMaxWidth().testTag(CLIPBOARD_BANNER_TAG),
    ) {
        Row(
            modifier = Modifier.padding(horizontal = 16.dp, vertical = 4.dp),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            Text(
                text = clipboardCountdownText(seconds),
                color = MaterialTheme.colorScheme.onSecondaryContainer,
                style = MaterialTheme.typography.bodyMedium,
                modifier = Modifier.weight(1f),
            )
            TextButton(onClick = onWipeNow) { Text(WIPE_NOW_LABEL) }
        }
    }
}

private const val MILLIS_PER_SECOND = 1_000L

/** Whole seconds left until [deadline], rounded up, never negative. */
internal fun secondsUntil(deadline: Long, now: Long): Long =
    ((deadline - now + MILLIS_PER_SECOND - 1) / MILLIS_PER_SECOND).coerceAtLeast(0L)

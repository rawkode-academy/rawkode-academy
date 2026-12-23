package academy.rawkode.dern.clipboard

import academy.rawkode.dern.core.SecretCopyKind
import academy.rawkode.dern.core.TotpCode
import academy.rawkode.dern.data.CopiedClip
import academy.rawkode.dern.data.DernFailure
import academy.rawkode.dern.data.ItemReference
import academy.rawkode.dern.data.SensitiveClipboard
import academy.rawkode.dern.ui.icons.DernIcons
import academy.rawkode.dern.ui.theme.mono
import android.os.SystemClock
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.Button
import androidx.compose.material3.ButtonDefaults
import androidx.compose.material3.Icon
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.collectAsState
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableLongStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.rememberUpdatedState
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.semantics.LiveRegionMode
import androidx.compose.ui.semantics.liveRegion
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.unit.dp
import androidx.lifecycle.compose.LifecycleStartEffect
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.delay
import kotlinx.coroutines.launch

/** The test tag of the panel that says what was copied. */
const val CLIPBOARD_BANNER_TAG = "clipboard-banner"

/** The panel's button that copies the item's one-time code next. */
const val COPY_CODE_LABEL = "Copy code"

/** The panel's title for a copied [label], or for a copy nobody described. */
fun copiedText(label: String?): String = if (label == null) "Copied" else "$label copied"

/** The panel's wipe button with [seconds] left before Rust wipes the clip itself. */
fun clipboardCountdownText(seconds: Long): String = "Clear, $seconds s"

/**
 * What was just copied through [clipboard]: shown while a secret clip is
 * live, counting down Rust's TTL. Its button clears the clip; at zero Rust
 * expires it, which also closes the panel. After a login's password it
 * offers the one-time code [totpCode] answers for the same item.
 */
@Composable
fun SensitiveClipboardBanner(
    clipboard: SensitiveClipboard,
    totpCode: (suspend (ItemReference) -> TotpCode)? = null,
    now: () -> Long = SystemClock::elapsedRealtime,
) {
    val expiry by clipboard.expiry.collectAsState()
    val copied by clipboard.copied.collectAsState()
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
    val next = copied?.nextCode?.takeIf { expiry != null }
    val code = if (next != null && totpCode != null) nextCode(next, totpCode) else null
    ClipboardBanner(
        expiry = expiry,
        now = now,
        label = copied?.label,
        code = code,
        onCopyCode = { value ->
            run {
                clipboard.copySecret(SecretCopyKind.TOTP_CODE, value)
                clipboard.describe(CopiedClip(CODE_LABEL))
            }
        },
        onClear = { run { clipboard.clearNow() } },
        onDue = { run { clipboard.refresh() } },
    )
}

/** The current code of [item], read again as each one runs out, and kept only while the app is on screen. */
@Composable
private fun nextCode(item: ItemReference, totpCode: suspend (ItemReference) -> TotpCode): String? {
    val scope = rememberCoroutineScope()
    var code by remember(item) { mutableStateOf<String?>(null) }
    LifecycleStartEffect(item) {
        val reading = scope.launch {
            try {
                while (true) {
                    val current = totpCode(item)
                    code = current.code
                    delay(current.remaining.toLong().coerceAtLeast(1L) * MILLIS_PER_SECOND)
                }
            } catch (e: CancellationException) {
                throw e
            } catch (_: DernFailure) {
                // Locked, or no usable code: the copy stands on its own.
                code = null
            }
        }
        onStopOrDispose {
            reading.cancel()
            code = null
        }
    }
    return code
}

/**
 * The panel for [label] while [expiry] (a [now] millisecond) is set, and
 * nothing otherwise, with the [code] to copy next if there is one. [onDue]
 * runs once when the count reaches zero.
 */
@Composable
fun ClipboardBanner(
    expiry: Long?,
    now: () -> Long,
    label: String?,
    code: String?,
    onCopyCode: (String) -> Unit,
    onClear: () -> Unit,
    onDue: () -> Unit,
) {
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
    val typography = MaterialTheme.typography
    val content = MaterialTheme.colorScheme.onPrimaryContainer
    Surface(
        color = MaterialTheme.colorScheme.primaryContainer,
        contentColor = content,
        shape = RoundedCornerShape(24.dp),
        modifier = Modifier.fillMaxWidth().padding(horizontal = 12.dp, vertical = 8.dp).testTag(CLIPBOARD_BANNER_TAG),
    ) {
        Column(Modifier.padding(start = 18.dp, end = 8.dp, top = 4.dp, bottom = if (code == null) 4.dp else 8.dp)) {
            Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(10.dp)) {
                Icon(DernIcons.Check, contentDescription = null, modifier = Modifier.size(20.dp))
                Text(
                    copiedText(label),
                    style = typography.titleMedium,
                    modifier = Modifier.weight(1f).semantics { liveRegion = LiveRegionMode.Polite },
                )
                TextButton(onClick = onClear, colors = ButtonDefaults.textButtonColors(contentColor = content)) {
                    Text(clipboardCountdownText(seconds), style = typography.titleSmall)
                }
            }
            if (code != null) {
                Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(10.dp)) {
                    Text("Next, the code", style = typography.bodyMedium)
                    Text(
                        code.chunked(3).joinToString(" "),
                        style = typography.titleLarge.mono(),
                        modifier = Modifier.weight(1f),
                    )
                    Button(onClick = { onCopyCode(code) }) { Text(COPY_CODE_LABEL) }
                }
            }
        }
    }
}

private const val CODE_LABEL = "Code"

private const val MILLIS_PER_SECOND = 1_000L

/** Whole seconds left until [deadline], rounded up, never negative. */
internal fun secondsUntil(deadline: Long, now: Long): Long =
    ((deadline - now + MILLIS_PER_SECOND - 1) / MILLIS_PER_SECOND).coerceAtLeast(0L)

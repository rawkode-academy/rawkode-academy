package academy.rawkode.dern.ui

import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.filled.ContentCopy
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.LinearProgressIndicator
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.collectAsState
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.unit.sp
import androidx.lifecycle.Lifecycle
import androidx.lifecycle.compose.LocalLifecycleOwner
import androidx.lifecycle.repeatOnLifecycle
import academy.rawkode.dern.DernApplication
import academy.rawkode.dern.core.DernException
import academy.rawkode.dern.core.TotpCode
import academy.rawkode.dern.core.totpNow
import kotlinx.coroutines.delay

/** A login's one-time code, refreshed every second while started and unlocked. */
@Composable
fun TotpRow(secret: String, onCopy: (android.content.Context, String) -> Unit) {
    val context = LocalContext.current
    val lifecycle = LocalLifecycleOwner.current.lifecycle
    val app = context.applicationContext as? DernApplication
    val lockEpoch = app?.lockEpoch?.collectAsState()?.value ?: 0L
    val initialEpoch = remember(secret) { lockEpoch }
    var code by remember(secret) { mutableStateOf<TotpCode?>(null) }
    var failed by remember(secret) { mutableStateOf<String?>(null) }

    LaunchedEffect(secret, lockEpoch) {
        if (lockEpoch != initialEpoch) {
            code = null
            return@LaunchedEffect
        }
        lifecycle.repeatOnLifecycle(Lifecycle.State.STARTED) {
            while (app == null || app.lockEpoch.value == initialEpoch) {
                try {
                    code = totpNow(secret)
                } catch (e: DernException) {
                    failed = (e as? DernException.Failed)?.reason ?: e.message ?: "Bad TOTP secret"
                    return@repeatOnLifecycle
                }
                delay(1_000)
            }
            code = null
        }
    }
    if (lockEpoch != initialEpoch) return
    Column {
        Text("One-time code", style = MaterialTheme.typography.labelLarge)
        failed?.let { Text(it, color = MaterialTheme.colorScheme.error) }
        code?.let { c ->
            Row(verticalAlignment = Alignment.CenterVertically) {
                Text(
                    c.code.chunked(3).joinToString(" "),
                    fontFamily = FontFamily.Monospace,
                    fontSize = 24.sp,
                    modifier = Modifier.weight(1f),
                )
                Text("${c.remaining}s")
                IconButton(onClick = { onCopy(context, c.code) }) {
                    Icon(Icons.Filled.ContentCopy, contentDescription = "Copy code")
                }
            }
            LinearProgressIndicator(progress = { c.remaining.toFloat() / c.period.toFloat() })
        }
    }
}

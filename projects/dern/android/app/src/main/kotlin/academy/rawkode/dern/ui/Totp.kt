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
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.unit.sp
import academy.rawkode.dern.core.DernException
import academy.rawkode.dern.core.TotpCode
import academy.rawkode.dern.core.totpNow
import kotlinx.coroutines.delay

/** A login's one-time code, refreshed every second, in place of its secret. */
@Composable
fun TotpRow(secret: String, onCopy: (android.content.Context, String) -> Unit) {
    val context = LocalContext.current
    var code by remember(secret) { mutableStateOf<TotpCode?>(null) }
    var failed by remember(secret) { mutableStateOf<String?>(null) }
    LaunchedEffect(secret) {
        while (true) {
            try {
                code = totpNow(secret)
            } catch (e: DernException.Failed) {
                failed = e.reason
                return@LaunchedEffect
            }
            delay(1_000)
        }
    }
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

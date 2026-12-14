package academy.rawkode.dern.ui.text

import academy.rawkode.dern.ui.secure.LocalWindowProtection
import androidx.compose.foundation.layout.Row
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.semantics.password
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.font.FontFamily
import androidx.lifecycle.Lifecycle
import androidx.lifecycle.compose.LifecycleEventEffect

/** What a masked secret shows: a fixed run of dots that does not give the length away. */
const val SECRET_MASK = "••••••••••••"

/**
 * Shows a secret value (a password, a secret field). It is masked until
 * "Reveal", per field, and masks again when [revealKey] changes (another
 * item or field), when the app stops and after a lock. While masked its
 * semantics carry `password()`, so accessibility services see a password,
 * not the value.
 *
 * It is plain text, never selectable: copying goes through [onCopy], which
 * should call `SensitiveClipboard.copyField`, so the copy path does not need
 * the revealed string. Pass no [onCopy] for values that must not be copied.
 */
@Composable
fun SecretValueText(
    value: String,
    revealKey: Any?,
    modifier: Modifier = Modifier,
    onCopy: (() -> Unit)? = null,
) {
    val lockEpoch = LocalWindowProtection.current.lockEpoch
    var revealed by remember(revealKey, lockEpoch) { mutableStateOf(false) }
    LifecycleEventEffect(Lifecycle.Event.ON_STOP) { revealed = false }
    Row(modifier, verticalAlignment = Alignment.CenterVertically) {
        Text(
            text = if (revealed) value else SECRET_MASK,
            fontFamily = FontFamily.Monospace,
            style = MaterialTheme.typography.bodyLarge,
            modifier = Modifier
                .weight(1f)
                .semantics { if (!revealed) password() },
        )
        TextButton(onClick = { revealed = !revealed }) { Text(if (revealed) "Hide" else "Reveal") }
        if (onCopy != null) {
            TextButton(onClick = onCopy) { Text("Copy") }
        }
    }
}

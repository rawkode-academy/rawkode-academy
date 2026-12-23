package academy.rawkode.dern.ui.text

import academy.rawkode.dern.ui.components.LabelledValue
import academy.rawkode.dern.ui.icons.DernIcons
import academy.rawkode.dern.ui.secure.LocalWindowProtection
import academy.rawkode.dern.ui.theme.mono
import androidx.compose.foundation.layout.size
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.LocalContentColor
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.semantics.password
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import androidx.lifecycle.Lifecycle
import androidx.lifecycle.compose.LifecycleEventEffect

/** What a masked secret shows: a fixed run of dots that does not give the length away. */
const val SECRET_MASK = "••••••••••••"

/** The content description of the button that shows a masked value. */
const val REVEAL_LABEL = "Reveal"

/** The content description of the button that masks a shown value again. */
const val HIDE_LABEL = "Hide"

/** The content description of a [CopyButton]. */
const val COPY_LABEL = "Copy"

/** The copy button beside a value. [onCopy] goes through `SensitiveClipboard`. */
@Composable
fun CopyButton(onCopy: () -> Unit, enabled: Boolean = true, label: String = COPY_LABEL) {
    IconButton(onClick = onCopy, enabled = enabled) {
        Icon(
            DernIcons.Copy,
            contentDescription = label,
            modifier = Modifier.size(20.dp),
            tint = if (enabled) MaterialTheme.colorScheme.onSurfaceVariant else LocalContentColor.current,
        )
    }
}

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
 * [label] is drawn above the value.
 */
@Composable
fun SecretValueText(
    value: String,
    revealKey: Any?,
    modifier: Modifier = Modifier,
    onCopy: (() -> Unit)? = null,
    label: String? = null,
) {
    val lockEpoch = LocalWindowProtection.current.lockEpoch
    var revealed by remember(revealKey, lockEpoch) { mutableStateOf(false) }
    LifecycleEventEffect(Lifecycle.Event.ON_STOP) { revealed = false }
    LabelledValue(
        label = label,
        modifier = modifier,
        buttons = {
            IconButton(onClick = { revealed = !revealed }) {
                Icon(
                    if (revealed) DernIcons.VisibilityOff else DernIcons.Visibility,
                    contentDescription = if (revealed) HIDE_LABEL else REVEAL_LABEL,
                    tint = MaterialTheme.colorScheme.onSurfaceVariant,
                )
            }
            if (onCopy != null) CopyButton(onCopy)
        },
    ) {
        Text(
            text = if (revealed) value else SECRET_MASK,
            // Dots in the monospace face are spread too far apart.
            style = MaterialTheme.typography.bodyLarge.run { if (revealed) mono() else copy(letterSpacing = 1.sp) },
            modifier = Modifier.semantics { if (!revealed) password() },
        )
    }
}

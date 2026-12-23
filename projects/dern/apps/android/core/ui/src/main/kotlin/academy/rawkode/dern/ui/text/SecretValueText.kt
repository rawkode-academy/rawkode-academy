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
import androidx.compose.runtime.Stable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.semantics.password
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.TextStyle
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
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
    val reveal = rememberSecretReveal(revealKey)
    LabelledValue(
        label = label,
        modifier = modifier,
        buttons = {
            RevealButton(reveal)
            if (onCopy != null) CopyButton(onCopy)
        },
    ) {
        MaskedText(value, reveal, MaterialTheme.typography.bodyLarge.copy(fontWeight = FontWeight.Medium))
    }
}

/** Whether a secret is shown. It starts masked: see [rememberSecretReveal]. */
@Stable
class SecretReveal internal constructor() {
    /** The value is drawn in clear. */
    var revealed: Boolean by mutableStateOf(false)
        internal set
}

/**
 * The reveal state of one secret, or of a few that are shown together. It
 * masks again when [revealKey] changes, when the app stops and after a lock.
 */
@Composable
fun rememberSecretReveal(revealKey: Any?): SecretReveal {
    val lockEpoch = LocalWindowProtection.current.lockEpoch
    val reveal = remember(revealKey, lockEpoch) { SecretReveal() }
    LifecycleEventEffect(Lifecycle.Event.ON_STOP) { reveal.revealed = false }
    return reveal
}

/** The eye that shows and masks what [reveal] stands for. */
@Composable
fun RevealButton(reveal: SecretReveal, tint: Color = MaterialTheme.colorScheme.onSurfaceVariant) {
    IconButton(onClick = { reveal.revealed = !reveal.revealed }) {
        Icon(
            if (reveal.revealed) DernIcons.VisibilityOff else DernIcons.Visibility,
            contentDescription = if (reveal.revealed) HIDE_LABEL else REVEAL_LABEL,
            tint = tint,
        )
    }
}

/**
 * [value] while [reveal] shows it, else [mask], which must not give the
 * value away. While masked it carries `password()` semantics.
 */
@Composable
fun MaskedText(
    value: String,
    reveal: SecretReveal,
    style: TextStyle,
    modifier: Modifier = Modifier,
    mask: String = SECRET_MASK,
    maxLines: Int = Int.MAX_VALUE,
) {
    Text(
        text = if (reveal.revealed) value else mask,
        // Dern's own faces draw the dots small and square, or too far apart.
        style = if (reveal.revealed) style.mono() else style.copy(fontFamily = FontFamily.Default, letterSpacing = 1.sp),
        maxLines = maxLines,
        overflow = TextOverflow.Ellipsis,
        modifier = modifier.semantics { if (!reveal.revealed) password() },
    )
}

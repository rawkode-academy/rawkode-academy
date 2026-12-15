package academy.rawkode.dern.ui.text

import academy.rawkode.dern.security.SecretInput
import academy.rawkode.dern.ui.secure.LocalSessionActivity
import academy.rawkode.dern.ui.secure.LocalWindowProtection
import android.util.TypedValue
import android.view.ViewGroup
import androidx.compose.foundation.BorderStroke
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedCard
import androidx.compose.material3.CardDefaults
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.Stable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.toArgb
import androidx.compose.ui.unit.dp
import androidx.compose.ui.viewinterop.AndroidView
import androidx.lifecycle.Lifecycle
import androidx.lifecycle.compose.LifecycleEventEffect

/**
 * The handle a screen holds on a [SecretTextField]. It exposes only the
 * length; the value comes out once, as a [SecretInput], through [read].
 * Never keep it in saved state.
 */
@Stable
class SecretFieldState {
    private var editText: DernSecretEditText? = null

    /** The number of characters typed. */
    var length: Int by mutableIntStateOf(0)
        private set

    /**
     * Counts the edits since the field was created, so a screen can react to
     * every change (a strength check) without holding the text.
     */
    var revision: Int by mutableIntStateOf(0)
        private set

    /** True while the field is empty. */
    val isEmpty: Boolean
        get() = length == 0

    /** The current value; the caller wipes it (see [SecretInput.use]). Empty when the field is gone. */
    fun read(): SecretInput = editText?.readSecret() ?: SecretInput.empty()

    /** Overwrites and empties the field, as after a submit, a failure or a lock. */
    fun clear() {
        editText?.wipe()
    }

    internal fun attach(field: DernSecretEditText) {
        editText = field
        field.onLengthChanged = {
            length = it
            revision++
        }
        length = field.text?.length ?: 0
    }

    internal fun detach(field: DernSecretEditText) {
        if (editText === field) {
            editText = null
            length = 0
        }
    }
}

/** A [SecretFieldState] for this composition. Deliberately not saveable. */
@Composable
fun rememberSecretFieldState(): SecretFieldState = remember { SecretFieldState() }

/**
 * The field for every secret the user types (§8.2 of the Android design):
 * passphrases, passwords, secret item fields, and with [multiline] the
 * unmasked multi-line secrets (notes, pasted import data). The text lives
 * in a [DernSecretEditText], never in Compose state, and is wiped when the
 * field leaves the composition.
 *
 * A maskable field starts masked and offers Show/Hide; it masks again when
 * the app stops and after a lock.
 */
@Composable
fun SecretTextField(
    state: SecretFieldState,
    label: String,
    modifier: Modifier = Modifier,
    multiline: Boolean = false,
    enabled: Boolean = true,
    isError: Boolean = false,
    supportingText: String? = null,
) {
    val lockEpoch = LocalWindowProtection.current.lockEpoch
    var revealed by remember(lockEpoch) { mutableStateOf(false) }
    LifecycleEventEffect(Lifecycle.Event.ON_STOP) { revealed = false }
    val mode = when {
        multiline -> SecretFieldMode.Multiline
        revealed -> SecretFieldMode.Revealed
        else -> SecretFieldMode.Masked
    }
    SecretEditTextFrame(
        label = label,
        modifier = modifier,
        isError = isError,
        supportingText = supportingText,
        trailing = if (multiline) {
            null
        } else {
            {
                TextButton(onClick = { revealed = !revealed }, enabled = enabled) {
                    Text(if (revealed) "Hide" else "Show")
                }
            }
        },
    ) {
        SecretEditText(
            mode = mode,
            hint = label,
            enabled = enabled,
            onCreated = state::attach,
            onReleased = {
                it.wipe()
                state.detach(it)
            },
        )
    }
}

@Composable
internal fun SecretEditText(
    mode: SecretFieldMode,
    hint: String,
    enabled: Boolean,
    onCreated: (DernSecretEditText) -> Unit,
    onReleased: (DernSecretEditText) -> Unit,
    modifier: Modifier = Modifier,
    update: (DernSecretEditText) -> Unit = {},
) {
    val activity = LocalSessionActivity.current
    val textColor = MaterialTheme.colorScheme.onSurface.toArgb()
    val hintColor = MaterialTheme.colorScheme.onSurfaceVariant.toArgb()
    val textSize = MaterialTheme.typography.bodyLarge.fontSize.value
    AndroidView(
        modifier = modifier.fillMaxWidth(),
        factory = { context ->
            DernSecretEditText(context).apply {
                layoutParams = ViewGroup.LayoutParams(
                    ViewGroup.LayoutParams.MATCH_PARENT,
                    ViewGroup.LayoutParams.WRAP_CONTENT,
                )
                background = null
                onCreated(this)
            }
        },
        onRelease = onReleased,
        update = { field ->
            field.mode = mode
            field.sessionActivity = activity
            field.isEnabled = enabled
            field.hint = hint
            field.setTextColor(textColor)
            field.setHintTextColor(hintColor)
            field.setTextSize(TypedValue.COMPLEX_UNIT_SP, textSize)
            update(field)
        },
    )
}

@Composable
internal fun SecretEditTextFrame(
    label: String,
    modifier: Modifier,
    isError: Boolean,
    supportingText: String?,
    trailing: (@Composable () -> Unit)?,
    field: @Composable () -> Unit,
) {
    val colors = MaterialTheme.colorScheme
    Column(modifier) {
        Text(
            text = label,
            style = MaterialTheme.typography.labelLarge,
            color = if (isError) colors.error else colors.onSurfaceVariant,
            modifier = Modifier.padding(bottom = 4.dp),
        )
        OutlinedCard(
            colors = CardDefaults.outlinedCardColors(containerColor = colors.surfaceContainerLowest),
            border = BorderStroke(1.dp, if (isError) colors.error else colors.outline),
        ) {
            Row(
                modifier = Modifier.padding(start = 12.dp, end = 4.dp, top = 4.dp, bottom = 4.dp),
                verticalAlignment = Alignment.CenterVertically,
            ) {
                Column(Modifier.weight(1f)) { field() }
                trailing?.invoke()
            }
        }
        if (supportingText != null) {
            Text(
                text = supportingText,
                style = MaterialTheme.typography.bodySmall,
                color = if (isError) colors.error else colors.onSurfaceVariant,
                modifier = Modifier.padding(top = 4.dp, start = 12.dp),
            )
        }
    }
}

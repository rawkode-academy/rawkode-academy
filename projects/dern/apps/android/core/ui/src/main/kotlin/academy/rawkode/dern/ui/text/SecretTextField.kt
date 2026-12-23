package academy.rawkode.dern.ui.text

import academy.rawkode.dern.security.SecretInput
import academy.rawkode.dern.ui.R
import academy.rawkode.dern.ui.icons.DernIcons
import academy.rawkode.dern.ui.secure.LocalSessionActivity
import academy.rawkode.dern.ui.secure.LocalWindowProtection
import academy.rawkode.dern.ui.theme.DernRadius
import academy.rawkode.dern.ui.theme.LocalDernMetrics
import android.os.Build
import android.util.TypedValue
import android.view.ViewGroup
import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.Stable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.key
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.focus.onFocusChanged
import androidx.compose.ui.graphics.TransformOrigin
import androidx.compose.ui.graphics.graphicsLayer
import androidx.compose.ui.graphics.toArgb
import androidx.compose.ui.layout.onSizeChanged
import androidx.compose.ui.unit.dp
import androidx.compose.ui.viewinterop.AndroidView
import androidx.core.content.res.ResourcesCompat
import androidx.lifecycle.Lifecycle
import androidx.lifecycle.compose.LifecycleEventEffect

/**
 * The handle a screen holds on a [SecretTextField]. It exposes only the
 * length; the value comes out once, as a [SecretInput], through [read].
 * Never keep it in saved state.
 *
 * With [keepWhileHidden] the value outlives the field: when the field
 * leaves the composition (a collapsed group, a recreated activity) its
 * text moves into a wipeable buffer here and back into the next field
 * attached. An editor holds such states in its session-scoped ViewModel
 * and [clear]s them on save, on a lock and when it is cleared. Without it,
 * the value goes with the field, wiped.
 */
@Stable
class SecretFieldState(private val keepWhileHidden: Boolean = false) {
    private var editText: DernSecretEditText? = null

    // The value while no field shows it; only with keepWhileHidden.
    private var held: CharArray? = null

    /** The number of characters typed. */
    var length: Int by mutableIntStateOf(0)
        private set

    /**
     * Counts the edits since the field was created, so a screen can react to
     * every change (a strength check) without holding the text.
     */
    var revision: Int by mutableIntStateOf(0)
        private set

    /**
     * True once the user changed the text (typing, pasting, deleting);
     * [replace] and [clear] do not count. An editor asks before leaving.
     */
    var edited: Boolean by mutableStateOf(false)
        private set

    /**
     * True while the field holds what [replace] put there and the user has
     * not changed it: what Dern said about that value still holds.
     */
    var isAsReplaced: Boolean by mutableStateOf(false)
        private set

    /** True while the field is empty. */
    val isEmpty: Boolean
        get() = length == 0

    /** The current value; the caller wipes it (see [SecretInput.use]). Empty when the field is gone. */
    fun read(): SecretInput =
        editText?.readSecret() ?: held?.let { SecretInput.adopt(it.copyOf()) } ?: SecretInput.empty()

    /**
     * Puts [value] in the field, as a value read from the vault or one Rust
     * generated, without counting it as the user's edit. Before a field is
     * attached, the value waits here only with [keepWhileHidden].
     */
    fun replace(value: CharSequence) {
        val characters = CharArray(value.length)
        for (index in characters.indices) characters[index] = value[index]
        val field = editText
        when {
            field != null -> {
                field.replaceSecret(characters)
                characters.fill('\u0000')
            }
            keepWhileHidden -> {
                held?.fill('\u0000')
                held = characters
                length = characters.size
            }
            else -> characters.fill('\u0000')
        }
        isAsReplaced = !isEmpty
    }

    /** Overwrites and empties the field, as after a submit, a failure or a lock. */
    fun clear() {
        editText?.wipe()
        held?.fill('\u0000')
        held = null
        length = 0
        isAsReplaced = false
    }

    internal fun attach(field: DernSecretEditText) {
        editText = field
        field.onLengthChanged = {
            length = it
            revision++
        }
        field.onEdited = {
            edited = true
            isAsReplaced = false
        }
        held?.let { characters ->
            field.replaceSecret(characters)
            characters.fill('\u0000')
        }
        held = null
        length = field.text?.length ?: 0
    }

    /** Detaches [field], keeping its value first when this state outlives it. The caller wipes [field]. */
    internal fun detach(field: DernSecretEditText) {
        if (editText !== field) return
        editText = null
        field.onEdited = {}
        field.onLengthChanged = {}
        if (keepWhileHidden) {
            held?.fill('\u0000')
            held = field.readSecret().use { it.copyOf() }
            length = held?.size ?: 0
        } else {
            length = 0
        }
    }
}

/** The content description of the button that shows what is typed. */
const val SHOW_LABEL = "Show"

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
 * the app stops and after a lock. [actions] stand beside that button, and
 * [below] inside the field, under the text. With [selectOnFocus] typing
 * replaces what is there, for a value the user was offered, not one they typed.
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
    selectOnFocus: Boolean = false,
    actions: (@Composable () -> Unit)? = null,
    below: (@Composable () -> Unit)? = null,
) {
    // One View and one reveal per state: a field that moves to another
    // state (a list that changed) starts afresh, masked, attached to it.
    key(state) {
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
            empty = !multiline && state.isEmpty,
            below = below,
            trailing = if (multiline) {
                actions
            } else {
                {
                    IconButton(onClick = { revealed = !revealed }, enabled = enabled) {
                        Icon(
                            if (revealed) DernIcons.VisibilityOff else DernIcons.Visibility,
                            contentDescription = if (revealed) HIDE_LABEL else SHOW_LABEL,
                        )
                    }
                    if (actions != null) actions()
                }
            },
        ) {
            SecretEditText(
                mode = mode,
                hint = label,
                enabled = enabled,
                onCreated = state::attach,
                onReleased = {
                    state.detach(it)
                    it.wipe()
                },
                update = { it.setSelectAllOnFocus(selectOnFocus) },
            )
        }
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
    showHint: Boolean = false,
    update: (DernSecretEditText) -> Unit = {},
) {
    val activity = LocalSessionActivity.current
    val textColor = MaterialTheme.colorScheme.onSurface.toArgb()
    val cursorColor = MaterialTheme.colorScheme.primary.toArgb()
    // Every field keeps its hint for accessibility services; it is drawn only
    // where no label above the field already says the same.
    val hintColor = if (showHint) MaterialTheme.colorScheme.onSurfaceVariant.toArgb() else android.graphics.Color.TRANSPARENT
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
                // The frame around the field has the margins and the height.
                setPadding(0, 0, 0, 0)
                minHeight = 0
                minimumHeight = 0
                onCreated(this)
            }
        },
        onRelease = onReleased,
        update = { field ->
            field.mode = mode
            // The input type for text the keyboard may not learn also sets a monospace face.
            if (showHint) field.typeface = ResourcesCompat.getFont(field.context, R.font.hanken_grotesk_regular)
            field.sessionActivity = activity
            field.isEnabled = enabled
            field.hint = hint
            field.setTextColor(textColor)
            field.setHintTextColor(hintColor)
            // The platform would draw the cursor in the window's fixed accent colour.
            if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.Q) {
                field.textCursorDrawable = field.textCursorDrawable?.mutate()?.apply { setTint(cursorColor) }
            }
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
    empty: Boolean = false,
    below: (@Composable () -> Unit)? = null,
    field: @Composable () -> Unit,
) {
    val colors = MaterialTheme.colorScheme
    val typography = MaterialTheme.typography
    var focused by remember { mutableStateOf(false) }
    var innerHeight by remember { mutableIntStateOf(0) }
    // Like a Material text field, an empty one shows its label large and centred.
    val resting = empty && !focused
    Column(modifier) {
        Column(
            Modifier
                .fillMaxWidth()
                .clip(RoundedCornerShape(DernRadius.Field))
                .background(colors.surfaceContainerHighest),
        ) {
            Row(
                modifier = Modifier
                    .onFocusChanged { focused = it.hasFocus }
                    .fillMaxWidth()
                    .heightIn(min = LocalDernMetrics.current.field)
                    .padding(start = 16.dp, end = 4.dp),
                verticalAlignment = Alignment.CenterVertically,
            ) {
                Column(Modifier.weight(1f).padding(vertical = 8.dp).onSizeChanged { innerHeight = it.height }) {
                    Text(
                        text = label,
                        style = MaterialTheme.typography.bodySmall,
                        color = if (isError) colors.error else colors.onSurfaceVariant,
                        modifier = Modifier.graphicsLayer {
                            if (resting) {
                                val scale = typography.bodyLarge.fontSize.value / typography.bodySmall.fontSize.value
                                transformOrigin = TransformOrigin(0f, 0.5f)
                                scaleX = scale
                                scaleY = scale
                                translationY = (innerHeight - size.height) / 2
                            }
                        },
                    )
                    field()
                }
                trailing?.invoke()
            }
            below?.invoke()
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

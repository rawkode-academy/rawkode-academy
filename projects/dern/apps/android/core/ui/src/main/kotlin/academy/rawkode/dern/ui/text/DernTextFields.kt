package academy.rawkode.dern.ui.text

import academy.rawkode.dern.ui.icons.DernIcons
import academy.rawkode.dern.ui.secure.LocalSessionActivity
import academy.rawkode.dern.ui.theme.DernRadius
import academy.rawkode.dern.ui.theme.LocalDernMetrics
import android.os.Build
import android.view.View
import android.view.WindowInsets
import android.view.inputmethod.InputMethodManager
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.KeyboardActions
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.material3.TextField
import androidx.compose.material3.TextFieldColors
import androidx.compose.material3.TextFieldDefaults
import androidx.compose.runtime.Composable
import androidx.compose.runtime.DisposableEffect
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.platform.LocalView
import androidx.compose.ui.text.input.ImeAction
import androidx.compose.ui.text.input.KeyboardCapitalization
import androidx.compose.ui.text.input.KeyboardType
import androidx.compose.ui.unit.dp

/**
 * Ordinary text the keyboard may learn from: vault names, tags, item titles.
 * Reports every edit as session activity.
 */
@Composable
fun DernTextField(
    value: String,
    onValueChange: (String) -> Unit,
    label: String,
    modifier: Modifier = Modifier,
    enabled: Boolean = true,
    singleLine: Boolean = true,
    isError: Boolean = false,
    supportingText: String? = null,
    imeAction: ImeAction = ImeAction.Default,
    keyboardActions: KeyboardActions = KeyboardActions.Default,
    trailing: (@Composable () -> Unit)? = null,
) {
    val activity = LocalSessionActivity.current
    TextField(
        value = value,
        onValueChange = {
            activity.recordActivity()
            onValueChange(it)
        },
        label = { Text(label) },
        trailingIcon = trailing,
        modifier = modifier.heightIn(min = LocalDernMetrics.current.field),
        shape = RoundedCornerShape(DernRadius.Field),
        colors = dernTextFieldColors(),
        enabled = enabled,
        singleLine = singleLine,
        isError = isError,
        supportingText = supportingText?.let { { Text(it) } },
        keyboardOptions = KeyboardOptions(imeAction = imeAction),
        keyboardActions = keyboardActions,
    )
}

/**
 * Non-secret identifiers: handles, DIDs, device names, URLs, usernames,
 * rpIds. No autocorrect, no capitalisation, no suggestions.
 *
 * With [noLearning] (the OAuth callback URL, pairing tickets, vault
 * references and fingerprints, `#Env` keys) the text goes through a
 * [DernSecretEditText] in [SecretFieldMode.Technical] instead, because only
 * a View can stop the keyboard from learning it.
 */
@Composable
fun TechnicalTextField(
    value: String,
    onValueChange: (String) -> Unit,
    label: String,
    modifier: Modifier = Modifier,
    keyboardType: KeyboardType = KeyboardType.Ascii,
    noLearning: Boolean = false,
    enabled: Boolean = true,
    isError: Boolean = false,
    supportingText: String? = null,
    imeAction: ImeAction = ImeAction.Default,
    keyboardActions: KeyboardActions = KeyboardActions.Default,
) {
    if (noLearning) {
        NoLearningTextField(value, onValueChange, label, modifier, enabled, isError, supportingText)
        return
    }
    val activity = LocalSessionActivity.current
    TextField(
        value = value,
        onValueChange = {
            activity.recordActivity()
            onValueChange(it)
        },
        label = { Text(label) },
        modifier = modifier.heightIn(min = LocalDernMetrics.current.field),
        shape = RoundedCornerShape(DernRadius.Field),
        colors = dernTextFieldColors(),
        enabled = enabled,
        singleLine = true,
        isError = isError,
        supportingText = supportingText?.let { { Text(it) } },
        keyboardOptions = technicalKeyboardOptions(keyboardType, imeAction),
        keyboardActions = keyboardActions,
    )
}

/** The look [SecretEditTextFrame] shares: a filled box without the line under it. */
@Composable
private fun dernTextFieldColors(): TextFieldColors {
    val container = MaterialTheme.colorScheme.surfaceContainerHighest
    return TextFieldDefaults.colors(
        focusedContainerColor = container,
        unfocusedContainerColor = container,
        disabledContainerColor = container,
        errorContainerColor = container,
        focusedIndicatorColor = Color.Transparent,
        unfocusedIndicatorColor = Color.Transparent,
        disabledIndicatorColor = Color.Transparent,
    )
}

/** The keyboard options of a [TechnicalTextField]: no autocorrect, no capitalisation. */
fun technicalKeyboardOptions(keyboardType: KeyboardType, imeAction: ImeAction = ImeAction.Default) =
    KeyboardOptions(
        capitalization = KeyboardCapitalization.None,
        autoCorrectEnabled = false,
        keyboardType = keyboardType,
        imeAction = imeAction,
    )

@Composable
private fun NoLearningTextField(
    value: String,
    onValueChange: (String) -> Unit,
    label: String,
    modifier: Modifier,
    enabled: Boolean,
    isError: Boolean,
    supportingText: String?,
) {
    SecretEditTextFrame(
        label = label,
        modifier = modifier,
        isError = isError,
        supportingText = supportingText,
        trailing = null,
        empty = value.isEmpty(),
    ) {
        SecretEditText(
            mode = SecretFieldMode.Technical,
            hint = label,
            enabled = enabled,
            onCreated = { field -> field.replaceText(value) },
            onReleased = { field ->
                field.onTechnicalTextChanged = null
                field.wipe()
            },
            update = { field ->
                if (field.text?.toString() != value) field.replaceText(value)
                field.onTechnicalTextChanged = onValueChange
            },
        )
    }
}

/**
 * The search field of a list: a pill with a button that closes it and, once
 * something is typed, one that clears it. It takes the focus when it opens. What is searched for can be as telling
 * as the item found, so the text goes through a [DernSecretEditText] and the
 * keyboard never learns it.
 */
@Composable
fun DernSearchField(
    value: String,
    onValueChange: (String) -> Unit,
    onClose: () -> Unit,
    label: String,
    modifier: Modifier = Modifier,
) {
    val colors = MaterialTheme.colorScheme
    val window = LocalView.current
    // The keyboard was opened for this field: without it, it would cover what comes next.
    DisposableEffect(window) { onDispose { window.hideKeyboard() } }
    Surface(modifier = modifier, shape = CircleShape, color = colors.surfaceContainerHigh) {
        Row(
            modifier = Modifier.heightIn(min = 52.dp).padding(horizontal = 2.dp),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            IconButton(onClick = onClose) {
                Icon(DernIcons.Back, contentDescription = CLOSE_SEARCH_LABEL, tint = colors.onSurfaceVariant)
            }
            SecretEditText(
                mode = SecretFieldMode.Technical,
                hint = label,
                enabled = true,
                showHint = true,
                modifier = Modifier.weight(1f).padding(start = 4.dp),
                onCreated = { field ->
                    field.replaceText(value)
                    field.focusWithKeyboard()
                },
                onReleased = { field ->
                    field.onTechnicalTextChanged = null
                    field.wipe()
                },
                update = { field ->
                    if (field.text?.toString() != value) field.replaceText(value)
                    field.onTechnicalTextChanged = onValueChange
                },
            )
            if (value.isNotEmpty()) {
                IconButton(onClick = { onValueChange("") }) {
                    Icon(DernIcons.Close, contentDescription = CLEAR_SEARCH_LABEL, tint = colors.onSurfaceVariant)
                }
            }
        }
    }
}

/** Takes the focus and opens the keyboard once the field is on screen. */
private fun View.focusWithKeyboard() = post {
    if (requestFocus()) {
        context.getSystemService(InputMethodManager::class.java)?.showSoftInput(this, InputMethodManager.SHOW_IMPLICIT)
    }
}

/** Closes the keyboard of the window this view is in, whichever view it was opened for. */
private fun View.hideKeyboard() {
    if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.R) {
        windowInsetsController?.hide(WindowInsets.Type.ime())
    } else {
        context.getSystemService(InputMethodManager::class.java)?.hideSoftInputFromWindow(windowToken, 0)
    }
}

/** The content description of the button that closes a [DernSearchField]. */
const val CLOSE_SEARCH_LABEL = "Close search"

/** The content description of a [DernSearchField]'s clear button. */
const val CLEAR_SEARCH_LABEL = "Clear search"

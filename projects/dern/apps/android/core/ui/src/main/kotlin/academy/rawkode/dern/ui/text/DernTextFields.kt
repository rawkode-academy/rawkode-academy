package academy.rawkode.dern.ui.text

import academy.rawkode.dern.ui.secure.LocalSessionActivity
import androidx.compose.foundation.text.KeyboardActions
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.ui.Modifier
import androidx.compose.ui.text.input.ImeAction
import androidx.compose.ui.text.input.KeyboardCapitalization
import androidx.compose.ui.text.input.KeyboardType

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
) {
    val activity = LocalSessionActivity.current
    OutlinedTextField(
        value = value,
        onValueChange = {
            activity.recordActivity()
            onValueChange(it)
        },
        label = { Text(label) },
        modifier = modifier,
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
    OutlinedTextField(
        value = value,
        onValueChange = {
            activity.recordActivity()
            onValueChange(it)
        },
        label = { Text(label) },
        modifier = modifier,
        enabled = enabled,
        singleLine = true,
        isError = isError,
        supportingText = supportingText?.let { { Text(it) } },
        keyboardOptions = technicalKeyboardOptions(keyboardType, imeAction),
        keyboardActions = keyboardActions,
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

package academy.rawkode.dern.ui.text

import androidx.compose.runtime.Composable
import androidx.compose.ui.Modifier
import androidx.compose.ui.text.input.KeyboardType

/**
 * True when [typed] is exactly [expected]: no trimming and no case folding,
 * so the user has to type the value they are destroying (a DID, a vault
 * name). It only enables the confirm button; Rust still checks the value.
 */
fun typedConfirmationMatches(expected: String, typed: String): Boolean =
    expected.isNotEmpty() && typed == expected

/**
 * Asks the user to type [expected] before a destructive action (the PDS
 * purge, deleting a vault). Gate the confirm button on
 * [typedConfirmationMatches].
 */
@Composable
fun TypedConfirmationField(
    expected: String,
    value: String,
    onValueChange: (String) -> Unit,
    modifier: Modifier = Modifier,
    label: String = "Type $expected to confirm",
) {
    val matches = typedConfirmationMatches(expected, value)
    TechnicalTextField(
        value = value,
        onValueChange = onValueChange,
        label = label,
        modifier = modifier,
        keyboardType = KeyboardType.Ascii,
        isError = value.isNotEmpty() && !matches,
        supportingText = if (value.isNotEmpty() && !matches) "Does not match" else null,
    )
}

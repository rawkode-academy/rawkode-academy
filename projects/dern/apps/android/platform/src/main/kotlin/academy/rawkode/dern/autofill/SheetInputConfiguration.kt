package academy.rawkode.dern.autofill

import android.text.InputType
import android.view.inputmethod.EditorInfo

/** The input type and IME options of one autofill and credential sheet input. */
internal data class SheetInputConfiguration(val inputType: Int, val imeOptions: Int)

/**
 * Builds the configuration of a sheet input. Every state carries
 * [EditorInfo.IME_FLAG_NO_PERSONALIZED_LEARNING], so the keyboard never
 * learns a passphrase, a password or a login name typed into a sheet, and a
 * password that "Show" turned into [InputType.TYPE_TEXT_VARIATION_VISIBLE_PASSWORD]
 * keeps it too.
 */
internal fun sheetInputConfiguration(
    isPassword: Boolean,
    passwordVisible: Boolean,
    submitsOnDone: Boolean,
): SheetInputConfiguration {
    val action = if (submitsOnDone) EditorInfo.IME_ACTION_DONE else EditorInfo.IME_ACTION_NEXT
    val inputType = when {
        !isPassword -> InputType.TYPE_CLASS_TEXT or InputType.TYPE_TEXT_FLAG_NO_SUGGESTIONS
        passwordVisible -> InputType.TYPE_CLASS_TEXT or InputType.TYPE_TEXT_VARIATION_VISIBLE_PASSWORD
        else -> InputType.TYPE_CLASS_TEXT or InputType.TYPE_TEXT_VARIATION_PASSWORD
    }
    return SheetInputConfiguration(
        inputType = inputType,
        imeOptions = action or EditorInfo.IME_FLAG_NO_PERSONALIZED_LEARNING,
    )
}

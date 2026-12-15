package academy.rawkode.dern.autofill

import android.text.InputType
import android.view.inputmethod.EditorInfo

/** The input type and IME options of one autofill and credential sheet input. */
internal data class SheetInputConfiguration(val inputType: Int, val imeOptions: Int)

/**
 * Builds the configuration of a sheet input. Every state carries
 * [EditorInfo.IME_FLAG_NO_PERSONALIZED_LEARNING] and
 * [InputType.TYPE_TEXT_FLAG_NO_SUGGESTIONS], so the keyboard neither learns
 * nor suggests a passphrase, a password or a login name typed into a sheet,
 * and a password that "Show" turned into
 * [InputType.TYPE_TEXT_VARIATION_VISIBLE_PASSWORD] keeps both.
 */
internal fun sheetInputConfiguration(
    isPassword: Boolean,
    passwordVisible: Boolean,
    submitsOnDone: Boolean,
): SheetInputConfiguration {
    val action = if (submitsOnDone) EditorInfo.IME_ACTION_DONE else EditorInfo.IME_ACTION_NEXT
    val variation = when {
        !isPassword -> 0
        passwordVisible -> InputType.TYPE_TEXT_VARIATION_VISIBLE_PASSWORD
        else -> InputType.TYPE_TEXT_VARIATION_PASSWORD
    }
    return SheetInputConfiguration(
        inputType = InputType.TYPE_CLASS_TEXT or variation or InputType.TYPE_TEXT_FLAG_NO_SUGGESTIONS,
        imeOptions = action or EditorInfo.IME_FLAG_NO_PERSONALIZED_LEARNING,
    )
}

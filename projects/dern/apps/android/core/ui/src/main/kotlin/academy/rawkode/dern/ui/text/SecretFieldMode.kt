package academy.rawkode.dern.ui.text

import android.text.InputType
import android.view.inputmethod.EditorInfo

/** How a [DernSecretEditText] presents and accepts its text. */
enum class SecretFieldMode {
    /** A secret, shown as dots: passphrases, passwords, secret item fields. */
    Masked,

    /** A secret the user chose to show ("Show" pressed). */
    Revealed,

    /** Multi-line text that is never masked: notes, text attachments, pasted import data, CXF JSON, Shamir shares. */
    Multiline,

    /** One line of visible, non-secret but sensitive text: the OAuth callback URL, pairing tickets, vault references. */
    Technical,
}

/**
 * The `inputType` for [mode]. Every mode turns suggestions off, so the
 * keyboard shows and learns no candidates, and none sets
 * `TYPE_TEXT_FLAG_AUTO_CORRECT` or `TYPE_TEXT_FLAG_AUTO_COMPLETE` (Android has
 * no "no autocorrect" flag; leaving those out is how it is asked for).
 */
fun secretInputType(mode: SecretFieldMode): Int = when (mode) {
    SecretFieldMode.Masked ->
        InputType.TYPE_CLASS_TEXT or InputType.TYPE_TEXT_VARIATION_PASSWORD or
            InputType.TYPE_TEXT_FLAG_NO_SUGGESTIONS
    SecretFieldMode.Revealed, SecretFieldMode.Technical ->
        InputType.TYPE_CLASS_TEXT or InputType.TYPE_TEXT_VARIATION_VISIBLE_PASSWORD or
            InputType.TYPE_TEXT_FLAG_NO_SUGGESTIONS
    SecretFieldMode.Multiline ->
        InputType.TYPE_CLASS_TEXT or InputType.TYPE_TEXT_FLAG_MULTI_LINE or
            InputType.TYPE_TEXT_FLAG_NO_SUGGESTIONS
}

/**
 * The IME flags every Dern secret field forces: the keyboard must not learn
 * from what is typed (Compose's `KeyboardOptions` cannot ask for this), and
 * must not open its full-screen extract editor, which copies the text into
 * the keyboard's own window.
 */
const val SECRET_IME_FLAGS: Int =
    EditorInfo.IME_FLAG_NO_PERSONALIZED_LEARNING or EditorInfo.IME_FLAG_NO_EXTRACT_UI

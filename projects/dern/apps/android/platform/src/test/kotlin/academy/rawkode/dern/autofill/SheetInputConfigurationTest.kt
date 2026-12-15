package academy.rawkode.dern.autofill

import android.text.InputType
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Test

class SheetInputConfigurationTest {
    private val noPersonalizedLearning = 0x01000000

    @Test fun everySheetInputStateKeepsTheKeyboardFromLearning() {
        for (isPassword in listOf(true, false)) {
            for (passwordVisible in listOf(true, false)) {
                for (submitsOnDone in listOf(true, false)) {
                    val configuration = sheetInputConfiguration(isPassword, passwordVisible, submitsOnDone)
                    assertTrue(
                        "isPassword=$isPassword visible=$passwordVisible done=$submitsOnDone",
                        configuration.imeOptions and noPersonalizedLearning != 0,
                    )
                }
            }
        }
    }

    @Test fun everySheetInputStateHasNoSuggestions() {
        for (isPassword in listOf(true, false)) {
            for (passwordVisible in listOf(true, false)) {
                for (submitsOnDone in listOf(true, false)) {
                    val configuration = sheetInputConfiguration(isPassword, passwordVisible, submitsOnDone)
                    assertTrue(
                        "isPassword=$isPassword visible=$passwordVisible done=$submitsOnDone",
                        configuration.inputType and InputType.TYPE_TEXT_FLAG_NO_SUGGESTIONS != 0,
                    )
                }
            }
        }
    }

    @Test fun showingAPasswordKeepsTheFlagsAndOnlyChangesTheVariation() {
        val hidden = sheetInputConfiguration(isPassword = true, passwordVisible = false, submitsOnDone = true)
        val shown = sheetInputConfiguration(isPassword = true, passwordVisible = true, submitsOnDone = true)
        assertEquals(
            InputType.TYPE_CLASS_TEXT or InputType.TYPE_TEXT_VARIATION_PASSWORD or InputType.TYPE_TEXT_FLAG_NO_SUGGESTIONS,
            hidden.inputType,
        )
        assertEquals(
            InputType.TYPE_CLASS_TEXT or InputType.TYPE_TEXT_VARIATION_VISIBLE_PASSWORD or
                InputType.TYPE_TEXT_FLAG_NO_SUGGESTIONS,
            shown.inputType,
        )
        assertEquals(hidden.imeOptions, shown.imeOptions)
    }

    @Test fun plainInputsHaveNoSuggestions() {
        val plain = sheetInputConfiguration(isPassword = false, passwordVisible = false, submitsOnDone = false)
        assertEquals(InputType.TYPE_CLASS_TEXT or InputType.TYPE_TEXT_FLAG_NO_SUGGESTIONS, plain.inputType)
    }
}

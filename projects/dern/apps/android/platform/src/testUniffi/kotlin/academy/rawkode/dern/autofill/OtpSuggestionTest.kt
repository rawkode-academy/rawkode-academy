package academy.rawkode.dern.autofill

import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Test

/** The one-time code a keyboard suggestion shows before it is tapped (S13). */
class OtpSuggestionTest {
    @Test
    fun theKeyboardShowsTheDigitsOverTheItemsName() {
        val text = otpChipText("Harbour Cloud", "482913", "One-time code · sam")

        assertEquals("482 913", text.title)
        assertEquals("Harbour Cloud", text.subtitle)
    }

    @Test
    fun accessibilityServicesNeverGetTheDigits() {
        val text = otpChipText("Harbour Cloud", "482913", "One-time code · sam")

        assertEquals("Harbour Cloud, One-time code · sam", text.description)
        assertFalse(text.description.any(Char::isDigit))
    }

    @Test
    fun onlyEvenCodesAreSplit() {
        assertEquals("1234 5678", groupedCode("12345678"))
        assertEquals("1234567", groupedCode("1234567"))
        assertEquals("BCD4F", groupedCode("BCD4F"))
    }
}

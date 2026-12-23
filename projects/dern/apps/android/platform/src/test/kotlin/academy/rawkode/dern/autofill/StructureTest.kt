package academy.rawkode.dern.autofill

import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

class StructureTest {
    @Test fun emailCanStartLoginWithoutTurningCheckoutIntoLogin() {
        assertEquals(Kind.ID_EMAIL, hintKind(listOf("emailAddress")))
        assertEquals(Kind.USERNAME, hintKind(listOf("newUsername")))
        assertTrue(includeEmailAsUsername(listOf(Kind.ID_EMAIL)))
        assertTrue(includeEmailAsUsername(listOf(Kind.OTHER_TEXT, Kind.ID_EMAIL)))
        assertFalse(includeEmailAsUsername(listOf(Kind.ID_EMAIL, Kind.ID_EMAIL)))
        assertEquals(Kind.USERNAME, classifyWords(listOf("Email or phone")))
        assertEquals(Kind.USERNAME, classifyWords(listOf("Username", "name")))
        assertTrue(includeEmailAsUsername(listOf(Kind.ID_EMAIL, Kind.PASSWORD)))
        assertFalse(includeEmailAsUsername(listOf(Kind.ID_EMAIL, Kind.CC_NUMBER)))
        assertFalse(includeEmailAsUsername(listOf(Kind.ID_EMAIL, Kind.ID_PHONE)))
    }

    @Test fun tinyAndOffScreenFieldsAreHidden() {
        assertTrue(fieldIsVisibleOnScreen(absoluteLeft = 32, documentTop = 400, width = 600, height = 120, windowWidth = 1080))
        // Below-the-fold fields only differ vertically, so they stay.
        assertTrue(fieldIsVisibleOnScreen(absoluteLeft = 0, documentTop = 9999, width = 600, height = 120, windowWidth = 0))
        assertFalse(fieldIsVisibleOnScreen(absoluteLeft = 32, documentTop = 400, width = 1, height = 1, windowWidth = 1080))
        assertFalse(fieldIsVisibleOnScreen(absoluteLeft = 32, documentTop = 400, width = 600, height = 4, windowWidth = 1080))
        assertFalse(fieldIsVisibleOnScreen(absoluteLeft = -9999, documentTop = 400, width = 600, height = 120, windowWidth = 1080))
        assertFalse(fieldIsVisibleOnScreen(absoluteLeft = 1080, documentTop = 400, width = 600, height = 120, windowWidth = 1080))
        // Above the page, where no scrolling reaches.
        assertFalse(fieldIsVisibleOnScreen(absoluteLeft = 32, documentTop = -9999, width = 600, height = 120, windowWidth = 1080))
        assertFalse(fieldIsVisibleOnScreen(absoluteLeft = 32, documentTop = -120, width = 600, height = 120, windowWidth = 1080))
    }

    @Test fun identityFieldsStayNearTheFocusedField() {
        assertTrue(fieldIsNearFocus(fieldTop = 1400, focusedTop = 600, windowHeight = 2400))
        assertTrue(fieldIsNearFocus(fieldTop = 0, focusedTop = 600, windowHeight = 2400))
        assertFalse(fieldIsNearFocus(fieldTop = 99999, focusedTop = 600, windowHeight = 2400))
        assertFalse(fieldIsNearFocus(fieldTop = null, focusedTop = 600, windowHeight = 2400))
        // An unknown window height keeps every field.
        assertTrue(fieldIsNearFocus(fieldTop = 99999, focusedTop = 600, windowHeight = 0))
    }

    @Test fun anAppNamesOnePageOrNone() {
        assertEquals(
            ClaimedPage("github.com", "https", "Sign in"),
            claimedPage(setOf("github.com"), setOf("https"), "Sign in"),
        )
        assertNull(claimedPage(setOf("github.com"), setOf("https"), "GitHub.com")?.title)
        assertNull(claimedPage(emptySet(), setOf("https"), null))
        assertNull(claimedPage(setOf("github.com", "evil.example"), setOf("https"), null))
        assertNull(claimedPage(setOf("github.com"), setOf("https", "http"), null))
    }

    @Test fun nativeAndWebContactHints() {
        assertEquals(Kind.ID_FIRST_NAME, hintKind(listOf("personGivenName")))
        assertEquals(Kind.ID_LAST_NAME, hintKind(listOf("personFamilyName")))
        assertEquals(Kind.ID_FULL_NAME, hintKind(listOf("name")))
        assertEquals(Kind.ID_PHONE, hintKind(listOf("phoneNumber")))
        assertEquals(Kind.ID_CITY, hintKind(listOf("postalAddressLocality")))
        assertEquals(Kind.ID_STREET, hintKind(listOf("shipping", "street-address")))
        assertEquals(Kind.ID_POSTAL, hintKind(listOf("billing", "postal-code")))
        assertNull(hintKind(listOf("off")))
    }

    @Test fun paymentFieldsStaySeparate() {
        assertEquals(Kind.CC_HOLDER, hintKind(listOf("cc-name")))
        assertEquals(Kind.CC_NUMBER, hintKind(listOf("creditCardNumber")))
        assertEquals(Kind.CC_CVC, hintKind(listOf("cc-csc")))
        assertEquals(Kind.CC_EXP_MONTH, classifyWords(listOf("cardExpiryMonth")))
        assertEquals(Kind.CC_EXP_YEAR, classifyWords(listOf("expiration_year")))
        assertEquals(Kind.CC_EXPIRY, classifyWords(listOf("MM/YY")))
        assertNull(classifyWords(listOf("Search")))
    }

    @Test fun mixedFormHasRoomForEachKindAndTheChooser() {
        val slots = InlineSlots(2)
        assertFalse(slots.full)
        slots.recordSuggestion() // login
        assertTrue(slots.full)
        slots.startGroup() // card
        assertFalse(slots.full)
        slots.recordSuggestion()
        slots.startGroup() // contact
        assertEquals(0, slots.index)
        assertFalse(slots.full)
        assertTrue(slots.pinChooser)
    }

    @Test fun singleSlotKeepsUnlockOrChooserAvailable() {
        val slots = InlineSlots(1)
        assertTrue(slots.full)
        assertTrue(slots.pinChooser)
    }
}

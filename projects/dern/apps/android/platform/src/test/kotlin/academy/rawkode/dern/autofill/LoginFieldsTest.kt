package academy.rawkode.dern.autofill

import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Test

class LoginFieldsTest {
    @Test fun webNamesNeverDefaultToTheAddress() {
        val domain = "example.com"
        assertEquals("My Bank", suggestedLoginName(domain, " My Bank ", domain))
        for (title in listOf(null, "", "https://example.com/login", domain, "com.android.chrome/Main", "Fake\u202Etitle")) {
            assertEquals("", suggestedLoginName(domain, title, domain))
        }
        assertEquals("Bank app", suggestedLoginName(null, "Untrusted", "Bank app"))
    }

    @Test fun blankUsernameFallsBackToEmailWithoutEverFillingAPassword() {
        val fields = mapOf("username" to " ", "email" to "me@example.com", "password" to "secret")
        assertEquals("me@example.com", loginUsername(fields))
        assertEquals("me", loginUsername(fields + ("username" to "me")))
        assertNull(loginUsername(fields - "email"))
    }
}

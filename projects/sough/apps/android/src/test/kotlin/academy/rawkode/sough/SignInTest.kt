package academy.rawkode.sough

import academy.rawkode.sough.core.SoughException
import org.junit.Assert.*
import org.junit.Test

class SignInTest {
    @Test fun keyboardSpacingAndPastedHandles() {
        assertEquals("name.example", accountIdentifier(" @Name. Example "))
        assertEquals("name.example", accountIdentifier("name\u00a0.\u00a0example"))
        assertEquals("did:web:example.org:Case", accountIdentifier("did:web:example.org:Case"))
    }

    @Test fun rejectsAmbiguousInputBeforeNetwork() {
        listOf("", "@", "https://name.example", "alice bob.example", "name..example", "name.",
            "user@example.org", "did:web:example. org", "name.-example").forEach {
            assertNull(it, accountIdentifier(it))
        }
    }

    @Test fun failedAuthorisationIsDifferentFromFailedSyncAndDoesNotLeakCallback() {
        val error = SoughException.Failed("redirect?code=private")
        assertTrue(accountFailure(error, true, true, false).contains("browser"))
        assertTrue(accountFailure(error, true, true, true).contains("Signed in"))
        assertFalse(accountFailure(error, true, true, false).contains("private"))
        assertTrue(accountFailure(SoughException.SessionExpired(""), false, false, true).contains("expired"))
    }
}

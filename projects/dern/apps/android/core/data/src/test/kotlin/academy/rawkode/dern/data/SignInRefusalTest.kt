package academy.rawkode.dern.data

import academy.rawkode.dern.core.DernException
import academy.rawkode.dern.core.SignInListener
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.runBlocking
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Assert.fail
import org.junit.Test

/**
 * A sign-in page the launcher refused fails the operation with the
 * refusal, not with the cancellation Rust reports for it.
 */
class SignInRefusalTest {
    private class RefusingLauncher : SignInLauncher {
        val events = mutableListOf<String>()
        var refusal: DernFailure? = null

        override fun open(url: String) {
            events += "open"
            if (!url.startsWith("https://")) refusal = DernFailure.Failed(REFUSAL_TEXT)
        }

        override fun signInEnded() {
            events += "ended"
        }

        override fun takeRefusal(): DernFailure? = refusal.also { refusal = null }
    }

    private fun repository(launcher: SignInLauncher, signInUrl: String): DernRepository {
        val fakes = Fakes(
            clientBehaviour = mapOf(
                "reauthorize" to { arguments ->
                    (arguments[0] as SignInListener).openSignIn(signInUrl)
                    throw DernException.Failed("The sign-in was cancelled.")
                },
            ),
        )
        return DernRepository(
            handle = { fakes.client },
            lock = fakes.lock,
            autofillCaches = fakes.autofill,
            sync = fakes.sync,
            deviceKeys = fakes.deviceKeys,
            signIn = launcher,
            recovery = fakes.recovery,
            approvals = fakes.approvals,
            functions = fakes.functions,
            io = Dispatchers.Unconfined,
        )
    }

    @Test
    fun aRefusedPageFailsTheSignInWithTheRefusal() {
        val launcher = RefusingLauncher()
        try {
            runBlocking { repository(launcher, "http://pds.example/authorize").reauthorize() }
            fail("the sign-in page was refused")
        } catch (e: DernFailure.Failed) {
            assertEquals(REFUSAL_TEXT, e.userMessage)
        }
        assertEquals(listOf("open", "ended"), launcher.events)
        assertNull(launcher.takeRefusal())
    }

    @Test
    fun anAcceptedPageKeepsRustsFailure() {
        val launcher = RefusingLauncher()
        try {
            runBlocking { repository(launcher, "https://pds.example/authorize").reauthorize() }
            fail("Rust failed the sign-in")
        } catch (e: DernFailure.Failed) {
            assertEquals("The sign-in was cancelled.", e.userMessage)
        }
    }

    @Test
    fun aStaleRefusalDoesNotLeakIntoTheNextSignIn() {
        val launcher = RefusingLauncher()
        launcher.refusal = DernFailure.Failed(REFUSAL_TEXT)
        try {
            runBlocking { repository(launcher, "https://pds.example/authorize").reauthorize() }
            fail("Rust failed the sign-in")
        } catch (e: DernFailure.Failed) {
            assertEquals("The sign-in was cancelled.", e.userMessage)
        }
    }

    private companion object {
        const val REFUSAL_TEXT = "Dern only opens sign-in pages over https. The sign-in was cancelled."
    }
}

package academy.rawkode.dern.data

import academy.rawkode.dern.core.DernException
import academy.rawkode.dern.core.ReauthChallenge
import academy.rawkode.dern.core.ReauthProof
import academy.rawkode.dern.core.ReauthScope
import academy.rawkode.dern.core.ReauthTicket
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.runBlocking
import org.junit.Assert.assertArrayEquals
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Assert.fail
import org.junit.Test

/** The repository proves a passphrase to Rust through a re-authentication challenge. */
class RepositoryPassphraseProofTest {
    private val nonce = ByteArray(32) { 3 }

    @Test
    fun aPassphraseIsAnsweredToTheChallengeRustIssuedAndTheTicketIsZeroed() {
        val ticket = ReauthTicket(ByteArray(16) { 1 }, ReauthScope.DELETE_PASSKEY)
        var answered: Pair<ByteArray, ReauthProof>? = null
        val fakes = Fakes(
            clientBehaviour = mapOf(
                "beginReauth" to { arguments ->
                    assertEquals(ReauthScope.DELETE_PASSKEY, arguments[0])
                    assertEquals(false, arguments[1])
                    ReauthChallenge(nonce, ReauthScope.DELETE_PASSKEY, "did:plc:example", ByteArray(8), false, 60u)
                },
                "completeReauth" to { arguments ->
                    answered = arguments[0] as ByteArray to arguments[1] as ReauthProof
                    ticket
                },
            ),
        )
        runBlocking {
            fakes.repository(Dispatchers.Unconfined).provePassphrase(ReauthScope.DELETE_PASSKEY, "my passphrase")
        }
        assertEquals(listOf("beginReauth", "completeReauth"), fakes.recorder.clientNames())
        val (answeredNonce, proof) = answered!!
        assertArrayEquals(nonce, answeredNonce)
        assertEquals("my passphrase", (proof as ReauthProof.Passphrase).passphrase)
        assertTrue("the unused ticket is zeroed", ticket.id.all { it == 0.toByte() })
    }

    @Test
    fun aWrongPassphraseIsAUserSafeFailure() {
        val fakes = Fakes(
            clientBehaviour = mapOf(
                "beginReauth" to { _ ->
                    ReauthChallenge(nonce, ReauthScope.ADD_DEVICE, "did:plc:example", ByteArray(8), false, 60u)
                },
                "completeReauth" to { _ -> throw DernException.Failed("wrong passphrase") },
            ),
        )
        try {
            runBlocking {
                fakes.repository(Dispatchers.Unconfined).provePassphrase(ReauthScope.ADD_DEVICE, "not it")
            }
            fail("a wrong passphrase must fail")
        } catch (e: DernFailure.Failed) {
            assertEquals("wrong passphrase", e.userMessage)
        }
    }
}

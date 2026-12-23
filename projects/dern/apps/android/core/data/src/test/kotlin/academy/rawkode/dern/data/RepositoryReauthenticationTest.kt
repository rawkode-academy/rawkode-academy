package academy.rawkode.dern.data

import academy.rawkode.dern.core.DernClientInterface
import academy.rawkode.dern.core.Protection
import academy.rawkode.dern.core.ReauthChallenge
import academy.rawkode.dern.core.ReauthProof
import academy.rawkode.dern.core.ReauthScope
import academy.rawkode.dern.core.ReauthTicket
import academy.rawkode.dern.core.UnlockOrigin
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.runBlocking
import org.junit.Assert.assertArrayEquals
import org.junit.Assert.assertEquals
import org.junit.Assert.assertSame
import org.junit.Assert.assertTrue
import org.junit.Test

/**
 * Every S10 call site takes a Rust re-authentication ticket (WP-C4, A31):
 * the repository passes it to the `_with_reauth` call, and no gated
 * operation can be reached with a protection the app already holds.
 */
class RepositoryReauthenticationTest {
    /** Each gated repository method and the ticket-taking client call it must make. */
    private val gatedCalls = mapOf(
        "setSessionPolicy" to "setSessionPolicyWithReauth",
        "changeProtection" to "changeProtectionWithReauth",
        "purgePdsAndReset" to "purgePdsAndResetWithReauth",
        "deletePasskey" to "deletePasskeyWithReauth",
        "exportPasskeysCxf" to "exportPasskeysCxfWithReauth",
        "exportDernBackup" to "exportDernBackupWithReauth",
        "exportPlaintext" to "exportPlaintextWithReauth",
        "addDevice" to "addDeviceWithReauth",
        "confirmAccount" to "confirmAccountWithReauth",
        "confirmAccountWithCode" to "confirmAccountWithCode",
        "shareVault" to "shareVaultWithReauth",
        "shareItem" to "shareItemWithReauth",
        "trustApp" to "trustApp",
    )

    /**
     * Methods that may take a [Protection]: opening, sealing, enrolling and
     * asking whether it opens the keyring, never a gated operation.
     */
    private val protectionTakers =
        setOf("unlock", "setupWithPasskeys", "pair", "changeProtection", "enrolPresenceKey", "keyringOpensWith")

    @Test
    fun everyGatedMethodPassesItsTicketToTheTicketTakingCall() {
        val ticket = ReauthTicket(ByteArray(32) { 4 }, ReauthScope.EXPORT)
        for ((name, clientCall) in gatedCalls) {
            var received: ReauthTicket? = null
            val result = valueOf(resultType(DernClientInterface::class.java.methods.first { it.kotlinName == clientCall }))
            val fakes = Fakes(
                clientBehaviour = mapOf(
                    clientCall to { arguments ->
                        received = arguments.filterIsInstance<ReauthTicket>().single()
                        result
                    },
                ),
            )
            val method = repositoryMethods().single { it.kotlinName == name }
            runBlocking {
                invokeRepository(
                    method,
                    fakes.repository(Dispatchers.Unconfined),
                    argumentsFor(method, mapOf(ReauthTicket::class.java to ticket)),
                )
            }
            assertEquals(name, listOf(clientCall), fakes.recorder.clientNames())
            assertSame(name, ticket, received)
        }
    }

    @Test
    fun noGatedOperationTakesAProtection() {
        val takers = repositoryMethods()
            .filter { method -> method.parameterTypes.any { it == Protection::class.java } }
            .map { it.kotlinName }
            .toSet()
        assertEquals(protectionTakers, takers)
        val ticketTakers = repositoryMethods()
            .filter { method -> method.parameterTypes.any { it == ReauthTicket::class.java } }
            .map { it.kotlinName }
            .toSet()
        assertEquals(gatedCalls.keys, ticketTakers)
    }

    @Test
    fun theChallengeAndTheProofGoToRustUnchanged() {
        val nonce = ByteArray(32) { 3 }
        val ticket = ReauthTicket(ByteArray(32) { 1 }, ReauthScope.DELETE_PASSKEY)
        var answered: Pair<ByteArray, ReauthProof>? = null
        val fakes = Fakes(
            clientBehaviour = mapOf(
                "beginReauth" to { arguments ->
                    assertEquals(ReauthScope.EXPORT, arguments[0])
                    assertEquals(true, arguments[1])
                    ReauthChallenge(nonce, ReauthScope.EXPORT, "did:plc:example", ByteArray(8), true, 60u)
                },
                "completeReauth" to { arguments ->
                    answered = arguments[0] as ByteArray to arguments[1] as ReauthProof
                    ticket
                },
            ),
        )
        val repository = fakes.repository(Dispatchers.Unconfined)
        val challenge = runBlocking { repository.beginReauthentication(ReauthScope.EXPORT, true) }
        val signature = byteArrayOf(9, 9)
        val issued = runBlocking {
            repository.completeReauthentication(challenge.nonce, ReauthProof.PresenceSignature(signature))
        }
        assertSame(ticket, issued)
        val (answeredNonce, proof) = answered!!
        assertArrayEquals(nonce, answeredNonce)
        assertArrayEquals(signature, (proof as ReauthProof.PresenceSignature).signature)
    }

    @Test
    fun aWrongProofIsAUserSafeFailure() {
        val fakes = Fakes(
            clientBehaviour = mapOf(
                "completeReauth" to { _ -> throw academy.rawkode.dern.core.DernException.Failed("wrong passphrase") },
            ),
        )
        try {
            runBlocking {
                fakes.repository(Dispatchers.Unconfined)
                    .completeReauthentication(ByteArray(32), ReauthProof.Passphrase("not it"))
            }
            throw AssertionError("a wrong proof must fail")
        } catch (e: DernFailure.Failed) {
            assertEquals("wrong passphrase", e.userMessage)
        }
    }

    @Test
    fun anUnlockWithAPresenceKeyEnrolsItAndOneWithoutDoesNot() {
        val key = byteArrayOf(1, 2, 3)
        var enrolled: ByteArray? = null
        val fakes = Fakes(
            clientBehaviour = mapOf(
                "unlockEnrollingPresenceKey" to { arguments ->
                    assertEquals(UnlockOrigin.APP, arguments[1])
                    enrolled = arguments[2] as ByteArray
                    valueOf(academy.rawkode.dern.core.AccountInfo::class.java)
                },
            ),
        )
        val repository = fakes.repository(Dispatchers.Unconfined)
        runBlocking { repository.unlock(Protection.DeviceKey(ByteArray(32)), key) }
        runBlocking { repository.unlock(Protection.Passphrase("correct horse")) }
        assertEquals(listOf("unlockEnrollingPresenceKey", "unlockFrom"), fakes.recorder.clientNames())
        assertSame(key, enrolled)
        assertTrue(fakes.recorder.hookNames().count { it == "onUnlocked:APP" } == 2)
    }
}

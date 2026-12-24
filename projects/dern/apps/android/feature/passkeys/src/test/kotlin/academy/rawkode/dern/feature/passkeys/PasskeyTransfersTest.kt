package academy.rawkode.dern.feature.passkeys

import academy.rawkode.dern.core.PasskeyChoice
import academy.rawkode.dern.core.PasskeyChoiceOutcome
import academy.rawkode.dern.core.PasskeyChoiceResult
import academy.rawkode.dern.core.ReceivedPasskey
import academy.rawkode.dern.data.DernFailure
import java.util.concurrent.atomic.AtomicInteger
import kotlinx.coroutines.CompletableDeferred
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.cancel
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.first
import kotlinx.coroutines.runBlocking
import kotlinx.coroutines.withTimeout
import org.junit.After
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config

/** A transfer the test moves by hand, over the passkeys in [waiting]. */
class FakeTransfers(var waiting: List<ReceivedPasskey> = emptyList()) : PasskeyTransfers {
    override val state = MutableStateFlow(settled())
    val outcomes = mutableMapOf<UInt, PasskeyChoiceOutcome>()
    val saves = mutableListOf<List<PasskeyChoice>>()
    var saveFailure: DernFailure? = null
    var starts = 0
    var forgotten = 0

    private fun settled(): PasskeyTransferState =
        if (waiting.isEmpty()) PasskeyTransferState.Idle else PasskeyTransferState.Waiting(waiting.size)

    override fun start() {
        starts++
    }

    override fun acknowledge() {
        state.value = PasskeyTransferState.Idle
    }

    override suspend fun refresh(): Boolean = waiting.isNotEmpty()

    override suspend fun received(): List<ReceivedPasskey> = waiting

    override suspend fun save(choices: List<PasskeyChoice>): List<PasskeyChoiceResult> {
        saves += choices
        saveFailure?.let { throw it }
        val results = choices.map { PasskeyChoiceResult(it.id, outcomes[it.id] ?: PasskeyChoiceOutcome.SAVED) }
        waiting = waiting.filterNot { passkey ->
            results.any { it.id == passkey.id && it.outcome == PasskeyChoiceOutcome.SAVED }
        }
        state.value = settled()
        return results
    }

    override suspend fun forget() {
        forgotten++
        waiting = emptyList()
        state.value = settled()
    }
}

/** The transfer over the real repository: what arrives reaches Rust once, is wiped here, and is never lost halfway. */
@RunWith(RobolectricTestRunner::class)
@Config(manifest = Config.NONE)
class PasskeyTransfersTest {
    private val harness = PasskeysHarness()
    private val client = harness.client
    private val scope = CoroutineScope(SupervisorJob() + Dispatchers.Default)

    @After
    fun stop() = scope.cancel()

    private fun transfers(source: PasskeyTransferSource) =
        RepositoryPasskeyTransfers(harness.repository, source, scope)

    private suspend fun PasskeyTransfers.await(condition: (PasskeyTransferState) -> Boolean) =
        withTimeout(5_000) { state.first(condition) }

    @Test
    fun whatArrivesGoesToRustAndIsWipedHere() = runBlocking {
        client.received = List(37) { received(it) }
        val document = """{"key":"$CXF_MARKER"}""".encodeToByteArray()
        val transfers = transfers { document }

        transfers.start()

        assertEquals(PasskeyTransferState.Waiting(37), transfers.await { it is PasskeyTransferState.Waiting })
        assertTrue(client.receivedDocument!!.contains(CXF_MARKER))
        assertTrue("the document was wiped", document.all { it == 0.toByte() })
    }

    @Test
    fun passkeysThatWaitAreNeverReplacedByAnotherTransfer() = runBlocking {
        client.received = listOf(received(1))
        val asked = AtomicInteger()
        val transfers = transfers {
            asked.incrementAndGet()
            ByteArray(1)
        }
        transfers.start()
        transfers.await { it is PasskeyTransferState.Waiting }

        transfers.start()
        transfers.start()

        assertEquals(1, asked.get())
        assertEquals(PasskeyTransferState.Waiting(1), transfers.state.value)
    }

    @Test
    fun aTransferWhoseWindowWentAwayGivesWayToANewOne() = runBlocking {
        client.received = listOf(received(1))
        val asked = AtomicInteger()
        val never = CompletableDeferred<ByteArray>()
        val transfers = transfers { if (asked.incrementAndGet() == 1) never.await() else ByteArray(1) }
        transfers.start()
        withTimeout(5_000) { while (asked.get() == 0) kotlinx.coroutines.delay(5) }

        transfers.start()

        transfers.await { it is PasskeyTransferState.Waiting }
        assertEquals(2, asked.get())
    }

    @Test
    fun aTransferThatBringsNothingSaysWhyAndCanRunAgain() = runBlocking {
        val answers = ArrayDeque<() -> ByteArray?>(
            listOf(
                { throw DernFailure.Failed("No app offered passkeys.") },
                { ByteArray(1) },
                { ByteArray(1) },
            ),
        )
        val transfers = transfers { answers.removeFirst()() }

        transfers.start()
        assertEquals("No app offered passkeys.", (transfers.await { it is PasskeyTransferState.Ended } as PasskeyTransferState.Ended).message)

        transfers.acknowledge()
        assertEquals(PasskeyTransferState.Idle, transfers.state.value)
        transfers.start()
        assertEquals(
            PasskeyTransferState.Ended(RepositoryPasskeyTransfers.NONE_TEXT),
            transfers.await { it is PasskeyTransferState.Ended },
        )

        transfers.acknowledge()
        client.receiveFailure = "malformed $CXF_MARKER"
        transfers.start()
        assertEquals(
            "the failure never quotes what arrived",
            PasskeyTransferState.Ended(RepositoryPasskeyTransfers.UNREADABLE_TEXT),
            transfers.await { it is PasskeyTransferState.Ended },
        )
    }

    @Test
    fun passkeysRustWipedAreNoLongerPromised() = runBlocking {
        client.received = listOf(received(1))
        val transfers = transfers { ByteArray(1) }
        transfers.start()
        transfers.await { it is PasskeyTransferState.Waiting }

        client.received = emptyList()

        assertFalse(transfers.refresh())
        assertEquals(PasskeyTransferState.Ended(RepositoryPasskeyTransfers.EXPIRED_TEXT), transfers.state.value)
    }

    @Test
    fun whatCouldNotBeSavedStillWaits() = runBlocking {
        client.received = listOf(received(1), received(2))
        client.outcomes[2u] = PasskeyChoiceOutcome.NOT_SAVED
        val transfers = transfers { ByteArray(1) }
        transfers.start()
        transfers.await { it is PasskeyTransferState.Waiting }

        val results = transfers.save(listOf(PasskeyChoice(1u, "at:space/personal"), PasskeyChoice(2u, "at:space/team")))

        assertEquals(listOf(PasskeyChoiceOutcome.SAVED, PasskeyChoiceOutcome.NOT_SAVED), results.map { it.outcome })
        assertEquals(PasskeyTransferState.Waiting(1), transfers.state.value)
        assertEquals(listOf("clearLoginIndex after importReceivedPasskeys"), harness.hooks.toList())

        transfers.forget()
        assertEquals(PasskeyTransferState.Idle, transfers.state.value)
        assertTrue(client.received.isEmpty())
    }
}

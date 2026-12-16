package academy.rawkode.dern.data

import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.runBlocking
import org.junit.Assert.assertArrayEquals
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Assert.fail
import org.junit.Test

/**
 * The client half of S5: a result that may carry a secret is dropped with
 * [DernFailure.Locked] when a lock lands while the call is in flight. The
 * fake client bumps the lock epoch inside every call, as the lock fan-out
 * does, and returns its result anyway, as a Rust guard that was bypassed
 * would.
 */
class RepositoryEpochGuardTest {
    /** Repository methods whose results may carry a secret. */
    private val secretMethods = setOf(
        "item", "saveItem", "restoreItemVersion", "itemHistory", "itemVersionDiff", "downloadAttachment",
        "generateSecret", "generateSshKey", "generatorHistory", "totpNow", "validateTotpSecret", "exportPlaintext",
        "exportPasskeysCxf", "exportDernBackup", "websiteIcon", "vaultConflicts", "splitRecoveryShares",
        "recoverSecretFromShares", "qrMatrix", "createPasskey",
    )

    @Test
    fun aLockDuringTheCallDropsEverySecretResultAndOnlyThose() {
        val dropped = mutableListOf<String>()
        for (method in repositoryMethods()) {
            val fakes = Fakes(onEveryCall = { it.lock.epoch.value += 1 })
            val repository = fakes.repository(Dispatchers.Unconfined)
            try {
                runBlocking { invokeRepository(method, repository, argumentsFor(method)) }
            } catch (_: DernFailure.Locked) {
                dropped += method.kotlinName
            }
        }
        assertEquals(secretMethods.sorted(), dropped.sorted())
    }

    @Test
    fun withoutALockTheSecretResultIsReturned() {
        val bytes = byteArrayOf(1, 2, 3)
        val fakes = Fakes(clientBehaviour = mapOf("downloadAttachment" to { _ -> bytes }))
        val repository = fakes.repository(Dispatchers.Unconfined)
        val result = runBlocking { repository.downloadAttachment("vault", "item", "blob") }
        assertArrayEquals(byteArrayOf(1, 2, 3), result)
    }

    @Test
    fun aDroppedAttachmentIsZeroed() {
        val bytes = byteArrayOf(1, 2, 3)
        val fakes = Fakes(onEveryCall = { it.lock.epoch.value += 1 }, clientBehaviour = mapOf("downloadAttachment" to { _ -> bytes }))
        val repository = fakes.repository(Dispatchers.Unconfined)
        try {
            runBlocking { repository.downloadAttachment("vault", "item", "blob") }
            fail("expected Locked")
        } catch (_: DernFailure.Locked) {
            assertArrayEquals(byteArrayOf(0, 0, 0), bytes)
        }
    }

    @Test
    fun aLockBeforeTheCallDoesNotDropALaterResult() {
        val fakes = Fakes()
        val repository = fakes.repository(Dispatchers.Unconfined)
        runBlocking { repository.lock() }
        val result = runBlocking { repository.generatorHistory(10u) }
        assertTrue(result.isEmpty())
    }
}

package academy.rawkode.dern.data

import kotlinx.coroutines.runBlocking
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test
import java.util.concurrent.Executors
import java.util.concurrent.Future
import java.util.concurrent.TimeUnit
import kotlin.time.Duration.Companion.milliseconds
import kotlin.time.Duration.Companion.seconds

/**
 * Rust's blocking approval callbacks resolve as approved only on the user's
 * approval, and as refused on rejection, timeout and lock.
 */
class PendingApprovalsTest {
    private val worker = Executors.newSingleThreadExecutor()
    private val lock = FakeLockController(Recorder())

    private fun ask(approvals: PendingApprovals): Future<Boolean> =
        worker.submit<Boolean> { approvals.request(ApprovalPrompt("123456", peerName = "Phone", peerKind = "full")) }

    private fun awaitPending(approvals: PendingApprovals): PendingApproval {
        repeat(500) {
            approvals.current.value?.let { return it }
            Thread.sleep(2)
        }
        error("no approval was published")
    }

    @Test
    fun theUsersApprovalCounts() {
        val approvals = PendingApprovals(lock, timeout = 10.seconds)
        val answer = ask(approvals)
        val pending = awaitPending(approvals)
        assertEquals(ApprovalPrompt("123456", "Phone", "full"), pending.prompt)
        pending.approve()
        assertTrue(answer.get(5, TimeUnit.SECONDS))
        assertNull(approvals.current.value)
    }

    @Test
    fun aRejectionRefuses() {
        val approvals = PendingApprovals(lock, timeout = 10.seconds)
        val answer = ask(approvals)
        awaitPending(approvals).reject()
        assertFalse(answer.get(5, TimeUnit.SECONDS))
    }

    @Test
    fun aLockRefusesAndALaterApprovalChangesNothing() {
        val approvals = PendingApprovals(lock, timeout = 10.seconds)
        val answer = ask(approvals)
        val pending = awaitPending(approvals)
        lock.lockNow(academy.rawkode.dern.core.LockReason.EXPLICIT)
        assertFalse(answer.get(5, TimeUnit.SECONDS))
        pending.approve()
        assertTrue(pending.isResolved)
        assertNull(approvals.current.value)
    }

    @Test
    fun theApprovalsLockHookAloneRefuses() {
        val approvals = PendingApprovals(lock, timeout = 10.seconds)
        val answer = ask(approvals)
        awaitPending(approvals)
        // Only the hook, without the epoch moving: the lock fan-out's
        // approvals stage refuses on its own.
        lock.lockHooks.runAll { it.run() }
        assertFalse(answer.get(5, TimeUnit.SECONDS))
        assertEquals(0L, lock.epoch.value)
    }

    @Test
    fun theTimeoutRefuses() {
        val approvals = PendingApprovals(lock, timeout = 50.milliseconds)
        val answer = ask(approvals)
        assertFalse(answer.get(5, TimeUnit.SECONDS))
        assertNull(approvals.current.value)
    }

    @Test
    fun theRepositorysLockRefusesAPendingApproval() {
        val fakes = Fakes()
        val repository = fakes.repository(kotlinx.coroutines.Dispatchers.Unconfined)
        val answer = worker.submit<Boolean> { fakes.approvals.request(ApprovalPrompt("654321")) }
        awaitPending(fakes.approvals)
        runBlocking { repository.lock() }
        assertFalse(answer.get(5, TimeUnit.SECONDS))
    }

    @Test
    fun theRepositorysLockReturnsOnlyOnceRustsListenerRefusedTheApproval() {
        val fakes = Fakes()
        fakes.lock.queueLocks = true
        val repository = fakes.repository(kotlinx.coroutines.Dispatchers.Unconfined)
        val answer = worker.submit<Boolean> { fakes.approvals.request(ApprovalPrompt("654321")) }
        awaitPending(fakes.approvals)

        runBlocking { repository.lock() }

        // One lock path: the refusal came from the approvals lock hook, after
        // the epoch moved, not from an early call in the repository.
        assertEquals(1L, fakes.lock.lockEpoch.value)
        assertFalse(answer.get(5, TimeUnit.SECONDS))
        assertNull(fakes.approvals.current.value)
    }
}

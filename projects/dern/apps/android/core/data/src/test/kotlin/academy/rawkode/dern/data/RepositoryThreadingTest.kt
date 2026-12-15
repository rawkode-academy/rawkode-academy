package academy.rawkode.dern.data

import kotlinx.coroutines.asCoroutineDispatcher
import kotlinx.coroutines.runBlocking
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Test
import java.util.concurrent.Executors
import kotlin.concurrent.thread

/**
 * No repository method runs a bindings call on its caller's thread: every
 * client and free-function call lands on the injected IO dispatcher. The
 * caller here stands in for the main thread.
 */
class RepositoryThreadingTest {
    @Test
    fun everyMethodCallsTheBindingsOnlyOnTheIoDispatcher() {
        val ioThreads = java.util.Collections.synchronizedSet(mutableSetOf<Thread>())
        val ioExecutor = Executors.newSingleThreadExecutor { task -> Thread(task, IO_THREAD).also { ioThreads += it } }
        val io = ioExecutor.asCoroutineDispatcher()
        val methods = repositoryMethods()
        assertTrue("expected the repository's methods", methods.size > 80)

        val withoutCalls = mutableListOf<String>()
        val offDispatcher = mutableListOf<String>()
        val visited = mutableListOf<String>()
        var failure: Throwable? = null
        fun visitAll() {
            for (method in methods) {
                val fakes = Fakes()
                val repository = fakes.repository(io)
                runBlocking { invokeRepository(method, repository, argumentsFor(method)) }
                visited += method.kotlinName
                val calls = synchronized(fakes.recorder.clientCalls) { fakes.recorder.clientCalls.toList() }
                if (calls.isEmpty()) withoutCalls += method.kotlinName
                calls.filter { it.thread !in ioThreads && CALLER_THREAD_CALLS[method.kotlinName] != it.name }
                    .forEach { offDispatcher += "${method.kotlinName} -> ${it.name} on ${it.thread.name}" }
            }
        }
        try {
            val caller = thread(name = CALLER_THREAD) {
                try {
                    visitAll()
                } catch (e: Throwable) {
                    failure = e
                }
            }
            caller.join()
        } finally {
            io.close()
        }
        failure?.let { throw it }
        assertEquals(methods.map { it.kotlinName }, visited)
        assertEquals("methods that never reached the client", emptyList<String>(), withoutCalls)
        assertEquals("bindings calls off the IO dispatcher", emptyList<String>(), offDispatcher)
    }

    private companion object {
        const val IO_THREAD = "dern-io-test"
        const val CALLER_THREAD = "dern-main-test"

        /**
         * The one call that runs on its caller's thread, on purpose: Rust's
         * `cancel_pending_oauth` only takes a short lock, never I/O, and it
         * must have ended the pending sign-in before the caller goes on, so
         * a cancel never lands on a sign-in started after it.
         */
        val CALLER_THREAD_CALLS = mapOf("cancelPendingOauthNow" to "cancelPendingOauth")
    }
}

package academy.rawkode.dern

import org.junit.Assert.assertEquals
import org.junit.Test

/** The lock hook registry: stage order, failures that never stop a lock, the main-thread stage. */
class LockHooksTest {
    private val ran = mutableListOf<String>()
    private val failures = mutableListOf<String>()
    private val hooks = LockHooks { name -> failures += name }

    @Test
    fun hooksRunByStageThenInRegistrationOrder() {
        hooks.register(LockStage.Window, "window") { ran += "window" }
        hooks.register(LockStage.Caches, "caches one") { ran += "caches one" }
        hooks.register(LockStage.Approvals, "approvals") { ran += "approvals" }
        hooks.register(LockStage.Caches, "caches two") { ran += "caches two" }
        hooks.register(LockStage.SignIn, "sign-in") { ran += "sign-in" }

        hooks.runAll { it.run() }

        assertEquals(listOf("approvals", "sign-in", "caches one", "caches two", "window"), ran)
    }

    @Test
    fun aThrowingHookIsReportedByNameAndTheRestStillRun() {
        hooks.register(LockStage.Approvals, "approvals") { throw IllegalStateException("secret detail") }
        hooks.register(LockStage.Caches, "caches") { ran += "caches" }
        hooks.register(LockStage.Window, "window") { throw RuntimeException("more detail") }
        hooks.register(LockStage.Window, "window two") { ran += "window two" }

        hooks.runAll { it.run() }

        assertEquals(listOf("caches", "window two"), ran)
        // The name only: a message could quote what the hook held.
        assertEquals(listOf("approvals", "window"), failures)
    }

    @Test
    fun interfaceHooksGoThroughTheMainThreadAfterTheOthers() {
        val posted = mutableListOf<Runnable>()
        hooks.register(LockStage.Interface, "root") { ran += "root" }
        hooks.register(LockStage.Caches, "caches") { ran += "caches" }

        hooks.runAll { posted += it }
        assertEquals(listOf("caches"), ran)

        posted.forEach { it.run() }
        assertEquals(listOf("caches", "root"), ran)
    }

    @Test
    fun aClosedRegistrationNoLongerRuns() {
        val registration = hooks.register(LockStage.Caches, "caches") { ran += "caches" }
        registration.close()

        hooks.runAll { it.run() }

        assertEquals(emptyList<String>(), ran)
    }
}

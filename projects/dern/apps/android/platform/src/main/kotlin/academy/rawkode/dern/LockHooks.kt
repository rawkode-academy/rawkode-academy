package academy.rawkode.dern

import android.util.Log
import java.util.concurrent.CopyOnWriteArrayList

/**
 * Where a [LockHooks] hook runs in the lock fan-out, in the order of the
 * Android design (§6.5). The lock epoch is bumped before any of them.
 */
enum class LockStage {
    /** Pending approvals resolve as refused, the sponsor session is cancelled. */
    Approvals,

    /** The sign-in keep-alive stops and the pending sign-in is forgotten. */
    SignIn,

    /** Sync stops; the login index, pending saves and the sensitive clip go. */
    Caches,

    /** Screenshots are forbidden again and the wake-up alarm is cancelled. */
    Window,

    /** UI state: posted to the main thread, after every other stage. */
    Interface,
}

/**
 * The hooks every lock runs after the epoch moved, whatever its cause.
 * Hooks run by [LockStage], then in registration order. A hook that throws
 * is logged by name only, never with its message, and the rest still run:
 * one failure must never leave a cache or a window unwiped.
 */
class LockHooks(
    private val reportFailure: (String) -> Unit = { name -> Log.w(TAG, "The lock hook $name failed") },
) {
    private class Entry(val stage: LockStage, val name: String, val hook: () -> Unit)

    private val entries = CopyOnWriteArrayList<Entry>()

    /**
     * Adds [hook], run on every lock at [stage]. [name] is what a failure
     * logs. Closing the result removes it.
     */
    fun register(stage: LockStage, name: String, hook: () -> Unit): AutoCloseable {
        val entry = Entry(stage, name, hook)
        entries += entry
        return AutoCloseable { entries.remove(entry) }
    }

    /**
     * Runs every hook in stage order. [LockStage.Interface] hooks go
     * through [onMainThread]; the others run on the calling thread, which
     * may be any thread.
     */
    fun runAll(onMainThread: (Runnable) -> Unit) {
        val ordered = entries.sortedBy { it.stage.ordinal }
        for (entry in ordered) {
            if (entry.stage == LockStage.Interface) {
                onMainThread(Runnable { run(entry) })
            } else {
                run(entry)
            }
        }
    }

    private fun run(entry: Entry) {
        try {
            entry.hook()
        } catch (_: Exception) {
            reportFailure(entry.name)
        }
    }

    private companion object {
        const val TAG = "DernLock"
    }
}

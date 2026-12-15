package academy.rawkode.dern.adapters

import academy.rawkode.dern.DernApplication
import academy.rawkode.dern.LockStage
import academy.rawkode.dern.client
import academy.rawkode.dern.lockNow
import academy.rawkode.dern.core.DernClientInterface
import academy.rawkode.dern.core.LockReason
import academy.rawkode.dern.core.UnlockOrigin
import academy.rawkode.dern.data.AutofillCaches
import academy.rawkode.dern.data.ClientHandle
import academy.rawkode.dern.data.LockController
import academy.rawkode.dern.data.SyncScheduler
import kotlinx.coroutines.flow.Flow
import kotlinx.coroutines.flow.StateFlow

/** [ClientHandle] over the process's one client, which [DernApplication] owns. */
class ApplicationClientHandle(private val application: DernApplication) : ClientHandle {
    override fun client(): DernClientInterface = application.client
}

/**
 * [LockController] over [DernApplication], whose client Rust owns the
 * session of: [lockNow] only asks Rust to lock, and Rust's lock listener
 * bumps `lockEpoch` and then runs the hooks registered here, for every
 * lock whatever its cause.
 */
class ApplicationLockController(private val application: DernApplication) : LockController {
    override val lockEpoch: StateFlow<Long>
        get() = application.lockEpoch

    override val screenCaptureAllowed: StateFlow<Boolean>
        get() = application.screenCaptureAllowed

    override fun allowScreenCapture(allowed: Boolean) {
        application.allowScreenCapture(allowed)
    }

    override fun lockNow(reason: LockReason) {
        application.lockNow(reason)
    }

    override suspend fun awaitLockRequests() {
        // The lock request is a session event; Rust calls the listener
        // before the event completes.
        application.awaitSessionEvents()
    }

    override fun registerLockHook(stage: LockStage, name: String, hook: () -> Unit): AutoCloseable =
        application.lockHooks.register(stage, name, hook)

    override fun onUnlocked(origin: UnlockOrigin) {
        // Schedules a sync and re-arms the wake-up alarm from Rust's
        // deadline; Rust already knows the origin from the unlock call.
        application.onUnlocked()
    }

    override fun onAccountReset() {
        application.onAccountReset()
    }
}

/** [AutofillCaches] over the runtime's login index. */
class RuntimeAutofillCaches(private val application: DernApplication) : AutofillCaches {
    override fun clearLoginIndex() {
        application.runtime.clearAutofillCaches()
    }
}

/** [SyncScheduler] over the runtime's outbox publisher. */
class RuntimeSyncScheduler(private val application: DernApplication) : SyncScheduler {
    override val syncChanges: Flow<Unit>
        get() = application.runtime.syncChanges

    override fun scheduleSync() {
        application.runtime.scheduleSync()
    }
}

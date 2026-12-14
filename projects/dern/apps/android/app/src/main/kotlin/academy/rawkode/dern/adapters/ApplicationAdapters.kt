package academy.rawkode.dern.adapters

import academy.rawkode.dern.DernApplication
import academy.rawkode.dern.client
import academy.rawkode.dern.core.DernClientInterface
import academy.rawkode.dern.core.LockReason
import academy.rawkode.dern.core.UnlockOrigin
import academy.rawkode.dern.data.AutofillCaches
import academy.rawkode.dern.data.ClientHandle
import academy.rawkode.dern.data.LockController
import academy.rawkode.dern.data.SyncScheduler
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.flow.Flow
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.launch

/** [ClientHandle] over the process's one client, which [DernApplication] owns. */
class ApplicationClientHandle(private val application: DernApplication) : ClientHandle {
    override fun client(): DernClientInterface = application.client
}

/**
 * [LockController] over [DernApplication]'s lock state: its `lockEpoch`,
 * which `lockNow` bumps before the rest of its fan-out, its screen-capture
 * opt-in and its unlock and reset hooks.
 */
class ApplicationLockController(
    private val application: DernApplication,
    scope: CoroutineScope,
) : LockController {
    private val captureAllowed = MutableStateFlow(application.screenshotsAllowed)

    init {
        // Every lock resets the opt-in in DernApplication; follow it.
        scope.launch {
            application.lockEpoch.collect { captureAllowed.value = application.screenshotsAllowed }
        }
    }

    override val lockEpoch: StateFlow<Long>
        get() = application.lockEpoch

    override val screenCaptureAllowed: StateFlow<Boolean> = captureAllowed.asStateFlow()

    override fun allowScreenCapture(allowed: Boolean) {
        application.allowScreenCapture(allowed)
        captureAllowed.value = application.screenshotsAllowed
    }

    override fun lockNow(reason: LockReason) {
        // DernApplication locks the legacy client for every reason; the
        // reason reaches Rust once the app runs the session client.
        application.lockNow()
    }

    override fun onUnlocked(origin: UnlockOrigin) {
        // Arms the background deadline when the main app is not in front,
        // as for a sheet unlock, and schedules a sync.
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

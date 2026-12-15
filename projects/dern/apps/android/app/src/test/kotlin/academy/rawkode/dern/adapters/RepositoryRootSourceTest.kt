package academy.rawkode.dern.adapters

import academy.rawkode.dern.LockHooks
import academy.rawkode.dern.LockStage
import academy.rawkode.dern.core.DernClientInterface
import academy.rawkode.dern.core.DeviceStatus
import academy.rawkode.dern.core.LockReason
import academy.rawkode.dern.core.UnlockOrigin
import academy.rawkode.dern.data.DernRepository
import academy.rawkode.dern.data.LockController
import academy.rawkode.dern.data.PendingApprovals
import academy.rawkode.dern.data.SignInLauncher
import academy.rawkode.dern.data.SyncScheduler
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.emptyFlow
import kotlinx.coroutines.runBlocking
import org.junit.Assert.assertEquals
import org.junit.Test
import java.lang.reflect.Proxy

/** [RepositoryRootSource] runs the unlocked upkeep (the icon opt-in move) only for an unlocked status. */
class RepositoryRootSourceTest {
    private class Lock : LockController {
        override val lockEpoch = MutableStateFlow(0L)
        override val screenCaptureAllowed = MutableStateFlow(false)
        private val hooks = LockHooks { }
        override fun allowScreenCapture(allowed: Boolean) {}
        override fun lockNow(reason: LockReason) {}
        override fun registerLockHook(stage: LockStage, name: String, hook: () -> Unit) = hooks.register(stage, name, hook)
        override fun onUnlocked(origin: UnlockOrigin) {}
        override fun onAccountReset() {}
    }

    private fun repository(status: DeviceStatus): DernRepository {
        val client = Proxy.newProxyInstance(
            DernClientInterface::class.java.classLoader,
            arrayOf(DernClientInterface::class.java),
        ) { _, method, _ ->
            if (method.name == "status") status else error("unexpected call ${method.name}")
        } as DernClientInterface
        val lock = Lock()
        return DernRepository(
            handle = { client },
            lock = lock,
            autofillCaches = { },
            sync = object : SyncScheduler {
                override val syncChanges = emptyFlow<Unit>()
                override fun scheduleSync() {}
            },
            deviceKeys = { },
            signIn = object : SignInLauncher {
                override fun open(url: String) {}
                override fun signInEnded() {}
            },
            recovery = { error("not used") },
            approvals = PendingApprovals(lock),
            io = Dispatchers.Unconfined,
        )
    }

    @Test
    fun anUnlockedStatusRunsTheUpkeepAndAFailureDoesNotStopTheRoot() {
        var runs = 0
        val source = RepositoryRootSource(repository(DeviceStatus.UNLOCKED), {}) {
            runs += 1
            throw IllegalStateException("locked meanwhile")
        }

        assertEquals(DeviceStatus.UNLOCKED, runBlocking { source.status() })
        assertEquals(1, runs)
    }

    @Test
    fun aLockedOrNewDeviceRunsNoUpkeep() {
        var runs = 0
        for (status in listOf(DeviceStatus.LOCKED, DeviceStatus.NOT_SET_UP)) {
            val source = RepositoryRootSource(repository(status), {}) { runs += 1 }
            assertEquals(status, runBlocking { source.status() })
        }
        assertEquals(0, runs)
    }
}

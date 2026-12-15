package academy.rawkode.dern.root

import academy.rawkode.dern.ForeignActivityLaunches
import academy.rawkode.dern.LockStage
import academy.rawkode.dern.adapters.ActivityHost
import academy.rawkode.dern.core.DeviceStatus
import academy.rawkode.dern.core.LockReason
import academy.rawkode.dern.core.UnlockMethod
import academy.rawkode.dern.core.UnlockOrigin
import academy.rawkode.dern.data.DernFailure
import academy.rawkode.dern.data.LockController
import academy.rawkode.dern.data.SessionActivity
import academy.rawkode.dern.feature.lock.UnlockSource
import academy.rawkode.dern.security.SecretInput
import academy.rawkode.dern.feature.generator.GeneratorDependencies
import academy.rawkode.dern.feature.vaults.ItemEditorDependencies
import android.app.Application
import androidx.lifecycle.ViewModel
import androidx.lifecycle.ViewModelProvider
import androidx.lifecycle.viewmodel.initializer
import androidx.lifecycle.viewmodel.viewModelFactory
import kotlinx.coroutines.CompletableDeferred
import kotlinx.coroutines.flow.Flow
import kotlinx.coroutines.flow.MutableSharedFlow
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.update

/** Records what the app announces about the foreign activities it opens. */
class RecordingForeignActivities : ForeignActivityLaunches {
    val calls = mutableListOf<String>()

    override fun expectForeignActivity() {
        calls += "expect"
    }

    override fun stopExpectingForeignActivity() {
        calls += "stop"
    }
}

/** A lock controller whose epoch the test bumps, as the lock fan-out does. */
class FakeLockController : LockController {
    private val epoch = MutableStateFlow(0L)
    private val capture = MutableStateFlow(false)
    val lockReasons = mutableListOf<LockReason>()

    override val lockEpoch: StateFlow<Long> = epoch
    override val screenCaptureAllowed: StateFlow<Boolean> = capture

    override fun allowScreenCapture(allowed: Boolean) {
        capture.value = allowed
    }

    private val hooks = mutableListOf<() -> Unit>()

    override fun lockNow(reason: LockReason) {
        lockReasons += reason
        bump()
        hooks.toList().forEach { it() }
    }

    /** Hooks run after the epoch moved, as the listener runs them. */
    override fun registerLockHook(stage: LockStage, name: String, hook: () -> Unit): AutoCloseable {
        hooks += hook
        return AutoCloseable { hooks -= hook }
    }

    override fun onUnlocked(origin: UnlockOrigin) {}

    override fun onAccountReset() = bump()

    /** What the lock fan-out does first: bump the epoch and reset the capture opt-in. */
    fun bump() {
        capture.value = false
        epoch.update { it + 1 }
    }
}

/** The status and account the root reads, set by the test. */
class FakeRootSource(
    @Volatile var status: DeviceStatus = DeviceStatus.LOCKED,
    @Volatile var did: String = "did:plc:first",
) : RootSource {
    /** When set, the next status read waits for it. */
    @Volatile var gate: CompletableDeferred<Unit>? = null
    @Volatile var statusReads = 0
    @Volatile var failure: DernFailure? = null
    val switches = mutableListOf<String>()

    override suspend fun status(): DeviceStatus {
        statusReads++
        gate?.let { gate = null; it.await() }
        failure?.let { throw it }
        return status
    }

    override suspend fun activeAccountDid(): String = did

    override suspend fun switchAccount(did: String): String {
        switches += did
        this.did = did
        return did
    }

    /** The repository's expired-sign-in reports, by lock epoch. */
    val expiries = MutableSharedFlow<Long>(extraBufferCapacity = 8)

    override val sessionExpiries: Flow<Long> = expiries

    /** When set, the next sign-in fails with it. */
    @Volatile var reauthorizeFailure: DernFailure? = null
    @Volatile var reauthorizations = 0

    override suspend fun reauthorize() {
        reauthorizations++
        reauthorizeFailure?.let { reauthorizeFailure = null; throw it }
    }
}

/** Counts the main activity's upkeep calls. */
class FakeSessionUpkeep : SessionUpkeep {
    var foregrounds = 0
    var destroyed = 0

    override fun onForeground() {
        foregrounds++
    }

    override fun onMainActivityDestroyed() {
        destroyed++
    }
}

/**
 * Opens the keyring as Rust would for [root]: [passphrase] or the device
 * key, after which the status reads unlocked. Anything else fails with
 * Rust's wrong-passphrase text.
 */
class FakeUnlockSource(
    private val root: FakeRootSource,
    var method: UnlockMethod = UnlockMethod.PASSPHRASE,
    private val passphrase: String = "correct horse",
) : UnlockSource {
    val unlocks = mutableListOf<UnlockMethod>()

    override suspend fun unlockMethod(): UnlockMethod = method

    override suspend fun unlock(method: UnlockMethod, passphrase: SecretInput?) {
        unlocks += method
        val typed = passphrase?.use { String(it) }
        if (method == UnlockMethod.PASSPHRASE && typed != this.passphrase) {
            throw DernFailure.Failed(WRONG_PASSPHRASE_TEXT)
        }
        root.status = DeviceStatus.UNLOCKED
    }

    companion object {
        const val WRONG_PASSPHRASE_TEXT = "wrong passphrase or corrupted keyring"
    }
}

/** Fake root dependencies; tests replace them before launching the activity. */
class FakeRootDependencies : RootDependencies {
    override val activityHost = ActivityHost()
    override val lockController = FakeLockController()
    var activityReports = 0
    override val sessionActivity = SessionActivity { activityReports++ }
    override val rootSource = FakeRootSource()
    override val sessionUpkeep = FakeSessionUpkeep()
    override val unlockSource = FakeUnlockSource(rootSource)
    override var generator: GeneratorDependencies? = null
    override var itemEditor: ItemEditorDependencies? = null
}

/**
 * The application the root tests run in: no native runtime, and the
 * dependencies of the test in progress.
 */
class TestRootApplication : Application(), RootDependencies.Provider {
    var dependencies = FakeRootDependencies()
    override val rootDependencies: RootDependencies
        get() = dependencies
}

/** A session ViewModel that records being cleared, as one holding decrypted data would. */
class ProbeViewModel : ViewModel() {
    var cleared = false
        private set

    override fun onCleared() {
        cleared = true
    }

    companion object {
        /** The probe in [session]'s own store. */
        fun of(session: SessionHolder): ProbeViewModel =
            ViewModelProvider.create(session, viewModelFactory { initializer { ProbeViewModel() } })[ProbeViewModel::class]
    }
}

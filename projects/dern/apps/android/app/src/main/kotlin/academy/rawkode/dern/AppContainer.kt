package academy.rawkode.dern

import academy.rawkode.dern.adapters.AccountRecoveryCeremonies
import academy.rawkode.dern.adapters.ActivityHost
import academy.rawkode.dern.adapters.ApplicationClientHandle
import academy.rawkode.dern.adapters.ApplicationLockController
import academy.rawkode.dern.adapters.KeystoreDeviceKeyVault
import academy.rawkode.dern.adapters.RuntimeAutofillCaches
import academy.rawkode.dern.adapters.RuntimeSyncScheduler
import academy.rawkode.dern.adapters.SystemDeviceName
import academy.rawkode.dern.adapters.ThrottledSessionActivity
import academy.rawkode.dern.adapters.UnavailableSignInLauncher
import academy.rawkode.dern.data.ClientHandle
import academy.rawkode.dern.data.DeviceName
import academy.rawkode.dern.data.DernRepository
import academy.rawkode.dern.data.LockController
import academy.rawkode.dern.data.PendingApprovals
import academy.rawkode.dern.data.ProtectionProvider
import academy.rawkode.dern.data.SessionActivity
import android.content.Context
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.SupervisorJob

/**
 * The native app's object graph, built by hand: the adapters over
 * [DernApplication] and the repository the screens call. One per process,
 * like the client it wraps.
 */
class AppContainer(application: DernApplication) {
    private val scope = CoroutineScope(SupervisorJob() + Dispatchers.Default)

    /** The activity BiometricPrompt, Credential Manager and the pickers use. */
    val activityHost = ActivityHost()

    /** The process's one client. */
    val clientHandle: ClientHandle = ApplicationClientHandle(application)

    /** Lock state; its epoch is the lock signal every screen watches. */
    val lockController: LockController = ApplicationLockController(application, scope)

    /** Moves the idle deadline on user activity. */
    val sessionActivity: SessionActivity = ThrottledSessionActivity(clientHandle, scope, Dispatchers.IO)

    /** Pairing codes waiting for the user. */
    val approvals = PendingApprovals(lockController)

    /** This device's name, to prefill set-up. */
    val deviceName: DeviceName = SystemDeviceName(application)

    /** The Keystore device key, prompting on the attached activity. */
    private val deviceKeys = KeystoreDeviceKeyVault(activityHost)

    /** The typed repository over the client. */
    val repository = DernRepository(
        handle = clientHandle,
        lock = lockController,
        autofillCaches = RuntimeAutofillCaches(application),
        sync = RuntimeSyncScheduler(application),
        deviceKeys = deviceKeys,
        signIn = UnavailableSignInLauncher(clientHandle),
        recovery = AccountRecoveryCeremonies(activityHost),
        approvals = approvals,
    )

    /** New protections, unlock protections and re-authentication, a fresh prompt every time. */
    val protection = ProtectionProvider(deviceKeys, repository)

    companion object {
        @Volatile
        private var instance: AppContainer? = null

        /** The process's container, built on first use. */
        fun from(context: Context): AppContainer {
            instance?.let { return it }
            return synchronized(this) {
                instance ?: AppContainer(context.applicationContext as DernApplication).also { instance = it }
            }
        }
    }
}

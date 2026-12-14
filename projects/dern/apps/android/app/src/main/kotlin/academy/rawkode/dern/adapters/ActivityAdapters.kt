package academy.rawkode.dern.adapters

import academy.rawkode.dern.AccountRecovery
import academy.rawkode.dern.AndroidKeystoreWrapper
import academy.rawkode.dern.core.RecoveryProvider
import academy.rawkode.dern.core.RecoverySettings
import academy.rawkode.dern.data.ClientHandle
import academy.rawkode.dern.data.DernFailure
import academy.rawkode.dern.data.DeviceKeyStorage
import academy.rawkode.dern.data.DeviceName
import academy.rawkode.dern.data.RecoveryCeremonies
import academy.rawkode.dern.data.RecoveryCeremony
import academy.rawkode.dern.data.SignInLauncher
import academy.rawkode.dern.keyringDir
import android.content.Context
import android.os.Build
import android.provider.Settings
import androidx.fragment.app.FragmentActivity
import java.lang.ref.WeakReference

/**
 * The activity new code may use for BiometricPrompt, Credential Manager
 * and the document pickers. `MainActivity` attaches itself on create and
 * detaches on destroy. A call while none is attached fails at once; it
 * never waits for one.
 */
class ActivityHost {
    @Volatile
    private var attached: WeakReference<FragmentActivity>? = null

    /** Makes [activity] the current one. */
    fun attach(activity: FragmentActivity) {
        attached = WeakReference(activity)
    }

    /** Forgets [activity] if it is the current one. */
    fun detach(activity: FragmentActivity) {
        if (attached?.get() === activity) attached = null
    }

    /** The attached, live activity, or a failure the UI can show. */
    fun require(): FragmentActivity {
        val activity = attached?.get()
        if (activity == null || activity.isFinishing || activity.isDestroyed) {
            throw DernFailure.Failed(NO_ACTIVITY_TEXT)
        }
        return activity
    }

    private companion object {
        const val NO_ACTIVITY_TEXT = "Open Dern to continue."
    }
}

/** [RecoveryCeremonies] over [AccountRecovery] on the attached activity. */
class AccountRecoveryCeremonies(private val host: ActivityHost) : RecoveryCeremonies {
    override fun create(): RecoveryCeremony {
        val recovery = AccountRecovery(host.require())
        return object : RecoveryCeremony {
            override val provider: RecoveryProvider = recovery

            override fun settings(deviceName: String): RecoverySettings = recovery.settings(deviceName)

            override suspend fun <T> perform(block: suspend () -> T): T = recovery.perform(block)
        }
    }
}

/** [DeviceKeyStorage] over [AndroidKeystoreWrapper] for the keyring in `filesDir/dern`. */
class KeystoreDeviceKeyStorage(private val host: ActivityHost) : DeviceKeyStorage {
    override fun deleteStoredKey() {
        val activity = host.require()
        AndroidKeystoreWrapper(activity, keyringDir(activity)).deleteStoredKey()
    }
}

/** [DeviceName] from the name the user set in system settings, else the model. */
class SystemDeviceName(private val context: Context) : DeviceName {
    override fun deviceName(): String {
        val configured = runCatching {
            Settings.Global.getString(context.contentResolver, Settings.Global.DEVICE_NAME)
        }.getOrNull()
        return configured?.trim()?.takeIf { it.isNotEmpty() } ?: Build.MODEL
    }
}

/**
 * A [SignInLauncher] that opens nothing until the Custom Tabs launcher
 * lands with the sign-in screens: it cancels the pending sign-in at once,
 * so a set-up never waits on a page nobody can see.
 */
class UnavailableSignInLauncher(private val handle: ClientHandle) : SignInLauncher {
    override fun open(url: String) {
        runCatching { handle.client().cancelPendingOauth() }
    }

    override fun signInEnded() {}
}

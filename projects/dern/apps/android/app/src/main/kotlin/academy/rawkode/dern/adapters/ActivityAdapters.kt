package academy.rawkode.dern.adapters

import academy.rawkode.dern.AccountRecovery
import academy.rawkode.dern.AndroidKeystoreWrapper
import academy.rawkode.dern.AndroidPresenceKey
import academy.rawkode.dern.ForeignActivityLaunches
import academy.rawkode.dern.PresenceKeyInvalidatedException
import academy.rawkode.dern.core.RecoveryProvider
import academy.rawkode.dern.core.RecoverySettings
import academy.rawkode.dern.data.DernFailure
import academy.rawkode.dern.data.DeviceKeyVault
import academy.rawkode.dern.data.DeviceName
import academy.rawkode.dern.data.PresenceKeyInvalidated
import academy.rawkode.dern.data.PresencePublicKey
import academy.rawkode.dern.data.PresenceSigner
import academy.rawkode.dern.data.RecoveryCeremonies
import academy.rawkode.dern.data.RecoveryCeremony
import academy.rawkode.dern.data.StagedDeviceKey
import academy.rawkode.dern.data.UnlockPurpose
import academy.rawkode.dern.keyringDir
import android.content.Context
import android.os.Build
import android.provider.Settings
import androidx.fragment.app.FragmentActivity
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.withContext
import java.lang.ref.WeakReference

/**
 * The activity new code may use for BiometricPrompt, Credential Manager
 * and the document pickers. `MainActivity` attaches itself on create and
 * detaches on destroy. A call while none is attached fails at once; it
 * never waits for one.
 *
 * Every picker, Custom Tab and Credential Manager ceremony the app opens
 * over the main activity is announced to [foreignActivities] first, so the
 * main activity stopping under it is not reported as the app going to the
 * background ([ForeignActivityLaunches]).
 */
class ActivityHost(val foreignActivities: ForeignActivityLaunches? = null) {
    @Volatile
    private var attached: WeakReference<FragmentActivity>? = null

    /** Launches whose result has not arrived yet; main thread only. */
    private val pendingResults = mutableListOf<PendingResult>()

    /**
     * Makes [activity] the current one. A launch still waiting for its
     * result is registered on [activity] too: when the activity that
     * started a picker is recreated while the picker is open, the result
     * goes to the new activity's registry, which hands it on here.
     */
    fun attach(activity: FragmentActivity) {
        attached = WeakReference(activity)
        pendingResults.toList().forEach { it.registerOn(activity) }
    }

    /** Tracks [pending] until [forget]; call on the main thread. */
    internal fun track(pending: PendingResult) {
        pendingResults += pending
    }

    /** Stops tracking [pending]; call on the main thread. */
    internal fun forget(pending: PendingResult) {
        pendingResults -= pending
    }

    /** Forgets [activity] if it is the current one. */
    fun detach(activity: FragmentActivity) {
        if (attached?.get() === activity) attached = null
    }

    /** The attached, live activity, or a failure the UI can show. */
    fun require(): FragmentActivity = current() ?: throw DernFailure.Failed(NO_ACTIVITY_TEXT)

    /** The attached, live activity, or `null` when none is attached. */
    fun current(): FragmentActivity? {
        val activity = attached?.get()
        if (activity == null || activity.isFinishing || activity.isDestroyed) return null
        return activity
    }

    private companion object {
        const val NO_ACTIVITY_TEXT = "Open Dern to continue."
    }
}

/** [RecoveryCeremonies] over [AccountRecovery] on the attached activity. */
class AccountRecoveryCeremonies(private val host: ActivityHost) : RecoveryCeremonies {
    override fun create(): RecoveryCeremony {
        val recovery = AccountRecovery(host.require(), host.foreignActivities)
        return object : RecoveryCeremony {
            override val provider: RecoveryProvider = recovery

            override fun settings(deviceName: String): RecoverySettings = recovery.settings(deviceName)

            override suspend fun <T> perform(block: suspend () -> T): T = recovery.perform(block)
        }
    }
}

/**
 * [DeviceKeyVault] over [AndroidKeystoreWrapper] for the keyring in
 * `filesDir/dern`. Only [create] and [unwrap] bind to the attached
 * activity, because only their BiometricPrompt needs one; whether a key
 * is stored, what the device can enrol and deleting the key read the
 * [application] context, so they work while no activity is attached. Each
 * [unwrap] prompts again, with the purpose as the prompt's title; nothing
 * is cached here.
 */
class KeystoreDeviceKeyVault(
    private val application: Context,
    private val host: ActivityHost,
) : DeviceKeyVault {
    private fun wrapper(): AndroidKeystoreWrapper {
        val activity = host.require()
        return AndroidKeystoreWrapper(activity, keyringDir(activity))
    }

    override val stored: Boolean
        get() = AndroidKeystoreWrapper.isStored(keyringDir(application))

    override val available: Boolean
        get() = AndroidKeystoreWrapper.isAvailable(application)

    override val strongBiometricAvailable: Boolean
        get() = AndroidKeystoreWrapper.isStrongBiometricAvailable(application)

    override val biometricOnly: Boolean
        get() = AndroidKeystoreWrapper.isStoredBiometricOnly(keyringDir(application))

    override suspend fun create(biometricOnly: Boolean): StagedDeviceKey {
        val staged = wrapper().create(biometricOnly)
        return object : StagedDeviceKey {
            override val key: ByteArray = staged.key
            override fun commit() = staged.commit()
            override fun rollback() = staged.rollback()
        }
    }

    override suspend fun unwrap(purpose: UnlockPurpose): ByteArray =
        wrapper().unwrap(purpose.title, purpose.subtitle)

    override fun deleteStoredKey() {
        AndroidKeystoreWrapper.deleteStoredKey(keyringDir(application))
    }
}

/**
 * [PresenceSigner] over [AndroidPresenceKey]. Making the key needs no
 * activity and runs off the main thread; only [sign] binds to the attached
 * activity, for its BiometricPrompt, which names [UnlockPurpose]. The key's
 * mode follows the device key's binding and what this device can do.
 */
class KeystorePresenceSigner(
    private val application: Context,
    private val host: ActivityHost,
) : PresenceSigner {
    override suspend fun publicKey(biometricOnly: Boolean): PresencePublicKey = withContext(Dispatchers.IO) {
        val key = AndroidPresenceKey.publicKey(AndroidPresenceKey.mode(application, biometricOnly))
        PresencePublicKey(key.encoded, key.created)
    }

    override suspend fun sign(biometricOnly: Boolean, purpose: UnlockPurpose, message: ByteArray): ByteArray {
        val signer = AndroidPresenceKey(host.require())
        return try {
            signer.sign(AndroidPresenceKey.mode(application, biometricOnly), message, purpose.title, purpose.subtitle)
        } catch (e: PresenceKeyInvalidatedException) {
            throw PresenceKeyInvalidated(e.message ?: "The key that confirms it is you needs to be set up again.")
        }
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

package academy.rawkode.dern.data

import academy.rawkode.dern.LockStage
import academy.rawkode.dern.core.DernClientInterface
import academy.rawkode.dern.core.LockReason
import academy.rawkode.dern.core.RecoveryProvider
import academy.rawkode.dern.core.RecoverySettings
import academy.rawkode.dern.autofill.ChromeChannelStatus
import academy.rawkode.dern.core.UnlockOrigin
import android.net.Uri
import kotlinx.coroutines.flow.Flow
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow

// The services the repository and the screens need from the platform. :app
// implements each one as a small adapter over the Kotlin in :platform, so
// new code never reaches into the moved, security-critical classes.

/** The process's one Rust client, shared with the autofill and credential sheets. */
fun interface ClientHandle {
    /** The client. Never constructed by the repository itself. */
    fun client(): DernClientInterface
}

/**
 * The app's lock state. [lockEpoch] is the lock signal every Kotlin
 * collector watches: the lock fan-out bumps it before anything else, so a
 * result that completes after a lock always sees a changed epoch.
 *
 * Every lock, whatever its cause, reaches Kotlin through Rust's lock
 * listener: [lockNow] only asks Rust to lock.
 */
interface LockController {
    /** Increments on every lock and account reset. */
    val lockEpoch: StateFlow<Long>

    /** Whether the user allowed screenshots of the main window until the next lock. */
    val screenCaptureAllowed: StateFlow<Boolean>

    /** Allows or forbids screenshots of the main window until the next lock. */
    fun allowScreenCapture(allowed: Boolean)

    /**
     * Asks Rust to lock now, for [reason]. Safe on any thread; the fan-out
     * follows from Rust. The request is queued behind the lifecycle events
     * reported before it, so this returns before Rust locks: until Rust runs
     * it, Rust's lock generation guard is what refuses a secret result, and
     * [lockEpoch] moves only when Rust's listener runs. A caller that must
     * see the lock done awaits [awaitLockRequests].
     */
    fun lockNow(reason: LockReason)

    /**
     * Returns once every lock asked for so far ran in Rust and its
     * listener moved [lockEpoch] and ran the hooks.
     */
    suspend fun awaitLockRequests() {}

    /**
     * Runs [hook] on every lock at [stage], after the epoch moved. A hook
     * that throws is logged by [name] and the rest still run. Closing the
     * result removes it.
     */
    fun registerLockHook(stage: LockStage, name: String, hook: () -> Unit): AutoCloseable

    /** Tells the app it unlocked from [origin]: a sync, and the wake-up alarm re-armed from Rust's deadline. */
    fun onUnlocked(origin: UnlockOrigin)

    /** Tells the app the local account was wiped: Rust locks for the reset, and the fan-out wipes caches and clipboard. */
    fun onAccountReset()
}

/** Reports user activity to the Rust session, so the idle deadline moves. */
fun interface SessionActivity {
    /** The user touched, typed or opened something. Cheap: throttled by the adapter. */
    fun recordActivity()
}

/** The autofill caches that hold decrypted login metadata. */
fun interface AutofillCaches {
    /** Drops the login index the autofill service matches against. */
    fun clearLoginIndex()
}

/** The background publisher of the encrypted outbox. */
interface SyncScheduler {
    /** Emits whenever a background sync changed what the vaults hold. */
    val syncChanges: Flow<Unit>

    /** Publishes the outbox soon, retrying with backoff. */
    fun scheduleSync()
}

/** The Keystore-wrapped device key, as far as the repository needs it. */
fun interface DeviceKeyStorage {
    /** Deletes the wrapped key and its Keystore entry. */
    fun deleteStoredKey()
}

/**
 * A new device key, sealed in the Keystore but not yet in place: [commit]
 * makes it the stored key once Rust re-sealed the keyring with it,
 * [rollback] drops it when that failed. Whoever holds it zeroes [key].
 */
interface StagedDeviceKey {
    /** The raw key Rust seals the keyring with. */
    val key: ByteArray

    /** Replaces the stored key with this one. */
    fun commit()

    /** Drops this key and leaves the stored one as it was. */
    fun rollback()
}

/**
 * The Keystore-wrapped device key that protects a keyring sealed with
 * biometrics or the screen lock. Every [unwrap] shows a fresh system
 * prompt: nothing is cached across calls.
 */
interface DeviceKeyVault : DeviceKeyStorage {
    /** Whether a wrapped key is stored on this device. */
    val stored: Boolean

    /** Whether a screen lock or a strong biometric is enrolled. */
    val available: Boolean

    /** Whether a class 3 biometric is enrolled, which a biometric-only key needs. */
    val strongBiometricAvailable: Boolean

    /** Whether the stored key is bound to strong biometrics only; its presence key must be too. */
    val biometricOnly: Boolean

    /** Creates and seals a new key; the prompt confirms the user. */
    suspend fun create(biometricOnly: Boolean): StagedDeviceKey

    /** Unwraps the stored key after a prompt that names [purpose]. */
    suspend fun unwrap(purpose: UnlockPurpose): ByteArray
}

/** The public half of this device's presence key. */
class PresencePublicKey(
    /** The X.509 `SubjectPublicKeyInfo` Rust seals in the keyring. */
    val encoded: ByteArray,
    /** True when the key was made by this call, so the keyring cannot hold it yet. */
    val created: Boolean,
)

/** The presence key is gone or the platform invalidated it: it needs a new enrolment. */
class PresenceKeyInvalidated(message: String) : Exception(message)

/**
 * The device's presence key (WP-C4): an auth-bound hardware key whose
 * signature over a re-authentication challenge proves to Rust that a person
 * was at the device just now. Every [sign] shows a fresh system prompt;
 * nothing is cached. The key follows the device key's binding: strong
 * biometrics only when the device key is [biometricOnly].
 */
interface PresenceSigner {
    /** The presence key's public half, made without a prompt when none exists. */
    suspend fun publicKey(biometricOnly: Boolean): PresencePublicKey

    /**
     * Signs [message], exactly the bytes Rust gave, after a prompt that
     * names [purpose]. Throws [PresenceKeyInvalidated] when the key needs a
     * new enrolment.
     */
    suspend fun sign(biometricOnly: Boolean, purpose: UnlockPurpose, message: ByteArray): ByteArray
}

/** One passkey ceremony with Credential Manager, bound to the current activity. */
interface RecoveryCeremony {
    /** The provider Rust calls back for the passkey assertions. */
    val provider: RecoveryProvider

    /** The relying party and signer pins, from compiled constants, for [deviceName]. */
    fun settings(deviceName: String): RecoverySettings

    /** Runs [block], turning a cancelled or failed passkey prompt into its user text. */
    suspend fun <T> perform(block: suspend () -> T): T
}

/** Starts passkey ceremonies. */
fun interface RecoveryCeremonies {
    /** A new ceremony; fails when no activity is attached. */
    fun create(): RecoveryCeremony
}

/** Opens sign-in pages and tracks the pending sign-in. */
interface SignInLauncher {
    /**
     * Opens [url] in a Custom Tab. Refuses anything but `https` with a
     * host: a refused URL cancels the pending sign-in, and [takeRefusal]
     * then names why. Called from Rust's worker threads.
     */
    fun open(url: String)

    /** The sign-in ended, whatever its outcome: stop the keep-alive and clear the pending URL. */
    fun signInEnded()

    /**
     * Why [open] last refused a sign-in page, once: the failure the user
     * sees instead of the cancellation Rust reports. `null` when nothing
     * was refused since the last call.
     */
    fun takeRefusal(): DernFailure? = null
}

/**
 * The sign-in waiting for the user in the browser. The pending sign-in
 * card and the shell banner show while [pendingSignInUrl] is set; the
 * launcher publishes it and clears it when the sign-in ends or Dern locks.
 */
class SignInState {
    private val pending = MutableStateFlow<String?>(null)

    /** The page the user is signing in on, or `null` when no sign-in is pending. */
    val pendingSignInUrl: StateFlow<String?> = pending.asStateFlow()

    /** A sign-in is waiting on [url]. */
    fun publish(url: String) {
        pending.value = url
    }

    /** No sign-in is pending any more. */
    fun clear() {
        pending.value = null
    }
}

/** A document's bytes, read through a stream that stops at the size cap. */
class BoundedBytes(val displayName: String?, val bytes: ByteArray)

/**
 * The Storage Access Framework, for imports and exports. Exports go
 * through [exportToDocument], which orders the steps and deletes the
 * document when they do not all complete.
 */
interface DocumentIo {
    /**
     * Asks the user where to create [name]. Returns `null` when the user
     * cancels. [localOnly] hints the picker away from cloud providers.
     */
    suspend fun pickForCreate(name: String, mimeType: String, localOnly: Boolean): Uri?

    /** Writes [bytes] to [uri], truncating whatever it held (mode `"wt"`). */
    suspend fun write(uri: Uri, bytes: ByteArray)

    /** Deletes a document this app just created, after a failed or abandoned export. */
    suspend fun delete(uri: Uri)

    /**
     * Asks the user for a document of one of [mimeTypes] and reads it. A
     * document longer than [MAXIMUM_DOCUMENT_BYTES] is refused whatever
     * size its provider reports. Returns `null` when the user cancels.
     */
    suspend fun pickForOpen(mimeTypes: List<String>): BoundedBytes?

    companion object {
        /** The largest document Dern reads: 64 MB, the size limit of a phone's own backups. */
        const val MAXIMUM_DOCUMENT_BYTES: Int = 64 * 1024 * 1024
    }
}

/** A contact the user picked from the system contacts. */
data class SystemContact(
    val contactUri: String,
    val lookupKey: String?,
    val displayName: String,
    val givenName: String?,
    val familyName: String?,
    val emails: List<String>,
    val phones: List<String>,
    val company: String?,
    val jobTitle: String?,
    val street: String?,
    val city: String?,
    val state: String?,
    val postalCode: String?,
    val country: String?,
    val website: String?,
    val note: String?,
)

/** The system contact picker. */
fun interface ContactPicker {
    /** Asks the user for a contact; `null` when the user cancels. */
    suspend fun pickContact(): SystemContact?
}

/** Whether this device offers autofill, and whether Dern is the service. */
data class AutofillServiceStatus(val supported: Boolean, val enabled: Boolean)

/** The system settings the Autofill & Passkeys card opens. */
interface AutofillSettingsIntents {
    /** Whether autofill is supported and Dern is the selected service. */
    fun autofillStatus(): AutofillServiceStatus

    /** Asks the system to make Dern the autofill service. `false` when nothing opened. */
    fun requestSetAutofillService(): Boolean

    /** Opens the passkey and password provider settings, else the autofill ones. */
    fun openCredentialProviderSettings(): Boolean

    /** The installed Chrome channels with a verified signing certificate, and their third-party autofill mode. */
    fun chromeChannels(): List<ChromeChannelStatus>

    /** Opens the autofill settings of the verified Chrome channel [packageName]. */
    fun openChromeAutofillSettings(packageName: String): Boolean
}

/** An installed app the user can choose to trust as a browser. */
data class InstalledApp(
    val packageName: String,
    val label: String,
    /** It opens any website, as a browser does. */
    val browser: Boolean,
)

/** The apps on this phone, for the trusted browsers setting. Every call blocks. */
interface InstalledApps {
    /**
     * The apps the user could trust as browsers, by name: neither Dern nor
     * one it already has built in.
     */
    fun candidates(): List<InstalledApp>

    /** The name of the installed app [packageName], or `null` when it is not installed. */
    fun label(packageName: String): String?

    /** The SHA-256 digests of the certificates [packageName] is signed with now, in lower-case hex. */
    fun certSha256s(packageName: String): List<String>
}

/** The name the user gave this device. */
fun interface DeviceName {
    /** The configured device name, else the model. */
    fun deviceName(): String
}

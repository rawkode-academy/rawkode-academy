package academy.rawkode.dern.root

import academy.rawkode.dern.adapters.ActivityHost
import academy.rawkode.dern.core.DeviceStatus
import academy.rawkode.dern.core.TotpCode
import academy.rawkode.dern.data.ItemReference
import academy.rawkode.dern.data.LockController
import academy.rawkode.dern.data.SensitiveClipboard
import academy.rawkode.dern.data.SessionActivity
import academy.rawkode.dern.data.SignInState
import academy.rawkode.dern.data.WatchtowerAudits
import academy.rawkode.dern.feature.devices.DevicesDependencies
import academy.rawkode.dern.feature.generator.GeneratorDependencies
import academy.rawkode.dern.feature.lock.UnlockSource
import academy.rawkode.dern.feature.passkeys.PasskeyTransfers
import academy.rawkode.dern.feature.passkeys.PasskeysService
import academy.rawkode.dern.feature.vaults.ItemDetailDependencies
import academy.rawkode.dern.feature.vaults.ItemEditorDependencies
import academy.rawkode.dern.feature.vaults.VaultsDependencies
import academy.rawkode.dern.onboarding.OnboardingService
import academy.rawkode.dern.purge.PurgeService
import academy.rawkode.dern.recovery.RecoveryShares
import academy.rawkode.dern.settings.SettingsDependencies
import academy.rawkode.dern.transfer.TransferDependencies
import academy.rawkode.dern.ui.theme.DernAppearance
import android.content.Context
import kotlinx.coroutines.flow.Flow
import kotlinx.coroutines.flow.StateFlow

/**
 * What the root needs to pick a graph: the device's status and the active
 * account. A narrow view of `DernRepository`, so the root's tests run
 * without the Rust core.
 */
interface RootSource {
    /** Not set up, locked or unlocked, after Rust's lazy deadline check. */
    suspend fun status(): DeviceStatus

    /** The DID of the account the app is unlocked as. */
    suspend fun activeAccountDid(): String

    /** Makes [did] the active account; returns the DID now active. */
    suspend fun switchAccount(did: String): String

    /**
     * The lock epoch of every repository call that failed because the
     * stored sign-in expired. The vaults stay open; the shell offers to
     * sign in again.
     */
    val sessionExpiries: Flow<Long>

    /** Signs the active account in again in the browser (Rust's `reauthorize`); the keyring stays unlocked. */
    suspend fun reauthorize()
}

/**
 * The sign-in waiting in the browser, for the pending sign-in card: open
 * the page again, cancel it, or hand Rust the address the browser ended on.
 */
interface PendingSignIn {
    /** The sign-in page waiting, if any. */
    val state: SignInState

    /** Opens the waiting sign-in page again. */
    fun reopen()

    /** Cancels the waiting sign-in. */
    suspend fun cancel()

    /** Hands Rust the address the browser ended on; Rust validates it. */
    suspend fun submitCallback(callbackUrl: String)
}

/** The session upkeep the main activity runs on the platform's behalf. */
interface SessionUpkeep {
    /**
     * The main activity started or resumed: Rust checks its deadlines
     * (`sessionState`, which locks when one passed while the process slept)
     * and expires an overdue sensitive clip (`expireClipboard`).
     */
    fun onForeground()

    /** The main activity is being destroyed: stop the sign-in keep-alive service. */
    fun onMainActivityDestroyed()
}

/** What the onboarding graph needs from the app. */
interface OnboardingDependencies {
    /** Create, pair and recover, over the repository. */
    val service: OnboardingService

    /** The sign-in waiting in the browser, for the pending sign-in card. */
    val signInState: SignInState

    /** Opens the pending sign-in page again. */
    fun reopenSignIn()
}

/** The services [academy.rawkode.dern.MainActivity] and [RootViewModel] use. */
interface RootDependencies {
    /** Where BiometricPrompt, Credential Manager and the pickers find the activity. */
    val activityHost: ActivityHost

    /** The lock epoch, the screen-capture opt-in and the lock entry point. */
    val lockController: LockController

    /** Moves the idle deadline on user activity. */
    val sessionActivity: SessionActivity

    /** The device status and the active account. */
    val rootSource: RootSource

    /** The deadline and clipboard checks on start and resume, the keep-alive on destroy. */
    val sessionUpkeep: SessionUpkeep

    /** How the lock screen opens the keyring: the passphrase or the device key, through Rust. */
    val unlockSource: UnlockSource

    /** The stored appearance the theme follows; `null` keeps the default. */
    val appearance: StateFlow<DernAppearance>?
        get() = null

    /** The copy API, whose countdown the unlocked shell shows; `null` hides the panel. */
    val sensitiveClipboard: SensitiveClipboard?
        get() = null

    /** An item's current one-time code, offered after its password was copied. */
    val totpCode: (suspend (ItemReference) -> TotpCode)?
        get() = null

    /** What the onboarding graph needs; `null` shows a placeholder, as the root's tests do. */
    val onboarding: OnboardingDependencies?
        get() = null

    /** What the vaults screens read and change; `null` shows placeholders instead. */
    val vaults: VaultsDependencies?
        get() = null

    /** What the item detail reads, copies and changes; `null` shows its placeholder. */
    val itemDetail: ItemDetailDependencies?
        get() = null

    /** What the item editor reads, generates and saves; `null` shows its placeholder. */
    val itemEditor: ItemEditorDependencies?
        get() = null

    /** The Watchtower audit for its screen; `null` shows the placeholder. */
    val watchtowerAudits: WatchtowerAudits?
        get() = null

    /** What the generator tab needs; `null` shows its placeholder. */
    val generator: GeneratorDependencies?
        get() = null

    /** The app bar's "Sync N" and Refresh on every tab; `null` leaves them out. */
    val shellSync: ShellSyncSource?
        get() = null

    /** What the settings screens need; `null` shows placeholders. */
    val settings: SettingsDependencies?
        get() = null

    /** The pending sign-in card's actions; `null` hides the card. */
    val pendingSignIn: PendingSignIn?
        get() = null

    /** What the Passkeys screen calls; `null` shows a placeholder instead. */
    val passkeys: PasskeysService?
        get() = null

    /** Passkeys on their way from another password manager; `null` leaves the transfer out. */
    val passkeyTransfers: PasskeyTransfers?
        get() = null

    /** What the import, backup and plaintext export screens need; `null` shows placeholders. */
    val transfer: TransferDependencies?
        get() = null

    /** What Devices & Sync needs; `null` shows its placeholder. */
    val devices: DevicesDependencies?
        get() = null

    /** Splitting and recovering recovery shares in Rust; `null` keeps the screen's placeholder. */
    val recoveryShares: RecoveryShares?
        get() = null

    /**
     * The PDS purge, signed in from the Danger Zone and signed out from the
     * welcome screen; `null` leaves the welcome entry out and keeps the
     * Danger Zone's placeholder.
     */
    val purge: PurgeService?
        get() = null

    /** An application that supplies its own dependencies, as tests do. */
    interface Provider {
        /** The dependencies to use instead of the [academy.rawkode.dern.AppContainer]. */
        val rootDependencies: RootDependencies
    }

    companion object {
        /** The application's dependencies: its own when it provides them, else the process's container. */
        fun from(context: Context): RootDependencies =
            (context.applicationContext as? Provider)?.rootDependencies
                ?: academy.rawkode.dern.AppContainer.from(context)
    }
}

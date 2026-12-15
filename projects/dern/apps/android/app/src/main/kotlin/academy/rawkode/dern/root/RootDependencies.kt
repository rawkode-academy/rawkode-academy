package academy.rawkode.dern.root

import academy.rawkode.dern.adapters.ActivityHost
import academy.rawkode.dern.core.DeviceStatus
import academy.rawkode.dern.data.LockController
import academy.rawkode.dern.data.SensitiveClipboard
import academy.rawkode.dern.data.SignInState
import academy.rawkode.dern.data.WatchtowerAudits
import academy.rawkode.dern.onboarding.OnboardingService
import academy.rawkode.dern.feature.lock.UnlockSource
import academy.rawkode.dern.feature.vaults.VaultsDependencies
import academy.rawkode.dern.feature.generator.GeneratorDependencies
import academy.rawkode.dern.ui.theme.DernAppearance
import academy.rawkode.dern.data.SessionActivity
import android.content.Context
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

    /** The copy API, whose countdown the unlocked shell shows; `null` hides the banner. */
    val sensitiveClipboard: SensitiveClipboard?
        get() = null

    /** What the onboarding graph needs; `null` shows a placeholder, as the root's tests do. */
    val onboarding: OnboardingDependencies?
        get() = null

    /** What the vaults screens read and change; `null` shows placeholders instead. */
    val vaults: VaultsDependencies?
        get() = null

    /** The Watchtower audit for its screen; `null` shows the placeholder. */
    val watchtowerAudits: WatchtowerAudits?
        get() = null

    /** What the generator tab needs; `null` shows its placeholder. */
    val generator: GeneratorDependencies?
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

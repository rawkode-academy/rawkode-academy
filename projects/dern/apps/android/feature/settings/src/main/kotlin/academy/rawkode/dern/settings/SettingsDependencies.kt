package academy.rawkode.dern.settings

import academy.rawkode.dern.core.AccountInfo
import academy.rawkode.dern.core.AccountProfileSummary
import academy.rawkode.dern.data.AutofillSettingsIntents
import academy.rawkode.dern.data.DeviceKeyVault
import academy.rawkode.dern.data.DernRepository
import academy.rawkode.dern.data.InstalledApps
import academy.rawkode.dern.data.KeyringProtection
import academy.rawkode.dern.data.LockController
import academy.rawkode.dern.data.ProtectionChoice
import academy.rawkode.dern.data.ProtectionProvider
import academy.rawkode.dern.data.ReauthenticationMethod
import academy.rawkode.dern.data.SensitiveClipboard
import academy.rawkode.dern.data.SessionPolicySettings
import academy.rawkode.dern.security.SecretInput
import academy.rawkode.dern.ui.theme.DernAppearance
import kotlinx.coroutines.CoroutineDispatcher
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.flow.StateFlow

/**
 * Everything the settings screens need. `:app` builds it from its
 * container; tests build it from fakes. The screens reach Rust only through
 * these narrow views of `:core:data`.
 */
interface SettingsDependencies {
    /** The badges and subtitles of the hub. */
    val hub: SettingsHubSource

    /** The stored appearance and the website icons opt-in. */
    val appearance: AppearanceSettings

    /** The account, the keyring's protection and the session policy. */
    val accountSecurity: AccountSecuritySource

    /** The autofill and passkey provider settings for the Autofill & Passkeys card. */
    val autofill: AutofillSettingsIntents

    /** The apps the user trusts as browsers, which Rust seals. */
    val trustedApps: TrustedAppsSource

    /** The apps on this phone, to choose a trusted browser from. */
    val installedApps: InstalledApps

    /** The lock entry point and the screenshot opt-in. */
    val lock: LockController

    /** The only copy API: the trust anchor and DID are public copies; "Clear now" wipes a secret clip. */
    val clipboard: SensitiveClipboard

    /** Where the blocking autofill status reads run. */
    val io: CoroutineDispatcher
        get() = Dispatchers.IO
}

/** The counts the hub shows next to its panes. */
interface SettingsHubSource {
    /** The handle (or DID) of the active account. */
    suspend fun accountLabel(): String

    /** How many passkeys Dern holds. */
    suspend fun passkeyCount(): Int

    /** Writes waiting in the outbox plus unresolved conflicts, for the Devices & Sync badge. */
    suspend fun pendingSyncCount(): Int
}

/** The stored appearance, in the theme's terms, and the website icons opt-in Rust seals. */
interface AppearanceSettings {
    /** The appearance the app is drawn with; updates as soon as it is saved. */
    val appearance: StateFlow<DernAppearance>

    /** Stores [appearance]; the theme follows at once. */
    fun save(appearance: DernAppearance)

    /** Whether website icons are on, as Rust says. */
    suspend fun websiteIconsEnabled(): Boolean

    /** Turns website icons on or off in Rust; off drops every decoded icon. */
    suspend fun setWebsiteIconsEnabled(enabled: Boolean)
}

/**
 * The Account & Security screen's view of the repository and the
 * protection helpers. Rust stays the authority: the timeout limits, the
 * clipboard expiry and every re-authentication are Rust's.
 */
interface AccountSecuritySource {
    /** The active account and this device. */
    suspend fun account(): AccountInfo

    /** The account profiles in this device's keyring. */
    suspend fun profiles(): List<AccountProfileSummary>

    /** The account's trust anchor fingerprint, to compare out of band. Not a secret. */
    suspend fun trustAnchor(): String

    /** How a re-authentication will ask: a passphrase field, or the system prompt. */
    suspend fun reauthenticationMethod(): ReauthenticationMethod

    /** Whether a screen lock or strong biometric is enrolled, so the keyring can move to the device key. */
    val deviceKeyAvailable: Boolean

    /** Whether a class 3 biometric is enrolled, which a biometric-only device key needs. */
    val strongBiometricAvailable: Boolean

    /**
     * Re-seals the keyring with [choice], after proving the current
     * protection ([currentPassphrase], or the system prompt). Every
     * passphrase is wiped whatever happens.
     */
    suspend fun changeProtection(currentPassphrase: SecretInput?, choice: ProtectionChoice)

    /** The idle timeout in force, in seconds. */
    suspend fun idleTimeoutSeconds(): ULong

    /** Whether [seconds] is longer than the timeout in force, so it needs a re-authentication. */
    suspend fun idleTimeoutLoosens(seconds: ULong): Boolean

    /**
     * Sets the idle timeout. A longer one needs [passphrase] (or the system
     * prompt) for a Rust `LOOSEN_POLICY` ticket. Returns the timeout Rust
     * stored, as clamped.
     */
    suspend fun setIdleTimeout(seconds: ULong, passphrase: SecretInput?): ULong

    /**
     * How long Dern stays unlocked once in the background, in seconds, as
     * Rust's policy says: 0, the default, locks as soon as it is left.
     */
    suspend fun backgroundGraceSeconds(): ULong

    /** Whether turning "keep unlocked briefly in background" to [keep] loosens the policy, so it needs a re-authentication. */
    suspend fun keepUnlockedInBackgroundLoosens(keep: Boolean): Boolean

    /**
     * Turns "keep unlocked briefly in background" on (up to the idle
     * timeout) or off. On needs [passphrase] (or the system prompt) for a
     * Rust `LOOSEN_POLICY` ticket; off needs nothing. Returns the
     * background grace Rust stored, in seconds.
     */
    suspend fun setKeepUnlockedInBackground(keep: Boolean, passphrase: SecretInput?): ULong

    /** How long a secret copy stays on the clipboard, in seconds: Rust's value. */
    suspend fun sensitiveClipboardTtlSeconds(): ULong
}

/** [SettingsHubSource] over the repository. */
class RepositorySettingsHub(private val repository: DernRepository) : SettingsHubSource {
    override suspend fun accountLabel(): String {
        val profiles = repository.listAccounts()
        val active = profiles.firstOrNull { it.active }
        return active?.handle ?: active?.did ?: repository.account().did
    }

    override suspend fun passkeyCount(): Int = repository.listPasskeys(vault = null, rpId = null).size

    override suspend fun pendingSyncCount(): Int {
        val pending = repository.pendingWrites(null).size
        val conflicts = repository.cachedVaults().sumOf { repository.vaultConflicts(it.reference).size }
        return pending + conflicts
    }
}

/**
 * [AccountSecuritySource] over the repository, the protection helpers,
 * the keyring protection change and the idle-timeout model.
 */
class RepositoryAccountSecurity(
    private val repository: DernRepository,
    private val protection: ProtectionProvider,
    private val keyringProtection: KeyringProtection,
    private val sessionPolicy: SessionPolicySettings,
    private val deviceKeys: DeviceKeyVault,
) : AccountSecuritySource {
    override suspend fun account(): AccountInfo = repository.account()

    override suspend fun profiles(): List<AccountProfileSummary> = repository.listAccounts()

    override suspend fun trustAnchor(): String = repository.trustAnchor()

    override suspend fun reauthenticationMethod(): ReauthenticationMethod = protection.reauthenticationMethod()

    override val deviceKeyAvailable: Boolean
        get() = deviceKeys.available

    override val strongBiometricAvailable: Boolean
        get() = deviceKeys.strongBiometricAvailable

    override suspend fun changeProtection(currentPassphrase: SecretInput?, choice: ProtectionChoice) =
        keyringProtection.change(currentPassphrase, choice)

    override suspend fun idleTimeoutSeconds(): ULong = sessionPolicy.current().idleTtlSecs

    override suspend fun idleTimeoutLoosens(seconds: ULong): Boolean = sessionPolicy.loosens(seconds)

    override suspend fun setIdleTimeout(seconds: ULong, passphrase: SecretInput?): ULong =
        sessionPolicy.setIdleTimeout(seconds, passphrase).idleTtlSecs

    override suspend fun backgroundGraceSeconds(): ULong = sessionPolicy.current().backgroundGraceSecs

    override suspend fun keepUnlockedInBackgroundLoosens(keep: Boolean): Boolean = sessionPolicy.backgroundLoosens(keep)

    override suspend fun setKeepUnlockedInBackground(keep: Boolean, passphrase: SecretInput?): ULong =
        sessionPolicy.setKeepUnlockedInBackground(keep, passphrase).backgroundGraceSecs

    override suspend fun sensitiveClipboardTtlSeconds(): ULong = repository.sensitiveClipboardTtlSeconds()
}

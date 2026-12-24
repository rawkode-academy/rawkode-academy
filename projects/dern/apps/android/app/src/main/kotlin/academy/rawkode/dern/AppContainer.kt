package academy.rawkode.dern

import academy.rawkode.dern.adapters.AccountRecoveryCeremonies
import academy.rawkode.dern.adapters.ActivityHost
import academy.rawkode.dern.adapters.ApplicationClientHandle
import academy.rawkode.dern.adapters.ApplicationLockController
import academy.rawkode.dern.adapters.BoundedIconDecoder
import academy.rawkode.dern.adapters.ContainerSettingsDependencies
import academy.rawkode.dern.adapters.ContentResolverDocuments
import academy.rawkode.dern.adapters.CustomTabsSignInLauncher
import academy.rawkode.dern.adapters.KeystoreDeviceKeyVault
import academy.rawkode.dern.adapters.KeystorePresenceSigner
import academy.rawkode.dern.adapters.PlatformSessionUpkeep
import academy.rawkode.dern.adapters.ProtectionReauthenticator
import academy.rawkode.dern.adapters.ProtectionUnlockSource
import academy.rawkode.dern.adapters.RepositoryPendingSignIn
import academy.rawkode.dern.adapters.RepositoryRootSource
import academy.rawkode.dern.adapters.RepositoryTransferOperations
import academy.rawkode.dern.adapters.RuntimeAutofillCaches
import academy.rawkode.dern.adapters.RuntimeSyncScheduler
import academy.rawkode.dern.adapters.SafDocumentIo
import academy.rawkode.dern.adapters.SavedSettingsItemSecretGenerator
import academy.rawkode.dern.adapters.StoredAppearanceSettings
import academy.rawkode.dern.adapters.SystemAutofillSettingsIntents
import academy.rawkode.dern.adapters.SystemContactPicker
import academy.rawkode.dern.adapters.SystemDeviceName
import academy.rawkode.dern.adapters.SystemInstalledApps
import academy.rawkode.dern.adapters.SystemPasskeyTransferSource
import academy.rawkode.dern.adapters.ThrottledSessionActivity
import academy.rawkode.dern.adapters.toDernAppearance
import academy.rawkode.dern.core.TotpCode
import academy.rawkode.dern.data.AutofillSettingsIntents
import academy.rawkode.dern.data.ClientHandle
import academy.rawkode.dern.data.ContactPicker
import academy.rawkode.dern.data.DernRepository
import academy.rawkode.dern.data.DeviceKeyVault
import academy.rawkode.dern.data.DeviceName
import academy.rawkode.dern.data.DocumentIo
import academy.rawkode.dern.data.ItemReference
import academy.rawkode.dern.data.KeyringProtection
import academy.rawkode.dern.data.LockController
import academy.rawkode.dern.data.PendingApprovals
import academy.rawkode.dern.data.PreferencesStore
import academy.rawkode.dern.data.PresenceSigner
import academy.rawkode.dern.data.ProtectionProvider
import academy.rawkode.dern.data.RepositorySponsorBackend
import academy.rawkode.dern.data.RustSensitiveClipboard
import academy.rawkode.dern.data.SensitiveClipboard
import academy.rawkode.dern.data.SessionActivity
import academy.rawkode.dern.data.SessionPolicySettings
import academy.rawkode.dern.data.SignInState
import academy.rawkode.dern.data.SponsorSessions
import academy.rawkode.dern.data.WatchtowerAudits
import academy.rawkode.dern.data.WebsiteIcons
import academy.rawkode.dern.feature.devices.DevicesDependencies
import academy.rawkode.dern.feature.devices.RepositoryDevicesBackend
import academy.rawkode.dern.feature.generator.GeneratorDependencies
import academy.rawkode.dern.feature.generator.PreferencesGeneratorDefaults
import academy.rawkode.dern.feature.generator.RepositoryGeneratorSource
import academy.rawkode.dern.feature.passkeys.PasskeyTransfers
import academy.rawkode.dern.feature.passkeys.PasskeysService
import academy.rawkode.dern.feature.passkeys.RepositoryPasskeyTransfers
import academy.rawkode.dern.feature.passkeys.RepositoryPasskeysService
import academy.rawkode.dern.feature.vaults.ItemDetailDependencies
import academy.rawkode.dern.feature.vaults.ItemEditorDependencies
import academy.rawkode.dern.feature.vaults.PreferencesContactCardLinkStore
import academy.rawkode.dern.feature.vaults.RepositoryItemDetailSource
import academy.rawkode.dern.feature.vaults.RepositoryItemEditorSource
import academy.rawkode.dern.feature.vaults.RepositoryVaultsSource
import academy.rawkode.dern.feature.vaults.VaultsDependencies
import academy.rawkode.dern.onboarding.OnboardingService
import academy.rawkode.dern.onboarding.RepositoryOnboardingService
import academy.rawkode.dern.purge.PurgeService
import academy.rawkode.dern.purge.RepositoryPurgeService
import academy.rawkode.dern.recovery.RecoveryShares
import academy.rawkode.dern.recovery.RepositoryRecoveryShares
import academy.rawkode.dern.root.OnboardingDependencies
import academy.rawkode.dern.root.PendingSignIn
import academy.rawkode.dern.root.RepositoryShellSync
import academy.rawkode.dern.root.RootDependencies
import academy.rawkode.dern.root.RootSource
import academy.rawkode.dern.root.SessionUpkeep
import academy.rawkode.dern.root.ShellSyncSource
import academy.rawkode.dern.settings.RepositoryAccountSecurity
import academy.rawkode.dern.settings.RepositorySettingsHub
import academy.rawkode.dern.settings.RepositoryTrustedApps
import academy.rawkode.dern.settings.SettingsDependencies
import academy.rawkode.dern.transfer.TransferDependencies
import academy.rawkode.dern.ui.theme.DernAppearance
import android.content.Context
import android.os.SystemClock
import androidx.compose.ui.graphics.ImageBitmap
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.flow.SharingStarted
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.map
import kotlinx.coroutines.flow.stateIn
import kotlinx.coroutines.launch

/**
 * The native app's object graph, built by hand: the adapters over
 * [DernApplication] and the repository the screens call. One per process,
 * like the client it wraps.
 *
 * The Keystore's device key and presence key are the only parts a JVM test
 * cannot run: the security conformance suite builds this same graph over
 * the real core with stand-ins for those two ([deviceKeyVault] and
 * [presenceSigner]); the app always uses the Keystore.
 */
class AppContainer internal constructor(
    application: DernApplication,
    deviceKeyVault: (ActivityHost) -> DeviceKeyVault,
    presenceSigner: (ActivityHost) -> PresenceSigner,
) : RootDependencies {
    constructor(application: DernApplication) : this(
        application,
        deviceKeyVault = { host -> KeystoreDeviceKeyVault(application, host) },
        presenceSigner = { host -> KeystorePresenceSigner(application, host) },
    )

    private val scope = CoroutineScope(SupervisorJob() + Dispatchers.Default)

    /** The activity BiometricPrompt, Credential Manager and the pickers use. */
    override val activityHost = ActivityHost(application)

    /** The process's one client. */
    val clientHandle: ClientHandle = ApplicationClientHandle(application)

    /** Lock state; its epoch is the lock signal every screen watches. */
    override val lockController: LockController = ApplicationLockController(application)

    /** Moves the idle deadline on user activity. */
    override val sessionActivity: SessionActivity = ThrottledSessionActivity(clientHandle, scope, Dispatchers.IO)

    /** Pairing codes waiting for the user. */
    val approvals = PendingApprovals(lockController)

    /** The appearance, generator and contact card preferences, under the Flutter build's keys. */
    val preferences = PreferencesStore.open(application)

    /** The stored appearance, as the theme reads it. */
    override val appearance: StateFlow<DernAppearance> = preferences.appearance
        .map { it.toDernAppearance() }
        .stateIn(scope, SharingStarted.Eagerly, preferences.appearance.value.toDernAppearance())

    /** This device's name, to prefill set-up. */
    val deviceName: DeviceName = SystemDeviceName(application)

    /** The sign-in waiting in the browser, for the pending sign-in card. */
    val signInState = SignInState()

    /** Opens sign-in pages in a Custom Tab; ends the sign-in on every lock. */
    val signInLauncher = CustomTabsSignInLauncher(
        application = application,
        host = activityHost,
        handle = clientHandle,
        state = signInState,
        lock = lockController,
    )

    /** Imports and exports through the Storage Access Framework. */
    val documentIo: DocumentIo = SafDocumentIo(activityHost, ContentResolverDocuments(application.contentResolver))

    /** The system contact picker, for the contact card. */
    val contactPicker: ContactPicker = SystemContactPicker(activityHost, application.contentResolver)

    /** The autofill and passkey provider settings, for the Autofill & Passkeys card. */
    val autofillSettings: AutofillSettingsIntents = SystemAutofillSettingsIntents(application, activityHost)

    /** The Keystore device key, prompting on the attached activity. */
    private val deviceKeys = deviceKeyVault(activityHost)

    /** The typed repository over the client. */
    val repository = DernRepository(
        handle = clientHandle,
        lock = lockController,
        autofillCaches = RuntimeAutofillCaches(application),
        sync = RuntimeSyncScheduler(application),
        deviceKeys = deviceKeys,
        signIn = signInLauncher,
        recovery = AccountRecoveryCeremonies(activityHost),
        approvals = approvals,
    )

    /** The Watchtower audit; Rust keeps its breach check off until the user turns it on. */
    override val watchtowerAudits: WatchtowerAudits = repository

    /** The only copy API: Rust decides what is a secret and when it is wiped. */
    override val sensitiveClipboard: SensitiveClipboard =
        RustSensitiveClipboard(repository, lockController) { SystemClock.elapsedRealtime() }

    /** The code offered after a login's password was copied; its TOTP secret stays in Rust. */
    override val totpCode: suspend (ItemReference) -> TotpCode = { item -> repository.totpCode(item.vault, item.itemId) }

    /** Recovery shares: the split, the combine and the QR codes, all in Rust. */
    override val recoveryShares: RecoveryShares = RepositoryRecoveryShares(repository)

    /**
     * Website icons from Rust, off unless the user opted in; decoded icons
     * stay in memory and go on every lock.
     */
    val websiteIcons: WebsiteIcons<ImageBitmap> =
        WebsiteIcons(repository, lockController, BoundedIconDecoder())

    /** The shell's sync status and its "sync now". */
    override val shellSync: ShellSyncSource = RepositoryShellSync(repository, lockController.lockEpoch)

    /**
     * The item detail: field secrecy and every copy decided in Rust, the
     * attachments through the Storage Access Framework, the contact card.
     */
    override val itemDetail = ItemDetailDependencies(
        source = RepositoryItemDetailSource(repository),
        clipboard = sensitiveClipboard,
        documents = documentIo,
        lock = lockController,
        contactPicker = contactPicker,
        contactCardLinks = PreferencesContactCardLinkStore(preferences),
        websiteIcon = { vault, item -> websiteIcons.icon(vault, item) },
    )

    /**
     * The item editor: field secrecy from Rust, "Generate" and the one-step
     * SSH keypair (Ed25519 or ML-DSA-44 + Ed25519) in Rust with the saved
     * generator options, saves queued in the offline outbox, and files
     * picked through the Storage Access Framework.
     */
    override val itemEditor = ItemEditorDependencies(
        source = RepositoryItemEditorSource(repository),
        generator = SavedSettingsItemSecretGenerator(repository, PreferencesGeneratorDefaults(preferences)),
        documents = documentIo,
        lockEpoch = lockController.lockEpoch,
    )

    /** The generator tab: Rust generates and measures, the defaults live in the preferences. */
    override val generator = GeneratorDependencies(
        source = RepositoryGeneratorSource(repository),
        defaults = PreferencesGeneratorDefaults(preferences),
        clipboard = sensitiveClipboard,
        lockEpoch = lockController.lockEpoch,
    )

    /** The presence key whose signatures Rust turns into re-authentication tickets. */
    private val presence = presenceSigner(activityHost)

    /** New protections, unlock protections and re-authentication tickets, a fresh prompt every time. */
    val protection = ProtectionProvider(deviceKeys, presence, repository)

    /**
     * The vaults screens: the repository, the lock epoch, the contact card,
     * website icons, and [protection] for confirming an owner with a code.
     */
    override val vaults = VaultsDependencies(
        source = RepositoryVaultsSource(repository, protection),
        lockEpoch = lockController.lockEpoch,
        contactPicker = contactPicker,
        contactCardLinks = PreferencesContactCardLinkStore(preferences),
        clipboard = sensitiveClipboard,
        websiteIcon = { vault, item -> websiteIcons.icon(vault, item) },
    )

    /** How the lock screen opens the keyring, a fresh prompt or a Rust-checked passphrase every time. */
    override val unlockSource = ProtectionUnlockSource(repository, deviceKeys, protection, lockController)
    /**
     * The Passkeys screen's operations: deleting and the CXF export take a
     * fresh Rust re-authentication ticket, and the export goes straight to
     * a document the user picked.
     */
    override val passkeys: PasskeysService =
        RepositoryPasskeysService(repository, protection, documentIo, lockController)

    /** Asks Android for the passkeys of another password manager. */
    private val passkeySource = SystemPasskeyTransferSource(application.cacheDir, activityHost)
        .also { source -> scope.launch { source.deleteLeftovers() } }

    /** Passkeys another password manager sent, held by Rust until each has a vault. */
    override val passkeyTransfers: PasskeyTransfers = RepositoryPasskeyTransfers(repository, passkeySource, scope)

    /**
     * The PDS purge: signed in behind a fresh `Purge` ticket, signed out
     * behind the PDS sign-in, both behind the typed DID. The repository
     * deletes the Keystore key and resets the app after it.
     */
    override val purge: PurgeService = RepositoryPurgeService(repository, protection, lockController)

    /** The idle timeout: tightened at once, loosened only after re-authentication. */
    val sessionPolicySettings = SessionPolicySettings(repository, protection)

    /** Create, pair and recover for the onboarding graph, with the pending sign-in card. */
    override val onboarding: OnboardingDependencies = object : OnboardingDependencies {
        override val service: OnboardingService = RepositoryOnboardingService(
            repository = repository,
            protection = protection,
            deviceKeys = deviceKeys,
            deviceName = deviceName,
            clipboard = sensitiveClipboard,
            lock = lockController,
        )
        override val signInState: SignInState = this@AppContainer.signInState

        override fun reopenSignIn() = signInLauncher.reopen()
    }

    /** Import, backup and plaintext export, through the repository and fresh re-authentication. */
    override val transfer = TransferDependencies(
        operations = RepositoryTransferOperations(repository),
        reauthenticator = ProtectionReauthenticator(protection),
        documents = documentIo,
        lock = lockController,
    )

    /**
     * Adding a device from this phone: one session at a time, started only
     * behind a fresh `AddDevice` re-authentication, cancelled on every lock.
     */
    val sponsorSessions = SponsorSessions(
        backend = RepositorySponsorBackend(repository, protection),
        approvals = approvals,
        lock = lockController,
        scope = scope,
    )

    /** What Devices & Sync needs. */
    override val devices = DevicesDependencies(
        backend = RepositoryDevicesBackend(repository, protection),
        sponsors = sponsorSessions,
        clipboard = sensitiveClipboard,
    )

    /** The device status and active account the root graph follows. */
    override val rootSource: RootSource = RepositoryRootSource(
        repository = repository,
        sessionEventsApplied = { application.awaitSessionEvents() },
        // No unlocked upkeep: the Flutter build's icon opt-in is not moved
        // into the keyring (design-core S17, WP-C5; the owner's decision),
        // so icons start off after the upgrade until the user turns them on.
    )

    /** The settings screens' view of the repository, the protection helpers and the platform. */
    override val settings: SettingsDependencies = ContainerSettingsDependencies(
        hub = RepositorySettingsHub(repository),
        appearance = StoredAppearanceSettings(preferences, appearance, websiteIcons),
        accountSecurity = RepositoryAccountSecurity(
            repository = repository,
            protection = protection,
            keyringProtection = KeyringProtection(protection, repository),
            sessionPolicy = sessionPolicySettings,
            deviceKeys = deviceKeys,
        ),
        autofill = autofillSettings,
        trustedApps = RepositoryTrustedApps(repository, protection),
        installedApps = SystemInstalledApps(application),
        lock = lockController,
        clipboard = sensitiveClipboard,
    )

    /** The pending sign-in card's actions, for signing in again while unlocked. */
    override val pendingSignIn: PendingSignIn = RepositoryPendingSignIn(repository, signInLauncher, signInState)

    /** The deadline and clipboard checks the main activity runs on start and resume. */
    override val sessionUpkeep: SessionUpkeep =
        PlatformSessionUpkeep(application, repository, sensitiveClipboard, scope)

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

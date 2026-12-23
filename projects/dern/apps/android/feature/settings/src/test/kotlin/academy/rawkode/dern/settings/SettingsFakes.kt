package academy.rawkode.dern.settings

import academy.rawkode.dern.LockStage
import academy.rawkode.dern.autofill.ChromeChannelStatus
import academy.rawkode.dern.core.AccountInfo
import academy.rawkode.dern.core.AccountProfileSummary
import academy.rawkode.dern.core.LockReason
import academy.rawkode.dern.core.SecretCopyKind
import academy.rawkode.dern.core.TrustedApp
import academy.rawkode.dern.core.UnlockOrigin
import academy.rawkode.dern.data.AutofillServiceStatus
import academy.rawkode.dern.data.AutofillSettingsIntents
import academy.rawkode.dern.data.DernFailure
import academy.rawkode.dern.data.InstalledApp
import academy.rawkode.dern.data.InstalledApps
import academy.rawkode.dern.data.LockController
import academy.rawkode.dern.data.ProtectionChoice
import academy.rawkode.dern.data.ReauthenticationMethod
import academy.rawkode.dern.data.SensitiveClipboard
import academy.rawkode.dern.security.SecretInput
import academy.rawkode.dern.ui.theme.DernAppearance
import kotlinx.coroutines.CoroutineDispatcher
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow

/**
 * The app's lock state as the settings screens see it. A lock runs as the
 * fan-out does: the epoch first, then the hooks, the screenshot reset
 * among them.
 */
class FakeLockController : LockController {
    override val lockEpoch = MutableStateFlow(0L)
    override val screenCaptureAllowed = MutableStateFlow(false)
    val lockReasons = mutableListOf<LockReason>()
    val captureRequests = mutableListOf<Boolean>()

    /** Runs when the screen asks to allow capture, to stand in for a lock landing meanwhile. */
    var onCaptureRequest: (Boolean) -> Unit = {}

    override fun allowScreenCapture(allowed: Boolean) {
        captureRequests += allowed
        screenCaptureAllowed.value = allowed
        onCaptureRequest(allowed)
    }

    override fun lockNow(reason: LockReason) {
        lockReasons += reason
        lock()
    }

    /** A lock, whatever its cause: the epoch moves, then the opt-in resets. */
    fun lock() {
        lockEpoch.value += 1
        screenCaptureAllowed.value = false
    }

    override fun registerLockHook(stage: LockStage, name: String, hook: () -> Unit): AutoCloseable = AutoCloseable {}

    override fun onUnlocked(origin: UnlockOrigin) {}

    override fun onAccountReset() = lock()
}

/** Account & Security's repository view, with the calls it received. */
class FakeAccountSecurity : AccountSecuritySource {
    var method = ReauthenticationMethod.Passphrase
    var timeout = 300uL
    var grace = 0uL
    val graceChanges = mutableListOf<Pair<Boolean, String?>>()
    var failure: DernFailure? = null
    /** Each protection change: the current passphrase typed, and the new protection described. */
    val changes = mutableListOf<Pair<String?, String>>()
    val timeoutChanges = mutableListOf<Pair<ULong, String?>>()
    val profiles = mutableListOf(
        AccountProfileSummary("Personal", "did:plc:first", "first.example", "device-1", "Pixel", true),
        AccountProfileSummary("Work", "did:plc:second", "second.example", "device-2", "Pixel", false),
    )

    override suspend fun account() = AccountInfo("did:plc:first", "device-1", "Pixel")

    override suspend fun profiles(): List<AccountProfileSummary> = profiles.toList()

    override suspend fun trustAnchor() = "trust-anchor-fingerprint"

    override suspend fun reauthenticationMethod() = method

    override var deviceKeyAvailable = true

    override var strongBiometricAvailable = true

    override suspend fun changeProtection(currentPassphrase: SecretInput?, choice: ProtectionChoice) {
        val current = currentPassphrase?.use { String(it) }
        val recorded = when (choice) {
            is ProtectionChoice.Passphrase -> "passphrase:" + choice.secret.use { String(it) }
            is ProtectionChoice.DeviceKey -> "device key, biometric only: ${choice.biometricOnly}"
        }
        changes += current to recorded
        failure?.let { throw it }
    }

    override suspend fun idleTimeoutSeconds() = timeout

    override suspend fun idleTimeoutLoosens(seconds: ULong) = seconds > timeout

    override suspend fun setIdleTimeout(seconds: ULong, passphrase: SecretInput?): ULong {
        timeoutChanges += seconds to passphrase?.use { String(it) }
        failure?.let { throw it }
        timeout = seconds
        if (grace > 0uL) grace = seconds
        return seconds
    }

    override suspend fun backgroundGraceSeconds() = grace

    override suspend fun keepUnlockedInBackgroundLoosens(keep: Boolean) = keep && grace == 0uL

    override suspend fun setKeepUnlockedInBackground(keep: Boolean, passphrase: SecretInput?): ULong {
        graceChanges += keep to passphrase?.use { String(it) }
        failure?.let { throw it }
        grace = if (keep) timeout else 0uL
        return grace
    }

    override suspend fun sensitiveClipboardTtlSeconds() = 30uL
}

/** The copy API, recording what was copied and cleared. */
class FakeClipboard : SensitiveClipboard {
    override val expiry: StateFlow<Long?> = MutableStateFlow(null)
    val publicCopies = mutableListOf<String>()
    var clears = 0

    override suspend fun copyField(vault: String, item: String, field: String) = error("not used")

    override suspend fun copySecret(kind: SecretCopyKind, value: String) = error("not used")

    override suspend fun copyPublic(value: String) {
        publicCopies += value
    }

    override suspend fun clearNow() {
        clears++
    }

    override suspend fun refresh() {}
}

/** The system settings the Autofill & Passkeys card reads and opens. */
class FakeAutofillSettings : AutofillSettingsIntents {
    var status = AutofillServiceStatus(supported = true, enabled = false)
    var channels = emptyList<ChromeChannelStatus>()
    var statusReads = 0
    val opened = mutableListOf<String>()

    override fun autofillStatus(): AutofillServiceStatus {
        statusReads++
        return status
    }

    override fun requestSetAutofillService(): Boolean {
        opened += "autofill"
        return true
    }

    override fun openCredentialProviderSettings(): Boolean {
        opened += "providers"
        return true
    }

    override fun chromeChannels(): List<ChromeChannelStatus> = channels

    override fun openChromeAutofillSettings(packageName: String): Boolean {
        opened += packageName
        return true
    }
}

/** Rust's list of trusted apps, with the calls it received. */
class FakeTrustedApps : TrustedAppsSource {
    val apps = mutableListOf<TrustedApp>()
    var failure: DernFailure? = null

    /** Each app trusted: its package, the certificates sent, and the passphrase typed. */
    val trusts = mutableListOf<Triple<String, List<String>, String?>>()

    override suspend fun trusted(): List<TrustedApp> = apps.toList()

    override suspend fun trust(packageName: String, certSha256s: List<String>, passphrase: SecretInput?) {
        trusts += Triple(packageName, certSha256s, passphrase?.use { String(it) })
        failure?.let { throw it }
        apps += TrustedApp(packageName, certSha256s.single())
    }

    override suspend fun untrust(packageName: String) {
        apps.removeAll { it.packageName == packageName }
    }
}

/** The apps on the phone, and the certificates each is signed with. */
class FakeInstalledApps : InstalledApps {
    val installed = mutableListOf<InstalledApp>()
    val certificates = mutableMapOf<String, List<String>>()

    fun install(packageName: String, label: String, browser: Boolean, vararg certificates: String) {
        installed += InstalledApp(packageName, label, browser)
        this.certificates[packageName] = certificates.toList()
    }

    override fun candidates(): List<InstalledApp> = installed.toList()

    override fun label(packageName: String): String? = installed.firstOrNull { it.packageName == packageName }?.label

    override fun certSha256s(packageName: String): List<String> = certificates[packageName].orEmpty()
}

/** The stored appearance and the icons opt-in. */
class FakeAppearanceSettings : AppearanceSettings {
    override val appearance = MutableStateFlow(DernAppearance())
    var iconsEnabled = false
    val iconChanges = mutableListOf<Boolean>()

    override fun save(appearance: DernAppearance) {
        this.appearance.value = appearance
    }

    override suspend fun websiteIconsEnabled() = iconsEnabled

    override suspend fun setWebsiteIconsEnabled(enabled: Boolean) {
        iconChanges += enabled
        iconsEnabled = enabled
    }
}

/** The hub's counts. */
class FakeHub : SettingsHubSource {
    var passkeys = 3
    var pending = 2

    override suspend fun accountLabel() = "first.example"

    override suspend fun passkeyCount() = passkeys

    override suspend fun pendingSyncCount() = pending
}

/** Every settings dependency, as fakes. */
class FakeSettingsDependencies : SettingsDependencies {
    override val hub = FakeHub()
    override val appearance = FakeAppearanceSettings()
    override val accountSecurity = FakeAccountSecurity()
    override val autofill = FakeAutofillSettings()
    override val trustedApps = FakeTrustedApps()
    override val installedApps = FakeInstalledApps()
    override val lock = FakeLockController()
    override val clipboard = FakeClipboard()
    override val io: CoroutineDispatcher = Dispatchers.Unconfined
}

package academy.rawkode.dern.root

import academy.rawkode.dern.autofill.ChromeChannelStatus
import academy.rawkode.dern.core.AccountInfo
import academy.rawkode.dern.core.AccountProfileSummary
import academy.rawkode.dern.core.DeviceStatus
import academy.rawkode.dern.core.SecretCopyKind
import academy.rawkode.dern.core.TrustedApp
import academy.rawkode.dern.data.AutofillServiceStatus
import academy.rawkode.dern.data.AutofillSettingsIntents
import academy.rawkode.dern.data.InstalledApp
import academy.rawkode.dern.data.InstalledApps
import academy.rawkode.dern.data.ProtectionChoice
import academy.rawkode.dern.data.ReauthenticationMethod
import academy.rawkode.dern.data.SensitiveClipboard
import academy.rawkode.dern.security.SecretInput
import academy.rawkode.dern.settings.AccountSecurityLabels
import academy.rawkode.dern.settings.AccountSecuritySource
import academy.rawkode.dern.settings.AppearanceSettings
import academy.rawkode.dern.settings.SettingsDependencies
import academy.rawkode.dern.settings.SettingsHubSource
import academy.rawkode.dern.settings.SettingsPane
import academy.rawkode.dern.settings.TrustedAppsSource
import academy.rawkode.dern.ui.navigation.DernRoute
import academy.rawkode.dern.ui.secure.SessionActivity
import academy.rawkode.dern.ui.theme.DernAppearance
import android.Manifest
import android.app.Application
import android.os.Looper
import androidx.compose.runtime.collectAsState
import androidx.compose.runtime.getValue
import androidx.compose.ui.test.assertCountEquals
import androidx.compose.ui.test.junit4.v2.createComposeRule
import androidx.compose.ui.test.onAllNodesWithText
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performScrollTo
import androidx.lifecycle.ViewModelProvider
import androidx.lifecycle.ViewModelStore
import androidx.lifecycle.ViewModelStoreOwner
import androidx.lifecycle.viewmodel.initializer
import androidx.lifecycle.viewmodel.viewModelFactory
import androidx.test.core.app.ApplicationProvider
import androidx.test.ext.junit.runners.AndroidJUnit4
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import org.junit.After
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNotSame
import org.junit.Assert.assertSame
import org.junit.Assert.assertTrue
import org.junit.Before
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.Shadows.shadowOf
import org.robolectric.annotation.Config

/**
 * The settings screens inside the unlocked shell: switching account from
 * Account & Security ends the session (its store is cleared) before the
 * switch runs, and signing in again from the banner keeps the root.
 */
@RunWith(AndroidJUnit4::class)
@Config(application = TestRootApplication::class)
class SettingsWiringTest {
    @get:Rule
    val compose = createComposeRule()

    private val lock = FakeLockController()
    private val source = FakeRootSource(status = DeviceStatus.UNLOCKED)
    private val owner = object : ViewModelStoreOwner {
        override val viewModelStore = ViewModelStore()
    }
    private lateinit var root: RootViewModel

    @Before
    fun start() {
        shadowOf(ApplicationProvider.getApplicationContext<Application>())
            .grantPermissions(Manifest.permission.HIDE_OVERLAY_WINDOWS)
        root = ViewModelProvider.create(owner, viewModelFactory { initializer { RootViewModel(source, lock) } })[RootViewModel::class]
        shadowOf(Looper.getMainLooper()).idle()
        compose.setContent {
            val state by root.state.collectAsState()
            val epoch by lock.lockEpoch.collectAsState()
            DernRoot(
                state = state,
                lockEpoch = epoch,
                windowShielded = false,
                captureAllowed = false,
                sessionActivity = SessionActivity.None,
                onLock = {},
                onSignInAgain = root::signInAgain,
                onSwitchAccount = { root.switchAccount(it) },
                settings = ShellSettings(lock),
            )
        }
        compose.waitForIdle()
    }

    @After
    fun clearStore() = owner.viewModelStore.clear()

    @Test
    fun switchingAccountFromSettingsClearsTheSessionStoreFirst() {
        val first = root.session!!
        val probe = ProbeViewModel.of(first)
        compose.runOnUiThread { first.selectTab(DernRoute.Settings) }
        compose.onNodeWithText(SettingsPane.Account.title).performClick()
        compose.waitForIdle()
        assertEquals(listOf(DernRoute.Settings, DernRoute.Account), first.backStack.toList())

        compose.onNodeWithText(AccountSecurityLabels.SWITCH).performScrollTo().performClick()
        compose.waitForIdle()

        assertTrue("the old account's ViewModels are gone", probe.cleared)
        assertFalse(first.isActive)
        assertEquals(listOf("did:plc:second"), source.switches)
        val second = root.session!!
        assertNotSame(first, second)
        assertEquals("did:plc:second", second.did)
    }

    @Test
    fun signingInAgainFromAccountSecurityKeepsTheRoot() {
        val session = root.session!!
        compose.runOnUiThread {
            root.onSessionExpired()
            session.selectTab(DernRoute.Settings)
            session.open(DernRoute.Account)
        }
        compose.waitForIdle()

        // The banner offers it too; this is the screen's button, below it.
        val buttons = compose.onAllNodesWithText(AccountSecurityLabels.SIGN_IN_AGAIN)
        buttons.assertCountEquals(2)
        buttons[1].performScrollTo().performClick()
        compose.waitForIdle()

        assertEquals(1, source.reauthorizations)
        assertFalse(session.sessionExpired)
        assertSame(session, (root.state.value.root as Root.Unlocked).session)
        assertEquals(listOf(DernRoute.Settings, DernRoute.Account), session.backStack.toList())
    }
}

/** Settings dependencies with two accounts and nothing else of note. */
private class ShellSettings(override val lock: FakeLockController) : SettingsDependencies {
    override val hub = object : SettingsHubSource {
        override suspend fun accountLabel() = "first.example"
        override suspend fun passkeyCount() = 0
        override suspend fun pendingSyncCount() = 0
    }

    override val appearance = object : AppearanceSettings {
        override val appearance: StateFlow<DernAppearance> = MutableStateFlow(DernAppearance())
        override fun save(appearance: DernAppearance) {}
        override suspend fun websiteIconsEnabled() = false
        override suspend fun setWebsiteIconsEnabled(enabled: Boolean) {}
    }

    override val accountSecurity = object : AccountSecuritySource {
        override suspend fun account() = AccountInfo("did:plc:first", "device-1", "Pixel")
        override suspend fun profiles() = listOf(
            AccountProfileSummary("Personal", "did:plc:first", "first.example", "device-1", "Pixel", true),
            AccountProfileSummary("Work", "did:plc:second", "second.example", "device-2", "Pixel", false),
        )
        override suspend fun trustAnchor() = "anchor"
        override suspend fun reauthenticationMethod() = ReauthenticationMethod.Passphrase
        override val deviceKeyAvailable = false
        override val strongBiometricAvailable = false
        override suspend fun changeProtection(currentPassphrase: SecretInput?, choice: ProtectionChoice) = Unit
        override suspend fun idleTimeoutSeconds() = 300uL
        override suspend fun idleTimeoutLoosens(seconds: ULong) = seconds > 300uL
        override suspend fun setIdleTimeout(seconds: ULong, passphrase: SecretInput?) = seconds
        override suspend fun backgroundGraceSeconds() = 0uL
        override suspend fun keepUnlockedInBackgroundLoosens(keep: Boolean) = keep
        override suspend fun setKeepUnlockedInBackground(keep: Boolean, passphrase: SecretInput?) = 0uL
        override suspend fun sensitiveClipboardTtlSeconds() = 30uL
    }

    override val autofill = object : AutofillSettingsIntents {
        override fun autofillStatus() = AutofillServiceStatus(supported = true, enabled = true)
        override fun requestSetAutofillService() = true
        override fun openCredentialProviderSettings() = true
        override fun chromeChannels() = emptyList<ChromeChannelStatus>()
        override fun openChromeAutofillSettings(packageName: String) = true
    }

    override val trustedApps = object : TrustedAppsSource {
        override suspend fun trusted() = emptyList<TrustedApp>()
        override suspend fun trust(packageName: String, certSha256s: List<String>, passphrase: SecretInput?) = Unit
        override suspend fun untrust(packageName: String) = Unit
    }

    override val installedApps = object : InstalledApps {
        override fun candidates() = emptyList<InstalledApp>()
        override fun label(packageName: String): String? = null
        override fun certSha256s(packageName: String) = emptyList<String>()
    }

    override val clipboard = object : SensitiveClipboard {
        override val expiry: StateFlow<Long?> = MutableStateFlow(null)
        override suspend fun copyField(vault: String, item: String, field: String) = Unit
        override suspend fun copySecret(kind: SecretCopyKind, value: String) = Unit
        override suspend fun copyPublic(value: String) = Unit
        override suspend fun clearNow() = Unit
        override suspend fun refresh() = Unit
    }

    override val io = Dispatchers.Unconfined
}

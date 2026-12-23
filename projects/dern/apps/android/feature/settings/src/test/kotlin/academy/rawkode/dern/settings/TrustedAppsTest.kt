package academy.rawkode.dern.settings

import academy.rawkode.dern.core.TrustedApp
import academy.rawkode.dern.data.DernFailure
import academy.rawkode.dern.data.ReauthenticationMethod
import academy.rawkode.dern.security.SecretInput
import academy.rawkode.dern.ui.theme.DernTheme
import android.Manifest
import android.app.Application
import android.os.Looper
import androidx.activity.ComponentActivity
import androidx.compose.ui.test.assertCountEquals
import androidx.compose.ui.test.junit4.v2.createAndroidComposeRule
import androidx.compose.ui.test.onAllNodesWithText
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performScrollTo
import androidx.lifecycle.ViewModelProvider
import androidx.lifecycle.ViewModelStore
import androidx.lifecycle.ViewModelStoreOwner
import androidx.test.core.app.ApplicationProvider
import androidx.test.ext.junit.runners.AndroidJUnit4
import org.junit.After
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Before
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.Shadows.shadowOf

private const val BROWSER = "com.example.browser"
private const val CERTIFICATE = "aa"

/**
 * The trusted browsers: an app is trusted only with the certificate it has
 * when the user picks it, after a warning that names what it could do and a
 * proof of who the user is, and is removed at once.
 */
@RunWith(AndroidJUnit4::class)
class TrustedAppsTest {
    @get:Rule
    val compose = createAndroidComposeRule<ComponentActivity>()

    private val dependencies = FakeSettingsDependencies()
    private val owner = object : ViewModelStoreOwner {
        override val viewModelStore = ViewModelStore()
    }

    @Before
    fun setUp() {
        shadowOf(ApplicationProvider.getApplicationContext<Application>())
            .grantPermissions(Manifest.permission.HIDE_OVERLAY_WINDOWS)
        dependencies.installedApps.install(BROWSER, "Example", browser = true, CERTIFICATE)
    }

    @After
    fun clear() = owner.viewModelStore.clear()

    private fun viewModel(): TrustedAppsViewModel =
        ViewModelProvider.create(owner, TrustedAppsViewModel.factory(dependencies))[TrustedAppsViewModel::class]

    private fun idle() = shadowOf(Looper.getMainLooper()).idle()

    private fun secret(text: String) = SecretInput.adopt(text.toCharArray())

    private fun pick(viewModel: TrustedAppsViewModel) {
        viewModel.openPicker()
        idle()
        viewModel.pick(viewModel.state.value.candidates!!.single { it.packageName == BROWSER })
        idle()
    }

    @Test
    fun anAppIsTrustedOnlyAfterTheWarningAndTheProof() {
        val viewModel = viewModel()
        pick(viewModel)

        assertNull(viewModel.state.value.candidates)
        assertEquals(CERTIFICATE, viewModel.state.value.request?.certSha256)
        assertTrue("nothing is trusted by picking", dependencies.trustedApps.trusts.isEmpty())

        viewModel.confirm(secret("my passphrase"))
        idle()

        assertEquals(
            listOf(Triple(BROWSER, listOf(CERTIFICATE), "my passphrase")),
            dependencies.trustedApps.trusts.toList(),
        )
        assertNull(viewModel.state.value.request)
        assertEquals(
            listOf(TrustedAppRow(BROWSER, "Example", TrustedAppStatus.Trusted)),
            viewModel.state.value.trusted,
        )
    }

    @Test
    fun aRefusedProofKeepsTheQuestionOpenAndTrustsNothing() {
        dependencies.trustedApps.failure = DernFailure.Failed("wrong passphrase")
        val viewModel = viewModel()
        pick(viewModel)

        viewModel.confirm(secret("guess"))
        idle()

        assertNotNull(viewModel.state.value.request)
        assertNotNull(viewModel.state.value.requestError)
        assertTrue(viewModel.state.value.trusted.isEmpty())
    }

    @Test
    fun anAppWithoutExactlyOneCertificateCannotBePicked() {
        val viewModel = viewModel()
        for (certificates in listOf(emptyList(), listOf("aa", "bb"))) {
            dependencies.installedApps.certificates[BROWSER] = certificates
            pick(viewModel)
            assertNull(viewModel.state.value.request)
            assertEquals(TrustedAppsLabels.noSignature("Example"), viewModel.state.value.message)
        }
    }

    @Test
    fun aRemovedOrResignedAppIsShownAsNoLongerTrusted() {
        dependencies.trustedApps.apps += TrustedApp(BROWSER, "bb")
        dependencies.trustedApps.apps += TrustedApp("com.example.gone", "cc")
        val viewModel = viewModel()
        viewModel.refresh()
        idle()

        assertEquals(
            listOf(TrustedAppStatus.SignatureChanged, TrustedAppStatus.NotInstalled),
            viewModel.state.value.trusted.map { it.status },
        )
    }

    @Test
    fun aLockClosesTheQuestion() {
        val viewModel = viewModel()
        pick(viewModel)

        dependencies.lock.lock()
        idle()

        assertEquals(TrustedAppsUiState(), viewModel.state.value)
        viewModel.confirm(secret("my passphrase"))
        idle()
        assertTrue(dependencies.trustedApps.trusts.isEmpty())
    }

    @Test
    fun theScreenWarnsPlainlyThenListsTheAppAndRemovesIt() {
        dependencies.accountSecurity.method = ReauthenticationMethod.DeviceKey
        dependencies.installedApps.install("com.example.notes", "Notes", browser = false, "dd")
        compose.setContent {
            DernTheme { AccountSecurityScreen(dependencies, AccountSecurityPage.Autofill, {}, {}, {}) }
        }
        compose.onNodeWithText(TrustedAppsLabels.ADD).performScrollTo().performClick()
        compose.waitForIdle()
        compose.onNodeWithText(TrustedAppsLabels.SHOW_OTHER_APPS).assertExists()
        compose.onAllNodesWithText("Notes").assertCountEquals(0)

        compose.onNodeWithText("Example").performClick()
        compose.waitForIdle()
        val app = dependencies.installedApps.installed.first()
        compose.onNodeWithText(TrustedAppsLabels.confirmTitle("Example")).assertExists()
        compose.onNodeWithText(TrustedAppsLabels.warning(app, CERTIFICATE)).assertExists()

        compose.onNodeWithText(TrustedAppsLabels.CONFIRM).performClick()
        compose.waitForIdle()
        assertEquals(1, dependencies.trustedApps.apps.size)

        compose.onNodeWithText(TrustedAppsLabels.REMOVE).performScrollTo().performClick()
        compose.waitForIdle()
        assertTrue(dependencies.trustedApps.apps.isEmpty())
        compose.onAllNodesWithText(TrustedAppsLabels.REMOVE).assertCountEquals(0)
    }
}

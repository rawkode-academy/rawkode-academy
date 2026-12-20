package academy.rawkode.dern.onboarding

import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.ui.test.assertIsEnabled
import androidx.compose.ui.test.assertIsNotEnabled
import androidx.compose.ui.test.junit4.v2.createComposeRule
import androidx.compose.ui.test.onNodeWithTag
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performScrollTo
import androidx.test.espresso.Espresso
import android.Manifest
import android.app.Application
import androidx.test.core.app.ApplicationProvider
import androidx.test.ext.junit.runners.AndroidJUnit4
import org.robolectric.Shadows.shadowOf
import kotlinx.coroutines.CompletableDeferred
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Before
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith

/** The welcome and set-up screens over a fake service. */
@RunWith(AndroidJUnit4::class)
class OnboardingScreensTest {
    @get:Rule
    val compose = createComposeRule()

    @Before
    fun grantOverlayHiding() {
        // The app's merged manifest declares HIDE_OVERLAY_WINDOWS (core/ui's
        // manifest adds it), which the Dern dialog windows need; Robolectric
        // grants nothing by itself.
        shadowOf(ApplicationProvider.getApplicationContext<Application>())
            .grantPermissions(Manifest.permission.HIDE_OVERLAY_WINDOWS)
    }

    private fun show(
        service: FakeOnboardingService = FakeOnboardingService(),
        onSetUpEnded: () -> Unit = {},
        purgeSheet: (@Composable (onClose: () -> Unit) -> Unit)? = null,
    ): OnboardingViewModel {
        val viewModel = OnboardingViewModel(service)
        compose.setContent {
            OnboardingGraph(
                viewModel = viewModel,
                onSetUpEnded = onSetUpEnded,
                signInCard = { _, _ -> Text("Pending sign-in card") },
                purgeSheet = purgeSheet,
            )
        }
        return viewModel
    }

    @Test
    fun welcomeOffersCreatePairAndRecoverButNoSandboxOrCompanion() {
        show()
        compose.onNodeWithTag(OnboardingTags.WELCOME).assertExists()
        compose.onNodeWithText(CREATE_ACCOUNT_TEXT).assertExists()
        compose.onNodeWithText(PAIR_DEVICE_TEXT).assertExists()
        compose.onNodeWithText(RECOVER_TEXT).assertExists()
        compose.onNodeWithText("Preview Sandbox").assertDoesNotExist()
        compose.onNodeWithText("Connect local companion").assertDoesNotExist()
    }

    @Test
    fun resetOnThePdsOpensThePurgeSheetAndClosingItLeavesTheSignInToTheSheet() {
        val service = FakeOnboardingService()
        show(service, purgeSheet = { onClose -> TextButton(onClick = onClose) { Text("Purge sheet") } })

        compose.onNodeWithText(RESET_PDS_TEXT).performScrollTo().performClick()
        compose.onNodeWithText("Purge sheet").performClick()

        compose.onNodeWithText("Purge sheet").assertDoesNotExist()
        // The sheet cancels its own sign-in as it closes (PdsPurgeViewModel).
        assertTrue(service.cancelledSignIns.isEmpty())
    }

    @Test
    fun withoutAPurgeSheetTheResetEntryIsLeftOut() {
        show()
        compose.onNodeWithText(RESET_PDS_TEXT).assertDoesNotExist()
    }

    @Test
    fun pairAndRecoverOfferBiometricProtectionWhenAvailable() {
        val viewModel = show()
        for (open in listOf(PAIR_DEVICE_TEXT, RECOVER_TEXT, CREATE_ACCOUNT_TEXT)) {
            compose.onNodeWithText(open).performScrollTo().performClick()

            compose.onNodeWithText(PASSPHRASE_OPTION_TEXT).assertExists()
            compose.onNodeWithText(DEVICE_KEY_OPTION_TEXT).performScrollTo().performClick()
            compose.onNodeWithText(BIOMETRIC_ONLY_TITLE).assertExists()
            compose.onNodeWithText("Pending sign-in card").assertExists()
            compose.runOnIdle { viewModel.onEvent(OnboardingEvent.Back) }
        }
    }

    @Test
    fun withoutAScreenLockOnlyThePassphraseIsOffered() {
        show(FakeOnboardingService(deviceKeyAvailable = false))
        compose.onNodeWithText(PAIR_DEVICE_TEXT).performScrollTo().performClick()
        compose.onNodeWithText(DEVICE_KEY_OPTION_TEXT).assertDoesNotExist()
        compose.onNodeWithTag(OnboardingTags.PASSPHRASE).assertExists()
    }

    @Test
    fun withoutStrongBiometricsTheRePairingSwitchIsLeftOut() {
        show(FakeOnboardingService(strongBiometricAvailable = false))
        compose.onNodeWithText(RECOVER_TEXT).performScrollTo().performClick()
        compose.onNodeWithText(DEVICE_KEY_OPTION_TEXT).performScrollTo().performClick()
        compose.onNodeWithText(BIOMETRIC_ONLY_TITLE).assertDoesNotExist()
    }

    @Test
    fun onlyPairTakesATicketAndOnlyCreateOffersABackupPasskey() {
        show()
        compose.onNodeWithText(PAIR_DEVICE_TEXT).performScrollTo().performClick()
        compose.onNodeWithText(TICKET_LABEL).assertExists()
        compose.onNodeWithText(BACKUP_PASSKEY_TITLE).assertDoesNotExist()
        Espresso.pressBack()

        compose.onNodeWithText(CREATE_ACCOUNT_TEXT).performScrollTo().performClick()
        compose.onNodeWithText(TICKET_LABEL).assertDoesNotExist()
        compose.onNodeWithText(BACKUP_PASSKEY_TITLE).performScrollTo().performClick()
        compose.onNodeWithText("Create account with two passkeys").assertExists()
    }

    @Test
    fun systemBackFromCreateCancelsThePendingSignIn() {
        val service = FakeOnboardingService().apply { gate = CompletableDeferred() }
        val viewModel = show(service)
        compose.onNodeWithText(CREATE_ACCOUNT_TEXT).performScrollTo().performClick()
        compose.runOnIdle {
            viewModel.onEvent(OnboardingEvent.HandleChanged("alice.example"))
            viewModel.onEvent(OnboardingEvent.ProtectionChanged(KeyringProtection.DeviceKey))
        }
        compose.onNodeWithTag(OnboardingTags.SUBMIT).performScrollTo().assertIsEnabled().performClick()
        compose.onNodeWithTag(OnboardingTags.SUBMIT).assertIsNotEnabled()

        Espresso.pressBack()
        compose.waitForIdle()

        assertEquals(1, service.cancelledSignIns.size)
        compose.onNodeWithTag(OnboardingTags.WELCOME).assertExists()
    }

    @Test
    fun aSetUpThatEndsMakesTheRootReadTheStatus() {
        var ended = 0
        val viewModel = show(onSetUpEnded = { ended++ })
        compose.onNodeWithText(RECOVER_TEXT).performScrollTo().performClick()
        compose.runOnIdle {
            viewModel.onEvent(OnboardingEvent.HandleChanged("alice.example"))
            viewModel.onEvent(OnboardingEvent.ProtectionChanged(KeyringProtection.DeviceKey))
        }
        compose.onNodeWithTag(OnboardingTags.SUBMIT).performScrollTo().performClick()
        compose.waitForIdle()

        assertEquals(1, ended)
        compose.onNodeWithTag(OnboardingTags.WELCOME).assertExists()
    }

    @Test
    fun theSubmitWaitsForEveryField() {
        val viewModel = show()
        compose.onNodeWithText(CREATE_ACCOUNT_TEXT).performScrollTo().performClick()
        compose.onNodeWithTag(OnboardingTags.SUBMIT).assertIsNotEnabled()
        compose.runOnIdle { viewModel.onEvent(OnboardingEvent.HandleChanged("alice.example")) }
        // The screen lock is the default here, so the handle is enough.
        compose.onNodeWithTag(OnboardingTags.SUBMIT).assertIsEnabled()
        compose.runOnIdle { viewModel.onEvent(OnboardingEvent.ProtectionChanged(KeyringProtection.Passphrase)) }
        // A passphrase is now missing.
        compose.onNodeWithTag(OnboardingTags.SUBMIT).assertIsNotEnabled()
        compose.runOnIdle { viewModel.onEvent(OnboardingEvent.ProtectionChanged(KeyringProtection.DeviceKey)) }
        compose.onNodeWithTag(OnboardingTags.SUBMIT).assertIsEnabled()
    }
}

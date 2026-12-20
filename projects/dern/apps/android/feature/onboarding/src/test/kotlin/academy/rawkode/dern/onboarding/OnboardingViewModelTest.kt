package academy.rawkode.dern.onboarding

import academy.rawkode.dern.core.LockReason
import academy.rawkode.dern.data.DernFailure
import academy.rawkode.dern.data.ProtectionChoice
import academy.rawkode.dern.security.SecretInput
import kotlinx.coroutines.CompletableDeferred
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.ExperimentalCoroutinesApi
import kotlinx.coroutines.channels.Channel
import kotlinx.coroutines.flow.first
import kotlinx.coroutines.launch
import kotlinx.coroutines.test.UnconfinedTestDispatcher
import kotlinx.coroutines.test.resetMain
import kotlinx.coroutines.test.runTest
import kotlinx.coroutines.test.setMain
import org.junit.After
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Before
import org.junit.Test

/** The onboarding view model over a fake service: navigation, the set-up rules and what ends a set-up. */
@OptIn(ExperimentalCoroutinesApi::class)
class OnboardingViewModelTest {
    private val service = FakeOnboardingService()
    private lateinit var viewModel: OnboardingViewModel

    @Before
    fun setUp() {
        Dispatchers.setMain(UnconfinedTestDispatcher())
        viewModel = OnboardingViewModel(service)
    }

    @After
    fun tearDown() {
        Dispatchers.resetMain()
    }

    private fun secret(text: String) = SecretInput.adopt(text.toCharArray())

    private fun fill(
        route: OnboardingEvent,
        handle: String = "alice.example",
        protection: KeyringProtection = KeyringProtection.Passphrase,
    ) {
        viewModel.onEvent(route)
        viewModel.onEvent(OnboardingEvent.HandleChanged(handle))
        viewModel.onEvent(OnboardingEvent.ProtectionChanged(protection))
    }

    @Test
    fun aPhoneWithAScreenLockDefaultsToTheDeviceKey() {
        viewModel.onEvent(OnboardingEvent.OpenCreateAccount)
        assertEquals(KeyringProtection.DeviceKey, viewModel.state.value.form?.protection)
        viewModel.onEvent(OnboardingEvent.Back)

        service.deviceKeyAvailable = false
        viewModel.onEvent(OnboardingEvent.OpenCreateAccount)
        assertEquals(KeyringProtection.Passphrase, viewModel.state.value.form?.protection)
    }

    @Test
    fun startsAtWelcomeAndOpensEachSetUpScreenWithTheSuggestedDeviceName() {
        assertEquals(OnboardingRoute.Welcome, viewModel.state.value.route)
        for ((event, route) in listOf(
            OnboardingEvent.OpenCreateAccount to OnboardingRoute.CreateAccount,
            OnboardingEvent.OpenPair to OnboardingRoute.Pair,
            OnboardingEvent.OpenRecover to OnboardingRoute.Recover,
        )) {
            viewModel.onEvent(event)
            assertEquals(route, viewModel.state.value.route)
            assertEquals("Pixel 9", viewModel.state.value.form?.deviceName)
            viewModel.onEvent(OnboardingEvent.Back)
            assertEquals(OnboardingRoute.Welcome, viewModel.state.value.route)
            assertNull(viewModel.state.value.form)
        }
    }

    @Test
    fun backFromCreateCancelsThePendingSignInAndAbandonsTheSetUp() {
        service.gate = CompletableDeferred()
        fill(OnboardingEvent.OpenCreateAccount)
        viewModel.onEvent(OnboardingEvent.Submit(secret("correct horse"), secret("correct horse")))
        assertTrue(viewModel.state.value.busy)

        viewModel.onEvent(OnboardingEvent.Back)

        assertEquals(1, service.cancelledSignIns.size)
        assertEquals(1, service.rejectedApprovals)
        assertEquals(OnboardingRoute.Welcome, viewModel.state.value.route)
        assertFalse(viewModel.state.value.busy)
        // The abandoned set-up never reports success.
        service.gate!!.complete(Unit)
        assertEquals(OnboardingUiState(), viewModel.state.value)
    }

    @Test
    fun backFromPairAndRecoverCancelsThePendingSignInToo() {
        for (route in listOf(OnboardingEvent.OpenPair, OnboardingEvent.OpenRecover)) {
            service.gate = CompletableDeferred()
            fill(route)
            viewModel.onEvent(OnboardingEvent.Submit(secret("correct horse"), secret("correct horse")))
            viewModel.onEvent(OnboardingEvent.Back)
        }
        assertEquals(2, service.cancelledSignIns.size)
    }

    @Test
    fun aDeviceKeySetUpTheUserLeftTouchesNothingWhenItFinishesButTheRootStillLooks() = runTest {
        val ended = Channel<OnboardingEffect>(Channel.UNLIMITED)
        backgroundScope.launch(UnconfinedTestDispatcher(testScheduler)) { viewModel.effect.collect(ended::send) }
        val abandoned = CompletableDeferred<Unit>()
        service.gate = abandoned
        fill(OnboardingEvent.OpenCreateAccount)
        viewModel.onEvent(OnboardingEvent.ProtectionChanged(KeyringProtection.DeviceKey))
        viewModel.onEvent(OnboardingEvent.Submit(null, null))
        viewModel.onEvent(OnboardingEvent.Back)
        service.gate = CompletableDeferred()
        fill(OnboardingEvent.OpenRecover)
        viewModel.onEvent(OnboardingEvent.Submit(secret("correct horse"), secret("correct horse")))
        val recovering = viewModel.state.value
        assertTrue(recovering.busy)

        // The keyring may now be sealed: the root reads the status, the
        // recovery on screen goes on undisturbed.
        abandoned.complete(Unit)

        assertEquals(OnboardingEffect.SetUpEnded, ended.receive())
        assertEquals(recovering, viewModel.state.value)
        assertTrue(viewModel.state.value.busy)
    }

    @Test
    fun backBeforeSubmittingCancelsNothing() {
        fill(OnboardingEvent.OpenCreateAccount)
        viewModel.onEvent(OnboardingEvent.Back)
        assertTrue(service.cancelledSignIns.isEmpty())
    }

    @Test
    fun createWithABackupPasskeyAsksForTwoPasskeysAndEndsTheSetUp() = runTest {
        val ended = Channel<OnboardingEffect>(Channel.UNLIMITED)
        backgroundScope.launch(UnconfinedTestDispatcher(testScheduler)) { viewModel.effect.collect(ended::send) }
        fill(OnboardingEvent.OpenCreateAccount)
        viewModel.onEvent(OnboardingEvent.DeviceNameChanged(" Work phone "))
        viewModel.onEvent(OnboardingEvent.BackupPasskeyChanged(true))
        val passphrase = secret("correct horse")
        val confirmation = secret("correct horse")

        viewModel.onEvent(OnboardingEvent.Submit(passphrase, confirmation))

        val call = service.setUps.single()
        assertEquals("create", call.operation)
        assertEquals(2, call.passkeys)
        assertEquals("alice.example", call.handle)
        assertEquals("Work phone", call.deviceName)
        assertTrue(call.protection is ProtectionChoice.Passphrase)
        assertTrue(passphrase.isWiped)
        assertTrue(confirmation.isWiped)
        assertEquals(OnboardingEffect.SetUpEnded, ended.receive())
        assertEquals(OnboardingUiState(), viewModel.state.value)
    }

    @Test
    fun createWithoutABackupPasskeyAsksForOne() {
        fill(OnboardingEvent.OpenCreateAccount)
        viewModel.onEvent(OnboardingEvent.Submit(secret("correct horse"), secret("correct horse")))
        assertEquals(1, service.setUps.single().passkeys)
    }

    @Test
    fun pairAndRecoverOfferBiometricProtectionWhenAvailable() {
        for (route in listOf(OnboardingEvent.OpenPair, OnboardingEvent.OpenRecover, OnboardingEvent.OpenCreateAccount)) {
            fill(route)
            assertTrue(viewModel.state.value.deviceKeyAvailable)
            assertTrue(viewModel.state.value.strongBiometricAvailable)
            viewModel.onEvent(OnboardingEvent.ProtectionChanged(KeyringProtection.DeviceKey))
            viewModel.onEvent(OnboardingEvent.BiometricOnlyChanged(true))
            viewModel.onEvent(OnboardingEvent.Submit(null, null))
        }
        assertEquals(listOf("pair", "recover", "create"), service.setUps.map { it.operation })
        assertTrue(service.setUps.all { it.protection == ProtectionChoice.DeviceKey(biometricOnly = true) })
    }

    @Test
    fun aDeviceWithoutAScreenLockIsNotOfferedADeviceKey() {
        service.deviceKeyAvailable = false
        fill(OnboardingEvent.OpenPair)
        assertFalse(viewModel.state.value.deviceKeyAvailable)

        viewModel.onEvent(OnboardingEvent.ProtectionChanged(KeyringProtection.DeviceKey))

        assertEquals(KeyringProtection.Passphrase, viewModel.state.value.form?.protection)
    }

    @Test
    fun aBiometricOnlyKeyNeedsStrongBiometrics() {
        service.strongBiometricAvailable = false
        fill(OnboardingEvent.OpenRecover)
        viewModel.onEvent(OnboardingEvent.ProtectionChanged(KeyringProtection.DeviceKey))

        viewModel.onEvent(OnboardingEvent.BiometricOnlyChanged(true))
        viewModel.onEvent(OnboardingEvent.Submit(null, null))

        assertFalse(viewModel.state.value.strongBiometricAvailable)
        assertEquals(ProtectionChoice.DeviceKey(biometricOnly = false), service.setUps.single().protection)
    }

    @Test
    fun aShortPassphraseIsRefusedAndWiped() {
        fill(OnboardingEvent.OpenCreateAccount)
        val passphrase = secret("short")
        val confirmation = secret("short")

        viewModel.onEvent(OnboardingEvent.Submit(passphrase, confirmation))

        assertTrue(service.setUps.isEmpty())
        assertEquals(OnboardingViewModel.PASSPHRASE_SHORT_TEXT, viewModel.state.value.error)
        assertTrue(passphrase.isWiped)
        assertTrue(confirmation.isWiped)
    }

    @Test
    fun aMismatchedConfirmationIsRefusedAndWiped() {
        fill(OnboardingEvent.OpenPair)
        val passphrase = secret("correct horse")
        val confirmation = secret("correct horsE")

        viewModel.onEvent(OnboardingEvent.Submit(passphrase, confirmation))

        assertTrue(service.setUps.isEmpty())
        assertEquals(OnboardingViewModel.PASSPHRASE_MISMATCH_TEXT, viewModel.state.value.error)
        assertTrue(passphrase.isWiped)
        assertTrue(confirmation.isWiped)
    }

    @Test
    fun aMissingHandleIsRefusedBeforeAnyPrompt() {
        fill(OnboardingEvent.OpenRecover, handle = "  ")
        viewModel.onEvent(OnboardingEvent.ProtectionChanged(KeyringProtection.DeviceKey))
        viewModel.onEvent(OnboardingEvent.Submit(null, null))
        assertTrue(service.setUps.isEmpty())
        assertEquals(OnboardingViewModel.HANDLE_MISSING_TEXT, viewModel.state.value.error)
    }

    @Test
    fun aDeviceKeySubmitWipesAStrayPassphrase() {
        fill(OnboardingEvent.OpenCreateAccount)
        viewModel.onEvent(OnboardingEvent.ProtectionChanged(KeyringProtection.DeviceKey))
        val stray = secret("correct horse")
        viewModel.onEvent(OnboardingEvent.Submit(stray, null))
        assertTrue(stray.isWiped)
    }

    @Test
    fun aFailureShowsTheUserMessageAndKeepsTheForm() = runTest {
        val ended = Channel<OnboardingEffect>(Channel.UNLIMITED)
        backgroundScope.launch(UnconfinedTestDispatcher(testScheduler)) { viewModel.effect.collect(ended::send) }
        service.failure = DernFailure.Failed("The handle could not be resolved.")
        fill(OnboardingEvent.OpenRecover)

        viewModel.onEvent(OnboardingEvent.Submit(secret("correct horse"), secret("correct horse")))

        val state = viewModel.state.value
        assertEquals("The handle could not be resolved.", state.error)
        assertFalse(state.busy)
        assertEquals(OnboardingRoute.Recover, state.route)
        assertEquals("alice.example", state.form?.handle)
        // The root reads the status again; it finds the device not set up.
        assertEquals(OnboardingEffect.SetUpEnded, ended.receive())
    }

    @Test
    fun aRawExceptionNeverReachesTheScreen() {
        service.failure = IllegalStateException("internal detail with did:plc:secret")
        fill(OnboardingEvent.OpenCreateAccount)
        viewModel.onEvent(OnboardingEvent.Submit(secret("correct horse"), secret("correct horse")))
        assertEquals(OnboardingViewModel.GENERIC_FAILURE_TEXT, viewModel.state.value.error)
    }

    @Test
    fun pairingShowsRustsTicketWithItsQrCodeAndCopiesItAsASecret() {
        service.gate = CompletableDeferred()
        service.ticketToShow = "dernpair:example"
        fill(OnboardingEvent.OpenPair)
        viewModel.onEvent(OnboardingEvent.Submit(secret("correct horse"), secret("correct horse")))

        val ticket = viewModel.state.value.pairingTicket
        assertNotNull(ticket)
        assertEquals("dernpair:example", ticket!!.text)
        assertNotNull(ticket.qr)
        assertTrue(viewModel.state.value.pairingTicketVisible)
        assertFalse(ticket.toString().contains("dernpair"))
        assertNull(service.setUps.single().ticket)

        viewModel.onEvent(OnboardingEvent.CopyPairingTicket)
        assertEquals(listOf("dernpair:example"), service.copiedTickets)

        viewModel.onEvent(OnboardingEvent.HidePairingTicket)
        assertFalse(viewModel.state.value.pairingTicketVisible)
        viewModel.onEvent(OnboardingEvent.ShowPairingTicket)
        assertTrue(viewModel.state.value.pairingTicketVisible)

        // The ticket goes when the pairing ends.
        service.failure = DernFailure.Failed("The pairing was refused.")
        service.gate!!.complete(Unit)
        assertNull(viewModel.state.value.pairingTicket)
        assertFalse(viewModel.state.value.pairingTicketVisible)
    }

    @Test
    fun aTicketTheUserBroughtGoesToRust() {
        fill(OnboardingEvent.OpenPair)
        val pasted = OnboardingEvent.TicketChanged("  dernpair:from-the-other-device ")
        assertFalse(pasted.toString().contains("dernpair"))
        viewModel.onEvent(pasted)
        val form = viewModel.state.value.form
        assertEquals("  dernpair:from-the-other-device ", form!!.ticket)
        assertFalse(form.toString().contains("dernpair"))
        viewModel.onEvent(OnboardingEvent.Submit(secret("correct horse"), secret("correct horse")))
        assertEquals("dernpair:from-the-other-device", service.setUps.single().ticket)
    }

    @Test
    fun aLockDuringPairingDropsTheTicketAndStartsOnboardingAgain() {
        service.gate = CompletableDeferred()
        service.ticketToShow = "dernpair:example"
        fill(OnboardingEvent.OpenPair)
        viewModel.onEvent(OnboardingEvent.Submit(secret("correct horse"), secret("correct horse")))
        assertNotNull(viewModel.state.value.pairingTicket)

        service.lock.lockNow(LockReason.OS_LOCKED)

        assertEquals(OnboardingUiState(), viewModel.state.value)
        service.gate!!.complete(Unit)
        assertEquals(OnboardingUiState(), viewModel.state.value)
    }

    @Test
    fun theSignInCardCancelsAndSubmitsThroughTheService() {
        viewModel.onEvent(OnboardingEvent.CancelSignIn)
        viewModel.onEvent(OnboardingEvent.SubmitSignInCallback("http://127.0.0.1:1234/callback?code=one-time"))
        assertEquals(1, service.cancelledSignIns.size)
        assertEquals(listOf("http://127.0.0.1:1234/callback?code=one-time"), service.submittedCallbacks)
        assertFalse(OnboardingEvent.SubmitSignInCallback("code=one-time").toString().contains("one-time"))
    }

    @Test
    fun closingThePurgeSheetLeavesTheSignInToTheSheet() {
        viewModel.onEvent(OnboardingEvent.OpenPurge)
        assertTrue(viewModel.state.value.purgeSheetOpen)
        viewModel.onEvent(OnboardingEvent.ClosePurge)
        assertFalse(viewModel.state.value.purgeSheetOpen)
        // The sheet cancels its own sign-in; a late cancel from here could
        // end the next sign-in the user starts.
        assertTrue(service.cancelledSignIns.isEmpty())
    }

    @Test
    fun thePendingApprovalIsTheServicesOne() = runTest {
        assertNull(viewModel.pendingApproval.first())
    }
}

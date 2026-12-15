package academy.rawkode.dern.onboarding

import academy.rawkode.dern.core.LockReason
import academy.rawkode.dern.data.ApprovalPrompt
import academy.rawkode.dern.data.PendingApprovals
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
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Before
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import java.util.concurrent.CompletableFuture
import java.util.concurrent.TimeUnit
import kotlin.time.Duration.Companion.milliseconds

/**
 * The pairing code dialog (S28) and the pairing ticket dialog, in the
 * onboarding graph over a fake service and the real [PendingApprovals]:
 * Rust's worker thread waits in `approvals.request` while the dialog shows.
 */
@RunWith(AndroidJUnit4::class)
class PairingDialogsTest {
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

    private fun show(service: FakeOnboardingService): OnboardingViewModel {
        val viewModel = OnboardingViewModel(service)
        compose.setContent {
            OnboardingGraph(viewModel = viewModel, onSetUpEnded = {}, signInCard = { _, _ -> })
        }
        return viewModel
    }

    /** Asks for approval of [code] from a worker thread, as Rust's `approve_pairing_code` does. */
    private fun requestFromWorker(approvals: PendingApprovals, code: String): CompletableFuture<Boolean> {
        val answer = CompletableFuture<Boolean>()
        Thread { answer.complete(approvals.request(ApprovalPrompt(code))) }.start()
        compose.waitUntil(5_000) { approvals.current.value != null }
        compose.waitForIdle()
        return answer
    }

    @Test
    fun theCodeShowsAndCodesMatchApproves() {
        val service = FakeOnboardingService()
        show(service)
        val answer = requestFromWorker(service.approvals, "482 913")

        compose.onNodeWithTag(PairingDialogTags.CODE).assertExists()
        compose.onNodeWithText("482 913").assertExists()
        compose.onNodeWithText(CODES_MATCH_TEXT).performClick()

        assertTrue(answer.get(5, TimeUnit.SECONDS))
        compose.waitUntil(5_000) { service.approvals.current.value == null }
        compose.onNodeWithTag(PairingDialogTags.CODE).assertDoesNotExist()
    }

    @Test
    fun rejectRefuses() {
        val service = FakeOnboardingService()
        show(service)
        val answer = requestFromWorker(service.approvals, "482 913")

        compose.onNodeWithText(REJECT_TEXT).performClick()

        assertFalse(answer.get(5, TimeUnit.SECONDS))
        compose.waitUntil(5_000) { service.approvals.current.value == null }
        compose.onNodeWithTag(PairingDialogTags.CODE).assertDoesNotExist()
    }

    @Test
    fun aLockWhileTheCodeDialogIsOpenReturnsFalseToRustAndClosesIt() {
        val service = FakeOnboardingService()
        show(service)
        val answer = requestFromWorker(service.approvals, "482 913")
        compose.onNodeWithTag(PairingDialogTags.CODE).assertExists()

        service.lock.lockNow(LockReason.OS_LOCKED)

        assertFalse(answer.get(5, TimeUnit.SECONDS))
        compose.waitUntil(5_000) { service.approvals.current.value == null }
        compose.onNodeWithTag(PairingDialogTags.CODE).assertDoesNotExist()
    }

    @Test
    fun theTimeoutReturnsFalseToRustAndClosesTheDialog() {
        val lock = FakeLockController()
        val service = FakeOnboardingService(lock = lock, approvals = PendingApprovals(lock, timeout = 300.milliseconds))
        show(service)
        val answer = requestFromWorker(service.approvals, "482 913")
        compose.onNodeWithTag(PairingDialogTags.CODE).assertExists()

        assertFalse(answer.get(5, TimeUnit.SECONDS))
        compose.waitUntil(5_000) { service.approvals.current.value == null }
        compose.onNodeWithTag(PairingDialogTags.CODE).assertDoesNotExist()
        // Answering after the timeout changes nothing.
        assertNull(service.approvals.current.value)
    }

    @Test
    fun backDoesNotDismissTheCodeDialog() {
        val service = FakeOnboardingService()
        show(service)
        val answer = requestFromWorker(service.approvals, "482 913")

        Espresso.pressBackUnconditionally()
        compose.waitForIdle()

        compose.onNodeWithTag(PairingDialogTags.CODE).assertExists()
        assertFalse(answer.isDone)
        compose.onNodeWithText(REJECT_TEXT).performClick()
        assertFalse(answer.get(5, TimeUnit.SECONDS))
    }

    @Test
    fun theTicketDialogShowsTheQrCodeMasksTheTicketAndCopiesItAsASecret() {
        val service = FakeOnboardingService().apply {
            gate = CompletableDeferred()
            ticketToShow = "dern-pair:example"
        }
        val viewModel = show(service)
        compose.runOnIdle {
            viewModel.onEvent(OnboardingEvent.OpenPair)
            viewModel.onEvent(OnboardingEvent.HandleChanged("alice.example"))
            viewModel.onEvent(OnboardingEvent.ProtectionChanged(KeyringProtection.DeviceKey))
            viewModel.onEvent(OnboardingEvent.Submit(null, null))
        }

        compose.onNodeWithTag(PairingDialogTags.TICKET).assertExists()
        compose.onNodeWithTag(PairingDialogTags.TICKET_QR).assertExists()
        // Masked until Reveal.
        compose.onNodeWithText("dern-pair:example").assertDoesNotExist()
        compose.onNodeWithText(COPY_TICKET_TEXT).performClick()
        compose.waitForIdle()
        assertEquals(listOf("dern-pair:example"), service.copiedTickets)

        // Hide keeps the pairing going; the screen offers the ticket again.
        compose.onNodeWithText(HIDE_TICKET_TEXT).performClick()
        compose.onNodeWithTag(PairingDialogTags.TICKET).assertDoesNotExist()
        compose.onNodeWithText(SHOW_TICKET_TEXT).performScrollTo().performClick()
        compose.onNodeWithTag(PairingDialogTags.TICKET).assertExists()

        // The pairing code replaces the ticket.
        val answer = requestFromWorker(service.approvals, "482 913")
        compose.onNodeWithTag(PairingDialogTags.TICKET).assertDoesNotExist()
        compose.onNodeWithTag(PairingDialogTags.CODE).assertExists()
        service.lock.lockNow(LockReason.EXPLICIT)
        assertFalse(answer.get(5, TimeUnit.SECONDS))
        compose.waitForIdle()
        compose.onNodeWithTag(PairingDialogTags.CODE).assertDoesNotExist()
        compose.onNodeWithTag(PairingDialogTags.TICKET).assertDoesNotExist()
        compose.onNodeWithTag(OnboardingTags.WELCOME).assertExists()
    }
}
